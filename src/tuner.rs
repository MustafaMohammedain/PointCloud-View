//! Finds out what this computer can do, and chooses from that how much is drawn.
//!
//! The graphics card tells how long it took for the points of a picture. A picture that stands still can take its time,
//! because it is made in steps. While the camera moves there is only a moment, so there may have to be fewer points.

use eframe::egui_wgpu::wgpu;

use crate::renderer::{Pace, Work, POINT_BYTES};
use crate::settings::{Detail, Settings};
use crate::system;

/// Milliseconds for the points of one picture in a movement.
const MOVING: f64 = 9.0;
/// The same if the user wants the finest picture.
const MOVING_HIGH: f64 = 20.0;
/// Milliseconds for the points of a picture that stands still, all of its steps together.
const STILL: f64 = 60.0;
/// The same if the user wants the finest picture.
const STILL_HIGH: f64 = 200.0;
/// Points that a picture has at least when it stands still, however slow the card is.
const LEAST_STILL: f64 = 3e6;
/// Without a clock on the card: a picture that takes more milliseconds has too many points to move smoothly.
const SLOW: f64 = 40.0;
/// With this distance between points, in pixels, a small cloud is drawn completely.
pub const ALL: f64 = 0.2;
/// Clouds with fewer points are always drawn completely, if the card can take it. On fast cards it is as many as they can
/// draw in a movement.
const SMALL: f64 = 12e6;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A card with its own memory.
    Card,
    /// Part of the processor. It shares the memory of the computer.
    Shared,
    /// No graphics hardware at all.
    Software,
}

/// What the computer has.
#[derive(Clone, Debug)]
pub struct Machine {
    pub kind: Kind,
    /// Memory for graphics in bytes, if it is known.
    pub card: Option<u64>,
    /// Memory of the computer in bytes.
    pub memory: u64,
}

impl Machine {
    /// Before anything is known about it.
    pub fn unknown() -> Self {
        Self { kind: Kind::Shared, card: None, memory: system::memory().0 }
    }

    pub fn of(adapter: &wgpu::Adapter) -> Self {
        let kind = match adapter.get_info().device_type {
            wgpu::DeviceType::DiscreteGpu => Kind::Card,
            wgpu::DeviceType::Cpu => Kind::Software,
            _ => Kind::Shared,
        };
        Self { kind, card: card_memory(adapter), memory: system::memory().0 }
    }

    /// Bytes for points in the memory of the card, which are kept once more in the memory of the computer.
    fn room(&self) -> f64 {
        let own = self.memory as f64;
        match self.kind {
            Kind::Card => (own * 0.3).min(self.card.unwrap_or(4 << 30) as f64 * 0.45),
            // both copies are in the same memory
            _ => own * 0.14,
        }
        .max(400e6)
    }

    /// The most that the user can choose for points, in megabytes.
    pub fn most_memory(&self) -> f64 {
        let own = self.memory as f64;
        let most = match self.kind {
            Kind::Card => (own * 0.6).min(self.card.unwrap_or(4 << 30) as f64 * 0.9),
            _ => own * 0.4,
        };
        (most / 1048576.0 / 512.0).round().max(2.0) * 512.0
    }

    /// The most points in one picture that the user can choose, in millions: as many as that memory holds.
    pub fn most_points(&self) -> f64 {
        (self.most_memory() * 1.048576 / POINT_BYTES as f64 / 10.0).round().max(5.0) * 10.0
    }

    /// Pixels of a picture for a file that fit beside the points.
    pub fn picture_pixels(&self) -> f64 {
        /// Bytes for each: the colours and depths of three passes.
        const PIXEL: f64 = 28.0;
        let room = match self.kind {
            Kind::Card => self.card.unwrap_or(4 << 30) as f64 * 0.15,
            _ => self.memory as f64 * 0.06,
        };
        room / PIXEL
    }

    /// The largest distance between points in a movement, in pixels. However long a picture takes, it has to show what is
    /// there. Fewer points would not even help: the fewer there are, the larger they have to be, and large points cost
    /// more time than many.
    fn coarsest(&self) -> f64 {
        match self.kind {
            Kind::Card => 3.5,
            Kind::Shared => 5.0,
            Kind::Software => 9.0,
        }
    }

    /// A guess until something has been measured.
    fn pace(&self) -> (f64, f64) {
        match self.kind {
            Kind::Card => (0.35, 1.2),
            Kind::Shared => (2.0, 6.0),
            Kind::Software => (60.0, 250.0),
        }
    }
}

