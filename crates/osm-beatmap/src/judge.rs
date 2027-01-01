//! Replay-driven osu!standard judging: hit-test, results, combo, ScoreV1, HP (incl. drain calibration), ported from stable
//! (NOTES.md "Standard hit-test / judging" + "HP change per hit result" + "Standard-mode HP drain"):
//! click routing, gating, circle windows, result handler,
//! slider tracking, spinner, drain.
//! Stepping is 1 ms of song time. Replay playback follows: clicks on a rising edge of any of the 4 key bits at
//! the frame's time and position, the cursor lerps between frames; spinners score on every new frame, as in stable's playback.
//! old (<v8) break length and mania/taiko/catch are not modelled. Replay frames sharing a ms each get their own step.
use crate::{
    catch,
    difficulty::{self, difficulty_range as range},
    mania, score,
    slider::SliderInfo,
    stacking, taiko, Beatmap, Kind,
};

#[path = "judge_lazer.rs"]
pub mod lazer;

pub const MISS: i32 = -131072;
pub const TICK_MISS: i32 = -262144;
pub const END_MISS: i32 = -524288;
pub const H50: i32 = 256;
pub const H100: i32 = 512;
pub const H300: i32 = 1024;
pub const TICK: i32 = 8;
/// slider head and repeats
pub const HEAD: i32 = 64;
pub const SLIDER_END: i32 = 128;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Input {
    pub t: i32,
    pub x: f32,
    pub y: f32,
    pub keys: i32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Part {
    Circle,
    Head,
    Tick,
    Repeat,
    End,
    Final,
    Spin,
    /// an osu!catch object's result (`obj` indexes the play's catch objects)
    Catch,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Event {
    pub t: i32,
    pub obj: usize,
    pub part: Part,
    /// stable result code (with geki/katu bits for combo ends)
    pub code: i32,
    pub pos: (f32, f32),
    /// totals after this event
    pub score: i32,
    pub combo: i32,
    pub hp: f64,
    pub n300: i32,
    pub n100: i32,
    pub n50: i32,
    pub miss: i32,
    /// gekis / katus so far (osu!: 1028 / 514 + 1026 results; mania: 320s / 200s)
    pub geki: i32,
    pub katu: i32,
    /// index of the game update that produced it (several updates can share a millisecond)
    pub update: u32,
    /// the cursor (playfield coordinates) where a click judged a circle or slider head; None for everything else
    pub aim: Option<(f32, f32)>,
}

/// `items` (a list that only grows) through `sh`, the handle the last snapshot got its view from.
fn share<T: Copy>(sh: &mut crate::shared::Shared<T>, items: &[T]) -> crate::shared::Shared<T> {
    if items.len() < sh.len() {
        *sh = Default::default()
    }
    let have = sh.len();
    sh.extend_from_slice(&items[have..]);
    sh.clone()
}

#[derive(Debug, Clone)]
pub struct Judged {
    /// shared between a live play's snapshots: a new result is added in place, the earlier snapshots keep seeing theirs
    pub events: crate::shared::Shared<Event>,
    pub inputs: Vec<Input>,
    /// how many of the play's first frames `inputs` leaves out (`Session::snapshot_after`; 0: it has them all)
    pub inputs_from: usize,
    /// HP per ms while drain is active
    pub drain_rate: f64,
    drain: Vec<(i32, i32, f64)>,
    pub fail: Option<i32>,
    /// per slider: spans (obj, from, to) during which the follow circle is active (ball tracked), ended ones shared like `events`,
    /// and the ones still tracking (`follow_spans` has both)
    follow: std::sync::Arc<Vec<(usize, i32, i32)>>,
    follow_open: Vec<(usize, i32, i32)>,
    /// per-frame spinner state, ordered by time (shared like `events`)
    pub spins: crate::shared::Shared<SpinSample>,
    /// (obj, time) of each blocked click on a circle (notelock / too early): stable shakes the circle
    pub shakes: std::sync::Arc<Vec<(usize, i32)>>,
    /// eased display HP per update frame: (song time, value, the HP the bar's look (tint, knob) follows)
    disp: Vec<(i32, f32, f32)>,
    /// knob bumps of the intro fill: (start, end) song times of each 1.2 -> 0.8 scale tween
    pub fill_pulses: Vec<(i32, i32)>,
    /// song times of Easy's recoveries (HP hit 0 with a life left: +160 HP instead of failing)
    pub recoveries: std::sync::Arc<Vec<i32>>,
    /// a mania play's stage state (None: osu!)
    pub mania: Option<std::sync::Arc<mania::judge::ManiaPlay>>,
    /// a catch play's playfield state (None: osu! / mania)
    pub catch: Option<std::sync::Arc<catch::judge::CatchPlay>>,
    /// a taiko play's playfield state (None: the other modes)
    pub taiko: Option<std::sync::Arc<taiko::judge::TaikoPlay>>,
    /// per object (osu!: the map's, mania: the notes, catch: its objects) the HP a perfect play has after it (stable's `MaxHp`): the
    /// ranking graph plots HP over it
    pub max_hp: std::sync::Arc<Vec<f64>>,
    key_spans: std::sync::Arc<[Vec<(i32, i32)>; 4]>,
    /// a Target Practice play's hits (None: not one)
    pub target: Option<std::sync::Arc<Vec<TargetHit>>>,
    /// a play under osu!(lazer)'s rules (the Lazer mod): its accuracy per event and result counts (None: stable's rules)
    pub lazer: Option<std::sync::Arc<lazer::LazerPlay>>,
}

/// A Target Practice hit: how close to the centre it was and the five pieces the circle breaks into.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TargetHit {
    pub t: i32,
    pub obj: usize,
    /// cursor − circle centre (osu!px), and 1 − its length / the radius
    pub offset: (f32, f32),
    pub accuracy: f32,
    /// the accuracies summed so far (stable's position total: the play's accuracy is it over the objects judged)
    pub total: f32,
    /// the pieces' rotation (rad) and their speeds (osu!px / s)
    pub rotation: f32,
    pub pieces: [(f32, f32); 5],
}

/// A Target Practice play inside the std judge: the generator's random state (the pieces draw from it, hit by hit), the hits, and
/// when a miss ended the play (without No Fail stable goes to the results at the first miss).
#[derive(Clone)]
struct TargetRun {
    rng: crate::random::Random,
    hits: std::sync::Arc<Vec<TargetHit>>,
    ended: Option<i32>,
    timing: Vec<crate::TimingPoint>,
}

/// how far behind the judged time (song ms) a live display resumes from: results land up to a step behind the clock
const DISP_HORIZON: i32 = 1000;

/// The display easing's running state (`Judged::build_display_cached`).
#[derive(Clone, Copy)]
struct DispState {
    disp: f64,
    fill_on: bool,
    recovering: bool,
    look: f64,
    pulse_end: f64,
    t: f64,
    prev: f64,
    real: f64,
}

/// Where a live play's display easing resumes: the state after the frames `out` (the last of them) and `pulses`, valid for the
/// same arguments (`key`) while no result / recovery past the counted ones, nor a fail, lies at or before it.
#[derive(Default)]
struct DispCache {
    key: Option<(i32, bool, i32, bool, usize)>,
    st: DispState,
    out: Vec<(i32, f32, f32)>,
    pulses: Vec<(i32, i32)>,
    events: usize,
    recoveries: usize,
    fail: Option<i32>,
}

impl Default for DispState {
    fn default() -> Self {
        Self {
            disp: 0.0,
            fill_on: false,
            recovering: false,
            look: 200.0,
            pulse_end: f64::MIN,
            t: 0.0,
            prev: 0.0,
            real: 0.0,
        }
    }
}

/// real-time frame length of the eased HP display (stable's = frame ms / 16.667)
const FRAME: f64 = 1000.0 / 60.0;

/// GameBase's 60 Hz flag: true on the first update 16.67 ms after the last tick, which stays on its grid unless the game stalled over
/// 500 ms. `tick` once per update with the game clock (ms).
#[derive(Default, Clone, Copy, Debug)]
pub struct SixtyClock {
    last: Option<f64>,
}

impl SixtyClock {
    pub fn tick(&mut self, now: f64) -> bool {
        self.update(now, false, false)
    }

    /// `tick` with stable's exceptions: the grid is kept (no 500 ms restart) while sliding, spinning or watching a replay / auto
    /// (`keep_grid`), and restarts at every tick while the window is minimized or unfocused (`unfocused`: then every update ticks).
    pub fn update(&mut self, now: f64, keep_grid: bool, unfocused: bool) -> bool {
        match self.last {
            None => {
                self.last = Some(now);
                true
            }
            Some(s) if now - s >= FRAME => {
                let len = now - s;
                self.last = Some(if !keep_grid && (unfocused || len > 500.0) {
                    now - FRAME
                } else {
                    now - (len - FRAME)
                });
                true
            }
            Some(_) => false,
        }
    }
}

/// Combo bursts from the combo after each game update (`update_combos`): (time, combo at the burst). Player's draw checks once per
/// frame: a milestone combo (30, 60, then every multiple of 50 from 100) above the last burst's combo (reset to 0 while the combo
/// is 0) sets the pending flag; it fires on the first frame no spinner is the current object and the combo counter shows ≥ 29,
/// recording the combo as the last burst's. The counter shows the combo, except after a break: it counts down from the old combo
/// one per 60 Hz frame (`time_rate` song ms per real ms). `spinners`: [from, to) spans in which a spinner is the current object.
pub fn combo_bursts(
    combos: impl IntoIterator<Item = (i32, i32)>,
    spinners: &[(i32, i32)],
    time_rate: f64,
) -> Vec<(i32, i32)> {
    let free = |mut t: i32| {
        while let Some(s) = spinners.iter().find(|s| (s.0..s.1).contains(&t)) {
            t = s.1
        }
        t
    };
    let (mut last, mut combo, mut pending, mut out) = (0, 0, None::<i32>, vec![]);
    // where the shown counter started counting down after a break: (time, value)
    let mut countdown = (0, 0);
    let shown = |combo: i32, f: i32, (t0, from): (i32, i32)| {
        if combo > 0 {
            combo
        } else {
            (from - ((f - t0) as f64 / (FRAME * time_rate)).floor() as i32).max(0)
        }
    };
    // a sentinel flushes a burst still pending after the last update
    for (t, c) in combos.into_iter().chain([(i32::MAX, -1)]) {
        if let Some(p) = pending {
            let f = free(p);
            if f < t {
                if shown(combo, f, countdown) >= 29 {
                    out.push((f, combo));
                    last = combo;
                    pending = None
                } else {
                    pending = Some(t)
                }
            }
        }
        if c < 0 {
            break;
        }
        if c == 0 && combo > 0 {
            countdown = (t, combo)
        }
        combo = c;
        if c == 0 {
            last = 0
        }
        if (c == 30 || c == 60 || c > 99 && c % 50 == 0) && last < c && pending.is_none() {
            pending = Some(t)
        }
    }
    out
}

/// `combo_bursts` for osu!mania, whose milestone is 100 combo past the hundred of its last burst (reset by a combo break): a burst records
/// the combo and moves that mark to the combo rounded down to its hundred.
pub fn combo_bursts_mania(
    combos: impl IntoIterator<Item = (i32, i32)>,
    time_rate: f64,
) -> Vec<(i32, i32)> {
    let (mut last, mut mark, mut combo, mut pending, mut out) = (0, 0, 0, None::<i32>, vec![]);
    let mut countdown = (0, 0);
    let shown = |combo: i32, f: i32, (t0, from): (i32, i32)| {
        if combo > 0 {
            combo
        } else {
            (from - ((f - t0) as f64 / (FRAME * time_rate)).floor() as i32).max(0)
        }
    };
    for (t, c) in combos.into_iter().chain([(i32::MAX, -1)]) {
        if let Some(p) = pending {
            if p < t {
                if shown(combo, p, countdown) >= 29 {
                    out.push((p, combo));
                    last = combo;
                    mark = combo - combo % 100;
                    pending = None
                } else {
                    pending = Some(t)
                }
            }
        }
        if c < 0 {
            break;
        }
        if c == 0 && combo > 0 {
            countdown = (t, combo);
            mark = 0
        }
        combo = c;
        if c == 0 {
            last = 0
        }
        if c - mark >= 100 && last < c && pending.is_none() {
            pending = Some(t)
        }
    }
    out
}

/// The combo after each game update (stable's draw sees only that): the last event of each update.
pub fn update_combos(events: &[Event]) -> impl Iterator<Item = (i32, i32)> + '_ {
    events
        .iter()
        .enumerate()
        .filter(|(i, e)| events.get(i + 1).is_none_or(|n| n.update != e.update))
        .map(|(_, e)| (e.t, e.combo))
}

/// When a spinner is Player's current object, [from, to): the current object is the first slider / spinner (in start order)
/// that has started and is not judged yet. A slider is judged at its end, a spinner one ms after, so a spinner is current from its
/// start (or once every earlier slider / spinner is done) through end + 1.
pub fn spinner_spans(bm: &Beatmap) -> Vec<(i32, i32)> {
    let mut busy = i32::MIN;
    let mut out = vec![];
    for (i, h) in bm.hit_objects.iter().enumerate() {
        let last = match h.kind {
            Kind::Circle => continue,
            Kind::Slider { .. } => match crate::slider::SliderInfo::new(bm, i) {
                Some(s) => s.end_time,
                None => continue,
            },
            Kind::Spinner { end_time } => end_time + 1,
            Kind::Hold { end_time } => end_time,
        };
        // objects with no length are never the current object
        if last == h.time || matches!(h.kind, Kind::Spinner { end_time } if end_time == h.time) {
            continue;
        }
        if matches!(h.kind, Kind::Spinner { .. }) {
            let from = h.time.max(busy.saturating_add(1));
            if from <= last {
                out.push((from, last + 1))
            }
        }
        busy = busy.max(last);
    }
    out
}

impl Judged {
    pub fn combo_bursts(&self, spinners: &[(i32, i32)], time_rate: f64) -> Vec<(i32, i32)> {
        combo_bursts(update_combos(&self.events), spinners, time_rate)
    }
    fn last(&self, t: i32) -> Option<&Event> {
        self.events
            .partition_point(|e| e.t <= t)
            .checked_sub(1)
            .map(|i| &self.events[i])
    }
    pub fn score_at(&self, t: i32) -> i32 {
        self.last(t).map_or(0, |e| e.score)
    }
    /// (combo, time of the last event)
    pub fn combo_at(&self, t: i32) -> (i32, i32) {
        self.last(t).map_or((0, i32::MIN), |e| (e.combo, e.t))
    }
    /// accuracy in percent (100 with nothing judged yet)
    pub fn accuracy_at(&self, t: i32) -> f64 {
        if self.target.is_some() {
            return self
                .last(t)
                .map_or(100.0, |e| self.target_accuracy(e) as f64 * 100.0);
        }
        if let Some(l) = &self.lazer {
            return self
                .events
                .partition_point(|e| e.t <= t)
                .checked_sub(1)
                .and_then(|i| l.accuracy.get(i))
                .map_or(100.0, |a| a * 100.0);
        }
        if let Some(m) = &self.mania {
            return self
                .last(t)
                .map_or(100.0, |e| mania::judge::accuracy(e, m.v2));
        }
        if self.catch.is_some() {
            return self
                .last(t)
                .map_or(100.0, |e| catch::judge::accuracy(e) * 100.0);
        }
        // (taiko's accuracy is 0 until something is judged)
        if self.taiko.is_some() {
            return self
                .last(t)
                .map_or(0.0, |e| taiko::judge::accuracy(e) * 100.0);
        }
        self.last(t).map_or(100.0, |e| {
            let total = e.n300 + e.n100 + e.n50 + e.miss;
            if total == 0 {
                100.0
            } else {
                score::accuracy(e.n300, e.n100, e.n50, e.miss) as f64 * 100.0
            }
        })
    }
    /// Target Practice's accuracy as of event `e`: the hits' accuracies summed over the objects judged (single precision).
    pub fn target_accuracy(&self, e: &Event) -> f32 {
        let hits = self.target.as_deref().map_or(&[][..], |h| &h[..]);
        let total = hits[..hits.partition_point(|h| h.t <= e.t)]
            .last()
            .map_or(0.0, |h| h.total);
        total / (e.n300 + e.n100 + e.n50 + e.miss) as f32
    }
    /// HUD score / accuracy as stable shows them: each frame the shown value moves to
    /// target + (shown − target)·r^(dt / 16.67 ms), r = 0.75 (score, snap < 0.5) / 0.5 (accuracy rounded to 2 dp, snap < 0.005).
    /// Closed form over the steps of the target, so it's seekable.
    pub fn score_display_at(&self, t: i32) -> f64 {
        self.eased(t, 0.75, 0.5, |e| e.map_or(0.0, |e| e.score as f64))
    }
    pub fn accuracy_display_at(&self, t: i32) -> f64 {
        self.eased(t, 0.5, 0.005, |e| {
            (self.accuracy_at(e.map_or(i32::MIN, |e| e.t)) * 100.0).round() / 100.0
        })
    }
    fn eased(&self, t: i32, r: f64, snap: f64, val: impl Fn(Option<&Event>) -> f64) -> f64 {
        let n = self.events.partition_point(|e| e.t <= t);
        let target = val(n.checked_sub(1).map(|i| &self.events[i]));
        let mut shown = target;
        for k in (0..n).rev() {
            let w = r.powf((t - self.events[k].t) as f64 / FRAME);
            if w < 1e-9 {
                break;
            }
            shown -=
                (val(Some(&self.events[k])) - val(k.checked_sub(1).map(|i| &self.events[i]))) * w;
        }
        if (shown - target).abs() < snap {
            target
        } else {
            shown
        }
    }
    /// real HP 0..200 at `t`: HP after the last event minus the drain since.
    pub fn hp_at(&self, t: i32) -> f64 {
        self.hp_after(self.last(t), t)
    }
    /// `hp_at` given the last event at or before `t`.
    fn hp_after(&self, last: Option<&Event>, t: i32) -> f64 {
        if self.fail.is_some_and(|f| t >= f) {
            return 0.0;
        }
        let (t0, hp) = last.map_or((i32::MIN, 200.0), |e| (e.t, e.hp));
        (hp - self.drain_rate * drain_ms(&self.drain, t0, t)).max(0.0)
    }
    /// the health bar's eased display HP (0..200): intro fill, then drops |d|/6 and refills |d|/4 per 60 fps frame.
    /// Stable steps it every drawn frame (scaled by the frame time), so lerp the 60 fps samples instead of holding them.
    /// Shows `v` as the display HP from `t` on (Easy's recovery refills the bar in real time while the song time stands still).
    pub fn hold_display(&mut self, t: i32, v: f32) {
        self.disp.retain(|d| d.0 < t);
        // the refill runs with the look held (see `hp_look_at`)
        let look = self.disp.last().map_or(200.0, |d| d.2);
        self.disp.push((t, v, look));
    }
    pub fn hp_display_at(&self, t: i32) -> f64 {
        let i = self.disp.partition_point(|d| d.0 <= t);
        let Some(&(t0, a, _)) = i.checked_sub(1).map(|i| &self.disp[i]) else {
            return 0.0;
        };
        match self.disp.get(i) {
            Some(&(t1, b, _)) if t1 > t0 => {
                a as f64 + (b - a) as f64 * (t - t0) as f64 / (t1 - t0) as f64
            }
            _ => a as f64,
        }
    }
    /// The HP the health bar's low-HP look (fill tint, knob texture / blend / hiding) follows. Stable only updates that look while the
    /// intro fill is over (or starts later than song time 0): during a fill from the start, and Easy's refill, it holds the last look,
    /// the bar's initial full-HP look (white, normal knob) before the first update.
    pub fn hp_look_at(&self, t: i32) -> f64 {
        let i = self.disp.partition_point(|d| d.0 <= t);
        i.checked_sub(1).map_or(200.0, |i| self.disp[i].2 as f64)
    }
    /// Key-overlay lamps K1, K2, M1, M2: K1 = M1+K1 bits, M1 = M1 without K1; same for the right side.
    pub fn lamps(keys: i32) -> [bool; 4] {
        [
            keys & 1 != 0 && keys & 4 != 0,
            keys & 2 != 0 && keys & 8 != 0,
            keys & 1 != 0 && keys & 4 == 0,
            keys & 2 != 0 && keys & 8 == 0,
        ]
    }
    /// Press spans (down, up) per lamp, from the replay frames (up = i32::MAX when held to the end).
    pub fn key_spans(&self) -> &[Vec<(i32, i32)>; 4] {
        &self.key_spans
    }
    /// Follow-circle spans (obj, from, to): the ended ones, then the ones still tracking (to = the judged time).
    pub fn follow_spans(&self) -> impl Iterator<Item = &(usize, i32, i32)> {
        self.follow.iter().chain(&self.follow_open)
    }
    /// The ended follow-circle spans (shared between snapshots until one more ends) and the ones still tracking.
    pub fn follow_parts(
        &self,
    ) -> (
        &std::sync::Arc<Vec<(usize, i32, i32)>>,
        &[(usize, i32, i32)],
    ) {
        (&self.follow, &self.follow_open)
    }
    /// per-lamp press count at `t`; presses during a break / outside the drain window are not counted
    pub fn key_count(&self, lamp: usize, t: i32) -> i32 {
        self.key_spans()[lamp]
            .iter()
            .filter(|s| s.0 <= t && self.drain.iter().any(|d| d.0 <= s.0 && s.0 <= d.1))
            .count() as i32
    }
    /// (left, right) button state from the replay at `t`
    pub fn keys_at(&self, t: i32) -> i32 {
        self.inputs
            .partition_point(|i| i.t <= t)
            .checked_sub(1)
            .map_or(0, |i| self.inputs[i].keys)
    }
}

