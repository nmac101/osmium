//! Slider timing: duration, velocity, position-at-time and tick/repeat schedule, ported from stable's Slider
//! (end time, position, scoring points) and the
//! Beatmap timing helpers (SV factor).
use crate::{curve, loader::trunc, Beatmap, Kind, TimingPoint};

/// Beat length at `t` (ms), optionally scaled by the inherited-point SV factor (osu!/catch range; `beat_length_at_mode` for the others).
pub fn beat_length_at(tps: &[TimingPoint], t: f64, with_sv: bool) -> f64 {
    beat_length_at_mode(tps, t, with_sv, 0)
}

/// `beat_length_at` for a play mode: taiko (1) and mania (3) allow SV down to 0.01x.
pub fn beat_length_at_mode(tps: &[TimingPoint], t: f64, with_sv: bool, mode: i32) -> f64 {
    let (mut red, mut green) = (0usize, 0usize);
    for (i, tp) in tps.iter().enumerate() {
        if tp.time as i64 as f64 <= t {
            if tp.uninherited {
                red = i
            } else {
                green = i
            }
        }
    }
    let Some(base) = tps.get(red) else { return 0.0 };
    let f = if with_sv && green > red && tps[green].beat_length < 0.0 {
        sv_factor(&tps[green], mode)
    } else {
        1.0
    };
    base.beat_length * f
}

/// -beatLength as a float clamped to 10..1000 (taiko / mania: 10..10000), /100 (it is 1/SV). The quotient is NOT rounded to
/// single precision: stable is 32-bit .NET, whose x87 code keeps the float division at full precision when it is used straight away
/// (checked against real replays: slider end times and taiko converts only match this way).
fn sv_factor(tp: &TimingPoint, mode: i32) -> f64 {
    let max = if mode == 1 || mode == 3 {
        10000.0
    } else {
        1000.0
    };
    if tp.beat_length >= 0.0 {
        1.0
    } else {
        (-tp.beat_length as f32).clamp(10.0, max) as f64 / 100.0
    }
}

#[derive(Debug, Clone)]
pub struct SliderInfo {
    pub start: i32,
    /// Sum of the ball's per-segment, per-pass durations (float lengths, double running time), truncated: stable's end time
    /// (one past the int range is `i32::MIN`, as in .NET: Aspire maps' sliders that are over before they start).
    pub end_time: i32,
    /// pass count, at least 1
    pub slides: i32,
    /// pixel length from the .osu file, or the curve's own length when the file says 0
    pub length: f64,
    /// px per second
    pub velocity: f64,
    pub tick_distance: f64,
    pub path: Vec<(f32, f32)>,
    cum: Vec<f64>,
    /// when each of `movements` ends, for finding the one at a time (empty: not in time order, a duration past the int range)
    ends: Vec<i32>,
    /// tick, repeat and end times in order (the last entry is the end, pulled 36 ms early like stable's lenient end)
    pub score_points: Vec<i32>,
    /// a slider as osu!(lazer) shapes and times it (the Lazer mod); None: stable's
    pub lazer: Option<LazerTiming>,
}

/// A lazer slider's own path (relative to its head) and timing.
#[derive(Debug, Clone)]
pub struct LazerTiming {
    pub path: crate::lazer_curve::LazerPath,
    pub head: (f32, f32),
    pub start: f64,
    pub end: f64,
    pub span: f64,
    pub velocity: f64,
    pub tick_distance: f64,
}

impl LazerTiming {
    /// The slider's whole length in ms.
    pub fn duration(&self, slides: i32) -> f64 {
        let _ = slides;
        self.end - self.start
    }
    /// The ball at whole-slider `progress` (0..1; passes run back and forth), unstacked.
    pub fn curve_at(&self, slides: i32, progress: f64) -> (f32, f32) {
        let p = progress.clamp(0.0, 1.0) * slides as f64;
        let q = if (p as i32) % 2 == 1 {
            1.0 - p % 1.0
        } else {
            p % 1.0
        };
        let (x, y) = self.path.position_at(q);
        (self.head.0 + x, self.head.1 + y)
    }
}

