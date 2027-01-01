//! Slider path generation, ported from stable's Slider curve builder and its helpers.
//! f32 values like XNA's, but stable runs on 32-bit .NET (x87): temporaries that are never stored keep full precision, which
//! decides slider end times on borderline lengths (checked against real replays). Output is a polyline.

use std::collections::HashMap;
use std::ops::{Add, Div, Mul, Sub};

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct V(pub f32, pub f32);
impl Add for V {
    type Output = V;
    fn add(self, o: V) -> V {
        V(self.0 + o.0, self.1 + o.1)
    }
}
impl Sub for V {
    type Output = V;
    fn sub(self, o: V) -> V {
        V(self.0 - o.0, self.1 - o.1)
    }
}
impl Mul<f32> for V {
    type Output = V;
    fn mul(self, k: f32) -> V {
        V(self.0 * k, self.1 * k)
    }
}
impl Div<f32> for V {
    type Output = V;
    fn div(self, k: f32) -> V {
        V(self.0 / k, self.1 / k)
    }
}
impl V {
    /// XNA `Length()`: the sum of squares and the root at full precision (stable's x87 code), rounded to a float once
    pub(crate) fn len(self) -> f32 {
        ((self.0 as f64).powi(2) + (self.1 as f64).powi(2)).sqrt() as f32
    }
    fn len2(self) -> f32 {
        self.0 * self.0 + self.1 * self.1
    }
    pub(crate) fn dist(self, o: V) -> f32 {
        (self - o).len()
    }
}

fn catmull_rom(a: V, b: V, c: V, d: V, t: f32) -> V {
    let (t2, t3) = (t * t, t * t * t);
    let f = |a: f32, b: f32, c: f32, d: f32| {
        0.5 * (2.0 * b
            + (-a + c) * t
            + (2.0 * a - 5.0 * b + 4.0 * c - d) * t2
            + (-a + 3.0 * b - 3.0 * c + d) * t3)
    };
    V(f(a.0, b.0, c.0, d.0), f(a.1, b.1, c.1, d.1))
}

/// Fixed sampling used by stable for format v9 (50*n points, endpoint excluded).
fn bezier_fixed(p: &[V]) -> Vec<V> {
    // eight steps at a time, each with the same arithmetic as alone
    const W: usize = 8;
    let n = p.len();
    let steps = 50 * n;
    let mut out = vec![V::default(); steps];
    let run = |from: usize, part: &mut [V]| {
        let mut a = vec![([0.0f32; W], [0.0f32; W]); n];
        for (c, part) in part.chunks_mut(W).enumerate() {
            let t: [f32; W] = std::array::from_fn(|i| (from + c * W + i) as f32 / steps as f32);
            for (a, p) in a.iter_mut().zip(p) {
                *a = ([p.0; W], [p.1; W])
            }
            for k in 0..n {
                for l in 0..n - k - 1 {
                    let b = a[l + 1];
                    let a = &mut a[l];
                    for i in 0..W {
                        a.0[i] += (b.0[i] - a.0[i]) * t[i];
                        a.1[i] += (b.1[i] - a.1[i]) * t[i];
                    }
                }
            }
            for (i, o) in part.iter_mut().enumerate() {
                *o = V(a[0].0[i], a[0].1[i])
            }
        }
    };
    // the work grows with the cube of the points (an Aspire curve takes seconds): a long one is shared out over the cores
    let threads = if n < 256 {
        1
    } else {
        std::thread::available_parallelism().map_or(1, |c| c.get())
    };
    if threads == 1 {
        run(0, &mut out)
    } else {
        let size = steps.div_ceil(threads);
        std::thread::scope(|s| {
            for (c, part) in out.chunks_mut(size).enumerate() {
                let run = &run;
                s.spawn(move || run(c * size, part));
            }
        })
    }
    out
}

