//! Reads octree nodes in the background and keeps the ones used last.
//!
//! The threads belong to all clouds together: as many as the computer has processors, less one for the window. A folder with a
//! thousand tiles doesn't get more of them than a single cloud.

use std::any::Any;
use std::collections::VecDeque;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};

use crate::octree::{DecodedNode, NodeMap, NodeSet, VoxelKey};
use crate::source::location::Location;
use crate::source::memory::give_back;
use crate::source::PointSource;
use crate::system::{self, cores};

/// Name of the reading threads. A crash in one of them is reported in the window and doesn't end the program.
pub const THREAD_NAME: &str = "decode";
/// A thread without work ends after this time.
const IDLE: Duration = Duration::from_secs(4);
const TRIES: u32 = 3;
const RETRY_AFTER: Duration = Duration::from_secs(5);

/// The graphics card had no room for a node. That can change, so the node is tried again and again.
#[derive(Debug)]
pub struct CardFull;

impl std::fmt::Display for CardFull {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the memory of the graphics card is full")
    }
}

impl std::error::Error for CardFull {}

/// A cloud with nodes to read.
trait Reader: Send + Sync {
    /// Nobody waits for anything from it, or it has asked for enough already.
    fn is_done(&self) -> bool;
    /// Reads its most urgent node.
    fn step(&self);
}

/// Threads that read for all clouds. They start when there is work.
struct Pool {
    /// Most threads at a time.
    limit: usize,
    state: Mutex<PoolState>,
    wake: Condvar,
}

#[derive(Default)]
struct PoolState {
    /// The first one in the row gets the next thread, and goes to the end of the row.
    row: VecDeque<Arc<dyn Reader>>,
    threads: usize,
    /// Threads without work.
    idle: usize,
}

fn is_same(a: &Arc<dyn Reader>, b: &Arc<dyn Reader>) -> bool {
    std::ptr::eq(Arc::as_ptr(a).cast::<()>(), Arc::as_ptr(b).cast::<()>())
}

/// On a web server or another computer, so that reading is mostly waiting.
fn is_far(location: &Location) -> bool {
    location.path().is_none_or(system::is_on_network)
}

impl Pool {
    fn new(limit: usize) -> Self {
        Self { limit, state: Mutex::default(), wake: Condvar::new() }
    }

    /// For clouds on disks and in memory.
    fn disk() -> &'static Pool {
        static POOL: OnceLock<Pool> = OnceLock::new();
        POOL.get_or_init(|| Pool::new(cores().saturating_sub(1).max(1)))
    }

    /// For clouds on web servers and network drives. These threads mostly wait for the answer of a server that can be on the
    /// other side of the world, so their number has nothing to do with the processors. There are not more either: a server
    /// shouldn't get hundreds of requests at once from one visitor.
    fn far() -> &'static Pool {
        static POOL: OnceLock<Pool> = OnceLock::new();
        POOL.get_or_init(|| Pool::new(32))
    }

    /// Asks for up to `threads` of them for a cloud.
    fn call(&'static self, reader: Arc<dyn Reader>, threads: usize) {
        let mut s = lock(&self.state);
        if !s.row.iter().any(|r| is_same(r, &reader)) {
            s.row.push_back(reader);
        }
        let more = threads.saturating_sub(s.idle).min(self.limit.saturating_sub(s.threads));
        for _ in 0..more {
            // if one can't be started, the others do the work
            if std::thread::Builder::new().name(THREAD_NAME.into()).spawn(move || self.work()).is_ok() {
                s.threads += 1;
            }
        }
        for _ in 0..threads.min(s.idle) {
            self.wake.notify_one();
        }
    }

    fn forget(&self, reader: &Arc<dyn Reader>) {
        lock(&self.state).row.retain(|r| !is_same(r, reader));
    }

    fn work(&self) {
        system::give_way();
        let mut since = Instant::now();
        let mut s = lock(&self.state);
        loop {
            let Some(r) = s.row.pop_front() else {
                if since.elapsed() >= IDLE {
                    s.threads -= 1;
                    return;
                }
                s.idle += 1;
                s = self.wake.wait_timeout(s, IDLE).unwrap_or_else(|e| e.into_inner()).0;
                s.idle -= 1;
                continue;
            };
            if r.is_done() {
                continue;
            }
            s.row.push_back(r.clone());
            drop(s);
            r.step();
            since = Instant::now();
            s = lock(&self.state);
            // it may have left the row because it had asked for enough
            if !r.is_done() && !s.row.iter().any(|o| is_same(o, &r)) {
                s.row.push_back(r);
                self.wake.notify_one();
            }
        }
    }
}