impl SliderInfo {
    pub fn new(bm: &Beatmap, i: usize) -> Option<Self> {
        let o = &bm.hit_objects[i];
        let Kind::Slider {
            curve_type,
            points,
            slides,
            length,
            ..
        } = &o.kind
        else {
            return None;
        };
        let (sm, tr) = (
            bm.difficulty
                .get("SliderMultiplier")
                .copied()
                .unwrap_or(1.4),
            bm.difficulty.get("SliderTickRate").copied().unwrap_or(1.0),
        );
        let start = o.time;
        let slides = (*slides).max(1);
        let mode = bm
            .general
            .get("Mode")
            .and_then(|m| m.trim().parse().ok())
            .unwrap_or(0);
        let bl = beat_length_at_mode(&bm.timing_points, start as f64, true, mode);
        let scoring = 100.0 * sm / tr;
        let velocity = if bl > 0.0 {
            scoring * tr * (1000.0 / bl)
        } else {
            scoring * tr
        };
        let (mut path, length) =
            curve::slider_path_len(*curve_type, (o.x, o.y), points, *length, bm.format_version);
        // nothing left of the curve (a negative length): a slider that ends where and when it starts
        if path.is_empty() {
            path.push((o.x as f32, o.y as f32))
        }

        let mut cum = Vec::with_capacity(path.len());
        let mut acc = 0.0;
        for w in path.windows(2) {
            // `Line.rho` = XNA Length(): squares and root at full precision (x87), rounded to a float once
            acc += (((w[1].0 - w[0].0) as f64).powi(2) + ((w[1].1 - w[0].1) as f64).powi(2)).sqrt()
                as f32 as f64;
            cum.push(acc);
        }
        let plen = acc;

        // the tick spacing takes the SV of the last control point (of either kind) at or before the start
        let sv = bm
            .timing_points
            .iter()
            .rev()
            .find(|t| t.time <= start as f64)
            .or(bm.timing_points.first())
            .map_or(1.0, |t| sv_factor(t, mode));
        let mut tick_distance = if bm.format_version < 8 {
            scoring
        } else {
            scoring / sv
        };
        if plen > 0.0 && tick_distance > length {
            tick_distance = length;
        }

        let mut s = Self {
            start,
            end_time: start,
            slides,
            length,
            velocity,
            tick_distance,
            path,
            cum,
            ends: vec![],
            score_points: vec![],
            lazer: None,
        };
        s.ends = s.movements().map(|m| m.3).collect();
        if let Some(&last) = s.ends.last() {
            s.end_time = last;
            if !s.ends.is_sorted() || last < start {
                s.ends = vec![]
            }
            s.score_points =
                scoring_points(plen, slides, tick_distance, velocity, start, s.end_time);
        }
        Some(s)
    }

    /// Slider `i` as osu!(lazer) has it: its path, length, velocity and passes; `score_points` its ticks, repeats and end.
    pub fn lazer(bm: &Beatmap, i: usize) -> Option<Self> {
        let (timing, sv) = crate::lazer_curve::control_points(bm);
        Self::lazer_with(bm, i, &timing, &sv)
    }

    /// `lazer` with the map's control points worked out (`lazer_curve::control_points`).
    pub fn lazer_with(
        bm: &Beatmap,
        i: usize,
        timing: &[(f64, f64)],
        sv: &[(f64, f64)],
    ) -> Option<Self> {
        let o = &bm.hit_objects[i];
        let Kind::Slider {
            curve_type,
            points,
            slides,
            length,
            ..
        } = &o.kind
        else {
            return None;
        };
        let lp =
            crate::lazer_curve::path(*curve_type, (o.x, o.y), points, *length, bm.format_version);
        let (velocity, tick_distance) = crate::lazer_curve::slider_speed_with(bm, i, timing, sv);
        let slides = (*slides).max(1);
        let distance = lp.distance();
        // (lazer's end time is start + passes × distance / velocity, its duration end − start, a pass the duration / passes)
        let end = o.time as f64
            + if velocity > 0.0 {
                slides as f64 * distance / velocity
            } else {
                0.0
            };
        let span = (end - o.time as f64) / slides as f64;
        let head = (o.x as f32, o.y as f32);
        let path: Vec<(f32, f32)> = lp
            .points
            .iter()
            .map(|p| (head.0 + p.0, head.1 + p.1))
            .collect();
        let mut cum: Vec<f64> = lp.cumulative.iter().skip(1).copied().collect();
        cum.truncate(path.len().saturating_sub(1));
        let path = if path.is_empty() { vec![head] } else { path };
        let timing = LazerTiming {
            path: lp,
            head,
            start: o.time as f64,
            end,
            span,
            velocity,
            tick_distance,
        };
        let score_points = crate::judge::lazer::nested_times(
            o.time as f64,
            span,
            velocity,
            tick_distance,
            distance,
            slides,
        )
        .into_iter()
        .map(|t| t as i32)
        .collect();
        Some(Self {
            start: o.time,
            end_time: end as i32,
            slides,
            length: distance,
            velocity: velocity * 1000.0,
            tick_distance,
            path,
            cum,
            ends: vec![],
            score_points,
            lazer: Some(timing),
        })
    }

