//! osu!taiko's playfield, ported from stable's taiko ruleset and hit-object manager: the bar (its left drum panel with the four drum
//! halves lighting on presses, the right lane, the kiai glow), notes, drumrolls and swells scrolling from the right to the hit position
//! at their own speed, barlines, judgements over the hit position, notes flying up to the health bar when hit, the scrolling banner
//! (pass / fail) and the mascot above the bar. Positions are stable's: the "TopLeft" field (640 × 480 virtual units, × H/480 px) and the
//! wide gamefield (the same, 72 units lower).
use crate::draw::Canvas;
use crate::skinned::{blit, sprite, text_layout, Fx, Sp, Sprites};
use osm_assets::SkinLookup;
use osm_beatmap::judge::{Event, Part};
use osm_beatmap::taiko::judge::{self as tj, TaikoPlay};
use osm_beatmap::taiko::{TaikoKind, TaikoObject, HIT_X, HIT_Y};
use std::sync::Arc;

type Rgb = (u8, u8, u8);

/// stable's taiko note colours
const DON: Rgb = (235, 69, 44);
const KAT: Rgb = (67, 142, 172);
const ROLL: Rgb = (252, 184, 6);
/// the wide gamefield's 1x texel in virtual units (its sprite ratio: 512 / 8 × 1.42 / 128)
const FIELD_UNIT: f32 = 0.71;
/// the wide gamefield sits 72 virtual units down (centred 384-tall playfield, ¾ of the spare height above it)
const FIELD_Y: f32 = 72.0;

/// The taiko textures.
pub struct TaikoSprites {
    circle: Option<Sp>,
    big: Option<Sp>,
    overlay: Vec<Sp>,
    big_overlay: Vec<Sp>,
    approach: Option<Sp>,
    glow: Option<Sp>,
    bar_left: Option<Sp>,
    bar_right: Option<Sp>,
    bar_right_glow: Option<Sp>,
    inner: Option<Sp>,
    outer: Option<Sp>,
    barline: Option<Sp>,
    roll_middle: Option<Sp>,
    roll_end: Option<Sp>,
    tick: Option<Sp>,
    warning: Option<Sp>,
    spinner_circle: Option<Sp>,
    spinner_approach: Option<Sp>,
    banner: Option<Sp>,
    banner_fail: Option<Sp>,
    /// judgements: hit0, hit100, hit100k, hit300, hit300k (each the taiko- version, else the plain one)
    judgements: Vec<(&'static str, Vec<Sp>)>,
    /// mascot animations: idle, kiai, fail, clear
    mascot: [Vec<Sp>; 4],
    /// skin.ini Version ≥ 2.1: the new bar layout
    new_bar: bool,
    /// the skin's `taiko.ttf` (the title strip's face)
    title_font: Option<fontdue::Font>,
    /// `taiko-flower-group` frames (the combo burst with the ComboBurst option)
    pub(crate) flower: Vec<Sp>,
}

fn sp(f: osm_assets::Found) -> Sp {
    Sp {
        img: Arc::new(f.img),
        scale: f.scale,
    }
}

/// stable loads the taiko note and bar images as greyscale (its texture loader's luminance), tinting them in play.
fn grey(f: osm_assets::Found) -> Sp {
    let mut img = f.img;
    for p in img.rgba.chunks_exact_mut(4) {
        let l = (0.299 * p[0] as f64 + 0.587 * p[1] as f64 + 0.114 * p[2] as f64) as u8;
        (p[0], p[1], p[2]) = (l, l, l);
    }
    Sp {
        img: Arc::new(img),
        scale: f.scale,
    }
}

impl TaikoSprites {
    pub fn load(skin: &SkinLookup, ini: &osm_assets::skin::SkinIni) -> Self {
        // (the bar and its decorations come from the skin or the game, never the beatmap)
        let own = SkinLookup {
            beatmap_dir: None,
            skin_dir: skin.skin_dir.clone(),
            builtin: skin.builtin,
            hires: skin.hires,
        };
        let all = |n: &str| skin.find(n).map(sp);
        let mine = |n: &str| own.find(n).map(sp);
        let frames = |l: &SkinLookup, n: &str| -> Vec<Sp> {
            l.frames(n, true).into_iter().map(sp).collect()
        };
        let grey_frames = |n: &str| -> Vec<Sp> {
            skin.frames(n, true)
                .into_iter()
                .map(|f| if f.scale > 0 { grey(f) } else { sp(f) })
                .collect()
        };
        let judgement = |n: &'static str| {
            (n, {
                let f = frames(skin, &format!("taiko-{n}"));
                if f.is_empty() {
                    frames(skin, n)
                } else {
                    f
                }
            })
        };
        Self {
            circle: skin.find("taikohitcircle").map(grey),
            big: skin.find("taikobigcircle").map(grey),
            overlay: grey_frames("taikohitcircleoverlay"),
            big_overlay: frames(skin, "taikobigcircleoverlay"),
            approach: mine("approachcircle"),
            glow: mine("taiko-glow"),
            bar_left: mine("taiko-bar-left"),
            bar_right: own.find("taiko-bar-right").map(grey),
            bar_right_glow: mine("taiko-bar-right-glow"),
            inner: mine("taiko-drum-inner"),
            outer: mine("taiko-drum-outer"),
            barline: mine("taiko-barline"),
            roll_middle: all("taiko-roll-middle"),
            roll_end: all("taiko-roll-end"),
            tick: all("sliderscorepoint"),
            warning: all("spinner-warning"),
            spinner_circle: mine("spinner-circle"),
            spinner_approach: mine("spinner-approachcircle"),
            banner: mine("taiko-slider"),
            banner_fail: mine("taiko-slider-fail"),
            judgements: ["hit0", "hit100", "hit100k", "hit300", "hit300k"]
                .into_iter()
                .map(judgement)
                .collect(),
            mascot: [
                "pippidonidle",
                "pippidonkiai",
                "pippidonfail",
                "pippidonclear",
            ]
            .map(|n| skin.frames(n, false).into_iter().map(sp).collect()),
            new_bar: ini.version >= 2.1,
            title_font: skin
                .skin_dir
                .as_ref()
                .and_then(|d| std::fs::read_dir(d).ok())
                .into_iter()
                .flatten()
                .flatten()
                .find(|e| {
                    e.file_name()
                        .to_string_lossy()
                        .eq_ignore_ascii_case("taiko.ttf")
                })
                .and_then(|e| std::fs::read(e.path()).ok())
                .and_then(|b| fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok()),
            flower: skin
                .frames("taiko-flower-group", true)
                .into_iter()
                .map(sp)
                .collect(),
        }
    }
}

/// The big notes' decoration image: stable's own `taikobigcircle` lookup (greyscale) for the one at the hit position.
fn size(s: &Sp) -> (f32, f32) {
    ((s.img.w / s.scale) as f32, (s.img.h / s.scale) as f32)
}

/// stable's linear / eased tween clamped to the span.
fn tween(a: f32, b: f32, t: f64, t0: f64, t1: f64, easing: i32) -> f32 {
    if t <= t0 {
        return a;
    }
    if t >= t1 {
        return b;
    }
    osm_beatmap::storyboard::ease(easing, t - t0, a as f64, (b - a) as f64, t1 - t0) as f32
}

/// A taiko play's playfield.
pub struct TaikoScene {
    pub sprites: TaikoSprites,
    objs: Arc<Vec<TaikoObject>>,
    /// per object its scroll speed (osu!px per second, the speed mods applied) and the barlines' (time, speed)
    speed: Vec<f64>,
    bars: Vec<(i32, f64)>,
    /// the speed mods' factor (Hard Rock 1.4 × the window's width over 640, Easy 0.8), the manager's preempt
    speed_mod: f64,
    hr_width: bool,
    preempt: i32,
    mods: i32,
    hidden: bool,
    w100: i32,
    w50: i32,
    /// the map has a storyboard (stable then leaves out the scrolling banner)
    pub storyboard: bool,
    /// the beatmap's display title (the bar under the playfield)
    pub title: String,
    /// per beat of the play: (time, beat length) of each uninherited point
    beats: Vec<(i32, f64)>,
    /// the tick rate is 1.5, 3 or 6: every third drumroll tick is a big one (else every fourth)
    triple: bool,
    /// the drum keys' names (centre left / right, rim left / right), shown over the drum at the start; Cinema (no title strip)
    pub key_names: [String; 4],
    pub cinema: bool,
    /// rendered texts by (text, px bits)
    texts:
        std::sync::Mutex<std::collections::HashMap<(String, u32), Option<Arc<osm_assets::Image>>>>,
}

