//! osu!catch's playfield, ported from stable's catch ruleset and fruit objects: fruits, droplets and bananas falling from above the
//! playfield to the plate's height (and 20 % further), the catcher (idle / kiai / fail animations, facing its last move, its hyperdash
//! tint), caught fruit piling on the plate until a combo ends (thrown up on a catch, dropped on a miss), droplets bouncing off at
//! once, the catch explosions, dash afterimages and hyperdash glows, and the combo number following the catcher. Positions are
//! stable's playfield units (512 × 384) unless noted; per-frame effects run on the game clock like stable's sprites.
use crate::draw::{Canvas, Cmd};
use crate::skinned::{drawn_texels, text_layout, Sp, Sprites};
use osm_assets::SkinLookup;
use osm_beatmap::catch::{
    judge::{Catch, CatchPlay},
    CatchKind, CatchObject,
};
use std::sync::{Arc, Mutex};

type Rgb = (u8, u8, u8);

/// The catch textures: per fruit (and droplet / banana) its image and overlay, the catcher's animations, the built-in explosions.
pub struct CatchSprites {
    fruits: [(Option<Sp>, Option<Sp>); 4],
    drop: (Option<Sp>, Option<Sp>),
    bananas: (Option<Sp>, Option<Sp>),
    idle: Vec<Sp>,
    fail: Vec<Sp>,
    kiai: Vec<Sp>,
    explosion1: Option<Sp>,
    explosion2: Option<Sp>,
    /// `comboburst-fruits` frames (skins from 2.3), else `comboburst`
    pub(crate) bursts: Vec<Sp>,
    /// [CatchTheBeat] HyperDash, HyperDashAfterImage, HyperDashFruit (the latter two default to the first)
    hyper: Rgb,
    hyper_after: Rgb,
    hyper_fruit: Rgb,
    /// ms per catcher frame: skin.ini AnimationFramerate, else one second over the idle frames
    frame_ms: f64,
}

fn rgb_of(v: &str) -> Option<Rgb> {
    let p: Vec<i32> = v
        .split(',')
        .map(|s| s.trim().parse().ok())
        .collect::<Option<_>>()?;
    (p.len() >= 3).then(|| (p[0] as u8, p[1] as u8, p[2] as u8))
}

impl CatchSprites {
    pub fn load(skin: &SkinLookup, ini: &osm_assets::skin::SkinIni) -> Self {
        let sp = |f: osm_assets::Found| Sp {
            img: Arc::new(f.img),
            scale: f.scale,
        };
        let get = |n: &str| skin.find(n).map(sp);
        let pair = |n: &str| {
            (
                get(&format!("fruit-{n}")),
                get(&format!("fruit-{n}-overlay")),
            )
        };
        let frames = |n: &str| -> Vec<Sp> { skin.frames(n, true).into_iter().map(sp).collect() };
        let builtin = |n: &str| skin.find_in(n, osm_assets::Source::Builtin).map(sp);
        // skins before 2.3 may have the old catcher (one animation for every state)
        let ryuuta = if ini.version < 2.3 {
            frames("fruit-ryuuta")
        } else {
            vec![]
        };
        let (idle, fail, kiai) = if ryuuta.is_empty() {
            (
                frames("fruit-catcher-idle"),
                frames("fruit-catcher-fail"),
                frames("fruit-catcher-kiai"),
            )
        } else {
            (ryuuta.clone(), ryuuta.clone(), ryuuta)
        };
        let hyper = ini
            .get("CatchTheBeat", "HyperDash")
            .and_then(rgb_of)
            .unwrap_or((255, 0, 0));
        let fps = ini
            .get("General", "AnimationFramerate")
            .and_then(|v| v.trim().parse::<i32>().ok())
            .filter(|&f| f > 0);
        let bursts = Some(frames("comboburst-fruits"))
            .filter(|b| ini.version >= 2.3 && !b.is_empty())
            .unwrap_or_else(|| frames("comboburst"));
        Self {
            fruits: [pair("pear"), pair("grapes"), pair("apple"), pair("orange")],
            drop: pair("drop"),
            bananas: pair("bananas"),
            frame_ms: 1000.0 / fps.map_or(idle.len().max(1) as f64, |f| f as f64),
            idle,
            fail,
            kiai,
            explosion1: builtin("scoreboard-explosion-1"),
            explosion2: builtin("scoreboard-explosion-2"),
            bursts,
            hyper,
            hyper_after: ini
                .get("CatchTheBeat", "HyperDashAfterImage")
                .and_then(rgb_of)
                .unwrap_or(hyper),
            hyper_fruit: ini
                .get("CatchTheBeat", "HyperDashFruit")
                .and_then(rgb_of)
                .unwrap_or(hyper),
        }
    }

    fn of(&self, o: &CatchObject) -> &(Option<Sp>, Option<Sp>) {
        match o.kind {
            CatchKind::Fruit => &self.fruits[o.fruit as usize % 4],
            CatchKind::Banana => &self.bananas,
            _ => &self.drop,
        }
    }
}

/// A sprite whose origin (1x texels from its top-left) sits at `pos` (screen px), `k` screen px per 1x texel on each axis, turned `ang`
/// (radians, clockwise) about the origin; `flip` mirrors it (the origin too).
#[allow(clippy::too_many_arguments)]
fn put(
    cv: &mut Canvas,
    s: &Sp,
    pos: (f32, f32),
    origin: (f32, f32),
    k: (f32, f32),
    ang: f32,
    flip: bool,
    tint: Rgb,
    alpha: f32,
    additive: bool,
) {
    if alpha <= 0.0 {
        return;
    }
    let (tw, th) = drawn_texels(s);
    let (w1, h1) = (tw as f32 / s.scale as f32, th as f32 / s.scale as f32);
    let ox = if flip { w1 - origin.0 } else { origin.0 };
    let (dx, dy) = ((w1 / 2.0 - ox) * k.0, (h1 / 2.0 - origin.1) * k.1);
    let (sn, cs) = ang.sin_cos();
    let uv = [
        0.0,
        0.0,
        tw as f32 / s.img.w as f32,
        th as f32 / s.img.h as f32,
    ];
    cv.cmds.push(Cmd::Sprite {
        img: s.img.clone(),
        cx: pos.0 + dx * cs - dy * sn,
        cy: pos.1 + dx * sn + dy * cs,
        w: w1 * k.0.abs(),
        h: h1 * k.1.abs(),
        ang,
        uv: if flip {
            [uv[2], uv[1], uv[0], uv[3]]
        } else {
            uv
        },
        tint: [tint.0, tint.1, tint.2].map(|v| v as f32 / 255.0),
        alpha: alpha.min(1.0),
        additive,
    });
}