/// Held sides from replay key bits: 1 = left (M1|K1), 2 = right (M2|K2). Stable merges each mouse button with its key into one game button.
pub fn sides(keys: i32) -> i32 {
    (keys & 5 != 0) as i32 | ((keys & 10 != 0) as i32) << 1
}

fn drain_ms(iv: &[(i32, i32, f64)], a: i32, b: i32) -> f64 {
    iv.iter()
        .map(|&(s, e, w)| (e.min(b) - s.max(a)).max(0) as f64 * w)
        .sum()
}

/// Result code -> HP change, stable's switch (std cases). `mul`/`mulb` are the calibrated multipliers.
fn hp_delta(code: i32, hpdr: f64, mods: i32, mul: f64, mulb: f64) -> f64 {
    let r = |a, b, c| range(hpdr, a, b, c, mods);
    match code {
        MISS => r(-6.0, -25.0, -40.0),
        TICK_MISS | END_MISS => r(-4.0, -15.0, -28.0),
        TICK => mul * 3.0,
        HEAD | SLIDER_END => mul * 4.0,
        256 => mul * r(3.2, 0.4, 0.4),
        512 => mul * r(17.6, 2.2, 2.2),
        1024 => mul * 6.0,
        257 => mulb * 6.0 + mul * r(3.2, 0.4, 0.4),
        513 => mulb * 6.0 + mul * r(17.6, 2.2, 2.2),
        1025 => mulb * 6.0 + mul * 6.0,
        514 => mulb * 10.0 + mul * r(17.6, 2.2, 2.2),
        1026 => mulb * 10.0 + mul * 6.0,
        1028 => mulb * 14.0 + mul * 6.0,
        4096 | 8192 => mul * 1.7,
        16384 => mul * 2.0,
        16 => mul * 0.3,
        _ => 0.0,
    }
}

fn base_points(code: i32) -> i32 {
    match code {
        TICK | 16 => 10,
        HEAD | SLIDER_END => 30,
        256 | 257 => 50,
        512..=514 => 100,
        1024..=1028 => 300,
        8192 => 100,
        16384 => 1100,
        _ => 0,
    }
}

/// ScoreV2 (stable's osu! score processor): 700,000 × the combo portion (each result's base value × (1 + combo / 10)) over a perfect
/// play's, + 300,000 × accuracy¹⁰ × the share of objects judged so far, + spinner bonus (100 per extra half-turn, 500 per bonus), × the
/// V2 mod multiplier.
#[derive(Clone)]
struct ScoreV2 {
    combo_portion: f64,
    bonus: f64,
    combo: i32,
    max_portion: f64,
    max_hits: i32,
    mult: f64,
}

impl ScoreV2 {
    /// The maxima come from the perfect play the HP calibration runs: per slider each end / repeat / head (30) and tick (10), per spinner
    /// its required half-turns as bonus, then each object's 300 (combo-raising unless a slider).
    fn new(objs: &[Obj], mods: i32) -> Self {
        let mut v = Self {
            combo_portion: 0.0,
            bonus: 0.0,
            combo: 0,
            max_portion: 0.0,
            max_hits: objs.len() as i32,
            mult: score::mod_multiplier(mods, true),
        };
        for o in objs {
            if let Some(sl) = &o.slider {
                for _ in 0..sl.slides + 1 {
                    v.add(HEAD, true)
                }
                for _ in 0..sl.score_points.len() as i32 - sl.slides {
                    v.add(TICK, true)
                }
            } else if o.spinner {
                for _ in 0..o.sp.req {
                    v.add(8192, false)
                }
            }
            v.add(
                if o.last_of_combo { 1028 } else { H300 },
                o.slider.is_none(),
            );
        }
        (v.max_portion, v.combo_portion, v.bonus, v.combo) = (v.combo_portion, 0.0, 0.0, 0);
        v
    }

    fn add(&mut self, code: i32, combo_increase: bool) {
        if combo_increase {
            if code > 0 {
                self.combo += 1
            } else {
                self.combo = 0
            }
        }
        let base = match code & !7 {
            TICK => 10.0,
            HEAD | SLIDER_END => 30.0,
            256 => 50.0,
            512 | 8192 => 100.0,
            1024 => 300.0,
            16384 => 500.0,
            _ => 0.0,
        };
        if code & 0x6000 != 0 {
            self.bonus += base
        } else {
            self.combo_portion += base * (1.0 + self.combo as f64 / 10.0)
        }
    }

    /// `n` = 300 / 100 / 50 / miss counts
    fn total(&self, n: [i32; 4]) -> i32 {
        if self.max_hits == 0 {
            return 0;
        }
        let hits = n.iter().sum::<i32>();
        let acc = if hits > 0 {
            score::accuracy(n[0], n[1], n[2], n[3]) as f64
        } else {
            0.0
        };
        let portion = if self.max_portion > 0.0 {
            self.combo_portion / self.max_portion
        } else {
            0.0
        };
        ((700000.0 * portion
            + 300000.0 * acc.powf(10.0) * (hits as f64 / self.max_hits as f64)
            + self.bonus)
            * self.mult)
            .round() as i32
    }
}

#[derive(Clone)]
struct Obj {
    start: i32,
    end: i32,
    pos: (f32, f32),
    stack: i32,
    last_of_combo: bool,
    slider: Option<std::rc::Rc<SliderInfo>>,
    spinner: bool,
    judged: bool,
    head_judged: bool,
    head_hit: bool,
    hit_pts: i32,
    miss_pts: i32,
    tracking: bool,
    track_since: i32,
    /// latched button (1 = left, 2 = right) of the current tracking
    latch: i32,
    /// a slider head's own timing result (300 / 100 / 50 code; 0 when missed), which caps the slider's result under ScoreV2
    head_code: i32,
    sp: Spin,
}

#[derive(Default, Clone)]
struct Spin {
    req: i32,
    count: i32,
    rot: f32,
    vel: f64,
    target: f64,
    prev_angle: Option<f64>,
    still: i32,
    floor: i32,
    angle: f64,
    rpm: f64,
    state: u8,
    /// time of the previous integration step, smoothed scoring-update length (song ms)
    last_t: Option<i32>,
    ft: f64,
}

/// Spinner visual state after one 60 fps update: what the renderer needs to draw the spinner.
#[derive(Debug, Clone, Copy)]
pub struct SpinSample {
    pub obj: usize,
    pub t: i32,
    /// accumulated rotation in radians of the `spinner-top` sprite's driver (`vel * frame`; top turns at half of it, bottom a third of top)
    pub angle: f64,
    /// completed-rotation counter (fractional; progress = rot / required)
    pub rot: f64,
    pub count: i32,
    /// rotations required to clear
    pub req: i32,
    /// smoothed rpm shown in the HUD
    pub rpm: f64,
    /// current angular velocity (rad/ms, signed)
    pub vel: f64,
    /// 0 = spinning, 1 = past the `spinner-spin` hint threshold, 2 = cleared
    pub state: u8,
    /// under the Lazer mod: the whole spins after which bonus spins start, and how many bonus spins count (0, 0 otherwise)
    pub bonus_from: i32,
    pub bonus_max: i32,
}

/// Replay-dependent options.
#[derive(Debug, Clone, Copy)]
pub struct Opts {
    /// replay/score version (yyyymmdd); older than 20190510 uses the old spinner clear rule
    pub version: i32,
    /// game window height in px: stable's hit radius (and the stack offset) is computed from the window's playfield size
    pub window_height: u32,
    /// a replay may fail before its last frame (stable's "replay to end" flag: set once any replay reached its end in this session,
    /// or when watching a failed play from its fail menu); otherwise a replay can only fail once its last frame was reached
    pub replay_to_end: bool,
    /// play the map as osu!mania (stage layout, scroll speed, seed); None: osu!
    pub mania: Option<ManiaOpts>,
    /// play the map as osu!catch; None: osu! (or mania)
    pub catch: Option<CatchOpts>,
    /// play the map as osu!taiko
    pub taiko: bool,
    /// song ms the play starts at (stable's replay start time; a skin preview starts Auto at the preview point): with Auto, objects
    /// ending before it are marked hit and never judged, and judging (and drain) begins there
    pub start: i32,
    /// the editor's test play: it never fails
    pub test: bool,
    /// a multiplayer play: an empty bar doesn't end it (stable's continuous play), `Session::emptied` tells when it emptied
    pub continuous: bool,
}
impl Default for Opts {
    fn default() -> Self {
        Self {
            version: 20260101,
            window_height: 480,
            replay_to_end: false,
            mania: None,
            catch: None,
            taiko: false,
            start: 0,
            test: false,
            continuous: false,
        }
    }
}

/// How a catch play is set up: how many combo colours it has (the banana conversion draws one at random).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CatchOpts {
    pub combo_colours: usize,
}

/// Live catch input bits (`Input::keys` of a live play): the catcher moves left / right (bits no replay frame has); it dashes with M1 or
/// K1 held (stable's left button, which the dash key also presses). A catch replay's frames hold the catcher's x and the buttons.
pub const CATCH_LEFT: i32 = 1 << 20;
pub const CATCH_RIGHT: i32 = 1 << 21;
/// A tag play's input bit (`Input::keys`): this frame comes from the Autoplay stream that plays the other players' objects (stable's
/// replay mode during a tag match), so a click may hit any object, not only the scorable ones.
pub const TAG_AUTO: i32 = 1 << 22;

/// How a mania play is set up: the relative scroll speed (`mania::relative_speed`) and the skin's hit position set how early notes come
/// into range; the stage split and special style shape the columns; `seed` drives the Random mod.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ManiaOpts {
    pub relative_speed: f64,
    pub hit_position: i32,
    pub split: bool,
    pub special: crate::mania::SpecialStyle,
    pub seed: i32,
}

impl ManiaOpts {
    /// The stage's columns for `bm` with `mods`.
    pub fn stage(&self, bm: &Beatmap, mods: i32) -> crate::mania::Stage {
        crate::mania::Stage::new(crate::mania::keys(bm, mods), self.split, self.special)
    }
}

/// A mania play inside `Session`: its judge, the next step (set by the first `advance_to`) and the replay frame index / keys held.
/// A catch play inside `Session`: its judge, objects, the next step, the replay frame taken last and the dash held.
#[derive(Clone)]
struct CatchRun {
    j: catch::judge::Judge,
    objs: std::sync::Arc<Vec<catch::CatchObject>>,
    t: Option<i32>,
    k: Option<usize>,
    dash: bool,
    load_error: Option<String>,
    last: std::cell::RefCell<Option<catch::judge::CatchPlay>>,
}

#[derive(Clone)]
/// A taiko play inside `Session`: its judge, objects, the next step, the replay frame taken last and the keys held.
struct TaikoRun {
    j: taiko::judge::Judge,
    objs: std::sync::Arc<Vec<taiko::TaikoObject>>,
    t: Option<i32>,
    k: Option<usize>,
    held: i32,
    last: std::cell::RefCell<Option<taiko::judge::TaikoPlay>>,
    /// (taiko has no HP calibration: a perfect play stays full)
    max_hp: std::sync::Arc<Vec<f64>>,
}
struct ManiaRun {
    j: mania::judge::Judge,
    t: Option<i32>,
    k: usize,
    keys: i32,
    load_error: Option<String>,
}

#[derive(Clone)]
struct Run {
    mods: i32,
    old_spinner: bool,
    hpdr: f64,
    dm: i32,
    mm: f64,
    mul: f64,
    mulb: f64,
    rate: f64,
    time_rate: f64,
    objs: Vec<Obj>,
    drain: Vec<(i32, i32, f64)>,
    hp: f64,
    hp_t: i32,
    score: i32,
    combo: i32,
    n: [i32; 4],
    /// gekis, katus
    gk: (i32, i32),
    c100: i32,
    c50miss: i32,
    events: Vec<Event>,
    fail: Option<i32>,
    follow: std::sync::Arc<Vec<(usize, i32, i32)>>,
    spins: Vec<SpinSample>,
    shakes: std::sync::Arc<Vec<(usize, i32)>>,
    /// sliders whose follow circle is active now (`Obj::tracking`), in the order they started
    tracking: Vec<usize>,
    w: [i32; 3],
    radius: f32,
    preempt: i32,
    /// buttons pressed on the previous step (1 = left M1|K1, 2 = right M2|K2)
    prev_btn: i32,
    /// stable's button history (updated only when left/right changes): current, the state before the
    /// last change and the one before that; bits 1 = left (M1/K1), 2 = right (M2/K2)
    bst: [i32; 3],
    /// a button went down since everything was last released
    held: bool,
    /// left / right side newly pressed this step (K1 while M1 is held is not a new press)
    lnew: bool,
    rnew: bool,
    /// judging a recorded replay / this step consumed a replay frame
    replay: bool,
    frame: bool,
    /// song time of the previous scoring (60 Hz / replay) frame, 0 before the first
    last_scorable: i32,
    /// this step's replay frame was one of the recorder's 60 Hz frames (not one written only for a button/combo change)
    sixty: bool,
    /// game updates run so far
    update: u32,
    /// Easy's lives left, the times they were used; a replay's last frame was reached (or `Opts::replay_to_end`)
    recoveries: i32,
    recovered: std::sync::Arc<Vec<i32>>,
    replay_to_end: bool,
    test: bool,
    continuous: bool,
    emptied: Option<i32>,
    /// ScoreV2's score processor (None: classic scoring)
    v2: Option<ScoreV2>,
    /// Target Practice (None: a normal play), and where the cursor was at the click being judged
    target: Option<TargetRun>,
    aim: Option<(f32, f32)>,
    /// osu!(lazer)'s rules in place of stable's (the Lazer mod)
    lazer: Option<Box<lazer::Lazer>>,
    /// a tag play's objects that belong to another player (their results add no score or counts; empty: all scorable), and whether
    /// this step's input is the Autoplay stream (`TAG_AUTO`)
    unscorable: Vec<bool>,
    auto: bool,
}

impl Run {
    fn scorable(&self, oi: usize) -> bool {
        !self.unscorable.get(oi).copied().unwrap_or(false)
    }

    fn relax(&self) -> bool {
        self.mods & score::Mods::RELAX != 0
    }
    fn autopilot(&self) -> bool {
        self.mods & score::Mods::RELAX2 != 0
    }

    fn drain_to(&mut self, t: i32) {
        self.hp = (self.hp - self.rate * drain_ms(&self.drain, self.hp_t, t)).max(0.0);
        self.hp_t = t;
    }

    /// . `counts` = the object counts towards accuracy stats (false for a slider's head child).
    fn handler(&mut self, code: i32, oi: usize, part: Part, t: i32, counts: bool) {
        if code == 0 || self.fail.is_some() {
            return;
        }
        if self.target.is_some() {
            return self.target_result(code, oi, part, t);
        }
        self.drain_to(t);
        let is_slider = self.objs[oi].slider.is_some();
        let hit_family = matches!(code, 256..=257 | 512..=514 | 1024..=1028);
        let flag3 = match code {
            END_MISS | 4096 | 8192 | 16384 | 16 => false,
            _ if hit_family => !is_slider,
            _ => true,
        };
        let mut pts = base_points(code);
        if hit_family {
            pts = score::hit_score(pts, self.combo, self.dm, self.mm);
        }
        // another tag player's object: combo and HP as usual, its score and counts don't add up
        let scorable = self.scorable(oi);
        let counts = counts && scorable;
        if scorable {
            self.score += pts
        }
        let mut sd_fail = false;
        if flag3 {
            if code > 0 {
                self.combo += 1
            } else {
                self.combo = 0;
                sd_fail = self.mods & 0x20 != 0
            }
        }
        let d = hp_delta(code, self.hpdr, self.mods, self.mul, self.mulb);
        self.hp = if sd_fail {
            0.0
        } else if d > 0.0 {
            (self.hp + d).min(200.0)
        } else {
            (self.hp + d).max(0.0)
        };
        // stable checks for a fail after every score change: never with NoFail, Relax or AutoPilot, nor in a replay before its end, nor
        // in the editor's test play;
        // Easy (without SuddenDeath) first spends a life: +160 HP
        let can_fail =
            self.mods & (score::Mods::NO_FAIL | score::Mods::RELAX | score::Mods::RELAX2) == 0
                && (!self.replay || self.replay_to_end)
                && !self.test;
        if self.hp <= 0.0 && can_fail {
            if self.recoveries > 0 {
                self.recoveries -= 1;
                if self.hp < 160.0 {
                    self.hp = (self.hp + 160.0).min(200.0)
                }
                std::sync::Arc::make_mut(&mut self.recovered).push(t);
            } else if self.continuous {
                self.emptied = Some(t)
            } else {
                self.fail = Some(t)
            }
        }
        if counts {
            match code {
                MISS => self.n[3] += 1,
                256 | 257 => self.n[2] += 1,
                512..=514 => self.n[1] += 1,
                1024..=1028 => self.n[0] += 1,
                _ => {}
            }
        }
        if let Some(v) = self.v2.as_mut().filter(|_| scorable) {
            v.add(code, flag3)
        }
        let score = self.v2.as_ref().map_or(self.score, |v| v.total(self.n));
        let o = &self.objs[oi];
        // a slider's result sits at its end position; its head / ticks / repeats / end at the ball sprite (stable pans their sounds by the
        // ball's x: at its start until the slider starts, so a late head hit pans by where the ball already is)
        let pos = match part {
            Part::Circle | Part::Spin => o.pos,
            Part::Final => o
                .slider
                .as_ref()
                .map_or(o.pos, |s| self.slider_pos(oi, s.position_at(o.end))),
            _ => o
                .slider
                .as_ref()
                .map_or(o.pos, |s| self.slider_pos(oi, s.ball_at(t))),
        };
        if counts {
            match code {
                1028 => self.gk.0 += 1,
                514 | 1026 => self.gk.1 += 1,
                _ => {}
            }
        }
        self.events.push(Event {
            t,
            obj: oi,
            part,
            code,
            pos,
            score,
            combo: self.combo,
            hp: self.hp,
            n300: self.n[0],
            n100: self.n[1],
            n50: self.n[2],
            miss: self.n[3],
            geki: self.gk.0,
            katu: self.gk.1,
            update: self.update,
            aim: self.aim,
        });
    }