/// The largest part of the memory that belongs to the card.
fn card_memory(adapter: &wgpu::Adapter) -> Option<u64> {
    /// VK_MEMORY_HEAP_DEVICE_LOCAL_BIT
    const LOCAL: u32 = 1;
    // Only asks for a description. The adapter lives as long as the call.
    let heaps = unsafe {
        adapter.as_hal::<wgpu::hal::api::Vulkan, _, _>(|a| {
            let a = a?;
            Some(a.shared_instance().raw_instance().get_physical_device_memory_properties(a.raw_physical_device()))
        })
    }?;
    let used = &heaps.memory_heaps[..(heaps.memory_heap_count as usize).min(heaps.memory_heaps.len())];
    used.iter().filter(|h| h.flags.as_raw() & LOCAL != 0).map(|h| h.size).max()
}

/// How much is drawn.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct Amount {
    /// Points in one picture.
    pub points: usize,
    /// Points of the nodes that the picture is made of, drawn or not.
    pub held: usize,
    /// Distance between points that is aimed for, in pixels of the screen.
    pub spacing: f64,
    /// Bytes of points kept in memory.
    pub memory: usize,
}

/// What is known about the open clouds.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct Load {
    pub points: u64,
    /// At least one of them comes from a web server or a network drive.
    pub remote: bool,
    /// All of them are in memory anyway.
    pub in_memory: bool,
}

pub struct Tuner {
    pub machine: Machine,
    /// Milliseconds per million dots and discs.
    pace: (f64, f64),
    /// The speed of dots that the limits are worked out from. It only follows large changes: with every little one, the
    /// picture would have to be made again.
    steady: f64,
    /// Pictures that were measured.
    pub measured: u32,
    /// The speed of dots has been measured, and is not only a guess from that of discs.
    dots_known: bool,
    /// Milliseconds that the card needs after the points, to close gaps and for the light. Depends on the size of the window.
    after: f64,
    /// Milliseconds between two pictures of the screen.
    period: f64,
    /// Distance between points in the next picture of a movement, in pixels.
    moving: f64,
    /// Without a clock: share of the points that can be drawn while the camera moves.
    quality: f64,
    was_slow: bool,
    /// Share of the room for points that is really used. It shrinks when the card turns out to be full.
    used: f64,
}

impl Tuner {
    pub fn new(machine: Machine) -> Self {
        let pace = machine.pace();
        Self { machine, pace, steady: pace.0, measured: 0, dots_known: false, after: 0.0, period: 1000.0 / 60.0, moving: 1.0, quality: 1.0, was_slow: false, used: 1.0 }
    }

    /// The card needed `ms` for a pass.
    pub fn learn(&mut self, work: Work, ms: f64) {
        let expected = self.time(work);
        // a short pass with hardly any points only measures the start of a pass
        if work.dots + work.discs < 200_000 && ms < 5.0 || expected <= 0.0 {
            return;
        }
        self.measured = self.measured.saturating_add(1);
        // a single measurement can be an accident, but the first one is better than the guess
        let speed = if self.measured < 4 { 0.8 } else { 0.25 };
        let off = (ms / expected).clamp(0.1, 10.0);
        let share = work.dots as f64 * self.pace.0 * 1e-6 / expected;
        // Pictures with the same mixture say nothing about how it is divided. On all cards that were measured, a small
        // disc costs three to ten times as much as a dot. Large ones cost much more, so they say nothing about dots.
        if share > 0.5 {
            self.dots_known = true;
            self.pace.0 = (self.pace.0 * off.powf(speed * share)).clamp(0.005, 2000.0);
            self.pace.1 = (self.pace.1 * off.powf(speed * (1.0 - share))).clamp(self.pace.0 * 2.0, self.pace.0 * 12.0);
        } else {
            self.pace.1 = (self.pace.1 * off.powf(speed)).clamp(0.01, 5000.0);
            // the card has become faster since dots were measured
            self.pace.0 = self.pace.0.min(self.pace.1 / 2.0);
            if !self.dots_known {
                self.pace.0 = self.pace.0.clamp(self.pace.1 / 12.0, self.pace.1 / 2.0);
            }
        }
        if self.measured >= 6 && !(0.6..1.7).contains(&(self.pace.0 / self.steady)) {
            self.steady = self.pace.0;
        }
    }