/// A node in memory. `G` is its copy on the graphics card.
pub struct Loaded<G> {
    pub node: Arc<DecodedNode>,
    pub gpu: G,
}

impl<G: Clone> Clone for Loaded<G> {
    fn clone(&self) -> Self {
        Self { node: self.node.clone(), gpu: self.gpu.clone() }
    }
}

struct Entry<G> {
    loaded: Loaded<G>,
    bytes: usize,
    used: u64,
}

struct Failure {
    tries: u32,
    last: Instant,
}

/// How many nodes are asked for at once from a server or a network drive.
///
/// A slow line is full with a few of them. All others would only wait in it, and after a turn of the view the first new node
/// would have to wait for all of them. A server far away, on the other hand, answers late but many at once. So there are
/// more and more, as long as the answers don't take longer because of it.
struct Flow {
    most: usize,
    now: usize,
    /// Nodes since the number was changed. The first ones were asked for before that, and say nothing about it.
    seen: usize,
    /// Seconds for a node, summed up over the ones that count, and the usual time when it was shortest.
    sum: f64,
    least: f64,
}

impl Flow {
    const FEWEST: usize = 4;
    /// Nobody minds to wait this long, in seconds.
    const SOON: f64 = 0.35;

    fn new(most: usize) -> Self {
        Self { most, now: Self::FEWEST, seen: 0, sum: 0.0, least: f64::INFINITY }
    }

    /// A node has taken this long, while as many as possible were asked for.
    fn learn(&mut self, seconds: f64) {
        self.seen += 1;
        if self.seen <= self.now {
            return;
        }
        self.sum += seconds;
        let count = self.seen - self.now;
        if count < (self.now / 2).max(3) {
            return;
        }
        let usual = self.sum / count as f64;
        self.least = self.least.min(usual);
        let limit = (self.least * 2.0).max(Self::SOON);
        if usual > limit && self.now <= Self::FEWEST {
            // it isn't because of us
            self.least *= 1.5;
        }
        self.now = if usual < limit * 0.6 {
            self.now * 2
        } else if usual <= limit {
            self.now + 1
        } else {
            (self.now as f64 * (limit / usual).max(0.5)) as usize
        };
        self.now = self.now.clamp(Self::FEWEST, self.most.max(Self::FEWEST));
        (self.seen, self.sum) = (0, 0.0);
    }
}

struct Queue {
    /// Most urgent last.
    jobs: Vec<VoxelKey>,
    running: NodeSet,
    /// None for a local drive.
    flow: Option<Flow>,
}

impl Queue {
    fn is_full(&self) -> bool {
        self.flow.as_ref().is_some_and(|f| self.running.len() >= f.now)
    }
}

type Finished<G> = (VoxelKey, Result<Option<Loaded<G>>>);
type Upload<G> = Box<dyn Fn(&DecodedNode) -> Result<G> + Send + Sync>;

struct Shared<G> {
    source: Arc<dyn PointSource>,
    upload: Upload<G>,
    notify: Box<dyn Fn() + Send + Sync>,
    queue: Mutex<Queue>,
    finished: Mutex<Vec<Finished<G>>>,
    busy: AtomicUsize,
    stop: AtomicBool,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub struct Stream<G: Send + Sync + 'static> {
    shared: Arc<Shared<G>>,
    /// The same, for the threads.
    reader: Arc<dyn Reader>,
    pool: &'static Pool,
    cache: NodeMap<Entry<G>>,
    failed: NodeMap<Failure>,
    /// Points per class of all nodes seen so far, each counted once.
    pub classes: [u64; 256],
    counted: NodeSet,
    frame: u64,
    bytes: usize,
    /// Nodes that were read so far.
    pub arrived: usize,
    /// The usual distance between the points of a node, as a share of what the format promises. For the first nodes with
    /// enough points to tell.
    pub gaps: Vec<f32>,
    /// The last thing that went wrong, for the user.
    pub error: Option<String>,
}