    /// Target Practice's scoring (it replaces the ruleset's): a hit adds its accuracy (1 − cursor distance / radius) to the total and
    /// accuracy × 300 / 100 / 50 × BPM / 120 to the score, and breaks its circle into pieces; HP never changes. A miss ends the play
    /// as a pass, unless No Fail is on: then it only breaks the combo.
    fn target_result(&mut self, code: i32, oi: usize, part: Part, t: i32) {
        let tg = self.target.as_mut().unwrap();
        if tg.ended.is_some() {
            return;
        }
        let o = &self.objs[oi];
        if code < 0 {
            if self.mods & score::Mods::NO_FAIL == 0 {
                tg.ended = Some(t);
                return;
            }
            (self.combo, self.n[3]) = (0, self.n[3] + 1);
        } else {
            self.combo += 1;
            let p = self.aim.unwrap_or(o.pos);
            let offset = (p.0 - o.pos.0, p.1 - o.pos.1);
            let accuracy = 1.0 - (offset.0 * offset.0 + offset.1 * offset.1).sqrt() / self.radius;
            let value = match code & 0x1F00_0706 {
                1024 | 1026 | 1028 => {
                    self.n[0] += 1;
                    300
                }
                512 | 514 => {
                    self.n[1] += 1;
                    100
                }
                256 => {
                    self.n[2] += 1;
                    50
                }
                _ => 0,
            };
            // the active timing point's BPM (the last uninherited one up to 5 ms ahead, else the first point)
            let tp = tg
                .timing
                .iter()
                .rev()
                .find(|p| p.uninherited && p.time <= (t + 5) as f64)
                .or(tg.timing.first());
            let bpm = tp.map_or(0.0, |p| {
                if p.beat_length > 0.0 {
                    1000.0 / p.beat_length * 60.0
                } else {
                    0.0
                }
            });
            self.score += ((accuracy * value as f32) as f64 * bpm / 120.0) as i32;
            let rotation = (tg.rng.next_double() * std::f64::consts::PI * 2.0) as f32;
            let pieces = [
                -std::f64::consts::FRAC_PI_2,
                0.0,
                std::f64::consts::FRAC_PI_3,
                std::f64::consts::FRAC_PI_2,
                std::f64::consts::PI,
            ]
            .map(|a| {
                let a = a + rotation as f64;
                let mut speed = 300.0 + tg.rng.next_double() * 100.0;
                match code & 0x1F00_0700 {
                    512 => speed *= 0.4,
                    256 => speed *= 0.01,
                    _ => {}
                }
                speed *= (accuracy as f64).powf(4.0);
                ((speed * a.cos()) as f32, (speed * a.sin()) as f32)
            });
            let total = tg.hits.last().map_or(0.0, |h| h.total) + accuracy;
            std::sync::Arc::make_mut(&mut tg.hits).push(TargetHit {
                t,
                obj: oi,
                offset,
                accuracy,
                total,
                rotation,
                pieces,
            });
        }
        self.events.push(Event {
            t,
            obj: oi,
            part,
            code,
            pos: o.pos,
            score: self.score,
            combo: self.combo,
            hp: self.hp,
            n300: self.n[0],
            n100: self.n[1],
            n50: self.n[2],
            miss: self.n[3],
            geki: self.gk.0,
            katu: self.gk.1,
            update: self.update,
            aim: None,
        });
    }

    fn slider_pos(&self, oi: usize, p: (f32, f32)) -> (f32, f32) {
        let off = self.objs[oi].stack as f32 * self.radius / 10.0;
        (p.0 - off, p.1 - off)
    }

    /// stable manager: a circle / slider-final / spinner / head result goes through the Perfect-mod
    /// conversion and the combo-end geki/katu logic, then the handler.
    fn manager(&mut self, oi: usize, mut code: i32, t: i32, head: bool) {
        if !head {
            self.objs[oi].judged = true
        }
        if self.mods & 0x4000 != 0 && matches!(code, 256 | 512) {
            code = MISS
        }
        match code {
            512 => self.c100 += 1,
            MISS | 256 => self.c50miss += 1,
            _ => {}
        }
        // a slider head miss lands here too: stable finds the head by BinarySearch on start time, i.e. at the slider's index, so a head miss
        // on the combo's last slider also resets the counters
        if self.objs[oi].last_of_combo {
            if code > 0 && !head {
                code |= if self.c100 == 0 && self.c50miss == 0 {
                    4
                } else if self.c50miss == 0 {
                    2
                } else {
                    1
                };
            }
            self.c100 = 0;
            self.c50miss = 0;
        }
        let part = if head {
            Part::Head
        } else if self.objs[oi].slider.is_some() {
            Part::Final
        } else if self.objs[oi].spinner {
            Part::Spin
        } else {
            Part::Circle
        };
        self.handler(code, oi, part, t, !head);
    }

    fn window(&self, d: i32) -> i32 {
        if d < self.w[0] {
            H300
        } else if d < self.w[1] {
            H100
        } else if d < self.w[2] {
            H50
        } else {
            MISS
        }
    }

    fn click(&mut self, t: i32, p: (f32, f32)) {
        // AutoPilot looks objects up with radius 100 and a 200 ms tighter gate
        let (lookup_r, gate) = if self.autopilot() {
            (100.0, 200)
        } else {
            (self.radius, 0)
        };
        let r2 = lookup_r * lookup_r;
        let hi = self.objs.partition_point(|o| o.start <= t + self.preempt);
        let Some(i) = (0..hi).find(|&i| {
            let o = &self.objs[i];
            !o.spinner
                && !o.judged
                && t <= o.start + self.w[2]
                && (p.0 - o.pos.0).powi(2) + (p.1 - o.pos.1).powi(2) <= r2
                && (self.auto || self.scorable(i))
        }) else {
            return;
        };
        // gating
        if self.objs[i].slider.is_none() && i > 0 {
            let p = &self.objs[i - 1];
            if p.stack > 0 && !p.judged && t + self.preempt >= p.start && t <= p.end + 240 {
                return;
            }
        }
        if (0..i).any(|j| !self.objs[j].judged && self.objs[j].end + 3 < self.objs[i].start)
            || (self.objs[i].start - t).abs() >= 400 - gate
        {
            // blocked: circles shake, sliders/spinners override the shake with nothing
            if self.objs[i].slider.is_none() {
                std::sync::Arc::make_mut(&mut self.shakes).push((i, t))
            }
            return;
        }
        let code = self.window((t - self.objs[i].start).abs());
        if self.objs[i].slider.is_some() {
            if self.objs[i].head_judged {
                return;
            }
            self.objs[i].head_judged = true;
            // head click latches the newly pressed button
            if self.lnew || self.rnew {
                self.objs[i].latch = if self.lnew { 1 } else { 2 }
            }
            if code > 0 {
                self.objs[i].head_code = code
            }
            self.aim = Some(p);
            if code > 0 {
                self.objs[i].head_hit = true;
                self.objs[i].hit_pts += 1;
                self.handler(HEAD, i, Part::Head, t, false)
            } else {
                self.handler(TICK_MISS, i, Part::Head, t, false)
            }
            self.aim = None;
        } else {
            self.aim = Some(p);
            self.manager(i, code, t, false);
            self.aim = None;
        }
    }

    /// `btn`: currently pressed buttons (1 left, 2 right); `new_press`: a button went down this step.
    fn step_objects(&mut self, t: i32, cur: (f32, f32), btn: i32, new_press: bool, at_frame: bool) {
        let hi = self.objs.partition_point(|o| o.start <= t + self.preempt);
        if self.relax() {
            // Relax: stable calls the click handler every update for each object starting within 12 ms
            for i in 0..hi {
                let o = &self.objs[i];
                if !o.spinner
                    && o.start - t < 12
                    && !o.judged
                    && (o.slider.is_none() || !o.head_judged)
                {
                    self.click(t, cur)
                }
            }
        }
        for i in 0..hi {
            if self.fail.is_some() {
                return;
            }
            if self.objs[i].spinner && !self.objs[i].judged {
                self.spinner(i, t, cur, btn != 0 || self.relax())
            }
        }
        // tracking runs for the Player's current object only: the first slider/spinner that has
        // started and is still running or unjudged
        if let Some(i) = (0..hi).find(|&i| {
            let o = &self.objs[i];
            o.end != o.start && o.start <= t && (o.end >= t || !o.judged)
        }) {
            if self.objs[i].slider.is_some() && !self.objs[i].judged {
                self.track(i, t, cur, btn, new_press, !at_frame)
            }
        }
        if !at_frame {
            return;
        }
        // then the manager's per-object checks; the slider head miss applies even when the slider already finished
        for i in 0..hi {
            if self.fail.is_some() {
                return;
            }
            let (start, end) = (self.objs[i].start, self.objs[i].end);
            if self.objs[i].spinner {
                continue;
            }
            if self.objs[i].slider.is_none() {
                if !self.objs[i].judged && end + self.w[2] < t {
                    self.manager(i, MISS, t, false)
                }
                continue;
            }
            if start + self.w[2] < t && !self.objs[i].head_judged {
                self.objs[i].head_judged = true;
                // the slider head circle turns its miss into -262144 (slider-point miss HP, no 50/miss count)
                self.manager(i, TICK_MISS, t, true);
            }
            if end <= t && !self.objs[i].judged {
                if self.objs[i].tracking {
                    self.close_follow(i, t)
                }
                let o = &self.objs[i];
                let ratio =
                    o.hit_pts as f64 / (o.slider.as_ref().unwrap().score_points.len() + 1) as f64;
                // ScoreV2: a 300 also needs a 300 on the head, a 100 at least a 100 on it
                let code = if self.v2.is_some() {
                    if ratio == 1.0 && o.head_code == H300 {
                        H300
                    } else if ratio >= 0.5 && o.head_code >= H100 {
                        H100
                    } else if ratio > 0.0 {
                        H50
                    } else {
                        MISS
                    }
                } else if ratio == 1.0 {
                    H300
                } else if ratio >= 0.5 {
                    H100
                } else if ratio > 0.0 {
                    H50
                } else {
                    MISS
                };
                self.manager(i, code, t, false);
            }
        }
    }

    /// Something in the manager/tracking pass would act at `t` (a head/circle miss, a score point, a slider end).
    fn due(&self, t: i32) -> bool {
        let hi = self.objs.partition_point(|o| o.start <= t + self.preempt);
        self.objs[..hi].iter().any(|o| {
            !o.spinner
                && match &o.slider {
                    None => !o.judged && o.end + self.w[2] < t,
                    Some(sl) => {
                        (!o.head_judged && o.start + self.w[2] < t)
                            || (!o.judged
                                && (o.end <= t
                                    || sl
                                        .score_points
                                        .get((o.hit_pts - o.head_hit as i32 + o.miss_pts) as usize)
                                        .is_some_and(|&p| p <= t)))
                    }
                }
        })
    }

    /// The sliders being followed now, in object order.
    fn tracking_now(&self) -> impl Iterator<Item = (usize, &Obj)> {
        let mut v = self.tracking.clone();
        v.sort_unstable();
        v.into_iter()
            .map(|i| (i, &self.objs[i]))
            .filter(|(_, o)| o.slider.is_some() && o.tracking)
    }

    fn close_follow(&mut self, i: usize, t: i32) {
        self.objs[i].tracking = false;
        self.tracking.retain(|&k| k != i);
        let from = self.objs[i].track_since;
        std::sync::Arc::make_mut(&mut self.follow).push((i, from, t));
    }

    /// slider ball tracking + score points. `between_frames`: a replay update with no frame of its own: live stable ran it too but
    /// recorded nothing, so it can only have been silent (no tracking change, no score point): then only the button latch moves.
    fn track(
        &mut self,
        i: usize,
        t: i32,
        cur: (f32, f32),
        btn: i32,
        new_press: bool,
        between_frames: bool,
    ) {
        let relax = self.relax();
        let o = &self.objs[i];
        let sl = o.slider.as_ref().unwrap();
        let ball = self.slider_pos(i, sl.ball_at(t));
        let r = self.radius * if o.tracking { 2.4 } else { 1.0 };
        // button latch: re-latched (newly pressed button first, else the held ones) unless both buttons
        // have been held without change; `flag3` alone also counts as holding
        let [bcur, bprev, bprev2] = self.bst;
        let flag3 = self.held && (bprev != 3 || bprev2 != bcur);
        let mut latch = o.latch;
        let mut flag2 = false;
        if self.held {
            if latch == 0 || (bcur != 3 && flag3) {
                latch = if self.lnew {
                    1
                } else if self.rnew {
                    2
                } else {
                    bcur
                };
                flag2 = true
            } else if bcur & latch != 0 {
                flag2 = true
            }
        } else {
            latch = 0
        }
        let _ = (btn, new_press);
        let in_range = (cur.0 - ball.0).powi(2) + (cur.1 - ball.1).powi(2) <= r * r;
        let flag = (flag2 || flag3 || relax) && in_range;
        let count = sl.score_points.len() as i32;
        let passed = sl.score_points.iter().take_while(|&&p| p <= t).count() as i32;
        let per_pass = (count / sl.slides.max(1)).max(1);
        let idx = o.hit_pts - o.head_hit as i32 + o.miss_pts;
        let point_t = sl.score_points.get(idx as usize).copied();
        let tracking = o.tracking;
        if between_frames {
            if flag == tracking && idx >= passed {
                self.objs[i].latch = latch
            }
            return;
        }
        self.objs[i].latch = latch;
        let mut since = self.objs[i].track_since;
        if flag && !tracking {
            self.objs[i].tracking = true;
            self.objs[i].track_since = t;
            since = t;
            self.tracking.push(i)
        }
        if idx < passed {
            if flag && since <= point_t.unwrap_or(i32::MAX) {
                self.objs[i].hit_pts += 1;
                let (code, part) = if passed == count {
                    (SLIDER_END, Part::End)
                } else if passed % per_pass != 0 {
                    (TICK, Part::Tick)
                } else {
                    (HEAD, Part::Repeat)
                };
                self.handler(code, i, part, t, false);
            } else {
                self.objs[i].miss_pts += 1;
                let code = if idx + 1 == count {
                    END_MISS
                } else {
                    TICK_MISS
                };
                self.handler(
                    code,
                    i,
                    if code == END_MISS {
                        Part::End
                    } else {
                        Part::Tick
                    },
                    t,
                    false,
                );
            }
        }
        // the follow circle drops after this update's point: missing the end itself keeps it (nothing left to track)
        let o = &self.objs[i];
        if !flag && tracking && o.hit_pts - o.head_hit as i32 + o.miss_pts < count {
            self.close_follow(i, t)
        }
    }

    /// One millisecond of a spinner. Stable runs many updates per audio millisecond: the first one integrates (velocity eased
    /// toward the target, rotation advanced by the elapsed song time), and the 60 Hz scoring pass (mouse angle -> target
    /// velocity, a new half-turn -> spin result) falls on a later update of the same millisecond, so it sees this
    /// millisecond's rotation. The end check runs on the first update after the end time, after its scoring pass.
    fn spinner(&mut self, i: usize, t: i32, cur: (f32, f32), held: bool) {
        let (start, end) = (self.objs[i].start, self.objs[i].end);
        if t < start {
            return;
        }
        self.spin_integrate(i, t);
        // scoring frames: the recorder's 60 Hz frames in a replay, stable's 60 Hz flag in live play
        let scorable = self.sixty && (self.frame || !self.replay);
        if scorable {
            let code = self.spin_score(i, t, cur, held);
            if code != 0 {
                self.handler(code, i, Part::Spin, t, false)
            }
            if self.fail.is_some() {
                return;
            }
        }
        if t > end {
            let (req, c) = (self.objs[i].sp.req, self.objs[i].sp.count);
            let code = if self.old_spinner {
                if c < req {
                    MISS
                } else if c > req + 1 {
                    H300
                } else if c > req {
                    H100
                } else {
                    H50
                }
            } else if req == 0 {
                H300
            } else if c < (req / 4).max(0) {
                MISS
            } else if c > req {
                H300
            } else if c > req - 2 {
                H100
            } else {
                H50
            };
            self.manager(i, code, t, false);
            return;
        }
        if scorable {
            let s = &self.objs[i].sp;
            let sample = SpinSample {
                bonus_from: 0,
                bonus_max: 0,
                obj: i,
                t,
                angle: s.angle,
                rot: s.rot as f64,
                count: s.count,
                req: s.req,
                rpm: s.rpm,
                vel: s.vel,
                state: s.state,
            };
            self.spins.push(sample);
        }
    }

    /// The spinner's per-update step at `t` (nothing moves within a millisecond).
    fn spin_integrate(&mut self, i: usize, t: i32) {
        let (start, end) = (self.objs[i].start, self.objs[i].end);
        let accel = 8e-5 + ((5000.0 - (end - start) as f64) / 1000.0 / 2000.0).max(0.0);
        let auto_spin = self.mods & (score::Mods::SPUN_OUT | score::Mods::RELAX2) != 0;
        let (relax, old, tr) = (self.relax(), self.old_spinner, self.time_rate);
        let s = &mut self.objs[i].sp;
        let el = s.last_t.map_or(0, |l| t - l).max(0);
        s.last_t = Some(t);
        // (an update at the same song time moves nothing: the decay is 1 and the motion needs elapsed time; the state check still runs)
        let k = 0.9f64.powf(el as f64 / FRAME);
        s.rpm = s.rpm * k + (1.0 - k) * s.vel.abs() * 1000.0 / (2.0 * std::f64::consts::PI) * 60.0;
        if t > start && t < end && el > 0 {
            let el = el as f64;
            if auto_spin {
                s.vel = 0.03
            } else {
                let a = accel * el / tr;
                let slow = |sign: f64| {
                    if relax && s.vel * sign > 0.0 {
                        a / 4.0
                    } else {
                        a
                    }
                };
                s.vel += if s.target > s.vel {
                    (s.target - s.vel).min(slow(-1.0))
                } else {
                    (s.target - s.vel).max(-slow(1.0))
                };
            }
            s.vel = s.vel.clamp(-0.05, 0.05);
            // single precision like stable: the step angle and the rotation counter
            let step = (s.vel * el) as f32;
            // the sprite angle advances in real time, the rotation count in song time
            s.angle += step as f64 / tr;
            s.rot += ((step as f64 / std::f64::consts::PI) as f32).abs().min(1.0);
        }
        // hint/clear state machine
        let (hint, clear) = if old {
            (s.req, s.req + 1)
        } else {
            ((s.req / 4).max(0), s.req)
        };
        if s.state == 0 && s.count >= hint {
            s.state = 1
        } else if s.state == 1 && s.count >= clear {
            s.state = 2
        }
    }

    /// The scoring pass; returns the spin result code (0 = none).
    fn spin_score(&mut self, i: usize, t: i32, cur: (f32, f32), held: bool) -> i32 {
        let (old, tr, end) = (self.old_spinner, self.time_rate, self.objs[i].end);
        // song ms since the previous scoring frame
        let el = if self.last_scorable > 0 {
            (t - self.last_scorable) as f64
        } else {
            FRAME
        };
        if el < 0.0 {
            return 0;
        }
        let s = &mut self.objs[i].sp;
        // the angle is measured around the spinner sprite, which sits at the screen centre (the playfield's 256,192)
        let ang = ((cur.1 - 192.0) as f64).atan2((cur.0 - 256.0) as f64);
        let prev = *s.prev_angle.get_or_insert(if old { 0.0 } else { ang });
        let mut d = ang - prev;
        if d < -std::f64::consts::PI {
            d += 2.0 * std::f64::consts::PI
        } else if -d < -std::f64::consts::PI {
            d -= 2.0 * std::f64::consts::PI
        }
        let k = 0.999f64.powf(el);
        s.ft = k * s.ft + (1.0 - k) * el;
        if d == 0.0 {
            s.target = if s.still < 1 { s.target / 3.0 } else { 0.0 };
            s.still += 1;
        } else {
            s.still = 0;
            if !held || t > end {
                d = 0.0
            }
            // per song ms over the real update length when updates are slow (smoothed > 17.33 real ms), else per nominal 60 Hz frame
            s.target = if d.abs() >= std::f64::consts::PI {
                0.0
            } else if s.ft / tr > 17.333332697550457 {
                if el > 0.0 {
                    d / (el / tr)
                } else {
                    0.0
                }
            } else {
                d / FRAME
            };
        }
        s.prev_angle = Some(ang);
        let f = s.rot as i32;
        if f == s.floor {
            return 0;
        }
        s.floor = f;
        s.count += 1;
        if s.count > s.req + 3 && (s.count - (s.req + 3)) % 2 == 0 {
            16384
        } else if s.count > 1 && s.count % 2 == 0 {
            8192
        } else if s.count > 1 {
            4096
        } else {
            0
        }
    }
}

/// Everything derived from the map + mods that does not depend on the replay.
struct Setup {
    objs: Vec<Obj>,
    radius: f32,
    preempt: i32,
    w: [i32; 3],
    dm: i32,
    mm: f64,
    hpdr: f64,
}