/// Adaptive de Casteljau flattening, tolerance 0.25 (stable's class).
fn bezier_adaptive(p: &[V]) -> Vec<V> {
    let n = p.len();
    let mut out = vec![];
    if n == 0 {
        return out;
    }
    let flat = |a: &[V]| (1..n - 1).all(|i| (a[i - 1] - a[i] * 2.0 + a[i + 1]).len2() <= 0.25);
    let subdivide = |a: &[V]| {
        let mut m = a.to_vec();
        let (mut l, mut r) = (vec![V::default(); n], vec![V::default(); n]);
        for j in 0..n {
            l[j] = m[0];
            r[n - j - 1] = m[n - j - 1];
            for k in 0..n - j - 1 {
                m[k] = (m[k] + m[k + 1]) / 2.0;
            }
        }
        (l, r)
    };
    let mut stack = vec![p.to_vec()];
    while let Some(a) = stack.pop() {
        if flat(&a) {
            let (l, r) = subdivide(&a);
            let mut m = l;
            m.extend_from_slice(&r[1..]); // 2n-1 points
            out.push(a[0]);
            for j in 1..n - 1 {
                out.push((m[2 * j - 1] + m[2 * j] * 2.0 + m[2 * j + 1]) * 0.25);
            }
        } else {
            let (l, r) = subdivide(&a);
            stack.push(r);
            stack.push(l);
        }
    }
    out.push(p[n - 1]);
    out
}

fn segs(pts: &[V], out: &mut Vec<(V, V)>) {
    out.extend(pts.windows(2).map(|w| (w[0], w[1])));
}

fn bezier(pts: &[V], version: i32) -> Vec<(V, V)> {
    let mut out = vec![];
    let n = pts.len();
    let mut start = 0;
    let mut m = 0;
    while m < n {
        let dup_next = m + 2 < n && pts[m] == pts[m + 1];
        if version > 8 {
            if dup_next || m == n - 1 {
                let range = &pts[start..=m];
                if range.len() == 2 {
                    out.push((range[0], range[1]));
                } else if version < 10 {
                    segs(&bezier_fixed(range), &mut out);
                } else {
                    segs(&bezier_adaptive(range), &mut out);
                }
                if dup_next {
                    m += 1;
                }
                start = m;
            }
        } else if version > 6 {
            if dup_next || m == n - 1 {
                segs(&bezier_adaptive(&pts[start..=m]), &mut out);
                if dup_next {
                    m += 1;
                }
                start = m;
            }
        } else if (m > 0 && pts[m] == pts[m - 1]) || m == n - 1 {
            segs(&bezier_adaptive(&pts[start..=m]), &mut out);
            start = m;
        }
        m += 1;
    }
    out
}

/// Circle through three points: centre, radius, start and end angle (end may be below start: clockwise).
/// Stable's float maths runs on the x87 unit (32-bit .NET), so the intermediates are kept at full precision and only the
/// stored centre and radius are rounded to floats.
fn circle_through(a: V, b: V, c: V) -> (V, f32, f64, f64) {
    let w = |v: V| (v.0 as f64, v.1 as f64);
    let ((ax, ay), (bx, by), (cx, cy)) = (w(a), w(b), w(c));
    let d = 2.0 * (ax * (by - cy) + bx * (cy - ay) + cx * (ay - by));
    let (a2, b2, c2) = (ax * ax + ay * ay, bx * bx + by * by, cx * cx + cy * cy);
    let centre = V(
        ((a2 * (by - cy) + b2 * (cy - ay) + c2 * (ay - by)) / d) as f32,
        ((a2 * (cx - bx) + b2 * (ax - cx) + c2 * (bx - ax)) / d) as f32,
    );
    let (ox, oy) = w(centre);
    let r = ((ox - ax).powi(2) + (oy - ay).powi(2)).sqrt() as f32;
    let ang = |p: V| (p.1 as f64 - oy).atan2(p.0 as f64 - ox);
    let tau = 6.2831854820251465; // stable's full turn is the single-precision 2*pi widened to double
    let start = ang(a);
    let mut mid = ang(b);
    let mut end = ang(c);
    while mid < start {
        mid += tau;
    }
    while end < start {
        end += tau;
    }
    if mid > end {
        end -= tau;
    }
    (centre, r, start, end)
}

fn perfect(pts: &[V]) -> Option<Vec<(V, V)>> {
    let (a, b, c) = (pts[0], pts[1], pts[2]);
    if (b.0 - a.0) * (c.1 - a.1) - (c.0 - a.0) * (b.1 - a.1) == 0.0 {
        return None;
    } // collinear
    let (centre, r, start, end) = circle_through(a, b, c);
    let at = |t: f64| V((t.cos() * r as f64) as f32, (t.sin() * r as f64) as f32) + centre;
    let n = (((end - start) * r as f64).abs() * 0.125) as i32;
    let mut out = vec![];
    let mut prev = a;
    for j in 1..n {
        let f = j as f64 / n as f64;
        let p = at(end * f + start * (1.0 - f));
        out.push((prev, p));
        prev = p;
    }
    out.push((prev, c));
    Some(out)
}