    /// The card needed `ms` for what comes after the points.
    pub fn learn_after(&mut self, ms: f64) {
        self.after = if self.after == 0.0 { ms } else { self.after * 0.8 + ms * 0.2 };
    }

    /// The screen shows a new picture every `ms`.
    pub fn follow_screen(&mut self, ms: f64) {
        self.period = ms;
    }

    /// Milliseconds for the points of a picture in a movement. All of it has to be ready before the screen wants the next
    /// one. On a very fast screen that would leave hardly any points, so there it is every second one.
    fn room_to_move(&self, wish: f64) -> f64 {
        let each = if self.period < 9.0 { 2.0 } else { 1.0 };
        (self.period * each * 0.85 - self.after).clamp(3.0, wish)
    }

    /// Milliseconds that the card needs for a whole picture with this much work.
    pub fn whole(&self, w: Work) -> f64 {
        self.time(w) + self.after
    }

    /// The memory of the card is full although there should be room. Other programs use it as well.
    pub fn less_room(&mut self) {
        self.used = (self.used * 0.6).max(0.05);
    }

    /// Milliseconds for this much work.
    pub fn time(&self, w: Work) -> f64 {
        (w.dots as f64 * self.pace.0 + w.discs as f64 * self.pace.1) * 1e-6
    }

    /// For the renderer. A step of a still picture takes about as long as a picture in a movement.
    pub fn pace(&self) -> Pace {
        Pace { dots: self.pace.0, discs: self.pace.1, step: MOVING }
    }

    /// What is drawn when nothing moves.
    pub fn amount(&self, settings: &Settings, load: &Load) -> Amount {
        // what comes from a server is worth keeping; what is in memory already is made again in a moment
        let kept = if load.remote { 1.3 } else if load.in_memory { 0.6 } else { 1.0 };
        // the rest is for what lies around the picture and is needed next
        let fits = |room: f64| room / POINT_BYTES as f64 * 0.6;
        let highest = settings.detail == Detail::Highest;
        let spacing: f64 = match (settings.detail, self.machine.kind) {
            (Detail::Own, _) => {
                let memory = settings.memory.min(self.machine.most_memory()) * 1048576.0;
                return Amount { points: (settings.budget * 1e6) as usize, held: (memory / POINT_BYTES as f64 * 0.9) as usize, spacing: settings.spacing, memory: memory as usize };
            }
            // A little more than one for every pixel, as they lie at random. Over a network it is not worth to wait for them.
            (Detail::Auto, Kind::Card) => if load.remote { 1.0 } else { 0.7 },
            (Detail::Auto, Kind::Shared) => 1.0,
            (Detail::Highest, Kind::Card) => 0.4,
            (Detail::Highest, Kind::Shared) => 0.6,
            (_, Kind::Software) => 2.0,
        };
        let room = self.machine.room() * self.used * if highest { 1.4 } else { 1.0 };
        let held = fits(room);
        let points = (if highest { STILL_HIGH } else { STILL } / self.steady * 1e6).max(LEAST_STILL).min(held);
        // everything there is, if it is not much
        let small = SMALL.max(MOVING / self.steady * 1e6);
        let all = load.points as f64 <= small.min(points);
        Amount { points: points as usize, held: held as usize, spacing: if all { spacing.min(ALL) } else { spacing }, memory: (room * kept) as usize }
    }

    /// The distance between points for the next picture while the camera moves, if it is `rest` when nothing does. `last` is
    /// what the last picture had; `began` is true for the first one of a movement.
    pub fn moving_spacing(&mut self, settings: &Settings, rest: f64, last: Work, began: bool) -> f64 {
        let target = if settings.detail == Detail::Highest { MOVING_HIGH } else { self.room_to_move(MOVING) };
        let most = rest.max(self.machine.coarsest());
        if self.measured == 0 {
            // only the time between pictures is known
            return (rest / self.quality.sqrt()).min(most);
        }
        // twice the distance means a quarter of the points
        let off = (self.time(last) / target).sqrt();
        if began {
            self.moving = rest * off;
        } else if off > 1.12 {
            self.moving *= off.min(1.3);
        } else if off < 0.75 {
            self.moving *= off.max(0.85);
        }
        self.moving = self.moving.clamp(rest, most);
        self.moving
    }

    /// Without a clock: the share of the points for the next picture, if the last one took `ms` from start to start.
    pub fn follow(&mut self, ms: f64) {
        self.quality = adjusted(self.quality, ms, self.was_slow);
        self.was_slow = ms > SLOW;
    }

}