fn setup(bm: &Beatmap, mods: i32, window_height: u32) -> Setup {
    let d = |k: &str, def: f64| bm.difficulty.get(k).copied().unwrap_or(def);
    let ar = d("ApproachRate", d("OverallDifficulty", 5.0));
    let df = difficulty::compute(
        d("CircleSize", 5.0),
        d("OverallDifficulty", 5.0),
        ar,
        d("SliderMultiplier", 1.4),
        d("SliderTickRate", 1.0),
        mods,
    );
    let stacks = stacking::stack_heights(bm, mods);
    let radius = difficulty::hit_object_radius(
        difficulty::cs_scale(d("CircleSize", 5.0), mods),
        window_height,
    );
    let n = bm.hit_objects.len();
    let target = bm.target.as_deref();
    // (the Lazer mod: sliders as osu!(lazer) shapes and times them)
    let lazer_points =
        (mods & score::Mods::LAZER != 0).then(|| crate::lazer_curve::control_points(bm));
    let objs = bm
        .hit_objects
        .iter()
        .enumerate()
        .map(|(i, h)| {
            let slider = match &lazer_points {
                Some((t, v)) => SliderInfo::lazer_with(bm, i, t, v),
                None => SliderInfo::new(bm, i),
            }
            .map(std::rc::Rc::new);
            let (end, spinner) = match &h.kind {
                Kind::Slider { .. } => (slider.as_ref().map_or(h.time, |s| s.end_time), false),
                Kind::Spinner { end_time } | Kind::Hold { end_time } => {
                    (*end_time, matches!(h.kind, Kind::Spinner { .. }))
                }
                Kind::Circle => (h.time, false),
            };
            let off = stacks[i] as f32 * radius / 10.0;
            let req = if spinner {
                ((end - h.time) as f32 / 1000.0) as f64 * df.spinner_ratio
            } else {
                0.0
            } as i32;
            Obj {
                start: h.time,
                end,
                pos: target.map_or((h.x as f32 - off, h.y as f32 - off), |g| g.pos[i]),
                stack: stacks[i],
                last_of_combo: i + 1 == n || bm.hit_objects[i + 1].new_combo,
                slider,
                spinner,
                judged: false,
                head_judged: false,
                head_hit: false,
                hit_pts: 0,
                miss_pts: 0,
                tracking: false,
                track_since: 0,
                latch: 0,
                head_code: 0,
                sp: Spin {
                    req,
                    ft: FRAME,
                    ..Default::default()
                },
            }
        })
        .collect();
    Setup {
        objs,
        radius,
        preempt: if target.is_some() {
            crate::target::PREEMPT
        } else {
            df.preempt
        },
        w: [df.hit300, df.hit100, df.hit50],
        dm: score::difficulty_multiplier(
            d("HPDrainRate", 5.0) as f32,
            d("OverallDifficulty", 5.0) as f32,
            d("CircleSize", 5.0) as f32,
            bm.object_count,
            score::drain_seconds(bm),
        ),
        mm: score::mod_multiplier(mods, false),
        hpdr: d("HPDrainRate", 5.0),
    }
}

/// Live drain-active intervals with weights: from the first object's start to the last object's end,
/// not around breaks (see below), and x0.25 while a spinner is the active object. Note the calibration walk
/// (`calibrate`) uses a different (coarser) break rule; both are stable's.
/// `objs`: (start, end, spinner) per object in order.
pub(crate) fn drain_intervals(bm: &Beatmap, objs: &[(i32, i32, bool)]) -> Vec<(i32, i32, f64)> {
    let (Some(first), Some(last)) = (objs.first(), objs.last()) else {
        return vec![];
    };
    // drain starts with the first object (the lead-in counts as a break, so keeps drain off until an object starts; verified
    // against a real replay's score frames, the `first.start - preempt` bound never applies)
    let (a, b) = (first.0, last.1);
    let mut cuts: Vec<(i32, i32, f64)> = vec![(a, b, 1.0)];
    for &(bs, be) in &bm.breaks {
        // drain stops when the object before the break ends (format >= 8) and resumes only when an object starts after the
        // break (= time during the break, cleared by the first object starting at or after it)
        let before = objs
            .iter()
            .rev()
            .find(|o| o.0 < bs)
            .map(|o| o.1)
            .filter(|_| bm.format_version >= 8)
            .unwrap_or(bs);
        let (bs, be) = (
            before.min(bs),
            objs.iter().find(|o| o.0 >= be).map_or(be, |o| o.0),
        );
        cuts = cuts
            .into_iter()
            .flat_map(|(s, e, w)| {
                if be <= s || bs >= e {
                    return vec![(s, e, w)];
                }
                let mut v = vec![];
                if bs > s {
                    v.push((s, bs, w))
                }
                if be < e {
                    v.push((be, e, w))
                }
                v
            })
            .collect();
    }
    for o in objs.iter().filter(|o| o.2) {
        cuts = cuts
            .into_iter()
            .flat_map(|(s, e, w)| {
                let (x, y) = (o.0.max(s), o.1.min(e));
                if x >= y {
                    return vec![(s, e, w)];
                }
                let mut v = vec![];
                if x > s {
                    v.push((s, x, w))
                }
                v.push((x, y, w * 0.25));
                if y < e {
                    v.push((y, e, w))
                }
                v
            })
            .collect();
    }
    cuts
}

/// HP drain rate per ms and the HP gain multipliers (mul, mulB).
/// Also each object's HP after the last (perfect) pass reached it (stable's `MaxHp`, what the ranking graph divides by).
fn calibrate(bm: &Beatmap, s: &Setup, mods: i32) -> (f64, f64, f64, Vec<f64>) {
    let r = |a, b, c| range(s.hpdr, a, b, c, mods);
    let (t1, t2, t3, t4) = (
        r(195.0, 160.0, 60.0),
        r(198.0, 170.0, 80.0),
        r(198.0, 180.0, 80.0),
        r(8.0, 4.0, 0.0),
    );
    let (mut rate, mut mul, mut mulb) = (0.05f64, 1.0f64, 1.0f64);
    let n = s.objs.len();
    if n == 0 {
        return (rate, mul, mulb, vec![]);
    }
    let mut max_hp = vec![0.0; n];
    loop {
        let (mut hp, mut unc) = (200.0f64, 200.0f64);
        let (mut t, mut bi, mut cnt) = (s.objs[0].start - s.preempt, 0, 0);
        let mut restart = false;
        let drain = |hp: &mut f64, unc: &mut f64, x: f64| {
            *hp = (*hp - x).max(0.0);
            *unc = (*unc - x).max(0.0)
        };
        let apply = |hp: &mut f64, unc: &mut f64, mul: f64, mulb: f64, code: i32| {
            let d = hp_delta(code, s.hpdr, mods, mul, mulb);
            if d > 0.0 {
                *unc += d;
                *hp = (*hp + d).min(200.0)
            } else {
                drain(hp, unc, -d)
            }
        };
        for (i, o) in s.objs.iter().enumerate() {
            let mut blen = 0;
            if let Some(&(bs, be)) = bm.breaks.get(bi) {
                if bs >= t && be <= o.start {
                    blen = if bm.format_version < 8 {
                        be - bs
                    } else {
                        be - t
                    };
                    bi += 1
                }
            }
            drain(&mut hp, &mut unc, rate * (o.start - t - blen) as f64);
            t = o.end;
            if hp <= t1 {
                restart = true;
                rate *= 0.96;
                break;
            }
            let obj_drain = rate * (o.end - o.start) as f64;
            let over = (obj_drain - hp).max(0.0);
            drain(&mut hp, &mut unc, obj_drain);
            if let Some(sl) = &o.slider {
                let slides = sl.slides as usize;
                for _ in 0..slides + 1 {
                    apply(&mut hp, &mut unc, mul, mulb, HEAD)
                }
                for _ in 0..sl.score_points.len().saturating_sub(slides) {
                    apply(&mut hp, &mut unc, mul, mulb, TICK)
                }
            } else if o.spinner {
                for _ in 0..o.sp.req {
                    apply(&mut hp, &mut unc, mul, mulb, 8192)
                }
            }
            if over > 0.0 && hp - over <= t1 {
                restart = true;
                rate *= 0.96;
                break;
            }
            if o.last_of_combo {
                apply(&mut hp, &mut unc, mul, mulb, 1028);
                if hp < t2 {
                    cnt += 1;
                    if cnt > 2 {
                        mulb *= 1.07;
                        mul *= 1.03;
                        restart = true;
                        break;
                    }
                }
            } else {
                apply(&mut hp, &mut unc, mul, mulb, H300);
            }
            max_hp[i] = hp;
        }
        if !restart && hp < t3 {
            restart = true;
            rate *= 0.94;
            mulb *= 1.01;
            mul *= 1.01;
        }
        if !restart && (unc - 200.0) / (n as f64) < t4 {
            restart = true;
            rate *= 0.96;
            mulb *= 1.02;
            mul *= 1.01;
        }
        if !restart {
            return (rate, mul, mulb, max_hp);
        }
    }
}

/// stable's Auto replay (the std ruleset's frame generator), frame for frame: M1/M2 (bits 1/2) alternating on
/// streams, eased moves at 16.67 ms (x rate) steps, sliders through the ball's Movement transforms, spinners on a radius-50 circle.
/// Frames with equal times keep their insertion order (a circle's press and release share its start time).
/// Objects ending before the replay's start time are skipped (and never judged, `Session::new`); the start is 0 for a fresh play
/// (stable can also turn Auto on mid-play, which osmium has no control for).
/// `start`: objects ending before it get no frames (stable's replay start time; 0 for a normal play).
#[allow(clippy::neg_cmp_op_on_partial_ord)] // `!(x > y)` is deliberately true for NaN
pub fn auto_inputs(bm: &Beatmap, mods: i32, start: i32) -> Vec<Input> {
    // (the Lazer mod: lazer's own Autoplay)
    if mods & score::Mods::LAZER != 0 {
        return lazer::auto_inputs(bm, mods);
    }
    let s = setup(bm, mods, Opts::default().window_height);
    if s.objs.is_empty() {
        return vec![];
    }
    // (song ms per real ms) and (real ms per song ms)
    let to_song = |x: f64| x * score::rate(mods);
    let to_real = |x: f64| x / score::rate(mods);
    // (Vector2): times narrowed to float
    let interp = |a: (f32, f32), b: (f32, f32), t: f64, t0: f64, t1: f32, e: i32| {
        let (n, d) = ((t - t0) as f32, (t1 as f64 - t0) as f32);
        if d == 0.0 || n == 0.0 {
            return a;
        }
        let f = |a: f32, b: f32| {
            crate::storyboard::ease(e, n as f64, a as f64, (b - a) as f64, d as f64) as f32
        };
        (f(a.0, b.0), f(a.1, b.1))
    };
    // List.Insert at the end of the run of equal times
    let insert = |l: &mut Vec<Input>, f: Input| {
        let i = l.partition_point(|x| x.t <= f.t);
        l.insert(i, f)
    };
    let len = |v: (f32, f32)| (v.0 * v.0 + v.1 * v.1).sqrt();
    let frame = |t: i32, p: (f32, f32), keys: i32| Input {
        t,
        x: p.0,
        y: p.1,
        keys,
    };
    // Autopilot generates the cursor with delayed moves and InOutCubic
    let delayed = mods & score::Mods::RELAX2 != 0;
    let easing = if delayed { 8 } else { 1 };
    let first = s.objs[0].start;
    let mut l = vec![];
    insert(&mut l, frame(-100000, (256.0, 500.0), 0));
    insert(&mut l, frame(first - 1500, (256.0, 500.0), 0));
    insert(&mut l, frame(first - 1000, (256.0, 192.0), 0));
    let step = to_song(1000.0 / 60.0) as f32;
    // the times of a move's in-between frames. Stable never gets done with an object weeks away (Aspire): its float time stops moving, or
    // the frames fill the memory. Here such a move has frames for its first hour.
    let steps = |from: f32, to: f32| {
        std::iter::successors(Some(from + step), move |&t| {
            Some(t + step).filter(|&n| n > t)
        })
        .take_while(move |&t| t < to)
        .take(216_000)
    };
    let centre = (256.0f32, 192.0f32);
    let wait = to_song(100.0) as i32;
    let [_, w100, w50] = s.w;
    let mut alt = 0;
    for (i, o) in s.objs.iter().enumerate() {
        if o.end < start {
            continue;
        }
        let off = o.stack as f32 * s.radius / 10.0;
        let moves: Vec<_> = o.slider.as_ref().map_or(vec![], |sl| {
            sl.movements()
                .map(|(a, b, t0, t1)| ((a.0 - off, a.1 - off), (b.0 - off, b.1 - off), t0, t1))
                .collect()
        });
        let end_pos = moves.last().map_or(o.pos, |m| m.1);
        if delayed && i > 0 {
            let p = &s.objs[i - 1];
            let p_off = p.stack as f32 * s.radius / 10.0;
            let p_end = p
                .slider
                .as_ref()
                .and_then(|sl| sl.movements().last())
                .map_or(p.pos, |m| (m.1 .0 - p_off, m.1 .1 - p_off));
            // (lead before this object, wait after the previous one)
            if let Some((w, h)) = [(400, w50), (w50, w50), (w100, w100)]
                .into_iter()
                .find(|&(w, h)| o.start - w > p.end + h + 50)
            {
                if !p.spinner && o.start - p.end < 1000 {
                    insert(&mut l, frame(p.end + h, p_end, 0))
                }
                if !o.spinner {
                    insert(&mut l, frame(o.start - w, o.pos, 0))
                }
            }
        }
        let mut target = o.pos;
        let mut ease = easing;
        let mut dir = -1.0f32;
        if o.spinner {
            let last = *l.last().unwrap();
            target = (last.x, last.y);
            let mut v = (centre.0 - target.0, centre.1 - target.1);
            let d = len(v);
            let k = ((d * d - 2500.0) as f64).sqrt() as f32;
            if !(d > 50.0) {
                target = if d > 0.0 {
                    let f = 50.0 / d;
                    (centre.0 - v.0 * f, centre.1 - v.1 * f)
                } else {
                    (centre.0, centre.1 - 50.0)
                };
            } else {
                let a = (50.0 / d).asin();
                dir = if !(a > 0.0) { 1.0 } else { -1.0 };
                let (c, sn) = ((a as f64).cos() as f32, (a as f64).sin() as f32);
                v.0 = v.0 * c - v.1 * sn;
                v.1 = v.0 * sn + v.1 * c; // uses the already-rotated x, as stable does
                let n = 1.0 / len(v);
                v = (v.0 * n * k, v.1 * n * k);
                target = (target.0 + v.0, target.1 + v.1);
                ease = 2;
            }
        }
        {
            let mut from = *l.last().unwrap();
            let at = o.start - (s.preempt - wait).max(0);
            if at > from.t {
                from = Input { t: at, ..from };
                insert(&mut l, from)
            }
            let p0 = (from.x, from.y);
            let real = to_real((o.start - from.t) as f64);
            if real > 0.0
                && (len((p0.0 - target.0, p0.1 - target.1)) as f64
                    > s.radius as f64 * (1.5 + 100.0 / real)
                    || real >= 266.0)
            {
                for t in steps(from.t as f32, o.start as f32) {
                    insert(
                        &mut l,
                        frame(
                            t as i32,
                            interp(p0, target, t as f64, from.t as f64, o.start as f32, ease),
                            from.keys,
                        ),
                    );
                }
                alt = 0;
            } else {
                alt += 1;
            }
        }
        let mut btn = if alt % 2 == 0 { 1 } else { 2 };
        let mut press = frame(o.start, target, btn);
        let mut release = frame(o.end + o.spinner as i32, end_pos, 0);
        // still holding through an earlier slider / spinner: press the other button, drop the earlier object's frames this one covers
        if let Some(k) = l.partition_point(|x| x.t <= press.t).checked_sub(1) {
            let held = l[k].keys;
            if held != 0 {
                if held == btn {
                    btn = 3 & !btn;
                    press.keys = btn
                }
                let k2 = l.partition_point(|x| x.t <= release.t);
                if k + 1 < l.len() {
                    l.drain(k + 1..k + 1 + k2.saturating_sub(k + 1));
                }
                let n = l.len();
                for j in k + 1..n {
                    if j < n - 1 || l[j].keys == held {
                        l[j].keys = btn
                    }
                }
            }
        }
        insert(&mut l, press);
        if o.spinner {
            let v = (target.0 - centre.0, target.1 - centre.1);
            let a0 = if len(v) == 0.0 {
                0.0
            } else {
                (v.1 as f64).atan2(v.0 as f64) as f32
            };
            let at = |el: f64| {
                let a = (to_real(el) as f32 * dir / 20.0 + a0) as f64;
                (
                    centre.0 + (a.cos() * 50.0) as f32,
                    centre.1 + (a.sin() * 50.0) as f32,
                )
            };
            for t in steps(o.start as f32, o.end as f32) {
                insert(
                    &mut l,
                    frame(t as i32, at((t - o.start as f32) as f64), btn),
                );
            }
            let p = at((o.end - o.start) as f64);
            insert(&mut l, frame(o.end, p, btn));
            (release.x, release.y) = p;
        } else if o.slider.is_some() {
            let mut last = 0;
            for &(a, b, t0, t1) in &moves {
                if last != 0 && ((t1 - last) as f32) < step {
                    continue;
                }
                if (t1 - t0) as f32 > step * 2.0 {
                    for t in steps(t0 as f32, t1 as f32) {
                        insert(
                            &mut l,
                            frame(
                                t as i32,
                                interp(a, b, t as f64, t0 as f64, t1 as f32, 0),
                                btn,
                            ),
                        );
                    }
                } else {
                    insert(&mut l, frame(t0, a, btn));
                    last = t0;
                }
            }
            insert(&mut l, frame(o.end, end_pos, btn));
        }
        if l.last().unwrap().t <= release.t {
            insert(&mut l, release)
        }
    }
    l
}

/// Judge a play. `inputs` must be sorted by time (song ms). Key bits as in .osr: M1=1 M2=2 K1=4 K2=8.
pub fn judge(bm: &Beatmap, mods: i32, inputs: &[Input]) -> Judged {
    judge_with(bm, mods, inputs, Opts::default())
}

pub fn judge_with(bm: &Beatmap, mods: i32, inputs: &[Input], opts: Opts) -> Judged {
    let mut s = Session::new(bm, mods, opts);
    for &i in inputs {
        s.push(i)
    }
    s.replay = true;
    let t_end = s.t_end;
    s.advance_to(t_end);
    s.snapshot(bm, false)
}

/// Incremental judge: push input frames as they happen (non-decreasing `t`), `advance_to` the clock (1 ms steps), `snapshot` at any time.
/// `judge_with` is this driven over a recorded replay.
pub struct Session {
    r: Run,
    drain: Vec<(i32, i32, f64)>,
    rate: f64,
    mods: i32,
    inputs: Vec<Input>,
    k: usize,
    prev_keys: i32,
    /// replay catch-up updates run at this ms (stable repeats its update for a frame more than 16 ms behind, at most 30 times a frame)
    catch_up: (i32, u32),
    /// press spans per overlay lamp of `inputs`, kept up as frames come in (`Judged::key_spans`)
    key_spans: std::sync::Arc<[Vec<(i32, i32)>; 4]>,
    lamps: [bool; 4],
    mania: Option<Box<ManiaRun>>,
    catch: Option<Box<CatchRun>>,
    taiko: Option<Box<TaikoRun>>,
    max_hp: std::sync::Arc<Vec<f64>>,
    /// live play: this update's real-time length in ms, set by the game (None: the song time since the last update over the play rate)
    pub elapsed_now: Option<f64>,
    /// inputs are a recorded replay (frames only where stable recorded them) rather than live polling
    pub replay: bool,
    /// the replay is generated (Auto)
    pub generated: bool,
    /// live play: this update's 60 Hz flag, set by the game from its clock (None: ticked here from song time / the play rate)
    pub sixty_now: Option<bool>,
    live_clock: SixtyClock,
    /// next step to run
    t: i32,
    pub t_start: i32,
    /// end of the map (+500 ms)
    pub t_end: i32,
    /// intro skips (from, to): the song time jumped
    skips: Vec<(i32, i32)>,
    /// the live snapshots' health-bar display so far
    disp: std::cell::RefCell<DispCache>,
    /// the events and spinner frames handed out by the last snapshot, reused while nothing was added
    shared: std::cell::RefCell<(
        crate::shared::Shared<Event>,
        crate::shared::Shared<SpinSample>,
    )>,
    shared_lazer: std::cell::RefCell<Option<std::sync::Arc<lazer::LazerPlay>>>,
    /// the Lazer mod's replay frames were cleaned up as lazer reads them
    lazer_frames: bool,
}

