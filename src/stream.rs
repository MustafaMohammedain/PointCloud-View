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
    /// Nobody waits for anything from it.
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

impl Pool {
    fn new(limit: usize) -> Self {
        Self { limit, state: Mutex::default(), wake: Condvar::new() }
    }

    /// For clouds on disks and in memory.
    fn disk() -> &'static Pool {
        static POOL: OnceLock<Pool> = OnceLock::new();
        POOL.get_or_init(|| Pool::new(cores().saturating_sub(1).max(1)))
    }

    /// For clouds on web servers. These threads mostly wait for the answer of a server that can be on the other side of the
    /// world, so their number has nothing to do with the processors. There are not more either: a server shouldn't get
    /// hundreds of requests at once from one visitor.
    fn web() -> &'static Pool {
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

#[derive(Default)]
struct Queue {
    /// Most urgent last.
    jobs: Vec<VoxelKey>,
    running: NodeSet,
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

pub struct Stream<G> {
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
    /// The last thing that went wrong, for the user.
    pub error: Option<String>,
}

impl<G: Send + Sync + 'static> Stream<G> {
    /// `upload` copies a node to the graphics card, `notify` is called when something has been read.
    pub fn new(source: Arc<dyn PointSource>, upload: Upload<G>, notify: Box<dyn Fn() + Send + Sync>) -> Self {
        let pool = if source.info().location.is_url() { Pool::web() } else { Pool::disk() };
        let shared = Arc::new(Shared {
            source,
            upload,
            notify,
            queue: Mutex::default(),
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
                    }
                    let bytes = loaded.node.bytes();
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

impl<G> Drop for Stream<G> {
    fn drop(&mut self) {
        // a thread that is still reading for it, perhaps from a slow server, keeps what it needs
        self.shared.stop.store(true, Ordering::Relaxed);
        lock(&self.shared.queue).jobs.clear();
        self.pool.forget(&self.reader);
    }
}

impl<G: Send + Sync> Reader for Shared<G> {
    fn is_done(&self) -> bool {
        self.stop.load(Ordering::Relaxed) || lock(&self.queue).jobs.is_empty()
    }

    fn step(&self) {
        let key = {
            let mut q = lock(&self.queue);
            let Some(k) = q.jobs.pop() else { return };
            q.running.insert(k);
            k
        };
        self.busy.fetch_add(1, Ordering::Relaxed);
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
        lock(&self.queue).running.remove(&key);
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
        Arc::new(Fake { info, tree: RwLock::new(tree), reads: AtomicUsize::new(0) })
    }

    fn key(x: i32) -> VoxelKey {
        VoxelKey { level: 3, x, y: 0, z: 0 }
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