    /// Position at song time `t` (clamped to the slider's span): the polyline walked at `velocity` with passes chained
    /// back to back, so a pass lasts polyline_length/velocity. Stable has no such time lookup for osu! sliders (its
    /// ball follows the per-segment transforms, see `ball_at`); this is a smooth helper for drawing and event positions.
    pub fn position_at(&self, t: i32) -> (f32, f32) {
        if let Some(l) = &self.lazer {
            return l.curve_at(
                self.slides,
                if l.duration(self.slides) > 0.0 {
                    (t as f64 - l.start) / l.duration(self.slides)
                } else {
                    0.0
                },
            );
        }
        let plen = self.cum.last().copied().unwrap_or(0.0);
        // over before it starts (an end past the int range): at its end
        if self.end_time < self.start {
            return self.at_distance(if self.slides % 2 == 1 {
                plen as f32
            } else {
                0.0
            });
        }
        let t = t.clamp(self.start, self.end_time);
        if plen <= 0.0 || self.velocity <= 0.0 {
            return self.path[0];
        }
        let pass = plen / self.velocity * 1000.0;
        let el = (t - self.start) as f64;
        let k = ((el / pass).floor() as i32).min(self.slides - 1);
        let d = (self.velocity * (el - k as f64 * pass) / 1000.0).min(plen);
        let d = if k % 2 == 1 { plen - d } else { d };
        self.at_distance(d as f32)
    }

    /// Ball position as stable's tracking sees it: the ball sprite gets one Movement per path segment and pass, with start/end times truncated
    /// to int while the running time stays a double; the lookup takes the first Movement with start <= t <= end
    /// and lerps in f32, past the last one it extrapolates that one. Differs from `position_at` by up to ~1 ms of travel.
    pub fn ball_at(&self, t: i32) -> (f32, f32) {
        if self.lazer.is_some() {
            return self.position_at(t);
        }
        if self.velocity <= 0.0 {
            return self.path[0];
        }
        let lerp = |p1: (f32, f32), p2: (f32, f32), s: i32, e: i32| {
            if e == s {
                return p2;
            }
            let k = 1.0 - (e - t) as f32 / (e - s) as f32;
            (p1.0 + (p2.0 - p1.0) * k, p1.1 + (p2.1 - p1.1) * k)
        };
        if !self.ends.is_empty() {
            if t < self.start {
                return self.path[0];
            }
            let (k, s, e) = self.movement_at(t);
            let n = self.cum.len();
            let i = k % n;
            let (p1, p2) = if (k / n) % 2 == 1 {
                (self.path[n - i], self.path[n - 1 - i])
            } else {
                (self.path[i], self.path[i + 1])
            };
            return lerp(p1, p2, s, e);
        }
        let mut last = None;
        for (p1, p2, s, e) in self.movements() {
            if s <= t && e >= t {
                return lerp(p1, p2, s, e);
            }
            last = Some((p1, p2, s, e));
        }
        match last {
            Some((p1, p2, s, e)) if t > e => lerp(p1, p2, s, e),
            _ => self.path[0],
        }
    }

    /// The first of `movements` still running at `t` (the last one past them all): its index, start and end.
    fn movement_at(&self, t: i32) -> (usize, i32, i32) {
        let k = self
            .ends
            .partition_point(|&e| e < t)
            .min(self.ends.len() - 1);
        let from = if k == 0 { self.start } else { self.ends[k - 1] };
        (k, from, self.ends[k])
    }