fn size(s: &Sp) -> (f32, f32) {
    let (tw, th) = drawn_texels(s);
    ((tw / s.scale) as f32, (th / s.scale) as f32)
}

/// stable's tween with an easing (osu! easing numbers), `t` clamped to the span.
fn tween(a: f32, b: f32, t: f64, t0: f64, t1: f64, easing: i32) -> f32 {
    if t <= t0 {
        return a;
    }
    if t >= t1 {
        return b;
    }
    osm_beatmap::storyboard::ease(easing, t - t0, a as f64, (b - a) as f64, t1 - t0) as f32
}

/// A fruit thrown off the plate (or a droplet bouncing off): stable's physics, gravity 8 px/s per 60 Hz frame, fading out in song time.
#[derive(Clone)]
struct Loose {
    obj: usize,
    pos: (f32, f32),
    vel: (f32, f32),
    fade: (i32, i32, f32),
    scale: f32,
}

#[derive(Clone, Copy)]
enum Burst {
    Small,
    Big,
    Throw,
}

/// A catch explosion: follows the catcher at `dx`, from game time `at`; `length`: a big one's stretch (by the combo).
#[derive(Clone, Copy)]
struct Explosion {
    kind: Burst,
    at: f64,
    dx: f32,
    colour: Rgb,
    length: f32,
}

/// A catcher copy fading out where it was (a dash afterimage, or a red hyperdash glow).
#[derive(Clone, Copy)]
struct Ghost {
    at: f64,
    pos: (f32, f32),
    frame: usize,
    set: u8,
    flip: bool,
    colour: Rgb,
    fade: f64,
    glow: bool,
}

/// The combo number's sprites (main and additive copy) as stable's combo counter animates them.
#[derive(Clone, Default)]
struct ComboFx {
    display: i32,
    text: String,
    text2: String,
    /// main: alpha (from, to, t0, t1), scale (from, to, t0, t1, easing) tweens and their kept values
    alpha: Vec<(f32, f32, f64, f64)>,
    scale: Vec<(f32, f32, f64, f64, i32)>,
    alpha_v: f32,
    scale_v: f32,
    /// the additive copy: scale and fade over one span, and its flash colour (colour, from, to; from a frame back, as stable's flashes)
    a2: Option<(f64, f64)>,
    flash: Option<(Rgb, f64, f64)>,
    last_sixty: Option<f64>,
}

#[derive(Default)]
struct Fx {
    seen: usize,
    glows_seen: usize,
    last: Option<f64>,
    plate: Vec<usize>,
    offsets: Vec<Option<(f32, f32)>>,
    loose: Vec<Loose>,
    /// missed objects: from when they turn (song time)
    missed: Vec<Option<i32>>,
    caught: Vec<bool>,
    /// caught objects' sprite and hyperdash-glow scales: their scale transforms drop at the catch and the size they had then halves
    /// (a banana's 0.6, the glow wherever its 1.2 -> 1.3 pulse was)
    held: Vec<(f32, f32)>,
    explosions: Vec<Explosion>,
    ghosts: Vec<Ghost>,
    last_trail: Option<f64>,
    last_trail_x: f32,
    /// the catcher's tint fade (from, to, game time)
    tint: (Rgb, Rgb, f64),
    hyper: bool,
    /// the catcher's animation: its frame set and when it started (game time; None: restarts at the next frame)
    anim: (u8, Option<f64>),
    combo: ComboFx,
    /// failing: per object that came into the manager's range during the fail animation, the tick before its first one and the y its
    /// fall stopped at; the last (fail ticks, song time) seen
    joined: std::collections::HashMap<usize, (f32, f32)>,
    fail_last: Option<(f32, i32)>,
}

/// A catch play's playfield: its sprites, colours and the per-frame effects.
pub struct CatchScene {
    pub sprites: CatchSprites,
    objs: Arc<Vec<CatchObject>>,
    /// per object: its tint, and its random starting rotation (stable's RNG), a banana's spin (from, to)
    tints: Vec<Rgb>,
    rot: Vec<f32>,
    spin: Vec<(f32, f32)>,
    cs_scale: f64,
    hidden: bool,
    cinema: bool,
    /// what the objects were made with (`reloaded` remakes them): mods, the catcher's width, the combo colours
    mods: i32,
    width: f32,
    colours: Vec<Rgb>,
    fx: Mutex<Fx>,
}

impl CatchScene {
    /// `colours`: the play's combo colours (the beatmap's or the skin's).
    pub fn new(
        objs: &[CatchObject],
        sprites: CatchSprites,
        colours: &[Rgb],
        cs_scale: f64,
        mods: i32,
        width: f32,
    ) -> Self {
        let mut rng = osm_beatmap::random::shared();
        let mut tints = vec![];
        let (mut rot, mut spin) = (vec![], vec![]);
        for o in objs {
            rot.push(rng.next_single(-0.2, 0.2));
            if o.kind == CatchKind::Banana {
                spin.push((rng.next_single(-1.0, 1.0), rng.next_single(-1.0, 1.0)));
                // the loader gives objects their colours only when the play has combo colours: else a banana stays white (no draw)
                tints.push(if colours.is_empty() {
                    (255, 255, 255)
                } else {
                    match rng.next_range(0, 3) {
                        1 => (255, 192, 0),
                        2 => (214, 221, 28),
                        _ => (255, 240, 0),
                    }
                });
            } else {
                spin.push((0.0, 0.0));
                tints.push(if colours.is_empty() {
                    (255, 255, 255)
                } else {
                    colours[o.colour % colours.len()]
                });
            }
        }
        let n = objs.len();
        Self {
            sprites,
            objs: Arc::new(objs.to_vec()),
            tints,
            rot,
            spin,
            cs_scale,
            hidden: mods & 8 != 0,
            cinema: mods & crate::modselect::CINEMA != 0,
            mods,
            width,
            colours: colours.to_vec(),
            fx: Mutex::new(Fx {
                offsets: vec![None; n],
                missed: vec![None; n],
                caught: vec![false; n],
                held: vec![(0.5, 0.5); n],
                tint: ((255, 255, 255), (255, 255, 255), 0.0),
                combo: ComboFx {
                    scale_v: 1.0,
                    ..Default::default()
                },
                ..Default::default()
            }),
        }
    }

    /// The scene for the map as the loader changed it (spinners ending with the track: the banana showers shrink).
    pub fn reloaded(self, bm: &osm_beatmap::Beatmap) -> Self {
        let objs = osm_beatmap::catch::objects(bm, self.mods, self.width, self.colours.len())
            .unwrap_or_default();
        let colours = self.colours.clone();
        Self::new(
            &objs,
            self.sprites,
            &colours,
            self.cs_scale,
            self.mods,
            self.width,
        )
    }