impl<G: Send + Sync + 'static> Stream<G> {
    /// `upload` copies a node to the graphics card, `notify` is called when something has been read.
    pub fn new(source: Arc<dyn PointSource>, upload: Upload<G>, notify: Box<dyn Fn() + Send + Sync>) -> Self {
        let far = is_far(&source.info().location);
        // with many processors there are enough threads for both, waiting and decoding
        let pool = if far && Pool::disk().limit < Pool::far().limit { Pool::far() } else { Pool::disk() };
        let shared = Arc::new(Shared {
            source,
            upload,
            notify,
            queue: Mutex::new(Queue { jobs: Vec::new(), running: NodeSet::default(), flow: far.then(|| Flow::new(pool.limit)) }),
            finished: Mutex::new(Vec::new()),
            busy: AtomicUsize::new(0),
            stop: AtomicBool::new(false),
        });
        Self {
            reader: shared.clone(),
            shared,
            pool,
            cache: NodeMap::default(),
            failed: NodeMap::default(),
            classes: [0; 256],
            counted: NodeSet::default(),
            frame: 0,
            bytes: 0,
            arrived: 0,
            gaps: Vec::new(),
            error: None,
        }
    }

    /// Takes over what the threads have read. True if there was something.
    pub fn collect(&mut self) -> bool {
        let finished = std::mem::take(&mut *lock(&self.shared.finished));
        let any = !finished.is_empty();
        for (key, result) in finished {
            match result {
                Ok(Some(loaded)) => {
                    self.failed.remove(&key);
                    if self.counted.insert(key) {
                        loaded.node.classes.iter().for_each(|&(c, n)| self.classes[c as usize] += n as u64);
                        if loaded.node.points.len() >= 2000 && self.gaps.len() < 1024 {
                            let promised = self.shared.source.info().root_spacing / (1u64 << key.level.clamp(0, 62)) as f64;
                            self.gaps.push((loaded.node.gap as f64 / promised.max(1e-9)) as f32);
                        }
                    }
                    let bytes = loaded.node.bytes();
                    self.arrived += 1;
                    self.bytes += bytes;
                    if let Some(old) = self.cache.insert(key, Entry { loaded, bytes, used: self.frame }) {
                        self.bytes -= old.bytes;
                    }
                }
                Ok(None) => {}
                Err(e) => {
                    let f = self.failed.entry(key).or_insert(Failure { tries: 0, last: Instant::now() });
                    f.last = Instant::now();
                    // the graphics card has told about it already
                    if !e.is::<CardFull>() {
                        f.tries += 1;
                        self.error = Some(format!("{e:#}"));
                    }
                }
            }
        }
        any
    }

    /// Starts a new frame: nodes asked for from now on count as used in it.
    pub fn next_frame(&mut self) {
        self.frame += 1;
    }

    /// A loaded node. It stays in memory at least as long as it is asked for in every frame.
    pub fn get(&mut self, key: &VoxelKey) -> Option<&Loaded<G>> {
        let e = self.cache.get_mut(key)?;
        e.used = self.frame;
        Some(&e.loaded)
    }

    pub fn peek(&self, key: &VoxelKey) -> Option<&Loaded<G>> {
        self.cache.get(key).map(|e| &e.loaded)
    }

    /// Replaces the list of wanted nodes and tree pages, most urgent first. What is no longer wanted is not read.
    pub fn want(&mut self, keys: impl Iterator<Item = VoxelKey>) {
        let now = Instant::now();
        let mut jobs: Vec<VoxelKey> = keys
            .filter(|k| {
                !self.cache.contains_key(k)
                    && self.failed.get(k).is_none_or(|f| f.tries < TRIES && now - f.last > RETRY_AFTER)
            })
            .collect();
        jobs.reverse();
        let mut q = lock(&self.shared.queue);
        jobs.retain(|k| !q.running.contains(k));
        q.jobs = jobs;
        let waiting = q.jobs.len();
        drop(q);
        if waiting > 0 {
            self.pool.call(self.reader.clone(), waiting);
        }
    }

    /// (nodes waiting, nodes being read)
    pub fn pending(&self) -> (usize, usize) {
        (lock(&self.shared.queue).jobs.len(), self.shared.busy.load(Ordering::Relaxed))
    }

    #[cfg(test)]
    pub fn is_idle(&self) -> bool {
        let q = lock(&self.shared.queue);
        q.jobs.is_empty() && q.running.is_empty() && lock(&self.shared.finished).is_empty()
    }

    /// Drops the nodes that were not used for the longest time.
    pub fn trim(&mut self, budget: usize) {
        if self.bytes <= budget {
            return;
        }
        let mut old: Vec<(u64, VoxelKey)> =
            self.cache.iter().filter(|(_, e)| e.used < self.frame).map(|(k, e)| (e.used, *k)).collect();
        old.sort_unstable();
        for (_, k) in old {
            if self.bytes <= budget {
                break;
            }
            if let Some(e) = self.cache.remove(&k) {
                self.bytes -= e.bytes;
            }
        }
    }

    pub fn bytes(&self) -> usize {
        self.bytes
    }

    pub fn len(&self) -> usize {
        self.cache.len()
    }

    /// True if the last attempt to read this node went wrong.
    pub fn has_failed(&self, key: &VoxelKey) -> bool {
        self.failed.contains_key(key)
    }

    /// Nodes that could not be read even after several attempts.
    pub fn lost(&self) -> usize {
        self.failed.values().filter(|f| f.tries >= TRIES).count()
    }
}