impl Session {
    pub fn new(bm: &Beatmap, mods: i32, opts: Opts) -> Self {
        let mut s = setup(bm, mods, opts.window_height);
        let (rate, mul, mulb, max_hp) = calibrate(bm, &s, mods);
        let drain = drain_intervals(
            bm,
            &s.objs
                .iter()
                .map(|o| (o.start, o.end, o.spinner))
                .collect::<Vec<_>>(),
        );
        let rate = if mods & score::Mods::HALF_TIME != 0 {
            rate * score::rate(mods)
        } else {
            rate
        };
        // the Lazer mod: osu!(lazer)'s rules for an osu! play (its own drain, approach time, circle size and windows)
        let osu =
            opts.mania.is_none() && opts.catch.is_none() && !opts.taiko && bm.target.is_none();
        let start = opts.start.max(0);
        if mods & 0x800 != 0 {
            for o in s.objs.iter_mut().filter(|o| o.end < start) {
                (o.judged, o.head_judged) = (true, true)
            }
        }
        let lz = (osu && mods & score::Mods::LAZER != 0)
            .then(|| lazer::Lazer::new(bm, mods, &mut s.objs, s.radius, opts.version));
        let (rate, drain, max_hp) = match &lz {
            Some((_, r, d, ..)) => (*r, d.clone(), vec![200.0; s.objs.len()]),
            None => (rate, drain, max_hp),
        };
        let lz = lz.map(|(l, _, _, preempt, radius, w)| {
            (s.preempt, s.radius, s.w) = (preempt, radius, w);
            Box::new(l)
        });
        // Target Practice: no drain (and no health bar)
        let rate = if bm.target.is_some() { 0.0 } else { rate };
        let time_rate = score::rate(mods);
        let (t_end, t_start) = (
            s.objs
                .iter()
                .map(|o| o.end)
                .max()
                .unwrap_or(0)
                .wrapping_add(500),
            s.objs
                .first()
                .map_or(0, |o| o.start)
                .wrapping_sub(s.preempt + 1),
        );
        // (Auto marked objects that end before the play's start (0, or the replay start time) as hit above: they are never judged)
        let v2 = (mods & score::Mods::SCORE_V2 != 0).then(|| ScoreV2::new(&s.objs, mods));
        let r = Run {
            mods,
            old_spinner: opts.version < 20190510,
            hpdr: s.hpdr,
            dm: s.dm,
            mm: s.mm,
            mul,
            mulb,
            rate,
            time_rate,
            objs: s.objs,
            drain: drain.clone(),
            hp: 200.0,
            hp_t: t_start,
            score: 0,
            combo: 0,
            n: [0; 4],
            gk: (0, 0),
            c100: 0,
            c50miss: 0,
            events: vec![],
            fail: None,
            follow: Default::default(),
            spins: vec![],
            shakes: Default::default(),
            tracking: vec![],
            w: s.w,
            radius: s.radius,
            preempt: s.preempt,
            prev_btn: 0,
            bst: [0; 3],
            held: false,
            lnew: false,
            rnew: false,
            replay: false,
            frame: false,
            last_scorable: 0,
            sixty: false,
            update: 0,
            v2,
            target: bm.target.as_ref().map(|g| TargetRun {
                rng: g.rng.clone(),
                hits: Default::default(),
                ended: None,
                timing: bm.timing_points.clone(),
            }),
            aim: None,
            recoveries: if mods & 0x20 == 0 && mods & score::Mods::EASY != 0 {
                2
            } else {
                0
            },
            recovered: Default::default(),
            replay_to_end: opts.replay_to_end,
            test: opts.test,
            continuous: opts.continuous,
            emptied: None,
            lazer: lz,
            unscorable: vec![],
            auto: false,
        };
        let mut session = Self {
            r,
            drain,
            rate,
            mods,
            inputs: vec![],
            k: 0,
            prev_keys: 0,
            catch_up: (i32::MIN, 0),
            key_spans: Default::default(),
            lamps: [false; 4],
            mania: None,
            catch: None,
            taiko: None,
            max_hp: std::sync::Arc::new(max_hp),
            elapsed_now: None,
            replay: false,
            generated: false,
            sixty_now: None,
            live_clock: SixtyClock::default(),
            t: t_start,
            t_start,
            t_end,
            skips: vec![],
            disp: Default::default(),
            shared: Default::default(),
            shared_lazer: Default::default(),
            lazer_frames: false,
        };
        if let Some(mo) = opts.mania {
            let stage = mo.stage(bm, mods);
            let (notes, load_error) =
                match mania::notes(bm, &stage, &stage.physical_map(mods, mo.seed)) {
                    Ok(n) => (n, None),
                    Err(e) => (vec![], Some(e)),
                };
            let mut j = mania::judge::Judge::new(
                bm,
                mods,
                notes,
                stage.columns,
                mo.relative_speed,
                mo.hit_position,
            );
            (j.replay_to_end, j.continuous) = (opts.replay_to_end, opts.continuous);
            // Auto marks notes that end before the play's start (0) as hit: they are never judged
            if mods & 0x800 != 0 {
                j.skip_before(start)
            }
            let n = j.notes();
            (session.t_start, session.t_end) = (
                n.first()
                    .map_or(0, |x| x.start)
                    .wrapping_sub(j.preempt() + 1),
                n.iter().map(|x| x.end).max().unwrap_or(0).wrapping_add(500),
            );
            session.t = session.t_start;
            // a later start: the song jumps there (stable seeks the audio), nothing runs before it (0 is the normal start, whose lead-in
            // can begin before song time 0)
            let t = (opts.start > 0 && start > session.t_start).then_some(start);
            session.mania = Some(Box::new(ManiaRun {
                j,
                t,
                k: 0,
                keys: 0,
                load_error,
            }));
        } else if let Some(co) = opts.catch {
            let width = catch::catcher_width(bm, mods, opts.window_height);
            let (objs, load_error) = match catch::objects(bm, mods, width, co.combo_colours) {
                Ok(o) => (o, None),
                Err(e) => (vec![], Some(e)),
            };
            let mut j = catch::judge::Judge::new(bm, mods, objs, width);
            (j.replay_to_end, j.continuous) = (opts.replay_to_end, opts.continuous);
            if mods & 0x800 != 0 {
                j.skip_before(start)
            }
            let o = j.objects();
            (session.t_start, session.t_end) = (
                o.first()
                    .map_or(0, |x| x.start)
                    .wrapping_sub(j.preempt() + 1),
                o.iter()
                    .map(|x| x.start)
                    .max()
                    .unwrap_or(0)
                    .wrapping_add(500),
            );
            session.t = session.t_start;
            let t = (opts.start > 0 && start > session.t_start).then_some(start);
            let objs = std::sync::Arc::new(j.objects().to_vec());
            session.catch = Some(Box::new(CatchRun {
                j,
                objs,
                t,
                k: None,
                dash: false,
                load_error,
                last: Default::default(),
            }));
        } else if opts.taiko {
            let objs = taiko::objects(bm, mods, mods & score::Mods::SCORE_V2 != 0);
            let mut j = taiko::judge::Judge::new(bm, mods, objs);
            (j.replay_to_end, j.continuous) = (opts.replay_to_end, opts.continuous);
            if mods & 0x800 != 0 {
                j.skip_before(start)
            }
            let o = j.objects();
            (session.t_start, session.t_end) = (
                o.first()
                    .map_or(0, |x| x.start)
                    .wrapping_sub(j.preempt() + 1),
                o.iter().map(|x| x.end).max().unwrap_or(0).wrapping_add(500),
            );
            session.t = session.t_start;
            let t = (opts.start > 0 && start > session.t_start).then_some(start);
            let objs = std::sync::Arc::new(j.objects().to_vec());
            let max_hp = std::sync::Arc::new(vec![200.0; objs.len()]);
            session.taiko = Some(Box::new(TaikoRun {
                j,
                objs,
                t,
                k: None,
                held: 0,
                last: Default::default(),
                max_hp,
            }));
        } else if opts.start > 0 && start > session.t_start {
            (session.t, session.r.hp_t) = (start, start);
            // no drain before it; the health bar's intro fill takes the jump in one step
            for d in [&mut session.drain, &mut session.r.drain] {
                d.retain_mut(|d| {
                    d.0 = d.0.max(start);
                    d.0 < d.1
                })
            }
            session.skips.push((session.t_start, start));
        }
        session
    }

    /// A mania play: why the map can't be converted (stable's loader would throw).
    pub fn mania_load_error(&self) -> Option<&str> {
        self.mania.as_ref()?.load_error.as_deref()
    }
    /// A catch play: why the map can't be converted (stable's loader would throw).
    pub fn catch_load_error(&self) -> Option<&str> {
        self.catch.as_ref()?.load_error.as_deref()
    }
    pub fn is_catch(&self) -> bool {
        self.catch.is_some()
    }
    pub fn is_taiko(&self) -> bool {
        self.taiko.is_some()
    }
    /// A taiko play passed its end check (the bar over half full at 200 ms past the last object).
    pub fn completed(&self) -> bool {
        self.taiko.as_ref().is_some_and(|c| c.j.is_completed())
    }
    /// A taiko play's objects (empty otherwise).
    pub fn taiko_objects(&self) -> &[taiko::TaikoObject] {
        self.taiko.as_ref().map_or(&[], |c| &c.objs)
    }
    /// A taiko play's drum presses so far.
    pub fn taiko_drums(&self) -> &[taiko::judge::Drum] {
        self.taiko.as_ref().map_or(&[], |c| c.j.drums())
    }
    /// A catch play's objects (empty otherwise).
    pub fn catch_objects(&self) -> &[catch::CatchObject] {
        self.catch.as_ref().map_or(&[], |c| &c.objs)
    }
    /// A catch play's results so far (with what the plate did).
    pub fn catches(&self) -> &[catch::judge::Catch] {
        self.catch.as_ref().map_or(&[], |c| c.j.catches())
    }
    /// How many catch results there are so far.
    pub fn catch_count(&self) -> usize {
        self.catch.as_ref().map_or(0, |c| c.j.catches().len())
    }
    /// A catch play's catcher now.
    pub fn catcher(&self) -> Option<catch::judge::Catcher> {
        self.catch.as_ref().map(|c| c.j.catcher())
    }
    pub fn is_mania(&self) -> bool {
        self.mania.is_some()
    }
    /// A mania play's notes (empty for osu!).
    pub fn mania_notes(&self) -> &[crate::mania::Note] {
        self.mania.as_ref().map_or(&[], |m| m.j.notes())
    }
    /// The mania preempt (0 outside mania).
    pub fn mania_preempt(&self) -> i32 {
        self.mania.as_ref().map_or(0, |m| m.j.preempt())
    }

    /// Player's active-play window: first object − preempt to last object end + the 50 window.
    /// Song times of the play between its lead-in and outro (stable's break mode is off): from the first object's approach (mania:
    /// the first note minus the mania preempt, the time a note scrolls in, rather than the approach rate's) to the last end + the 50 window.
    pub fn active_span(&self) -> (i32, i32) {
        let from = self
            .mania
            .as_ref()
            .and_then(|m| Some(m.j.notes().first()?.start - m.j.preempt()))
            .unwrap_or(self.t_start)
            + 1;
        (
            from,
            self.t_end - 500
                + self
                    .mania
                    .as_ref()
                    .map_or(self.r.w[2], |m| m.j.play.windows.w50),
        )
    }

    /// Time of the next step (everything before it is judged).
    pub fn now(&self) -> i32 {
        if let Some(c) = &self.catch {
            return c.t.unwrap_or(self.t);
        }
        if let Some(c) = &self.taiko {
            return c.t.unwrap_or(self.t);
        }
        self.mania
            .as_ref()
            .map_or(self.t, |m| m.t.unwrap_or(self.t))
    }
    /// The song starts at `t`: no updates before it (an Aspire map's `first` object can lie weeks earlier, even so near the int limit that
    /// `t_start` wrapped past it).
    pub fn start_from(&mut self, t: i32, first: i32) {
        if self.t_start >= t && self.t_start <= first {
            return;
        }
        let wrapped = self.t_start > first;
        self.t_start = t;
        if wrapped || self.t < t {
            (self.t, self.r.hp_t) = (t, t)
        }
        for own in [
            self.mania.as_mut().map(|m| &mut m.t),
            self.catch.as_mut().map(|c| &mut c.t),
            self.taiko.as_mut().map(|k| &mut k.t),
        ]
        .into_iter()
        .flatten()
        {
            own.get_or_insert(t);
        }
    }
    /// Target Practice: when a miss ended the play (stable then goes to the results).
    pub fn target_ended(&self) -> Option<i32> {
        self.r.target.as_ref()?.ended
    }
    /// Fail the play at `t` now (an add-on's rule), unless it already failed.
    pub fn force_fail(&mut self, t: i32) {
        let f = if let Some(c) = &mut self.catch {
            &mut c.j.fail
        } else if let Some(c) = &mut self.taiko {
            &mut c.j.fail
        } else if let Some(m) = &mut self.mania {
            &mut m.j.fail
        } else {
            &mut self.r.fail
        };
        f.get_or_insert(t);
    }
    pub fn failed(&self) -> Option<i32> {
        if let Some(c) = &self.catch {
            return c.j.fail;
        }
        if let Some(c) = &self.taiko {
            return c.j.fail;
        }
        self.mania.as_ref().map_or(self.r.fail, |m| m.j.fail)
    }
    /// a multiplayer play (`Opts::continuous`): song time the bar last emptied with no Easy lives left (stable's fail that the play goes on through)
    pub fn emptied(&self) -> Option<i32> {
        if let Some(c) = &self.catch {
            return c.j.emptied;
        }
        if let Some(c) = &self.taiko {
            return c.j.emptied;
        }
        self.mania.as_ref().map_or(self.r.emptied, |m| m.j.emptied)
    }
    /// Easy lives used so far, and the real HP now
    pub fn recoveries(&self) -> usize {
        if let Some(c) = &self.catch {
            return c.j.recovered.len();
        }
        if let Some(c) = &self.taiko {
            return c.j.recovered.len();
        }
        self.mania
            .as_ref()
            .map_or(self.r.recovered.len(), |m| m.j.recovered.len())
    }
    pub fn hp(&self) -> f64 {
        if let Some(c) = &self.catch {
            return c.j.hp;
        }
        if let Some(c) = &self.taiko {
            return c.j.hp;
        }
        self.mania.as_ref().map_or(self.r.hp, |m| m.j.hp)
    }
    pub fn push(&mut self, i: Input) {
        let now = Judged::lamps(i.keys);
        for l in 0..4 {
            if now[l] && !self.lamps[l] {
                std::sync::Arc::make_mut(&mut self.key_spans)[l].push((i.t, i32::MAX))
            }
            if !now[l] && self.lamps[l] {
                std::sync::Arc::make_mut(&mut self.key_spans)[l]
                    .last_mut()
                    .unwrap()
                    .1 = i.t
            }
        }
        self.lamps = now;
        self.inputs.push(i)
    }
    /// The song was seeked from `from` to `to` (intro skip): the HP display's intro fill takes the whole jump in one frame.
    pub fn skip(&mut self, from: i32, to: i32) {
        self.skips.push((from, to))
    }
    /// A tag play: the objects (by index) other players play; their results don't count towards the score.
    pub fn set_unscorable(&mut self, v: Vec<bool>) {
        self.r.unscorable = v
    }
    /// The osu! hit windows (300, 100, 50) in ms.
    pub fn hit_windows(&self) -> [i32; 3] {
        self.r.w
    }
    /// The first osu! object starting at `start`, if a slider: its tick / repeat / end times, the ticks hit so far (its head counts
    /// as one) and its end time.
    pub fn slider_at(&self, start: i32) -> Option<(&[i32], i32, i32)> {
        let o = self.r.objs.iter().find(|o| o.start == start)?;
        o.slider
            .as_ref()
            .map(|sl| (sl.score_points.as_slice(), o.hit_pts, o.end))
    }
    /// An osu! object was judged (a slider: at its end; stable's `IsHit`).
    pub fn judged(&self, oi: usize) -> bool {
        self.r.objs.get(oi).is_some_and(|o| o.judged)
    }
    pub fn events(&self) -> &[Event] {
        if let Some(c) = &self.catch {
            return &c.j.events;
        }
        if let Some(c) = &self.taiko {
            return &c.j.events;
        }
        self.mania.as_ref().map_or(&self.r.events, |m| &m.j.events)
    }
    /// ScoreV2's (combo portion, bonus portion) so far (stable's `ScoreProcessor.ComboPortion` / `BonusPortion`; mania has no bonus);
    /// None with classic scoring.
    pub fn v2_portions(&self) -> Option<(f64, f64)> {
        if let Some(c) = &self.catch {
            return c.j.v2_portion().map(|p| (p, 0.0));
        }
        if let Some(c) = &self.taiko {
            return c.j.v2_portions();
        }
        match &self.mania {
            Some(m) => m.j.v2_portion().map(|p| (p, 0.0)),
            None => self.r.v2.as_ref().map(|v| (v.combo_portion, v.bonus)),
        }
    }
    /// A mania play's stage state so far (sounds, lights, note states).
    pub fn mania_play(&self) -> Option<&mania::judge::ManiaPlay> {
        self.mania.as_ref().map(|m| &m.j.play)
    }
    /// sliders whose ball is tracked right now: (object, tracking since)
    /// stable's `FindCircleAt` in the hittable range (osu!): the first object whose window (from its approach start to its 50 window's
    /// end) holds `t`, not hit yet, with its start within the circle radius of `p`; its end position for a slider, else its position.
    pub fn circle_at(&self, t: i32, p: (f32, f32)) -> Option<(f32, f32)> {
        let r = &self.r;
        let r2 = r.radius * r.radius;
        let hi = r.objs.partition_point(|o| o.start <= t + r.preempt);
        // objects whose 50 window has passed can't match: start from the first still open (a live play asks every input poll)
        let lo = r.objs[..hi].partition_point(|o| o.start + r.w[2] < t);
        let (i, o) = r.objs[lo..hi]
            .iter()
            .enumerate()
            .map(|(i, o)| (lo + i, o))
            .find(|(_, o)| {
                let hit = if o.slider.is_some() {
                    o.head_judged
                } else {
                    o.judged
                };
                !hit && t <= o.start + r.w[2]
                    && (p.0 - o.pos.0).powi(2) + (p.1 - o.pos.1).powi(2) <= r2
            })?;
        Some(
            o.slider
                .as_ref()
                .map_or(o.pos, |s| r.slider_pos(i, s.position_at(o.end))),
        )
    }

    pub fn open_follow(&self) -> Vec<(usize, i32)> {
        self.r
            .tracking_now()
            .map(|(i, o)| (i, o.track_since))
            .collect()
    }
    /// Under the Lazer mod with Relax: the buttons Relax holds now (lazer records those in the play's replay).
    pub fn lazer_relax_keys(&self) -> Option<i32> {
        self.r.lazer_relax_keys()
    }
    /// most recent spinner frame
    pub fn last_spin(&self) -> Option<SpinSample> {
        self.r.spins.last().copied()
    }
    /// A slider's ball (stacked osu!px) at song time `t`.
    pub fn ball(&self, oi: usize, t: i32) -> Option<(f32, f32)> {
        self.r
            .objs
            .get(oi)?
            .slider
            .as_ref()
            .map(|s| self.r.slider_pos(oi, s.ball_at(t)))
    }