impl TaikoScene {
    pub fn new(
        bm: &osm_beatmap::Beatmap,
        objs: &[TaikoObject],
        sprites: TaikoSprites,
        mods: i32,
        windows: (i32, i32, i32),
    ) -> Self {
        let sc = osm_beatmap::taiko::Scroll::new(bm);
        let v2 = mods & osm_beatmap::score::Mods::SCORE_V2 != 0;
        let (hr, ez, hd) = (mods & 0x10 != 0, mods & 2 != 0, mods & 8 != 0);
        let speed_mod = if hr {
            1.399999976158142
        } else if ez {
            0.800000011920929
        } else {
            1.0
        };
        // barlines: one per measure of each uninherited point (the first of a point can be left out), up to the last object's end
        let tps: Vec<&osm_beatmap::TimingPoint> =
            bm.timing_points.iter().filter(|p| p.uninherited).collect();
        let mut bars = vec![];
        if let (Some(first), Some(last)) = (tps.first(), objs.iter().map(|o| o.end).max()) {
            let end = last + 1;
            let mut idx = 0;
            let mut offset = first.time;
            let measure = first.beat_length * first.meter as f64;
            if measure > 0.0 {
                offset -= measure * (offset / measure) as i32 as f64;
                if offset < 0.0 {
                    offset += measure
                }
            }
            while offset <= end as f64 {
                let cp = tps[idx];
                if offset > cp.time || cp.effects & 8 == 0 {
                    bars.push((offset as i32, sc.velocity(bm, offset as i32)))
                }
                let m = cp.beat_length * cp.meter as f64;
                if m < 0.001 {
                    if idx + 1 >= tps.len() {
                        break;
                    }
                    idx += 1;
                    offset = tps[idx].time;
                }
                offset += m;
                if idx + 1 < tps.len() && offset >= tps[idx + 1].time {
                    idx += 1;
                    offset = tps[idx].time
                }
            }
        }
        let title = {
            let m = &bm.metadata;
            let a = m.get("Artist").cloned().unwrap_or_default();
            let t = m.get("Title").cloned().unwrap_or_default();
            if a.is_empty() {
                t
            } else {
                format!("{a} - {t}")
            }
        };
        Self {
            speed: objs.iter().map(|o| sc.velocity(bm, o.start)).collect(),
            bars,
            speed_mod,
            hr_width: hr && !(v2 && hd),
            preempt: sc.preempt(bm),
            hidden: hd && (v2 || !hr),
            mods,
            w100: windows.1,
            w50: windows.2,
            storyboard: false,
            title,
            beats: tps.iter().map(|p| (p.time as i32, p.beat_length)).collect(),
            triple: matches!(
                bm.difficulty.get("SliderTickRate").copied().unwrap_or(1.0),
                1.5 | 3.0 | 6.0
            ),
            key_names: Default::default(),
            cinema: mods & crate::modselect::CINEMA != 0,
            texts: Default::default(),
            objs: Arc::new(objs.to_vec()),
            sprites,
        }
    }

    pub fn objects(&self) -> &[TaikoObject] {
        &self.objs
    }

    /// The objects as the loader changed them (spinners ending with the track).
    pub fn reloaded(self, bm: &osm_beatmap::Beatmap) -> Self {
        let objs = osm_beatmap::taiko::objects(
            bm,
            self.mods,
            self.mods & osm_beatmap::score::Mods::SCORE_V2 != 0,
        );
        let (storyboard, w, keys) = (
            self.storyboard,
            (0, self.w100, self.w50),
            self.key_names.clone(),
        );
        let mut s = Self::new(bm, &objs, self.sprites, self.mods, w);
        (s.storyboard, s.key_names) = (storyboard, keys);
        s
    }

    /// The speed factor for a `vw` wide window (Hard Rock widens with the window).
    fn factor(&self, vw: f32) -> f64 {
        if self.hr_width {
            self.speed_mod * (vw / 640.0) as f64
        } else {
            self.speed_mod
        }
    }

    /// How far right of the hit position objects come in (Hidden: a 640 wide field).
    fn reach(&self, vw: f32) -> i32 {
        if self.hidden {
            600
        } else {
            vw as i32 - 40
        }
    }

    /// An object's x at `t`: it slides in from `reach` right of the hit position, reaching it at its time, then on left (300 units plus
    /// a drumroll's length) until it has passed. Before its slide starts it waits at the slide's start, off the right edge.
    /// shortcut: stable's code reads as if a note sat at the hit position while it fades in (its fade starts 1000 px / speed early, the
    /// slide (W − 40) px / speed early, and sprites only move while a movement runs), but stable doesn't show that: something not found
    /// in the code keeps them off screen. Upgrade if the mechanism turns up.
    fn x_at(&self, start: i32, end: i32, speed: f64, extra: f64, t: f64, vw: f32) -> f32 {
        let v = speed * self.factor(vw);
        let reach = self.reach(vw);
        let (into, out) = (
            (reach as f64 / v * 1000.0) as i32,
            (300.0 / v * 1000.0) as i32,
        );
        if t < start as f64 {
            tween(
                HIT_X + reach as f32,
                HIT_X,
                t,
                (start - into) as f64,
                start as f64,
                0,
            )
        } else {
            tween(
                HIT_X,
                HIT_X - (300.0 + extra) as f32,
                t,
                start as f64,
                (end + out) as f64,
                0,
            )
        }
    }

    /// A note's own fade before it is judged: in over 400 ms from its appearance (1000 px / speed early), out over the 100 → 50 windows;
    /// Hidden: in to 0.6 of that, out by 0.3.
    fn circle_alpha(&self, i: usize, t: f64) -> f32 {
        let o = &self.objs[i];
        let p = (1000.0 / self.speed[i] * 1000.0) as i32;
        let (h6, h3) = (
            (o.start - (p as f64 * 0.6) as i32) as f64,
            (o.start - (p as f64 * 0.3) as i32) as f64,
        );
        if self.hidden {
            if t < h6 {
                tween(0.0, 1.0, t, (o.start - p) as f64, h6, 0)
            } else {
                tween(1.0, 0.0, t, h6, h3, 0)
            }
        } else if t < (o.start + self.w100) as f64 {
            tween(
                0.0,
                1.0,
                t,
                (o.start - p) as f64,
                (o.start - p + 400) as f64,
                0,
            )
        } else {
            tween(
                1.0,
                0.0,
                t,
                (o.start + self.w100) as f64,
                (o.start + self.w50) as f64,
                0,
            )
        }
    }

    /// How many beats pass from `a` to `b` (song ms), the beat length changing at each uninherited point.
    fn beats_between(&self, a: f64, b: f64) -> f64 {
        let mut n = 0.0;
        let mut x = a;
        // the last point at or before `x` (walked on with it: an Aspire map can have tens of thousands)
        let mut i = self
            .beats
            .partition_point(|p| p.0 as f64 <= x)
            .saturating_sub(1);
        while x < b {
            while self.beats.get(i + 1).is_some_and(|p| p.0 as f64 <= x) {
                i += 1
            }
            let bl = self.beats.get(i).map_or(500.0, |p| p.1).max(1.0);
            let next = self
                .beats
                .get(i + 1)
                .map_or(b, |p| (p.0 as f64).min(b).max(x + 1e-9));
            n += (next - x) / bl;
            x = next;
        }
        n
    }

    /// The beat length in effect at `t`.
    fn beat_at(&self, t: i32) -> f64 {
        self.beats
            .iter()
            .rev()
            .find(|b| b.0 <= t)
            .or(self.beats.first())
            .map_or(500.0, |b| b.1)
    }
}

/// The judgement name of a result code (stable's handler; None: no sprite).
fn judgement_name(code: i32) -> Option<&'static str> {
    if code == tj::SWELL_MISS {
        return None;
    }
    if code < 0 {
        return Some("hit0");
    }
    let big = code & tj::BIG != 0;
    match code & 0x1F000706 {
        512 => Some(if big { "hit100k" } else { "hit100" }),
        1024 => Some(if big { "hit300k" } else { "hit300" }),
        _ => None,
    }
}

