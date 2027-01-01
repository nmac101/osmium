//! osu!taiko, ported from stable: the objects a map turns into (don / kat notes, big notes, drumrolls, swells; an osu! map converts the
//! same way, short sliders becoming streams of notes), drumroll ticks and swell hit counts, judging, score, HP and the Auto replay.
pub mod judge;
pub mod stars;

use crate::{
    difficulty::difficulty_range, slider::beat_length_at_mode, Beatmap, Kind, TimingPoint,
};

/// Where every note is hit: stable's taiko hit position (playfield units, 640 × 480 field)
pub const HIT_X: f32 = 160.0;
pub const HIT_Y: f32 = 125.0;

/// stable's slider multiplier factor for taiko (the single-precision 1.4, widened)
const SV_FACTOR: f64 = 1.399999976158142;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaikoKind {
    /// a don (centre, red) or kat (rim, blue) note
    Circle,
    /// a drumroll (yellow): hit as often as you like on its ticks
    Roll,
    /// a swell (denden): alternate centre and rim a number of times
    Swell,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TaikoObject {
    pub kind: TaikoKind,
    pub start: i32,
    /// stable's end time (a swell's can come earlier in play: once cleared it ends then)
    pub end: i32,
    /// a big note / big drumroll (the finish hitsound)
    pub big: bool,
    /// a note hit on the centre (no whistle / clap); else on the rim
    pub don: bool,
    /// in a kiai section (the control point 5 ms after its start): scores ×1.2
    pub kiai: bool,
    /// hit-sound flags
    pub hitsound: i32,
    /// object-level sample volume (0: the control point's)
    pub volume: i32,
    /// the beatmap object it came from (a converted slider makes several notes)
    pub source: usize,
    /// drumroll: ms between ticks (stable's minimum hit delay), its tick times, its length in osu!px (the scroll draws it this long ×
    /// the speed factor), whether the tick after its end can still be hit (the next object isn't too close)
    pub tick_spacing: f64,
    pub ticks: Vec<i32>,
    pub length: f64,
    pub endpoint: bool,
    /// swell: hits needed (stable shows one more and clears when it reaches below zero)
    pub hits: i32,
}

impl TaikoObject {
    /// stable's hittable range start: a drumroll's opens one tick early
    pub fn open(&self) -> i32 {
        if self.kind == TaikoKind::Roll {
            self.start - self.tick_spacing as i32
        } else {
            self.start
        }
    }
    /// stable's hittable range end: a drumroll's closes a tick late unless the next object is too close
    pub fn close(&self) -> i32 {
        if self.kind == TaikoKind::Roll && self.endpoint {
            self.end + self.tick_spacing as i32
        } else {
            self.end
        }
    }
}

fn mode_of(bm: &Beatmap) -> i32 {
    bm.general
        .get("Mode")
        .and_then(|m| m.trim().parse().ok())
        .unwrap_or(0)
}

pub(crate) fn point_at(tps: &[TimingPoint], t: f64) -> Option<&TimingPoint> {
    tps.iter().rev().find(|p| p.time <= t).or(tps.first())
}

/// Kiai at song time `t` (the control point in effect then).
pub fn kiai_at(bm: &Beatmap, t: f64) -> bool {
    point_at(&bm.timing_points, t).is_some_and(|p| p.effects & 1 != 0)
}

/// The scroll numbers of a taiko play: the slider multiplier ×1.4 and stable's velocity at a time (osu!px per second).
#[derive(Clone, Copy)]
pub struct Scroll {
    scoring_distance: f64,
    tick_rate: f64,
    mode: i32,
}

impl Scroll {
    pub fn new(bm: &Beatmap) -> Self {
        let sm = bm
            .difficulty
            .get("SliderMultiplier")
            .copied()
            .unwrap_or(1.4)
            * SV_FACTOR;
        let tick_rate = bm.difficulty.get("SliderTickRate").copied().unwrap_or(1.0);
        Self {
            scoring_distance: 100.0 * sm / tick_rate,
            tick_rate,
            mode: mode_of(bm),
        }
    }
    /// stable's slider velocity at `t` (px / s, with the green line's SV)
    pub fn velocity(&self, bm: &Beatmap, t: i32) -> f64 {
        let bl = beat_length_at_mode(&bm.timing_points, t as f64, true, self.mode);
        if bl > 0.0 {
            self.scoring_distance * self.tick_rate * (1000.0 / bl)
        } else {
            self.scoring_distance * self.tick_rate
        }
    }
    /// The play's preempt: how long before its time a note at the first control point's speed comes on screen (≤ 5 s)
    pub fn preempt(&self, bm: &Beatmap) -> i32 {
        let first = bm.timing_points.first().map_or(0, |p| p.time as i32);
        (5000f64).min(600.0 / self.velocity(bm, first) / 0.6000000238418579 * 1000.0) as i32
    }
}

/// The map's taiko objects with `mods` (Double Time / Half Time change how many hits a swell needs) in stable's order (by start time,
/// ties in file order). `v2`: ScoreV2, whose drumroll ticks are spaced differently.
pub fn objects(bm: &Beatmap, mods: i32, v2: bool) -> Vec<TaikoObject> {
    let native = mode_of(bm) == 1;
    let sc = Scroll::new(bm);
    let tps = &bm.timing_points;
    let tr = sc.tick_rate;
    let od = bm
        .difficulty
        .get("OverallDifficulty")
        .copied()
        .unwrap_or(5.0);
    let spinner_ratio = difficulty_range(od, 3.0, 5.0, 7.5, mods);
    let order: Vec<usize> = if bm.file_order.len() == bm.hit_objects.len() {
        bm.file_order.clone()
    } else {
        (0..bm.hit_objects.len()).collect()
    };
    let kiai = |t: i32| point_at(tps, (t + 5) as f64).is_some_and(|p| p.effects & 1 != 0);
    let circle = |t: i32, hs: i32, volume: i32, source: usize| TaikoObject {
        kind: TaikoKind::Circle,
        start: t,
        end: t,
        big: hs & 4 != 0,
        don: hs & !4 & !1 == 0,
        kiai: kiai(t),
        hitsound: hs,
        volume,
        source,
        tick_spacing: 0.0,
        ticks: vec![],
        length: 0.0,
        endpoint: true,
        hits: 0,
    };
    let mut list: Vec<TaikoObject> = vec![];
    for i in order {
        let h = &bm.hit_objects[i];
        match &h.kind {
            Kind::Circle => list.push(circle(h.time, h.hitsound, h.sample.volume, i)),
            Kind::Slider {
                slides,
                length,
                edge_hitsounds,
                ..
            } => {
                // the drumroll's length: the file's (a taiko slider never measures its curve) ×1.4, over all its passes
                let segments = (*slides).max(1);
                let spatial = length * SV_FACTOR;
                let total = spatial * segments as f64;
                let num = sc.scoring_distance * tr;
                let bl = beat_length_at_mode(tps, h.time as f64, true, sc.mode);
                let end = h.time.wrapping_add(crate::loader::trunc(total / num * bl));
                let velocity = sc.velocity(bm, h.time);
                let bl = beat_length_at_mode(tps, h.time as f64, bm.format_version < 8, sc.mode);
                let step = (bl / tr).min(end.wrapping_sub(h.time) as f64 / segments as f64);
                if step > 0.0 && !native && total / velocity * 1000.0 < 2.0 * bl {
                    // a short slider in a converted map: a note on every tick, the edge sounds in turn
                    let mut t = h.time as f64;
                    let mut k = 0usize;
                    while t <= end as f64 + step / 8.0 {
                        let hs = if edge_hitsounds.is_empty() {
                            h.hitsound
                        } else {
                            let s = edge_hitsounds[k];
                            k = (k + 1) % edge_hitsounds.len();
                            s
                        };
                        list.push(circle(t as i32, hs, 0, i));
                        t += step;
                    }
                } else {
                    list.push(TaikoObject {
                        kind: TaikoKind::Roll,
                        start: h.time,
                        end,
                        big: h.hitsound & 4 != 0,
                        don: false,
                        kiai: kiai(h.time),
                        hitsound: h.hitsound,
                        volume: h.sample.volume,
                        source: i,
                        tick_spacing: 0.0,
                        ticks: vec![],
                        length: total,
                        endpoint: true,
                        hits: 0,
                    });
                }
            }
            Kind::Spinner { end_time } => {
                let mut req =
                    ((end_time.wrapping_sub(h.time) as f32 / 1000.0) as f64 * spinner_ratio) as i32;
                req = 1f32.max(req as f32 * 1.65) as i32;
                if mods & crate::difficulty::DOUBLE_TIME != 0 {
                    req = 1.max((req as f32 * 0.75) as i32)
                }
                if mods & crate::difficulty::HALF_TIME != 0 {
                    req = 1.max((req as f32 * 1.5) as i32)
                }
                list.push(TaikoObject {
                    kind: TaikoKind::Swell,
                    start: h.time,
                    end: *end_time,
                    big: false,
                    don: false,
                    kiai: false,
                    hitsound: h.hitsound,
                    volume: h.sample.volume,
                    source: i,
                    tick_spacing: 0.0,
                    ticks: vec![],
                    length: 0.0,
                    endpoint: true,
                    hits: req,
                });
            }
            // (mania holds make nothing)
            Kind::Hold { .. } => {}
        }
    }
    // stable inserts each object after every one with the same start
    list.sort_by_key(|o| o.start);
    // drumroll ticks: spacing, whether the tick past the end is hittable, the tick times
    for o in list.iter_mut().filter(|o| o.kind == TaikoKind::Roll) {
        o.tick_spacing = tick_spacing(bm, o.start, v2)
    }
    let n = list.len();
    for i in 0..n {
        if list[i].kind != TaikoKind::Roll {
            continue;
        }
        let (mhd, end) = (list[i].tick_spacing, list[i].end);
        if i + 1 < n && list[i + 1].open() - (end + mhd as i32) <= mhd as i32 {
            list[i].endpoint = false
        }
        let close = list[i].close();
        let mut t = list[i].start as f64;
        let mut ticks = vec![];
        while t < close as f64 {
            ticks.push(t as i32);
            if mhd <= 0.0 {
                break;
            }
            t += mhd;
        }
        list[i].ticks = ticks;
    }
    list
}

/// stable's drumroll tick spacing ("minimum hit delay"): an eighth of a beat (a sixth for triple tick rates), doubled / halved into
/// 60..120 ms; ScoreV2: a quarter of a beat (a third at tick rate 3).
fn tick_spacing(bm: &Beatmap, start: i32, v2: bool) -> f64 {
    let tr = bm.difficulty.get("SliderTickRate").copied().unwrap_or(1.0);
    let mode = mode_of(bm);
    let bl = |sv: bool| beat_length_at_mode(&bm.timing_points, start as f64, sv, mode);
    if v2 {
        return if tr == 3.0 {
            bl(false) / 3.0
        } else {
            bl(false) / 4.0
        };
    }
    let mut num = if bm.format_version < 8 {
        bl(true) / 8.0
    } else if tr == 3.0 || tr == 6.0 || tr == 1.5 {
        bl(false) / 6.0
    } else {
        bl(false) / 8.0
    };
    // shortcut: stable loops forever on a zero beat length; the port leaves the spacing at zero (one tick)
    if num <= 0.0 {
        return 0.0;
    }
    while num < 60.0 {
        num *= 2.0
    }
    while num > 120.0 {
        num /= 2.0
    }
    num
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(mode: i32, objects: &str) -> Beatmap {
        crate::parse(&format!("osu file format v14\n[General]\nMode: {mode}\n[Difficulty]\nOverallDifficulty:5\nSliderMultiplier:1.4\nSliderTickRate:1\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n{objects}"))
    }

    #[test]
    fn notes_rolls_and_swells() {
        let bm = map(1, "256,192,1000,1,0\n256,192,1500,1,2\n256,192,2000,1,4\n256,192,2500,2,0,L|400:192,1,280\n256,192,5000,12,0,7000\n");
        let o = objects(&bm, 0, false);
        assert_eq!(
            o.iter().map(|o| o.kind).collect::<Vec<_>>(),
            [
                TaikoKind::Circle,
                TaikoKind::Circle,
                TaikoKind::Circle,
                TaikoKind::Roll,
                TaikoKind::Swell
            ]
        );
        assert_eq!(
            (o[0].don, o[1].don, o[2].don, o[2].big),
            (true, false, true, true)
        );
        // 280 px × 1.4 over 100 × 1.4 × 1.4 px per beat of 500 ms = 1000 ms; ticks every 500 / 8 = 62.5 ms, the one past the end too
        assert_eq!(o[3].end, 3500);
        assert_eq!(o[3].tick_spacing, 62.5);
        assert_eq!(o[3].ticks.len(), 17);
        // 2 s at OD 5: (int)(2 × 5) = 10, × 1.65 = 16
        assert_eq!(o[4].hits, 16);
    }

    #[test]
    fn converted_short_slider_becomes_notes() {
        // an osu! map: a slider shorter than two beats turns into notes on its ticks (the edge sounds in turn)
        let bm = map(0, "256,192,1000,2,0,L|300:192,1,70,2|8\n");
        let o = objects(&bm, 0, false);
        assert!(o.iter().all(|o| o.kind == TaikoKind::Circle));
        assert_eq!(
            o.iter().map(|o| (o.start, o.hitsound)).collect::<Vec<_>>(),
            [(1000, 2), (1250, 8)]
        );
    }
}