/// The raw curve pieces, for `examples/xcheck.rs` (checks them bit for bit against stable's).
#[doc(hidden)]
pub mod raw {
    use super::V;
    type P = (f32, f32);
    fn vs(p: &[P]) -> Vec<V> {
        p.iter().map(|&(x, y)| V(x, y)).collect()
    }
    fn ps(v: Vec<V>) -> Vec<P> {
        v.into_iter().map(|v| (v.0, v.1)).collect()
    }
    pub fn bezier_adaptive(p: &[P]) -> Vec<P> {
        ps(super::bezier_adaptive(&vs(p)))
    }
    pub fn bezier_fixed(p: &[P]) -> Vec<P> {
        ps(super::bezier_fixed(&vs(p)))
    }
    pub fn catmull_rom(p: [P; 4], t: f32) -> P {
        let v = vs(&p);
        let r = super::catmull_rom(v[0], v[1], v[2], v[3], t);
        (r.0, r.1)
    }
    pub fn circle_through(a: P, b: P, c: P) -> (P, f32, f64, f64) {
        let (o, r, s, e) = super::circle_through(V(a.0, a.1), V(b.0, b.1), V(c.0, c.1));
        ((o.0, o.1), r, s, e)
    }
}

/// Build the slider polyline. `head` is the slider start; `points` the curve points after the
/// type token (stable inserts the head at index 0 when absent). `length` is the .osu pixel
/// length; the path is cut/extended at the end to match it exactly (0 = keep natural length).
pub fn slider_path(
    curve_type: char,
    head: (i32, i32),
    points: &[(i32, i32)],
    length: f64,
    version: i32,
) -> Vec<(f32, f32)> {
    slider_path_len(curve_type, head, points, length, version).0
}

/// `slider_path` plus the length the slider ends up with: `length`, or the curve's own length when the file says 0
/// (stable adopts it as the slider's length before trimming).
pub fn slider_path_len(
    curve_type: char,
    head: (i32, i32),
    points: &[(i32, i32)],
    length: f64,
    version: i32,
) -> (Vec<(f32, f32)>, f64) {
    if points.len() < 100 {
        return make_path(curve_type, head, points, length, version);
    }
    let lock = || KEPT.lock().unwrap_or_else(|e| e.into_inner());
    let key = (curve_type, head, points.to_vec(), length.to_bits(), version);
    if let Some(p) = lock().get_or_insert_default().get(&key) {
        return p.clone();
    }
    let path = make_path(curve_type, head, points, length, version);
    let mut kept = lock();
    let kept = kept.get_or_insert_default();
    // at most 160 MB
    if kept.values().map(|p| p.0.len()).sum::<usize>() + path.0.len() > 20_000_000 {
        kept.clear()
    }
    kept.insert(key, path.clone());
    path
}

type PathKey = (char, (i32, i32), Vec<(i32, i32)>, u64, i32);
/// The paths of long sliders: a play's load asks for each about ten times (an Aspire map's together can have millions of points).
static KEPT: std::sync::Mutex<Option<HashMap<PathKey, (Vec<(f32, f32)>, f64)>>> =
    std::sync::Mutex::new(None);

/// Loading is over: free the kept paths.
pub fn forget_paths() {
    *KEPT.lock().unwrap_or_else(|e| e.into_inner()) = None
}