    /// The ball sprite's Movement transforms in order: (from, to, start, end) per path segment and pass,
    /// unstacked. Times are truncated to int while the running time stays a double.
    pub fn movements(&self) -> impl Iterator<Item = ((f32, f32), (f32, f32), i32, i32)> + '_ {
        let n = self.cum.len();
        let mut t0 = self.start as f64;
        (0..if n == 0 { 0 } else { self.slides })
            .flat_map(move |pass| (0..n).map(move |k| (pass % 2 == 1, k)))
            .map(move |(rev, k)| {
                let i = if rev { n - 1 - k } else { k };
                let len = (self.cum[i] - if i == 0 { 0.0 } else { self.cum[i - 1] }) as f32;
                let dur = (1000f32 * len) as f64 / self.velocity;
                let (p1, p2) = if rev {
                    (self.path[i + 1], self.path[i])
                } else {
                    (self.path[i], self.path[i + 1])
                };
                let m = (p1, p2, trunc(t0), trunc(t0 + dur));
                t0 += dur;
                m
            })
    }

    /// The ball's pass and its distance from the head along the path at `t`, where `ball_at` puts it (held at the ends outside the slider).
    pub fn ball_distance(&self, t: i32) -> (i32, f32) {
        // (a lazer slider: its pass and the point along the path by its own timing)
        if let Some(l) = &self.lazer {
            let d = l.duration(self.slides);
            let p = if d > 0.0 {
                ((t as f64 - l.start) / d).clamp(0.0, 1.0)
            } else {
                1.0
            } * self.slides as f64;
            let q = if (p as i32) % 2 == 1 {
                1.0 - p % 1.0
            } else {
                p % 1.0
            };
            return ((p as i32).min(self.slides - 1), (q * self.length) as f32);
        }
        let n = self.cum.len();
        if n == 0 || self.velocity <= 0.0 || t <= self.start {
            return (0, 0.0);
        }
        let at = |m: usize, s: i32, e: i32| {
            let (pass, k) = ((m / n) as i32, m % n);
            let i = if pass % 2 == 1 { n - 1 - k } else { k };
            let (lo, hi) = (
                if i == 0 { 0.0 } else { self.cum[i - 1] as f32 },
                self.cum[i] as f32,
            );
            let f = if e == s {
                1.0
            } else {
                (1.0 - (e - t) as f32 / (e - s) as f32).clamp(0.0, 1.0)
            };
            let d = if pass % 2 == 1 {
                hi - (hi - lo) * f
            } else {
                lo + (hi - lo) * f
            };
            (pass, d)
        };
        if !self.ends.is_empty() {
            let (m, s, e) = self.movement_at(t);
            return at(m, s, e);
        }
        let mut last = (0, 0.0);
        for (m, (_, _, s, e)) in self.movements().enumerate() {
            last = at(m, s, e);
            if s <= t && e >= t {
                return last;
            }
        }
        last
    }

    pub(crate) fn at_distance(&self, d: f32) -> (f32, f32) {
        if self.cum.is_empty() || d == 0.0 {
            return self.path[0];
        }
        if d as f64 >= *self.cum.last().unwrap() {
            return *self.path.last().unwrap();
        }
        let i = self.cum.partition_point(|&c| c < d as f64);
        let (a, b) = (self.path[i], self.path[i + 1]);
        let lo = if i == 0 { 0.0 } else { self.cum[i - 1] };
        if self.cum[i] == lo {
            return a;
        }
        let k = ((d as f64 - lo) / (self.cum[i] - lo)) as f32;
        (a.0 + (b.0 - a.0) * k, a.1 + (b.1 - a.1) * k)
    }
}