impl crate::Scene {
    /// The taiko playfield at song time `t` into `cv` (a `w` × `h` frame). `fall`: object command ranges for the fail animation.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn draw_taiko(
        &self,
        cv: &mut Canvas,
        ts: &TaikoScene,
        sp: &Sprites,
        t: i32,
        w: usize,
        h: usize,
        fall: &mut Vec<(std::ops::Range<usize>, Option<u32>, f32)>,
    ) {
        let Some(play) = self.judged.taiko.clone() else {
            return;
        };
        let r = h as f32 / 480.0;
        let vw = w as f32 / r;
        let tf = t as f64;
        let now = self.clock.as_ref().map_or(tf, |c| c.1);
        let s = &ts.sprites;
        let kiai = self.kiai_at(t);
        // field positions to screen px
        let wide = |x: f32, y: f32| (x * r, (y + FIELD_Y) * r);
        let put =
            |cv: &mut Canvas, img: &Option<Sp>, p: (f32, f32), mult: f32, tint: Rgb, a: f32| {
                if let Some(i) = img {
                    blit(cv, i, p.0, p.1, r, mult, tint, a)
                }
            };
        // top-left anchored sprite: centre from its size
        let put_tl = |cv: &mut Canvas,
                      img: &Option<Sp>,
                      x: f32,
                      y: f32,
                      mult: (f32, f32),
                      tint: Rgb,
                      a: f32,
                      flip: bool| {
            let Some(i) = img else { return };
            let (iw, ih) = size(i);
            let (dw, dh) = (iw * mult.0, ih * mult.1);
            let (cx, cy) = ((x + dw / 2.0) * r, (y + dh / 2.0) * r);
            let k = r / i.scale as f32;
            let (tw, th) = crate::skinned::drawn_texels(i);
            let uv = [
                0.0,
                0.0,
                tw as f32 / i.img.w as f32,
                th as f32 / i.img.h as f32,
            ];
            if a > 0.0 {
                cv.cmds.push(crate::draw::Cmd::Sprite {
                    img: i.img.clone(),
                    cx,
                    cy,
                    w: tw as f32 * k * mult.0,
                    h: th as f32 * k * mult.1,
                    ang: 0.0,
                    uv: if flip {
                        [uv[2], uv[1], uv[0], uv[3]]
                    } else {
                        uv
                    },
                    tint: [tint.0, tint.1, tint.2].map(|v| v as f32 / 255.0),
                    alpha: a.min(1.0),
                    additive: false,
                })
            }
        };
        // Hidden: the hit-object layer (all of this) shows only the 640 units of a 4:3 field
        let clip = ts.hidden && vw > 640.0;
        if clip {
            cv.cmds.push(crate::draw::Cmd::Clip(Some([
                0.0,
                0.0,
                640.0 * r,
                h as f32,
            ])))
        }
        // kiai beat flashes (stable's ruleset, each beat in kiai): for every visible object not judged yet, a `lighting` at its position
        // (the hit position: under the lane, depth 0) in its colour, and an additive copy of its first sprite (drawn after the objects)
        let pre = |i: usize| (1000.0 / ts.speed[i] * 1000.0) as i32;
        let mut copies: Vec<(usize, i32, i32)> = vec![];
        let beats: Vec<(i32, i32)> = crate::beats_on(&self.kiai_beats, self.kiai_longest, t)
            .iter()
            .filter(|&&(b, len)| t >= b && t < b + 2 * len.max(25))
            .copied()
            .collect();
        // the objects that may show in one of them: an Aspire map can have a beat every ms and thousands of objects
        let since = beats.iter().map(|b| b.0).min().unwrap_or(t);
        let near: Vec<usize> = (0..if beats.is_empty() { 0 } else { ts.objs.len() })
            .filter(|&i| {
                let o = &ts.objs[i];
                let end = play.ends.get(i).copied().unwrap_or(o.end);
                let early = match o.kind {
                    TaikoKind::Circle => pre(i),
                    TaikoKind::Roll => ts.preempt,
                    TaikoKind::Swell => 400,
                };
                t >= o.start - early && since <= end + 240
            })
            .collect();
        for &(b, len) in &beats {
            for &i in &near {
                let o = &ts.objs[i];
                let end = play.ends.get(i).copied().unwrap_or(o.end);
                let visible = match o.kind {
                    TaikoKind::Circle => b >= o.start - pre(i) && b <= end + 240,
                    TaikoKind::Roll => b >= o.start - ts.preempt && b <= end + 240,
                    TaikoKind::Swell => b >= o.start - 400 && b <= end,
                };
                let judged = play
                    .hit_at
                    .get(i)
                    .copied()
                    .flatten()
                    .is_some_and(|h| h <= b)
                    && !(o.kind == TaikoKind::Circle
                        && o.big
                        && !self
                            .judged
                            .events
                            .iter()
                            .any(|e| e.obj == i && e.t <= b && e.code & tj::FIRST_HIT == 0));
                let n = len.min(end - b);
                if !visible || judged || n < 0 {
                    continue;
                }
                let colour = match o.kind {
                    TaikoKind::Circle => {
                        if o.don {
                            DON
                        } else {
                            KAT
                        }
                    }
                    TaikoKind::Roll => ROLL,
                    TaikoKind::Swell => (255, 255, 255),
                };
                if let Some(l) = sp.lighting.as_ref().filter(|_| self.hit_lighting) {
                    let a = if t < b + 50 {
                        tween(0.0, 0.5, tf, b as f64, (b + 50) as f64, 0)
                    } else {
                        tween(0.5, 0.0, tf, (b + 50) as f64, (b + 2 * n) as f64, 0)
                    };
                    let p = wide(HIT_X, HIT_Y);
                    sprite(cv, l, p.0, p.1, r, FIELD_UNIT * 1.2, 0.0, colour, a, true);
                }
                // (a note hit already, e.g. a big note's first hit, has cleared its sprites: nothing to copy)
                let cleared =
                    o.kind == TaikoKind::Circle
                        && self.judged.events.iter().any(|e| {
                            e.obj == i && e.t <= b && e.code > 0 && e.part == Part::Circle
                        });
                if t < b + n && !cleared {
                    copies.push((i, b, n))
                }
            }
        }
        // the lane: black under it, the right bar (stretched across a wide window), its kiai glow
        let stretch = if vw > 640.0 {
            s.bar_right
                .as_ref()
                .map_or(1.0, |b| 2.0 + (vw - 640.0) / 0.625 / size(b).0)
        } else {
            1.0
        };
        rect(cv, 0.0, 143.0 * r, 1024.0 * stretch * r, 109.0 * r, 1.0);
        let bar_x = if s.new_bar { 0.0 } else { 113.0 };
        put_tl(
            cv,
            &s.bar_right,
            bar_x,
            135.0,
            (0.625 * stretch, 0.625),
            (255, 255, 255),
            1.0,
            false,
        );
        let kiai_t = self.kiai.iter().filter(|k| k.0 <= t).last().copied();
        let glow_a = match kiai_t {
            Some((k0, k1)) if t < k1 => tween(0.0, 1.0, tf, k0 as f64, (k0 + 150) as f64, 0),
            Some((_, k1)) => tween(1.0, 0.0, tf, k1 as f64, (k1 + 150) as f64, 0),
            None => 0.0,
        };
        put_tl(
            cv,
            &s.bar_right_glow,
            bar_x,
            135.0,
            (0.625 * stretch, 0.625),
            (255, 255, 255),
            glow_a,
            false,
        );
        // barlines
        if let Some(b) = &s.barline {
            for &(bt, v) in &ts.bars {
                let vv = v * ts.factor(vw);
                let into = (ts.reach(vw) as f64 / vv * 1000.0) as i32;
                let out = (300.0 / vv * 1000.0) as i32;
                if t < bt - into || t > bt + out {
                    continue;
                }
                let x = if t < bt {
                    tween(
                        HIT_X + ts.reach(vw) as f32,
                        HIT_X,
                        tf,
                        (bt - into) as f64,
                        bt as f64,
                        0,
                    )
                } else {
                    tween(HIT_X, HIT_X - 300.0, tf, bt as f64, (bt + out) as f64, 0)
                };
                let p = wide(x, HIT_Y);
                blit(cv, b, p.0, p.1, r, FIELD_UNIT * 0.88, (255, 255, 255), 1.0);
            }
        }
        // the hit position: the kiai glow, the approach ring and a faint big note
        let glow_now = match kiai_t {
            Some((k0, k1)) if t < k1 => (
                tween(0.0, 1.0, now.min(tf), k0 as f64, (k0 + 100) as f64, 0),
                tween(0.1, 0.7, tf, k0 as f64, (k0 + 120) as f64, 1),
            ),
            Some((_, k1)) => (tween(1.0, 0.0, tf, k1 as f64, (k1 + 600) as f64, 0), 0.7),
            None => (0.0, 0.7),
        };
        let bump = play
            .drums
            .iter()
            .rev()
            .find(|d| d.fly && kiai && tf - (d.t as f64) < 80.0)
            .map(|d| tween(0.85, 0.7, tf, d.t as f64, (d.t + 80) as f64, 1));
        let hp = wide(HIT_X, HIT_Y);
        put(
            cv,
            &s.glow,
            hp,
            FIELD_UNIT * bump.unwrap_or(glow_now.1),
            (255, 228, 0),
            glow_now.0,
        );
        put(
            cv,
            &s.approach,
            hp,
            FIELD_UNIT * 0.73,
            (255, 255, 255),
            180.0 / 255.0,
        );
        put(
            cv,
            &s.big,
            hp,
            FIELD_UNIT * 0.7,
            (255, 255, 255),
            120.0 / 255.0,
        );
        // objects, later ones under earlier ones
        let n = ts.objs.len();
        let last = ts.objs.partition_point(|o| o.start - 10000 <= t);
        let fail_at = self.judged.fail;
        let mut ev_by_obj: Vec<Vec<&Event>> = vec![vec![]; n];
        for e in self.judged.events.iter().filter(|e| e.t <= t && e.obj < n) {
            ev_by_obj[e.obj].push(e)
        }
        for i in (0..last).rev() {
            let o = &ts.objs[i];
            let v = ts.speed[i] * ts.factor(vw);
            if tf > (o.end + (300.0 / v * 1000.0) as i32) as f64 + 500.0
                && o.kind != TaikoKind::Swell
            {
                continue;
            }
            // (a drumroll faded out: an Aspire one can take minutes more to leave the lane)
            if o.kind == TaikoKind::Roll
                && tf > o.end as f64
                && t >= o.end + (ts.preempt as f32 * 2.0 / 3.0) as i32
            {
                continue;
            }
            let from = cv.cmds.len();
            let extra = if o.kind == TaikoKind::Roll {
                o.length * ts.factor(vw)
            } else {
                0.0
            };
            let x = ts.x_at(o.start, o.end, ts.speed[i], extra, tf, vw);
            let scale = if o.big { 1.0 } else { 0.65 };
            let hit_at = play.hit_at.get(i).copied().flatten().filter(|&h| h <= t);
            match o.kind {
                TaikoKind::Circle => {
                    // hit: gone at once; else fading in and (unhit) out over the 100 → 50 windows; Hidden: gone before the hit position
                    let first = ev_by_obj[i].first();
                    if first.is_some_and(|e| e.code > 0) {
                        continue;
                    }
                    let a = ts.circle_alpha(i, tf);
                    if a <= 0.0 {
                        continue;
                    }
                    let pos = wide(x, HIT_Y);
                    let (body, over) = if o.big {
                        (&s.big, &s.big_overlay)
                    } else {
                        (&s.circle, &s.overlay)
                    };
                    if let Some(b) = body {
                        sprite(
                            cv,
                            b,
                            pos.0,
                            pos.1,
                            r,
                            FIELD_UNIT * scale,
                            0.0,
                            if o.don { DON } else { KAT },
                            a,
                            false,
                        )
                    }
                    if let Some(ov) = self.taiko_overlay_frame(over, t) {
                        sprite(
                            cv,
                            ov,
                            pos.0,
                            pos.1,
                            r,
                            FIELD_UNIT * scale,
                            0.0,
                            (255, 255, 255),
                            a,
                            false,
                        )
                    }
                }
                TaikoKind::Roll => {
                    let p0 = (o.start - ts.preempt) as f64;
                    let fade_out = |a: f32| {
                        if tf > o.end as f64 {
                            tween(
                                1.0,
                                0.0,
                                tf,
                                o.end as f64,
                                (o.end + (ts.preempt as f32 * 2.0 / 3.0) as i32) as f64,
                                0,
                            ) * a
                        } else {
                            a
                        }
                    };
                    let a = fade_out(tween(0.0, 1.0, tf, p0, o.start as f64, 0));
                    let colour = roll_colour(
                        o,
                        &ev_by_obj[i],
                        tf,
                        osm_beatmap::score::to_rate(1.0, self.mods),
                    );
                    let radius = 45.44 * scale;
                    // body: from the head's centre `length` units right; the end cap past it
                    let pos = wide(x, HIT_Y);
                    if let Some(m) = &s.roll_middle {
                        let (_, mh) = size(m);
                        let len = extra as f32;
                        if len > 0.0 && a > 0.0 {
                            cv.cmds.push(crate::draw::Cmd::Sprite {
                                img: m.img.clone(),
                                cx: pos.0 + len * r / 2.0,
                                cy: pos.1,
                                w: len * r,
                                h: mh * FIELD_UNIT * scale * r,
                                ang: 0.0,
                                uv: [0.0, 0.0, 1.0, 1.0],
                                tint: [colour.0, colour.1, colour.2].map(|v| v as f32 / 255.0),
                                alpha: a,
                                additive: false,
                            });
                        }
                        let _ = radius;
                    }
                    if let Some(e) = &s.roll_end {
                        let (ew, _) = size(e);
                        let cx = pos.0 + extra as f32 * r + ew * FIELD_UNIT * scale * r / 2.0;
                        blit(cv, e, cx, pos.1, r, FIELD_UNIT * scale, colour, a);
                    }
                    // ticks (a yellow one every fourth, third with triple tick rates), each gone 40 ms after it was hit
                    if let Some(tk) = &s.tick {
                        let hits: Vec<i32> = ev_by_obj[i]
                            .iter()
                            .filter(|e| e.part == Part::Tick)
                            .map(|e| e.t)
                            .collect();
                        let len_ms = (o.end - o.start).max(1) as f64;
                        for (k, &tt) in o.ticks.iter().enumerate().skip(1) {
                            let consumed = tick_consumed(o, k, &hits);
                            let ta = consumed.map_or(a, |c| {
                                a * tween(1.0, 0.0, tf, c as f64, (c + 40) as f64, 0)
                            });
                            if ta <= 0.0 {
                                continue;
                            }
                            let major = if ts.triple { k % 3 == 0 } else { k & 3 == 0 };
                            let off = (extra * (tt - o.start) as f64 / len_ms) as f32;
                            blit(
                                cv,
                                tk,
                                pos.0 + off * r,
                                pos.1,
                                r,
                                FIELD_UNIT * scale * if major { 1.0 } else { 0.8 },
                                if major {
                                    (255, 255, 0)
                                } else {
                                    (255, 255, 255)
                                },
                                ta,
                            );
                        }
                    }
                    // the head: visible until the drumroll ends
                    if tf <= o.end as f64 {
                        let ha = tween(
                            0.0,
                            1.0,
                            tf,
                            (o.start - pre(i)) as f64,
                            (o.start - pre(i) + 400) as f64,
                            0,
                        );
                        let (body, over) = if o.big {
                            (&s.big, &s.big_overlay)
                        } else {
                            (&s.circle, &s.overlay)
                        };
                        if let Some(b) = body {
                            sprite(
                                cv,
                                b,
                                pos.0,
                                pos.1,
                                r,
                                FIELD_UNIT * scale,
                                0.0,
                                colour,
                                ha,
                                false,
                            )
                        }
                        if let Some(ov) = self.taiko_overlay_frame(over, t) {
                            sprite(
                                cv,
                                ov,
                                pos.0,
                                pos.1,
                                r,
                                FIELD_UNIT * scale,
                                0.0,
                                (255, 255, 255),
                                ha,
                                false,
                            )
                        }
                    }
                }
                TaikoKind::Swell => {
                    let end = play.ends.get(i).copied().unwrap_or(o.end);
                    // the warning sign slides in like a note, then at the swell's start flies to the middle, growing and fading
                    if let Some(wn) = &s.warning {
                        let into = (ts.reach(vw) as f64 / v * 1000.0) as i32;
                        let a = tween(
                            0.0,
                            1.0,
                            tf,
                            (o.start - ts.preempt) as f64,
                            (o.start - (ts.preempt as f64 * 0.6) as i32) as f64,
                            0,
                        );
                        if tf < o.start as f64 {
                            let wx = tween(
                                HIT_X + ts.reach(vw) as f32,
                                HIT_X,
                                tf,
                                (o.start - into) as f64,
                                o.start as f64,
                                0,
                            );
                            let p = wide(wx, HIT_Y);
                            blit(cv, wn, p.0, p.1, r, FIELD_UNIT, (255, 255, 255), a);
                        } else if tf < (o.start + 200) as f64 {
                            let k = ((tf - o.start as f64) / 200.0) as f32;
                            let p = wide(HIT_X + (256.0 - HIT_X) * k, HIT_Y + (196.0 - HIT_Y) * k);
                            blit(
                                cv,
                                wn,
                                p.0,
                                p.1,
                                r,
                                FIELD_UNIT
                                    * tween(
                                        1.0,
                                        3.0,
                                        tf,
                                        o.start as f64,
                                        (o.start + 200) as f64,
                                        1,
                                    ),
                                (255, 255, 255),
                                tween(1.0, 0.0, tf, o.start as f64, (o.start + 200) as f64, 0),
                            );
                        }
                    }
                    self.draw_swell(cv, ts, sp, &play, i, end, &ev_by_obj[i], tf, r, vw);
                }
            }
            if fail_at.is_some() {
                fall.push((from..cv.cmds.len(), Some(i as u32), 0.0))
            }
            let _ = hit_at;
        }
        // the kiai copies (over the objects): the first sprite where it is now, additive, tinted its colour + max(25, 300 − R − G − B),
        // fading 0.3 × its alpha at the beat → 0 over n
        for (i, b, n) in copies {
            let o = &ts.objs[i];
            let a = |alpha_b: f32| tween(0.3 * alpha_b, 0.0, tf, b as f64, (b + n) as f64, 0);
            let lift = |c: Rgb| {
                let k = 25.max(300 - c.0 as i32 - c.1 as i32 - c.2 as i32);
                (
                    (c.0 as i32 + k).min(255) as u8,
                    (c.1 as i32 + k).min(255) as u8,
                    (c.2 as i32 + k).min(255) as u8,
                )
            };
            let scale = if o.big { 1.0 } else { 0.65 };
            let v = ts.speed[i] * ts.factor(vw);
            match o.kind {
                TaikoKind::Circle => {
                    let p = wide(ts.x_at(o.start, o.end, ts.speed[i], 0.0, tf, vw), HIT_Y);
                    if let Some(body) = if o.big { &s.big } else { &s.circle } {
                        sprite(
                            cv,
                            body,
                            p.0,
                            p.1,
                            r,
                            FIELD_UNIT * scale,
                            0.0,
                            lift(if o.don { DON } else { KAT }),
                            a(ts.circle_alpha(i, b as f64)),
                            true,
                        )
                    }
                }
                TaikoKind::Roll => {
                    let extra = o.length * ts.factor(vw);
                    let p = wide(ts.x_at(o.start, o.end, ts.speed[i], extra, tf, vw), HIT_Y);
                    let colour = lift(roll_colour(
                        o,
                        &ev_by_obj[i],
                        b as f64,
                        osm_beatmap::score::to_rate(1.0, self.mods),
                    ));
                    let head_a = tween(
                        0.0,
                        1.0,
                        b as f64,
                        (o.start - pre(i)) as f64,
                        (o.start - pre(i) + 400) as f64,
                        0,
                    );
                    let body_a = tween(
                        0.0,
                        1.0,
                        b as f64,
                        (o.start - ts.preempt) as f64,
                        o.start as f64,
                        0,
                    );
                    if let Some(body) = if o.big { &s.big } else { &s.circle } {
                        sprite(
                            cv,
                            body,
                            p.0,
                            p.1,
                            r,
                            FIELD_UNIT * scale,
                            0.0,
                            colour,
                            a(head_a),
                            true,
                        )
                    }
                    if let Some(m) = &s.roll_middle {
                        let len = extra as f32;
                        if len > 0.0 {
                            cv.cmds.push(crate::draw::Cmd::Sprite {
                                img: m.img.clone(),
                                cx: p.0 + len * r / 2.0,
                                cy: p.1,
                                w: len * r,
                                h: size(m).1 * FIELD_UNIT * scale * r,
                                ang: 0.0,
                                uv: [0.0, 0.0, 1.0, 1.0],
                                tint: [colour.0, colour.1, colour.2].map(|v| v as f32 / 255.0),
                                alpha: a(body_a),
                                additive: true,
                            })
                        }
                    }
                    if let Some(e) = &s.roll_end {
                        blit_additive(
                            cv,
                            e,
                            p.0 + extra as f32 * r + size(e).0 * FIELD_UNIT * scale * r / 2.0,
                            p.1,
                            r,
                            FIELD_UNIT * scale,
                            colour,
                            a(body_a),
                        )
                    }
                }
                TaikoKind::Swell => {
                    if let Some(wn) = s.warning.as_ref().filter(|_| tf < o.start as f64) {
                        let into = (ts.reach(vw) as f64 / v * 1000.0) as i32;
                        let p = wide(
                            tween(
                                HIT_X + ts.reach(vw) as f32,
                                HIT_X,
                                tf,
                                (o.start - into) as f64,
                                o.start as f64,
                                0,
                            ),
                            HIT_Y,
                        );
                        let wa = tween(
                            0.0,
                            1.0,
                            b as f64,
                            (o.start - ts.preempt) as f64,
                            (o.start - (ts.preempt as f64 * 0.6) as i32) as f64,
                            0,
                        );
                        blit_additive(cv, wn, p.0, p.1, r, FIELD_UNIT, (255, 255, 255), a(wa));
                    }
                }
            }
        }
        // drumroll counters (the score font at the hit position)
        for (i, o) in ts.objs[..last]
            .iter()
            .enumerate()
            .filter(|(_, o)| o.kind == TaikoKind::Roll && o.start <= t && t <= o.end + 300)
        {
            let hits: Vec<i32> = ev_by_obj[i]
                .iter()
                .filter(|e| e.part == Part::Tick)
                .map(|e| e.t)
                .collect();
            if hits.is_empty() {
                continue;
            }
            let last_hit = *hits.last().unwrap();
            let a = if tf > o.end as f64 {
                tween(0.6, 0.0, tf, o.end as f64, (o.end + 300) as f64, 0)
            } else {
                tween(1.0, 0.6, tf, last_hit as f64, (last_hit + 300) as f64, 0)
            };
            let (glyphs, gw) = text_layout(
                &sp.font,
                &hits.len().to_string(),
                false,
                sp.ini.overlap("ScoreOverlap") as f32,
            );
            let k = FIELD_UNIT * 0.8;
            let gh = glyphs.first().map_or(0.0, |g| size(g.0).1);
            let (x0, y0) = (HIT_X - gw * k / 2.0, HIT_Y + FIELD_Y - gh * k / 2.0);
            for (g, gx) in glyphs {
                let (w1, h1) = size(g);
                blit(
                    cv,
                    g,
                    (x0 + gx * k + w1 * k / 2.0) * r,
                    (y0 + h1 * k / 2.0) * r,
                    r,
                    k,
                    (255, 255, 255),
                    a,
                )
            }
        }
        // the drum panel over the lane's left end, its halves lighting on presses, the key names fading out at the start
        put_tl(
            cv,
            &s.bar_left,
            0.0,
            135.0,
            (0.625, 0.625),
            (255, 255, 255),
            1.0,
            false,
        );
        let (inner, outer): ([(f32, f32); 2], [(f32, f32); 2]) = if s.new_bar {
            ([(0.0, 135.0), (56.0, 135.0)], [(0.0, 135.0), (56.0, 135.0)])
        } else {
            (
                [(18.0, 166.0), (54.0, 166.0)],
                [(8.0, 158.0), (53.0, 158.0)],
            )
        };
        for (k, bit, img, pos, flip) in [
            (0, tj::DON_L, &s.inner, inner[0], false),
            (1, tj::DON_R, &s.inner, inner[1], true),
            (2, tj::KAT_L, &s.outer, outer[0], true),
            (3, tj::KAT_R, &s.outer, outer[1], false),
        ] {
            let _ = k;
            let Some(d) = play
                .drums
                .iter()
                .rev()
                .find(|d| d.keys & bit != 0 && d.t <= t)
            else {
                continue;
            };
            let dt = tf - d.t as f64;
            let a = if dt < 80.0 {
                tween(0.0, 1.0, dt, 0.0, 80.0, 1)
            } else if dt < 100.0 {
                1.0
            } else {
                tween(1.0, 0.0, dt, 100.0, 150.0, 0)
            };
            put_tl(
                cv,
                img,
                pos.0,
                pos.1,
                (0.625, 0.625),
                (255, 255, 255),
                a,
                flip,
            );
        }
        // judgements over the hit position
        for e in self
            .judged
            .events
            .iter()
            .filter(|e| e.part == Part::Circle && e.t <= t && t - e.t < 1100)
        {
            let Some(name) = judgement_name(e.code) else {
                continue;
            };
            let Some((_, frames)) = s.judgements.iter().find(|j| j.0 == name) else {
                continue;
            };
            let Some(img) = frames.first() else { continue };
            let dt = (t - e.t) as f64;
            let p = wide(HIT_X, HIT_Y);
            if e.code < 0 {
                if self.mods & osm_beatmap::score::Mods::RELAX != 0 {
                    continue;
                }
                let rot =
                    self.draws
                        .get(Fx::Miss, (e.t as u32 as u64) << 32 | e.obj as u64, |rr| {
                            vec![rr.next_single(-0.15, 0.15)]
                        })[0];
                let (a, sc, rot) = crate::skinned::miss_frame(dt as i32, rot);
                let sc = if frames.len() == 1 {
                    if self.mods & 0x20 != 0 {
                        tween(2.0, 6.0, dt, 0.0, 600.0, 0)
                    } else {
                        sc
                    }
                } else {
                    1.0
                };
                sprite(
                    cv,
                    img,
                    p.0,
                    p.1,
                    r,
                    FIELD_UNIT * sc,
                    rot,
                    (255, 255, 255),
                    a,
                    false,
                );
            } else {
                if dt > 300.0 {
                    continue;
                }
                let a = if dt < 120.0 {
                    tween(0.0, 1.0, dt, 0.0, 120.0, 0)
                } else {
                    tween(1.0, 0.0, dt, 120.0, 300.0, 0)
                };
                // the pop: 0.6 → 1.1 by 96 ms, held, 1.1 → 0.9 (120..144), 0.9 → 1 (144..168)
                let sc = if frames.len() > 1 {
                    1.0
                } else if dt < 96.0 {
                    tween(0.6, 1.1, dt, 0.0, 96.0, 0)
                } else if dt < 120.0 {
                    1.1
                } else if dt < 144.0 {
                    tween(1.1, 0.9, dt, 120.0, 144.0, 0)
                } else {
                    tween(0.9, 1.0, dt, 120.0, 168.0, 0)
                };
                let frame = if frames.len() > 1 {
                    &frames[((dt / (1000.0 / 60.0)) as usize).min(frames.len() - 1)]
                } else {
                    img
                };
                sprite(
                    cv,
                    frame,
                    p.0,
                    p.1,
                    r,
                    FIELD_UNIT * sc,
                    0.0,
                    (255, 255, 255),
                    a,
                    false,
                );
            }
        }
        if clip {
            cv.cmds.push(crate::draw::Cmd::Clip(None))
        }
        let _ = now;
    }

    /// The overlay frame for a note at `t`: two frames alternate with the beat (stable switches them from 50 combo on).
    fn taiko_overlay_frame<'a>(&self, frames: &'a [Sp], t: i32) -> Option<&'a Sp> {
        if frames.len() < 2 {
            return frames.first();
        }
        let combo = self.judged.combo_at(t).0;
        if combo < 50 {
            return frames.first();
        }
        let bl = self.taiko.as_ref().map_or(500.0, |ts| ts.beat_at(t));
        let m = if combo >= 150 { 2.0 } else { 1.0 };
        let open = (t as f64).rem_euclid(bl * 2.0 / m) >= bl / m;
        frames.get(if open { 0 } else { 1 })
    }

    /// A swell: the big circle in the middle under the lane with its shrinking ring and the hits left.
    #[allow(clippy::too_many_arguments)]
    fn draw_swell(
        &self,
        cv: &mut Canvas,
        ts: &TaikoScene,
        sp: &Sprites,
        play: &TaikoPlay,
        i: usize,
        end: i32,
        ev: &[&Event],
        tf: f64,
        r: f32,
        vw: f32,
    ) {
        let o = &ts.objs[i];
        let s = &ts.sprites;
        let cleared = ev
            .iter()
            .find(|e| e.part == Part::Circle && e.code > 0)
            .map(|e| e.t);
        let fade = |a: f32| {
            let a = a * tween(
                0.0,
                1.0,
                tf,
                (o.start - 1) as f64,
                (o.start + 200) as f64,
                0,
            );
            match cleared {
                Some(c) => a * tween(1.0, 0.0, tf, c as f64, (c + 300) as f64, 0),
                None => a * tween(1.0, 0.0, tf, o.end as f64, (o.end + 240) as f64, 0),
            }
        };
        if tf < (o.start - 1) as f64 || fade(1.0) <= 0.0 {
            return;
        }
        let centre = (320.0 * r, 264.0 * r);
        let hits: Vec<i32> = ev
            .iter()
            .filter(|e| e.part == Part::Spin)
            .map(|e| e.t)
            .collect();
        let left = o.hits - hits.len() as i32;
        let last_hit = hits.last().copied();
        // the circle pops on each hit (to 0.94 at most, back to 0.8 over 400 ms), and on clearing grows by 0.05
        let mut sc = last_hit.map_or(0.8, |h| {
            tween(
                (0.8f32 + 0.02).min(0.94),
                0.8,
                tf,
                h as f64,
                (h + 400) as f64,
                1,
            )
        });
        if let Some(c) = cleared {
            sc = tween(sc, sc + 0.05, tf, c as f64, (c + 300) as f64, 1)
        }
        if let Some(c) = &s.spinner_circle {
            blit(
                cv,
                c,
                centre.0,
                centre.1,
                r,
                0.625 * sc,
                (255, 255, 255),
                fade(1.0),
            )
        }
        if ts.mods & 8 == 0 && cleared.is_none() {
            if let Some(a) = &s.spinner_approach {
                blit(
                    cv,
                    a,
                    centre.0,
                    centre.1,
                    r,
                    0.625
                        * tween(
                            1.86 * 0.8,
                            0.1 * 0.8,
                            tf,
                            o.start as f64,
                            end.max(o.start + 1) as f64,
                            0,
                        ),
                    (255, 255, 255),
                    fade(1.0),
                )
            }
        }
        // the hits left (one more than needed), popping on each hit
        let text = (left + 1).max(0).to_string();
        let pop = last_hit.map_or(1.0, |h| {
            tween(
                1.0,
                1.6 - 0.6 * left as f32 / o.hits.max(1) as f32,
                tf,
                h as f64,
                (h + 60) as f64,
                1,
            )
        });
        let (glyphs, gw) = text_layout(
            &sp.font,
            &text,
            false,
            sp.ini.overlap("ScoreOverlap") as f32,
        );
        let k = 0.625 * pop;
        let gh = glyphs.first().map_or(0.0, |g| size(g.0).1);
        let (x0, y0) = (320.0 - gw * k / 2.0, 344.0 - gh * k / 2.0);
        for (g, gx) in glyphs {
            let (w1, h1) = size(g);
            blit(
                cv,
                g,
                (x0 + gx * k + w1 * k / 2.0) * r,
                (y0 + h1 * k / 2.0) * r,
                r,
                k,
                (255, 255, 255),
                fade(1.0),
            )
        }
        let _ = (play, vw);
    }

    /// The ruleset's pass state changes up to `t` (stable's `UpdatePassing`, called on a change only): a result other than a miss passes, a
    /// miss fails (a swell left unfinished counts as passing); the end's check takes the accuracy over 80 %. Starts passing.
    pub(crate) fn taiko_passing(&self, t: i32) -> Vec<(i32, bool)> {
        let mut out = vec![];
        let mut cur = true;
        for e in self
            .judged
            .events
            .iter()
            .take_while(|e| e.t <= t)
            .filter(|e| e.code != 0)
        {
            let pass = e.code != tj::MISS;
            if pass != cur {
                out.push((e.t, pass));
                cur = pass
            }
        }
        if let Some(c) = self.completed.filter(|&c| c <= t) {
            let pass = self.judged.accuracy_at(c) > 80.0;
            if pass != cur {
                out.push((c, pass))
            }
        }
        out
    }

    /// The taiko layers drawn before the playfield: the scrolling banner above the lane (only without a storyboard), passing or failing,
    /// and with Hidden on a wide window the black cover for the lane right of the 4:3 field.
    pub(crate) fn draw_taiko_banner(
        &self,
        cv: &mut Canvas,
        ts: &TaikoScene,
        t: i32,
        w: usize,
        h: usize,
    ) {
        let r = h as f32 / 480.0;
        let vw = w as f32 / r;
        let tf = t as f64;
        if !ts.storyboard {
            // a pass state change fades the new banner in over 200 ms over the old one, which goes then
            let changes = self.taiko_passing(t);
            let (now_pass, since) = changes.last().map_or((true, None), |&(c, p)| (p, Some(c)));
            let tex = |pass: bool| {
                if pass {
                    &ts.sprites.banner
                } else {
                    &ts.sprites.banner_fail
                }
            };
            let tiles = |cv: &mut Canvas, img: &Sp, a: f32| {
                let (iw, ih) = size(img);
                let tw = iw * 0.625 * 1.4;
                // 1400 units every 34.4 s, from the lead-in's start
                let x0 = -((t + self.lead_in) as f64 * 1400.0 / 34400.0) as f32;
                let mut x = x0.rem_euclid(tw) - tw;
                while x < vw {
                    blit(
                        cv,
                        img,
                        (x + tw / 2.0) * r,
                        ih * 0.625 * 1.4 / 2.0 * r,
                        r,
                        0.625 * 1.4,
                        (255, 255, 255),
                        a,
                    );
                    x += tw;
                }
            };
            match since {
                Some(c) if tf < (c + 200) as f64 => {
                    if let Some(old) = tex(!now_pass) {
                        tiles(cv, old, 1.0)
                    }
                    if let Some(new) = tex(now_pass) {
                        tiles(cv, new, tween(0.0, 1.0, tf, c as f64, (c + 200) as f64, 0))
                    }
                }
                _ => {
                    if let Some(img) = tex(now_pass) {
                        tiles(cv, img, 1.0)
                    }
                }
            }
        }
        if ts.mods & 8 != 0 && vw > 640.0 {
            if let Some(b) = &ts.sprites.bar_right {
                let (bw, bh) = size(b);
                let wv = (vw - 640.0) + 1.0 / r;
                let frac = (wv / (bw * 0.625)).min(1.0);
                let dw = bw * 0.625 * frac;
                cv.cmds.push(crate::draw::Cmd::Sprite {
                    img: b.img.clone(),
                    cx: (640.0 + dw / 2.0) * r,
                    cy: (135.0 + bh * 0.625 / 2.0) * r,
                    w: dw * r,
                    h: bh * 0.625 * r,
                    ang: 0.0,
                    uv: [0.0, 0.0, frac, 1.0],
                    tint: [0.0; 3],
                    alpha: 1.0,
                    additive: false,
                });
            }
        }
    }

    /// The taiko HUD pieces: notes flying from the hit position to the health bar, the mascot, the title bar under the lane.
    pub(crate) fn draw_taiko_hud(
        &self,
        cv: &mut Canvas,
        ts: &TaikoScene,
        sp: &Sprites,
        t: i32,
        w: usize,
        h: usize,
        layer_a: f32,
        bar_x: f32,
    ) {
        let Some(play) = self.judged.taiko.clone() else {
            return;
        };
        let r = h as f32 / 480.0;
        let tf = t as f64;
        let s = &ts.sprites;
        // flying notes: per 60 Hz frame (game clock) x eases 6.5 % toward the bar's end, the scale shrinks 3.5 %, y rises (169 − 7k) / 11.5;
        // fading out over 300 ms from the 15th frame, gone after the 29th. osmium extra: drawn between the frames too (stable steps them)
        let rate = osm_beatmap::score::to_rate(1.0, self.mods);
        let now = self.clock.as_ref().map_or(tf / rate, |c| c.1);
        let game = |st: i32| {
            self.clock
                .as_ref()
                .map_or(st as f64 / rate, |c| c.0.game_at(st))
        };
        for d in play
            .drums
            .iter()
            .filter(|d| d.fly && d.t <= t && tf - (d.t as f64) < 600.0 * rate)
        {
            let Some(i) = d.obj else { continue };
            let o = &ts.objs[i];
            let el = now - game(d.t);
            let nf = (el / (1000.0 / 60.0)) as f32;
            if nf >= 29.0 {
                continue;
            }
            let n = if crate::extras::enabled() {
                nf
            } else {
                nf.floor()
            };
            let target = bar_x / r + 2.0;
            let x = target + (HIT_X - target) * 0.935f32.powf(n);
            // Σ_{k<n} (169 − 7k) / 11.5
            let y = HIT_Y + FIELD_Y - (169.0 * n - 3.5 * n * (n - 1.0)) / 11.5;
            let scale = if o.big { 1.0 } else { 0.65 } * 0.965f32.powf(n);
            let a = tween(
                1.0,
                0.0,
                el,
                15.0 * 1000.0 / 60.0,
                15.0 * 1000.0 / 60.0 + 300.0,
                0,
            ) * layer_a;
            let colour = if o.kind == TaikoKind::Roll {
                ROLL
            } else if o.don {
                DON
            } else {
                KAT
            };
            let (body, over) = if o.big {
                (&s.big, s.big_overlay.first())
            } else {
                (&s.circle, s.overlay.first())
            };
            if let Some(b) = body {
                sprite(
                    cv,
                    b,
                    x * r,
                    y * r,
                    r,
                    FIELD_UNIT * scale,
                    0.0,
                    colour,
                    a,
                    false,
                )
            }
            if let Some(ov) = over {
                sprite(
                    cv,
                    ov,
                    x * r,
                    y * r,
                    r,
                    FIELD_UNIT * scale,
                    0.0,
                    (255, 255, 255),
                    a,
                    false,
                )
            }
        }
        // a text (`px` tall; bold, or the skin's taiko font) with its right edge / left edge at `x` px, vertically centred / top at `y` px
        // (`title`: the title strip's face, the skin's taiko.ttf or the stand-in for the system default; else Aller Bold)
        let text = |cv: &mut Canvas,
                    s: &str,
                    px: f32,
                    x: f32,
                    y: f32,
                    right: bool,
                    a: f32,
                    title: bool| {
            let Some(font) = (if title {
                ts.sprites.title_font.as_ref().or(Some(title_fallback()))
            } else {
                None
            })
            .or(sp.label_font[2].as_ref()) else {
                return;
            };
            let img = ts
                .texts
                .lock()
                .unwrap()
                .entry((format!("{}{s}", title as u8), px.to_bits()))
                .or_insert_with(|| crate::select::text_image(font, s, px).map(Arc::new))
                .clone();
            let Some(img) = img else { return };
            let (iw, ih) = (img.w as f32, img.h as f32);
            let (cx, cy) = if right {
                (x - iw / 2.0, y)
            } else {
                (x + iw / 2.0, y + ih / 2.0)
            };
            if a > 0.0 {
                cv.cmds.push(crate::draw::Cmd::Sprite {
                    img,
                    cx: cx.round(),
                    cy: cy.round(),
                    w: iw,
                    h: ih,
                    ang: 0.0,
                    uv: [0.0, 0.0, 1.0, 1.0],
                    tint: [1.0; 3],
                    alpha: a,
                    additive: false,
                })
            }
        };
        // game ms since the Player finished loading (its sprites are made then; without a game clock, from the lead-in)
        let from_load = match (&self.clock, self.mod_icons_at) {
            (Some((_, now)), Some(at)) => now - at,
            _ => (t + self.lead_in) as f64,
        };
        // the title strip under the lane: black at 90 %, the title sliding in from the right edge to 5 units in. Its face is the skin's
        // `taiko.ttf` (at a fixed 19 pt, regular), else bold 19 in a family the system lacks, which Windows swaps for Microsoft Sans Serif:
        // Liberation Sans Bold stands in for that here (Microsoft's font can't be shipped)
        if !ts.cinema {
            rect(cv, 0.0, 253.0 * r, w as f32, 36.0 * r, 0.9 * layer_a);
            let x = tween(-20.0, 5.0, from_load, 0.0, 500.0, 1);
            let skin_font = ts.sprites.title_font.is_some();
            let px = if skin_font {
                19.0 * 96.0 / 72.0
            } else {
                19.0 * h as f32 / 576.0
            };
            text(
                cv,
                &ts.title,
                px,
                w as f32 - x * r,
                271.0 * r,
                true,
                tween(0.0, 1.0, from_load, 0.0, 200.0, 0) * layer_a,
                true,
            );
        }
        // the drum keys' names (bold 18), fading out over the first 5 s
        let ka = tween(1.0, 0.0, from_load, 0.0, 5000.0, 0) * layer_a;
        if ka > 0.0 {
            let n = if s.new_bar { 5.0 } else { 0.0 };
            for (k, (x, y)) in [(25.0, 185.0), (64.0, 185.0), (8.0, 158.0), (75.0, 158.0)]
                .into_iter()
                .enumerate()
            {
                text(
                    cv,
                    &ts.key_names[k],
                    18.0 * h as f32 / 576.0,
                    (x + n) * r,
                    y * r,
                    false,
                    ka,
                    false,
                );
            }
        }
        // the mascot above the drum: its idle / kiai / fail loop one frame per beat, the clear animation once
        let state = self.mascot_state(ts, t);
        let frames = &s.mascot[state.0];
        if !frames.is_empty() {
            let f = &frames[state.1 % frames.len()];
            let (fw, fh) = size(f);
            let k = 0.625 * 0.6;
            blit(
                cv,
                f,
                fw * k / 2.0 * r,
                (160.0 - fh * k / 2.0) * r,
                r,
                k,
                (255, 255, 255),
                layer_a,
            );
        }
        let _ = (w, play.preempt);
    }

    /// The mascot's (animation: idle / kiai / fail / clear, frame) at `t`, replaying stable's state changes: the pass state (fail after a
    /// miss, back to idle or kiai), kiai starting / ending, and the clear animation played once (a cleared swell, a combo burst, the end),
    /// during which the others only set what it returns to. A new animation restarts; the loops advance a frame per beat (the frame time
    /// follows the beat length, keeping the position), the clear one 100 ms a frame through its 15-step sequence.
    fn mascot_state(&self, ts: &TaikoScene, t: i32) -> (usize, usize) {
        const CLEAR: [usize; 15] = [0, 1, 2, 3, 4, 5, 6, 5, 6, 5, 4, 3, 2, 1, 0];
        let (idle_a, kiai_a, fail_a, clear_a) = (0usize, 1usize, 2usize, 3usize);
        let mut calls: Vec<(i32, usize, bool)> = vec![];
        for (c, pass) in self.taiko_passing(t) {
            calls.push((
                c,
                if !pass {
                    fail_a
                } else if self.kiai_at(c) {
                    kiai_a
                } else {
                    idle_a
                },
                false,
            ))
        }
        for k in &self.kiai {
            if k.0 <= t {
                calls.push((k.0, kiai_a, false))
            }
            if k.1 <= t {
                calls.push((k.1, idle_a, false))
            }
        }
        for e in self.judged.events.iter().take_while(|e| e.t <= t) {
            if e.code == tj::SWELL_CLEAR {
                calls.push((e.t, clear_a, true))
            }
        }
        for &(b, _) in self.combo_bursts().iter().filter(|b| b.0 <= t) {
            calls.push((b, clear_a, true))
        }
        if let Some(c) = self.completed.filter(|&c| c <= t) {
            calls.push((c, clear_a, true))
        }
        calls.sort_by_key(|c| c.0);
        let (mut idle, mut anim, mut once, mut start) =
            (idle_a, idle_a, false, -(self.lead_in as f64));
        let finish = |anim: &mut usize, once: &mut bool, start: &mut f64, idle: usize, at: f64| {
            if *once && at >= *start + 1500.0 {
                *once = false;
                *anim = idle;
                *start += 1500.0
            }
        };
        for (ct, st, o) in calls {
            finish(&mut anim, &mut once, &mut start, idle, ct as f64);
            if !o {
                idle = st
            }
            if !once {
                if anim != st {
                    anim = st;
                    start = ct as f64
                }
                once = o;
            }
        }
        finish(&mut anim, &mut once, &mut start, idle, t as f64);
        if once {
            return (
                clear_a,
                CLEAR[(((t as f64 - start) / 100.0).max(0.0) as usize).min(14)],
            );
        }
        (anim, ts.beats_between(start, t as f64).max(0.0) as usize)
    }

    /// Taiko's score display additions: each scoring update that raised the score pops its gain in red under the score (the score font,
    /// 0.96 × 0.8, right edge 10 units from the window's), sliding in 10 units from a random side over 100 ms, then up 30 and out over
    /// [300, 420] (game ms).
    pub(crate) fn draw_taiko_popups(
        &self,
        cv: &mut Canvas,
        sp: &Sprites,
        t: i32,
        ratio: f32,
        layer_a: f32,
        score_h: f32,
    ) {
        let rate = osm_beatmap::score::to_rate(1.0, self.mods);
        let game = |st: i32| self.clock.as_ref().map(|c| c.0.game_at(st));
        let now = self.clock.as_ref().map_or(t as f64 / rate, |c| c.1);
        let ev = &self.judged.events;
        let upto = ev.partition_point(|e| e.t <= t);
        // the newest gains only: a popup lives 420 ms
        let from = ev[..upto].partition_point(|e| (e.t as f64) < t as f64 - 600.0 * rate);
        let w = cv.w as f32;
        let mut k = from;
        while k < upto {
            let u = ev[k].update;
            let mut j = k;
            while j + 1 < upto && ev[j + 1].update == u {
                j += 1
            }
            let before = if k == 0 { 0 } else { ev[k - 1].score };
            let gain = ev[j].score - before;
            let at = ev[j].t;
            k = j + 1;
            if gain <= 0 {
                continue;
            }
            let dt = (now - game(at).unwrap_or(at as f64 / rate)) as f32;
            if !(0.0..=420.0).contains(&dt) {
                continue;
            }
            let side = if self
                .draws
                .get(Fx::TaikoPopup, (at as u32 as u64) << 32 | u as u64, |r| {
                    vec![r.next_double() as f32]
                })[0]
                < 0.5
            {
                10.0
            } else {
                -10.0
            };
            let ease_in = |x: f32| x * x;
            let dx = if dt < 100.0 {
                side * (1.0 - crate::skinned::ease_out(dt / 100.0))
            } else {
                0.0
            };
            let dy = if dt < 300.0 {
                0.0
            } else {
                -30.0 * ease_in(((dt - 300.0) / 120.0).min(1.0))
            };
            let a = (dt / 60.0).min(1.0)
                * if dt < 300.0 {
                    1.0
                } else {
                    1.0 - ease_in(((dt - 300.0) / 120.0).min(1.0))
                };
            let (glyphs, gw) = text_layout(
                &sp.font,
                &gain.to_string(),
                false,
                sp.ini.overlap("ScoreOverlap") as f32,
            );
            let k2 = 0.625 * 0.96 * 0.8;
            let right = w - (10.0 + dx) * ratio;
            let top = (score_h + dy) * ratio;
            for (g, gx) in glyphs {
                let (gw1, gh1) = size(g);
                sprite(
                    cv,
                    g,
                    right - (gw - gx - gw1 / 2.0) * k2 * ratio,
                    top + gh1 * k2 * ratio / 2.0,
                    ratio,
                    k2,
                    0.0,
                    (255, 0, 0),
                    a * layer_a,
                    false,
                );
            }
        }
    }

    /// Makes this a taiko play's scene (or not): no warning arrows, countdown or spinner covers.
    pub fn set_taiko(&mut self, t: Option<TaikoScene>) {
        if t.is_some() {
            self.spinner_spans.clear();
            self.warnings.clear();
            self.countdown = None
        }
        self.taiko = t;
        self.ev = self.event_cache();
    }
    pub fn taiko(&self) -> Option<&TaikoScene> {
        self.taiko.as_ref()
    }
}