    /// Screen px per 1x texel of a playfield sprite (stable's sprite ratio: the circle size's display size over 128).
    fn unit(&self, ratio: f32) -> f32 {
        ((512.0 * ratio / 8.0) as f64 * (1.0 - 0.699999988079071 * self.cs_scale)) as f32 / 128.0
    }

    fn set(&self, k: u8) -> &[Sp] {
        match k {
            1 => &self.sprites.fail,
            2 => &self.sprites.kiai,
            _ => &self.sprites.idle,
        }
    }

    /// The catcher's frame set `k` as drawn (a missing set shows the idle one) and its frame at game time `now`.
    fn catcher_frame(&self, fx: &Fx, now: f64) -> (u8, usize) {
        let (set, frames) = if self.set(fx.anim.0).is_empty() {
            (0, self.set(0))
        } else {
            (fx.anim.0, self.set(fx.anim.0))
        };
        let start = fx.anim.1.unwrap_or(now);
        (
            set,
            if frames.is_empty() {
                0
            } else {
                ((now - start) / self.sprites.frame_ms).max(0.0) as usize % frames.len()
            },
        )
    }

    /// Swap the catcher's frame set: a different set (not just the same frames, as with the old one-animation catcher) restarts the animation.
    fn swap_set(&self, fx: &mut Fx, k: u8) {
        let ptr = |k: u8| {
            let s = if self.set(k).is_empty() {
                self.set(0)
            } else {
                self.set(k)
            };
            s.first().map(|f| Arc::as_ptr(&f.img))
        };
        if ptr(fx.anim.0) != ptr(k) {
            fx.anim.1 = None
        }
        fx.anim.0 = k;
    }

    /// The game-clock effects up to `now` (game ms) at song time `t`: new catches (plate, explosions), glows, dash afterimages, physics,
    /// the catcher's tint and the combo counter.
    fn advance(&self, play: &CatchPlay, t: i32, now: f64, combo: i32, kiai: bool, failed: bool) {
        let mut fx = self.fx.lock().unwrap();
        let elapsed = fx.last.map_or(0.0, |l| (now - l).max(0.0));
        fx.last = Some(now);
        let half = play.catcher_width / 2.0;
        let margin = play.catcher_width * 0.1;
        let cx = play.catcher.x;
        // (the sprite's texture is the one its last update picked: these effects take the frame before this update's set changes)
        let (set, frame) = self.catcher_frame(&fx, now);
        let frames = self.set(set);
        // catches, in order; each one sets the catcher's frames (a catch: kiai for a banana or in kiai, else idle; a miss: fail, not for a
        // banana), and the frame's end puts any but the fail set back to kiai / idle
        let stand = if kiai { 2 } else { 0 };
        let new: Vec<Catch> = play.catches[fx.seen.min(play.catches.len())..].to_vec();
        fx.seen = play.catches.len();
        for c in new {
            let o = &self.objs[c.obj];
            if !c.caught {
                if o.kind != CatchKind::Banana {
                    self.swap_set(&mut fx, 1)
                }
                fx.missed[c.obj] = Some(c.t);
                if c.throw {
                    self.throw(&mut fx, play, c, now, t)
                }
                continue;
            }
            fx.caught[c.obj] = true;
            let base = match o.kind {
                CatchKind::Droplet => 0.8,
                CatchKind::TinyDroplet => 0.4,
                CatchKind::Banana => 0.6,
                CatchKind::Fruit => 1.0,
            };
            let glow = match o.kind {
                CatchKind::Droplet => 0.8,
                CatchKind::TinyDroplet => 0.4,
                _ => 1.0,
            } * (1.2
                + 0.1 * loop_at(c.t as f64, (o.start - play.preempt) as f64, 500.0));
            fx.held[c.obj] = (base * 0.5, glow * 0.5);
            self.swap_set(
                &mut fx,
                if o.kind == CatchKind::Banana {
                    2
                } else {
                    stand
                },
            );
            let colour = self.tints[c.obj];
            if c.obj < self.objs.len() {
                fx.combo.flash = Some((colour, now - elapsed, now + 300.0))
            }
            let mut off = (o.x - c.catcher_x, -5.0f32);
            {
                let mut rng = osm_beatmap::random::shared();
                while fx.plate.iter().any(|&p| {
                    fx.offsets[p]
                        .is_some_and(|q| (q.0 - off.0).powi(2) + (q.1 - off.1).powi(2) < 100.0)
                }) {
                    off.0 += rng.next_range(-5, 5) as f32;
                    off.1 -= rng.next_range(0, 5) as f32;
                }
            }
            fx.offsets[c.obj] = Some(off);
            let ex = off.0.clamp(-half + margin * 3.0, half - margin * 3.0);
            let base = fx.held[c.obj].0;
            match o.kind {
                CatchKind::Droplet | CatchKind::TinyDroplet => {
                    if o.kind == CatchKind::Droplet {
                        self.explode(&mut fx, o, colour, ex, now, combo)
                    }
                    fx.loose.push(Loose {
                        obj: c.obj,
                        pos: (o.x, fall_y(o, c.t, play.preempt)),
                        vel: (off.0 * 4.0, -120.0),
                        fade: (c.t, c.t + 2000, 1.0),
                        scale: base,
                    });
                }
                _ => {
                    self.explode(&mut fx, o, colour, ex, now, combo);
                    fx.plate.push(c.obj)
                }
            }
            if c.throw {
                self.throw(&mut fx, play, c, now, t)
            }
        }
        // hyperdash glows
        let glows: Vec<(i32, f32, bool)> =
            play.glows[fx.glows_seen.min(play.glows.len())..].to_vec();
        fx.glows_seen = play.glows.len();
        for (_, x, flip) in glows {
            let dh = frames.get(frame).map_or(0.0, |f| size(f).1.trunc());
            fx.ghosts.push(Ghost {
                at: now,
                pos: (x, osm_beatmap::catch::PLATE_Y + dh * 0.18),
                frame,
                set,
                flip,
                colour: self.sprites.hyper_after,
                fade: 1200.0,
                glow: true,
            });
        }
        if fx.anim.0 != 1 && !failed {
            self.swap_set(&mut fx, stand)
        }
        // the catcher's tint follows its hyperdash state (100 ms fades, starting a frame back as stable's colour fades do)
        if fx.hyper != play.catcher.hyper && !self.cinema {
            fx.hyper = play.catcher.hyper;
            let cur = self.tint_at(&fx, now);
            fx.tint = (
                cur,
                if fx.hyper {
                    self.sprites.hyper
                } else {
                    (255, 255, 255)
                },
                now - elapsed,
            );
            // (stable also fades the map's background event sprite to (100, 100, 100), but that sprite is hidden after load: the shown
            // background is the background manager's, so nothing darkens)
        }
        // a restarted animation counts from its sprite's first transform (a running colour fade), else from now
        if fx.anim.1.is_none() {
            fx.anim.1 = Some(if now < fx.tint.2 + 100.0 {
                fx.tint.2
            } else {
                now
            })
        }
        // dash afterimages, one per 16 ms of game time
        if play.catcher.dashing && !failed && fx.last_trail.is_none_or(|l| now - l > 16.0) {
            let fade = if cx != fx.last_trail_x { 250.0 } else { 100.0 };
            let colour = self.tint_at(&fx, now);
            fx.ghosts.push(Ghost {
                at: now,
                pos: (cx, osm_beatmap::catch::PLATE_Y),
                frame,
                set,
                flip: play.catcher.flip,
                colour,
                fade,
                glow: false,
            });
            (fx.last_trail, fx.last_trail_x) = (Some(now), cx);
        }
        fx.ghosts.retain(|g| now - g.at < g.fade);
        fx.explosions.retain(|e| {
            now - e.at
                < match e.kind {
                    Burst::Big => 300.0,
                    Burst::Small => 700.0,
                    Burst::Throw => 800.0,
                }
        });
        // physics: 8 px/s more fall speed per 60 Hz frame, moved by the frame's real time (frozen while the song is paused)
        let k = (elapsed / (1000.0 / 60.0)) as f32;
        for l in &mut fx.loose {
            l.vel.1 += 8.0 * k;
            l.pos.0 += l.vel.0 * (elapsed / 1000.0) as f32;
            l.pos.1 += l.vel.1 * (elapsed / 1000.0) as f32;
        }
        fx.loose.retain(|l| t < l.fade.1 && l.pos.1 <= 550.0);
        if !failed {
            self.combo_step(&mut fx.combo, combo, now)
        }
    }