/// Mirrors stable's accumulation loop: ticks sit at fixed path offsets, mirrored on odd passes; a tick within
/// 10 ms of travel of the pass end is dropped (it is the repeat/end point). The last point (the end) is pulled
/// 36 ms early but never before the slider's midpoint.
fn scoring_points(plen: f64, slides: i32, d: f64, vel: f64, start: i32, end_time: i32) -> Vec<i32> {
    let (mut out, mut dist, mut acc) = (vec![], 0.0f64, 0.0f64);
    let time = |x: f64| trunc(start as f64 + (x as f32) as f64 / vel * 1000.0);
    for _ in 0..slides {
        let mut remaining = plen;
        acc += plen;
        let mut dropped = false;
        while acc >= d && !dropped {
            dist += d;
            acc -= d;
            remaining -= d;
            dropped = remaining <= 0.01 * vel;
            if !dropped {
                out.push(time(dist));
            }
        }
        dist += acc;
        out.push(time(dist));
        if dropped {
            acc = 0.0
        } else {
            dist -= d - acc;
            acc = d - acc
        }
    }
    if let Some(l) = out.last_mut() {
        *l = (l.wrapping_sub(36)).max(start.wrapping_add(end_time.wrapping_sub(start) / 2));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bm(slides: i32, tick_rate: f64) -> Beatmap {
        crate::parse(&format!("osu file format v14\n[Difficulty]\nSliderMultiplier:1\nSliderTickRate:{tick_rate}\n[TimingPoints]\n0,1000,4,1,0,100,1,0\n[HitObjects]\n0,0,0,2,0,L|100:0,{slides},100\n"))
    }

    #[test]
    fn timing_and_position() {
        let b = bm(2, 2.0);
        let s = SliderInfo::new(&b, 0).unwrap();
        assert_eq!((s.end_time, s.velocity), (2000, 100.0));
        assert_eq!(s.position_at(500), (50.0, 0.0));
        assert_eq!(s.position_at(1500), (50.0, 0.0));
        assert_eq!(s.position_at(1000), (100.0, 0.0));
        assert_eq!(s.score_points, vec![500, 1000, 1500, 1964]);
    }

    #[test]
    fn ball_distance_follows_the_ball() {
        let s = SliderInfo::new(&bm(2, 2.0), 0).unwrap();
        assert_eq!(
            [-5, 250, 1250, 2500].map(|t| s.ball_distance(t)),
            [(0, 0.0), (0, 25.0), (1, 75.0), (1, 0.0)]
        );
        for t in [250, 1250] {
            assert_eq!(s.at_distance(s.ball_distance(t).1), s.ball_at(t))
        }
    }

    #[test]
    fn a_duration_past_the_int_range_ends_in_the_past() {
        let b = crate::parse("osu file format v14\n[Difficulty]\nSliderMultiplier:1\nSliderTickRate:1\n[TimingPoints]\n0,1E+9,4,1,0,100,1,0\n[HitObjects]\n0,0,500,2,0,L|100:0,1,300\n");
        let s = SliderInfo::new(&b, 0).unwrap();
        assert_eq!((s.end_time, s.position_at(600)), (i32::MIN, (300.0, 0.0)));
    }

    #[test]
    fn a_negative_length_leaves_just_the_head() {
        let b = crate::parse("osu file format v14\n[Difficulty]\nSliderMultiplier:1\nSliderTickRate:1\n[TimingPoints]\n0,1000,4,1,0,100,1,0\n[HitObjects]\n64,128,500,2,0,L|64:192,1,-350\n");
        let s = SliderInfo::new(&b, 0).unwrap();
        assert_eq!((s.end_time, s.ball_at(600)), (500, (64.0, 128.0)));
    }

    #[test]
    fn finding_the_movement_matches_walking_them() {
        let b = crate::parse("osu file format v14\n[Difficulty]\nSliderMultiplier:1.7\nSliderTickRate:1\n[TimingPoints]\n0,313,4,1,0,100,1,0\n[HitObjects]\n10,20,500,2,0,B|60:90|60:90|60:91|61:91|200:10|140:77,3,310\n");
        let fast = SliderInfo::new(&b, 0).unwrap();
        let walked = SliderInfo {
            ends: vec![],
            ..fast.clone()
        };
        assert!(!fast.ends.is_empty());
        for t in 400..fast.end_time + 100 {
            assert_eq!(
                (fast.ball_at(t), fast.ball_distance(t)),
                (walked.ball_at(t), walked.ball_distance(t)),
                "at {t}"
            )
        }
    }

    #[test]
    fn no_tick_at_end() {
        assert_eq!(
            SliderInfo::new(&bm(1, 1.0), 0).unwrap().score_points,
            vec![964]
        );
    }

    #[test]
    fn zero_length_and_zero_repeats_take_the_curve() {
        // length 0 = the curve's own length; 0 repeats = one pass
        let b = crate::parse("osu file format v14\n[Difficulty]\nSliderMultiplier:1\nSliderTickRate:1\n[TimingPoints]\n0,1000,4,1,0,100,1,0\n[HitObjects]\n0,0,0,2,0,L|100:0,0,0\n");
        let s = SliderInfo::new(&b, 0).unwrap();
        assert_eq!(
            (s.length, s.slides, s.end_time, s.score_points.clone()),
            (100.0, 1, 1000, vec![964])
        );
    }

    #[test]
    fn sv_scales_duration() {
        let b = crate::parse("osu file format v14\n[Difficulty]\nSliderMultiplier:1\nSliderTickRate:1\n[TimingPoints]\n0,1000,4,1,0,100,1,0\n0,-50,4,1,0,100,0,0\n[HitObjects]\n0,0,0,2,0,L|100:0,1,100\n");
        let s = SliderInfo::new(&b, 0).unwrap();
        assert_eq!(s.end_time, 500); // -50 = 2x SV
    }
}