fn blit_additive(cv: &mut Canvas, s: &Sp, x: f32, y: f32, r: f32, mult: f32, tint: Rgb, a: f32) {
    sprite(cv, s, x, y, r, mult, 0.0, tint, a, true)
}

/// The title strip's face without a skin font: Liberation Sans Bold (SIL OFL 1.1, `assets/fonts/LiberationSans-LICENSE.txt`), the free
/// lookalike of Microsoft Sans Serif Bold that Windows uses there.
fn title_fallback() -> &'static fontdue::Font {
    static FONT: std::sync::OnceLock<fontdue::Font> = std::sync::OnceLock::new();
    FONT.get_or_init(|| {
        fontdue::Font::from_bytes(
            &include_bytes!("../assets/fonts/LiberationSans-Bold.ttf")[..],
            fontdue::FontSettings::default(),
        )
        .expect("bundled font")
    })
}

/// A flat black rectangle (screen px).
pub(crate) fn rect(cv: &mut Canvas, x: f32, y: f32, w: f32, h: f32, alpha: f32) {
    cv.cmds.push(crate::draw::Cmd::Tris {
        pts: vec![
            (x, y),
            (x + w, y),
            (x, y + h),
            (x + w, y),
            (x + w, y + h),
            (x, y + h),
        ],
        rgb: [0.0; 3],
        alpha,
        additive: false,
    });
}