    /// Judge every millisecond up to and including `t_to - 1`.
    pub fn advance_to(&mut self, t_to: i32) {
        if self.catch.is_some() {
            return self.advance_catch(t_to);
        }
        if self.taiko.is_some() {
            return self.advance_taiko(t_to);
        }
        if let Some(m) = self.mania.as_mut() {
            // mania runs from the first call on (a press in the lead-in plays the column's first note's sound); one update per ms with the keys of
            // the last frame at or before it
            m.j.replay = self.replay;
            if !self.replay {
                // live play: one update per call, at its time (stable judges once per frame, with the keys as polled then; a frame at the
                // same song time as the last is an update too)
                let t = t_to - 1;
                if m.j.fail.is_none() && m.t.is_none_or(|p| t >= p - 1) {
                    while m.k < self.inputs.len() && self.inputs[m.k].t <= t {
                        m.keys = self.inputs[m.k].keys;
                        m.k += 1
                    }
                    m.j.step(t, m.keys);
                    // stable's pass check: the first update past the last note's end + 200 ms (t_end is that end + 500)
                    if t > self.t_end - 300 {
                        m.j.complete()
                    }
                    m.t = Some(t + 1);
                    self.t = t + 1;
                }
                return;
            }
            let mut t = m.t.unwrap_or((t_to - 1).min(self.t_start));
            while t < t_to && m.j.fail.is_none() {
                // replay frames sharing this ms each get their own update (playback takes one frame per update), as for osu!
                // a frame more than 16 ms behind (a replay listed out of time order) is its own update at its own time, up to 30 in
                // a game frame (mania replays don't skip frames)
                let mut catch_up = 0;
                loop {
                    let mut split = false;
                    let mut at = t;
                    if self.replay
                        && catch_up < 30
                        && m.k < self.inputs.len()
                        && self.inputs[m.k].t < t - 16
                    {
                        catch_up += 1;
                        (m.keys, at, split) = (self.inputs[m.k].keys, self.inputs[m.k].t, true);
                        m.k += 1;
                    }
                    while !split
                        && m.k < self.inputs.len()
                        && self.inputs[m.k].t <= t
                        && !(self.replay && self.inputs[m.k].t < t - 16)
                    {
                        m.keys = self.inputs[m.k].keys;
                        m.k += 1;
                        split = self.replay
                            && self.inputs[m.k - 1].t == t
                            && self.inputs.get(m.k).is_some_and(|i| i.t == t);
                        if split {
                            break;
                        }
                    }
                    if m.k >= self.inputs.len() && self.replay {
                        m.j.replay_to_end = true
                    }
                    m.j.step(at, m.keys);
                    if !split || m.j.fail.is_some() {
                        break;
                    }
                }
                if t > self.t_end - 300 {
                    m.j.complete()
                }
                t += 1;
            }
            m.t = Some(t);
            self.t = t;
            return;
        }
        // a replay under the Lazer mod: lazer's playback
        if self.r.lazer.is_some() && self.replay {
            return self.advance_lazer_replay(t_to);
        }
        // live play: one update per call, at its time (stable judges once per frame with the input as polled then; a frame at the same
        // song time as the last is an update too)
        let live_sixty = (!self.replay).then(|| {
            self.sixty_now
                .take()
                .unwrap_or_else(|| self.live_clock.tick((t_to - 1) as f64 / self.r.time_rate))
        });
        if !self.replay && self.t >= t_to - 1 && self.t <= t_to {
            self.t = t_to - 1
        } else if !self.replay {
            self.t = self.t.max(t_to - 1)
        }
        let r = &mut self.r;
        let inputs = &self.inputs;
        while self.t < t_to && r.fail.is_none() {
            let mut t = self.t;
            let (mut lnew, mut rnew) = (false, false);
            let mut frame_pos = None;
            // replay frames sharing this ms each get their own update: playback takes one frame per update and sets the clock to its time,
            // e.g. Auto's press + release at a circle's start, hold + release at a slider's end
            let mut split = false;
            // a frame more than 16 ms behind the clock (a replay listed out of time order, e.g. real frames after stable's leading
            // placeholder ones): playback takes it as its own update at its own time, first skipping on past frames with no button down
            // and nothing changed (not while spinning), and repeats the update for the next one, up to 30 times a game frame
            if self.catch_up.0 != t {
                self.catch_up = (t, 0)
            }
            if self.replay
                && self.catch_up.1 < 30
                && self.k < inputs.len()
                && inputs[self.k].t < t - 16
            {
                self.catch_up.1 += 1;
                self.k += 1;
                let spinning = r
                    .objs
                    .iter()
                    .find(|o| o.start != o.end && o.start <= t && (o.end >= t || !o.judged))
                    .is_some_and(|o| o.spinner);
                let last = sides(self.prev_keys);
                while self.k < inputs.len()
                    && inputs[self.k].t <= t
                    && sides(inputs[self.k - 1].keys) == 0
                    && last == 0
                    && inputs[self.k - 1].keys == self.prev_keys
                    && !spinning
                {
                    self.k += 1
                }
                let f = inputs[self.k - 1];
                let e = sides(f.keys) & !sides(self.prev_keys);
                (lnew, rnew) = (e & 1 != 0, e & 2 != 0);
                self.prev_keys = f.keys;
                frame_pos = Some((f.x, f.y));
                (t, split) = (f.t, true);
            }
            // (a late frame is left for the catch-up above: its own update, in the next one)
            while !split
                && self.k < inputs.len()
                && inputs[self.k].t <= t
                && !(self.replay && inputs[self.k].t < t - 16)
            {
                // a click is a side (M1|K1 or M2|K2) going from released to pressed: K1 added while M1 is held is not one
                let e = sides(inputs[self.k].keys) & !sides(self.prev_keys);
                (lnew, rnew) = (lnew || e & 1 != 0, rnew || e & 2 != 0);
                self.prev_keys = inputs[self.k].keys;
                frame_pos = Some((inputs[self.k].x, inputs[self.k].y));
                self.k += 1;
                split = self.replay
                    && inputs[self.k - 1].t == t
                    && inputs.get(self.k).is_some_and(|i| i.t == t);
                if split {
                    break;
                }
            }
            // stable's playback scores (spinners) on every new replay frame
            let sixty = frame_pos.is_some();
            if !split {
                self.t += 1
            }
            let pressed = lnew || rnew;
            let k = self.k;
            let clamp = |v: (f32, f32)| (v.0.clamp(-500.0, 1000.0), v.1.clamp(-500.0, 1000.0));
            let cur = clamp(if let (true, Some(p)) = (pressed, frame_pos) {
                p
            } else if k == 0 {
                inputs.first().map_or((0.0, 0.0), |i| (i.x, i.y))
            } else if k >= inputs.len() {
                let i = inputs[k - 1];
                (i.x, i.y)
            } else {
                let (a, b) = (inputs[k - 1], inputs[k]);
                let f = if b.t == a.t {
                    0.0
                } else {
                    (t - a.t) as f32 / (b.t - a.t) as f32
                };
                (a.x + (b.x - a.x) * f, a.y + (b.y - a.y) * f)
            });
            let btn = sides(self.prev_keys);
            let new_press = btn & !r.prev_btn != 0;
            if btn != r.prev_btn {
                r.bst = [btn, r.bst[0], r.bst[1]]
            }
            (r.lnew, r.rnew) = (lnew, rnew);
            if r.lnew || r.rnew {
                r.held = true
            } else if btn == 0 {
                r.held = false
            }
            r.prev_btn = btn;
            (r.replay, r.frame, r.sixty) = (
                self.replay,
                frame_pos.is_some(),
                live_sixty.unwrap_or(sixty),
            );
            r.auto = self.replay || self.prev_keys & TAG_AUTO != 0;
            if self.k >= inputs.len() {
                r.replay_to_end = true
            }
            r.update += 1;
            if r.lazer.is_some() {
                // lazer updates every step, with the cursor between replay frames lerped
                r.lazer_step(t, cur, btn, lnew, rnew);
            } else if !self.replay || frame_pos.is_some() {
                // one click per side that went down (enqueues the handler for a new left and a new right press), then the Player update;
                // with Relax the handler ignores real presses (only its own auto-clicks hit)
                if !r.relax() {
                    for _ in 0..(r.lnew as u8 + r.rnew as u8) {
                        r.click(t, cur)
                    }
                }
                r.step_objects(t, cur, btn, new_press, true);
                if r.sixty {
                    r.last_scorable = t
                }
            } else if r.due(t) {
                // Between two recorded frames. Live stable ticked here too, but it records a frame on every tick with a visible change (button, hit,
                // combo change, tracking change), so a tick here can only have had silent outcomes (misses that leave the combo
                // as it is, slider finals); anything visible must wait for the next frame.
                let snap = r.clone();
                r.step_objects(t, cur, btn, new_press, true);
                let silent = r.events[snap.events.len()..]
                    .iter()
                    .all(|e| e.combo == snap.combo)
                    && r.objs
                        .iter()
                        .zip(&snap.objs)
                        .all(|(a, b)| a.tracking == b.tracking);
                if !silent {
                    *r = snap;
                    r.step_objects(t, cur, btn, new_press, false)
                }
            } else {
                r.step_objects(t, cur, btn, new_press, false);
            }
        }
    }

    /// `advance_to` for a replay under the Lazer mod, as lazer plays one back: its frames cleaned up as lazer reads a legacy replay,
    /// then each frame its own update at its own time (several at one ms each get theirs); between frames an update every ms with
    /// the cursor lerped and the last frame's buttons (lazer at a 1000 Hz update rate). It can only fail from its last frame's time
    /// on (lazer has no "replay to end" flag).
    fn advance_lazer_replay(&mut self, t_to: i32) {
        if !self.lazer_frames {
            self.lazer_frames = true;
            lazer::clean_frames(&mut self.inputs);
        }
        let r = &mut self.r;
        let inputs = &self.inputs;
        let last = inputs.last().map_or(i32::MIN, |i| i.t);
        r.replay = true;
        while self.t < t_to && r.fail.is_none() {
            let t = self.t;
            let mut any = false;
            while self.k < inputs.len() && inputs[self.k].t <= t && r.fail.is_none() {
                let f = inputs[self.k];
                self.k += 1;
                any = true;
                let e = sides(f.keys) & !sides(self.prev_keys);
                self.prev_keys = f.keys;
                (r.prev_btn, r.update) = (sides(f.keys), r.update + 1);
                // (a replay can only fail once its last frame's time is reached)
                r.replay_to_end = f.t >= last;
                r.lazer_step(f.t, (f.x, f.y), sides(f.keys), e & 1 != 0, e & 2 != 0);
            }
            if !any && r.fail.is_none() {
                let k = self.k;
                let cur = if k == 0 {
                    inputs.first().map_or((0.0, 0.0), |i| (i.x, i.y))
                } else if k >= inputs.len() {
                    let i = inputs[k - 1];
                    (i.x, i.y)
                } else {
                    let (a, b) = (inputs[k - 1], inputs[k]);
                    let f = if b.t == a.t {
                        0.0
                    } else {
                        ((t - a.t) as f64 / (b.t - a.t) as f64) as f32
                    };
                    (a.x + (b.x - a.x) * f, a.y + (b.y - a.y) * f)
                };
                r.replay_to_end = t >= last;
                (r.prev_btn, r.update) = (sides(self.prev_keys), r.update + 1);
                r.lazer_step(t, cur, sides(self.prev_keys), false, false);
            }
            self.t += 1;
        }
    }

    /// `advance_to` for a catch play: live, one update per call with the keys (or, with Relax, the cursor x) of the latest input; a
    /// replay steps each ms, every frame its own update (it sets the catcher's x; between frames the x is lerped), scoring on new frames
    /// (every update for Auto, and once the replay has ended).
    fn advance_catch(&mut self, t_to: i32) {
        use catch::judge::Move;
        let relax = self.mods & score::Mods::RELAX != 0;
        let rate = score::rate(self.mods);
        let c = self.catch.as_mut().unwrap();
        c.j.replay = self.replay;
        if !self.replay {
            let t = t_to - 1;
            if c.j.fail.is_some() || c.t.is_some_and(|p| t < p - 1) {
                return;
            }
            let elapsed = self
                .elapsed_now
                .take()
                .unwrap_or_else(|| c.t.map_or(0.0, |p| (t - (p - 1)) as f64 / rate));
            let i = self.inputs.last().copied().unwrap_or(Input {
                t,
                x: 256.0,
                y: 0.0,
                keys: 0,
            });
            let dash = i.keys & 5 != 0;
            let mv = if relax {
                Move::Cursor {
                    x: i.x.clamp(-500.0, 1000.0),
                    dash,
                    new_frame: false,
                }
            } else {
                Move::Keys {
                    left: i.keys & CATCH_LEFT != 0,
                    right: i.keys & CATCH_RIGHT != 0,
                    dash,
                    elapsed,
                }
            };
            c.j.step(t, mv, true);
            if t >= self.t_end - 500 {
                c.j.complete()
            }
            c.t = Some(t + 1);
            self.t = t + 1;
            return;
        }
        let inputs = &self.inputs;
        let mut t = c.t.unwrap_or((t_to - 1).min(self.t_start));
        while t < t_to && c.j.fail.is_none() {
            let mut catch_up = 0;
            loop {
                // one frame per update (stable's playback); frames sharing a ms each get theirs. A frame more than 16 ms behind (a replay
                // listed out of time order) is played at its own time, up to 30 in a game frame (catch replays don't skip frames)
                let next = c.k.map_or(0, |k| k + 1);
                let late = next < inputs.len() && inputs[next].t < t - 16;
                if late && catch_up >= 30 {
                    break;
                }
                catch_up += late as u32;
                let new = next < inputs.len() && inputs[next].t <= t;
                // (the clock for this update; `t` stays the game's)
                let at = if late { inputs[next].t } else { t };
                if new {
                    c.k = Some(next);
                    c.dash = inputs[next].keys & 5 != 0
                }
                let ended = c.k.is_none_or(|k| k + 1 >= inputs.len());
                if ended && !inputs.is_empty() {
                    c.j.replay_to_end = true
                }
                let x = match c.k {
                    None => inputs.first().map_or(256.0, |i| i.x),
                    Some(k) => {
                        let cur = inputs[k];
                        if new || k + 1 >= inputs.len() || inputs[k + 1].t == cur.t {
                            cur.x
                        } else if cur.t >= at {
                            let p = inputs[k.saturating_sub(1)];
                            if cur.t == p.t {
                                p.x
                            } else {
                                p.x + (cur.x - p.x)
                                    * (1.0 - (cur.t - at) as f32 / (cur.t - p.t) as f32).max(0.0)
                            }
                        } else {
                            let n = inputs[k + 1];
                            cur.x
                                + (n.x - cur.x)
                                    * (1.0 - (n.t - at) as f32 / (n.t - cur.t) as f32).max(0.0)
                        }
                    }
                }
                .clamp(-500.0, 1000.0);
                c.j.step(
                    at,
                    Move::Cursor {
                        x,
                        dash: c.dash,
                        new_frame: new,
                    },
                    new || self.generated || ended,
                );
                let more = new && inputs.get(next + 1).is_some_and(|i| i.t <= t);
                if !more || c.j.fail.is_some() {
                    break;
                }
            }
            if t >= self.t_end - 500 {
                c.j.complete()
            }
            t += 1;
        }
        c.t = Some(t);
        self.t = t;
    }

    /// `advance_to` for a taiko play: live, one update per call with the keys of the latest inputs (a key down that wasn't at the last
    /// update is a press); a replay steps each ms, every frame its own update (its keys not held on the frame before are presses), the
    /// manager judging only on frames (every update once the replay has ended). The end (200 ms past the last object) checks the pass.
    fn advance_taiko(&mut self, t_to: i32) {
        use taiko::judge::Keys;
        let t_done = self.t_end - 300;
        let c = self.taiko.as_mut().unwrap();
        c.j.replay = self.replay;
        if !self.replay {
            let t = t_to - 1;
            if c.j.fail.is_some() || c.t.is_some_and(|p| t < p - 1) {
                return;
            }
            let mut new = 0;
            let start = c.k.map_or(0, |k| k + 1);
            for i in start..self.inputs.len() {
                if self.inputs[i].t > t {
                    break;
                }
                let k = self.inputs[i].keys;
                new |= (k & 15 & !c.held) | (k >> taiko::judge::PRESS_SHIFT & 15);
                c.held = k & 15;
                c.k = Some(i);
            }
            c.j.step(t, Keys { held: c.held, new }, true, false);
            if t > t_done {
                c.j.complete(t);
            }
            c.t = Some(t + 1);
            self.t = t + 1;
            return;
        }
        let inputs = &self.inputs;
        let mut t = c.t.unwrap_or((t_to - 1).min(self.t_start));
        while t < t_to && c.j.fail.is_none() {
            let mut catch_up = 0;
            loop {
                let ended = c.k.is_some_and(|k| k + 1 >= inputs.len());
                let mut next = c.k.map_or(0, |k| k + 1);
                // a frame more than 16 ms behind (a replay listed out of time order): played at its own time, up to 30 in a game frame,
                // first skipping on past frames with no button down and nothing changed (not while a swell is active)
                let late = next < inputs.len() && inputs[next].t < t - 16;
                if late && catch_up >= 30 {
                    break;
                }
                catch_up += late as u32;
                if late && !c.j.spinning(t) {
                    while next + 1 < inputs.len()
                        && inputs[next + 1].t <= t
                        && sides(inputs[next].keys) == 0
                        && sides(c.held) == 0
                        && inputs[next].keys == c.held
                    {
                        next += 1
                    }
                }
                // (the clock for this update; `t` stays the game's)
                let at = if late { inputs[next].t } else { t };
                let new_frame = next < inputs.len() && inputs[next].t <= t;
                let mut keys = Keys {
                    held: c.held,
                    new: 0,
                };
                if new_frame {
                    c.k = Some(next);
                    keys = Keys {
                        held: inputs[next].keys,
                        new: inputs[next].keys & !c.held,
                    };
                    c.held = inputs[next].keys;
                }
                if ended && !inputs.is_empty() {
                    c.j.replay_to_end = true
                }
                c.j.step(at, keys, new_frame || ended, self.generated);
                let more = new_frame && inputs.get(next + 1).is_some_and(|i| i.t <= t);
                if !more || c.j.fail.is_some() {
                    break;
                }
            }
            if t > t_done {
                c.j.complete(t);
            }
            t += 1;
        }
        c.t = Some(t);
        self.t = t;
    }

    /// Results so far. `live`: also report the slider spans that are being tracked right now (ending at the current step).
    pub fn snapshot(&self, bm: &Beatmap, live: bool) -> Judged {
        self.snapshot_after(bm, live, 0)
    }

    /// The play's events as the last snapshot shared them, with the ones added since (they are only ever appended).
    fn share_events(&self, ev: &[Event]) -> crate::shared::Shared<Event> {
        share(&mut self.shared.borrow_mut().0, ev)
    }
    /// `share_events` for the spinner frames.
    fn share_spins(&self, sp: &[SpinSample]) -> crate::shared::Shared<SpinSample> {
        share(&mut self.shared.borrow_mut().1, sp)
    }

    /// `share_events` for a lazer play's accuracies and counts.
    fn share_lazer(&self, p: &lazer::LazerPlay) -> std::sync::Arc<lazer::LazerPlay> {
        let mut sh = self.shared_lazer.borrow_mut();
        match &*sh {
            Some(a) if a.accuracy.len() == p.accuracy.len() => a.clone(),
            _ => sh.insert(std::sync::Arc::new(p.clone())).clone(),
        }
    }

    /// How many input frames the play has so far.
    pub fn input_count(&self) -> usize {
        self.inputs.len()
    }