fn make_path(
    curve_type: char,
    head: (i32, i32),
    points: &[(i32, i32)],
    length: f64,
    version: i32,
) -> (Vec<(f32, f32)>, f64) {
    let head = V(head.0 as f32, head.1 as f32);
    let mut pts: Vec<V> = points.iter().map(|p| V(p.0 as f32, p.1 as f32)).collect();
    if pts.first() != Some(&head) {
        pts.insert(0, head);
    }
    let mut s: Vec<(V, V)> = vec![];
    match curve_type {
        'C' => {
            for i in 0..pts.len().saturating_sub(1) {
                let p1 = pts[i];
                let p0 = if i >= 1 { pts[i - 1] } else { p1 };
                let p2 = pts[i + 1];
                let p3 = pts.get(i + 2).copied().unwrap_or(p2 + (p2 - p1));
                for k in 0..50 {
                    s.push((
                        catmull_rom(p0, p1, p2, p3, k as f32 / 50.0),
                        catmull_rom(p0, p1, p2, p3, (k + 1) as f32 / 50.0),
                    ));
                }
            }
        }
        'B' => s = bezier(&pts, version),
        'P' if pts.len() == 3 => match perfect(&pts) {
            Some(v) => s = v,
            None => segs(&pts, &mut s),
        },
        'P' if pts.len() > 3 => s = bezier(&pts, version),
        _ => segs(&pts, &mut s),
    }
    let total: f64 = s.iter().map(|(a, b)| a.dist(*b) as f64).sum();
    let length = if length == 0.0 { total } else { length };
    trim(&mut s, total, length);
    (polyline(&s), length)
}

fn polyline(s: &[(V, V)]) -> Vec<(f32, f32)> {
    let mut path: Vec<(f32, f32)> = s.iter().map(|(a, _)| (a.0, a.1)).collect();
    if let Some((_, e)) = s.last() {
        path.push((e.0, e.1));
    }
    path
}

/// Cut the pieces (whose lengths add up to `total`) to `length`, or stretch the last one out to it.
fn trim(s: &mut Vec<(V, V)>, total: f64, length: f64) {
    if total > 0.0 {
        let mut excess = total - length; // negative = extend the last segment
        while let Some(&(a, b)) = s.last() {
            let d = a.dist(b) as f64;
            if d > excess + 0.0001 {
                if a != b {
                    // XNA normalises by multiplying with the reciprocal length, and the new length is a float difference.
                    // On stable's x87 code the reciprocal stays at full precision (only the stored components are floats).
                    let inv = 1.0 / (b - a).len() as f64;
                    let dir = V(
                        ((b.0 - a.0) as f64 * inv) as f32,
                        ((b.1 - a.1) as f64 * inv) as f32,
                    );
                    let last = s.len() - 1;
                    s[last].1 = a + dir * (d as f32 - excess as f32);
                }
                break;
            }
            s.pop();
            excess -= d;
        }
    }
}

/// A slider curve as stable's editor builds it from its control points (head first): the pieces before trimming, their length, and the
/// curve type a save writes. The editor (only) turns a perfect-circle arc into a Bezier when the arc's bounding box is wider or taller
/// than 640, or than 512 x 384 while a new point is being placed (`placing`); a perfect curve of more than 3 points is a Bezier, one of
/// fewer is a line, 3 points in a line stay a perfect curve.
pub struct EditorCurve {
    segs: Vec<(V, V)>,
    pub total: f64,
    pub savable: char,
}

impl EditorCurve {
    pub fn new(curve_type: char, pts: &[(f32, f32)], version: i32, placing: bool) -> Self {
        let pts: Vec<V> = pts.iter().map(|p| V(p.0, p.1)).collect();
        let mut s = vec![];
        let savable = match curve_type {
            'C' => {
                for i in 0..pts.len().saturating_sub(1) {
                    let p1 = pts[i];
                    let p0 = if i >= 1 { pts[i - 1] } else { p1 };
                    let p2 = pts[i + 1];
                    let p3 = pts.get(i + 2).copied().unwrap_or(p2 + (p2 - p1));
                    for k in 0..50 {
                        s.push((
                            catmull_rom(p0, p1, p2, p3, k as f32 / 50.0),
                            catmull_rom(p0, p1, p2, p3, (k + 1) as f32 / 50.0),
                        ))
                    }
                }
                'C'
            }
            'B' => {
                s = bezier(&pts, version);
                'B'
            }
            'P' if pts.len() > 3 => {
                s = bezier(&pts, version);
                'B'
            }
            'P' if pts.len() == 3 => match perfect(&pts).filter(|_| !arc_too_big(&pts, placing)) {
                Some(v) => {
                    s = v;
                    'P'
                }
                None if (pts[1].0 - pts[0].0) * (pts[2].1 - pts[0].1)
                    - (pts[2].0 - pts[0].0) * (pts[1].1 - pts[0].1)
                    == 0.0 =>
                {
                    segs(&pts, &mut s);
                    'P'
                }
                None => {
                    s = bezier(&pts, version);
                    'B'
                }
            },
            _ => {
                segs(&pts, &mut s);
                'L'
            }
        };
        let total = s.iter().map(|(a, b)| a.dist(*b) as f64).sum();
        Self {
            segs: s,
            total,
            savable,
        }
    }