    /// The fail animation's ticks up to `n` (fractional, song time `t` now; the fail at song time `fail`): each whole tick takes the hit-object
    /// manager's range at that tick's song time (stable recomputes it every update and the music runs on, slowing) — from the first object
    /// starting at or after T − preempt through the first one starting after T + preempt — and every object new to it stops its fall where
    /// it is (one that hasn't begun falling at its sprite's own spot, the plate's height) and counts its fail ticks from then.
    fn fail_ticks(&self, fx: &mut Fx, fail: i32, t: i32, n: f32, pre: i32) {
        let (n0, t0) = fx.fail_last.unwrap_or((0.0, fail));
        if n <= n0 {
            return;
        }
        for k in (n0.floor() as i32 + 1)..=(n.floor() as i32) {
            // (the song time between the frames this tick fell in)
            let tk = t0 + ((t - t0) as f32 * ((k as f32 - n0) / (n - n0)).min(1.0)) as i32;
            let from = self.objs.partition_point(|o| o.start < tk - pre);
            let to = self.objs[from..]
                .iter()
                .position(|o| o.start > tk + pre)
                .map_or(self.objs.len(), |p| from + p + 1);
            for i in from..to {
                let o = &self.objs[i];
                let y = if tk < o.start - pre {
                    osm_beatmap::catch::PLATE_Y
                } else {
                    fall_y(o, tk, pre)
                };
                fx.joined.entry(i).or_insert(((k - 1) as f32, y));
            }
        }
        fx.fail_last = Some((n, t));
    }

    fn tint_at(&self, fx: &Fx, now: f64) -> Rgb {
        let (a, b, t0) = fx.tint;
        let k = ((now - t0) / 100.0).clamp(0.0, 1.0) as f32;
        let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * k) as u8;
        (l(a.0, b.0), l(a.1, b.1), l(a.2, b.2))
    }

    fn explode(&self, fx: &mut Fx, o: &CatchObject, colour: Rgb, dx: f32, now: f64, combo: i32) {
        if self.cinema {
            return;
        }
        if o.kind != CatchKind::Droplet {
            fx.explosions.push(Explosion {
                kind: Burst::Big,
                at: now,
                dx,
                colour,
                length: (combo as f32 / 200.0).clamp(0.35, 1.125),
            })
        }
        fx.explosions.push(Explosion {
            kind: Burst::Small,
            at: now,
            dx,
            colour,
            length: 0.0,
        });
    }

    /// A combo ended: after a banana the plate's fruit fly high (with a big white flash), after a catch they're tossed up, after a miss they drop.
    fn throw(&self, fx: &mut Fx, play: &CatchPlay, c: Catch, now: f64, t: i32) {
        let plate = std::mem::take(&mut fx.plate);
        let banana = self.objs[c.obj].kind == CatchKind::Banana;
        for p in plate {
            let off = fx.offsets[p].unwrap_or((0.0, 0.0));
            let pos = (play.catcher.x + off.0, osm_beatmap::catch::PLATE_Y + off.1);
            let (vel, len) = if banana {
                ((off.0 * 4.0, -400.0), 2000)
            } else if c.caught {
                ((off.0 * 4.0, -120.0), 2000)
            } else {
                ((0.0, 0.0), 1000)
            };
            let scale = fx.held[p].0;
            fx.loose.push(Loose {
                obj: p,
                pos,
                vel,
                fade: (t, t + len, 1.0),
                scale,
            });
        }
        if banana {
            fx.explosions.push(Explosion {
                kind: Burst::Throw,
                at: now,
                dx: 0.0,
                colour: (255, 255, 255),
                length: 0.0,
            })
        }
    }

    /// stable's catch combo counter, one update per frame: the shown count climbs one per frame to the combo (counts down after a break),
    /// each step popping the number at 2× (and an additive copy at 2 → 2.4 fading); the main number takes the new value 260 ms on.
    fn combo_step(&self, c: &mut ComboFx, combo: i32, now: f64) {
        let sixty = c.last_sixty.is_none_or(|l| now - l >= 1000.0 / 60.0);
        if sixty {
            c.last_sixty = Some(now)
        }
        let settle = |c: &mut ComboFx| {
            c.alpha_v = c
                .alpha
                .iter()
                .filter(|a| now >= a.3)
                .last()
                .map_or(c.alpha_v, |a| a.1);
            c.alpha.retain(|a| now < a.3);
            c.scale_v = c
                .scale
                .iter()
                .filter(|a| now >= a.3)
                .last()
                .map_or(c.scale_v, |a| a.1);
            c.scale.retain(|a| now < a.3);
            if c.a2.is_some_and(|a| now >= a.1) {
                c.a2 = None
            }
        };
        settle(c);
        if combo < c.display {
            if combo == 0 {
                if sixty {
                    c.display -= 1
                }
            } else {
                c.display = combo
            }
            // fade out over 100 ms from where it is
            let a = self.combo_alpha(c, now);
            c.alpha = vec![(a, 0.0, now, now + 100.0)];
        } else if combo > c.display {
            c.display += 1;
            c.text = c.text2.clone();
            c.alpha.clear();
            c.scale.clear();
            c.alpha_v = 1.0;
            c.scale = vec![(2.0, 1.0, now, now + 300.0, 1)];
            c.alpha = vec![(1.0, 0.0, now + 1000.0, now + 1300.0)];
            // (the copy's transforms are replaced: a flash from this update's catch goes too)
            (c.a2, c.flash) = (Some((now, now + 400.0)), None);
        }
        c.text2 = c.display.to_string();
        if c.text != c.text2 {
            match c.a2 {
                Some((_, e)) if e < now + 140.0 => {
                    c.text = c.text2.clone();
                    c.scale = vec![
                        (1.28, 1.4, now, now + 50.0, 2),
                        (1.4, 1.28, now + 50.0, now + 100.0, 1),
                    ];
                }
                Some(_) => {}
                None => c.text = c.text2.clone(),
            }
        }
    }

    /// The main number's alpha / scale: the latest tween that has started, else the value the last finished one left.
    fn combo_alpha(&self, c: &ComboFx, now: f64) -> f32 {
        c.alpha
            .iter()
            .rev()
            .find(|a| now >= a.2)
            .map_or(c.alpha_v, |a| tween(a.0, a.1, now, a.2, a.3, 0))
    }
    fn combo_scale(&self, c: &ComboFx, now: f64) -> f32 {
        c.scale
            .iter()
            .rev()
            .find(|a| now >= a.2)
            .map_or(c.scale_v, |a| tween(a.0, a.1, now, a.2, a.3, a.4))
    }
}