    /// `snapshot` whose `inputs` leave out the play's first `have` frames, for a reader that kept them from earlier snapshots (a live
    /// play has a frame per ms; copying them all for every drawn frame costs more than the rest of the snapshot).
    pub fn snapshot_after(&self, bm: &Beatmap, live: bool, have: usize) -> Judged {
        let (have, inputs) = (
            have.min(self.inputs.len()),
            self.inputs[have.min(self.inputs.len())..].to_vec(),
        );
        let leadin: i32 = bm
            .general
            .get("AudioLeadIn")
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(0);
        let mut cache = self.disp.borrow_mut();
        if let Some(c) = &self.catch {
            let t = if live { self.t } else { self.t_end };
            let mut last = c.last.borrow_mut();
            let play = c.j.snapshot_play(last.as_ref(), &c.objs);
            *last = Some(play.clone());
            let mut j = Judged {
                target: None,
                events: self.share_events(&c.j.events),
                inputs,
                inputs_from: have,
                drain_rate: c.j.rate,
                drain: c.j.drain.clone(),
                fail: c.j.fail,
                follow: Default::default(),
                follow_open: vec![],
                spins: Default::default(),
                shakes: Default::default(),
                disp: vec![],
                fill_pulses: vec![],
                recoveries: c.j.recovered.clone(),
                max_hp: c.j.max_hp.clone(),
                mania: None,
                catch: Some(std::sync::Arc::new(play)),
                taiko: None,
                // catch's overlay: L / R / D from the ruleset's move and dash flags, the fourth slot unused
                key_spans: c.j.overlay.clone(),
                lazer: None,
            };
            j.build_display_cached(
                bm,
                -(leadin.max(0)),
                true,
                self.mods,
                t,
                &self.skips,
                !self.replay,
                live.then(|| &mut *cache),
            );
            return j;
        }
        if let Some(c) = &self.taiko {
            let t = if live { self.t } else { self.t_end };
            let mut last = c.last.borrow_mut();
            let play = c.j.snapshot_play(last.as_ref(), &c.objs);
            *last = Some(play.clone());
            let mut j = Judged {
                target: None,
                events: self.share_events(&c.j.events),
                inputs,
                inputs_from: have,
                drain_rate: 0.0,
                drain: vec![],
                fail: c.j.fail,
                follow: Default::default(),
                follow_open: vec![],
                spins: Default::default(),
                shakes: Default::default(),
                disp: vec![],
                fill_pulses: vec![],
                recoveries: c.j.recovered.clone(),
                max_hp: c.max_hp.clone(),
                mania: None,
                catch: None,
                taiko: Some(std::sync::Arc::new(play)),
                key_spans: self.key_spans.clone(),
                lazer: None,
            };
            // the taiko bar has no intro fill: it eases up from empty
            j.build_display_cached(
                bm,
                -(leadin.max(0)),
                false,
                self.mods,
                t,
                &self.skips,
                !self.replay,
                live.then(|| &mut *cache),
            );
            return j;
        }
        if let Some(m) = &self.mania {
            let t = if live { self.t } else { self.t_end };
            let mut j = Judged {
                target: None,
                events: self.share_events(&m.j.events),
                inputs,
                inputs_from: have,
                drain_rate: 0.0,
                drain: vec![],
                fail: m.j.fail,
                follow: Default::default(),
                follow_open: vec![],
                spins: Default::default(),
                shakes: Default::default(),
                disp: vec![],
                fill_pulses: vec![],
                recoveries: m.j.recovered.clone(),
                catch: None,
                taiko: None,
                max_hp: m.j.max_hp.clone(),
                mania: Some(std::sync::Arc::new(m.j.snapshot_play(t))),
                key_spans: self.key_spans.clone(),
                lazer: None,
            };
            // the mania health bar has no intro fill: it eases up from empty from the start of the lead-in (1800 ms before the first note at least)
            let first = m.j.notes().first().map_or(0, |n| n.start);
            j.build_display_cached(
                bm,
                -(leadin.max(1800 - first).max(0)),
                false,
                self.mods,
                t,
                &self.skips,
                !self.replay,
                live.then(|| &mut *cache),
            );
            return j;
        }
        let follow_open = if live {
            self.r
                .tracking_now()
                .map(|(i, o)| (i, o.track_since, self.t))
                .collect()
        } else {
            vec![]
        };
        let mut j = Judged {
            events: self.share_events(&self.r.events),
            inputs,
            inputs_from: have,
            drain_rate: self.rate,
            drain: self.drain.clone(),
            fail: self.r.fail,
            follow: self.r.follow.clone(),
            follow_open,
            spins: self.share_spins(&self.r.spins),
            shakes: self.r.shakes.clone(),
            disp: vec![],
            fill_pulses: vec![],
            recoveries: self.r.recovered.clone(),
            mania: None,
            catch: None,
            taiko: None,
            max_hp: self.max_hp.clone(),
            key_spans: self.key_spans.clone(),
            target: self.r.target.as_ref().map(|g| g.hits.clone()),
            lazer: self.r.lazer.as_ref().map(|l| self.share_lazer(&l.play)),
        };
        j.build_display_cached(
            bm,
            -(leadin.max(0)),
            true,
            self.mods,
            if live { self.t } else { self.t_end },
            &self.skips,
            !self.replay,
            live.then(|| &mut *cache),
        );
        j
    }
}

impl Judged {
    /// The whole display, eased from the song's start.
    #[cfg(test)]
    fn build_display_from(
        &mut self,
        bm: &Beatmap,
        t0: i32,
        intro: bool,
        mods: i32,
        t_end: i32,
        skips: &[(i32, i32)],
        playing: bool,
    ) {
        self.build_display_cached(bm, t0, intro, mods, t_end, skips, playing, None)
    }