impl<G: Send + Sync + 'static> Drop for Stream<G> {
    fn drop(&mut self) {
        // a thread that is still reading for it, perhaps from a slow server, keeps what it needs
        self.shared.stop.store(true, Ordering::Relaxed);
        lock(&self.shared.queue).jobs.clear();
        self.pool.forget(&self.reader);
        give_back(std::mem::take(&mut self.cache));
    }
}

impl<G: Send + Sync> Reader for Shared<G> {
    fn is_done(&self) -> bool {
        let q = lock(&self.queue);
        self.stop.load(Ordering::Relaxed) || q.jobs.is_empty() || q.is_full()
    }

    fn step(&self) {
        let key = {
            let mut q = lock(&self.queue);
            if q.is_full() {
                return;
            }
            let Some(k) = q.jobs.pop() else { return };
            q.running.insert(k);
            k
        };
        self.busy.fetch_add(1, Ordering::Relaxed);
        let began = Instant::now();
        let read = || -> Result<Option<Loaded<G>>> {
            let is_page = self.source.tree().get(&key).is_some_and(|e| e.is_page());
            if is_page {
                self.source.load_page(key)?;
                return Ok(None);
            }
            let node = self.source.decode(key)?;
            let gpu = (self.upload)(&node)?;
            Ok(Some(Loaded { node, gpu }))
        };
        let result = catch_unwind(AssertUnwindSafe(read)).unwrap_or_else(|p| Err(anyhow!("Node {key:?} cannot be read: {}", text(&*p))));
        // first the result, then the end of the job: otherwise the node would be asked for once more in between
        lock(&self.finished).push((key, result));
        let mut q = lock(&self.queue);
        let full = q.is_full();
        q.running.remove(&key);
        if let Some(f) = q.flow.as_mut().filter(|_| full) {
            f.learn(began.elapsed().as_secs_f64());
        }
        drop(q);
        self.busy.fetch_sub(1, Ordering::Relaxed);
        if !self.stop.load(Ordering::Relaxed) {
            (self.notify)();
        }
    }
}