/// How far (0..1) into its current pass a transform looping every `period` ms from `t0` is at `t`.
fn loop_at(t: f64, t0: f64, period: f64) -> f32 {
    if t <= t0 {
        0.0
    } else {
        ((t - t0) % period / period) as f32
    }
}

/// Hidden: everything fades out over [start − 0.6 preempt, start − 0.44 preempt].
fn hd_alpha_at(c: &CatchScene, o: &CatchObject, pre: i32, t: f64) -> f32 {
    if c.hidden {
        tween(
            1.0,
            0.0,
            t,
            (o.start - (pre as f64 * 0.6) as i32) as f64,
            (o.start - (pre as f64 * 0.44) as i32) as f64,
            0,
        )
    } else {
        1.0
    }
}

/// An object's falling y at song time `t`: from −100 at its appearance to the plate at its time, and on (20 % of the preempt more).
pub fn fall_y(o: &CatchObject, t: i32, preempt: i32) -> f32 {
    let (t0, t1) = (o.start - preempt, o.start + (preempt as f32 * 0.2) as i32);
    let end = osm_beatmap::catch::PLATE_Y + (osm_beatmap::catch::PLATE_Y + 100.0) * 0.2;
    tween(-100.0, end, t as f64, t0 as f64, t1 as f64, 0)
}