/// The share of the detail for the next picture, if the last one took `ms`.
fn adjusted(quality: f64, ms: f64, slow_again: bool) -> f64 {
    if ms > SLOW {
        // a single slow picture can be an accident
        let least = if slow_again { 0.1 } else { 0.5 };
        (quality * (36.0 / ms).max(least)).max(0.04)
    } else if ms < 24.0 {
        (quality * 1.06).min(1.0)
    } else {
        quality
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn machine(kind: Kind, card: u64, memory: u64) -> Machine {
        Machine { kind, card: Some(card << 30), memory: memory << 30 }
    }

    #[test]
    fn learns_the_speed_of_the_card() {
        let mut t = Tuner::new(machine(Kind::Card, 8, 32));
        // 0.2 ms per million dots and 1.7 ms per million discs
        let real = |w: Work| (w.dots as f64 * 0.2 + w.discs as f64 * 1.7) * 1e-6;
        for i in 0..60u64 {
            let w = Work { dots: 20_000_000 + i % 7 * 1_000_000, discs: i % 5 * 1_500_000 };
            t.learn(w, real(w));
        }
        for w in [Work { dots: 30_000_000, discs: 0 }, Work { dots: 0, discs: 4_000_000 }] {
            let off = t.time(w) / real(w);
            assert!((0.7..1.4).contains(&off), "{w:?}: {off}");
        }
        // always the same mixture on a much slower card
        let mut t = Tuner::new(machine(Kind::Shared, 4, 8));
        let w = Work { dots: 1_500_000, discs: 900_000 };
        (0..40).for_each(|_| t.learn(w, 700.0));
        assert!((t.time(w) / 700.0 - 1.0).abs() < 0.05 && (2.0..=12.0).contains(&(t.pace.1 / t.pace.0)), "{:?}", t.pace);
        // hardly any points: that is not the speed of drawing them
        let before = t.pace;
        t.learn(Work { dots: 1000, discs: 0 }, 3.0);
        assert_eq!(t.pace, before);
    }

    /// A picture of a scene with `all` points at a distance of one pixel, on a card that needs 1 ms for a million dots and
    /// 2.5 ms for small discs. `large` are the milliseconds for discs that cover the whole picture several times, which
    /// they do where points are far apart.
    fn picture(all: f64, spacing: f64, large: f64) -> (Work, f64) {
        let n = all / (spacing * spacing);
        let work = if spacing < 1.5 { Work { dots: n as u64, discs: 0 } } else { Work { dots: 0, discs: n as u64 } };
        let ms = if spacing < 1.5 { n * 1e-6 } else { n * 2.5e-6 + large };
        (work, ms)
    }

    #[test]
    fn movements_stay_smooth_and_as_fine_as_possible() {
        let settings = Settings::default();
        // a picture that is fast enough stays as it is
        let mut t = Tuner::new(machine(Kind::Card, 8, 32));
        let still = Work { dots: 20_000_000, discs: 0 };
        t.learn(still, 7.0);
        assert_eq!(t.moving_spacing(&settings, 1.0, still, true), 1.0);
        // one with more points gets as many as the card can take
        let mut t = Tuner::new(machine(Kind::Card, 8, 32));
        let (mut last, mut ms) = picture(40e6, 1.0, 0.0);
        let mut times = Vec::new();
        for i in 0..40 {
            t.learn(last, ms);
            let spacing = t.moving_spacing(&settings, 1.0, last, i == 0);
            (last, ms) = picture(40e6, spacing, 0.0);
            times.push(ms);
        }
        assert!(times[8..].iter().all(|ms| (4.0..14.0).contains(ms)), "{times:?}");
    }

    #[test]
    fn large_points_do_not_make_the_picture_coarser_and_coarser() {
        let settings = Settings::default();
        let big = Load { points: 1_000_000_000, ..Default::default() };
        let mut t = Tuner::new(machine(Kind::Card, 8, 32));
        let rest = picture(27e6, 1.0, 0.0);
        (0..20).for_each(|_| t.learn(rest.0, rest.1));
        let before = t.amount(&settings, &big);
        for movement in 0..5 {
            let mut last = rest;
            for i in 0..100 {
                let spacing = t.moving_spacing(&settings, 1.0, last.0, i == 0);
                assert!((1.0..=3.5).contains(&spacing), "{movement} {i}: {spacing}");
                // large points alone take longer than there is time
                last = picture(27e6, spacing, 25.0);
                t.learn(last.0, last.1);
            }
            assert!(last.0.discs > 2_000_000, "{last:?}");
            // and they say nothing about a picture that stands still
            assert_eq!(t.amount(&settings, &big), before);
            assert!((0.7..1.4).contains(&t.pace.0), "{:?}", t.pace);
        }
    }

    #[test]
    fn the_amount_fits_the_computer_and_the_cloud() {
        let mut s = Settings::default();
        let big = Load { points: 1_000_000_000, ..Default::default() };
        let strong = Tuner::new(machine(Kind::Card, 16, 64)).amount(&s, &big);
        let weak = Tuner::new(machine(Kind::Shared, 4, 8)).amount(&s, &big);
        assert!(strong.points > weak.points && strong.memory > weak.memory && strong.spacing <= weak.spacing);
        assert!(weak.memory as u64 <= 8 << 30 >> 2);
        // the numbers grow with the computer, and there is no end to it
        let monster = Tuner::new(machine(Kind::Card, 96, 1024)).amount(&s, &big);
        assert!(monster.memory > 40 << 30 && monster.held > 1_500_000_000, "{monster:?}");
        assert!(machine(Kind::Card, 96, 1024).most_points() > 5000.0 && machine(Kind::Shared, 4, 8).most_points() < 300.0);
        // a small cloud is drawn completely
        let small = Tuner::new(machine(Kind::Card, 16, 64)).amount(&s, &Load { points: 3_000_000, ..Default::default() });
        assert!(small.spacing < strong.spacing);
        s.detail = Detail::Highest;
        assert!(Tuner::new(machine(Kind::Card, 16, 64)).amount(&s, &big).spacing < strong.spacing);
        s.detail = Detail::Own;
        (s.budget, s.spacing, s.memory) = (5.0, 2.0, 1024.0);
        let own = Tuner::new(machine(Kind::Card, 16, 64)).amount(&s, &big);
        assert_eq!((own.points, own.spacing, own.memory), (5_000_000, 2.0, 1 << 30));
        // a number from a larger computer
        s.memory = 1e6;
        assert!(Tuner::new(machine(Kind::Card, 4, 16)).amount(&s, &big).memory < 4 << 30);
    }

    #[test]
    fn limits_follow_the_measured_speed_but_not_every_measurement() {
        let s = Settings::default();
        let big = Load { points: 1_000_000_000, ..Default::default() };
        let mut t = Tuner::new(machine(Kind::Card, 48, 256));
        let first = t.amount(&s, &big);
        let w = Work { dots: 20_000_000, discs: 0 };
        // a little faster and slower than the guess
        for i in 0..40 {
            t.learn(w, 7.0 * (0.85 + 0.3 * (i % 2) as f64));
            assert_eq!(t.amount(&s, &big), first);
        }
        // a card that is five times as fast
        (0..60).for_each(|_| t.learn(w, 1.4));
        let fast = t.amount(&s, &big);
        assert!(fast.points as f64 > first.points as f64 * 2.5, "{first:?} {fast:?}");
        // it also draws larger clouds completely
        assert!(t.amount(&s, &Load { points: 80_000_000, ..Default::default() }).spacing < 0.5);
        assert!(Tuner::new(machine(Kind::Card, 48, 256)).amount(&s, &Load { points: 80_000_000, ..Default::default() }).spacing > 0.6);
    }

    #[test]
    fn without_a_clock_detail_follows_the_time_between_pictures() {
        // a card that needs 900 ms for all points gets smooth within a few pictures, and stays there
        let mut q = 1.0;
        let mut times = Vec::new();
        for _ in 0..30 {
            let ms = 900.0 * q;
            q = adjusted(q, ms, times.last().is_some_and(|t| *t > SLOW));
            times.push(ms);
        }
        assert!(times[3] < 60.0, "{times:?}");
        assert!(times[10..].iter().all(|t| (15.0..45.0).contains(t)), "{times:?}");
        // a single hiccup costs half the detail at most, and it comes back
        let mut q = adjusted(1.0, 700.0, false);
        assert_eq!(q, 0.5);
        for _ in 0..15 {
            q = adjusted(q, 16.7, false);
        }
        assert_eq!(q, 1.0);
        assert_eq!(adjusted(0.3, 30.0, false), 0.3);
    }
}