    /// The polyline cut to `length` (0: the whole curve).
    pub fn path(&self, length: f64) -> Vec<(f32, f32)> {
        let mut s = self.segs.clone();
        trim(
            &mut s,
            self.total,
            if length == 0.0 { self.total } else { length },
        );
        polyline(&s)
    }
}

/// The editor's size check on a perfect-circle arc through three points: its bounding box (both ends and every quarter-turn point the
/// arc passes).
fn arc_too_big(p: &[V], placing: bool) -> bool {
    let (centre, r, t0, t1) = circle_through(p[0], p[1], p[2]);
    let at = |t: f64| V((t.cos() * r as f64) as f32, (t.sin() * r as f64) as f32) + centre;
    let (a, b) = (at(t0), at(t1));
    let (mut lo, mut hi) = (V(a.0.min(b.0), a.1.min(b.1)), V(a.0.max(b.0), a.1.max(b.1)));
    let (from, to) = (t0.min(t1), t0.max(t1));
    let mut i = (from * 2.0 / std::f64::consts::PI + 1.0) as i32;
    while (i as f32 * 0.5) as f64 * std::f64::consts::PI < to {
        let q = at((i as f32 * 0.5) as f64 * std::f64::consts::PI);
        (lo, hi) = (
            V(lo.0.min(q.0), lo.1.min(q.1)),
            V(hi.0.max(q.0), hi.1.max(q.1)),
        );
        i += 1;
    }
    let (w, h) = (hi.0 - lo.0, hi.1 - lo.1);
    (placing && (w > 512.0 || h > 384.0)) || w > 640.0 || h > 640.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plen(p: &[(f32, f32)]) -> f64 {
        p.windows(2)
            .map(|w| V(w[0].0, w[0].1).dist(V(w[1].0, w[1].1)) as f64)
            .sum()
    }

    #[test]
    fn linear_cut_and_extend() {
        let p = slider_path('L', (0, 0), &[(100, 0)], 50.0, 14);
        assert_eq!(p.last().unwrap(), &(50.0, 0.0));
        let p = slider_path('L', (0, 0), &[(100, 0)], 150.0, 14);
        assert_eq!(p.last().unwrap(), &(150.0, 0.0)); // stable extends short sliders
    }

    #[test]
    fn perfect_circle_arc_length() {
        // quarter circle radius 100 through (100,0),(70.71,70.71),(0,100)... centred at origin
        let p = slider_path('P', (100, 0), &[(71, 71), (0, 100)], 0.0, 14);
        let l = plen(&p);
        assert!((l - 157.08).abs() < 3.0, "{l}");
    }

    #[test]
    fn bezier_matches_requested_length() {
        let p = slider_path('B', (0, 0), &[(50, 100), (100, 0)], 120.0, 14);
        assert!((plen(&p) - 120.0).abs() < 0.01);
    }

    #[test]
    fn fixed_bezier_is_the_plain_one_bit_for_bit() {
        for n in [1usize, 2, 3, 7, 40, 260] {
            let p: Vec<V> = (0..n)
                .map(|i| V((i * 7919 % 611) as f32 - 50.0, (i * 104729 % 487) as f32))
                .collect();
            let plain = (0..50 * n).map(|i| {
                let t = i as f32 / (50 * n) as f32;
                let mut a = p.clone();
                for k in 0..n {
                    for l in 0..n - k - 1 {
                        a[l] = a[l] + (a[l + 1] - a[l]) * t;
                    }
                }
                (a[0].0.to_bits(), a[0].1.to_bits())
            });
            let fast = bezier_fixed(&p)
                .into_iter()
                .map(|v| (v.0.to_bits(), v.1.to_bits()));
            assert!(fast.eq(plain), "{n}");
        }
    }

    #[test]
    fn catmull_hits_control_points() {
        let p = slider_path('C', (0, 0), &[(100, 0), (100, 100)], 0.0, 7);
        assert!(p.contains(&(100.0, 0.0)));
    }
}