impl crate::Scene {
    /// The catch playfield at song time `t`: falling objects, the catcher and what's on its plate, the explosions. `at` maps playfield units to
    /// screen px. Returns the command index where the additive layer (explosions) starts.
    /// `fall`: gets each object's command range (the fail animation drops and turns object sprites only; the catcher and effects just fade).
    /// `fail`: 60 Hz ticks into the fail animation (0: not failing).
    #[allow(clippy::too_many_arguments)]
    /// `lighting`: the skin's `lighting` (the kiai beat flash).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn draw_catch(
        &self,
        cv: &mut Canvas,
        c: &CatchScene,
        lighting: Option<&Sp>,
        t: i32,
        ratio: f32,
        at: &dyn Fn(f32, f32) -> (f32, f32),
        fall: &mut Vec<(std::ops::Range<usize>, Option<u32>, f32)>,
        fail: f32,
    ) {
        let Some(play) = self.judged.catch.clone() else {
            return;
        };
        let now = self.clock.as_ref().map_or(t as f64, |c| c.1);
        let combo = self.judged.combo_at(t).0;
        let kiai = self.kiai_at(t);
        // failed: stable's ruleset update stops (no afterimages, the plate stops following) and the fail strips the objects' fall
        let failed = self.judged.fail.filter(|&f| t > f);
        c.advance(&play, t, now, combo, kiai, failed.is_some());
        let mut fx = c.fx.lock().unwrap();
        let unit = c.unit(ratio);
        let pre = play.preempt;
        let tf = t as f64;
        if let Some(f) = self.judged.fail.filter(|_| fail > 0.0) {
            c.fail_ticks(&mut fx, f, t, fail, pre)
        }
        let fx = fx;
        // objects, later ones under earlier ones (each: glow, fruit, overlay); objects taken by the fail animation are drawn wherever they are
        let (first, last) = (
            c.objs
                .partition_point(|o| o.start + (pre as f32 * 0.2) as i32 + 2000 < t),
            c.objs.partition_point(|o| o.start - pre <= t),
        );
        let mut order: Vec<usize> = (first..last)
            .chain(
                fx.joined
                    .keys()
                    .copied()
                    .filter(|&i| i < first || i >= last),
            )
            .collect();
        order.sort_unstable();
        let on_plate = |i: usize| fx.plate.contains(&i);
        let loose: Vec<&Loose> = fx.loose.iter().collect();
        let draw_obj = |cv: &mut Canvas,
                        i: usize,
                        pos: (f32, f32),
                        scale: f32,
                        alpha: f32,
                        rot: f32,
                        glow_scale: Option<f32>| {
            let o = &c.objs[i];
            let (img, over) = c.sprites.of(o);
            let tint = c.tints[i];
            let p = at(pos.0, pos.1);
            if let (Some(g), Some(gs)) = (img, glow_scale.filter(|_| o.hyperdash())) {
                // its fade loops 1 → 0.5 every 500 ms from the appearance (Hidden: only Hidden's fade)
                let ga = if c.hidden {
                    alpha
                } else {
                    1.0 - 0.5 * loop_at(tf, (o.start - pre) as f64, 500.0)
                };
                let (w, h) = size(g);
                put(
                    cv,
                    g,
                    p,
                    (w / 2.0, h / 2.0),
                    (unit * gs, unit * gs),
                    rot,
                    false,
                    c.sprites.hyper_fruit,
                    ga,
                    true,
                );
            }
            if let Some(s) = img {
                let (w, h) = size(s);
                put(
                    cv,
                    s,
                    p,
                    (w / 2.0, h / 2.0),
                    (unit * scale, unit * scale),
                    rot,
                    false,
                    tint,
                    alpha,
                    false,
                )
            }
            if let Some(s) = over {
                let (w, h) = size(s);
                put(
                    cv,
                    s,
                    p,
                    (w / 2.0, h / 2.0),
                    (unit * scale, unit * scale),
                    rot,
                    false,
                    (255, 255, 255),
                    alpha,
                    false,
                )
            }
        };
        // Hidden: everything fades out over [start − 0.6 preempt, start − 0.44 preempt]
        let hd_alpha = |o: &CatchObject| hd_alpha_at(c, o, pre, tf);
        let base_scale = |o: &CatchObject| match o.kind {
            CatchKind::Droplet => 0.8,
            CatchKind::TinyDroplet => 0.4,
            _ => 1.0,
        };
        let rotation = |i: usize, o: &CatchObject| {
            let (t0, t1) = ((o.start - pre) as f64, (o.start + 2000) as f64);
            match o.kind {
                CatchKind::Droplet => tween(
                    o.rotation,
                    ((t1 - t0) / 200.0) as f32 + o.rotation,
                    tf,
                    t0,
                    t1,
                    0,
                ),
                CatchKind::TinyDroplet => tween(0.0, ((t1 - t0) / 200.0) as f32, tf, t0, t1, 0),
                CatchKind::Banana => tween(c.spin[i].0, c.spin[i].1, tf, t0, o.start as f64, 0),
                CatchKind::Fruit => c.rot[i],
            }
        };
        // kiai beat flash (stable's ruleset kiai update, as in osu! mode): on each beat in kiai, every shown object not yet caught or missed
        // with its time still ahead gets a `lighting` at its catch point (x, plate line; scale 1.2, its colour, additive) fading
        // 0 -> 0.5 over 50 ms then -> 0 at 2n, and an additive copy of its fruit sprite (falling with it, over it) tinted colour + max(25,
        // 300-R-G-B), fading 0.3·alpha -> 0 over n; n = min(0.75 beat / rate, time to the object)
        let mut flashes: Vec<(usize, i32, i32)> = vec![];
        for &(b, len) in crate::beats_on(&self.kiai_beats, self.kiai_longest, t)
            .iter()
            .filter(|&&(b, len)| t >= b && t < b + 2 * len.max(25))
        {
            for (i, o) in c
                .objs
                .iter()
                .enumerate()
                .skip(c.objs.partition_point(|o| o.start < b))
            {
                if o.start - pre > b {
                    break;
                }
                if hd_alpha_at(c, o, pre, b as f64) <= 0.0
                    || play.catches.iter().any(|k| k.obj == i && k.t <= b)
                {
                    continue;
                }
                let n = len.min(o.start - b);
                if let Some(l) = lighting.filter(|_| self.hit_lighting) {
                    let a = if t < b + 50 {
                        tween(0.0, 0.5, tf, b as f64, (b + 50) as f64, 0)
                    } else {
                        tween(0.5, 0.0, tf, (b + 50) as f64, (b + 2 * n) as f64, 0)
                    };
                    let (lx, ly) = at(o.x, osm_beatmap::catch::PLATE_Y);
                    crate::skinned::sprite(
                        cv,
                        l,
                        lx,
                        ly,
                        ratio,
                        0.625 * 1.2,
                        0.0,
                        c.tints[i],
                        a,
                        true,
                    );
                }
                if t < b + n {
                    flashes.push((i, b, n))
                }
            }
        }
        for i in order.into_iter().rev() {
            let o = &c.objs[i];
            if fx.caught[i] || on_plate(i) || loose.iter().any(|l| l.obj == i) {
                continue;
            }
            let joined = fx.joined.get(&i).copied();
            // shown until its last transform ends: the fall, a droplet's spin (2 s past its time), a miss's turn
            let end = [
                o.start + (pre as f32 * 0.2) as i32,
                if matches!(o.kind, CatchKind::Droplet | CatchKind::TinyDroplet) {
                    o.start + 2000
                } else {
                    i32::MIN
                },
                fx.missed[i].map_or(i32::MIN, |m| m + 500),
            ]
            .into_iter()
            .max()
            .unwrap();
            if t > end && joined.is_none() {
                continue;
            }
            let mut rot = rotation(i, o);
            // a miss turns it 0 → 2 over 500 ms as it falls on; a sprite takes the first of its running rotations (its list order), so a
            // droplet's own spin (to 2 s past its time) wins while it runs, a banana's until its time
            let own_until = match o.kind {
                CatchKind::Droplet | CatchKind::TinyDroplet => o.start + 2000,
                CatchKind::Banana => o.start,
                CatchKind::Fruit => i32::MIN,
            };
            if let Some(m) = fx.missed[i] {
                if t >= m && t > own_until {
                    rot = tween(0.0, 2.0, tf, m as f64, (m + 500) as f64, 0)
                }
            }
            let y = joined.map_or_else(|| fall_y(o, t, pre), |j| j.1);
            let mut scale = base_scale(o);
            if o.kind == CatchKind::Banana {
                scale = tween(
                    o.banana_scale,
                    0.6,
                    tf,
                    (o.start - pre) as f64,
                    o.start as f64,
                    0,
                )
            }
            // the hyperdash glow pulses 1.2 → 1.3 × the fruit's scale every 500 ms
            let gs = base_scale(o) * (1.2 + 0.1 * loop_at(tf, (o.start - pre) as f64, 500.0));
            let from = cv.cmds.len();
            draw_obj(cv, i, (o.x, y), scale, hd_alpha(o), rot, Some(gs));
            if let Some((k, _)) = joined {
                fall.push((from..cv.cmds.len(), Some(i as u32), k))
            }
        }
        for &(i, b, n) in &flashes {
            let o = &c.objs[i];
            let Some(s) = &c.sprites.of(o).0 else {
                continue;
            };
            let col = c.tints[i];
            let add = 25.max(300 - col.0 as i32 - col.1 as i32 - col.2 as i32);
            let bright = |v: u8| (v as i32 + add).min(255) as u8;
            let scale = if o.kind == CatchKind::Banana {
                tween(
                    o.banana_scale,
                    0.6,
                    tf,
                    (o.start - pre) as f64,
                    o.start as f64,
                    0,
                )
            } else {
                base_scale(o)
            };
            let a = tween(
                0.3 * hd_alpha_at(c, o, pre, b as f64),
                0.0,
                tf,
                b as f64,
                (b + n) as f64,
                0,
            );
            let (w, h) = size(s);
            put(
                cv,
                s,
                at(o.x, fall_y(o, t, pre)),
                (w / 2.0, h / 2.0),
                (unit * scale, unit * scale),
                rotation(i, o),
                false,
                (bright(col.0), bright(col.1), bright(col.2)),
                a,
                true,
            );
        }
        // thrown / bounced fruit (physics), then the fruit on the plate (following the catcher)
        for l in &loose {
            let o = &c.objs[l.obj];
            let a = hd_alpha(o) * tween(1.0, 0.0, tf, l.fade.0 as f64, l.fade.1 as f64, 0);
            let from = cv.cmds.len();
            draw_obj(
                cv,
                l.obj,
                l.pos,
                l.scale,
                a,
                rotation(l.obj, o),
                Some(fx.held[l.obj].1),
            );
            if let Some(&(k, _)) = fx.joined.get(&l.obj) {
                fall.push((from..cv.cmds.len(), Some(l.obj as u32), k))
            }
        }
        for &p in &fx.plate {
            let o = &c.objs[p];
            let off = fx.offsets[p].unwrap_or((0.0, 0.0));
            let from = cv.cmds.len();
            draw_obj(
                cv,
                p,
                (play.catcher.x + off.0, osm_beatmap::catch::PLATE_Y + off.1),
                fx.held[p].0,
                hd_alpha(o),
                rotation(p, o),
                Some(fx.held[p].1),
            );
            if let Some(&(k, _)) = fx.joined.get(&p) {
                fall.push((from..cv.cmds.len(), Some(p as u32), k))
            }
        }
        // the catcher: origin at its texture's centre, 16 px down; scale 0.7
        let (set, frame) = c.catcher_frame(&fx, now);
        let frames = c.set(set);
        if let Some(s) = frames.get(frame) {
            let (w, _) = size(s);
            put(
                cv,
                s,
                at(play.catcher.x, osm_beatmap::catch::PLATE_Y),
                ((w as i32 / 2) as f32, 16.0),
                (unit * 0.7, unit * 0.7),
                0.0,
                play.catcher.flip,
                c.tint_at(&fx, now),
                1.0,
                false,
            );
        }
        // afterimages and glows (over the catcher, additive)
        for g in &fx.ghosts {
            let Some(s) = c.set(g.set).get(g.frame) else {
                continue;
            };
            let (w, h) = size(s);
            let dt = now - g.at;
            if g.glow {
                let sc = tween(0.71, 0.71 * 1.2, now, g.at, g.at + 1200.0, 2);
                put(
                    cv,
                    s,
                    at(g.pos.0, g.pos.1),
                    (w / 2.0, h / 2.0),
                    (unit * sc, unit * sc),
                    0.0,
                    g.flip,
                    g.colour,
                    tween(1.0, 0.0, dt, 0.0, g.fade, 0),
                    true,
                );
            } else {
                put(
                    cv,
                    s,
                    at(g.pos.0, g.pos.1),
                    (w / 2.0, 16.0),
                    (unit * 0.71, unit * 0.71),
                    0.0,
                    g.flip,
                    g.colour,
                    tween(0.5, 0.0, dt, 0.0, g.fade, 0),
                    true,
                );
            }
        }
        // explosions (the ruleset's additive layer), pointing up from the plate and following the catcher
        let up = -std::f32::consts::FRAC_PI_2;
        for e in &fx.explosions {
            let pos = at(play.catcher.x + e.dx, osm_beatmap::catch::PLATE_Y);
            let dt = now - e.at;
            match e.kind {
                Burst::Big => {
                    if let Some(s) = &c.sprites.explosion2 {
                        let (_, h) = size(s);
                        let (sx, sy) = (
                            tween(1.0, 16.0 * e.length, dt, 0.0, 160.0, 1),
                            tween(0.9, 1.1, dt, 0.0, 160.0, 1),
                        );
                        put(
                            cv,
                            s,
                            pos,
                            (0.0, h / 2.0),
                            (unit * sx, unit * sy),
                            up,
                            false,
                            e.colour,
                            tween(1.0, 0.0, dt, 0.0, 300.0, 0),
                            true,
                        );
                    }
                }
                Burst::Small => {
                    if let Some(s) = &c.sprites.explosion1 {
                        let (_, h) = size(s);
                        put(
                            cv,
                            s,
                            pos,
                            (0.0, h / 2.0),
                            (unit * 0.9, unit * tween(1.0, 1.3, dt, 0.0, 500.0, 1)),
                            up,
                            false,
                            e.colour,
                            tween(1.0, 0.0, dt, 0.0, 700.0, 0),
                            true,
                        );
                    }
                }
                Burst::Throw => {
                    if let Some(s) = &c.sprites.explosion1 {
                        let (_, h) = size(s);
                        put(
                            cv,
                            s,
                            pos,
                            (0.0, h / 2.0),
                            (
                                unit * tween(0.0, 4.0, dt, 0.0, 500.0, 1),
                                unit * tween(1.8, 2.2, dt, 0.0, 500.0, 1),
                            ),
                            up,
                            false,
                            e.colour,
                            tween(1.0, 0.0, dt, 0.0, 800.0, 0),
                            true,
                        );
                    }
                }
            }
        }
    }

    /// The catch combo number: centred on the catcher's screen x at y 240 (virtual), the combo font.
    pub(crate) fn draw_catch_combo(
        &self,
        cv: &mut Canvas,
        c: &CatchScene,
        sp: &Sprites,
        t: i32,
        ratio: f32,
        at: &dyn Fn(f32, f32) -> (f32, f32),
        layer_a: f32,
    ) {
        let Some(play) = self.judged.catch.as_ref() else {
            return;
        };
        let now = self.clock.as_ref().map_or(t as f64, |c| c.1);
        let fx = c.fx.lock().unwrap();
        let cb = &fx.combo;
        let x = at(play.catcher.x, 0.0).0 / ratio;
        let overlap = sp.ini.overlap("ComboOverlap") as f32;
        let text = |cv: &mut Canvas, s: &str, sc: f32, tint: Rgb, a: f32, additive: bool| {
            if a <= 0.0 || s.is_empty() {
                return;
            }
            let (glyphs, w) = text_layout(&sp.combo_font, s, false, overlap);
            let h = glyphs.first().map_or(0.0, |g| size(g.0).1);
            let k = sc * 0.625 * ratio;
            let (left, top) = (x * ratio - w / 2.0 * k, 240.0 * ratio - h / 2.0 * k);
            for (g, gx) in glyphs {
                let (gw, gh) = size(g);
                put(
                    cv,
                    g,
                    (left + gx * k, top),
                    (0.0, 0.0),
                    (k, k),
                    0.0,
                    false,
                    tint,
                    a * layer_a,
                    additive,
                );
                let _ = (gw, gh);
            }
        };
        text(
            cv,
            &cb.text,
            c.combo_scale(cb, now),
            (255, 255, 255),
            c.combo_alpha(cb, now),
            false,
        );
        if let Some((t0, t1)) = cb.a2 {
            let tint = cb
                .flash
                .filter(|f| now < f.2)
                .map_or((255, 255, 255), |(col, f0, f1)| {
                    let k = ((now - f0) / (f1 - f0)).clamp(0.0, 1.0) as f32;
                    let l = |a: u8| (a as f32 + (255.0 - a as f32) * k) as u8;
                    (l(col.0), l(col.1), l(col.2))
                });
            text(
                cv,
                &cb.text2,
                tween(2.0, 2.4, now, t0, t1, 1),
                tint,
                tween(0.7, 0.0, now, t0, t1, 0),
                true,
            );
        }
    }

    /// Makes this a catch play's scene (or not).
    pub fn set_catch(&mut self, c: Option<CatchScene>) {
        if c.is_some() {
            self.spinner_spans.clear()
        }
        self.catch = c;
        self.ev = self.event_cache();
    }
    pub fn catch(&self) -> Option<&CatchScene> {
        self.catch.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fail_takes_objects_as_they_come_into_range() {
        let res = osm_assets::builtin();
        let b: Vec<&osm_assets::Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: false,
        };
        let bm = osm_beatmap::parse("osu file format v14\n[General]\nMode: 2\n[Difficulty]\nApproachRate:5\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n100,192,1000,5,0\n200,192,2000,1,0\n300,192,3000,1,0\n400,192,4000,1,0\n");
        let objs = osm_beatmap::catch::objects(&bm, 0, 100.0, 4).unwrap();
        let c = CatchScene::new(
            &objs,
            CatchSprites::load(&skin, &Default::default()),
            &[(255, 255, 255)],
            0.0,
            0,
            100.0,
        );
        let mut fx = c.fx.lock().unwrap();
        // the first tick (song 1016 of a fail at 1000, preempt 1200): objects 0..=2 (the one past 1000 + 1200, which hasn't begun falling)
        c.fail_ticks(&mut fx, 1000, 1016, 1.0, 1200);
        let mut got: Vec<_> = fx.joined.iter().map(|(&i, &(k, y))| (i, k, y)).collect();
        got.sort_by_key(|g| g.0);
        assert_eq!(got.len(), 3, "{got:?}");
        assert_eq!((got[2].1, got[2].2), (0.0, osm_beatmap::catch::PLATE_Y));
        assert!((got[1].2 - fall_y(&objs[1], 1016, 1200)).abs() < 1e-3 && got[1].2 < 100.0);
        // the music runs on: once song time passes 1800 (object 2 within the preempt, ~tick 48 of the ticks to song 2600) the last object
        // comes into range at the plate, its ticks counted from then
        c.fail_ticks(&mut fx, 1000, 2600, 96.0, 1200);
        let &(k, y) = fx.joined.get(&3).unwrap();
        assert!(
            (45.0..=50.0).contains(&k) && y == osm_beatmap::catch::PLATE_Y,
            "{k} {y}"
        );
    }

    #[test]
    fn catcher_animation_restarts_on_a_new_set() {
        let res = osm_assets::builtin();
        let b: Vec<&osm_assets::Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: false,
        };
        let mut sprites = CatchSprites::load(&skin, &Default::default());
        let f = sprites.idle[0].clone();
        (sprites.idle, sprites.fail, sprites.frame_ms) = (
            vec![f.clone(), f.clone()],
            vec![sprites.fail[0].clone(), f],
            100.0,
        );
        let c = CatchScene::new(&[], sprites, &[], 0.0, 0, 100.0);
        let mut fx = Fx {
            anim: (0, Some(0.0)),
            tint: ((255, 255, 255), (255, 255, 255), -1000.0),
            ..Default::default()
        };
        assert_eq!(c.catcher_frame(&fx, 1150.0), (0, 1));
        c.swap_set(&mut fx, 0);
        assert_eq!(fx.anim.1, Some(0.0), "same set: runs on");
        c.swap_set(&mut fx, 1);
        assert_eq!(fx.anim, (1, None), "new frames: restarts");
        fx.anim.1 = Some(1150.0);
        assert_eq!(c.catcher_frame(&fx, 1150.0), (1, 0));
        // no banana colour without combo colours
        let bm = osm_beatmap::parse("osu file format v14\n[General]\nMode: 2\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n256,192,1000,12,0,1500\n");
        let objs = osm_beatmap::catch::objects(&bm, 0, 100.0, 0).unwrap();
        assert_eq!(objs[0].kind, CatchKind::Banana);
        assert_eq!(
            CatchScene::new(
                &objs,
                CatchSprites::load(&skin, &Default::default()),
                &[],
                0.0,
                0,
                100.0
            )
            .tints[0],
            (255, 255, 255)
        );
    }

    #[test]
    fn kiai_beats_flash_the_fruit_ahead() {
        use osm_beatmap::judge::{CatchOpts, Opts, Session};
        let res = osm_assets::builtin();
        let b: Vec<&osm_assets::Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: false,
        };
        // kiai from 0, 500 ms beats; one fruit at 2000 (AR 5: shown from 800)
        let bm = osm_beatmap::parse("osu file format v14\n[General]\nMode: 2\n[Difficulty]\nApproachRate:5\n[TimingPoints]\n0,500,4,1,0,100,1,1\n[HitObjects]\n100,192,2000,5,0\n");
        let mut s = Session::new(
            &bm,
            0,
            Opts {
                catch: Some(CatchOpts { combo_colours: 4 }),
                ..Opts::default()
            },
        );
        (s.replay, s.generated) = (true, true);
        let w = osm_beatmap::catch::catcher_width(&bm, 0, 480);
        for i in osm_beatmap::catch::judge::auto_inputs(s.catch_objects(), 0, w, 0) {
            s.push(i)
        }
        s.advance_to(s.t_end);
        let mut scene = crate::Scene::from_judged(&bm, 0, s.snapshot(&bm, false));
        scene.set_catch(Some(CatchScene::new(
            s.catch_objects(),
            CatchSprites::load(&skin, &Default::default()),
            &[(255, 0, 0)],
            0.0,
            0,
            w,
        )));
        let sp = crate::skinned::Sprites::load(&skin).unwrap();
        let additive = |scene: &crate::Scene, t: i32| {
            scene
                .draw_skinned(t, 640, 480, &sp)
                .cmds
                .iter()
                .filter(|c| matches!(c, Cmd::Sprite { additive: true, .. }))
                .count()
        };
        // 20 ms after the beat at 1000: the lighting and the fruit's copy; before the fruit shows (beat 500), nothing
        assert_eq!(additive(&scene, 1020) - additive(&scene, 520), 2);
        scene.hit_lighting = false;
        assert_eq!(additive(&scene, 1020) - additive(&scene, 520), 1);
    }
}