/// Does the same with all of them, in several threads, and keeps the order.
pub fn in_parallel<T: Sync, R: Send>(all: &[T], threads: usize, f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let next = AtomicUsize::new(0);
    let done: Mutex<Vec<(usize, R)>> = Mutex::new(Vec::with_capacity(all.len()));
    let work = || {
        while let Some((i, t)) = Some(next.fetch_add(1, Ordering::Relaxed)).and_then(|i| Some((i, all.get(i)?))) {
            let r = f(t);
            lock(&done).push((i, r));
        }
    };
    std::thread::scope(|s| {
        for _ in 1..threads.min(all.len()) {
            // if one can't be started, the others do the work
            let _ = std::thread::Builder::new().name(THREAD_NAME.into()).spawn_scoped(s, work);
        }
        work();
    });
    let mut done = done.into_inner().unwrap_or_else(|e| e.into_inner());
    done.sort_unstable_by_key(|d| d.0);
    done.into_iter().map(|d| d.1).collect()
}

fn text(panic: &(dyn Any + Send)) -> String {
    let own = panic.downcast_ref::<String>().cloned();
    own.or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_else(|| "unknown error".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::octree::{Aabb, HierarchyEntry};
    use crate::packed::{Attrs, PackedPoint};
    use crate::source::crs::Crs;
    use crate::source::location::Location;
    use crate::source::{CloudInfo, PointDetails, Tree};
    use glam::DVec3;
    use std::sync::{RwLock, RwLockReadGuard};

    struct Fake {
        info: CloudInfo,
        tree: RwLock<Tree>,
        reads: AtomicUsize,
        wait: Duration,
    }

    impl PointSource for Fake {
        fn info(&self) -> &CloudInfo {
            &self.info
        }
        fn tree(&self) -> RwLockReadGuard<'_, Tree> {
            self.tree.read().unwrap()
        }
        fn load_page(&self, key: VoxelKey) -> Result<()> {
            self.tree.write().unwrap().insert(key, HierarchyEntry { offset: 0, byte_size: 0, point_count: 3 });
            Ok(())
        }
        fn decode(&self, key: VoxelKey) -> Result<Arc<DecodedNode>> {
            self.reads.fetch_add(1, Ordering::Relaxed);
            std::thread::sleep(self.wait);
            match key.x {
                1 => anyhow::bail!("bad block"),
                2 => panic!("decoder bug"),
                _ => {}
            }
            let p = PackedPoint::new([1, 2, 3], Attrs { class: 7, ..Default::default() });
            Ok(Arc::new(DecodedNode::from_packed(key, DVec3::ZERO, 1.0, false, 0.0, vec![p; 100], true)))
        }
        fn details(&self, _: &DecodedNode, _: PackedPoint) -> Result<PointDetails> {
            unimplemented!()
        }
    }

    fn fake() -> Arc<Fake> {
        let b = Aabb::new(DVec3::ZERO, DVec3::ONE);
        let info = CloudInfo {
            location: Location::parse("x"),
            display_name: String::new(),
            format_label: String::new(),
            point_count: 0,
            thinned: 1,
            bounds: b,
            root: b,
            root_spacing: 1.0,
            has_rgb: false,
            has_lines: false,
            has_intensity: false,
            has_class: false,
            has_returns: false,
            crs: Crs::default(),
            file_size: 0,
            classes: None,
            notes: Vec::new(),
        };
        let mut tree = Tree::default();
        for x in 0..8 {
            tree.insert(key(x), HierarchyEntry { offset: 0, byte_size: 1, point_count: if x == 5 { -1 } else { 100 } });
        }
        Arc::new(Fake { info, tree: RwLock::new(tree), reads: AtomicUsize::new(0), wait: Duration::ZERO })
    }

    fn key(x: i32) -> VoxelKey {
        VoxelKey { level: 3, x, y: 0, z: 0 }
    }

    /// Nodes that a server answers in `delay` seconds, and the line has room for `rate` of them per second. Returns how many
    /// are asked for at once in the end, and how many come per second.
    fn over_a_line(delay: f64, rate: f64) -> (usize, f64) {
        let mut flow = Flow::new(32);
        let (mut now, mut free, mut count) = (0.0, 0.0f64, 0);
        // when each of them was asked for, and when it is here
        let mut running: Vec<(f64, f64)> = Vec::new();
        while count < 600 {
            while running.len() < flow.now {
                free = free.max(now) + 1.0 / rate;
                running.push((now, free + delay));
            }
            let next = (0..running.len()).min_by(|&a, &b| running[a].1.total_cmp(&running[b].1)).unwrap();
            let (asked, here) = running.swap_remove(next);
            now = here;
            flow.learn(here - asked);
            count += 1;
        }
        (flow.now, count as f64 / now)
    }

    #[test]
    fn a_slow_line_is_full_but_not_crowded() {
        // 100 Mbit/s and half a megabyte for a node
        let (at_once, rate) = over_a_line(0.002, 22.0);
        assert!((4..=11).contains(&at_once) && rate > 21.0, "{at_once} {rate}");
        // ten times as fast: more of them, and all that the line can do
        let (at_once, rate) = over_a_line(0.002, 220.0);
        assert!(at_once > 20 && rate > 200.0, "{at_once} {rate}");
        // a fast server at the other end of the world gets as many as before
        let (at_once, rate) = over_a_line(0.6, 500.0);
        assert!(at_once == 32 && rate > 38.0, "{at_once} {rate}");
    }

    #[test]
    fn a_server_gets_a_few_requests_at_first() {
        let mut source = Arc::into_inner(fake()).unwrap();
        source.info.location = Location::parse("https://example.com/x");
        source.wait = Duration::from_millis(20);
        let nodes = 60;
        for x in 0..nodes {
            source.tree.get_mut().unwrap().insert(key(x + 100), HierarchyEntry { offset: 0, byte_size: 1, point_count: 100 });
        }
        let mut s = Stream::new(Arc::new(source), Box::new(|_| Ok(())), Box::new(|| ()));
        s.want((0..nodes).map(|x| key(x + 100)));
        std::thread::sleep(Duration::from_millis(10));
        let (waiting, busy) = s.pending();
        assert!(busy <= Flow::FEWEST && waiting >= nodes as usize - Flow::FEWEST, "{waiting} {busy}");
        // nobody has to ask again for the others
        settle(&mut s);
        assert_eq!(s.len(), nodes as usize);
        assert!(lock(&s.shared.queue).flow.as_ref().unwrap().now > Flow::FEWEST);
    }

    fn settle(s: &mut Stream<()>) {
        while !s.is_idle() {
            std::thread::sleep(Duration::from_millis(2));
            s.collect();
        }
        s.collect();
    }

    #[test]
    fn reads_wanted_nodes_and_survives_bad_ones() {
        let source = fake();
        let mut s = Stream::new(source.clone(), Box::new(|_| Ok(())), Box::new(|| ()));
        s.next_frame();
        s.want((0..8).map(key));
        settle(&mut s);
        assert!(s.peek(&key(0)).is_some() && s.peek(&key(7)).is_some());
        assert!(s.peek(&key(1)).is_none() && s.peek(&key(2)).is_none());
        assert!(!source.tree()[&key(5)].is_page(), "the page has been read");
        assert_eq!(s.classes[7], 500);
        assert!(s.error.is_some());
        // failed nodes are not asked for again at once, loaded ones never
        let reads = source.reads.load(Ordering::Relaxed);
        s.want((0..5).map(key));
        settle(&mut s);
        assert_eq!(source.reads.load(Ordering::Relaxed), reads);
        // now that the page is known, its node can be read
        s.want([key(5)].into_iter());
        settle(&mut s);
        assert!(s.peek(&key(5)).is_some());
    }

    #[test]
    fn keeps_the_nodes_used_last() {
        let mut s = Stream::new(fake(), Box::new(|_| Ok(())), Box::new(|| ()));
        s.want([key(0), key(3), key(4), key(6)].into_iter());
        settle(&mut s);
        let one = s.bytes() / 4;
        for used in [6, 0, 4] {
            s.next_frame();
            s.get(&key(used));
        }
        s.trim(one * 2);
        assert_eq!((s.len(), s.bytes()), (2, one * 2));
        assert!(s.peek(&key(0)).is_some() && s.peek(&key(4)).is_some());
        // nodes of the current frame stay, whatever the limit is
        s.trim(0);
        assert!(s.len() == 1 && s.peek(&key(4)).is_some());
        // reading a node again doesn't count its classes twice
        let before = s.classes[7];
        s.want([key(3)].into_iter());
        settle(&mut s);
        assert_eq!(s.classes[7], before);
    }

    /// A cloud that tells how many threads work at the same time, over all of them.
    struct Slow {
        left: AtomicUsize,
        now: Arc<AtomicUsize>,
        most: Arc<AtomicUsize>,
        own: AtomicUsize,
    }

    impl Reader for Slow {
        fn is_done(&self) -> bool {
            self.left.load(Ordering::SeqCst) == 0
        }

        fn step(&self) {
            let mut left = self.left.load(Ordering::SeqCst);
            while let Err(n) = self.left.compare_exchange(left, left.saturating_sub(1), Ordering::SeqCst, Ordering::SeqCst) {
                left = n;
            }
            if left == 0 {
                return;
            }
            let n = self.now.fetch_add(1, Ordering::SeqCst) + 1;
            self.most.fetch_max(n, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(3));
            self.own.fetch_add(1, Ordering::SeqCst);
            self.now.fetch_sub(1, Ordering::SeqCst);
        }
    }

    #[test]
    fn many_clouds_share_the_threads() {
        static POOL: OnceLock<Pool> = OnceLock::new();
        // as on a computer with 24 processors
        let pool = POOL.get_or_init(|| Pool::new(23));
        let (now, most) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let clouds: Vec<Arc<Slow>> = (0..300)
            .map(|_| Arc::new(Slow { left: AtomicUsize::new(5), now: now.clone(), most: most.clone(), own: AtomicUsize::new(0) }))
            .collect();
        clouds.iter().for_each(|c| pool.call(c.clone(), 5));
        // nobody has to wait until all others are ready
        while clouds.iter().map(|c| c.own.load(Ordering::SeqCst)).sum::<usize>() < 450 {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(clouds.iter().filter(|c| c.own.load(Ordering::SeqCst) > 0).count() > 290);
        while clouds.iter().any(|c| c.own.load(Ordering::SeqCst) < 5) {
            std::thread::sleep(Duration::from_millis(2));
        }
        let most = most.load(Ordering::SeqCst);
        assert!((2..=23).contains(&most), "{most} at once");
        assert!(lock(&pool.state).threads <= 23);
        // clouds without work leave the row
        std::thread::sleep(Duration::from_millis(30));
        assert!(lock(&pool.state).row.is_empty());
        // and a thread that waits is used again
        let again = Arc::new(Slow { left: AtomicUsize::new(3), now, most: Arc::default(), own: AtomicUsize::new(0) });
        let before = lock(&pool.state).threads;
        pool.call(again.clone(), 3);
        while again.own.load(Ordering::SeqCst) < 3 {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(lock(&pool.state).threads <= before.max(3));
    }

    #[test]
    fn a_full_graphics_card_costs_no_attempt() {
        let full = Arc::new(AtomicBool::new(true));
        let card = full.clone();
        let upload = move |_: &DecodedNode| if card.load(Ordering::Relaxed) { Err(CardFull.into()) } else { Ok(()) };
        let mut s = Stream::new(fake(), Box::new(upload), Box::new(|| ()));
        s.want([key(0)].into_iter());
        settle(&mut s);
        assert!(s.peek(&key(0)).is_none() && s.has_failed(&key(0)));
        assert!(s.error.is_none() && s.lost() == 0 && s.failed[&key(0)].tries == 0);
        full.store(false, Ordering::Relaxed);
        s.failed.get_mut(&key(0)).unwrap().last -= RETRY_AFTER * 2;
        s.want([key(0)].into_iter());
        settle(&mut s);
        assert!(s.peek(&key(0)).is_some() && !s.has_failed(&key(0)));
    }
}