/// When tick `k` of a drumroll was taken: the hits take, in order, the first untaken tick within half a spacing of their time.
fn tick_consumed(o: &TaikoObject, k: usize, hits: &[i32]) -> Option<i32> {
    let mut taken = vec![false; o.ticks.len()];
    for &h in hits {
        if let Some(j) = o
            .ticks
            .iter()
            .zip(&taken)
            .position(|(&p, &c)| (((p - h).abs()) as f64) < o.tick_spacing / 2.0 && !c)
        {
            taken[j] = true;
            if j == k {
                return Some(h);
            }
        }
    }
    None
}

/// A drumroll's colour at song time `t`: yellow, reddening while hit fast (stable's smoothing on its 60 Hz game-clock frames: +2 per hit,
/// −0.2 per frame; `rate`: song ms per game ms). osmium extra: blended between the frames (stable steps it).
fn roll_colour(o: &TaikoObject, ev: &[&Event], t: f64, rate: f64) -> Rgb {
    let hits: Vec<i32> = ev
        .iter()
        .filter(|e| e.part == Part::Tick)
        .map(|e| e.t)
        .collect();
    if hits.is_empty() || t < o.start as f64 {
        return ROLL;
    }
    let frame = 1000.0 / 60.0 * rate;
    let (mut prev, mut smooth, mut last) = (0f32, 0f32, 0f32);
    let mut k = 0;
    let mut ft = hits[0] as f64;
    while ft <= t + frame {
        last = smooth;
        while k < hits.len() && (hits[k] as f64) <= ft {
            prev += 2.0;
            k += 1
        }
        if smooth < prev {
            smooth += 0.4
        } else {
            smooth = prev
        }
        prev = (prev - 0.2).max(0.0);
        ft += frame;
    }
    // (the loop ran one frame past `t`: `last` is the value at `t`, `smooth` the next frame's)
    let into = ((t - (ft - 2.0 * frame)) / frame).clamp(0.0, 1.0) as f32;
    let v = if crate::extras::enabled() {
        last + (smooth - last) * into
    } else {
        last
    };
    let k = (1.0 - v / 10.0).max(0.0);
    (252, (184.0 * k) as u8, (6.0 * k) as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn judgement_names() {
        assert_eq!(judgement_name(tj::GREAT | tj::BIG), Some("hit300k"));
        assert_eq!(judgement_name(tj::GOOD | tj::FIRST_HIT), Some("hit100"));
        assert_eq!(judgement_name(tj::MISS), Some("hit0"));
        assert_eq!(judgement_name(tj::SWELL_MISS), None);
        assert_eq!(judgement_name(tj::SWELL_CLEAR), None);
    }
}