    /// stable's health-bar display easing (+ intro fill), frames of 1/60 real s, from song time `t0`; `intro`: the bar fills in at the
    /// start (osu!), else it eases up from empty (mania).
    /// The intro fill adds rate × the audio time since the last frame, so a skip (`skips`) lands as one big step (a full bar).
    /// `playing`: live play, where the first hit / drain tick ends the fill (stable's `Player.Playing`; watching never does).
    /// With a `cache` (a live play's, one per session) it resumes from where an earlier call got to instead of easing the bar from the
    /// song's start again, and then keeps only the last seconds of the display (a live frame reads the current time).
    /// The values are those of a full run: a resume point lies `DISP_HORIZON` behind the judged time, and is dropped when a result,
    /// recovery, fail or skip at or before it has come in since.
    #[allow(clippy::too_many_arguments)]
    fn build_display_cached(
        &mut self,
        bm: &Beatmap,
        t0: i32,
        intro: bool,
        mods: i32,
        t_end: i32,
        skips: &[(i32, i32)],
        playing: bool,
        cache: Option<&mut DispCache>,
    ) {
        let leadin = -t0;
        let first = bm.hit_objects.first().map_or(0, |o| o.time) as f64;
        let (mut fill, mut fill_from) = (0.02f64, if leadin > 0 { -(leadin as f64) } else { 0.0 });
        if first * 0.02 < 200.0 {
            fill = 200.0 / (first + leadin.max(0) as f64)
        } else if first > 10000.0 {
            fill_from = first - 10000.0
        }
        let tr = score::rate(mods);
        if mods & score::Mods::DOUBLE_TIME != 0 {
            fill *= tr
        }
        let t0 = t0 as f64;
        let (drain_from, first_event) = (
            self.drain.first().map_or(i32::MAX, |d| d.0),
            self.events.first().map_or(i32::MAX, |e| e.t),
        );
        // Easy's recovery turns the fill flag back on (refilling in real time, modelled by `hold_display`); the look holds meanwhile
        // knob bump: added while filling when the previous one (150 ms of game time) has ended
        let start = DispState {
            disp: 0.0,
            fill_on: intro,
            recovering: false,
            look: 200.0,
            pulse_end: f64::MIN,
            t: t0,
            prev: t0,
            real: 0.0,
        };
        let key = (t0 as i32, intro, mods, playing, skips.len());
        let (mut st, mut out, mut pulses) = match &cache {
            Some(c)
                if c.key == Some(key)
                    && c.st.t <= t_end as f64
                    && c.fail == self.fail.filter(|&f| f <= c.st.prev as i32)
                    && self
                        .events
                        .get(c.events)
                        .is_none_or(|e| e.t > c.st.prev as i32)
                    && self
                        .recoveries
                        .get(c.recoveries)
                        .is_none_or(|&r| r > c.st.prev as i32) =>
            {
                (c.st, c.out.clone(), c.pulses.clone())
            }
            _ => (start, vec![], vec![]),
        };
        let mut resume = None;
        // events at or before the step: the steps only go forward, so found once and walked on from there
        let mut seen = self.events.partition_point(|e| e.t <= st.t as i32);
        while st.t <= t_end as f64 {
            if resume.is_none() && st.t > (t_end - DISP_HORIZON) as f64 {
                resume = Some((st, out.len(), pulses.len()))
            }
            let DispState {
                disp,
                fill_on,
                recovering,
                look,
                pulse_end,
                t,
                prev,
                real,
            } = &mut st;
            let ti = *t as i32;
            // the first drain tick / hit result cancels the intro fill
            if playing && ti >= drain_from.min(first_event) {
                (*fill_on, *recovering) = (false, false)
            }
            // the look updates first in stable's update, from the previous frame's display, unless a fill from the start is running
            if !((*fill_on || *recovering) && fill_from <= 0.0) {
                *look = *disp
            }
            while self.events.get(seen).is_some_and(|e| e.t <= ti) {
                seen += 1
            }
            let real_hp = self.hp_after(seen.checked_sub(1).map(|i| &self.events[i]), ti);
            // a recovery: the bar refills in real time while the song waits, until 5 short of the HP (then the song goes on)
            if self.recoveries.iter().any(|&r| r > *prev as i32 && r <= ti) {
                *disp = disp.max(real_hp - 5.0);
                *recovering = true
            }
            if *disp < real_hp {
                if *fill_on {
                    if fill_from < *t {
                        *disp = (*disp + fill * (*t - *prev)).min(200.0);
                        if *real >= *pulse_end {
                            pulses.push((ti, (*t + 150.0 * tr) as i32));
                            *pulse_end = *real + 150.0
                        }
                    }
                } else {
                    *disp = (*disp + (real_hp - *disp) / 4.0).min(200.0)
                }
            } else if *disp > real_hp {
                (*fill_on, *recovering) = (false, false);
                *disp = (*disp - (*disp - real_hp) / 6.0).max(0.0);
            }
            out.push((ti, *disp as f32, *look as f32));
            *prev = *t;
            *t += FRAME * tr;
            *real += FRAME;
            if let Some(&(_, to)) = skips
                .iter()
                .find(|s| *prev < s.0 as f64 && *t >= s.0 as f64)
            {
                *t = to as f64
            }
        }
        if let (Some(c), Some((st, n, np))) = (cache, resume) {
            // the frames up to the resume point: only the last second of them is kept
            let cut = n.saturating_sub(64);
            out.drain(..cut);
            *c = DispCache {
                key: Some(key),
                st,
                out: out[..n - cut].to_vec(),
                pulses: pulses[..np].to_vec(),
                events: self.events.len(),
                recoveries: self.recoveries.len(),
                fail: self.fail.filter(|&f| f <= st.prev as i32),
            };
        }
        self.fill_pulses = pulses;
        self.disp = out;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_display_resumes_to_the_same_values() {
        // circles every 400 ms from 2 s (every 5th missed: its press is dropped), HP 8 so the bar keeps moving, then a skip-free outro
        let objs: String = (0..60)
            .map(|i| format!("{},192,{},1,0\n", 100 + i % 5 * 60, 2000 + i * 400))
            .collect();
        let bm = crate::parse(&format!("osu file format v14\n[General]\nAudioLeadIn: 500\n[Difficulty]\nHPDrainRate:8\nCircleSize:4\nOverallDifficulty:5\nApproachRate:5\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n{objs}"));
        for (mods, replay) in [
            (0, true),
            (0, false),
            (score::Mods::DOUBLE_TIME, true),
            (2, false),
        ] {
            let mut presses = 0;
            let inputs: Vec<Input> = auto_inputs(&bm, mods, 0)
                .into_iter()
                .filter(|i| {
                    if i.keys != 0 {
                        presses += 1
                    }
                    i.keys == 0 || presses % 9 != 0
                })
                .collect();
            let mut s = Session::new(&bm, mods, Opts::default());
            s.replay = replay;
            for &i in &inputs {
                s.push(i)
            }
            let mut t = s.t_start;
            while t < s.t_end {
                t += 7;
                s.advance_to(t);
                let resumed = s.snapshot(&bm, true);
                *s.disp.borrow_mut() = DispCache::default();
                let full = s.snapshot(&bm, true);
                assert_eq!(
                    (&resumed.disp, &resumed.fill_pulses),
                    (&full.disp, &full.fill_pulses),
                    "at {t}, mods {mods}"
                );
                // and the kept part is the end of the whole display
                let mut whole = full.clone();
                whole.build_display_from(&bm, -500, true, mods, s.t, &s.skips, !replay);
                assert!(
                    whole.disp.ends_with(&full.disp)
                        && (full.disp.len() >= 60 || full.disp.len() == whole.disp.len()),
                    "at {t}"
                );
            }
            assert!(s.events().iter().any(|e| e.code == MISS) && s.events().len() >= 60);
        }
    }

    #[test]
    fn tag_objects_of_others_add_combo_but_no_score() {
        // two circles, the second another tag player's: a live click can't hit it, the Autoplay stream's can (combo, no score / counts)
        let bm = crate::parse("osu file format v14\n[General]\nAudioLeadIn: 0\n[Difficulty]\nHPDrainRate:5\nCircleSize:4\nOverallDifficulty:5\nApproachRate:5\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n100,192,2000,1,0\n400,192,3000,5,0\n");
        for auto in [false, true] {
            let mut s = Session::new(&bm, 0, Opts::default());
            s.set_unscorable(vec![false, true]);
            let k = if auto { TAG_AUTO } else { 0 };
            for i in [
                Input {
                    t: 1990,
                    x: 100.0,
                    y: 192.0,
                    keys: 1,
                },
                Input {
                    t: 2010,
                    x: 100.0,
                    y: 192.0,
                    keys: 0,
                },
                Input {
                    t: 2990,
                    x: 400.0,
                    y: 192.0,
                    keys: 1 | k,
                },
                Input {
                    t: 3010,
                    x: 400.0,
                    y: 192.0,
                    keys: k,
                },
            ] {
                s.push(i);
                s.advance_to(i.t + 1);
            }
            s.advance_to(s.t_end);
            let e = s.events().to_vec();
            let last = e.last().unwrap();
            assert_eq!(
                (last.n300, last.miss, last.score),
                (1, 0, 300),
                "auto {auto}"
            );
            assert_eq!(last.combo, if auto { 2 } else { 0 });
        }
    }

    #[test]
    fn late_listed_frames_play_at_their_own_time() {
        // listed after a later frame (as real frames after stable's leading placeholders): playback takes the press at 1990 as its own
        // update at 1990 (a 300), not merged into the clock's ms at 2120 (a 50)
        let bm = crate::parse("osu file format v14\n[General]\nAudioLeadIn: 0\n[Difficulty]\nHPDrainRate:5\nCircleSize:4\nOverallDifficulty:5\nApproachRate:5\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n256,192,2000,1,0\n");
        let f = |t, x, y, keys| Input { t, x, y, keys };
        let j = judge(
            &bm,
            0,
            &[
                f(2120, 0.0, 0.0, 0),
                f(1990, 256.0, 192.0, 1),
                f(2000, 256.0, 192.0, 0),
            ],
        );
        assert!(
            j.events.iter().any(|e| e.code & !7 == H300),
            "{:?}",
            j.events.iter().map(|e| (e.t, e.code)).collect::<Vec<_>>()
        );
    }

    #[test]
    fn intro_fill_skip_and_pulses() {
        let bm = crate::parse("osu file format v14\n[General]\nAudioLeadIn: 0\n[Difficulty]\nHPDrainRate:5\nCircleSize:4\nOverallDifficulty:5\nApproachRate:5\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n256,192,16000,1,0\n256,192,17000,1,0\n");
        let s = Session::new(&bm, 0, Opts::default());
        let j = s.snapshot(&bm, false);
        // first object > 10 s: 0.02 per ms from 6000
        assert!(j.hp_display_at(5980) == 0.0 && j.hp_display_at(5990) < 0.5); // lerp toward the first fill frame
        assert!(
            (j.hp_display_at(14000) - 160.0).abs() < 1.0,
            "{}",
            j.hp_display_at(14000)
        );
        // one pulse per 150 ms (+ a frame) of filling, the first at the fill start
        let p = &j.fill_pulses;
        assert!(
            p[0].0 >= 6000 && p[0].0 < 6020 && p[0].1 - p[0].0 == 150,
            "{:?}",
            &p[..2]
        );
        assert!(
            p.len() > 40
                && p.windows(2)
                    .all(|w| (150..=170).contains(&(w[1].0 - w[0].0)))
        );
        // a skip from 1000 to 14000 is one 13 s audio step: full at once
        let mut s = Session::new(&bm, 0, Opts::default());
        s.skip(1000, 14000);
        assert_eq!(s.snapshot(&bm, false).hp_display_at(14000), 200.0);
    }

    #[test]
    fn health_bar_look_holds_during_a_fill_from_the_start() {
        let map = |leadin: i32, first: i32| {
            crate::parse(&format!("osu file format v14\n[General]\nAudioLeadIn: {leadin}\n[Difficulty]\nHPDrainRate:5\nCircleSize:4\nOverallDifficulty:5\nApproachRate:5\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n256,192,{first},1,0\n256,192,{},1,0\n", first + 1000))
        };
        // a lead-in fill: the look stays the initial full-HP one while the bar fills from empty
        let bm = map(2000, 3000);
        let j = Session::new(&bm, 0, Opts::default()).snapshot(&bm, false);
        assert!(j.hp_display_at(-1000) < 40.0 && j.hp_look_at(-1000) == 200.0);
        // a fill starting after 0 (first object past 10 s): the look follows the display
        let bm = map(0, 16000);
        let j = Session::new(&bm, 0, Opts::default()).snapshot(&bm, false);
        assert!(
            j.hp_display_at(6500) < 40.0
                && (j.hp_look_at(6500) - j.hp_display_at(6500)).abs() < 1.0
        );
    }

    #[test]
    fn hud_score_eases() {
        let ev = |t, score, n300, miss| Event {
            t,
            obj: 0,
            part: Part::Circle,
            code: 0,
            pos: (0.0, 0.0),
            score,
            combo: 0,
            hp: 200.0,
            n300,
            n100: 0,
            n50: 0,
            miss,
            geki: 0,
            katu: 0,
            update: 0,
            aim: None,
        };
        let j = Judged {
            target: None,
            events: vec![ev(0, 300, 1, 0), ev(1000, 300, 1, 1)].into(),
            inputs: vec![],
            inputs_from: 0,
            drain_rate: 0.0,
            drain: vec![],
            fail: None,
            follow: Default::default(),
            follow_open: vec![],
            spins: Default::default(),
            shakes: Default::default(),
            disp: vec![],
            fill_pulses: vec![],
            recoveries: Default::default(),
            mania: None,
            catch: None,
            taiko: None,
            max_hp: Default::default(),
            key_spans: Default::default(),
            lazer: None,
        };
        // one 60 fps frame after the hit: 300 − 300·0.75
        assert!((j.score_display_at(17) - 300.0 * 0.25).abs() < 2.0);
        assert_eq!(j.score_display_at(999), 300.0);
        // the miss halves accuracy 100 → 50: one frame later 75
        assert!((j.accuracy_display_at(1017) - 75.0).abs() < 1.0);
        assert_eq!(j.accuracy_display_at(2000), 50.0);
    }

    #[test]
    fn combo_burst_milestones() {
        let run = |cs: &[i32]| {
            combo_bursts(cs.iter().enumerate().map(|(i, &c)| (i as i32, c)), &[], 1.0)
                .into_iter()
                .map(|b| b.1)
                .collect::<Vec<_>>()
        };
        assert_eq!(run(&(0..=210).collect::<Vec<_>>()), [30, 60, 100, 150, 200]);
        // a break resets it; a combo that stays at 30 (e.g. a miss-free tick-less stretch) bursts once
        assert_eq!(run(&[29, 30, 30, 0, 30]), [30, 30]);
        // reached during a spinner [3, 6): held to its end, with the combo of then
        let ev = [(0, 28), (2, 29), (4, 30), (5, 31), (8, 32)];
        assert_eq!(combo_bursts(ev, &[(3, 6)], 1.0), [(6, 31)]);
        // broken while held: the counter is still counting down from 30 at the spinner's end, so it fires (combo 0)
        assert_eq!(
            combo_bursts([(0, 29), (4, 30), (5, 0), (7, 29)], &[(3, 6)], 1.0),
            [(6, 0)]
        );
        // ... unless the counter got under 29 by then (two 60 Hz frames later), then it waits for a combo of 29
        assert_eq!(
            combo_bursts([(0, 29), (4, 30), (5, 0), (100, 29)], &[(3, 60)], 1.0),
            [(100, 29)]
        );
        // still pending after the last event: fires at the spinner's end
        assert_eq!(combo_bursts([(0, 29), (4, 30)], &[(3, 6)], 1.0), [(6, 30)]);
    }

    #[test]
    fn spinner_is_current_after_earlier_objects() {
        // a slider running into the spinner keeps it from being current until the slider ends; the spinner stays one ms past its end
        let bm = map(
            "0,0,900,2,0,L|100:0,1,100\n256,192,1500,12,0,3000\n0,0,3200,1,0,0:0:0:0:",
            "",
        );
        assert_eq!(spinner_spans(&bm), [(1901, 3002)]);
        let bm = map("256,192,1000,12,0,3000\n0,0,3200,1,0,0:0:0:0:", "");
        assert_eq!(spinner_spans(&bm), [(1000, 3002)]);
    }

    fn map(objs: &str, extra: &str) -> Beatmap {
        crate::parse(&format!("osu file format v14\n[General]\nStackLeniency: 0.7\n[Difficulty]\nHPDrainRate:5\nCircleSize:4\nOverallDifficulty:5\nApproachRate:9\nSliderMultiplier:1\nSliderTickRate:1\n[Events]\n{extra}\n[TimingPoints]\n0,1000,4,1,0,100,1,0\n[HitObjects]\n{objs}\n"))
    }

    #[test]
    fn perfect_play_is_all_300() {
        let bm = map("100,100,2000,5,0,0:0:0:0:\n300,100,2500,1,0,0:0:0:0:\n100,200,3500,6,0,L|200:200,1,100\n256,192,5000,12,0,6000", "");
        let j = judge(&bm, 0, &auto_inputs(&bm, 0, 0));
        let last = j.events.last().unwrap();
        assert_eq!(
            (last.miss, last.n50, last.n100),
            (0, 0, 0),
            "{:?}",
            j.events
        );
        assert_eq!(last.n300, 4);
        assert!(j.events.iter().all(|e| e.code >= 0), "{:?}", j.events);
        assert_eq!(j.combo_at(i32::MAX).0, 2 + 1 + 1 + 1); // circle, circle, slider head, slider end point, spinner (the slider's final 300 does not add combo)
        assert!(j.hp_at(7000) > 150.0);
    }

    #[test]
    fn auto_from_a_later_start_skips_what_ended_before() {
        let bm = map(
            "100,100,2000,5,0,0:0:0:0:\n300,100,2500,1,0,0:0:0:0:\n100,200,3500,1,0,0:0:0:0:",
            "",
        );
        let j = judge_with(
            &bm,
            0x800,
            &auto_inputs(&bm, 0x800, 3000),
            Opts {
                start: 3000,
                ..Opts::default()
            },
        );
        assert!(j.events.iter().all(|e| e.obj == 2), "{:?}", j.events);
        assert_eq!(j.events.last().map(|e| (e.n300, e.miss)), Some((1, 0)));
        assert_eq!(j.hp_at(3000), 200.0);
    }

    #[test]
    fn a_first_object_near_the_int_limit_still_plays() {
        for first in [-2147483648, -5000000] {
            let bm = map(
                &format!("100,100,{first},5,0,0:0:0:0:\n300,100,2500,1,0,0:0:0:0:"),
                "",
            );
            let mut s = Session::new(&bm, 0, Opts::default());
            s.start_from(-2800, first);
            assert_eq!((s.t_start, s.now()), (-2800, -2800));
            s.advance_to(-2000);
            assert_eq!((first, s.events().len()), (first, 1));
        }
    }

    #[test]
    fn auto_frames_as_stable() {
        let bm = map("100,100,2000,5,0,0:0:0:0:\n110,100,2100,1,0,0:0:0:0:", "");
        let f = auto_inputs(&bm, 0, 0);
        let i = |t, x, y, keys| Input { t, x, y, keys };
        assert_eq!(
            f[..4],
            [
                i(-100000, 256.0, 500.0, 0),
                i(500, 256.0, 500.0, 0),
                i(1000, 256.0, 192.0, 0),
                i(1500, 256.0, 192.0, 0)
            ]
        );
        // eased move in 16.67 ms steps, press + release at the same ms; the close follow-up alternates to M2 without moving frames
        assert_eq!(f[5].t, 1533);
        assert_eq!(
            f[f.len() - 4..],
            [
                i(2000, 100.0, 100.0, 1),
                i(2000, 100.0, 100.0, 0),
                i(2100, 110.0, 100.0, 2),
                i(2100, 110.0, 100.0, 0)
            ]
        );
        assert_eq!(
            judge(&bm, 0, &f)
                .events
                .iter()
                .filter(|e| e.code & H300 != 0)
                .count(),
            2
        );
    }

    #[test]
    fn a_lead_in_press_is_not_a_click_on_an_early_first_circle() {
        // first circle at 64 ms: its approach starts before song time 0, so the lead-in runs at negative times
        let bm = crate::parse("[Difficulty]\nApproachRate:9\nOverallDifficulty:5\nCircleSize:4\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n256,192,64,1,0\n");
        let mut s = Session::new(
            &bm,
            0,
            Opts {
                window_height: 768,
                ..Opts::default()
            },
        );
        // a tap during the lead-in, then hovering over the circle without pressing
        for (t, keys) in [(-1000, 0), (-990, 5), (-950, 0)] {
            s.push(Input {
                t,
                x: 256.0,
                y: 192.0,
                keys,
            })
        }
        for t in (-940..400).step_by(10) {
            s.push(Input {
                t,
                x: 256.0,
                y: 192.0,
                keys: 0,
            });
            if t >= s.t_start {
                s.advance_to(t + 1)
            }
        }
        assert!(s.events().iter().all(|e| e.code <= 0), "{:?}", s.events());
    }

    #[test]
    fn click_outside_window_blocked_and_miss_breaks_combo() {
        let bm = map("100,100,2000,5,0,0:0:0:0:\n300,100,2400,1,0,0:0:0:0:", "");
        // clicking circle 2 (300 ms early, inside the 400 ms gate) while circle 1 is still unjudged is blocked
        let inputs = [
            Input {
                t: 2100,
                x: 300.0,
                y: 100.0,
                keys: 1,
            },
            Input {
                t: 2110,
                x: 300.0,
                y: 100.0,
                keys: 0,
            },
        ];
        let j = judge(&bm, 0, &inputs);
        assert_eq!(
            j.events.iter().map(|e| (e.obj, e.code)).collect::<Vec<_>>(),
            vec![(0, MISS), (1, MISS)]
        );
        assert_eq!(*j.shakes, vec![(1, 2100)]);
        assert_eq!(j.combo_at(i32::MAX).0, 0);
        assert!(j.hp_at(3000) < 200.0 - 20.0);
    }

    #[test]
    fn windows_pick_grade() {
        let bm = map("100,100,2000,5,0,0:0:0:0:\n450,300,9000,1,0,0:0:0:0:", ""); // 2nd object continues the combo
        let g = |dt: i32| {
            judge(
                &bm,
                0,
                &[Input {
                    t: 2000 + dt,
                    x: 100.0,
                    y: 100.0,
                    keys: 1,
                }],
            )
            .events[0]
                .code
        };
        assert_eq!((g(0), g(49), g(50), g(-119)), (H300, H300, H100, H50)); // OD5: 50 / 100 / 150ms windows (int, strict <)
        assert_eq!((g(99), g(100), g(149)), (H100, H50, H50));
        assert_eq!(g(-150), MISS);
    }

    #[test]
    fn both_keys_in_one_frame_are_two_clicks() {
        // two stacked-in-time circles under the cursor; K1+K2 going down in the same frame judges both (one click per side)
        let bm = map("100,100,1000,5,0,0:0:0:0:\n110,100,1060,1,0,0:0:0:0:", "");
        let inp = [
            Input {
                t: 0,
                x: 105.0,
                y: 100.0,
                keys: 0,
            },
            Input {
                t: 1040,
                x: 105.0,
                y: 100.0,
                keys: 15,
            },
            Input {
                t: 1200,
                x: 105.0,
                y: 100.0,
                keys: 0,
            },
        ];
        let j = judge_with(&bm, 0, &inp, Opts::default());
        assert_eq!(
            j.events
                .iter()
                .filter(|e| e.part == Part::Circle && e.code > 0 && e.t == 1040)
                .count(),
            2
        );
    }

    #[test]
    fn break_pauses_drain() {
        let bm = map(
            "100,100,1000,5,0,0:0:0:0:\n300,100,20000,1,0,0:0:0:0:\n100,100,21000,1,0,0:0:0:0:",
            "2,3000,19000",
        );
        let j = judge(&bm, 0, &auto_inputs(&bm, 0, 0));
        // no drain before the first object starts, from the end of the object before the break until the next object starts (format >= 8),
        // then drain again (verified against a real replay's score frames, see NOTES)
        assert_eq!(j.hp_at(500), 200.0);
        assert_eq!(j.hp_at(1001), j.hp_at(19999));
        assert!(j.hp_at(20900) < j.hp_at(20001));
    }

    #[test]
    fn score_v2_is_a_million_for_a_perfect_play() {
        let bm = map("100,100,2000,5,0,0:0:0:0:\n300,100,2500,1,0,0:0:0:0:\n100,200,3500,6,0,L|200:200,1,100\n256,192,5000,12,0,6000", "");
        let v2 = score::Mods::SCORE_V2;
        let j = judge(&bm, v2, &auto_inputs(&bm, v2, 0));
        let last = j.events.last().unwrap();
        // spinner bonus on top of the million
        assert!(
            last.score >= 1_000_000 && last.score < 1_010_000,
            "{}",
            last.score
        );
        assert!(
            judge(
                &bm,
                v2 | score::Mods::HARD_ROCK,
                &auto_inputs(&bm, v2 | score::Mods::HARD_ROCK, 0)
            )
            .events
            .last()
            .unwrap()
            .score
                >= 1_100_000
        );
        // a slider whose head is a 100 can't be a 300: shift the head click late
        let mut inp = auto_inputs(&bm, v2, 0);
        for i in inp.iter_mut().filter(|i| (3500..3560).contains(&i.t)) {
            i.t += 60
        }
        inp.sort_by_key(|i| i.t);
        let j = judge(&bm, v2, &inp);
        assert!(
            j.events
                .iter()
                .any(|e| e.part == Part::Final && e.code & !7 == H100),
            "{:?}",
            j.events.iter().map(|e| (e.t, e.code)).collect::<Vec<_>>()
        );
    }

    #[test]
    fn easy_spends_two_lives_and_relax_never_fails() {
        // 40 circles, never clicked: misses drain the HP to 0 again and again
        let objs: Vec<String> = (0..40)
            .map(|i| format!("256,192,{},1,0,0:0:0:0:", 2000 + i * 300))
            .collect();
        let bm = map(&objs.join("\n"), "");
        let live = |mods: i32| {
            let mut s = Session::new(&bm, mods, Opts::default());
            for t in s.t_start..s.t_end {
                s.advance_to(t + 1)
            }
            s.snapshot(&bm, false)
        };
        let (plain, easy) = (live(0), live(score::Mods::EASY));
        assert!(plain.fail.is_some() && plain.recoveries.is_empty());
        assert_eq!(easy.recoveries.len(), 2);
        assert!(easy
            .fail
            .is_some_and(|f| f > plain.fail.unwrap() && f > easy.recoveries[1]));
        assert!(live(score::Mods::EASY | 0x20).recoveries.is_empty());
        assert!(live(score::Mods::RELAX2).fail.is_none());
        // a replay before its last frame cannot fail; with replay-to-end it can
        let one = [Input {
            t: 100_000,
            x: 0.0,
            y: 0.0,
            keys: 0,
        }];
        assert!(judge(&bm, 0, &one).fail.is_none());
        assert!(judge_with(
            &bm,
            0,
            &one,
            Opts {
                replay_to_end: true,
                ..Opts::default()
            }
        )
        .fail
        .is_some());
    }

    #[test]
    fn relax_clicks_by_itself_and_sd_fails_on_miss() {
        let bm = map("100,100,2000,5,0,0:0:0:0:\n300,100,2500,1,0,0:0:0:0:", "");
        // cursor parked on circle 1 only, no key ever pressed
        let cur = [
            Input {
                t: 0,
                x: 100.0,
                y: 100.0,
                keys: 0,
            },
            Input {
                t: 2200,
                x: 100.0,
                y: 100.0,
                keys: 0,
            },
            Input {
                t: 2201,
                x: 300.0,
                y: 100.0,
                keys: 0,
            },
        ];
        let j = judge(&bm, score::Mods::RELAX, &cur);
        assert_eq!(
            j.events.iter().map(|e| e.code & !7).collect::<Vec<_>>(),
            vec![H300, H300]
        );
        // a real click 150 ms early: without Relax it judges the circle there, with Relax it is ignored and the auto-click still gets 300
        let early = [
            Input {
                t: 0,
                x: 100.0,
                y: 100.0,
                keys: 0,
            },
            Input {
                t: 1850,
                x: 100.0,
                y: 100.0,
                keys: 1,
            },
            Input {
                t: 1900,
                x: 100.0,
                y: 100.0,
                keys: 0,
            },
        ];
        assert_ne!(judge(&bm, 0, &early).events[0].code & !7, H300);
        assert_eq!(
            judge(&bm, score::Mods::RELAX, &early).events[0].code & !7,
            H300
        );
        // SuddenDeath + never clicking: first miss fails and ends the run
        let j = judge(&bm, 0x20, &[]);
        assert_eq!((j.events.len(), j.fail), (1, Some(2000 + 150 + 1)));
        assert_eq!(j.hp_at(5000), 0.0);
    }

    #[test]
    fn same_side_keys_share_one_button() {
        let bm = map("100,100,2000,5,0,0:0:0:0:", "");
        // M1 held, then K1 added (keys 1 -> 5): the left side stays down, no click, the circle is missed
        let j = judge(
            &bm,
            0,
            &[
                Input {
                    t: 1000,
                    x: 0.0,
                    y: 0.0,
                    keys: 1,
                },
                Input {
                    t: 2000,
                    x: 100.0,
                    y: 100.0,
                    keys: 5,
                },
            ],
        );
        assert!(j.events[0].code < 0);
        // the right side going down while the left is held is a click
        let j = judge(
            &bm,
            0,
            &[
                Input {
                    t: 1000,
                    x: 0.0,
                    y: 0.0,
                    keys: 5,
                },
                Input {
                    t: 2000,
                    x: 100.0,
                    y: 100.0,
                    keys: 7,
                },
            ],
        );
        assert_eq!(j.events[0].code & !7, H300);
        // K1 released while M1 stays held, then K1 again: still no click
        let j = judge(
            &bm,
            0,
            &[
                Input {
                    t: 1000,
                    x: 0.0,
                    y: 0.0,
                    keys: 5,
                },
                Input {
                    t: 1500,
                    x: 0.0,
                    y: 0.0,
                    keys: 1,
                },
                Input {
                    t: 2000,
                    x: 100.0,
                    y: 100.0,
                    keys: 5,
                },
            ],
        );
        assert!(j.events[0].code < 0);
    }

    #[test]
    fn display_hp_fills_then_follows() {
        let bm = map("100,100,2000,5,0,0:0:0:0:\n300,100,9000,1,0,0:0:0:0:", "");
        let j = judge(&bm, 0, &auto_inputs(&bm, 0, 0));
        assert!(j.hp_display_at(0) < 1.0);
        assert!(j.hp_display_at(1000) > 0.0 && j.hp_display_at(1000) < 200.0);
        assert!((j.hp_display_at(8000) - j.hp_at(8000)).abs() < 3.0);
    }

    #[test]
    fn spun_out_spinner_clears_without_input() {
        let bm = map("256,192,2000,12,0,6000", "");
        // replays update spinners on their frames: a parked cursor, no keys, one frame per 60 Hz tick
        let idle: Vec<Input> = (0..400)
            .map(|i| Input {
                t: 1000 + i * 50 / 3,
                x: 300.0,
                y: 192.0,
                keys: 0,
            })
            .collect();
        let j = judge(&bm, score::Mods::SPUN_OUT, &idle);
        assert_eq!(j.events.last().unwrap().code & !7, H300);
        assert!(judge(&bm, 0, &idle).events.last().unwrap().code < 0);
    }

    #[test]
    fn auto_playback_scores_every_spinner_frame() {
        // circles whose frames sit half a 60 Hz frame off the spinner's: stable's playback scores every new frame of Auto's replay, so
        // the spinner is scored from its first frame
        let bm = map("300,192,1008,1,0\n300,192,1508,1,0\n300,192,2008,1,0\n300,192,2508,1,0\n300,192,2958,1,0\n256,192,3000,12,0,6000", "");
        let inputs = auto_inputs(&bm, 0, 0);
        let mut s = Session::new(&bm, 0, Opts::default());
        (s.replay, s.generated) = (true, true);
        for &f in &inputs {
            s.push(f)
        }
        s.advance_to(s.t_end);
        let scored: Vec<i32> = s.snapshot(&bm, false).spins.iter().map(|p| p.t).collect();
        let frames: Vec<i32> = inputs
            .iter()
            .map(|f| f.t)
            .filter(|&t| (3000..=6000).contains(&t))
            .collect();
        assert_eq!(scored, frames);
    }

    #[test]
    fn live_session_matches_batch_judging() {
        // no spinner: a replay's spinner scores on the recorder's 60 Hz frames, recovered from the frame times, which 1 ms frames don't have
        let bm = map("100,100,2000,5,0,0:0:0:0:\n300,100,2500,1,0,0:0:0:0:\n100,200,3500,6,0,L|200:200,1,100", "");
        // dense (1 ms) replay frames so that "no future frame" in live play changes nothing
        let sparse = auto_inputs(&bm, 0, 0);
        let (t0, t1) = (sparse[0].t, sparse.last().unwrap().t + 100);
        let dense: Vec<Input> = (t0..t1)
            .map(|t| {
                let i = sparse.partition_point(|f| f.t <= t);
                if i == 0 {
                    return Input { t, ..sparse[0] };
                }
                if i == sparse.len() {
                    return Input { t, ..sparse[i - 1] };
                }
                let (a, b) = (sparse[i - 1], sparse[i]);
                let f = (t - a.t) as f32 / (b.t - a.t).max(1) as f32;
                Input {
                    t,
                    x: a.x + (b.x - a.x) * f,
                    y: a.y + (b.y - a.y) * f,
                    keys: a.keys,
                }
            })
            .collect();
        let batch = judge(&bm, 0, &dense);
        let mut s = Session::new(&bm, 0, Opts::default());
        // a live update every ms (1000 fps) judges like the replay
        for i in &dense {
            s.push(*i);
            if i.t >= s.t_start {
                s.advance_to(i.t + 1)
            }
        }
        for t in s.t..s.t_end {
            s.advance_to(t + 1)
        }
        let live = s.snapshot(&bm, true);
        // a snapshot without the frames the reader has: the rest of the frames, everything else the same
        let rest = s.snapshot_after(&bm, true, 100);
        assert_eq!(
            (
                rest.inputs_from,
                rest.inputs.len(),
                rest.inputs[0].t,
                rest.events.len()
            ),
            (
                100,
                live.inputs.len() - 100,
                live.inputs[100].t,
                live.events.len()
            )
        );
        let key = |j: &Judged| {
            j.events
                .iter()
                .map(|e| (e.t, e.obj, e.code, e.score))
                .collect::<Vec<_>>()
        };
        assert_eq!(key(&live), key(&batch));
        assert!(!batch.events.is_empty());
    }

    /// Live play is judged once per frame at the frame's time: a circle left alone is missed on the first frame past its 50 window,
    /// a press counts at the frame that polled it.
    #[test]
    fn live_play_judges_per_frame() {
        let bm = map("100,100,2000,5,0,0:0:0:0:\n300,100,3000,1,0,0:0:0:0:", "");
        let w50 = Session::new(&bm, 0, Opts::default()).r.w[2];
        let mut s = Session::new(&bm, 0, Opts::default());
        let mut t = s.t_start;
        while t < s.t_end {
            let keys = (t >= 3005 && t < 3040) as i32;
            s.push(Input {
                t,
                x: if t < 2500 { 100.0 } else { 300.0 },
                y: 100.0,
                keys,
            });
            s.advance_to(t + 1);
            t += 20;
        }
        let ev: Vec<(i32, i32)> = s.events().iter().map(|e| (e.t, e.code)).collect();
        let first_past =
            s.t_start + ((2000 + w50 + 1 - s.t_start) as f64 / 20.0).ceil() as i32 * 20;
        let press = s.t_start + ((3005 - s.t_start) as f64 / 20.0).ceil() as i32 * 20;
        assert_eq!(ev[0], (first_past, MISS));
        assert_eq!(ev[1].0, press);
    }
}
