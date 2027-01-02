//! Skin-sprite renderer: draws the playfield with the real stable layout/sizes and the user's own skin art (or the
//! built-in defaults read from their install at runtime). Nothing from the game's assets is stored in this repo.
//! Layout: field = 512x384 * ratio, X centred, Y = (H - fieldH)/4*3 - 16*ratio (see NOTES "Playfield transform").
//! Unverified against stable screenshots: combo digit spacing, slider-ball frames, follow-circle scale.
use super::*;
use crate::extras::hud_layout::{self, Bounds, Kind as Hud, Native, Place};
use crate::{
    draw::{Canvas, Cmd},
    hitcircle, slider_body,
};
use osm_assets::{Image, SkinLookup};
use osm_beatmap::{judge, random::Random};
use std::sync::Arc;

/// New-style spinner art: the skin must provide all of it.
struct SpinnerSprites {
    top: Sp,
    bottom: Sp,
    middle: Sp,
    middle2: Option<Sp>,
    glow: Sp,
    approach: Sp,
    spin: Sp,
    clear: Sp,
    rpm: Sp,
    /// `spinner-approachcircle` is only created when `spinner-top` (old style: `spinner-circle`) does not come from the built-in skin (source != 1)
    approach_shown: bool,
    /// old-style art (replaces top / bottom / middle / middle2 / glow)
    old: Option<OldSpinner>,
}
#[derive(Clone)]
struct OldSpinner {
    bg: Option<Sp>,
    circle: Sp,
    metre: Option<Sp>,
}

/// `cursor`, `cursormiddle` (optional) and `cursortrail`
struct CursorSprites {
    cursor: Sp,
    middle: Option<Sp>,
    trail: Sp,
}

pub struct Sprites {
    cursor: Option<CursorSprites>,
    /// `cursor-ripple` (any source), else the built-in `menu-osu-shockwave`
    ripple: Option<Sp>,
    spinner: Option<SpinnerSprites>,
    pub(crate) circle: Sp,
    pub(crate) overlay: Sp,
    pub(crate) approach: Sp,
    pub(crate) ball: Vec<Sp>,
    ball_spec: Option<Sp>,
    ball_nd: Option<Sp>,
    follow: Sp,
    /// `followpoint-N` frames (else `followpoint`)
    followpoint: Vec<Sp>,
    tick: Sp,
    /// `sliderscorepoint` is the built-in one (drawn additive)
    tick_builtin: bool,
    /// the built-in `flashlightv2` overlay (Flashlight mod)
    flashlight: Option<Sp>,
    pub(crate) arrow: Sp,
    /// `reversearrow` is the built-in one (turns black on bright combo colours)
    pub(crate) arrow_builtin: bool,
    pub(crate) circle_builtin: bool,
    digits: Vec<Sp>,
    /// judgement frames (`hit300-N`, else `hit300`)
    hits: Vec<(&'static str, Vec<Sp>)>,
    /// the `scoreentry` font (digits, comma, dot, percent, x)
    pub(crate) entry: Vec<(char, Sp)>,
    /// stable's default faces: Aller, Aller Light, Aller Bold (key-overlay labels, lazer layout texts)
    pub(crate) label_font: [Option<fontdue::Font>; 3],
    /// rendered key-overlay labels by (key, px bits)
    labels: std::sync::Mutex<std::collections::HashMap<(usize, u32), Option<Arc<Image>>>>,
    pub(crate) font: Vec<(char, Sp)>,
    /// health bar: bg, colour, [normal, HP < 100, HP < 40] knob, marker layout (else the old `scorebar-ki` one)
    bar: Option<(Sp, Vec<Sp>, [Option<Sp>; 3], bool)>,
    pie: Option<Sp>,
    key: Option<Sp>,
    key_bg: Option<Sp>,
    rate_arrow: Option<Sp>,
    mod_icons: Vec<(i32, Sp)>,
    pub(crate) lighting: Option<Sp>,
    pub(crate) star2: Option<Sp>,
    /// `particle50/100/300`, only when found in the same source as `hit<N>` (loads it from the judgement texture's source)
    particles: Vec<(i32, Sp)>,
    /// `comboburst-N` frames, else `comboburst` (std ruleset)
    bursts: Vec<Sp>,
    /// `cursor-smoke`
    smoke: Option<Sp>,
    /// `section-pass`, `section-fail`
    sections: Option<(Sp, Sp)>,
    /// `ready`, `count3`, `count2`, `count1`, `go`
    countdown: [Option<Sp>; 5],
    /// `arrow-warning` else `play-warningarrow` (true: the `play-` one)
    warn: Option<(Sp, bool)>,
    /// `ranking-<grade>-small` (break rank letter)
    ranks: Vec<(osm_beatmap::score::Grade, Sp)>,
    /// the skin's skin.ini (defaults for the Default skin); `default_skin`: no user skin folder
    pub ini: osm_assets::skin::SkinIni,
    pub default_skin: bool,
    /// skin Combo1..8 (used when the beatmap has none), SliderBorder, SliderTrackOverride, SliderBall
    pub combo: Vec<(u8, u8, u8)>,
    border: (u8, u8, u8),
    track: Option<(u8, u8, u8)>,
    pub(crate) ball_tint: (u8, u8, u8),
    /// the ball may take the combo colour: built-in frames or skin.ini AllowSliderBallTint
    pub(crate) ball_combo: bool,
    /// FontCombo glyphs (`font` is FontScore)
    pub(crate) combo_font: Vec<(char, Sp)>,
    /// slider head / tail circle + overlay: first existing of `sliderstartcircle` / `sliderendcircle` and `hitcircle`, overlay = that name + "overlay"
    /// (some objects override the names); a missing overlay is not drawn
    pub(crate) head: (Sp, Option<Sp>),
    pub(crate) tail: (Sp, Option<Sp>),
    /// Target Practice: its circle (`target`, else `hitcircle`, + overlay) and the pieces a hit breaks it into (`target-pt-N` +
    /// `targetoverlay-pt-N`)
    target: (Sp, Option<Sp>),
    target_pieces: Vec<(Option<Sp>, Option<Sp>)>,
    /// lazer's HUD layout from the skin folder (`hud_layout`), and the images its `SkinnableSprite`s name
    pub layout: Option<crate::extras::hud_layout::Layout>,
    layout_sprites: Vec<(String, Sp)>,
    /// rendered layout texts by (text, face, px bits)
    layout_texts:
        std::sync::Mutex<std::collections::HashMap<(String, usize, u32), Option<Arc<Image>>>>,
    /// rounded avatars by (source image, w px, h px, radius bits)
    layout_avatars: std::sync::Mutex<std::collections::HashMap<(usize, u32, u32, u32), Arc<Image>>>,
    /// baked Argon wedges by (width, height, px per unit x / y, inverted shear)
    layout_wedges:
        std::sync::Mutex<std::collections::HashMap<(u32, u32, u32, u32, bool), Arc<Image>>>,
}
#[derive(Clone)]
pub(crate) struct Sp {
    pub(crate) img: Arc<Image>,
    pub(crate) scale: u32,
}

impl Sprites {
    /// `img` is the game cursor's own texture (`cursor` / `cursormiddle`, not its trail's).
    pub fn is_cursor(&self, img: &Arc<osm_assets::Image>) -> bool {
        self.cursor.as_ref().is_some_and(|c| {
            Arc::ptr_eq(&c.cursor.img, img)
                || c.middle.as_ref().is_some_and(|m| Arc::ptr_eq(&m.img, img))
        })
    }

    /// `img` is the warning arrows' texture (a draw command's, to tell them apart from the HUD around them).
    pub fn is_warning_arrow(&self, img: &Arc<osm_assets::Image>) -> bool {
        self.warn
            .as_ref()
            .is_some_and(|w| Arc::ptr_eq(&w.0.img, img))
    }

    /// Sprites + skin.ini of `skin` (skin.ini is read from `skin.skin_dir`).
    pub fn load(skin: &SkinLookup) -> Option<Self> {
        Self::load_with(skin, true)
    }

    /// The gameplay sprites from `skin`, whose beatmap folder (if set) comes first for the elements stable lets a beatmap replace
    /// (almost all; not the warning arrows, nor the cursor with `skin_cursor` = cfg UseSkinCursor; `circularmetre` and
    /// `editor-rate-arrow` are always the built-in ones).
    pub fn load_with(skin: &SkinLookup, skin_cursor: bool) -> Option<Self> {
        let get = |n: &str| {
            skin.find(n).map(|f| Sp {
                img: Arc::new(f.img),
                scale: f.scale,
            })
        };
        let get_flags = |n: &str, flags: u8| {
            skin.find_flags(n, flags).map(|f| Sp {
                img: Arc::new(f.img),
                scale: f.scale,
            })
        };
        let cursor_flags = if skin_cursor { 3 } else { 7 };
        let ini = osm_assets::skin::SkinIni::load(skin.skin_dir.as_deref());
        let layout = crate::extras::hud_layout::Layout::load(skin.skin_dir.as_deref());
        let circle_pair = |n: &str| {
            let (name, c) = [n, "hitcircle"]
                .into_iter()
                .find_map(|k| get(k).map(|c| (k, c)))?;
            Some((c, get(&format!("{name}overlay"))))
        };
        let glyphs = |prefix: &str| -> Vec<(char, Sp)> {
            ('0'..='9')
                .map(|c| (c, format!("{prefix}-{c}")))
                .chain([
                    ('.', format!("{prefix}-dot")),
                    ('%', format!("{prefix}-percent")),
                    (',', format!("{prefix}-comma")),
                    ('x', format!("{prefix}-x")),
                    (PP_CHAR, format!("{prefix}-pp")),
                ])
                .filter_map(|(c, n)| get(&n).map(|s| (c, s)))
                .collect()
        };
        // `sliderb-nd` / `sliderb-spec` and the SliderBall tint only go with the built-in ball
        let ball_builtin = skin
            .frames("sliderb", false)
            .first()
            .is_some_and(|f| f.source == osm_assets::Source::Builtin);
        let frames = |n: &str, hyphen: bool| -> Vec<Sp> {
            skin.frames(n, hyphen)
                .into_iter()
                .map(|f| Sp {
                    img: Arc::new(f.img),
                    scale: f.scale,
                })
                .collect()
        };
        // old-style spinner: unless the skin is new-style and has no skin-folder `spinner-background`
        // (or a beatmap-folder `spinner-circle`)
        let old_spinner = !ini.new_style()
            || skin
                .find("spinner-background")
                .is_some_and(|f| f.source == osm_assets::Source::Skin)
            || skin
                .find_in("spinner-circle", osm_assets::Source::Beatmap)
                .is_some();
        let old = if old_spinner {
            get("spinner-circle").map(|circle| OldSpinner {
                bg: get("spinner-background"),
                circle,
                metre: get("spinner-metre"),
            })
        } else {
            None
        };
        let shown_src = if old.is_some() {
            "spinner-circle"
        } else {
            "spinner-top"
        };
        let spinner = (|| {
            Some(SpinnerSprites {
                old: old.clone(),
                top: get("spinner-top")?,
                bottom: get("spinner-bottom")?,
                middle: get("spinner-middle")?,
                middle2: get("spinner-middle2"),
                glow: get("spinner-glow")?,
                approach: get("spinner-approachcircle")?,
                spin: get("spinner-spin")?,
                clear: get("spinner-clear")?,
                rpm: get("spinner-rpm")?,
                approach_shown: skin.find(shown_src)?.source != osm_assets::Source::Builtin,
            })
        })();
        // `cursormiddle` is looked up in the cursor's own source only
        let cursor_src = skin.find_flags("cursor", cursor_flags).map(|f| f.source);
        let middle = cursor_src
            .and_then(|s| skin.find_in("cursormiddle", s))
            .map(|f| Sp {
                img: Arc::new(f.img),
                scale: f.scale,
            });
        let cursor = get_flags("cursor", cursor_flags)
            .zip(get_flags("cursortrail", cursor_flags))
            .map(|(cursor, trail)| CursorSprites {
                cursor,
                middle,
                trail,
            });
        Some(Self {
            cursor,
            ripple: get("cursor-ripple").or_else(|| {
                skin.find_in("menu-osu-shockwave", osm_assets::Source::Builtin)
                    .map(|f| Sp {
                        img: Arc::new(f.img),
                        scale: f.scale,
                    })
            }),
            spinner,
            circle: get("hitcircle")?,
            overlay: get("hitcircleoverlay")?,
            approach: get("approachcircle")?,
            ball: {
                let v = frames("sliderb", false);
                if v.is_empty() {
                    return None;
                }
                v
            },
            ball_spec: get("sliderb-spec").filter(|_| ball_builtin),
            ball_nd: get("sliderb-nd").filter(|_| ball_builtin),
            follow: get("sliderfollowcircle")?,
            followpoint: frames("followpoint", true),
            tick: get("sliderscorepoint")?,
            arrow: get("reversearrow")?,
            flashlight: skin
                .builtin
                .iter()
                .find_map(|r| r.image("flashlightv2"))
                .map(|i| Sp {
                    img: Arc::new(i),
                    scale: 1,
                }),
            tick_builtin: skin
                .find("sliderscorepoint")
                .is_some_and(|f| f.source == osm_assets::Source::Builtin),
            circle_builtin: skin
                .find("hitcircle")
                .is_some_and(|f| f.source == osm_assets::Source::Builtin),
            arrow_builtin: skin
                .find("reversearrow")
                .is_some_and(|f| f.source == osm_assets::Source::Builtin),
            hits: [
                "hit0", "hit50", "hit100", "hit100k", "hit300", "hit300k", "hit300g",
            ]
            .iter()
            .map(|&n| (n, frames(n, true)))
            .filter(|h| !h.1.is_empty())
            .collect(),
            entry: ('0'..='9')
                .map(|c| (c, c.to_string()))
                .chain([
                    (',', "comma".into()),
                    ('.', "dot".into()),
                    ('%', "percent".into()),
                    ('x', "x".into()),
                ])
                .filter_map(|(c, n)| get(&format!("scoreentry-{n}")).map(|s| (c, s)))
                .collect(),
            // key-overlay labels: the built-in Aller TTFs (stable's default text face: Light from 20 pt, regular below)
            label_font: ["Aller", "Aller_Lt", "Aller_Bd"].map(|n| {
                skin.builtin.iter().find_map(|r| r.bytes(n)).and_then(|b| {
                    fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok()
                })
            }),
            labels: Default::default(),
            lighting: get("lighting"),
            star2: get("star2"),
            smoke: get("cursor-smoke"),
            sections: get("section-pass").zip(get("section-fail")),
            countdown: ["ready", "count3", "count2", "count1", "go"].map(&get),
            warn: get_flags("arrow-warning", 3)
                .map(|s| (s, false))
                .or_else(|| get_flags("play-warningarrow", 3).map(|s| (s, true))),
            ranks: {
                use osm_beatmap::score::Grade::*;
                [XH, SH, X, S, A, B, C, D]
                    .into_iter()
                    .filter_map(|g| get(&format!("ranking-{g:?}-small")).map(|s| (g, s)))
                    .collect()
            },
            bursts: {
                let v: Vec<Sp> = (0..)
                    .map(|i| get(&format!("comboburst-{i}")))
                    .take_while(Option::is_some)
                    .flatten()
                    .collect();
                if v.is_empty() {
                    get("comboburst").into_iter().collect()
                } else {
                    v
                }
            },
            particles: [50, 100, 300]
                .into_iter()
                .filter_map(|n| {
                    let h = skin.frames(&format!("hit{n}"), true).into_iter().next()?;
                    let p = skin.find_in(&format!("particle{n}"), h.source)?;
                    Some((
                        n,
                        Sp {
                            img: Arc::new(p.img),
                            scale: p.scale,
                        },
                    ))
                })
                .collect(),
            pie: get_flags("circularmetre", 1),
            key: get("inputoverlay-key"),
            key_bg: get("inputoverlay-background"),
            rate_arrow: get_flags("editor-rate-arrow", 1),
            mod_icons: crate::ranking::MODS
                .iter()
                .filter_map(|&(b, n)| {
                    if b == crate::modselect::LAZER {
                        crate::modselect::lazer_icon(skin)
                    } else {
                        get(&format!("selection-mod-{n}"))
                    }
                    .map(|s| (b, s))
                })
                .collect(),
            // ctor: the marker layout when `scorebar-colour` is built-in or `scorebar-marker` comes from the skin folder;
            // otherwise `scorebar-ki` / `-kidanger` / `-kidanger2` (each may be missing: not drawn)
            // the colour bar animates (`scorebar-colour-N`); a built-in `-0` stands for the plain sprite
            bar: get("scorebar-bg")
                .zip(Some(frames("scorebar-colour", true)).filter(|v| !v.is_empty()))
                .map(|(bg, col)| {
                    let col = if skin.frames("scorebar-colour", true)[0].source
                        == osm_assets::Source::Builtin
                    {
                        get("scorebar-colour").map_or(col, |c| vec![c])
                    } else {
                        col
                    };
                    // (both looked up as animations: a skin's `scorebar-colour-0` alone makes the bar the skin's)
                    let src = |n: &str| skin.frames(n, true).first().map(|f| f.source);
                    if src("scorebar-colour") == Some(osm_assets::Source::Builtin)
                        || src("scorebar-marker") == Some(osm_assets::Source::Skin)
                    {
                        let m = get("scorebar-marker");
                        (bg, col, [m.clone(), m.clone(), m], true)
                    } else {
                        (
                            bg,
                            col,
                            [
                                get("scorebar-ki"),
                                get("scorebar-kidanger"),
                                get("scorebar-kidanger2"),
                            ],
                            false,
                        )
                    }
                }),
            font: glyphs(&ini.font("ScorePrefix")),
            combo_font: glyphs(&ini.font("ComboPrefix")),
            digits: {
                let p = ini.font("HitCirclePrefix");
                (0..10)
                    .map(|d| get(&format!("{p}-{d}")).or_else(|| get(&format!("default-{d}"))))
                    .collect::<Option<_>>()?
            },
            combo: ini.combo_colours(),
            border: ini.colour("SliderBorder").unwrap_or((255, 255, 255)),
            track: ini.colour("SliderTrackOverride"),
            ball_combo: ball_builtin || ini.bool("AllowSliderBallTint", false),
            ball_tint: if ball_builtin {
                ini.colour("SliderBall").unwrap_or((255, 255, 255))
            } else {
                (255, 255, 255)
            },
            head: circle_pair("sliderstartcircle")?,
            tail: circle_pair("sliderendcircle")?,
            target: circle_pair("target")?,
            target_pieces: (1..=5)
                .map(|i| {
                    (
                        get(&format!("target-pt-{i}")),
                        get(&format!("targetoverlay-pt-{i}")),
                    )
                })
                .collect(),
            layout_sprites: layout
                .iter()
                .flat_map(|l| l.sprite_names())
                .filter_map(|n| get(n.trim_end_matches(".png")).map(|s| (n.to_owned(), s)))
                .collect(),
            layout,
            layout_texts: Default::default(),
            layout_avatars: Default::default(),
            layout_wedges: Default::default(),
            ini,
            default_skin: skin.skin_dir.is_none(),
        })
    }
}

/// The pp counter's suffix glyph (`<ScorePrefix>-pp`, lazer's private-use character for it).
pub(crate) const PP_CHAR: char = '\u{ebd9}';

/// Judgement popup for a non-miss single-texture result, `dt` ms after the hit: (alpha, scale).
/// Timings 120 / 500 / 600 ms: fade in over 120; scale 0.6->1.1 over 96, hold, 0.9->1.0 over [120,168]; fade out over [500,1100].
pub fn judgement_frame(dt: i32) -> (f32, f32) {
    let lerp = |a: f32, b: f32, t0: i32, t1: i32| {
        a + (b - a) * ((dt - t0) as f32 / (t1 - t0) as f32).clamp(0.0, 1.0)
    };
    let scale = if dt >= 120 {
        lerp(0.9, 1.0, 120, 168)
    } else if dt >= 96 {
        1.1
    } else {
        lerp(0.6, 1.1, 0, 96)
    };
    let alpha = if dt < 500 {
        lerp(0.0, 1.0, 0, 120)
    } else {
        lerp(1.0, 0.0, 500, 1100)
    };
    (alpha, scale)
}

impl Sprites {
    /// True when the install has osu!gameplay.dll + osu!ui.dll (the port needs both) and the skin is
    /// Default, "User" or has Version > 1.
    pub fn new_style(&self) -> bool {
        self.ini.new_style()
    }
}

/// Judgement popup when the skin has `particle<N>` (particle flag): fade in over 80, scale 0.9 -> 1.05 over [0, 1100], fade out over [500, 1100].
pub fn particle_judgement_frame(dt: i32) -> (f32, f32) {
    (
        if dt < 500 {
            (dt as f32 / 80.0).min(1.0)
        } else {
            (1.0 - (dt - 500) as f32 / 600.0).max(0.0)
        },
        0.9 + 0.15 * (dt as f32 / 1100.0).clamp(0.0, 1.0),
    )
}

/// Additive copy of the judgement drawn with particles: (alpha, scale), gone after 340 ms. Scale 0.6 -> 1.1 over [0, 96], then the
/// [0, 1100] 0.9 -> 1.05 transform wins (first active in start order; the [120, 144] one starts later); fade 0 -> 0.5 (ease out) over [-16, 40], 0.5 -> 0 to 340.
pub fn judgement_glow_frame(dt: i32) -> (f32, f32) {
    let scale = if dt < 96 {
        0.6 + 0.5 * dt as f32 / 96.0
    } else {
        0.9 + 0.15 * (dt as f32 / 1100.0).min(1.0)
    };
    (
        if dt < 40 {
            0.5 * ease_out((dt + 16) as f32 / 56.0)
        } else {
            (0.5 * (1.0 - (dt - 40) as f32 / 300.0)).max(0.0)
        },
        scale,
    )
}

/// Judgement particle burst (with count 150, distance 70, gravity 0; `sh_Particle_vs`) `age` ms after the hit: per particle
/// (dx, dy, alpha) in texels of the particle sprite. Particle i lives T ms and moves its distance in its direction (`particle_draws`):
/// offset = dir * clamp((age + 100) / (T + 100)), alpha = 1 - clamp(age / T).
pub fn particle_burst(d: &[f32], age: i32) -> impl Iterator<Item = (f32, f32, f32)> + '_ {
    d.as_chunks::<4>().0.iter().filter_map(move |p| {
        let (life, cos, sin, dist) = (p[0], p[1], p[2], p[3]);
        let a = 1.0 - (age as f32 / life).clamp(0.0, 1.0);
        let f = ((age as f32 + 100.0) / (life + 100.0)).clamp(0.0, 1.0);
        (a > 0.0).then_some((cos * dist * f, sin * dist * f, a))
    })
}

/// A burst's draws, stable's order per particle: life `Next(Duration / 3, Duration)` = [400, 1200), angle `NextDouble(2π)`,
/// distance `NextDouble(70)`. Stored as (life, cos, sin, distance).
pub fn particle_draws(r: &mut Random) -> Vec<f32> {
    let mut v = Vec::with_capacity(600);
    for _ in 0..150 {
        let life = r.next_range(400, 1200) as f32;
        let ang = r.next_double() * std::f64::consts::TAU;
        v.extend([
            life,
            ang.cos() as f32,
            ang.sin() as f32,
            (r.next_double() * 70.0) as f32,
        ]);
    }
    v
}

/// Ease-out quad (stable easing type 1) and ease-in quad (type 2).
pub(crate) fn ease_out(x: f32) -> f32 {
    1.0 - (1.0 - x.clamp(0.0, 1.0)).powi(2)
}
fn ease_in(x: f32) -> f32 {
    x.clamp(0.0, 1.0).powi(2)
}
fn linear(x: f32) -> f32 {
    x.clamp(0.0, 1.0)
}

/// Player's per-update layer fade: ±0.07 × FrameRatio (real ms / 16.67) toward `target`, clamped to [0, 1].
/// Overshoot clamps at the bound rather than the target, like stable (targets are only ever 0 or 1).
pub fn step_layer(a: f32, target: f32, dt_ms: f64) -> f32 {
    if a == target {
        a
    } else {
        (a + if target < a { -0.07 } else { 0.07 } * (dt_ms / (1000.0 / 60.0)) as f32)
            .clamp(0.0, 1.0)
    }
}

/// Player's playfield-layer target (`num2`): hidden while song time < −1000 and the first object is past 6000 ms, and once the play
/// is passed (the objects and the mania stage fade out at the end).
/// osmium's hit object brightness (Options > Gameplay, a screen brightness %): circles, sliders, approach circles and the gameplay cursor (with its trail)
/// give out this much light relative to the rest (1 = stable; past 1 the screen is raised and the rest dimmed by as much). Set by the game.
static OBJECT_BRIGHTNESS: std::sync::atomic::AtomicU32 =
    std::sync::atomic::AtomicU32::new(0x3f80_0000); // 1.0
pub fn set_object_brightness(k: f32) {
    OBJECT_BRIGHTNESS.store(k.to_bits(), std::sync::atomic::Ordering::Relaxed)
}
/// osmium's instafade (Options > Gameplay): a hit circle, slider head and slider end / repeat circle vanish the moment they are hit instead
/// of stable's 240 ms grow-and-fade (misses fade as usual). Set by the game.
static INSTAFADE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn set_instafade(on: bool) {
    INSTAFADE.store(on, std::sync::atomic::Ordering::Relaxed)
}
fn instafade() -> bool {
    INSTAFADE.load(std::sync::atomic::Ordering::Relaxed)
}

fn object_light() -> f32 {
    f32::from_bits(OBJECT_BRIGHTNESS.load(std::sync::atomic::Ordering::Relaxed))
}
/// Dimming (below 1): the colour factor for that light (colours are gamma-encoded, 2.2), 1 otherwise.
fn object_dim() -> f32 {
    object_light().min(1.0).powf(1.0 / 2.2)
}
/// Brightening (past 1, HDR output): the highlights' light factor for `Cmd::Boost`, None otherwise.
fn object_boost() -> Option<f32> {
    Some(object_light()).filter(|&k| k > 1.0)
}

/// Draw `f`'s commands at the hit object brightness (a spinner's middle and approach circle): boosted between `Boost` markers past 100 %,
/// their colours dimmed below it.
fn at_object_brightness(cv: &mut Canvas, f: impl FnOnce(&mut Canvas)) {
    if let Some(k) = object_boost() {
        cv.cmds.push(Cmd::Boost(k))
    }
    let from = cv.cmds.len();
    f(cv);
    let k = object_dim();
    if k != 1.0 {
        let n = cv.cmds.len();
        brighten(cv, from..n, k)
    }
    if object_boost().is_some() {
        cv.cmds.push(Cmd::Boost(1.0))
    }
}

/// Multiply the colour of the commands in `range` by `k` (sprites and slider bodies: tint; flat shapes: their colour).
fn brighten(cv: &mut Canvas, range: std::ops::Range<usize>, k: f32) {
    for c in &mut cv.cmds[range] {
        match c {
            Cmd::Sprite { tint, .. } | Cmd::Body { tint, .. } => {
                for v in tint {
                    *v *= k
                }
            }
            Cmd::Tris { rgb, .. } => {
                for v in rgb {
                    *v *= k
                }
            }
            _ => {}
        }
    }
}

pub fn playfield_target(t: i32, first: i32, passed: bool) -> f32 {
    if t < -1000 && first > 6000 || passed {
        0.0
    } else {
        1.0
    }
}

/// 0 (shown) .. 1 (hidden) for a HUD element's break tween (`Scene::hud_break`): `hide` over `dur` ms from the break start, then `show` back
/// from wherever that got to (stable's MoveTo / FadeIn start from the current value)
fn hud_tween(
    hb: Option<(i32, i32)>,
    t: i32,
    dur: f32,
    hide: fn(f32) -> f32,
    show: fn(f32) -> f32,
) -> f32 {
    let Some((h, s)) = hb else { return 0.0 };
    let p = |a: i32, b: i32| (b - a) as f32 / dur;
    if t < s {
        hide(p(h, t))
    } else {
        hide(p(h, s)) * (1.0 - show(p(s, t)))
    }
}

/// Mod icon `dt` game-clock ms after its appearance (icon k appears k·500 ms after the load): (alpha, scale). Fade 0 -> 1 and scale
/// 2 -> 1 (ease out) over 400 ms; outside replay mode a 1 -> 0 fade over 5000 ms from the same start takes over once the first ends
/// (the first active fade wins), then the icon is gone.
/// The mod icon under the mouse while watching (virtual units, `vw` the field width), `since_load` ms after the Player loaded:
/// (its Mods bit, still popping in). Icons take clicks once they show; a later one lies over an earlier.
pub fn mod_icon_at(
    sp: &Sprites,
    mods: i32,
    since_load: f64,
    m: (f32, f32),
    vw: f32,
) -> Option<(i32, bool)> {
    let mut hit = None;
    for (k, (bit, _)) in crate::ranking::MODS
        .iter()
        .filter(|m| crate::ranking::mod_slots(mods).contains(&m.1))
        .enumerate()
    {
        let dt = since_load - 500.0 * k as f64;
        let x = vw - (30.0 + 50.0 * k as f32);
        let Some((_, sc)) = mod_icon_frame(dt, true).filter(|f| f.0 > 0.0) else {
            continue;
        };
        if let Some((_, icon)) = sp.mod_icons.iter().find(|i| i.0 == *bit) {
            let (hw, hh) = (
                icon.img.w as f32 / icon.scale as f32 * 0.625 * sc / 2.0,
                icon.img.h as f32 / icon.scale as f32 * 0.625 * sc / 2.0,
            );
            if (m.0 - x).abs() <= hw && (m.1 - 94.0).abs() <= hh {
                hit = Some((*bit, dt <= 400.0))
            }
        }
    }
    hit
}

pub fn mod_icon_frame(dt: f64, stay: bool) -> Option<(f32, f32)> {
    let x = (dt / 400.0).clamp(0.0, 1.0) as f32;
    let scale = 2.0 - x * (2.0 - x);
    if dt <= 400.0 {
        return Some((x, scale));
    }
    if stay {
        Some((1.0, 1.0))
    } else if dt <= 5000.0 {
        Some((1.0 - (dt / 5000.0) as f32, 1.0))
    } else {
        None
    }
}

/// Miss popup (`hit0`, single frame) `dt` ms after the miss: (alpha, scale, rotation): fade in 120, scale 2->1 over 120,
/// rotation 0->r over 120 then r->2r (ease-in) until 1100, fade out [500,1100]. `r` is `NextSingle(-0.15, 0.15)` drawn at the miss.
pub fn miss_frame(dt: i32, r: f32) -> (f32, f32, f32) {
    let lerp = |a: f32, b: f32, t0: i32, t1: i32| {
        a + (b - a) * ((dt - t0) as f32 / (t1 - t0) as f32).clamp(0.0, 1.0)
    };
    let alpha = if dt < 500 {
        lerp(0.0, 1.0, 0, 120)
    } else {
        lerp(1.0, 0.0, 500, 1100)
    };
    let rot = if dt < 120 {
        lerp(0.0, r, 0, 120)
    } else {
        r + r * ((dt - 120) as f32 / 980.0).clamp(0.0, 1.0).powi(2)
    };
    (alpha, lerp(2.0, 1.0, 0, 120), rot)
}

/// The play's random effects that stable spawns with RNG draws.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Fx {
    Particles,
    Fountain,
    Smoke,
    Miss,
    FailSpin,
    ManiaBurst,
    TaikoPopup,
}

/// Stable's RNG draws for each effect instance, taken from the shared generator the first frame the instance shows (≈ when stable
/// spawns it) and kept for the play, so redrawing a frame repeats it.
/// (Locked: offline rendering draws frames on several threads.)
#[derive(Default)]
pub struct Draws {
    values: std::sync::Mutex<std::collections::HashMap<(Fx, u64), Arc<[f32]>>>,
    combos: std::sync::Mutex<std::collections::HashMap<u64, Arc<ComboDraws>>>,
    /// the fail animation: (ticks, song time) of the last frame drawn, and each whole tick's song time
    fail_ticks: std::sync::Mutex<(f32, i32, Vec<i32>)>,
}

impl Draws {
    pub fn get(&self, fx: Fx, key: u64, draw: impl FnOnce(&mut Random) -> Vec<f32>) -> Arc<[f32]> {
        let mut v = self.values.lock().unwrap_or_else(|e| e.into_inner());
        v.entry((fx, key))
            .or_insert_with(|| draw(&mut osm_beatmap::random::shared()).into())
            .clone()
    }
    /// The same draws (a test's second scene repeats the first's random effects without touching the shared generator, which
    /// tests running in parallel consume).
    #[cfg(test)]
    fn copy(&self) -> Self {
        Self {
            values: std::sync::Mutex::new(self.values.lock().unwrap().clone()),
            combos: std::sync::Mutex::new(self.combos.lock().unwrap().clone()),
            fail_ticks: Default::default(),
        }
    }
    /// The song time of every whole fail tick up to `n` (song time `t` now, the fail at `fail_t`): a tick that fell between two drawn
    /// frames takes the song time between them.
    fn fail_tick_times(&self, fail_t: i32, t: i32, n: f32) -> Vec<i32> {
        let mut g = self.fail_ticks.lock().unwrap_or_else(|e| e.into_inner());
        let (n0, t0) = if g.0 == 0.0 {
            (0.0, fail_t)
        } else {
            (g.0, g.1)
        };
        if n > n0 {
            for k in (n0.floor() as i32 + 1)..=(n.floor() as i32) {
                g.2.push(t0 + ((t - t0) as f32 * ((k as f32 - n0) / (n - n0)).min(1.0)) as i32)
            }
            (g.0, g.1) = (n, t);
        }
        g.2.clone()
    }
    fn combo(&self, key: u64, draw: impl FnOnce() -> ComboDraws) -> Arc<ComboDraws> {
        self.combos
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(key)
            .or_insert_with(|| Arc::new(draw()))
            .clone()
    }
}

/// Hit lighting (`lighting`, HitLighting option, default on) `dt` ms after a hit: (alpha, scale).
/// Scale 0.8 -> peak (ease out) over d, then -> 2.2 until 1400; fade 1 -> 0 over 1400. `kiai` (the caller drops it with MyPcSucks): d = 300, peak 2.0, else 600 / 1.85.
/// New-style skins (`Sprites::new_style`) take the other branch: scale 0.8 -> 1.2 (ease out) over 600, fade in over 200, out over [400, 1400].
pub fn hit_lighting_frame(dt: i32, kiai: bool, new_style: bool) -> (f32, f32) {
    if new_style {
        return (
            if dt < 400 {
                (dt as f32 / 200.0).min(1.0)
            } else {
                1.0 - (dt - 400) as f32 / 1000.0
            },
            0.8 + 0.4 * ease_out(dt as f32 / 600.0),
        );
    }
    let (d, peak) = if kiai { (300, 2.0) } else { (600, 1.85) };
    let scale = if dt < d {
        0.8 + (peak - 0.8) * ease_out(dt as f32 / d as f32)
    } else {
        peak + (2.2 - peak) * (dt - d) as f32 / (1400 - d) as f32
    };
    (1.0 - dt as f32 / 1400.0, scale)
}

/// One kiai-start fountain star: star `i` (0..50) of side `right` starts at `s + 10i`, lives
/// its life; scale 1 -> its scale, fade 1 -> 0, rotation r0 -> r1, all ease out (the pair shares these). Launched from (30, 490) / (W-30, 490)
/// (virtual) at its velocity in px/s; physics (gravity 60) adds 8·(1+60/100) px/s per 16.67 ms frame = 768 px/s². `d`: `fountain_draws`.
/// Returns (x, y, scale, alpha, rotation) in virtual units at `t`, None outside its life.
pub fn star_frame(
    d: &[f32],
    s: i32,
    right: bool,
    i: i32,
    vw: f32,
    t: i32,
) -> Option<(f32, f32, f32, f32, f32)> {
    let p = &d[i as usize * 8..i as usize * 8 + 8];
    let st = s + i * 10;
    let en = st + p[0] as i32;
    if t < st || t >= en {
        return None;
    }
    let e = ease_out((t - st) as f32 / (en - st) as f32);
    let tau = (t - st) as f32 / 1000.0;
    let (x0, vx, vy) = if right {
        (crate::width_scaled(vw) - 30.0, p[6], p[7])
    } else {
        (30.0, p[4], p[5])
    };
    Some((
        x0 + vx * tau,
        490.0 + vy * tau + 384.0 * tau * tau,
        1.0 + (p[1] - 1.0) * e,
        1.0 - e,
        p[2] + (p[3] - p[2]) * e,
    ))
}

/// The fountain's draws (`Ruleset.KiaiFountain` order), per pair: life `Next(300, 1000)`, scale `NextSingle(1, 2.8)`, rotation
/// `NextSingle(-2, 2)` ×2, left velocity `Next(300, 450)`, `Next(-800, -700)`, right `Next(-450, -300)`, `Next(-800, -700)`.
/// With MyPcSucks the scale is `NextSingle(1, 2.1)`.
pub fn fountain_draws(r: &mut Random, my_pc_sucks: bool) -> Vec<f32> {
    let mut v = Vec::with_capacity(400);
    for _ in 0..50 {
        let life = r.next_range(300, 1000) as f32;
        let (sc, r0, r1) = (
            r.next_single(1.0, if my_pc_sucks { 2.1 } else { 2.8 }),
            r.next_single(-2.0, 2.0),
            r.next_single(-2.0, 2.0),
        );
        let (lx, ly) = (
            r.next_range(300, 450) as f32,
            r.next_range(-800, -700) as f32,
        );
        let (rx, ry) = (
            r.next_range(-450, -300) as f32,
            r.next_range(-800, -700) as f32,
        );
        v.extend([life, sc, r0, r1, lx, ly, rx, ry]);
    }
    v
}

/// Combo-burst sprite `dt` ms after the burst at `s`, `bw` its width (virtual): BottomLeft at y 480, from
/// a coin flip either sliding in from the left edge (−bw → 0) or, flipped, from the right (vw → vw − bw), over 700 ms ease out; fade 1 -> 0 over
/// [200, 1200] ease in. `right`: the burst's coin flip (`ComboDraws`). Returns (left x, alpha, flipped), None after its life.
pub fn burst_frame(right: bool, dt: i32, bw: f32, vw: f32) -> Option<(f32, f32, bool)> {
    if !(0..1200).contains(&dt) {
        return None;
    }
    let e = ease_out(dt as f32 / 700.0);
    let x = if right {
        crate::width_scaled(vw) - bw * e
    } else {
        -bw * (1.0 - e)
    };
    let f = ((dt - 200) as f32 / 1000.0).clamp(0.0, 1.0);
    Some((x, 1.0 - f * f, right))
}

/// The burst's `star2` particles: min(16, combo / 6) stars; from the stars' coin flip (both from combo 100) they start
/// at (−10, y) moving (vx ∈ [100, 500), vy ∈ [−120, 0)) px/s, scale 1 -> [1, 3), and/or at (vw+10, y) moving ([−500, −100), [−120, 0)),
/// scale 1 -> [1, 2.5); life [300, 1000) shared by the pair, fade 1 -> 0, rotation r0 -> r1, all ease out; field 6, depth 0.05.
/// Physics without gravity: vy += 8 px/s per 60 Hz frame = 480 px/s². (star index, (x, y, scale, alpha, rotation) in virtual units).
pub fn burst_stars<'a>(
    d: &'a ComboDraws,
    vw: f32,
    t: i32,
    s: i32,
) -> impl Iterator<Item = (usize, (f32, f32, f32, f32, f32))> + 'a {
    d.stars
        .iter()
        .enumerate()
        .filter_map(move |(i, &(life, right, p))| {
            let dt = t - s;
            if !(0..life as i32).contains(&dt) {
                return None;
            }
            let e = ease_out(dt as f32 / life);
            let [y0, smax, r0, r1, vx, vy] = p;
            let tau = dt as f32 / 1000.0;
            let x0 = if right {
                crate::width_scaled(vw) + 10.0
            } else {
                -10.0
            };
            Some((
                i,
                (
                    x0 + vx * tau,
                    y0 + vy * tau + 240.0 * tau * tau,
                    1.0 + (smax - 1.0) * e,
                    1.0 - e,
                    r0 + (r1 - r0) * e,
                ),
            ))
        })
}

/// A combo burst's draws in `Ruleset.ComboBurst` order: the sprite's side `NextDouble() > 0.5`, with skin.ini ComboBurstRandom the sprite
/// `Next(0, count)`, then `comboBurstStars`: its own side flip, and per star pair a life `Next(300, 1000)`, then for each side shown
/// y `Next(0, 480)`, scale `NextSingle(1, 3)` (right: 2.5), rotation `NextSingle(-2, 2)` ×2, velocity `Next(100, 500)` (right: −500..−100), `Next(-120, 0)`.
pub struct ComboDraws {
    pub right: bool,
    pub pick: Option<usize>,
    pub stars: Vec<(f32, bool, [f32; 6])>,
}

impl ComboDraws {
    pub fn draw(r: &mut Random, combo: i32, random_sprite: Option<usize>) -> Self {
        let right = r.next_double() > 0.5;
        let pick = random_sprite
            .filter(|&n| n > 0)
            .map(|n| r.next_range(0, n as i32) as usize);
        let star_side = r.next_double();
        let (left_on, right_on) = (
            star_side > 0.5 || combo >= 100,
            star_side <= 0.5 || combo >= 100,
        );
        let mut stars = vec![];
        for _ in 0..(combo / 6).min(16) {
            let life = r.next_range(300, 1000) as f32;
            for (side, on, smax, vx) in [
                (false, left_on, 3.0, (100, 500)),
                (true, right_on, 2.5, (-500, -100)),
            ] {
                if !on {
                    continue;
                }
                let y = r.next_range(0, 480) as f32;
                let (sc, r0, r1) = (
                    r.next_single(1.0, smax),
                    r.next_single(-2.0, 2.0),
                    r.next_single(-2.0, 2.0),
                );
                stars.push((
                    life,
                    side,
                    [
                        y,
                        sc,
                        r0,
                        r1,
                        r.next_range(vx.0, vx.1) as f32,
                        r.next_range(-120, 0) as f32,
                    ],
                ));
            }
        }
        Self { right, pick, stars }
    }
}

/// When a break [s, e] shows its section pass / fail: breaks over 2880 ms only, at
/// the middle if half of it is over 2880 ms, else 2880 ms before its end.
pub fn section_time(s: i32, e: i32) -> Option<i32> {
    let n = e - s;
    (n > 2880).then(|| if n / 2 > 2880 { s + n / 2 } else { e - 2880 })
}

/// Warning arrow blinks (start, count): Player loops Fade 1 over [s, s+100] / 0 over [s+100, s+200] `count` times.
/// Per break: extra = min(2, preempt/200), count = min(5, (len+200)/200) + extra, from end − 200·(count − extra). Before a first
/// object past 6000 ms when no countdown plays: count 5 + extra from first − preempt − 900.
/// `countdown`: a countdown plays (`countdown::Countdown`).
pub fn warning_flashes(
    breaks: &[(i32, i32)],
    first: i32,
    preempt: i32,
    countdown: bool,
) -> Vec<(i32, i32)> {
    let extra = (preempt / 200).min(2);
    let mut v: Vec<(i32, i32)> = breaks
        .iter()
        .map(|&(s, e)| {
            let n = ((e - s + 200) / 200).min(5) + extra;
            (e - 200 * (n - extra), n)
        })
        .collect();
    if first > 6000 && !countdown {
        v.push((first - preempt - 900, 5 + extra))
    }
    v
}

/// Ms after `section_time` its sample plays: `sectionpass` at +20, `sectionfail` at +130 (volume 100).
pub fn section_sound(pass: bool) -> i32 {
    if pass {
        20
    } else {
        130
    }
}

/// `section-pass` / `section-fail` alpha `dt` ms after `section_time`: instant blinks (pass: on 20, off 100, on 160, off 230, on 280; fail: on 130,
/// off 230, on 280), then fade out over [1280, 1480].
pub fn section_alpha(pass: bool, dt: i32) -> f32 {
    if dt >= 1280 {
        return (1.0 - (dt - 1280) as f32 / 200.0).max(0.0);
    }
    let steps: &[(i32, f32)] = if pass {
        &[(20, 1.0), (100, 0.0), (160, 1.0), (230, 0.0), (280, 1.0)]
    } else {
        &[(130, 1.0), (230, 0.0), (280, 1.0)]
    };
    steps.iter().rev().find(|s| dt >= s.0).map_or(0.0, |s| s.1)
}

/// Break rank letter `dt` ms after the break start (ending at `len`): (alpha, glow alpha, glow scale). The letter (scale 0.8) fades in over
/// [400, 700] ease out and out over [len − 1000, len − 700] ease in; the additive copy (with ShowInterface) goes 0.8 -> 1.3 while fading 1 -> 0
/// over [400, 1600] ease out, invisible before (TransparentWhite).
pub fn break_rank_frame(dt: i32, len: i32) -> (f32, f32, f32) {
    let a = if dt < len - 1000 {
        ease_out((dt - 400) as f32 / 300.0)
    } else {
        1.0 - ((dt - len + 1000) as f32 / 300.0).clamp(0.0, 1.0).powi(2)
    };
    let g = ease_out((dt - 400) as f32 / 1200.0);
    (a, if dt < 400 { 0.0 } else { 1.0 - g }, 0.8 + 0.5 * g)
}

/// 50 / 100 / 300 for a hit result code (the `particle<N>` number).
fn judgement_score(code: i32) -> i32 {
    match code {
        256 | 257 => 50,
        512..=514 => 100,
        _ => 300,
    }
}

/// stable's fail animation, `n` 60 Hz ticks in. Each tick: the playfield alpha drops 0.007 (`fade` ranges), and every
/// hit-object sprite (`fall` ranges) loses its Movement transforms, its gamefield y goes ×1.01 (×0.6 above the field) and its rotation
/// starts at `NextSingle(-0.02, 0.02)` (`spin`, drawn once per sprite key) then grows 0.01 rad away from 0 (an already rotated sprite, e.g. a reverse
/// arrow or the slider ball, gets no random and turns 0.01 further its own way). Sprite key = image + object index (image + position for
/// spinners / approach circles).
/// Slider bodies are a screen-pixel TopLeft sprite: y ×1.01 from the window top and the spin turns the body around its
/// texture's top-left corner, which is what swings them sideways.
/// Each range counts from its own first tick (`skip`: the ticks before it came into the animation).
/// `n` is fractional (the per-tick steps evaluated continuously, so the fall stays smooth above 60 fps; equal to stable's at whole ticks).
fn fail_fx(
    cmds: &mut [Cmd],
    n_all: f32,
    fall: &[(std::ops::Range<usize>, Option<u32>, f32)],
    fade: &[std::ops::Range<usize>],
    oy: f32,
    ratio: f32,
    spin: &dyn Fn(u64) -> f32,
) {
    let a = (1.0 - 0.007 * n_all).max(0.0);
    // (each range from its own first tick: `skip` ticks passed before it came into the animation)
    for (r, seed, skip) in fall {
        let n = (n_all - skip).max(0.0);
        if n <= 0.0 {
            continue;
        }
        let drop = |y: f32| {
            let fy = (y - oy) / ratio;
            oy + fy * if fy < 0.0 { 0.6f32 } else { 1.01f32 }.powf(n) * ratio
        };
        for c in &mut cmds[r.clone()] {
            match c {
                Cmd::Sprite {
                    img, cx, cy, ang, ..
                } => {
                    let id = seed.map_or(
                        (cx.round() as i32 as u32).wrapping_mul(73856093)
                            ^ (cy.round() as i32 as u32).wrapping_mul(19349663),
                        |s| s.wrapping_mul(0x9E3779B9),
                    );
                    let r0 = spin(Arc::as_ptr(img) as usize as u64 ^ (id as u64) << 32);
                    *ang += if *ang != 0.0 {
                        ang.signum() * 0.01 * n
                    } else {
                        r0 * n.min(1.0) + r0.signum() * 0.01 * (n - 1.0).max(0.0)
                    };
                    *cy = drop(*cy);
                }
                Cmd::Body { path, radius, .. } => {
                    let (x0, y0) = path
                        .iter()
                        .fold((f32::MAX, f32::MAX), |m, p| (m.0.min(p.0), m.1.min(p.1)));
                    let (x0, y0) = (x0 - *radius, y0 - *radius);
                    let r0 = spin(1 << 63 | seed.unwrap_or(0) as u64);
                    let (s, c) =
                        (r0 * n.min(1.0) + r0.signum() * 0.01 * (n - 1.0).max(0.0)).sin_cos();
                    let ny = y0 * 1.01f32.powf(n);
                    path.iter_mut().for_each(|p| {
                        let (dx, dy) = (p.0 - x0, p.1 - y0);
                        *p = (x0 + dx * c - dy * s, ny + dx * s + dy * c)
                    });
                }
                Cmd::Tris { pts, .. } => pts.iter_mut().for_each(|p| p.1 = drop(p.1)),
                // the fall is the playfield's; a video is never in these ranges
                Cmd::Video { .. }
                | Cmd::Bloom { .. }
                | Cmd::Clip(_)
                | Cmd::Boost(_)
                | Cmd::Blur(..)
                | Cmd::Keep { .. }
                | Cmd::Warp { .. }
                | Cmd::Reveal { .. }
                | Cmd::Dodge { .. }
                | Cmd::Hold { .. }
                | Cmd::Merge { .. } => {}
            }
        }
    }
    for r in fade {
        for c in &mut cmds[r.clone()] {
            if let Cmd::Sprite { alpha, .. }
            | Cmd::Video { alpha, .. }
            | Cmd::Tris { alpha, .. }
            | Cmd::Body { alpha, .. } = c
            {
                *alpha *= a
            }
        }
    }
}

/// Slider ball frame (`sliderb0..N`): the animation clock starts at the slider start with `max(150 / velocity * 16.67, 16.67)` ms per frame
/// and its direction flips on every pass boundary (which keeps the shown frame continuous), so on
/// odd passes the frames run backwards.
/// Animation sprite: ms per frame = 1000 / skin.ini AnimationFramerate, else the whole animation in one second.
fn anim_delay(sp: &Sprites, n: usize) -> f64 {
    let fps = sp
        .ini
        .get("General", "AnimationFramerate")
        .and_then(|v| v.parse::<i32>().ok())
        .filter(|&f| f > 0);
    1000.0 / fps.map_or(n.max(1) as f64, |f| f as f64)
}

pub fn ball_frame(sl: &osm_beatmap::slider::SliderInfo, n: usize, t: i32) -> usize {
    if n < 2 {
        return 0;
    }
    let plen: f64 = sl
        .path
        .windows(2)
        .map(|w| ((w[1].0 - w[0].0) as f64).hypot((w[1].1 - w[0].1) as f64))
        .sum();
    let pass = (1000.0 * plen / sl.velocity).max(1.0);
    let delay = (150.0 / sl.velocity * 1000.0 / 60.0).max(1000.0 / 60.0);
    let el = (t - sl.start).max(0) as f64;
    let k = ((el / pass) as i64).min(sl.slides as i64 - 1).max(0);
    let mut p: f64 = (0..k)
        .map(|j| if j % 2 == 0 { pass } else { -pass } / delay)
        .sum();
    p += if k % 2 == 0 { 1.0 } else { -1.0 } * (el - k as f64 * pass) / delay;
    p.rem_euclid(n as f64) as usize
}

/// Pre-hit dim: a colour transform over [`at` - 400, `at` - 300] on the object's dim list; a circle
/// (tag 1) goes 0.75 × colour -> colour, the white sprites (overlays, slider body, first reverse arrow) (195,195,195) -> white. Its start
/// value holds before it (pSprite applies a pending transform's start value), so objects appear dimmed.
pub(crate) fn dimmed(c: (u8, u8, u8), white: bool, at: i32, t: i32) -> (u8, u8, u8) {
    dim_between(c, white, 0.75, at - 400, at - 300, t)
}

/// `dimmed` with its own factor and span (Target Practice's circles: 0.45 × colour over the 96 ms ending a beat before their time).
pub(crate) fn dim_between(
    c: (u8, u8, u8),
    white: bool,
    k: f32,
    from: i32,
    to: i32,
    t: i32,
) -> (u8, u8, u8) {
    let f = ((t - from) as f32 / (to - from).max(1) as f32).clamp(0.0, 1.0);
    let ch = |v: u8| {
        let (a, b) = if white {
            (195.0, 255.0)
        } else {
            ((v as f32 * k).floor(), v as f32)
        };
        (a + (b - a) * f).round() as u8
    };
    (ch(c.0), ch(c.1), ch(c.2))
}

/// Reverse-arrow pulse progress at `t`: a 1.3 -> 1 scale cycle every 300 ms from `appear` until the repeat time
/// `e`, the last cycle shortened to end at `e`; 0 before `appear`, 1 from `e` on.
pub(crate) fn arrow_phase(appear: i32, e: i32, t: i32) -> f32 {
    if t >= e {
        return 1.0;
    }
    let i = appear + (t - appear).max(0) / 300 * 300;
    (t - i).max(0) as f32 / 300.min(e - i).max(1) as f32
}

/// When the end / repeat circle (and arrow) of a pass ending at `e` stops being drawn: tracked at `e` (a follow span
/// `(from, to)` covering it) -> after the 240 ms hit animation, cut when tracking stops before the slider `end` (re-applies
/// the instant fade at `e`); untracked, and always under Hidden (return), at `e`.
pub(crate) fn end_gone(
    e: i32,
    end: i32,
    follow: impl Iterator<Item = (i32, i32)>,
    hidden: bool,
) -> i32 {
    if hidden {
        return e;
    }
    follow
        .filter(|&(from, to)| from <= e && (to > e || to >= end))
        .map(|(_, to)| {
            if to >= end {
                e + 240
            } else {
                (e + 240).min(to)
            }
        })
        .max()
        .unwrap_or(e)
}

/// Follow circle at `t` for one tracked span: appear (fade 0->1 over 60, scale 0.5->1 over 180 ease-out), a 1.1->k pulse at every
/// score point, and when tracking stops: fade 1->0 + scale 1->2 over the 100 ms before the next score point; at the end: fade 1->0, scale 1->0.8 over 200 ms.
/// Returns (alpha, scale) or None when not visible.
pub fn follow_frame(
    sl: &osm_beatmap::slider::SliderInfo,
    from: i32,
    to: i32,
    t: i32,
) -> Option<(f32, f32)> {
    let lerp = |a: f32, b: f32, t0: i32, t1: i32| {
        a + (b - a) * ((t - t0) as f32 / (t1 - t0).max(1) as f32).clamp(0.0, 1.0)
    };
    let start = from.max(sl.start);
    if t < start {
        return None;
    }
    let ended = to >= sl.end_time;
    let nxt = sl
        .score_points
        .iter()
        .copied()
        .find(|&p| p > to)
        .unwrap_or(sl.end_time);
    let (alpha_a, mut scale) = (
        lerp(0.0, 1.0, start, (start + 60).min(sl.end_time)),
        0.5 + 0.5
            * ease_out((t - start) as f32 / (180.0f32).min((sl.end_time - start).max(1) as f32)),
    );
    let mut alpha = alpha_a;
    if t >= start + 180 {
        let n = sl.score_points.len();
        let num3 = if n > 1 {
            200.min(sl.score_points[1] - sl.score_points[0])
        } else {
            200
        };
        let k = 1.1 - num3 as f32 / 200.0 * 0.1;
        scale = 1.0;
        if let Some(&p) = sl.score_points[..n.saturating_sub(1)]
            .iter()
            .rev()
            .find(|&&p| p <= t && p + num3 > t)
        {
            scale = lerp(1.1, k, p, p + num3)
        }
    }
    if ended {
        if t > sl.end_time {
            alpha = lerp(1.0, 0.0, sl.end_time, sl.end_time + 200);
            scale = lerp(1.0, 0.8, sl.end_time, sl.end_time + 200);
            if t >= sl.end_time + 200 {
                return None;
            }
        }
    } else if t >= to && t >= nxt - 100 {
        alpha = lerp(1.0, 0.0, nxt - 100, nxt);
        scale = lerp(1.0, 2.0, nxt - 100, nxt);
        if t >= nxt {
            return None;
        }
    }
    Some((alpha, scale))
}

/// Premultiplied bilinear sample of a straight-alpha RGBA image at texel coords (u, v).
/// x offset (playfield px) of a circle shaken by a blocked click at `s`: linear Movement keyframes every 20 ms,
/// +8, -8, +8, -8, then +8 -> -8 again and back to rest by `s + 120`. A newer shake replaces the older one (it removes the tag-123 moves).
pub fn shake_x(shakes: &[(usize, i32)], oi: usize, t: i32) -> f32 {
    let Some(s) = shakes
        .iter()
        .filter(|&&(o, s)| o == oi && s <= t)
        .map(|&(_, s)| s)
        .max()
    else {
        return 0.0;
    };
    const K: [(f32, f32); 6] = [
        (0.0, 8.0),
        (8.0, -8.0),
        (-8.0, 8.0),
        (8.0, -8.0),
        (8.0, -8.0),
        (8.0, 0.0),
    ];
    let d = t - s;
    if d >= 120 {
        return 0.0;
    }
    let (a, b) = K[(d / 20) as usize];
    a + (b - a) * (d % 20) as f32 / 20.0
}

pub(crate) fn texel(img: &Image, u: f32, v: f32) -> [f32; 4] {
    let (x, y) = (
        (u - 0.5).clamp(0.0, img.w as f32 - 1.0),
        (v - 0.5).clamp(0.0, img.h as f32 - 1.0),
    );
    let (x0, y0) = (x as usize, y as usize);
    let (x1, y1) = (
        (x0 + 1).min(img.w as usize - 1),
        (y0 + 1).min(img.h as usize - 1),
    );
    let (fx, fy) = (x - x0 as f32, y - y0 as f32);
    let px = |xx: usize, yy: usize| {
        let p = &img.rgba[(yy * img.w as usize + xx) * 4..][..4];
        let a = p[3] as f32 / 255.0;
        [p[0] as f32 * a, p[1] as f32 * a, p[2] as f32 * a, a * 255.0]
    };
    let (a, b, c, d) = (px(x0, y0), px(x1, y0), px(x0, y1), px(x1, y1));
    let mut o = [0.0; 4];
    for k in 0..4 {
        o[k] = (a[k] * (1.0 - fx) + b[k] * fx) * (1.0 - fy) + (c[k] * (1.0 - fx) + d[k] * fx) * fy
    }
    o
}

/// Straight-alpha source-over of premultiplied colour `s` (0..255 scale) with extra opacity `a`.
pub(crate) fn over(dst: u32, rgb: [f32; 3], src_a: f32, a: f32) -> u32 {
    let k = src_a * a; // coverage 0..1
    let m = |sh: u32, s: f32| {
        let d = ((dst >> sh) & 255) as f32;
        (s * a + d * (1.0 - k)).round().clamp(0.0, 255.0) as u32
    };
    m(16, rgb[0]) << 16 | m(8, rgb[1]) << 8 | m(0, rgb[2])
}

/// Draw `sp` centred at (cx, cy); `unit` = px per 128 logical sprite px (D/128), `mult` extra scale.
pub(crate) fn blit(
    cv: &mut Canvas,
    sp: &Sp,
    cx: f32,
    cy: f32,
    unit: f32,
    mult: f32,
    tint: (u8, u8, u8),
    alpha: f32,
) {
    sprite(cv, sp, cx, cy, unit, mult, 0.0, tint, alpha, false)
}

/// `additive`: stable's additive blend (SrcAlpha/One), used by `sliderb-spec`, glows, the cursor trail.
pub(crate) fn blit_mode(
    cv: &mut Canvas,
    sp: &Sp,
    cx: f32,
    cy: f32,
    unit: f32,
    mult: f32,
    tint: (u8, u8, u8),
    alpha: f32,
    additive: bool,
) {
    sprite(cv, sp, cx, cy, unit, mult, 0.0, tint, alpha, additive)
}

/// `blit` with a rotation (radians, clockwise on screen) about the sprite centre.
pub(crate) fn blit_rot(
    cv: &mut Canvas,
    sp: &Sp,
    cx: f32,
    cy: f32,
    unit: f32,
    mult: f32,
    ang: f32,
    tint: (u8, u8, u8),
    alpha: f32,
) {
    sprite(cv, sp, cx, cy, unit, mult, ang, tint, alpha, false)
}

pub(crate) fn sprite(
    cv: &mut Canvas,
    sp: &Sp,
    cx: f32,
    cy: f32,
    unit: f32,
    mult: f32,
    ang: f32,
    tint: (u8, u8, u8),
    alpha: f32,
    additive: bool,
) {
    if alpha <= 0.0 {
        return;
    }
    let k = unit * mult / sp.scale as f32; // dest px per texel
    let (tw, th) = drawn_texels(sp);
    cv.cmds.push(Cmd::Sprite {
        img: sp.img.clone(),
        cx,
        cy,
        w: tw as f32 * k,
        h: th as f32 * k,
        ang,
        uv: [
            0.0,
            0.0,
            tw as f32 / sp.img.w as f32,
            th as f32 / sp.img.h as f32,
        ],
        tint: [tint.0, tint.1, tint.2].map(|v| v as f32 / 255.0),
        alpha,
        additive,
    });
}

/// The texels of a sprite stable draws: its size in display units is whole (texels / scale, rounded down), so an `@2x` image's odd last
/// column / row is left out (it still bleeds into the edge through the texture filter).
pub(crate) fn drawn_texels(sp: &Sp) -> (u32, u32) {
    (
        sp.img.w / sp.scale * sp.scale,
        sp.img.h / sp.scale * sp.scale,
    )
}

#[test]
fn odd_2x_sprites_leave_out_their_last_row() {
    let sp = |w, h, scale| Sp {
        img: Arc::new(Image { w, h, rgba: vec![] }),
        scale,
    };
    assert_eq!(
        (drawn_texels(&sp(280, 45, 2)), drawn_texels(&sp(140, 23, 1))),
        ((280, 44), (140, 23))
    );
}

/// Slider tick animation: (alpha, scale) at `t` for a tick at `tick`.
/// First pass appears halfway to the tick minus 2/3 preempt; later passes halfway from the pass start, 200 ms fade.
pub fn tick_anim(
    first_pass: bool,
    start: i32,
    pass_start: i32,
    tick: i32,
    preempt: i32,
    t: i32,
) -> (f32, f32) {
    let lerp = |a: f32, b: f32, t0: i32, t1: i32| {
        a + (b - a) * ((t - t0) as f32 / (t1 - t0) as f32).clamp(0.0, 1.0)
    };
    if first_pass {
        let a = (tick - start) / 2 + start - preempt * 2 / 3;
        (
            lerp(0.0, 1.0, a, a + 150),
            if t < a + 150 {
                lerp(0.5, 1.2, a, a + 150)
            } else {
                lerp(1.2, 1.0, a + 150, a + 300)
            },
        )
    } else {
        let m = pass_start + (tick - pass_start) / 2;
        (
            lerp(0.0, 1.0, m - 200, m),
            if t < m - 50 {
                lerp(0.5, 1.2, m - 200, m - 50)
            } else {
                lerp(1.2, 1.0, m - 50, m + 150)
            },
        )
    }
}

impl Scene {
    /// Follow points at `t`: between each object and the previous one unless it starts a new combo or either is a spinner,
    /// a dot every 32 osu!px from 48 px after the previous end to 32 px before the next start, at fraction f = d / dist with time
    /// T = prevEnd + f·(nextStart − prevEnd): fade in over [T − 800, T − 400], out over [T, T + 400], rotated along the line. Default skin
    /// with both asset DLLs present also scales 1.5 → 1 and moves from the point at f − 0.1 to f, ease out, over the fade-in.
    /// Returns (x, y, rotation, alpha, scale) in osu!px; `default_skin` adds the scale/move. Animated `followpoint-N` frames run from the fade-in start (the first transform).
    /// Also returns the fade-in start (animation clock).
    pub(crate) fn follow_points(
        &self,
        t: i32,
        default_skin: bool,
    ) -> Vec<(f32, f32, f32, f32, f32, i32)> {
        let mut out = vec![];
        for w in self.objs.windows(2) {
            let (p, o) = (&w[0], &w[1]);
            if o.new_combo || p.spinner || o.spinner || t < p.end - 800 || t > o.start + 400 {
                continue;
            }
            let a = p.slider.as_ref().map_or((p.x, p.y), |sl| {
                let off = p.x - sl.path[0].0;
                let e = sl.position_at(sl.end_time);
                (e.0 + off, e.1 + off)
            });
            let (dx, dy) = (o.x - a.0, o.y - a.1);
            let dist = dx.hypot(dy) as i32;
            let ang = dy.atan2(dx);
            let mut d = 48;
            while d < dist - 32 {
                let f = d as f32 / dist as f32;
                let t1 = (p.end as f32 + f * (o.start - p.end) as f32) as i32;
                let t0 = t1 - 800;
                let alpha = if t < t1 {
                    ((t - t0) as f32 / 400.0).clamp(0.0, 1.0)
                } else {
                    1.0 - ((t - t1) as f32 / 400.0).clamp(0.0, 1.0)
                };
                if alpha > 0.0 {
                    let e = if default_skin {
                        ease_out((t - t0) as f32 / 400.0)
                    } else {
                        1.0
                    };
                    let g = f - 0.1 + 0.1 * e;
                    out.push((a.0 + g * dx, a.1 + g * dy, ang, alpha, 1.5 - 0.5 * e, t0));
                }
                d += 32;
            }
        }
        out
    }

    /// The follow points at `t` (`at`: field to window px).
    pub(crate) fn draw_follow_points(
        &self,
        cv: &mut Canvas,
        sp: &Sprites,
        t: i32,
        ratio: f32,
        at: &dyn Fn(f32, f32) -> (f32, f32),
    ) {
        if sp.followpoint.is_empty() {
            return;
        }
        // animation: loops from the fade-in start, one pass per second (or skin.ini AnimationFramerate)
        let n = sp.followpoint.len();
        let delay = anim_delay(sp, n);
        for (x, y, ang, a, sc, t0) in self.follow_points(t, sp.default_skin) {
            let fp = &sp.followpoint[(((t - t0).max(0) as f64 / delay) as usize) % n];
            let (px, py) = at(x, y);
            sprite(
                cv,
                fp,
                px,
                py,
                ratio,
                0.625 * sc,
                ang,
                (255, 255, 255),
                a,
                false,
            )
        }
    }

    /// Spinners (new-style art): all sprites sit at the screen centre x, y = 248 (virtual; `29 + 219`, std play), 0.625 sprite scale.
    /// The drawn part of a slider's path at `t`: snaking grows it over [start - preempt, start - preempt*2/3];
    /// snaking out (osmium's) shrinks it from the side the ball left over the last pass
    pub(crate) fn body_path<'a>(
        &'a self,
        oi: usize,
        start: i32,
        sl: &'a osm_beatmap::slider::SliderInfo,
        t: i32,
    ) -> std::borrow::Cow<'a, [(f32, f32)]> {
        // a slider whose whole curve was cut off has no body in stable
        if sl.path.len() < 2 && sl.lazer.is_none() {
            return (&[][..]).into();
        }
        let long = self.objs[oi].long_body.as_ref();
        if self.snaked_out(oi, t) {
            // cut exactly at the ball (frozen with it at a fail), as osu!(lazer) does
            let (pass, d) = sl.ball_distance(self.judged.fail.map_or(t, |f| t.min(f)));
            if pass == sl.slides - 1 {
                if let Some(b) = long {
                    return if pass % 2 == 0 {
                        b.cut(d, b.len())
                    } else {
                        b.cut(0.0, d)
                    }
                    .into();
                }
                let len: f32 = sl
                    .path
                    .windows(2)
                    .map(|w| ((w[1].0 - w[0].0).powi(2) + (w[1].1 - w[0].1).powi(2)).sqrt())
                    .sum();
                // a forward last pass leaves the head side behind, a reversed one the end side
                return if pass % 2 == 0 {
                    slider_body::sub_path(&sl.path, d, len)
                } else {
                    slider_body::snake(&sl.path, d)
                }
                .into();
            }
        }
        let k = if self.snaking {
            ((t - (start - self.preempt)) as f32 / (self.preempt as f32 / 3.0)).min(1.0)
        } else {
            1.0
        };
        if k >= 1.0 {
            long.map_or(sl.path.as_slice(), |b| b.path()).into()
        } else if let Some(b) = long {
            b.cut(0.0, k.max(0.0) * sl.length as f32).into()
        } else {
            slider_body::snake(&sl.path, k.max(0.0) * sl.length as f32).into()
        }
    }

    /// Snaking out applies to slider `oi` at `t`: the option is on and the slider has started, as stable's ball moves whether or
    /// not the head was hit (stable has no slider head accuracy). The Lazer mod: on, as lazer has it by default, and only once the
    /// head was hit (osu!(lazer) keeps a missed head's body whole).
    fn snaked_out(&self, oi: usize, t: i32) -> bool {
        if self.objs[oi].long_body.as_ref().is_some_and(|b| b.stays()) {
            return false;
        }
        if self.mods & crate::modselect::LAZER != 0 {
            self.head_hit[oi].is_some_and(|h| h.1 && h.0 <= t)
        } else {
            self.snaking_out
                && self.objs[oi]
                    .slider
                    .as_ref()
                    .is_some_and(|sl| t >= sl.start)
        }
    }

    /// A snaked-out slider's body fades over 40 ms from a hit judgement (osu!(lazer)'s), leaving no disc at its end.
    fn snaked_out_alpha(&self, oi: usize, t: i32) -> f32 {
        match self.results[oi] {
            Some((rt, code, ..)) if code > 0 && rt <= t && self.snaked_out(oi, t) => {
                1.0 - ((t - rt) as f32 / 40.0).min(1.0)
            }
            _ => 1.0,
        }
    }

    /// With SpinnerFadePlayfield (osu! mode): the fade-in alpha of a spinner showing and not yet judged at `t` (its black strips are
    /// its first sprite); the Player hides or blackens the background behind it (`PlayBg::draw`).
    /// `fail`: the fail animation's 60 Hz ticks so far (0: not failing).
    pub fn spinner_cover(&self, t: i32, sp: &Sprites, fail: f32) -> Option<f32> {
        if self.mania.is_some() || !sp.ini.bool("SpinnerFadePlayfield", !sp.new_style()) {
            return None;
        }
        // nothing of a playfield layer under alpha 0.01 counts as visible (the layer's fade-in / completion fade, the fail fade)
        if !layer_visible(self.layers.0, fail) {
            return None;
        }
        self.objs
            .iter()
            .enumerate()
            .filter(|(_, o)| o.spinner)
            .find_map(|(i, o)| {
                // (a result time inside the spinner is a spin's, not the final one)
                strip_alpha(
                    o.start,
                    o.end,
                    self.results[i].map(|r| r.0).filter(|&j| j > o.end),
                    t,
                )
            })
    }

    pub(crate) fn draw_spinners(&self, cv: &mut Canvas, sp: &Sprites, t: i32, ratio: f32) {
        let w = cv.w;
        let Some(s) = &sp.spinner else { return };
        let (cx, cy, k) = (w as f32 / 2.0, 248.0 * ratio, 0.625);
        let tint = if self.mods & 0x3000 != 0 {
            (128, 128, 128)
        } else {
            (255, 255, 255)
        };
        let lerp = |a: f32, b: f32, t0: i32, t1: i32| {
            a + (b - a) * ((t - t0) as f32 / (t1 - t0).max(1) as f32).clamp(0.0, 1.0)
        };
        // TopLeft-origin sprite at virtual (x, y)
        let tl =
            |cv: &mut Canvas, g: &Sp, x: f32, y: f32, mult: f32, tint: (u8, u8, u8), a: f32| {
                blit(
                    cv,
                    g,
                    x * ratio + g.img.w as f32 / g.scale as f32 * mult * ratio / 2.0,
                    y * ratio + g.img.h as f32 / g.scale as f32 * mult * ratio / 2.0,
                    ratio,
                    mult,
                    tint,
                    a,
                )
            };
        for (oi, o) in self.objs.iter().enumerate().filter(|(_, o)| o.spinner) {
            let (start, end) = (o.start, o.end);
            if t < start - 400 || t > end + 300 {
                continue;
            }
            let dur = (end - start).max(1);
            let fin = lerp(0.0, 1.0, start - 400, start);
            // every sprite: fade in over the 400 ms before `start`, out over 240 ms after `end`
            let a = fin * lerp(1.0, 0.0, end, end + 240);
            let frames = &self.spins[oi];
            let cur = frames
                .partition_point(|f| f.t <= t)
                .checked_sub(1)
                .map(|i| frames[i]);
            // samples are 60 Hz judge updates: interpolate to the next one (live play: extrapolate by the velocity, at most one frame) so the spin stays smooth at any fps
            let i = frames.partition_point(|f| f.t <= t);
            let angle = match (cur, frames.get(i)) {
                // (stable's own: the angle steps at its 60 Hz updates)
                (Some(a), _) if !crate::extras::enabled() => a.angle,
                (Some(a), Some(b)) => {
                    a.angle + (b.angle - a.angle) * (t - a.t) as f64 / (b.t - a.t).max(1) as f64
                }
                (Some(a), None) if t < end => {
                    a.angle + a.vel * (t - a.t).min(17) as f64 / osm_beatmap::score::rate(self.mods)
                }
                (Some(a), None) => a.angle,
                (None, _) => 0.0,
            } as f32;
            let state_t = |st: u8| frames.iter().find(|f| f.state >= st).map(|f| f.t);
            // progress visuals only update until the spinner is cleared (state 2), then stay frozen
            let vis = match state_t(2) {
                Some(t2) if t2 <= t => frames.iter().rfind(|f| f.t < t2).copied(),
                _ => cur,
            };
            let prog = if o.req <= 0 {
                1.0
            } else {
                (vis.map_or(0.0, |f| f.rot) as f32 / o.req as f32).clamp(0.0, 1.0)
            };
            let sc = k * (0.8 + 0.2 * ease_out(prog));
            // glow: additive (3,151,255), alpha = progress, out over 240 ms after the end; each spin bonus flashes it white -> blue over 200 ms
            let glow_tint = self
                .judged
                .events
                .iter()
                .rfind(|e| {
                    e.obj == oi && e.part == judge::Part::Spin && e.code == 16384 && e.t <= t
                })
                .map_or((3, 151, 255), |e| {
                    let f = ((t - e.t) as f32 / 200.0).clamp(0.0, 1.0);
                    let mix = |w: f32, c: f32| (w + (c - w) * f) as u8;
                    (mix(255.0, 3.0), mix(255.0, 151.0), mix(255.0, 255.0))
                });
            // SpinnerFadePlayfield (skin.ini, default off for new-style skins): black strips over the top 29 and bottom 19 of the 640 field
            if sp.ini.bool("SpinnerFadePlayfield", !sp.new_style()) {
                let x0 = cx - 320.0 * ratio;
                for (y0, y1) in [(0.0, 29.0), (461.0, 480.0)] {
                    cv.rect(
                        x0,
                        y0 * ratio,
                        x0 + 640.0 * ratio,
                        y1 * ratio,
                        [0.0; 3],
                        a,
                        false,
                    )
                }
            }
            if let Some(old) = &s.old {
                // background tinted skin `SpinnerBackground` (default (100,100,100)), circle at the full spin angle (no `spinner-middle2`)
                if let Some(bg) = &old.bg {
                    blit(
                        cv,
                        bg,
                        cx,
                        cy,
                        ratio,
                        k,
                        sp.ini
                            .colour("SpinnerBackground")
                            .unwrap_or((100, 100, 100)),
                        a,
                    )
                }
                blit_rot(cv, &old.circle, cx, cy, ratio, k, angle, tint, a);
                // metre: 10 bars of 69.2 texels from the bottom; the next bar blinks on with chance (p % 10) / 10 (SpinnerNoBlink: always)
                if let Some(m) = &old.metre {
                    let p = (prog * 100.0).min(99.0);
                    // a fresh NextBool every frame, like stable's per-update draw
                    let blink = sp.ini.bool("SpinnerNoBlink", false)
                        || osm_beatmap::random::shared().next_double()
                            < ((p as i32 % 10) as f32 / 10.0) as f64;
                    let n = (p as i32 / 10 + blink as i32) as f32;
                    let (tw, th) = (m.img.w as f32, m.img.h as f32);
                    let (y0, hh) = (
                        (69.2 * (10.0 - n)).floor() * m.scale as f32,
                        (69.2 * n).floor() * m.scale as f32,
                    );
                    let hh = hh.min(th - y0);
                    if hh > 0.0 {
                        let (qw, qh) = (
                            tw / m.scale as f32 * k * ratio,
                            hh / m.scale as f32 * k * ratio,
                        );
                        let (x0, top) = (
                            (cx / ratio - 320.0) * ratio,
                            (29.0 + 43.25 * (10.0 - n)) * ratio,
                        );
                        cv.cmds.push(Cmd::Sprite {
                            img: m.img.clone(),
                            cx: x0 + qw / 2.0,
                            cy: top + qh / 2.0,
                            w: qw,
                            h: qh,
                            ang: 0.0,
                            uv: [0.0, y0 / th, 1.0, (y0 + hh) / th],
                            tint: [tint.0, tint.1, tint.2].map(|v| v as f32 / 255.0),
                            alpha: a,
                            additive: false,
                        });
                    }
                }
                if s.approach_shown && self.mods & 8 == 0 {
                    at_object_brightness(cv, |cv| {
                        blit(
                            cv,
                            &s.approach,
                            cx,
                            cy,
                            ratio,
                            k * lerp(1.86, 0.1, start, end),
                            tint,
                            a,
                        )
                    })
                }
            } else {
                if t >= start {
                    blit_mode(
                        cv,
                        &s.glow,
                        cx,
                        cy,
                        ratio,
                        sc,
                        glow_tint,
                        prog * lerp(1.0, 0.0, end, end + 240),
                        true,
                    )
                }
                blit_rot(cv, &s.bottom, cx, cy, ratio, sc, angle * 0.5 / 3.0, tint, a);
                blit_rot(cv, &s.top, cx, cy, ratio, sc, angle * 0.5, tint, a);
                // centre dot: rotates at the full spin rate (top gets 0.5 because it exists); like `spinner-middle` it is
                // created TransparentWhite, but stable's sprites take their alpha from the Fade transforms, so both show from the fade-in
                // (the middle and the approach circle at the hit object brightness, osmium's own)
                if let Some(m2) = &s.middle2 {
                    at_object_brightness(cv, |cv| {
                        blit_rot(cv, m2, cx, cy, ratio, sc, angle, tint, a)
                    })
                }
                if s.approach_shown && self.mods & 8 == 0 {
                    at_object_brightness(cv, |cv| {
                        blit(
                            cv,
                            &s.approach,
                            cx,
                            cy,
                            ratio,
                            k * lerp(1.86, 0.1, start, end),
                            tint,
                            a,
                        )
                    })
                }
                // timer ring: white, then white -> red over the spinner's duration (tinted per update from the start)
                let f = ((t - start) as f32 / dur as f32).clamp(0.0, 1.0);
                let ring = (255, (255.0 * (1.0 - f)) as u8, (255.0 * (1.0 - f)) as u8);
                at_object_brightness(cv, |cv| blit(cv, &s.middle, cx, cy, ratio, sc, ring, a));
            }
            // "spin!" hint: fades in 200 ms before start, out over 400 ms before the end, and 300 ms after the hint threshold is reached
            let spin_a = lerp(0.0, 1.0, start - 200, start)
                * lerp(1.0, 0.0, end - dur.min(400), end)
                * state_t(1).map_or(1.0, |t1| 1.0 - ((t - t1) as f32 / 300.0).clamp(0.0, 1.0));
            blit(cv, &s.spin, cx, 364.0 * ratio, ratio, k, tint, spin_a);
            // "clear": pops in when the rotation requirement is met
            if let Some(t2) = state_t(2) {
                let (e1, e2) = ((t2 + 240).min(end), (t2 + 400).min(end));
                let fade = if t < end - 50 {
                    ease_out(lerp(0.0, 1.0, t2, e2))
                } else {
                    lerp(1.0, 0.0, end - 50, end)
                };
                let scale = if t < e1 {
                    2.0 + (0.8 - 2.0) * ease_out((t - t2) as f32 / (e1 - t2).max(1) as f32)
                } else {
                    lerp(0.8, 1.0, e1, e2)
                };
                if t >= t2 {
                    blit(
                        cv,
                        &s.clear,
                        cx,
                        144.0 * ratio,
                        ratio,
                        k * scale,
                        tint,
                        fade,
                    )
                }
            }
            // rpm label + value: slide up 50 px while fading in
            let up = 50.0 * (1.0 - ease_out(fin));
            tl(cv, &s.rpm, cx / ratio - 87.0, 445.0 + up, k, tint, a);
            // (lazer truncates its)
            let lazer = self.mods & crate::modselect::LAZER != 0;
            let rpm = cur.map_or(0.0, |f| if lazer { f.rpm.trunc() } else { f.rpm.round() }) as i64;
            hud_text_a(
                cv,
                sp,
                &rpm.to_string(),
                (cx / ratio + 80.0) * ratio,
                (448.0 + up) * ratio,
                ratio,
                k * 0.9,
                true,
                tint,
                a,
            );
            // bonus score popup (1000 per extra 2 rotations): scale 2 -> 1.28, fade 1 -> 0 over 800 ms
            // one reused sprite: a newer bonus replaces the previous text
            // lazer's: 50 per bonus spin (whole spins past the required + 2, up to its most), shown on each whole spin: 2 -> 1.28 and
            // fading over 800 ms (ease out); at the most 1.4 -> 1.8 over 1000 ms (raw scale), fading over 500 ms
            if lazer {
                let k_at = frames.partition_point(|f| f.t <= t);
                let spun = (1..k_at).rev().find(|&i| {
                    frames[i].count > frames[i - 1].count && (0..1000).contains(&(t - frames[i].t))
                });
                if let Some(f) = spun.map(|i| frames[i]) {
                    let bonus = (f.count - f.bonus_from).clamp(0, f.bonus_max);
                    let dt = (t - f.t) as f32;
                    let (m, alpha) = if bonus == f.bonus_max {
                        (
                            1.4 + 0.4 * ease_out(dt / 1000.0),
                            1.0 - ease_out(dt / 500.0),
                        )
                    } else {
                        (
                            k * (2.0 + (1.28 - 2.0) * ease_out(dt / 800.0)),
                            1.0 - ease_out(dt / 800.0),
                        )
                    };
                    if bonus > 0 && alpha > 0.0 {
                        let text = (50 * bonus).to_string();
                        let gh = sp
                            .font
                            .iter()
                            .find(|(c, _)| *c == '0')
                            .map_or(0.0, |(_, g)| g.img.h as f32 / g.scale as f32)
                            * m;
                        let x = cx - hud_width(sp, &text, m) * ratio / 2.0;
                        hud_text_a(
                            cv,
                            sp,
                            &text,
                            x,
                            (328.0 - gh / 2.0) * ratio,
                            ratio,
                            m,
                            false,
                            tint,
                            alpha,
                        );
                    }
                }
            } else if let Some(e) = self.judged.events.iter().rfind(|e| {
                e.obj == oi
                    && e.part == judge::Part::Spin
                    && e.code == 16384
                    && (0..800).contains(&(t - e.t))
            }) {
                let n = frames
                    .partition_point(|f| f.t <= e.t)
                    .checked_sub(1)
                    .map_or(0, |i| frames[i].count);
                let text = (1000 * (n - (o.req + 3)) / 2).to_string();
                let m = k * (2.0 + (1.28 - 2.0) * ease_out((t - e.t) as f32 / 800.0));
                let gh = sp
                    .font
                    .iter()
                    .find(|(c, _)| *c == '0')
                    .map_or(0.0, |(_, g)| g.img.h as f32 / g.scale as f32)
                    * m;
                let x = cx - hud_width(sp, &text, m) * ratio / 2.0;
                hud_text_a(
                    cv,
                    sp,
                    &text,
                    x,
                    (328.0 - gh / 2.0) * ratio,
                    ratio,
                    m,
                    false,
                    tint,
                    1.0 - (t - e.t) as f32 / 800.0,
                );
            }
        }
    }

    /// Cursor (rotation, expand, trail): `cursor` rotates once per 10 s and expands 1 -> 1.3 over 100 ms (ease out)
    /// on a key press, back over 100 ms on release; `cursormiddle` stays put; the trail (used when `cursormiddle` exists) is additive quads every `trail_w * 0.625 * ratio / 2.5` px
    /// along the path, each fading linearly over 500 ms. Sprites are `w * 0.625 * ratio` px wide like the HUD.
    /// Bottom hit-error bar ("score meter", `ScoreMeterError`), s = cfg ScoreMeterScale. Layout in virtual px, centred at (vw/2, 480 - 6s):
    /// black strip 0.6 alpha (50-window × s wide, 12s high), 50/100/300 bands (3s high; s virtual px per 2 ms), white 1.5 px centre line, per-hit
    /// 1.875 px tick (alpha 0.4), arrow (scale 0.6s) smoothed `x = 0.8 x + 0.2 err` toward each hit over 800 ms.
    /// Ticks fade out linearly over 10000 ms, the arrow moves over 800 ms (ease out); errors are `hit time - object time` of hit circles / slider heads.
    fn draw_hit_error(
        &self,
        cv: &mut Canvas,
        sp: &Sprites,
        t: i32,
        ratio: f32,
        vw: f32,
        hits: &[(i32, f32)],
        windows: (i32, i32, i32),
    ) {
        if self.ruleset_hud_off {
            return;
        }
        let vw = crate::width_scaled(vw);
        // (Target Practice brings the error bar when the option shows no meter)
        let style = if self.score_meter == 1 || (self.catch.is_some() && self.score_meter != 0) {
            1
        } else if self.target.is_some() {
            2
        } else {
            self.score_meter
        };
        // lazer layouts: a `BarHitErrorMeter` is this bar, a `ColourHitErrorMeter` the colour meter, whatever the option says (catch has
        // only the colour one). Lazer's meters stand upright, early at the top: the bar's box is it turned a quarter left.
        // (sizes in lazer units without the meter scale option: a layout's scale stands for it, like lazer's)
        let s = self.score_meter_scale;
        let k = 0.625 * ratio * s;
        let upright = |centre: (f32, f32), len: f32, thick: f32| {
            (
                Native {
                    at: (
                        centre.0 * ratio - len * 1.6 * k / 2.0,
                        centre.1 * ratio + thick * 1.6 * k / 2.0,
                    ),
                    k,
                    rot: -std::f32::consts::FRAC_PI_2,
                },
                Bounds::new(thick * 1.6, len * 1.6),
            )
        };
        let colour_places: Vec<Place> = self
            .places(sp, Hud::ErrorColour)
            .into_iter()
            .filter(|p| *p != Place::Native || style == 1)
            .collect();
        if !colour_places.is_empty() {
            let from = cv.cmds.len();
            self.draw_colour_meter(cv, t, ratio, vw);
            let width = (vw as i32 / 3) as f32 * s;
            let (n, b) = upright(
                (vw / 2.0, 480.0 - (9.0 * s + 1.0) / 2.0),
                width / s,
                (9.0 * s + 1.0) / s,
            );
            hud_layout::place(cv, from, &colour_places, n, b);
        }
        let bar_places: Vec<Place> = if self.catch.is_some() {
            vec![]
        } else {
            self.places(sp, Hud::ErrorBar)
                .into_iter()
                .filter(|p| *p != Place::Native || style == 2)
                .collect()
        };
        // lazer's `LegacyBarHitErrorMeter` is this bar lying flat
        let flat_places: Vec<Place> = if self.catch.is_some() {
            vec![]
        } else {
            self.places(sp, Hud::ErrorBarLegacy)
                .into_iter()
                .filter(|p| *p != Place::Native)
                .collect()
        };
        let (centre, len) = (((vw / 2.0).floor(), 480.0 - 6.0 * s), windows.2 as f32);
        let (native_bar, lazer_bar): (Vec<Place>, Vec<Place>) =
            bar_places.into_iter().partition(|p| *p == Place::Native);
        if !native_bar.is_empty() {
            self.draw_error_bar(cv, sp, t, ratio, vw, hits, windows, false)
        }
        // lazer's upright bar meter is always on screen and 200 units long: stable's bar, shown from the start, fitted to that length
        if !lazer_bar.is_empty() {
            let from = cv.cmds.len();
            self.draw_error_bar(cv, sp, t, ratio, vw, hits, windows, true);
            let (len_px, thick_px) = (len * s * ratio, 12.0 * s * ratio);
            let k = len_px / 200.0;
            let n = Native {
                at: (
                    centre.0 * ratio - len_px / 2.0,
                    centre.1 * ratio + thick_px / 2.0,
                ),
                k,
                rot: -std::f32::consts::FRAC_PI_2,
            };
            hud_layout::place(cv, from, &lazer_bar, n, Bounds::new(thick_px / k, 200.0));
        }
        if !flat_places.is_empty() {
            let from = cv.cmds.len();
            self.draw_error_bar(cv, sp, t, ratio, vw, hits, windows, false);
            let n = Native {
                at: (
                    centre.0 * ratio - len * 1.6 * k / 2.0,
                    centre.1 * ratio - 12.0 * 1.6 * k / 2.0,
                ),
                k,
                rot: 0.0,
            };
            hud_layout::place(
                cv,
                from,
                &flat_places,
                n,
                Bounds::new(len * 1.6, 12.0 * 1.6),
            );
        }
    }

    /// `always`: shown at full alpha from the start, not only for 4 s after a hit (lazer's meters)
    fn draw_error_bar(
        &self,
        cv: &mut Canvas,
        sp: &Sprites,
        t: i32,
        ratio: f32,
        vw: f32,
        hits: &[(i32, f32)],
        windows: (i32, i32, i32),
        always: bool,
    ) {
        let last = match hits.last() {
            Some(&(l, _)) => l,
            None if always => t,
            None => return,
        };
        let (alpha, dark) = if always {
            (1.0, 1.0)
        } else {
            meter_alpha(t, last)
        };
        if alpha <= 0.0 {
            return;
        }
        let s = self.score_meter_scale;
        let (w300, w100, w50) = (windows.0 as f32, windows.1 as f32, windows.2 as f32);
        let (cx, cy) = ((vw / 2.0).floor(), 480.0 - 6.0 * s);
        let rect = |cv: &mut Canvas, x: f32, wd: f32, ht: f32, c: (u8, u8, u8), a: f32| {
            cv.rect(
                (x - wd / 2.0) * ratio,
                (cy - ht / 2.0) * ratio,
                (x + wd / 2.0) * ratio,
                (cy + ht / 2.0) * ratio,
                [c.0 as f32 * dark, c.1 as f32 * dark, c.2 as f32 * dark],
                a * alpha,
                false,
            )
        };
        let band = |e: f32| {
            if e < w300 {
                (50, 188, 231)
            } else if e < w100 {
                (87, 227, 19)
            } else {
                (218, 174, 70)
            }
        };
        // Target Practice's meter adds a taller panel (0.4) under the bar's own; its target and hit marks are gamefield sprites in a
        // manager with no gamefield scale, so stable draws them at size 0
        if self.target.is_some() {
            rect(cv, cx, w50 * s, 72.0 * s, (0, 0, 0), 0.4)
        }
        rect(cv, cx, w50 * s, 12.0 * s, (0, 0, 0), 0.6);
        rect(cv, cx, w50 * s, 3.0 * s, band(w50), 1.0);
        rect(cv, cx, w100 * s, 3.0 * s, band(w100 - 1.0), 1.0);
        rect(cv, cx, w300 * s, 3.0 * s, band(0.0), 1.0);
        rect(cv, cx, 1.5, 12.0 * s, (255, 255, 255), 1.0);
        let off = |e: f32| e.clamp(-w50, w50) / w50 * (w50 * s / 2.0);
        let (mut prev, mut cur, mut since) = (0.0f32, 0.0f32, i32::MIN / 2);
        for &(ht, e) in hits {
            (prev, cur, since) = (cur, cur * 0.8 + off(e) * 0.2, ht);
            if t - ht < 10000 {
                rect(
                    cv,
                    cx + off(e),
                    1.875,
                    12.0 * s,
                    band(e.abs().min(w50)),
                    0.4 * (1.0 - (t - ht) as f32 / 10000.0),
                )
            }
        }
        if let Some(a) = &sp.rate_arrow {
            let x = prev + (cur - prev) * ease_out((t - since) as f32 / 800.0);
            let (m, ah) = (
                0.6 * s * 0.625,
                a.img.h as f32 / a.scale as f32 * 0.6 * s * 0.625,
            );
            let k = (255.0 * dark) as u8;
            blit(
                cv,
                a,
                (cx + x) * ratio,
                (cy - 3.0 - ah / 2.0) * ratio,
                ratio,
                m,
                (k, k, k),
                alpha,
            );
        }
    }

    /// The Colour score meter (`ScoreMeterColour`, mania `ScoreMeterColourMania`), s = cfg ScoreMeterScale: a black strip (alpha 0.6)
    /// (vw / 3)·s wide and 9s + 1 high, bottom centre, holding n = width / (9s + 1) black squares 9s wide spread evenly from its left. Every
    /// score change shows the meter; one with a result (a hit's 300 / 100 / 50 or mania judgement, a miss of any kind in red) dims every square
    /// by 0.08 alpha and lights the next one (wrapping) in that result's colour at alpha 1. Mania hold breaks are left out entirely.
    fn draw_colour_meter(&self, cv: &mut Canvas, t: i32, ratio: f32, vw: f32) {
        let s = self.score_meter_scale;
        let mania = self.mania.is_some();
        let width = (vw as i32 / 3) as f32 * s;
        let icon = 9.0 * s;
        let n = ((width / (icon + 1.0)) as usize).max(1);
        let gap = if n > 1 {
            (width - n as f32 * icon - (n - 1) as f32) / (n - 1) as f32
        } else {
            0.0
        };
        // the last n results set every square (each was lit by one of them, then dimmed by the ones after), so only those are replayed,
        // from the square the n-th last one lit
        let m = &self.ev.meter;
        let k = m.partition_point(|r| r.0 <= t);
        let from = k.saturating_sub(n);
        let (mut alpha, mut colour, mut next) = (vec![1.0f32; n], vec![[0u8; 3]; n], from % n);
        for &(_, c) in &m[from..k] {
            if next >= n {
                next = 0
            }
            for a in &mut alpha {
                *a -= 0.08
            }
            (colour[next], alpha[next]) = (c, 1.0);
            next += 1;
        }
        // the meter shows from the last score change of any kind
        let ev = &self.judged.events;
        let Some(last) = ev[..ev.partition_point(|e| e.t <= t)]
            .iter()
            .rev()
            .find(|e| e.code != 0 && !(mania && e.code == osm_beatmap::mania::judge::HOLD_BREAK))
            .map(|e| e.t)
        else {
            return;
        };
        let (shown, dark) = meter_alpha(t, last);
        if shown <= 0.0 {
            return;
        }
        let x0 = (vw - width) / 2.0;
        cv.rect(
            x0 * ratio,
            (480.0 - icon - 1.0) * ratio,
            (x0 + width) * ratio,
            480.0 * ratio,
            [0.0; 3],
            0.6 * shown,
            false,
        );
        for i in 0..n {
            let x = x0 + i as f32 * (icon + 1.0 + gap);
            let c = colour[i].map(|v| v as f32 * dark);
            cv.rect(
                x * ratio,
                (480.0 - icon) * ratio,
                (x + icon) * ratio,
                480.0 * ratio,
                c,
                alpha[i].clamp(0.0, 1.0) * shown,
                false,
            );
        }
    }

    /// HP gains up to `t` (with a positive increase), latest first: (time, HP after it).
    fn hp_gains(&self, t: i32) -> impl Iterator<Item = (i32, f64)> + '_ {
        let g = &self.ev.gains;
        g[..g.partition_point(|g| g.0 <= t)].iter().rev().copied()
    }

    /// The events at `t` and in the `span` ms before it (`t - span < e.t <= t`).
    fn recent_events(&self, t: i32, span: i32) -> &[judge::Event] {
        let ev = &self.judged.events;
        &ev[ev.partition_point(|e| e.t <= t - span)..ev.partition_point(|e| e.t <= t)]
    }

    /// Combo colour: the beatmap's when it has `[Colours]` combos, else the skin's (as in the Beatmap class).
    /// stable's combo colour: the beatmap's Combo1-8 when it has a `[Colours]` section and beatmap skins are used, else the
    /// skin's; colour skips only with beatmap skins; no colours at all leaves the circles white
    /// An object's pre-hit dim (`dimmed`; Target Practice's circles: `dim_between` at 0.45 over the 96 ms ending a beat before their time).
    fn obj_dim(&self, oi: usize, c: (u8, u8, u8), white: bool, t: i32) -> (u8, u8, u8) {
        let start = self.objs[oi].start;
        match &self.target {
            Some(beats) => {
                dim_between(c, white, 0.45, start - beats[oi] - 96, start - beats[oi], t)
            }
            None => dimmed(c, white, start, t),
        }
    }

    pub(crate) fn col(&self, o: &Obj, sp: &Sprites) -> (u8, u8, u8) {
        // (a tag play: another player's objects grey, the own ones in the match's tag colour)
        if let Some(g) = &self.tag {
            let from = self.objs.partition_point(|x| x.start < o.start);
            let ix = (from..self.objs.len()).find(|&i| std::ptr::eq(&self.objs[i], o));
            if let Some(c) = ix.and_then(|i| g.colours.get(i).copied().flatten()) {
                return c;
            }
        }
        crate::combo_colour(
            if self.beatmap_skin {
                o.combo_ix
            } else {
                o.combo_ix_plain
            },
            self.beatmap_skin && self.bm_colours,
            &self.bm_combo,
            sp,
        )
    }

    /// Slider track colour: SliderTrackOverride (beatmap, then skin) when set, else the combo colour.
    pub(crate) fn track(&self, o: &Obj, sp: &Sprites) -> [u8; 3] {
        let c = self
            .bm_track
            .filter(|_| self.beatmap_skin)
            .or(sp.track)
            .unwrap_or_else(|| self.col(o, sp));
        [c.0, c.1, c.2]
    }

    /// SliderBorder: the beatmap's, else the skin's.
    pub(crate) fn border(&self, sp: &Sprites) -> [u8; 3] {
        let c = self
            .bm_border
            .filter(|_| self.beatmap_skin)
            .unwrap_or(sp.border);
        [c.0, c.1, c.2]
    }

    fn draw_cursor(
        &self,
        cv: &mut Canvas,
        sp: &Sprites,
        t: i32,
        ratio: f32,
        at: impl Fn(f32, f32) -> (f32, f32),
    ) {
        let (inp, t, frac) = self.cursor_inputs(t);
        let grey = self
            .tag
            .as_ref()
            .zip(self.clock.as_ref())
            .map_or(0, |(g, c)| g.cursor(c.1).to_bits());
        CURSOR_GREY.store(grey, std::sync::atomic::Ordering::Relaxed);
        draw_cursor_frac(
            cv,
            sp,
            &inp,
            t,
            frac,
            self.cursor_smooth,
            ratio,
            at,
            1.0,
            f64::NEG_INFINITY..f64::INFINITY,
        );
        CURSOR_GREY.store(0, std::sync::atomic::Ordering::Relaxed);
    }

    /// The cursor's recent frames and the time to draw them at on the game clock (stable fades the trail and runs the expand on game
    /// time, so DT / HT don't speed them up or slow them down); song time without a clock.
    /// The third value: the clock's fraction of a ms past that time, with `cursor_sub_ms` (else 0: whole ms, as stable's clock).
    fn cursor_inputs(&self, t: i32) -> (std::borrow::Cow<'_, [judge::Input]>, i32, f32) {
        // (a tag play's cursor is the mouse's, also while the Autoplay stream plays)
        let mouse = self
            .tag
            .as_ref()
            .map(|g| g.live.lock().unwrap().cursor.clone());
        let Some((gc, now)) = &self.clock else {
            return (
                mouse.map_or_else(|| (&self.judged.inputs[..]).into(), Into::into),
                t,
                0.0,
            );
        };
        let inp = mouse.as_deref().unwrap_or(&self.judged.inputs);
        // the trail's 500 ms and the expand's look-back (1000 + 200 ms) of game time, and the frame before
        let from = inp
            .partition_point(|i| i.t < gc.song_at(now - 1500.0))
            .saturating_sub(1);
        // (and the next one: a replay's cursor is between two frames; a smoothed path needs the one after too)
        let upto = (inp.partition_point(|i| i.t <= t) + if self.cursor_smooth { 2 } else { 1 })
            .min(inp.len());
        // song time can trail the game clock's look-back (the fail slow-down, end of play): keep at least the cursor's frame
        let from = from.min(upto.saturating_sub(1));
        let frac = if self.cursor_sub_ms {
            (now - now.round()) as f32
        } else {
            0.0
        };
        (
            inp[from..upto]
                .iter()
                .map(|i| judge::Input {
                    t: gc.game_at(i.t).round() as i32,
                    ..*i
                })
                .collect(),
            now.round() as i32,
            frac,
        )
    }

    pub fn render_skinned(&self, t: i32, w: usize, h: usize, sp: &Sprites) -> Vec<u32> {
        self.draw_skinned(t, w, h, sp).raster()
    }

    /// Draw list for the frame at song time `t` (execute with `Canvas::raster` or the GPU backend).
    pub fn draw_skinned(&self, t: i32, w: usize, h: usize, sp: &Sprites) -> Canvas {
        self.draw_skinned_failing(t, w, h, sp, 0.0)
    }

    /// `draw_skinned` `fail` 60 Hz ticks (fractional) into the fail animation (0: not failing), see `fail_fx`.
    pub fn draw_skinned_failing(
        &self,
        t: i32,
        w: usize,
        h: usize,
        sp: &Sprites,
        fail: f32,
    ) -> Canvas {
        if let Some(m) = &self.mania {
            return self.draw_mania(m, t, w, h, sp, fail);
        }
        let mut cv = Canvas::new(w, h, BG);
        let ratio = h as f32 / 480.0;
        // (stable's playfield sits 16 up only in osu! mode: catch's is lower)
        let (ox, oy) = (
            (w as f32 - 512.0 * ratio) / 2.0,
            (h as f32 - 384.0 * ratio) / 4.0 * 3.0
                - if self.catch.is_some() {
                    0.0
                } else {
                    16.0 * ratio
                },
        );
        let rad = self.radius * ratio; // logical radius * ratio = D/2 (incl. the 1.00041 factor)
        let unit = rad * 2.0 / 128.0;
        let at = |x: f32, y: f32| (ox + x * ratio, oy + y * ratio);
        // taiko: the scrolling banner under everything else of the play
        if let Some(ts) = &self.taiko {
            self.draw_taiko_banner(&mut cv, ts, t, w, h)
        }
        if self.catch.is_none() && self.taiko.is_none() {
            self.draw_spinners(&mut cv, sp, t, ratio)
        }
        // draw-list ranges for the fail animation: hit-object sprites fall + fade, other playfield sprites only fade
        // (range, spin seed: the object index, None = from the sprite's position, for sprites that never move)
        let mut fall: Vec<(std::ops::Range<usize>, Option<u32>, f32)> =
            vec![(0..cv.cmds.len(), None, 0.0)];
        let stars = cv.cmds.len();
        let hidden = self.mods & 8 != 0;
        let lerp = |a: f32, b: f32, t0: i32, t1: i32| {
            a + (b - a) * ((t - t0) as f32 / (t1 - t0).max(1) as f32).clamp(0.0, 1.0)
        };
        self.draw_kiai_fountains(&mut cv, sp, t, ratio);
        // combo bursts: the stars (with the kiai stars) and, with the ComboBurst option, the `comboburst` sprite (Player's layer, depth 1, drawn here
        // under the objects: the layer order was not traced). Frames cycle in order, or with skin.ini ComboBurstRandom a random one each time
        // (stable's RNG)
        let vw = w as f32 / ratio;
        // cursor smoke: same layer, depth 0 (under the burst's 1); window px, scale 0.5 at the 0.625 sprite rule
        let smoke_from = cv.cmds.len();
        // only osu!'s ruleset draws it (taiko / catch replays still record the key)
        if let Some(s) = sp
            .smoke
            .as_ref()
            .filter(|_| self.catch.is_none() && self.taiko.is_none())
        {
            let fallback;
            let (clock, now) = match &self.clock {
                Some((c, now)) => (c, *now),
                None => {
                    fallback = GameClock::song_rate(self.mods);
                    (&fallback, fallback.game_at(t))
                }
            };
            // per quad: rotation NextSingle(10), turn NextSingle(-0.25, 0.25)
            let turn = |k| {
                let d = self.draws.get(Fx::Smoke, k, |r| {
                    vec![r.next_double() as f32 * 10.0, r.next_single(-0.25, 0.25)]
                });
                (d[0], d[1])
            };
            for (x, y, rot, a) in smoke(
                &self.judged.inputs,
                self.smoke_last,
                clock,
                now,
                (s.img.w / s.scale) as f32,
                ratio,
                at,
                &turn,
            ) {
                sprite(
                    &mut cv,
                    s,
                    x,
                    y,
                    ratio,
                    0.625 * 0.5,
                    rot,
                    (255, 255, 255),
                    a,
                    true,
                )
            }
        }
        let smoke_end = cv.cmds.len();
        for (n, &(s, combo)) in self.combo_bursts().iter().enumerate().filter(|(_, b)| {
            (b.0..b.0 + if self.taiko.is_some() { 1900 } else { 1200 }).contains(&t)
        }) {
            let bursts = self
                .catch
                .as_ref()
                .map_or(&sp.bursts, |c| &c.sprites.bursts);
            let len = bursts.len().max(1);
            let random = sp
                .ini
                .bool("ComboBurstRandom", false)
                .then_some(bursts.len());
            let d = self.draws.combo(n as u64, || {
                ComboDraws::draw(&mut osm_beatmap::random::shared(), combo, random)
            });
            if let Some(star) = &sp.star2 {
                for (k, (x, y, sc, _, rot)) in burst_stars(&d, vw, t, s) {
                    let life = d.stars[k].0;
                    let a = self.completion_alpha(t, s, |t| {
                        if ((t - s) as f32) < life {
                            1.0 - ease_out((t - s) as f32 / life)
                        } else {
                            0.0
                        }
                    });
                    sprite(
                        &mut cv,
                        star,
                        x * ratio,
                        y * ratio,
                        ratio,
                        0.625 * sc,
                        rot,
                        (255, 255, 255),
                        a,
                        false,
                    )
                }
            }
            // taiko: its own burst, `taiko-flower-group` frames in turn, rising out of the drum (BottomCentre at (54, 141)): fading in over
            // 200 ms, growing 0.6 → 1 over 800 (ease out), fading out over [1600, 1900] (ease in)
            if let Some(ts) = self.taiko.as_ref().filter(|_| self.combo_burst) {
                let fl = &ts.sprites.flower;
                if let Some(f) = fl.get(n % fl.len().max(1)) {
                    let dt = (t - s) as f32;
                    let sc = 0.6 + 0.4 * ease_out(dt / 800.0);
                    let a = if dt < 200.0 {
                        dt / 200.0
                    } else if dt < 1600.0 {
                        1.0
                    } else {
                        1.0 - ((dt - 1600.0) / 300.0).clamp(0.0, 1.0).powi(2)
                    };
                    let (fw, fh) = (
                        (f.img.w / f.scale) as f32 * 0.625 * sc,
                        (f.img.h / f.scale) as f32 * 0.625 * sc,
                    );
                    sprite(
                        &mut cv,
                        f,
                        54.0 * ratio,
                        (141.0 - fh / 2.0) * ratio,
                        ratio,
                        0.625 * sc,
                        0.0,
                        (255, 255, 255),
                        a.max(0.0),
                        false,
                    );
                    let _ = fw;
                }
                continue;
            }
            let pick = d.pick.unwrap_or(n % len);
            let Some(b) = bursts.get(pick).filter(|_| self.combo_burst) else {
                continue;
            };
            let (bw, bh) = (
                b.img.w as f32 / b.scale as f32 * 0.625,
                b.img.h as f32 / b.scale as f32 * 0.625,
            );
            if let Some((x, a, flip)) = burst_frame(d.right, t - s, bw, vw) {
                cv.cmds.push(Cmd::Sprite {
                    img: b.img.clone(),
                    cx: (x + bw / 2.0) * ratio,
                    cy: (480.0 - bh / 2.0) * ratio,
                    w: bw * ratio,
                    h: bh * ratio,
                    ang: 0.0,
                    uv: if flip {
                        [1.0, 0.0, 0.0, 1.0]
                    } else {
                        [0.0, 0.0, 1.0, 1.0]
                    },
                    tint: [1.0; 3],
                    alpha: a,
                    additive: false,
                });
            }
        }
        cv.bursts = stars..cv.cmds.len();
        // the countdown (field 10, the Player's below-hit-objects layer)
        if let Some(c) = &self.countdown {
            c.draw(&mut cv, &sp.countdown, sp.new_style(), t)
        }
        let fade_from = cv.cmds.len();
        if let Some(cs) = &self.catch {
            self.draw_catch(
                &mut cv,
                cs,
                sp.lighting.as_ref(),
                t,
                ratio,
                &at,
                &mut fall,
                fail,
            )
        } else if let Some(ts) = &self.taiko {
            self.draw_taiko(&mut cv, ts, sp, t, w, h, &mut fall)
        } else {
            // follow points (depth 0 in the playfield, added at load: under the lighting and the objects)
            self.draw_follow_points(&mut cv, sp, t, ratio, &at);
            // hit lighting (depth 0 in the playfield: under the objects), on every non-miss circle / slider-end / spinner result, combo colour, additive;
            // spin ticks/bonuses (4096/8192/16384) skip the judgement handler that spawns it, so they get none
            if let Some(l) = sp.lighting.as_ref().filter(|_| self.hit_lighting) {
                for e in self.recent_events(t, 1400).iter().filter(|e| {
                    (256..=1028).contains(&e.code)
                        && matches!(
                            e.part,
                            judge::Part::Circle
                                | judge::Part::Head
                                | judge::Part::Final
                                | judge::Part::Spin
                        )
                }) {
                    if !(0..1400).contains(&(t - e.t)) {
                        continue;
                    }
                    let (a, sc) = hit_lighting_frame(
                        t - e.t,
                        self.kiai_at(e.t) && !self.my_pc_sucks,
                        sp.new_style(),
                    );
                    let (lx, ly) = at(e.pos.0, e.pos.1);
                    sprite(
                        &mut cv,
                        l,
                        lx,
                        ly,
                        ratio,
                        0.625 * sc,
                        0.0,
                        self.col(&self.objs[e.obj], sp),
                        a,
                        true,
                    );
                }
            }
            // judgement particles (std, no Cinema, depth 0 like the lighting), white, additive
            for e in self.recent_events(t, 1200).iter().filter(|e| {
                (256..=1028).contains(&e.code)
                    && matches!(
                        e.part,
                        judge::Part::Circle
                            | judge::Part::Head
                            | judge::Part::Final
                            | judge::Part::Spin
                    )
            }) {
                let age = t - e.t;
                if !(0..1200).contains(&age) {
                    continue;
                }
                let Some(p) = sp
                    .particles
                    .iter()
                    .find(|(n, _)| *n == judgement_score(e.code))
                    .map(|(_, s)| s)
                else {
                    continue;
                };
                let (px, py) = at(e.pos.0, e.pos.1);
                let k = ratio * 0.625 / p.scale as f32;
                let d = self.draws.get(
                    Fx::Particles,
                    (e.t as u32 as u64) << 32 | e.obj as u64,
                    particle_draws,
                );
                for (dx, dy, a) in particle_burst(&d, age) {
                    sprite(
                        &mut cv,
                        p,
                        px + dx * k,
                        py + dy * k,
                        ratio,
                        0.625,
                        0.0,
                        (255, 255, 255),
                        a,
                        true,
                    )
                }
            }
            // kiai beat flash (on each beat event while in kiai): for every visible, not yet judged object a `lighting` (scale 1.2,
            // combo colour, additive, depth 0) fading 0 -> 0.5 over 50 ms then -> 0 at 2n, and an additive copy of its first sprite (circle / slider body; depth
            // +0.1: over the objects, drawn below) tinted combo colour + max(25, 300-R-G-B) fading 0.3·alpha -> 0 over n; n = min(0.75 beat / rate, time to the end).
            // Spinners get none (stable's spinner has no first sprite and draws no lighting for it).
            let mut flashes = vec![];
            for &(b, len) in crate::beats_on(&self.kiai_beats, self.kiai_longest, t)
                .iter()
                .filter(|&&(b, len)| t >= b && t < b + 2 * len.max(25))
            {
                for (oi, o) in self.objs.iter().enumerate() {
                    if o.spinner
                        || b < o.start - self.preempt
                        || self.results[oi].is_some_and(|r| r.0 <= b)
                    {
                        continue;
                    }
                    let n = len.min(o.end - b);
                    if n < 0 {
                        continue;
                    }
                    if let Some(l) = sp.lighting.as_ref().filter(|_| self.hit_lighting) {
                        let a = if t < b + 50 {
                            lerp(0.0, 0.5, b, b + 50)
                        } else {
                            lerp(0.5, 0.0, b + 50, b + 2 * n)
                        };
                        let (lx, ly) = at(o.x, o.y);
                        sprite(
                            &mut cv,
                            l,
                            lx,
                            ly,
                            ratio,
                            0.625 * 1.2,
                            0.0,
                            self.col(o, sp),
                            a,
                            true,
                        );
                    }
                    if t < b + n {
                        flashes.push((oi, b, n))
                    }
                }
            }
            let mut approaches = Vec::new();
            // the fail animation's ticks take the hit-object manager's range at each tick's song time: an object comes in once the one
            // before it starts within the preempt (the range runs one object past the window), and counts its ticks from there
            let fail_ticks = match self
                .judged
                .fail
                .filter(|_| fail > 0.0 && self.catch.is_none() && self.taiko.is_none())
            {
                Some(f) => self.draws.fail_tick_times(f, t, fail),
                None => vec![],
            };
            let fail_skip = |oi: usize| {
                if oi == 0 || fail_ticks.is_empty() {
                    0.0
                } else {
                    fail_ticks.partition_point(|&tk| tk < self.objs[oi - 1].start - self.preempt)
                        as f32
                }
            };
            // brighter objects: their highlights from here to the judgements
            if let Some(k) = object_boost() {
                cv.cmds.push(Cmd::Boost(k))
            }
            // objects that all ended over a second (plus the 50 window) before `t` have played out: start after them
            let first = self
                .end_max
                .partition_point(|&e| e + self.windows.2 + 1000 < t);
            for (oi, o) in self.objs.iter().enumerate().skip(first).rev() {
                if o.spinner {
                    continue;
                }
                if let Some(l) = fall.last_mut().filter(|l| l.1.is_some()) {
                    l.0.end = cv.cmds.len()
                }
                fall.push((cv.cmds.len()..cv.cmds.len(), Some(oi as u32), fail_skip(oi)));
                let plain = o.slider.is_none() && o.end == o.start;
                // stable hit anim: 240 ms, circle+overlay scale 1->1.4 (ease out), number 0.8->1.12, all fade 1->0. Assumes every circle is hit on time.
                let fade_out = if plain { 240 } else { 200 };
                // result known at `t` (replay-driven): hit -> hit anim from the hit time; unhit -> scheduled fade over [start+w100, start+w50]
                let hit_t = self.results[oi]
                    .filter(|r| r.0 <= t && r.1 > 0)
                    .map(|r| r.0);
                if t < o.start - self.preempt {
                    continue;
                }
                if self.target.is_some() {
                    let arm = self.results[oi]
                        .filter(|r| r.0 <= t)
                        .map(|r| (r.0, r.1 > 0));
                    if let Some((a, sc)) = hitcircle::target_frame(
                        o.start,
                        self.preempt,
                        hidden,
                        (self.windows.1, self.windows.2),
                        arm,
                        t,
                    ) {
                        let (cx, cy) = at(o.x, o.y);
                        // (no number, no approach circle; the overlay over the circle)
                        blit(
                            &mut cv,
                            &sp.target.0,
                            cx,
                            cy,
                            unit,
                            sc,
                            self.obj_dim(oi, self.col(o, sp), false, t),
                            a,
                        );
                        if let Some(ov) = &sp.target.1 {
                            blit(
                                &mut cv,
                                ov,
                                cx,
                                cy,
                                unit,
                                sc,
                                self.obj_dim(oi, (255, 255, 255), true, t),
                                a,
                            )
                        }
                    }
                    continue;
                }
                // a slider's head circle plays the circle hit animation from the time it was hit
                let head_ev = self.head_hit[oi].filter(|h| h.0 <= t);
                let head_t = head_ev.filter(|h| h.1).map(|h| h.0);
                // (lazer's: a circle or slider head stays as it is until it is judged, then a miss fades out over 100 ms; stable's fades
                // over its last hit window and a miss takes 60 ms)
                let lazer = self.mods & crate::modselect::LAZER != 0;
                let miss_fade = if lazer { 100 } else { 60 };
                if plain {
                    if hit_t.map_or(
                        t > o.start + self.windows.2 + if lazer { 101 } else { 60 },
                        |rt| t > rt + fade_out || instafade(),
                    ) {
                        continue;
                    }
                } else if t > o.end + 240 {
                    continue;
                }
                let fb = hitcircle::circle_frame(o.start, self.preempt, false, t);
                let f = hitcircle::circle_frame(o.start, self.preempt, hidden, t);
                let hp = match (plain, hit_t) {
                    (true, Some(rt)) => (t - rt).max(0) as f32 / fade_out as f32,
                    (true, None) => 0.0,
                    _ => {
                        if t > o.end {
                            (t - o.end) as f32 / fade_out as f32
                        } else {
                            0.0
                        }
                    }
                };
                let unhit_at = |x: i32| {
                    if lazer {
                        1.0
                    } else {
                        1.0 - ((x - (o.start + self.windows.1)) as f32
                            / (self.windows.2 - self.windows.1).max(1) as f32)
                            .clamp(0.0, 1.0)
                    }
                };
                let unhit = if plain && hit_t.is_none() {
                    unhit_at(t)
                } else {
                    1.0
                };
                // the circle's (or slider head's) judgement so far: (time, hit). A click too early is a miss at the click. Stable then adds a
                // fade from that time, but a sprite's first active fade wins, so the fade-in runs to its end before the new fade shows.
                // Hidden: the sprites are dropped once their fade-out has ended, so a later hit shows nothing
                let arm = if plain {
                    self.results[oi]
                        .filter(|r| r.0 <= t)
                        .map(|r| (r.0, r.1 > 0))
                } else {
                    head_ev
                };
                let fade_in_end = if hidden {
                    o.start - (self.preempt as f64 * 0.6) as i32
                } else {
                    o.start - self.preempt + 400
                };
                let armed = |e: i32, from: f32, len: i32| {
                    if hidden && e > o.start - (self.preempt as f64 * 0.3) as i32 {
                        0.0
                    } else {
                        hitcircle::armed_alpha(
                            fade_in_end,
                            lerp(0.0, 1.0, o.start - self.preempt, fade_in_end),
                            e,
                            from,
                            len,
                            t,
                        )
                    }
                };
                // the alpha the sprites had when judged: where a miss fades from (0 under Hidden), and an old-layout number's hit fade
                let pre = |e: i32| {
                    hitcircle::circle_frame(o.start, self.preempt, hidden, e).body_alpha
                        * if plain { unhit_at(e) } else { 1.0 }
                };
                let miss_from = |e: i32| if hidden { 0.0 } else { pre(e) };
                let out = 1.0 - hp;
                let (cs, ns) = if plain {
                    let e = 1.0 - (1.0 - hp) * (1.0 - hp);
                    (1.0 + 0.4 * e, 0.8 + 0.32 * e)
                } else {
                    (1.0, 0.8)
                };
                let alpha = match arm {
                    Some((e, true)) if plain => armed(e, 1.0, 240),
                    Some((e, false)) if plain => armed(e, miss_from(e), miss_fade),
                    _ => f.body_alpha * out.max(0.0) * unhit,
                };
                // slider body/tail: own fade (fade-in 400 ms from approach start; Hidden: then fades out linearly to the end, ease-out) --
                let rest = if o.slider.is_some() && hidden {
                    let t1 = o.start - self.preempt + 400;
                    1.0 - ease_out((t - t1) as f32 / (o.end - t1).max(1) as f32)
                } else {
                    1.0
                } * out.max(0.0);
                let body_a = fb.body_alpha * rest;
                let (cx, cy) = at(
                    o.x + if plain {
                        shake_x(&self.judged.shakes, oi, t)
                    } else {
                        0.0
                    },
                    o.y,
                );
                if let Some(sl) = &o.slider {
                    let off = o.x - sl.path[0].0; // stack offset
                    let body = self.body_path(oi, o.start, sl, t);
                    let path: Vec<(f32, f32)> =
                        body.iter().map(|&(x, y)| at(x + off, y + off)).collect();
                    let tex = slider_body::gradient(self.track(o, sp), self.border(sp), rad);
                    let g = dimmed((255, 255, 255), true, o.start, t).0 as f32 / 255.0;
                    cv.cmds.push(Cmd::Body {
                        path,
                        radius: rad,
                        tex: Box::new(tex),
                        alpha: body_a * self.snaked_out_alpha(oi, t),
                        tint: [g; 3],
                        additive: false,
                    });
                    let span = (sl.end_time - sl.start) as f32 / sl.slides as f32;
                    // end/repeat circle of pass r (it stays at the path's real end while the
                    // body snakes): the first appears once the
                    // snake is done (start - preempt*2/3; start - preempt without snaking), later ones one span before their pass
                    let appear = |r: i32| {
                        if r == 0 {
                            o.start
                                - if self.snaking {
                                    self.preempt * 2 / 3
                                } else {
                                    self.preempt
                                }
                        } else {
                            sl.start + (span * (r - 1) as f32) as i32
                        }
                    };
                    // repeat / end times of each pass (`num26`); the last is the slider end
                    let pass_end = |r: i32| {
                        if r == sl.slides - 1 {
                            o.end
                        } else {
                            sl.start + (span * (r + 1) as f32) as i32
                        }
                    };
                    let pass_of =
                        |p: i32| (((p - sl.start) as f32 / span) as i32).min(sl.slides - 1);
                    for (i, &p) in sl.score_points.iter().enumerate() {
                        // the last score point of each pass is the repeat / end, not a tick
                        if sl
                            .score_points
                            .get(i + 1)
                            .is_none_or(|&n| pass_of(n) != pass_of(p))
                            || t >= p
                        {
                            continue;
                        }
                        let k = pass_of(p);
                        let (a, sc) = tick_anim(
                            k == 0,
                            sl.start,
                            sl.start + (span * k as f32) as i32,
                            p,
                            self.preempt,
                            t,
                        );
                        let q = sl.position_at(p);
                        // ticks within a circle radius (stable's, from the window height) of the head or the curve's end still score but get no sprite
                        let hr =
                            osm_beatmap::difficulty::hit_object_radius(self.cs_scale, h as u32);
                        let near =
                            |e: (f32, f32)| (q.0 - e.0).powi(2) + (q.1 - e.1).powi(2) < hr * hr;
                        // (lazer's ticks all get theirs)
                        if sl.lazer.is_none()
                            && (near(sl.path[0]) || near(sl.path[sl.path.len() - 1]))
                        {
                            continue;
                        }
                        let (tx, ty) = at(q.0 + off, q.1 + off);
                        // Hidden: ticks fade out over the last second before the tick
                        // (lazer: over min(the tick's approach time − 150, 1000) ms, its approach time half its time into the pass + 200, or
                        // 0.66 of the slider's on the first)
                        let fade = if self.mods & crate::modselect::LAZER != 0 {
                            let span_start = sl.start + (span * k as f32) as i32;
                            let tick_preempt = (p - span_start) as f32 / 2.0
                                + if k == 0 {
                                    self.preempt as f32 * 0.66
                                } else {
                                    200.0
                                };
                            ((tick_preempt - 150.0).min(1000.0) as i32).max(1)
                        } else {
                            1000
                        };
                        let hd = if hidden {
                            1.0 - ((t - (p - fade).max(0)) as f32 / fade as f32).clamp(0.0, 1.0)
                        } else {
                            1.0
                        };
                        blit_mode(
                            &mut cv,
                            &sp.tick,
                            tx,
                            ty,
                            unit,
                            sc,
                            (255, 255, 255),
                            a * out * hd,
                            sp.tick_builtin,
                        );
                    }
                    // one end circle per pass (+ a reverse arrow on all but the last), later passes behind: the arrow (depth pass start - 1) is over its
                    // circle, a circle over the arrow of two passes later at the same end
                    let c = self.col(o, sp);
                    for r in (0..sl.slides).rev() {
                        let (ap, e) = (appear(r), pass_end(r));
                        let gone = end_gone(e, o.end, self.follow_of(oi), hidden);
                        // (lazer's: a missed end fades out on the spot, the last over 100 ms and a repeat over a pass at most 300 ms long,
                        // where stable drops it; a hit repeat fades over that too, eased out, on top of its hit animation)
                        let lz_fade = (lazer && !hidden).then(|| {
                            if r == sl.slides - 1 {
                                100
                            } else {
                                (span as i32).clamp(1, 300)
                            }
                        });
                        let missed = lz_fade.filter(|_| gone <= e);
                        if t < ap
                            || (t >= gone && missed.is_none_or(|f| t >= e + f))
                            || (instafade() && t >= e)
                        {
                            continue;
                        }
                        // hit animation: scale 1 -> 1.4 (ease out) + fade 1 -> 0 over 240 ms from `e`
                        let h = ((t - e) as f32 / 240.0).clamp(0.0, 1.0);
                        let (hs, ha) = (1.0 + 0.4 * ease_out(h), 1.0 - h);
                        let (hs, ha) = match (missed, lz_fade) {
                            (Some(f), _) if t >= e => (1.0, 1.0 - (t - e) as f32 / f as f32),
                            (None, Some(f)) if t >= e && r < sl.slides - 1 => (
                                hs,
                                ha * (1.0 - ease_out(((t - e) as f32 / f as f32).min(1.0))),
                            ),
                            _ => (hs, ha),
                        };
                        // the pass end (`vector9`): path end on even passes, path start on odd ones; `vector10` = the other end of its last segment
                        let n = sl.path.len();
                        let (mut end_pt, mut prev_pt) = if r % 2 == 0 {
                            (sl.path[n - 1], sl.path[n.saturating_sub(2)])
                        } else {
                            (sl.path[0], sl.path[1.min(n - 1)])
                        };
                        // snaking out (osu!(lazer)'s): end circles ride the ends of the shrinking body, the arrow aiming at the body's first
                        // point from there that isn't on the circle (a collapsed body keeps the old aim, shifted along); a passed repeat plays its
                        // hit animation on the spot, as lazer's does, instead of riding along behind the ball
                        if self.snaked_out(oi, t) && t < e {
                            let mut pts: Box<dyn Iterator<Item = (f32, f32)>> = if r % 2 == 0 {
                                Box::new(body.iter().rev().copied())
                            } else {
                                Box::new(body.iter().copied())
                            };
                            let e = pts.next().unwrap_or(end_pt);
                            prev_pt = pts
                                .find(|p| (p.0 - e.0).abs() > 1e-3 || (p.1 - e.1).abs() > 1e-3)
                                .unwrap_or((
                                    e.0 + prev_pt.0 - end_pt.0,
                                    e.1 + prev_pt.1 - end_pt.1,
                                ));
                            end_pt = e;
                        }
                        let (ex, ey) = at(end_pt.0 + off, end_pt.1 + off);
                        // circle fade-in [appear, min(e, appear + 400)]; Hidden: the first fades out over [start - 0.6p, start - 0.3p], later ones are removed
                        // (lazer's: under Hidden the first one fades in over 0.4 of its own approach time, the slider's plus a pass, so it is
                        // only part way in when the fade out starts: the last end keeps fading in under it, a repeat's circle fades out from
                        // where it got to; without Hidden the later ones are there at once)
                        let ca = if hidden {
                            let (h0, h1) = (
                                o.start - (self.preempt as f64 * 0.6) as i32,
                                o.start - (self.preempt as f64 * 0.3) as i32,
                            );
                            let fade_in = if lazer {
                                let f = (0.4 * (self.preempt as f32 + span)).max(1.0);
                                ((t.min(if sl.slides > 1 { h0 } else { t }) - ap) as f32 / f)
                                    .clamp(0.0, 1.0)
                            } else {
                                lerp(0.0, 1.0, ap, h0)
                            };
                            if r == 0 {
                                fade_in * lerp(1.0, 0.0, h0, h1)
                            } else {
                                0.0
                            }
                        } else if lazer && r > 0 {
                            1.0
                        } else {
                            lerp(0.0, 1.0, ap, (ap + 400).min(e))
                        } * ha;
                        // only the first end circle is in the slider's dim list, dimmed with T = slider start
                        let (cc, wc) = if r == 0 {
                            (
                                dimmed(c, false, o.start, t),
                                dimmed((255, 255, 255), true, o.start, t),
                            )
                        } else {
                            (c, (255, 255, 255))
                        };
                        if ca > 0.0 {
                            blit(&mut cv, &sp.tail.0, ex, ey, unit, hs, cc, ca);
                            if let Some(ov) = &sp.tail.1 {
                                blit(&mut cv, ov, ex, ey, unit, hs, wc, ca)
                            }
                        }
                        if r == sl.slides - 1 {
                            continue;
                        }
                        // reverse arrow: fade in over 150 ms (no Hidden fade), pulse 1.3 -> 1 per `arrow_phase`, ease out on
                        // new-style skins, else linear with the rotation swinging angle + π/32 -> angle - π/32
                        let ang = (prev_pt.1 - end_pt.1).atan2(prev_pt.0 - end_pt.0);
                        let ph = arrow_phase(ap, e, t);
                        let (pulse, ang) = if sp.new_style() {
                            (1.3 - 0.3 * ease_out(ph), ang)
                        } else {
                            (
                                1.3 - 0.3 * ph,
                                ang + std::f32::consts::PI / 32.0 * (1.0 - 2.0 * ph),
                            )
                        };
                        // built-in arrow on a combo colour with R+G+B > 600: black and out of the dim list; else dimmed like the first overlay
                        let tint = if sp.arrow_builtin && c.0 as u32 + c.1 as u32 + c.2 as u32 > 600
                        {
                            (0, 0, 0)
                        } else {
                            wc
                        };
                        blit_rot(
                            &mut cv,
                            &sp.arrow,
                            ex,
                            ey,
                            unit,
                            if t >= e { hs } else { pulse },
                            ang,
                            tint,
                            lerp(
                                0.0,
                                1.0,
                                ap,
                                ap + if lazer && r > 0 {
                                    (span as i32).clamp(1, 150)
                                } else {
                                    150
                                },
                            ) * ha,
                        );
                    }
                }
                // head: plain circles use the result-driven values above; a slider head is visible until `start`, or plays the hit animation from its hit time
                let (hh, show_head) = match (o.slider.is_some(), head_t) {
                    (true, Some(ht)) => (
                        ((t - ht) as f32 / 240.0).clamp(0.0, 1.0),
                        t < ht + 240 && !instafade(),
                    ),
                    (true, None) => (
                        0.0,
                        if lazer {
                            head_ev.is_none_or(|h| t < h.0 + miss_fade)
                        } else {
                            t < o.start
                        },
                    ),
                    _ => (hp, true),
                };
                if show_head {
                    let (hcs, hns) = if o.slider.is_some() {
                        let e = ease_out(hh);
                        (1.0 + 0.4 * e, 0.8 + 0.32 * e)
                    } else {
                        (cs, ns)
                    };
                    // a head clicked too early (a miss) fades out over 60 ms from the click
                    let ha = match (o.slider.is_some(), arm) {
                        (false, _) => alpha,
                        (true, Some((e, true))) => armed(e, 1.0, 240),
                        (true, Some((e, false))) if lazer || e < o.start => {
                            armed(e, miss_from(e), miss_fade)
                        }
                        _ => f.body_alpha,
                    };
                    let (body, ov) = if o.slider.is_some() {
                        (&sp.head.0, sp.head.1.as_ref())
                    } else {
                        (&sp.circle, Some(&sp.overlay))
                    };
                    // new-layout skins fade a hit circle's number out over 60 ms from the hit (from full alpha, also on a late hit), unscaled;
                    // old ones scale it with the circle and fade it from the alpha it had
                    let (na, hns) = match arm {
                        Some((e, true)) if sp.new_style() => (armed(e, 1.0, 60), 0.8),
                        Some((e, true)) => (armed(e, pre(e), 240), hns),
                        _ => (ha, hns),
                    };
                    let with_number = o.end == o.start || o.slider.is_some();
                    // circle + overlay are in the dim list, the number is not; the overlay goes over the number unless the beatmap's
                    // OverlayPosition or the skin's HitCircleOverlayAboveNumber says otherwise
                    blit(
                        &mut cv,
                        body,
                        cx,
                        cy,
                        unit,
                        hcs,
                        dimmed(self.col(o, sp), false, o.start, t),
                        ha,
                    );
                    let above = self.overlay_above.unwrap_or_else(|| {
                        sp.ini.bool(
                            "HitCircleOverlayAboveNumer",
                            sp.ini.bool("HitCircleOverlayAboveNumber", true),
                        )
                    });
                    if with_number && above {
                        number(&mut cv, sp, cx, cy, unit, o.combo_no, na, hns)
                    }
                    if let Some(ov) = ov {
                        blit(
                            &mut cv,
                            ov,
                            cx,
                            cy,
                            unit,
                            hcs,
                            dimmed((255, 255, 255), true, o.start, t),
                            ha,
                        )
                    }
                    if with_number && !above {
                        number(&mut cv, sp, cx, cy, unit, o.combo_no, na, hns)
                    }
                }
                // the fail strips Movement transforms, so ball + follow circle stay where they were at the fail
                let tb = if fail > 0.0 {
                    self.judged.fail.map_or(t, |f| t.min(f))
                } else {
                    t
                };
                if let Some(sl) = &o.slider {
                    if t >= o.start && t <= o.end {
                        let off = o.x - sl.path[0].0;
                        let p = sl.ball_at(tb.max(o.start));
                        let (bx, by) = at(p.0 + off, p.1 + off);
                        // nd (near-black, behind) + ball tinted with the skin's SliderBall + additive spec (built-in ball only); frames cycle like stable (`ball_frame`)
                        if let Some(nd) = &sp.ball_nd {
                            blit(&mut cv, nd, bx, by, unit, 1.0, (5, 5, 5), 1.0)
                        }
                        // the ball rotates to face its travel direction (atan2 of the Movement segment; -π on odd slides); nd/spec stay upright
                        let tb = tb.max(o.start);
                        let q = sl.position_at((tb + 8).min(sl.end_time));
                        let p0 = sl.position_at((tb - 8).max(o.start));
                        let odd = ((tb - o.start) as f64
                            / ((o.end - o.start) as f64 / sl.slides as f64).max(1.0))
                            as i32
                            % 2
                            == 1;
                        let ang = (q.1 - p0.1).atan2(q.0 - p0.0)
                            - if odd { std::f32::consts::PI } else { 0.0 };
                        let tint = if sp.ball_combo && self.combo_ball {
                            self.col(o, sp)
                        } else {
                            sp.ball_tint
                        };
                        blit_rot(
                            &mut cv,
                            &sp.ball[ball_frame(sl, sp.ball.len(), t)],
                            bx,
                            by,
                            unit,
                            1.0,
                            ang,
                            tint,
                            1.0,
                        );
                        if let Some(spec) = &sp.ball_spec {
                            blit_mode(&mut cv, spec, bx, by, unit, 1.0, (255, 255, 255), 1.0, true)
                        }
                    }
                }
                if let Some(sl) = &o.slider {
                    let off = o.x - sl.path[0].0;
                    for (from, to) in self.follow_of(oi) {
                        if let Some((a, sc)) = follow_frame(sl, from, to, t) {
                            let p = sl.ball_at(tb.min(sl.end_time));
                            let (fx, fy) = at(p.0 + off, p.1 + off);
                            blit(&mut cv, &sp.follow, fx, fy, unit, sc, (255, 255, 255), a);
                        }
                    }
                }
                // approach circle: its fade-in (to min(start, appear + 800)) also outlasts a judgement, so after an early hit it stays until
                // that ends; a miss then fades it over 60 ms from the click (nothing under Hidden)
                let approach_a = match arm {
                    Some(_) if t <= o.start.min(o.start - self.preempt + 800) => {
                        Some(f.approach_alpha)
                    }
                    Some((e, false)) if !hidden => Some(
                        hitcircle::circle_frame(o.start, self.preempt, false, e).approach_alpha
                            * (1.0 - (t - e) as f32 / 60.0).max(0.0),
                    ),
                    Some(_) => None,
                    None => Some(f.approach_alpha),
                };
                if let Some(a) = approach_a.filter(|_| {
                    t < o.start
                        && (o.end == o.start || o.slider.is_some())
                        && (!hidden || (oi == 0 && self.hidden_first_approach))
                }) {
                    approaches.push((
                        oi,
                        cx,
                        cy,
                        self.col(o, sp),
                        hitcircle::CircleFrame {
                            approach_alpha: a,
                            ..f
                        },
                    ))
                }
            }
            for (oi, b, n) in flashes {
                let o = &self.objs[oi];
                // the clone keeps the dim colour transform (only fades are stripped), and transforms beat the combo + max(25, 300-R-G-B) colour
                // set on it: a circle flashes in its dimmed combo colour, a slider body in grey -> white
                let c = self.obj_dim(oi, self.col(o, sp), o.slider.is_some(), t);
                let tint = [c.0, c.1, c.2];
                let fb = hitcircle::circle_frame(o.start, self.preempt, false, b).body_alpha;
                let a = lerp(1.0, 0.0, b, b + n) * 0.3;
                if let Some(sl) = &o.slider {
                    let t1 = o.start - self.preempt + 400;
                    let a0 = if hidden {
                        fb * (1.0 - ease_out((b - t1) as f32 / (o.end - t1).max(1) as f32))
                    } else {
                        fb
                    };
                    let off = o.x - sl.path[0].0;
                    let path: Vec<(f32, f32)> = self
                        .body_path(oi, o.start, sl, t)
                        .iter()
                        .map(|&(x, y)| at(x + off, y + off))
                        .collect();
                    let tex = slider_body::gradient(self.track(o, sp), self.border(sp), rad);
                    cv.cmds.push(Cmd::Body {
                        path,
                        radius: rad,
                        tex: Box::new(tex),
                        alpha: a0 * a * self.snaked_out_alpha(oi, t),
                        tint: tint.map(|v| v as f32 / 255.0),
                        additive: true,
                    });
                } else {
                    let (cx, cy) = at(o.x, o.y);
                    // (Target Practice: its circle keeps growing)
                    let (tex, sc) = if self.target.is_some() {
                        (
                            &sp.target.0,
                            0.5 + 0.5
                                * ((t - (o.start - self.preempt)) as f32 / self.preempt as f32)
                                    .clamp(0.0, 1.0),
                        )
                    } else {
                        (&sp.circle, 1.0)
                    };
                    blit_mode(
                        &mut cv,
                        tex,
                        cx,
                        cy,
                        unit,
                        sc,
                        (tint[0], tint[1], tint[2]),
                        hitcircle::circle_frame(o.start, self.preempt, hidden, b).body_alpha * a,
                        true,
                    );
                }
            }
            if let Some(l) = fall.last_mut().filter(|l| l.1.is_some()) {
                l.0.end = cv.cmds.len()
            }
            if object_boost().is_some() {
                cv.cmds.push(Cmd::Boost(1.0))
            }
            // judgement popups, one per circle / slider-final / spinner result and per missed slider head
            // (under the Lazer mod slider heads show their own result, and a slider's own (`IGNORE_*`) shows nothing)
            for e in self.recent_events(t, 1100).iter().filter(|e| {
                (matches!(
                    e.part,
                    judge::Part::Circle | judge::Part::Final | judge::Part::Spin
                ) && e.code != judge::lazer::IGNORE_MISS)
                    || (e.part == judge::Part::Head
                        && (e.code == judge::MISS || (256..=1028).contains(&e.code)))
            }) {
                let dt = t - e.t;
                if !(0..1100).contains(&dt) {
                    continue;
                }
                let name = match e.code {
                    c if c < 0 => "hit0",
                    256 | 257 => "hit50",
                    512 | 513 => "hit100",
                    514 => "hit100k",
                    1024 | 1025 => "hit300",
                    1026 => "hit300k",
                    1028 => "hit300g",
                    _ => continue,
                };
                let Some(fr) = sp
                    .hits
                    .iter()
                    .find(|(n, _)| *n == name)
                    .or_else(|| sp.hits.iter().find(|(n, _)| name.starts_with(*n)))
                    .map(|(_, s)| s)
                else {
                    continue;
                };
                // frames play once at 60 fps from the hit (LoopOnce, default delay); animated judgements get only the fades
                let j = &fr[((dt as f64 / (1000.0 / 60.0)) as usize).min(fr.len() - 1)];
                let (jx, jy) = at(e.pos.0, e.pos.1);
                let particle = sp
                    .particles
                    .iter()
                    .any(|(n, _)| *n == judgement_score(e.code));
                if fr.len() > 1 {
                    let fade_in = if e.code < 0 || !particle { 120 } else { 80 };
                    let a = if dt < 500 {
                        (dt as f32 / fade_in as f32).min(1.0)
                    } else {
                        1.0 - (dt - 500) as f32 / 600.0
                    };
                    if particle && e.code > 0 && e.part != judge::Part::Spin && dt < 340 {
                        let (ga, gs) = judgement_glow_frame(dt);
                        sprite(
                            &mut cv,
                            j,
                            jx,
                            jy,
                            ratio,
                            gs * 0.625,
                            0.0,
                            (255, 255, 255),
                            ga,
                            true,
                        )
                    }
                    blit(&mut cv, j, jx, jy, ratio, 0.625, (255, 255, 255), a);
                } else if e.code < 0 {
                    let rot =
                        self.draws
                            .get(Fx::Miss, (e.t as u32 as u64) << 32 | e.obj as u64, |r| {
                                vec![r.next_single(-0.15, 0.15)]
                            })[0];
                    let (a, sc, rot) = miss_frame(dt, rot);
                    // new-style skins: the X drops from y-5 to y+40 (ease in) over [0, 1100]
                    let (jx, jy) = if sp.new_style() {
                        at(e.pos.0, e.pos.1 - 5.0 + 45.0 * (dt as f32 / 1100.0).powi(2))
                    } else {
                        (jx, jy)
                    };
                    blit_rot(
                        &mut cv,
                        j,
                        jx,
                        jy,
                        ratio,
                        sc * 0.625,
                        rot,
                        (255, 255, 255),
                        a,
                    );
                } else if particle {
                    // with particles: an additive glow copy (not for spinners, `flag3`), then the judgement itself
                    if e.part != judge::Part::Spin && dt < 340 {
                        let (a, sc) = judgement_glow_frame(dt);
                        sprite(
                            &mut cv,
                            j,
                            jx,
                            jy,
                            ratio,
                            sc * 0.625,
                            0.0,
                            (255, 255, 255),
                            a,
                            true,
                        )
                    }
                    let (a, sc) = particle_judgement_frame(dt);
                    blit(&mut cv, j, jx, jy, ratio, sc * 0.625, (255, 255, 255), a);
                } else {
                    let (a, sc) = judgement_frame(dt);
                    blit(&mut cv, j, jx, jy, ratio, sc * 0.625, (255, 255, 255), a);
                }
            }
            // approach circles: the top of the hit-object layer (high-priority depth), over the objects and judgements, under the HUD
            let approaches_from = cv.cmds.len();
            if let Some(k) = object_boost() {
                cv.cmds.push(Cmd::Boost(k))
            }
            for (oi, cx, cy, c, f) in approaches {
                let from = cv.cmds.len();
                blit(
                    &mut cv,
                    &sp.approach,
                    cx,
                    cy,
                    unit,
                    f.approach_scale,
                    c,
                    f.approach_alpha,
                );
                fall.push((from..cv.cmds.len(), None, fail_skip(oi)));
            }
            if object_boost().is_some() {
                cv.cmds.push(Cmd::Boost(1.0))
            }
            // Target Practice: each hit breaks its circle into five pieces (top of the hit-object layer, the overlays over the rest) flying
            // apart at their speeds and falling (960 osu!px/s², real time) while they shrink to 0.8 and fade out over 600 ms (song time). They
            // move only while the Player updates: not while paused (song time stands still too), not once the exit fade began
            if let Some(hits) = self.judged.target.as_deref() {
                let recent = &hits
                    [hits.partition_point(|h| h.t <= t - 600)..hits.partition_point(|h| h.t <= t)];
                let rate = osm_beatmap::score::rate(self.mods) as f32;
                for overlay in [false, true] {
                    for h in recent.iter().rev() {
                        let o = &self.objs[h.obj];
                        let (f, s) = (
                            (t - h.t) as f32 / 600.0,
                            (t.min(self.frozen.unwrap_or(t)) - h.t).max(0) as f32 / rate / 1000.0,
                        );
                        for (i, &(vx, vy)) in h.pieces.iter().enumerate().rev() {
                            let (pt, ov) = &sp.target_pieces[i];
                            let Some(tex) = (if overlay { ov } else { pt }) else {
                                continue;
                            };
                            let (px, py) = at(o.x + vx * s, o.y + vy * s + 480.0 * s * s);
                            blit_rot(
                                &mut cv,
                                tex,
                                px,
                                py,
                                unit,
                                1.0 - 0.2 * f,
                                h.rotation,
                                if overlay {
                                    (255, 255, 255)
                                } else {
                                    self.col(o, sp)
                                },
                                1.0 - f,
                            );
                        }
                    }
                }
            }
            // dimmer objects: every circle / slider's commands and the approach circles
            let k = object_dim();
            if k != 1.0 {
                for r in fall
                    .iter()
                    .filter(|f| f.1.is_some())
                    .map(|f| f.0.clone())
                    .chain([approaches_from..cv.cmds.len()])
                    .collect::<Vec<_>>()
                {
                    brighten(&mut cv, r, k)
                }
            }
        }
        let playfield_end = cv.cmds.len();
        cv.overlay = playfield_end;
        // Flashlight: the ruleset's layer after the hit objects (the storyboard Overlay layer goes under it), under the HUD
        if let (Some(fl), Some(img)) = (&self.flashlight, &sp.flashlight) {
            fl.draw(&mut cv, img, self.mod_half & crate::modselect::FL != 0);
            // taiko's Flashlight also blacks out everything right of the 4:3 field's 640 units
            if self.taiko.is_some() && w as f32 > 640.0 * ratio {
                crate::taiko::rect(
                    &mut cv,
                    640.0 * ratio,
                    0.0,
                    w as f32 - 640.0 * ratio,
                    h as f32,
                    1.0,
                )
            }
        }
        // the hit error meter is the ruleset's too (after the flashlight), so it goes under the scoreboard, the replay overlay and the HUD
        self.draw_hit_error(
            &mut cv,
            sp,
            t,
            ratio,
            w as f32 / ratio,
            self.hit_errors(t),
            self.windows,
        );
        cv.hud = Some(cv.cmds.len());
        let hud_from = cv.cmds.len();
        // accuracy row y: below the score text's height (first glyph, x 0.625 x 0.96), +3 for new-style skins
        let acc_y = Self::acc_y(sp);
        // health bar: bg at (0,0), colour cropped to HP/200 of its width at (7.5,7.8), knob centred at x=(7.5+cropW/1.6), y=10.625
        // (marker layout); the `scorebar-ki` layout puts the colour at (3,10) and the knob at (3+cropW/1.6, 10), untinted, normal blending,
        // `-kidanger2` below HP 40, `-kidanger` below 100; sprites at 1/1.6. Knob: scale 1.2 -> 0.8 over 150 ms on every HP gain,
        // staying at 0.8 afterwards; a gain to over 180 spawns a copy of the normal knob (120 ms, ease out): additive 0.5 -> 0 / scale 1 -> 2
        // when the knob is additive (marker layout at HP >= 100), else 1 -> 0 / 1 -> 1.6.
        // Below 40 displayed HP the marker layout (std) bypasses the knob: the sprite manager skips it, so it is not drawn.
        // break (both layouts): bg + colour fade out and rise 20 px over 500 ms (linear), the knob fades out and
        // scales 1 -> 1.6 in place (its x follows the colour bar, its y is fixed); back again after the break, the knob 1.6 -> 1 (it stays at 1, not
        // 0.8, until the next HP gain). The bump ghost (gains only) also gets a 50 ms fade-out there, not ported (no gains in a break).
        let hb = self.hud_break(t);
        let bar_h = hud_tween(hb, t, 500.0, linear, linear);
        let layer_a = self.layers.1;
        let bar_from = cv.cmds.len();
        // the knob's commands: stable's knob (depth 0.97, its bump copy 1.0) is the top of the HUD's widescreen layer, drawn after every
        // other HUD layer, so it goes over the score, combo, mod icons, progress, key overlay and the rest (moved there below)
        let mut knob: Option<(usize, usize)> = None;
        // the colour bar's end (screen px): taiko's hit notes fly to it
        let mut bar_end = 0.0f32;
        // (Target Practice has no health bar)
        if let Some((bg, cols, knobs, marker)) = sp.bar.as_ref().filter(|_| self.target.is_none()) {
            let col = &cols[((t.max(0) as f64 / anim_delay(sp, cols.len())) as usize) % cols.len()];
            let k = 0.625 * ratio;
            // low-HP tint of colour bar + marker (std only): HP<40 Black->Red by (40-hp)/40, HP<100 White->Black by (100-hp)/100
            // (the look holds during a fill from the start: `hp_look_at`)
            let (hp, look) = (self.judged.hp_display_at(t), self.judged.hp_look_at(t));
            let lerp = |a: [f64; 3], b: [f64; 3], f: f64| {
                [0, 1, 2].map(|i| ((a[i] + (b[i] - a[i]) * f) * 255.0).round() as u8)
            };
            let tc = if look < 40.0 {
                lerp([0.0; 3], [1.0, 0.0, 0.0], (40.0 - look) / 40.0)
            } else if look < 100.0 {
                lerp([1.0; 3], [0.0; 3], (100.0 - look) / 100.0)
            } else {
                [255; 3]
            };
            let tc = if *marker {
                (tc[0], tc[1], tc[2])
            } else {
                (255, 255, 255)
            };
            let (bx, by, ky) = if *marker {
                (7.5, 7.8, 10.625)
            } else {
                (3.0, 10.0, 10.0)
            };
            let (by, bar_a) = (by - 20.0 * bar_h, (1.0 - bar_h) * layer_a * self.layers.2);
            let tl = |cv: &mut Canvas, s: &Sp, x: f32, y: f32, tint: (u8, u8, u8)| {
                blit(
                    cv,
                    s,
                    x * ratio + s.img.w as f32 / s.scale as f32 * k / 2.0,
                    y * ratio + s.img.h as f32 / s.scale as f32 * k / 2.0,
                    ratio,
                    0.625,
                    tint,
                    bar_a,
                )
            };
            tl(&mut cv, bg, 0.0, -20.0 * bar_h, (255, 255, 255));
            // crop the colour bar to HP/200 of its width (integer texel width)
            let nw = ((col.img.w as f64 * hp / 200.0) as u32).min(col.img.w);
            if nw > 0 {
                let (qw, qh) = (
                    nw as f32 / col.scale as f32 * k,
                    col.img.h as f32 / col.scale as f32 * k,
                );
                cv.cmds.push(Cmd::Sprite {
                    img: col.img.clone(),
                    cx: bx * ratio + qw / 2.0,
                    cy: by * ratio + qh / 2.0,
                    w: qw,
                    h: qh,
                    ang: 0.0,
                    uv: [0.0, 0.0, nw as f32 / col.img.w as f32, 1.0],
                    tint: [tc.0, tc.1, tc.2].map(|v| v as f32 / 255.0),
                    alpha: bar_a,
                    additive: false,
                });
            }
            let cw = nw as f32 / col.scale as f32 * 0.625;
            let (kx, ky) = ((bx + cw) * ratio, ky * ratio);
            bar_end = kx;
            // taiko's knob stays at the full bar's end (its x is set once, in px from the bar's x in units)
            let kx = if self.taiko.is_some() {
                bx + col.img.w as f32 / col.scale as f32 * 0.625 * ratio
            } else {
                kx
            };
            // latest 1.2 -> 0.8 bump: an HP gain (150 ms) or an intro-fill pulse (`judge::Judged::fill_pulses`, both layouts)
            let pulses = &self.judged.fill_pulses;
            let pulse = pulses[..pulses.partition_point(|p| p.0 <= t)]
                .last()
                .copied();
            let bump = match (self.hp_gains(t).next().map(|(g, _)| (g, g + 150)), pulse) {
                (Some(g), Some(p)) => Some(if g.0 >= p.0 { g } else { p }),
                (g, p) => g.or(p),
            };
            let ks = if let Some(k) = self.knob_scale {
                k
            } else {
                match (bump, hb) {
                    (Some((g, e)), hb) if hb.is_none_or(|b| g >= b.0) => {
                        if t < e {
                            1.2 - 0.4 * (t - g) as f32 / (e - g) as f32
                        } else {
                            0.8
                        }
                    }
                    (_, Some(_)) => 1.0 + 0.6 * bar_h,
                    _ => 1.0,
                }
            };
            let mut add = *marker && look >= 100.0;
            let bypass = *marker && look < 40.0;
            let mut knob_rot = 0.0;
            let mut ks = ks;
            if self.taiko.is_some() {
                let rate = osm_beatmap::score::to_rate(1.0, self.mods);
                // the taiko bar's knob grows in (0 → 1) and turns from −4 rad over its first second (game ms from the load; an HP gain's
                // bump replaces the growth)
                let from_load = match (&self.clock, self.mod_icons_at) {
                    (Some((_, now)), Some(at)) => now - at,
                    _ => (t + self.lead_in) as f64 / rate,
                };
                let e = ease_out((from_load / 1000.0).clamp(0.0, 1.0) as f32);
                if bump.is_none() && self.knob_scale.is_none() {
                    ks = e
                }
                knob_rot = -4.0 * (1.0 - e);
                // a full bar (HP exactly 200, not Relax): an additive copy of the colour bar pulses 0.2 → 1 → 0.12 every 2 s (stable adds it
                // to its layer twice), the knob turns additive; leaving 200 fades the copy out over 50 ms
                let ev = &self.judged.events;
                let upto = ev.partition_point(|x| x.t <= t);
                if self.mods & 0x80 == 0 && upto > 0 {
                    let full = |x: &judge::Event| x.hp == 200.0;
                    let (run_end, out_at) = if full(&ev[upto - 1]) {
                        (upto - 1, None)
                    } else {
                        let k = ev[..upto].iter().rposition(full);
                        (k.unwrap_or(0), k.map(|k| ev[k + 1].t))
                    };
                    if full(&ev[run_end]) {
                        let mut k0 = run_end;
                        while k0 > 0 && full(&ev[k0 - 1]) {
                            k0 -= 1
                        }
                        let pulse = |at: i32| {
                            let p = ((at - ev[k0].t) as f64 / rate).rem_euclid(2000.0) as f32;
                            if p < 1000.0 {
                                0.2 + 0.8 * p / 1000.0
                            } else {
                                1.0 - 0.88 * (p - 1000.0) / 1000.0
                            }
                        };
                        let ga = match out_at {
                            None => {
                                add = true;
                                pulse(t)
                            }
                            Some(o) => {
                                pulse(o)
                                    * (1.0 - ((t - o) as f64 / rate / 50.0).clamp(0.0, 1.0) as f32)
                            }
                        };
                        if ga > 0.0 {
                            let (qw, qh) = (
                                col.img.w as f32 / col.scale as f32 * k,
                                col.img.h as f32 / col.scale as f32 * k,
                            );
                            for _ in 0..2 {
                                cv.cmds.push(Cmd::Sprite {
                                    img: col.img.clone(),
                                    cx: bx * ratio + qw / 2.0,
                                    cy: by * ratio + qh / 2.0,
                                    w: qw,
                                    h: qh,
                                    ang: 0.0,
                                    uv: [0.0, 0.0, 1.0, 1.0],
                                    tint: [tc.0, tc.1, tc.2].map(|v| v as f32 / 255.0),
                                    alpha: ga * bar_a,
                                    additive: true,
                                })
                            }
                        }
                    }
                }
            }
            let knob_from = cv.cmds.len();
            if let Some(mk) = knobs[if look < 40.0 {
                2
            } else if look < 100.0 {
                1
            } else {
                0
            }]
            .as_ref()
            .filter(|_| !bypass)
            {
                sprite(
                    &mut cv,
                    mk,
                    kx,
                    ky,
                    ratio,
                    0.625 * ks,
                    knob_rot,
                    tc,
                    bar_a,
                    add,
                )
            }
            if let Some(mk) = &knobs[0] {
                for (g, _) in self
                    .hp_gains(t)
                    .take_while(|&(g, _)| t - g < 120)
                    .filter(|&(_, hp)| hp > 180.0)
                {
                    let e = ease_out((t - g) as f32 / 120.0);
                    let (a, sc) = if add {
                        (0.5 * (1.0 - e), 1.0 + e)
                    } else {
                        (1.0 - e, 1.0 + 0.6 * e)
                    };
                    // same HUD layer as the knob: hidden with the interface
                    sprite(
                        &mut cv,
                        mk,
                        kx,
                        ky,
                        ratio,
                        0.625 * sc,
                        0.0,
                        (255, 255, 255),
                        a * layer_a * self.layers.2,
                        add,
                    );
                }
            }
            // lazer layouts: the bar's box is `scorebar-bg`; the knob is placed on its own so its copies can be raised over the HUD below
            let places = self.places(sp, Hud::Health);
            let (native, bounds) = (
                Native {
                    at: (0.0, 0.0),
                    k,
                    rot: 0.0,
                },
                Bounds::new((bg.img.w / bg.scale) as f32, (bg.img.h / bg.scale) as f32),
            );
            let knob_cmds: Vec<Cmd> = cv.cmds.drain(knob_from..).collect();
            hud_layout::place(&mut cv, bar_from, &places, native, bounds);
            let knob_from = cv.cmds.len();
            cv.cmds.extend(knob_cmds);
            hud_layout::place(&mut cv, knob_from, &places, native, bounds);
            knob = Some((knob_from, cv.cmds.len()));
        }
        self.draw_progress(&mut cv, sp, t, ratio, layer_a, acc_y);
        // key overlay: background rotated 90° at (W, H/2-40) scale (1.05,1); keys K1,K2,M1,M2 at x=W-15, y = H/2-40+19+29.5*i
        // (drawn here, moved into its layer below)
        let keys_from = cv.cmds.len();
        // (taiko has no key overlay)
        if let (true, Some(bg), Some(key)) = (
            self.key_overlay && self.taiko.is_none(),
            &sp.key_bg,
            &sp.key,
        ) {
            let vw = crate::width_scaled(w as f32 / ratio);
            let top = 240.0 - 40.0;
            let (bw, bh) = (
                bg.img.w as f32 / bg.scale as f32 * 0.625,
                bg.img.h as f32 / bg.scale as f32 * 0.625,
            );
            // TopLeft at (W, top) turned 90° clockwise about that corner, vector scale (1.05, 1): it hangs left of the edge, 1.05× long
            cv.cmds.push(Cmd::Sprite {
                img: bg.img.clone(),
                cx: (vw - bh / 2.0) * ratio,
                cy: (top + bw * 1.05 / 2.0) * ratio,
                w: bw * 1.05 * ratio,
                h: bh * ratio,
                ang: std::f32::consts::FRAC_PI_2,
                uv: [0.0, 0.0, 1.0, 1.0],
                tint: [1.0; 3],
                alpha: 1.0,
                additive: false,
            });
            // lamps K1, K2, M1, M2: press -> tint (255,222,0) keys / (248,0,158) mice instantly + scale 1->0.8 over 160 ms (ease-out);
            // release -> tint back to white over 100 ms + scale back to 1 over 160 ms. The label ("K1"…) fades out over 100 ms on the first press and the press counter
            // (scoreentry digits) fades in. The scale transforms go to every sprite of the key (key, label, counter), so the text shrinks with it. Labels are 12 pt text: stable's text renderer draws size × H/768 pt (× 96/72 px) in Aller, Light only from 20 pt
            // (catch's lamps are the ruleset's move / dash flags: DisableMouseButtons doesn't touch them)
            let catch = self.catch.is_some();
            let all = self.judged.key_spans();
            let spans: [&[(i32, i32)]; 4] = std::array::from_fn(|i| {
                if i >= 2 && !self.mouse_lamps && !catch {
                    &[][..]
                } else {
                    &all[i][..]
                }
            });
            let text_col = sp.ini.colour("InputOverlayText").unwrap_or((0, 0, 0));
            for (i, on) in [
                (255u8, 222u8, 0u8),
                (255, 222, 0),
                (248, 0, 158),
                (248, 0, 158),
            ]
            .into_iter()
            .enumerate()
            {
                let last = spans[i].iter().rev().find(|s| s.0 <= t);
                let (tint, sc) = match last {
                    Some(&(d, u)) if t < u => (on, 1.0 - 0.2 * ease_out((t - d) as f32 / 160.0)),
                    Some(&(d, u)) => {
                        let k = ((t - u) as f32 / 100.0).clamp(0.0, 1.0);
                        let mix = |a: u8| (a as f32 + (255.0 - a as f32) * k) as u8;
                        let at_up = 1.0 - 0.2 * ease_out((u - d) as f32 / 160.0);
                        (
                            (mix(on.0), mix(on.1), mix(on.2)),
                            at_up + (1.0 - at_up) * ease_out((t - u) as f32 / 160.0),
                        )
                    }
                    None => ((255, 255, 255), 1.0),
                };
                let (kx, ky) = ((vw - 15.0) * ratio, (top + 19.0 + 29.5 * i as f32) * ratio);
                // catch has no fourth button: its key is light grey at half alpha, without label or count
                if catch && i == 3 {
                    blit(&mut cv, key, kx, ky, ratio, 0.625, (211, 211, 211), 0.5);
                    continue;
                }
                blit(&mut cv, key, kx, ky, ratio, 0.625 * sc, tint, 1.0);
                let first = spans[i].first().map(|s| s.0);
                let pressed_ago = first.map_or(-1, |f| t - f);
                let count = if spans[i].is_empty() {
                    0
                } else {
                    self.judged.key_count(i, t)
                };
                if pressed_ago < 0 {
                    // 12 pt default-face text (Aller Light from 20 pt, i.e. H >= 1280), white, tinted with the skin's InputOverlayText,
                    // the GDI bitmap centred on the key (origin Centre)
                    let px = 12.0 * cv.h as f32 / 576.0;
                    if let Some(font) = &sp.label_font[(px * 0.75 >= 20.0) as usize] {
                        let name = if catch {
                            ["L", "R", "D", ""][i]
                        } else {
                            ["K1", "K2", "M1", "M2"][i]
                        };
                        let img = sp
                            .labels
                            .lock()
                            .unwrap()
                            .entry((i + 4 * catch as usize, px.to_bits()))
                            .or_insert_with(|| {
                                crate::select::text_image(font, name, px).map(Arc::new)
                            })
                            .clone();
                        if let Some(img) = img {
                            let (iw, ih) = (img.w as f32, img.h as f32);
                            let tint =
                                [text_col.0, text_col.1, text_col.2].map(|v| v as f32 / 255.0);
                            cv.cmds.push(Cmd::Sprite {
                                img,
                                cx: (kx - iw / 2.0).round() + iw / 2.0,
                                cy: (ky - ih / 2.0).round() + ih / 2.0,
                                w: iw * sc,
                                h: ih * sc,
                                ang: 0.0,
                                uv: [0.0, 0.0, 1.0, 1.0],
                                tint,
                                alpha: 1.0,
                                additive: false,
                            });
                        }
                    }
                } else {
                    let a = (pressed_ago as f32 / 100.0).clamp(0.0, 1.0);
                    let txt = count.to_string();
                    // `scoreentry` digits, each placed 1 unit (spacing overlap) into the previous one
                    let unit_px = 0.625 * sc * ratio;
                    let gw = |c: char| {
                        sp.entry
                            .iter()
                            .find(|(f, _)| *f == c)
                            .map_or(0.0, |(_, g)| g.img.w as f32 / g.scale as f32 * unit_px)
                    };
                    let total = txt.chars().map(gw).sum::<f32>()
                        - (txt.chars().count() as f32 - 1.0).max(0.0) * unit_px;
                    let mut x = kx - total / 2.0;
                    for c in txt.chars() {
                        if let Some((_, g)) = sp.entry.iter().find(|(f, _)| *f == c) {
                            blit(
                                &mut cv,
                                g,
                                x + gw(c) / 2.0,
                                ky,
                                ratio,
                                0.625 * sc,
                                text_col,
                                a,
                            )
                        }
                        x += gw(c) - unit_px;
                    }
                }
            }
            // lazer layouts: the box is the turned background, its top-right corner at the native spot
            let k = 0.625 * ratio;
            // lazer's own key counter rows run left to right: the overlay turned a quarter to lie along one (its top at the row's left)
            let row: Vec<Place> = self
                .places(sp, Hud::KeysRow)
                .into_iter()
                .filter(|p| *p != Place::Native)
                .collect();
            hud_layout::place_groups(
                &mut cv,
                keys_from,
                &[
                    (
                        self.places(sp, Hud::Keys),
                        Native {
                            at: ((vw - bh) * ratio, top * ratio),
                            k,
                            rot: 0.0,
                        },
                        Bounds::new(bh / 0.625, bw * 1.05 / 0.625),
                    ),
                    (
                        row,
                        Native {
                            at: (vw * ratio, top * ratio),
                            k,
                            rot: std::f32::consts::FRAC_PI_2,
                        },
                        Bounds::new(bw * 1.05 / 0.625, bh / 0.625),
                    ),
                ],
            );
        }
        let keys_to = cv.cmds.len();
        self.draw_mod_icons(&mut cv, sp, ratio, layer_a);
        // taiko's accuracy sits 0.8 of the score's height lower (its progress pie and break letter stay); its score gains pop under the score
        let score_h = acc_y - if sp.new_style() { 3.0 } else { 0.0 };
        self.draw_score(
            &mut cv,
            sp,
            t,
            ratio,
            layer_a,
            if self.taiko.is_some() {
                acc_y + score_h * 0.8
            } else {
                acc_y
            },
        );
        if self.taiko.is_some() {
            self.draw_taiko_popups(&mut cv, sp, t, ratio, layer_a, score_h)
        }
        self.draw_layout_items(&mut cv, sp, t, layer_a);
        let vw = w as f32 / ratio;
        let hb = self.hud_break(t);
        if self.catch.is_none() && self.taiko.is_none() {
            // combo counter: "Nx" at x=2 virtual, bottom at y=478.7 (measured; stable's origin maths gave 9 px above 472, which was too high), scale 1.28 (pops 1.28->1.4->1.28 over 100 ms on +1);
            // a second additive copy (origin x 3, i.e. shifted left) shrinks 2->1.28 while fading 0.6->0 over 300 ms
            let runs = |i: usize| self.ev.runs[i];
            let (combo, mut combo_a, since) =
                combo_display(&self.judged.events, |e| (e.t, e.combo), t, runs);
            // break: the main text fades out over 1000 ms sliding 80 px left (ease in), then fades back in
            // sliding back (ease out); its own 120 ms fades don't run in a break. A counter already at 0 when hidden (flag
            // off) is faded in too, so "0x" shows after the break until the combo rises.
            let combo_dx = -80.0 * hud_tween(hb, t, 1000.0, ease_in, ease_out);
            if let Some((h, s)) = hb {
                let (c_h, a_h, _) = combo_display(&self.judged.events, |e| (e.t, e.combo), h, runs);
                let p = |a: i32, b: i32| ((b - a) as f32 / 1000.0).clamp(0.0, 1.0);
                let v0 = a_h * (1.0 - p(h, s));
                let zero = c_h == 0 && !self.recent_events(t, t - h).iter().any(|e| e.combo > 0);
                combo_a = if t < s {
                    a_h * (1.0 - p(h, t))
                } else {
                    let a = v0 + (1.0 - v0) * p(s, t);
                    if zero {
                        a
                    } else {
                        combo_a.min(a)
                    }
                };
            }
            if combo_a > 0.0 {
                // `since` is i32::MIN while counting down / fading out (no pop): t − i32::MIN wrapped to a huge additive ghost (a white screen)
                let dt = t.saturating_sub(since) as f32;
                let txt = format!("{combo}x");
                let gh = sp
                    .combo_font
                    .iter()
                    .find(|(c, _)| *c == '0')
                    .map_or(0.0, |(_, g)| g.img.h as f32 / g.scale as f32);
                let pop = if dt < 50.0 {
                    1.28 + 0.12 * dt / 50.0
                } else if dt < 100.0 {
                    1.4 - 0.12 * (dt - 50.0) / 50.0
                } else {
                    1.28
                };
                // both sprites scale about their custom origin at (2, 472); measured on osu-screenshots/gameplay1.png: at scale 1.28 the glyph box bottom is 6.7 below it (478.7)
                let y = |sc: f32| (472.0 + 6.7 * sc / 1.28 - gh * 0.625 * sc) * ratio;
                let (l, from) = (
                    text_layout(
                        &sp.combo_font,
                        &txt,
                        false,
                        sp.ini.overlap("ComboOverlap") as f32,
                    ),
                    cv.cmds.len(),
                );
                hud_text_l(
                    &mut cv,
                    &l,
                    (2.0 + combo_dx) * ratio,
                    y(pop),
                    ratio,
                    0.625 * pop,
                    false,
                    (255, 255, 255),
                    combo_a * layer_a,
                );
                if dt < 300.0 {
                    let sc = 2.0 - 0.72 * dt / 300.0;
                    hud_text_add(
                        &mut cv,
                        sp,
                        &txt,
                        (2.0 - 3.0 * 0.625 * sc) * ratio,
                        y(sc),
                        ratio,
                        0.625 * sc,
                        0.6 * (1.0 - dt / 300.0) * layer_a,
                    );
                }
                // lazer layouts: the resting text's box with a 10 unit margin; the layout's scale replaces the 1.28
                let k = 0.625 * 1.28 * ratio;
                hud_layout::place(
                    &mut cv,
                    from,
                    &self.places(sp, Hud::Combo),
                    Native {
                        at: (2.0 * ratio, y(1.28)),
                        k,
                        rot: 0.0,
                    },
                    Bounds {
                        w: l.1,
                        h: gh,
                        margin: [10.0; 4],
                    },
                );
            }
        } else if let Some(cs) = &self.catch {
            self.draw_catch_combo(&mut cv, cs, sp, t, ratio, &at, layer_a)
        } else if let Some(ts) = &self.taiko {
            // taiko's combo: the number alone, centred on the drum (bottom at y 211), 0.8, stretched 1.4 → 1 tall over 300 ms on each rise
            let runs = |i: usize| self.ev.runs[i];
            let (combo, combo_a, since) =
                combo_display(&self.judged.events, |e| (e.t, e.combo), t, runs);
            if combo_a > 0.0 && combo > 0 {
                let dt = t.saturating_sub(since) as f32;
                let sy = if dt < 300.0 {
                    1.4 - 0.4 * ease_out(dt / 300.0)
                } else {
                    1.0
                };
                let (l, gw) = text_layout(
                    &sp.combo_font,
                    &combo.to_string(),
                    sp.new_style(),
                    sp.ini.overlap("ComboOverlap") as f32,
                );
                let k = 0.625 * 0.8;
                let x0 = if sp.new_style() { 56.0 } else { 53.0 } - gw * k / 2.0;
                for (g, gx) in l {
                    let (gw1, gh1) = (
                        g.img.w as f32 / g.scale as f32,
                        g.img.h as f32 / g.scale as f32,
                    );
                    let (dw, dh) = (gw1 * k * ratio, gh1 * k * sy * ratio);
                    cv.cmds.push(Cmd::Sprite {
                        img: g.img.clone(),
                        cx: (x0 + gx * k) * ratio + dw / 2.0,
                        cy: 211.0 * ratio - dh / 2.0,
                        w: dw,
                        h: dh,
                        ang: 0.0,
                        uv: [0.0, 0.0, 1.0, 1.0],
                        tint: [1.0; 3],
                        alpha: combo_a * layer_a,
                        additive: false,
                    });
                }
            }
            self.draw_taiko_hud(&mut cv, ts, sp, t, w, h, layer_a, bar_end);
        }
        // stable draws the key overlay right after the scoreboard, under every HUD layer; in replay mode after them all instead
        let keys: Vec<Cmd> = cv.cmds.drain(keys_from..keys_to).collect();
        let keys_len = keys.len();
        // (the knob sits after `hud_from`: the keys put there move it down; on top they go after it)
        let keys_at = cv.cmds.len();
        if self.key_overlay_on_top {
            cv.cmds.extend(keys)
        } else {
            cv.cmds.splice(hud_from..hud_from, keys);
        }
        let knob = knob.map(|(a, b)| {
            if self.key_overlay_on_top {
                (a, b)
            } else {
                (a + keys_len, b + keys_len)
            }
        });
        if fail > 0.0 {
            let fade = [0..stars, smoke_from..smoke_end, fade_from..playfield_end];
            fail_fx(&mut cv.cmds, fail, &fall, &fade, oy, ratio, &|k| {
                self.draws
                    .get(Fx::FailSpin, k, |r| vec![r.next_single(-0.02, 0.02)])[0]
            });
        }
        // playfield layer alpha (Player, pushed to the hit-object manager): the fail animation's fade ranges are that layer.
        // Cinema: set to 0.01 every frame instead
        let cinema = self.mods & crate::modselect::CINEMA != 0;
        let pf = if cinema { 0.01 } else { self.layers.0 };
        if pf < 1.0 {
            for r in [0..stars, smoke_from..smoke_end, fade_from..playfield_end] {
                for c in &mut cv.cmds[r] {
                    if let Cmd::Sprite { alpha, .. }
                    | Cmd::Video { alpha, .. }
                    | Cmd::Tris { alpha, .. }
                    | Cmd::Body { alpha, .. } = c
                    {
                        *alpha *= pf
                    }
                }
            }
        }
        // Cinema draws only the hit-object manager (override: no ruleset = kiai stars, smoke, flashlight, hit error) and puts
        // the Player's HUD layers at alpha 0 (score, combo, HP bar, mod icons, sections, key overlay disposed). The cursor is GameBase's:
        // Cinema's player always asks to hide the mouse, so it fades out (300 ms) from the player's start and stays hidden
        if cinema {
            let keep = [0..stars, fade_from..playfield_end];
            let cmds = std::mem::take(&mut cv.cmds);
            cv.cmds = cmds
                .into_iter()
                .enumerate()
                .filter(|(i, _)| keep.iter().any(|r| r.contains(i)))
                .map(|(_, c)| c)
                .collect();
            cv.overlay = cv.cmds.len();
            cv.hud = Some(cv.cmds.len());
            cv.bursts = 0..0;
            let a = match (self.cursor_out, &self.clock) {
                (Some(t0), Some((_, now))) => (1.0 - (now - t0) / 300.0).clamp(0.0, 1.0) as f32,
                (Some(_), None) => 0.0,
                _ => 1.0,
            };
            // (no new trail pieces once it is invisible)
            let (inp, t, frac) = self.cursor_inputs(t);
            draw_cursor_frac(
                &mut cv,
                sp,
                &inp,
                t,
                frac,
                self.cursor_smooth,
                ratio,
                at,
                a,
                f64::NEG_INFINITY..if a > 0.001 {
                    f64::INFINITY
                } else {
                    f64::NEG_INFINITY
                },
            );
            return cv;
        }
        self.draw_break_rank(&mut cv, sp, t, ratio, layer_a, acc_y);
        // warning arrows: fields 6 / 12 / 8 / 14 (each screen corner) at (80, 100) in, Centre, scale 1, the right pair
        // flipped; `play-warningarrow` is tinted red on new-style skins
        if let Some((a, play)) = sp.warn.as_ref().filter(|_| self.warning_on(t)) {
            let tint = if *play && sp.new_style() {
                [1.0, 0.0, 0.0]
            } else {
                [1.0; 3]
            };
            let (aw, ah) = (
                a.img.w as f32 / a.scale as f32 * 0.625 * ratio,
                a.img.h as f32 / a.scale as f32 * 0.625 * ratio,
            );
            for (x, y, flip) in [
                (80.0, 100.0, false),
                (80.0, 380.0, false),
                (vw - 80.0, 100.0, true),
                (vw - 80.0, 380.0, true),
            ] {
                cv.cmds.push(Cmd::Sprite {
                    img: a.img.clone(),
                    cx: x * ratio,
                    cy: y * ratio,
                    w: aw,
                    h: ah,
                    ang: 0.0,
                    uv: if flip {
                        [1.0, 0.0, 0.0, 1.0]
                    } else {
                        [0.0, 0.0, 1.0, 1.0]
                    },
                    tint,
                    alpha: 1.0,
                    additive: false,
                });
            }
        }
        self.draw_sections(&mut cv, sp, t, w, h, ratio);
        // the health bar's knob over everything drawn so far (a lazer layout's items too), under a replay's key overlay (stable draws that
        // after the HUD layers)
        if let Some((a, b)) = knob {
            let k: Vec<Cmd> = cv.cmds.drain(a..b).collect();
            let keys: Vec<Cmd> = if self.key_overlay_on_top {
                cv.cmds
                    .drain(keys_at - k.len()..keys_at - k.len() + keys_len)
                    .collect()
            } else {
                vec![]
            };
            cv.cmds.extend(k);
            cv.cmds.extend(keys);
        }
        // (catch's game cursor is the live mouse, drawn by the caller: the inputs hold the catcher's moves)
        if self.catch.is_none() && self.taiko.is_none() {
            self.draw_cursor(&mut cv, sp, t, ratio, at)
        }
        cv
    }
}

/// HUD and effect pieces shared by the osu! and mania frames.
impl Scene {
    /// An additive-layer sprite's alpha at `t` given its spawn time and alpha function: once the play completed (stable's
    /// `Ruleset.OnCompletion`) the ones already there fade out from their alpha then to 0 over 700 game ms (gone at once if already invisible).
    pub(crate) fn completion_alpha(
        &self,
        t: i32,
        spawn: i32,
        alpha_at: impl Fn(i32) -> f32,
    ) -> f32 {
        match self.completed {
            Some(c) if t > c && spawn <= c => {
                let a = alpha_at(c);
                if a < f32::EPSILON {
                    0.0
                } else {
                    a * (1.0
                        - (t - c) as f32 / osm_beatmap::score::to_rate(700.0, self.mods) as f32)
                        .max(0.0)
                }
            }
            _ => alpha_at(t),
        }
    }

    pub(crate) fn draw_kiai_fountains(&self, cv: &mut Canvas, sp: &Sprites, t: i32, ratio: f32) {
        let w = cv.w;
        // kiai start: two `star2` fountains (field 6, depth 0.05: under the objects; 0.625 sprite scale assumed like the HUD)
        if let Some(star) = &sp.star2 {
            let vw = w as f32 / ratio;
            for &(s, _) in self.kiai.iter().filter(|k| (k.0..k.0 + 1500).contains(&t)) {
                let d = self.draws.get(Fx::Fountain, s as u64, |r| {
                    fountain_draws(r, self.my_pc_sucks)
                });
                for i in 0..50 {
                    for right in [false, true] {
                        if let Some((x, y, sc, _, rot)) = star_frame(&d, s, right, i, vw, t) {
                            let a = self.completion_alpha(t, s + i * 10, |t| {
                                star_frame(&d, s, right, i, vw, t).map_or(0.0, |f| f.3)
                            });
                            sprite(
                                cv,
                                star,
                                x * ratio,
                                y * ratio,
                                ratio,
                                0.625 * sc,
                                rot,
                                (255, 255, 255),
                                a,
                                false,
                            )
                        }
                    }
                }
            }
        }
    }

    /// The countdown (the Player's layer under the playfield) for a mania frame.
    pub(crate) fn draw_countdown(&self, cv: &mut Canvas, sp: &Sprites, t: i32) {
        if let Some(c) = &self.countdown {
            c.draw(cv, &sp.countdown, sp.new_style(), t)
        }
    }

    /// The accuracy row's y: below the score text's height (first glyph, x 0.625 x 0.96), +3 for new-style skins.
    pub(crate) fn acc_y(sp: &Sprites) -> f32 {
        sp.font
            .iter()
            .find(|(c, _)| *c == '0')
            .map_or(0.0, |(_, g)| (g.img.h / g.scale) as f32)
            * 0.625
            * 0.96
            + if sp.new_style() { 3.0 } else { 0.0 }
    }

    pub(crate) fn draw_progress(
        &self,
        cv: &mut Canvas,
        sp: &Sprites,
        t: i32,
        ratio: f32,
        layer_a: f32,
        acc_y: f32,
    ) {
        let w = cv.w;
        // Player's song progress, −1 → 0 over the lead-in, then 0 → 1 to the last object's end
        let progress = if t <= self.span.0 {
            -1.0 + (t + self.lead_in) as f32 / (self.lead_in + self.span.0).max(1) as f32
        } else {
            (t - self.span.0) as f32 / (self.span.1 - self.span.0).max(1) as f32
        }
        .clamp(-2.0, 1.0);
        // the bar styles: two additive white-pixel strips 3 high (scale 1.6 at the 0.625 rule = virtual units), a background at colour alpha
        // 20 and the played part (255, 255, 128) at 128; TopRight (178, score height − 2) 170 long and BottomRight (118, 460) 118 long from the
        // right edge, Bottom (0, 477) across the screen
        // lazer layouts: only the pie has a lazer counterpart (`LegacySongProgress`), which the layout shows whatever the option says
        let places = self.places(sp, Hud::Progress);
        let native = places.contains(&Place::Native);
        if self.progress_bar >= 2 && native {
            let vw = w as f32 / ratio;
            let score_h = sp
                .font
                .iter()
                .find(|(c, _)| *c == '0')
                .map_or(0.0, |(_, g)| (g.img.h / g.scale) as f32)
                * 0.625
                * 0.96;
            let (x, y, len) = match self.progress_bar {
                2 => (vw - 178.0, score_h - 2.0, 170.0),
                3 => (vw - 118.0, 460.0, 118.0),
                _ => (0.0, 477.0, vw),
            };
            let rect = |cv: &mut Canvas, l: f32, rgb: [f32; 3], a: f32| {
                if l > 0.0 {
                    let (x0, y0, x1, y1) =
                        (x * ratio, y * ratio, (x + l) * ratio, (y + 3.0) * ratio);
                    cv.cmds.push(Cmd::Tris {
                        pts: vec![(x0, y0), (x1, y0), (x1, y1), (x0, y0), (x1, y1), (x0, y1)],
                        rgb,
                        alpha: a * layer_a,
                        additive: true,
                    });
                }
            };
            rect(cv, len, [255.0; 3], 20.0 / 255.0);
            rect(
                cv,
                progress.clamp(0.0, 1.0) * len,
                [255.0, 255.0, 128.0],
                128.0 / 255.0,
            );
        }
        // song-progress pie: `circularmetre` ring (full alpha) centred at accuracy pos + (width*0.625*scale + 24, height/2),
        // measured once on the ctor's "00.00%" text; wedge radius 10 virtual from 12 o'clock, white alpha 0.6
        // lazer's bar song progress: stable's bottom bar look (white background at 20 alpha, the played part (255, 255, 128) at 128, additive,
        // 5 units high) along the bottom of the item's box, its Width (a fraction of the screen's with `use_relative_size`) x 80 units (bar, seek
        // handle, graph space and the time texts; fitted to a lazer screenshot). The times in stable's default face, 16 units, centred 13 above
        // the bar's centre: time since the first object ("-0:01" before it) centred 26.5 units in, the percentage centred, the time left right-aligned; they stop at the last object.
        // shortcut: no graph (`show_graph`), times always shown; upgrade with those settings
        let (s, parent) = hud_layout::units(cv.w, cv.h);
        for p in self.places(sp, Hud::ProgressBar) {
            let Place::At(item) = p else { continue };
            let bw =
                item.size.0.map_or(
                    parent.0,
                    |v| if item.relative_width { v * parent.0 } else { v },
                );
            let bh = 80.0;
            let from = cv.cmds.len();
            for (len, rgb, a) in [
                (bw, [255.0; 3], 20.0 / 255.0),
                (
                    progress.clamp(0.0, 1.0) * bw,
                    [255.0, 255.0, 128.0],
                    128.0 / 255.0,
                ),
            ] {
                if len > 0.0 {
                    cv.rect(0.0, (bh - 5.0) * s, len * s, bh * s, rgb, a * layer_a, true)
                }
            }
            hud_layout::place(
                cv,
                from,
                &[p],
                Native {
                    at: (0.0, 0.0),
                    k: s,
                    rot: 0.0,
                },
                Bounds::new(bw, bh),
            );
            // the texts, rendered at their final size
            let (first, last) = (self.span.0 as f64, self.span.1 as f64);
            let now = (t as f64).min(last - 1.0);
            let clock = |ms: f64| {
                let secs = (ms / 1000.0).floor() as i64;
                format!(
                    "{}{}:{:02}",
                    if secs < 0 { "-" } else { "" },
                    secs.abs() / 60,
                    secs.abs() % 60
                )
            };
            let elapsed = now - first;
            let percent = if last > first {
                ((elapsed / (last - first) * 100.0) as i64).clamp(0, 100)
            } else {
                0
            };
            let k = s * item.scale.1.abs().max(1e-3);
            let px = 16.0 * k;
            let face = (px * 0.75 >= 20.0) as usize;
            let Some(font) = sp.label_font[face].as_ref().or(sp.label_font[0].as_ref()) else {
                continue;
            };
            let cy = bh - 15.5;
            for (text, x, align) in [
                (clock(elapsed), 26.5, 0.5),
                (format!("{percent}%"), bw / 2.0, 0.5),
                (clock((last - t as f64).max(0.0)), bw, 1.0),
            ] {
                let img = sp
                    .layout_texts
                    .lock()
                    .unwrap()
                    .entry((text.clone(), face, px.to_bits()))
                    .or_insert_with(|| crate::select::text_image(font, &text, px).map(Arc::new))
                    .clone();
                let Some(img) = img else { continue };
                let tw = crate::select::gdi_width(font, &text, px) / k;
                let from = cv.cmds.len();
                // local units at k px each: the text box (its advance wide, 16 high) placed by `align` at x
                let (x0, y0) = (x - tw * align, cy - 8.0);
                cv.cmds.push(Cmd::Sprite {
                    img: img.clone(),
                    cx: (x0 + tw / 2.0) * k,
                    cy: (y0 + 8.0) * k,
                    w: img.w as f32,
                    h: img.h as f32,
                    ang: 0.0,
                    uv: [0.0, 0.0, 1.0, 1.0],
                    tint: [1.0; 3],
                    alpha: layer_a,
                    additive: false,
                });
                hud_layout::place(
                    cv,
                    from,
                    &[p],
                    Native {
                        at: (0.0, 0.0),
                        k,
                        rot: 0.0,
                    },
                    Bounds::new(bw, bh),
                );
            }
        }
        let places: Vec<Place> = places
            .into_iter()
            .filter(|p| *p != Place::Native || self.progress_bar == 1)
            .collect();
        if let Some(pie) = sp.pie.as_ref().filter(|_| !places.is_empty()) {
            let from = cv.cmds.len();
            let vw = w as f32 / ratio;
            let acc_mult = 0.96 * 0.6 * 0.625;
            let aw = text_layout(
                &sp.font,
                "00.00%",
                true,
                sp.ini.overlap("ScoreOverlap") as f32,
            )
            .1 * acc_mult;
            let ah = sp
                .font
                .iter()
                .find(|(c, _)| *c == '0')
                .map_or(0.0, |(_, g)| g.img.h as f32 / g.scale as f32)
                * acc_mult;
            let (pcx, pcy) = ((vw - 6.0 - aw - 24.0) * ratio, (acc_y + ah / 2.0) * ratio);
            blit(cv, pie, pcx, pcy, ratio, 0.625, (255, 255, 255), layer_a);
            // the lead-in part is drawn counter-clockwise, green (199, 255, 47)
            let p = progress;
            if p != 0.0 {
                let r = 10.0 * ratio;
                // triangle fan from 12 o'clock, clockwise on screen
                let n = (p.abs() * 64.0).ceil() as usize;
                let pt = |i: usize| {
                    let a = -std::f32::consts::FRAC_PI_2
                        + p * std::f32::consts::TAU * i as f32 / n as f32;
                    (pcx + r * a.cos(), pcy + r * a.sin())
                };
                cv.cmds.push(Cmd::Tris {
                    pts: (0..n)
                        .flat_map(|i| [(pcx, pcy), pt(i), pt(i + 1)])
                        .collect(),
                    rgb: if p < 0.0 {
                        [199.0, 255.0, 47.0]
                    } else {
                        [255.0; 3]
                    },
                    alpha: 0.6 * layer_a,
                    additive: false,
                });
            }
            let (k, bw, bh) = (
                0.625 * ratio,
                (pie.img.w / pie.scale) as f32,
                (pie.img.h / pie.scale) as f32,
            );
            hud_layout::place(
                cv,
                from,
                &places,
                Native {
                    at: (pcx - bw * k / 2.0, pcy - bh * k / 2.0),
                    k,
                    rot: 0.0,
                },
                Bounds::new(bw, bh),
            );
        }
    }

    pub(crate) fn draw_mod_icons(&self, cv: &mut Canvas, sp: &Sprites, ratio: f32, layer_a: f32) {
        let w = cv.w;
        // mod icons: one per value of stable's Mods enum the mods include (DT hidden under NC, SD under PF), composites like
        // ScoreIncreaseMods / KeyMod / FreeModAllowed too: they have no texture, so their slot stays empty. `selection-mod-<name>` centred at
        // (num3 from the right edge, 94), num3 = 30 then += 50 per slot in replay mode (a replay, Auto), += 10 otherwise (stacked);
        // depth-ordered; each slot 500 ms after the last, animated by `mod_icon_frame` from the load
        let mut mx = 30.0;
        let from = cv.cmds.len();
        let icons_dt = self
            .mod_icons_at
            .zip(self.clock.as_ref())
            .map(|(at, c)| c.1 - at);
        for (k, (bit, _)) in crate::ranking::MODS
            .iter()
            .filter(|m| crate::ranking::mod_slots(self.mods).contains(&m.1))
            .enumerate()
        {
            let (a, sc) = match icons_dt {
                Some(dt) => {
                    mod_icon_frame(dt - 500.0 * k as f64, self.mod_icons_stay).unwrap_or((0.0, 1.0))
                }
                None => (1.0, 1.0),
            };
            // (clicked while watching: half alpha once its pop-in is over)
            let a = if self.mod_half & bit != 0
                && icons_dt.is_some_and(|dt| dt - 500.0 * k as f64 > 400.0)
            {
                0.5
            } else {
                a
            };
            if let Some((_, icon)) = sp
                .mod_icons
                .iter()
                .find(|i| i.0 == *bit)
                .filter(|_| a > 0.0)
            {
                blit(
                    cv,
                    icon,
                    (w as f32 / ratio - mx) * ratio,
                    94.0 * ratio,
                    ratio,
                    0.625 * sc,
                    (255, 255, 255),
                    a * layer_a,
                )
            }
            mx += if self.mod_icons_stay { 50.0 } else { 10.0 };
        }
        // lazer layouts (`SkinnableModDisplay`): the box spans the slots, an icon high (icons are centred on (x, 94))
        let step = if self.mod_icons_stay { 50.0 } else { 10.0 };
        if let (Some((_, icon)), true) = (sp.mod_icons.first(), mx > 30.0) {
            let (iw, ih) = (
                (icon.img.w / icon.scale) as f32 * 0.625,
                (icon.img.h / icon.scale) as f32 * 0.625,
            );
            let (left, right) = (
                w as f32 / ratio - (mx - step) - iw / 2.0,
                w as f32 / ratio - 30.0 + iw / 2.0,
            );
            let k = 0.625 * ratio;
            hud_layout::place(
                cv,
                from,
                &self.places(sp, Hud::Mods),
                Native {
                    at: (left * ratio, (94.0 - ih / 2.0) * ratio),
                    k,
                    rot: 0.0,
                },
                Bounds::new((right - left) / 0.625, ih / 0.625),
            );
        }
    }

    pub(crate) fn draw_score(
        &self,
        cv: &mut Canvas,
        sp: &Sprites,
        t: i32,
        ratio: f32,
        layer_a: f32,
        acc_y: f32,
    ) {
        let w = cv.w;
        // HUD score + accuracy, eased toward the real values (`score_display_at`): ctor — right-aligned at field right - 6, y 0, scale 0.96 * 0.625; accuracy below at 0.6x
        // constant spacing on, FontScoreOverlap (0 by default)
        // (a tag play shows the team's combined score)
        let tag = self.tag.as_ref().map(|g| g.score(t));
        let score = tag
            .map_or_else(|| self.judged.score_display_at(t), |s| s.0)
            .round() as i64;
        let vw = w as f32 / ratio;
        let fixed = |s: &str| text_layout(&sp.font, s, true, sp.ini.overlap("ScoreOverlap") as f32);
        // score, accuracy, combo, mod icons, the bar / pie and the break rank letter are in the Player's interface layer, which fades
        // in from 0 at the start (`layer_a`)
        // lazer layouts: the score's box has a 10 unit margin left and right, the accuracy's 17 / 9 (`hud_layout`)
        let glyph_h = sp
            .font
            .iter()
            .find(|(c, _)| *c == '0')
            .map_or(0.0, |(_, g)| (g.img.h / g.scale) as f32);
        // (lazer's counter pads to 6 digits, stable's to 8)
        let lazer_score = self
            .places(sp, Hud::Score)
            .iter()
            .any(|p| matches!(p, Place::At(_)));
        let score_text = if lazer_score {
            format!("{score:06}")
        } else {
            format!("{score:08}")
        };
        for (kind, text, y, mult, margin) in [
            (
                Hud::Score,
                score_text,
                0.0,
                0.96 * 0.625,
                [10.0, 0.0, 10.0, 0.0],
            ),
            (
                Hud::Accuracy,
                format!(
                    "{:05.2}%",
                    tag.map_or_else(|| self.judged.accuracy_display_at(t), |s| s.1)
                ),
                acc_y,
                0.96 * 0.6 * 0.625,
                [17.0, 9.0, 17.0, 9.0],
            ),
        ] {
            let (l, from) = (fixed(&text), cv.cmds.len());
            hud_text_l(
                cv,
                &l,
                (vw - 6.0) * ratio,
                y * ratio,
                ratio,
                mult,
                true,
                (255, 255, 255),
                layer_a,
            );
            let k = mult * ratio;
            // (lazer's fixed-width text has no spacing after its last glyph, stable's keeps the overlap there: lazer's box is that much wider)
            let overlap = sp.ini.overlap("ScoreOverlap") as f32;
            hud_layout::place(
                cv,
                from,
                &self.places(sp, kind),
                Native {
                    at: ((vw - 6.0) * ratio - l.1 * k, y * ratio),
                    k,
                    rot: 0.0,
                },
                Bounds {
                    w: l.1 + overlap,
                    h: glyph_h,
                    margin,
                },
            );
        }
    }

    /// The live rank display's grade at `t` and when it last changed (lazer's `LegacyRankDisplay`: a new grade shows once 1500 ms passed since
    /// the last change; nothing judged yet = the grade of a perfect start).
    fn shown_rank(&self, t: i32) -> (osm_beatmap::score::Grade, Option<i32>) {
        let perfect = osm_beatmap::score::grade(1, 0, 0, 0, self.mods);
        let (mut shown, mut last, mut cur, mut since) =
            (perfect, None::<i32>, perfect, i32::MIN / 2);
        let settle = |shown: &mut osm_beatmap::score::Grade,
                      last: &mut Option<i32>,
                      cur,
                      since: i32,
                      x: i32| {
            if cur != *shown {
                let when = last.map_or(since, |l| since.max(l + 1500));
                if when <= x {
                    (*shown, *last) = (cur, Some(when))
                }
            }
        };
        // (settling at only the grade changes is the same as at every judgement: the time a grade shows doesn't depend on when it's checked)
        let changes = &self.ev.grades;
        for &(at, g) in &changes[..changes.partition_point(|c| c.0 <= t)] {
            settle(&mut shown, &mut last, cur, since, at);
            if g != cur {
                (cur, since) = (g, at)
            }
            settle(&mut shown, &mut last, cur, since, at);
        }
        settle(&mut shown, &mut last, cur, since, t);
        (shown, last)
    }

    /// The lazer layout's copies of `kind` for this ruleset (`hud_layout::places`).
    pub(crate) fn places<'a>(&self, sp: &'a Sprites, kind: Hud) -> Vec<Place<'a>> {
        hud_layout::places(
            sp.layout.as_ref(),
            if self.mania.is_some() {
                "mania"
            } else if self.catch.is_some() {
                "fruits"
            } else {
                "osu"
            },
            kind,
        )
    }

    /// The lazer layout's `SkinnableSprite`s (the named skin image at its own size, 1x texels = lazer units) and text items.
    pub(crate) fn draw_layout_items(&self, cv: &mut Canvas, sp: &Sprites, t: i32, layer_a: f32) {
        let s = (cv.w as f32 / 1024.0).min(cv.h as f32 / 768.0);
        // `ArgonWedgePiece` (lazer's own: nothing in stable stands for it): its Width x Height box (400 x 100 by default) with 10 unit corners,
        // sheared 0.8 about its origin point (the top leaning right; `invert_shear` the other way), a vertical gradient of its colour from
        // alpha 0 at the top to 0.25 at the bottom
        for p in self.places(sp, Hud::Wedge) {
            let Place::At(item) = p else { continue };
            let (bw, bh) = (item.size.0.unwrap_or(400.0), item.size.1.unwrap_or(100.0));
            let frac = |a: u32, lo: u32| {
                if a & (lo << 2) != 0 {
                    1.0
                } else if a & (lo << 1) != 0 {
                    0.5
                } else {
                    0.0
                }
            };
            let oy = frac(item.origin, 1) * bh;
            let shear = if item.invert_shear { -0.8 } else { 0.8 };
            let [r, g, b, a] = item.text.colour;
            // baked at the final px size (one sprite, not a strip per unit)
            let (kx, ky) = (
                s * item.scale.0.abs().max(1e-3),
                s * item.scale.1.abs().max(1e-3),
            );
            let key = (
                bw.to_bits(),
                bh.to_bits(),
                kx.to_bits(),
                ky.to_bits(),
                item.invert_shear,
            );
            let img = sp
                .layout_wedges
                .lock()
                .unwrap()
                .entry(key)
                .or_insert_with(|| Arc::new(hud_layout::wedge(bw, bh, shear, kx, ky)))
                .clone();
            let (iw, ih) = (img.w as f32 / kx, img.h as f32 / ky);
            let x0 = (-shear * bh).min(0.0) + shear * oy;
            let from = cv.cmds.len();
            cv.cmds.push(Cmd::Sprite {
                img,
                cx: (x0 + iw / 2.0) * s,
                cy: ih / 2.0 * s,
                w: iw * s,
                h: ih * s,
                ang: 0.0,
                uv: [0.0, 0.0, 1.0, 1.0],
                tint: [r, g, b],
                alpha: a * layer_a,
                additive: false,
            });
            hud_layout::place(
                cv,
                from,
                &[p],
                Native {
                    at: (0.0, 0.0),
                    k: s,
                    rot: 0.0,
                },
                Bounds::new(bw, bh),
            );
        }
        for kind in [Hud::Text, Hud::AttributeText, Hud::PlayerName] {
            for p in self.places(sp, kind) {
                let Place::At(item) = p else { continue };
                let Some(text) = item.text(&self.hud_info).filter(|t| !t.is_empty()) else {
                    continue;
                };
                // lazer's 40-unit text, rendered at its final size so it stays sharp: Aller Light for light weights, Aller Bold from
                // semi-bold, else stable's default face (Light from 20 pt)
                let k = s * item.scale.1.abs().max(1e-3);
                let px = 40.0 * k;
                let face = match item.text.weight {
                    ..=300 => 1,
                    600.. => 2,
                    _ => (px * 0.75 >= 20.0) as usize,
                };
                let Some(font) = sp.label_font[face].as_ref().or(sp.label_font[0].as_ref()) else {
                    continue;
                };
                let img = sp
                    .layout_texts
                    .lock()
                    .unwrap()
                    .entry((text.clone(), face, px.to_bits()))
                    .or_insert_with(|| crate::select::text_image(font, &text, px).map(Arc::new))
                    .clone();
                let Some(img) = img else { continue };
                // the box: the text's advance wide, 40 high; the bitmap (with GDI's side padding) centred on it
                let (bw, bh) = (crate::select::gdi_width(font, &text, px) / k, 40.0);
                let [r, g, b, a] = item.text.colour;
                let from = cv.cmds.len();
                cv.cmds.push(Cmd::Sprite {
                    img: img.clone(),
                    cx: bw * k / 2.0,
                    cy: bh * k / 2.0,
                    w: img.w as f32,
                    h: img.h as f32,
                    ang: 0.0,
                    uv: [0.0, 0.0, 1.0, 1.0],
                    tint: [r, g, b],
                    alpha: a * layer_a,
                    additive: false,
                });
                hud_layout::place(
                    cv,
                    from,
                    &[p],
                    Native {
                        at: (0.0, 0.0),
                        k,
                        rot: 0.0,
                    },
                    Bounds::new(bw, bh),
                );
            }
        }
        // `PlayerAvatar`: the avatar filling its Width x Height box (80 x 80 by default), corners rounded by corner_radius x 80 units
        // (masking clips the turned box too); baked at the final px size. No avatar (signed out, someone else's play): nothing, like stable's
        // guest panel
        if let Some(av) = self.hud_info.avatar.as_ref() {
            for p in self.places(sp, Hud::Avatar) {
                let Place::At(item) = p else { continue };
                let (bw, bh) = (item.size.0.unwrap_or(80.0), item.size.1.unwrap_or(80.0));
                let (sx, sy) = (item.scale.0.abs(), item.scale.1.abs());
                let (pw, ph) = (
                    ((bw * s * sx).round() as u32).max(1),
                    ((bh * s * sy).round() as u32).max(1),
                );
                let r = item.corner_radius * 80.0 * s * sx.min(sy);
                let key = (Arc::as_ptr(av) as usize, pw, ph, r.to_bits());
                let img = sp
                    .layout_avatars
                    .lock()
                    .unwrap()
                    .entry(key)
                    .or_insert_with(|| Arc::new(hud_layout::rounded_fill(av, pw, ph, r)))
                    .clone();
                let from = cv.cmds.len();
                cv.cmds.push(Cmd::Sprite {
                    img,
                    cx: bw * s / 2.0,
                    cy: bh * s / 2.0,
                    w: bw * s,
                    h: bh * s,
                    ang: 0.0,
                    uv: [0.0, 0.0, 1.0, 1.0],
                    tint: [1.0; 3],
                    alpha: layer_a,
                    additive: false,
                });
                hud_layout::place(
                    cv,
                    from,
                    &[p],
                    Native {
                        at: (0.0, 0.0),
                        k: s,
                        rot: 0.0,
                    },
                    Bounds::new(bw, bh),
                );
            }
        }
        // `PlayerFlag`: the flag stretched over its Width x Height box (40 x 40/1.4 by default); no flag known: nothing, like the avatar
        if let Some(flag) = self.hud_info.flag.as_ref() {
            for p in self.places(sp, Hud::Flag) {
                let Place::At(item) = p else { continue };
                let (bw, bh) = (
                    item.size.0.unwrap_or(40.0),
                    item.size.1.unwrap_or(40.0 / 1.4),
                );
                let from = cv.cmds.len();
                cv.cmds.push(Cmd::Sprite {
                    img: flag.clone(),
                    cx: bw * s / 2.0,
                    cy: bh * s / 2.0,
                    w: bw * s,
                    h: bh * s,
                    ang: 0.0,
                    uv: [0.0, 0.0, 1.0, 1.0],
                    tint: [1.0; 3],
                    alpha: layer_a,
                    additive: false,
                });
                hud_layout::place(
                    cv,
                    from,
                    &[p],
                    Native {
                        at: (0.0, 0.0),
                        k: s,
                        rot: 0.0,
                    },
                    Bounds::new(bw, bh),
                );
            }
        }
        // `PlayerTeamFlag`: a Width x Height box (40 x 20 by default) masked with corners of a 1/8 of its height, the flag fitted over a #333
        // backing; no team: nothing
        if let Some(team) = self.hud_info.team.as_ref() {
            for p in self.places(sp, Hud::TeamFlag) {
                let Place::At(item) = p else { continue };
                let (bw, bh) = (item.size.0.unwrap_or(40.0), item.size.1.unwrap_or(20.0));
                let (sx, sy) = (item.scale.0.abs(), item.scale.1.abs());
                let (pw, ph) = (
                    ((bw * s * sx).round() as u32).max(1),
                    ((bh * s * sy).round() as u32).max(1),
                );
                let r = bh / 8.0 * s * sx.min(sy);
                let key = (Arc::as_ptr(team) as usize, pw, ph, r.to_bits());
                let img = sp
                    .layout_avatars
                    .lock()
                    .unwrap()
                    .entry(key)
                    .or_insert_with(|| {
                        Arc::new(hud_layout::rounded_fill(
                            &hud_layout::fit_on(team, pw, ph, [0x33; 3]),
                            pw,
                            ph,
                            r,
                        ))
                    })
                    .clone();
                let from = cv.cmds.len();
                cv.cmds.push(Cmd::Sprite {
                    img,
                    cx: bw * s / 2.0,
                    cy: bh * s / 2.0,
                    w: bw * s,
                    h: bh * s,
                    ang: 0.0,
                    uv: [0.0, 0.0, 1.0, 1.0],
                    tint: [1.0; 3],
                    alpha: layer_a,
                    additive: false,
                });
                hud_layout::place(
                    cv,
                    from,
                    &[p],
                    Native {
                        at: (0.0, 0.0),
                        k: s,
                        rot: 0.0,
                    },
                    Bounds::new(bw, bh),
                );
            }
        }
        // `LongestComboCounter`: "<highest combo>x" (20 units) and a stacked "longest" / "combo" (8 units, 3 units of padding under it) 2 units
        // to its right, bottoms lined up, all in #ffffdd; lazer's Venera Bold drawn as stable's Aller Bold (as the text items)
        let longest = self.places(sp, Hud::LongestCombo);
        if longest.iter().any(|p| *p != Place::Native) {
            let shown = self.judged.events.partition_point(|e| e.t <= t);
            let best = shown
                .checked_sub(1)
                .and_then(|i| self.ev.best_combo.get(i))
                .copied()
                .unwrap_or(0)
                .max(0);
            for p in longest {
                let Place::At(item) = p else { continue };
                let k = s * item.scale.1.abs().max(1e-3);
                let Some(font) = sp.label_font[2].as_ref().or(sp.label_font[0].as_ref()) else {
                    continue;
                };
                let pieces = [
                    (format!("{best}x"), 20.0),
                    ("longest".to_owned(), 8.0),
                    ("combo".to_owned(), 8.0),
                ];
                let widths = pieces
                    .each_ref()
                    .map(|(text, size)| crate::select::gdi_width(font, text, size * k) / k);
                let small_x = widths[0] + 2.0;
                let bw = small_x + widths[1].max(widths[2]);
                let from = cv.cmds.len();
                // (x, top) of each text box in a 20 unit tall row
                for ((text, size), (w, (x, y))) in pieces.iter().zip(widths.iter().zip([
                    (0.0, 0.0),
                    (small_x, 1.0),
                    (small_x, 9.0),
                ])) {
                    let px = size * k;
                    let img = sp
                        .layout_texts
                        .lock()
                        .unwrap()
                        .entry((text.clone(), 2, px.to_bits()))
                        .or_insert_with(|| crate::select::text_image(font, text, px).map(Arc::new))
                        .clone();
                    let Some(img) = img else { continue };
                    cv.cmds.push(Cmd::Sprite {
                        img: img.clone(),
                        cx: (x + w / 2.0) * k,
                        cy: (y + size / 2.0) * k,
                        w: img.w as f32,
                        h: img.h as f32,
                        ang: 0.0,
                        uv: [0.0, 0.0, 1.0, 1.0],
                        tint: [1.0, 1.0, 221.0 / 255.0],
                        alpha: layer_a,
                        additive: false,
                    });
                }
                hud_layout::place(
                    cv,
                    from,
                    &[p],
                    Native {
                        at: (0.0, 0.0),
                        k,
                        rot: 0.0,
                    },
                    Bounds::new(bw, 20.0),
                );
            }
        }
        self.draw_aim_error(cv, sp, t, layer_a);
        // `LegacyRankDisplay`: the running grade's `ranking-<grade>-small` (lazer: a change shows at most every 1500 ms, an additive copy
        // growing to 1.625x while fading out over 500 ms). The grade is stable's for the running counts. shortcut: no rank-up / rank-down
        // sounds (lazer's own samples, stable has none), upgrade if a skin sample convention appears
        let rank_places: Vec<Place> = self
            .places(sp, Hud::Rank)
            .into_iter()
            .filter(|p| *p != Place::Native)
            .collect();
        if !rank_places.is_empty() {
            let (grade, changed) = self.shown_rank(t);
            if let Some((_, tex)) = sp.ranks.iter().find(|r| r.0 == grade) {
                let (bw, bh) = (
                    (tex.img.w / tex.scale) as f32,
                    (tex.img.h / tex.scale) as f32,
                );
                let quad = |sc: f32, a: f32, additive: bool| Cmd::Sprite {
                    img: tex.img.clone(),
                    cx: bw * s / 2.0,
                    cy: bh * s / 2.0,
                    w: bw * s * sc,
                    h: bh * s * sc,
                    ang: 0.0,
                    uv: [0.0, 0.0, 1.0, 1.0],
                    tint: [1.0; 3],
                    alpha: a * layer_a,
                    additive,
                };
                let from = cv.cmds.len();
                cv.cmds.push(quad(1.0, 1.0, false));
                if let Some(dt) = changed.map(|c| t - c).filter(|dt| (0..500).contains(dt)) {
                    let e = ease_out(dt as f32 / 500.0);
                    cv.cmds.push(quad(1.0 + 0.625 * e, 1.0 - e, true));
                }
                // the break letter's glow pulse (it stands in for the hidden break letter), sized relative to the letter's 0.8
                for (bs, be, _) in self
                    .break_ranks()
                    .into_iter()
                    .filter(|b| (b.0..=b.1).contains(&t))
                {
                    let (_, ga, gs) = break_rank_frame(t - bs, be - bs);
                    if ga > 0.0 {
                        cv.cmds.push(quad(gs / 0.8, ga, true))
                    }
                }
                hud_layout::place(
                    cv,
                    from,
                    &rank_places,
                    Native {
                        at: (0.0, 0.0),
                        k: s,
                        rot: 0.0,
                    },
                    Bounds::new(bw, bh),
                );
            }
        }
        // the pp counter (`LegacyPerformancePointsCounter`): score-font digits and `score-pp`, proportional spacing
        let pp_places: Vec<Place> = self
            .places(sp, Hud::Pp)
            .into_iter()
            .filter(|p| *p != Place::Native)
            .collect();
        if let Some(pp) = self.live_pp_at(t).filter(|_| !pp_places.is_empty()) {
            let overlap = sp.ini.overlap("ScoreOverlap") as f32;
            let mut l = text_layout(&sp.font, &format!("{}{PP_CHAR}", pp as i64), false, overlap);
            // a skin without the suffix gets the one of lazer's classic skin, which only has it under the default prefix
            if !sp.font.iter().any(|(c, _)| *c == PP_CHAR)
                && sp.ini.font("ScorePrefix").eq_ignore_ascii_case("score")
            {
                if let Some(g) = hud_layout::PP_SUFFIX.get() {
                    let x = l.1 - overlap;
                    l.0.push((g, x));
                    l.1 = x + (g.img.w / g.scale) as f32;
                }
            }
            let glyph_h = sp
                .font
                .iter()
                .find(|(c, _)| *c == '0')
                .map_or(0.0, |(_, g)| (g.img.h / g.scale) as f32);
            // (lazer's box is as tall as its tallest glyph, the suffix here)
            let tallest =
                l.0.iter()
                    .map(|(g, _)| (g.img.h / g.scale) as f32)
                    .fold(glyph_h, f32::max);
            let mut bounds = Bounds::new(l.1, glyph_h);
            bounds.margin[3] = tallest - glyph_h;
            let ratio = cv.h as f32 / 480.0;
            let from = cv.cmds.len();
            hud_text_l(
                cv,
                &l,
                0.0,
                0.0,
                ratio,
                0.625,
                false,
                (255, 255, 255),
                layer_a,
            );
            hud_layout::place(
                cv,
                from,
                &pp_places,
                Native {
                    at: (0.0, 0.0),
                    k: 0.625 * ratio,
                    rot: 0.0,
                },
                bounds,
            );
        }
        for p in self.places(sp, Hud::Sprite) {
            let Place::At(item) = p else { continue };
            let Some((_, img)) = sp
                .layout_sprites
                .iter()
                .find(|n| Some(n.0.as_str()) == item.sprite.as_deref())
            else {
                continue;
            };
            let (bw, bh) = (
                (img.img.w / img.scale) as f32,
                (img.img.h / img.scale) as f32,
            );
            let from = cv.cmds.len();
            cv.cmds.push(Cmd::Sprite {
                img: img.img.clone(),
                cx: bw * s / 2.0,
                cy: bh * s / 2.0,
                w: bw * s,
                h: bh * s,
                ang: 0.0,
                uv: [0.0, 0.0, 1.0, 1.0],
                tint: [1.0; 3],
                alpha: layer_a,
                additive: false,
            });
            hud_layout::place(
                cv,
                from,
                &[p],
                Native {
                    at: (0.0, 0.0),
                    k: s,
                    rot: 0.0,
                },
                Bounds::new(bw, bh),
            );
        }
    }

    /// Lazer's `AimErrorMeter` (osu! only): a 100 unit box with an 85 unit grey disc (white 2 unit rim), a cross (and with Normalised
    /// positions an arrow pointing the way the cursor came), an x / + marker per circle or slider head hit where the cursor was against
    /// the object (its radius = 42.5 units), coloured by distance, growing in over 100 ms and fading over 5 s (above 30 markers the oldest
    /// lasting one fades over 300 ms), and the average marker (10% towards each hit) easing there over 800 ms. With Absolute positions
    /// the meter stays upright whatever the item's rotation; markers always do.
    /// shortcut: non-uniform item scale is taken as its y scale (lazer's upright containers keep the aspect too, but the rest stretches)
    fn draw_aim_error(&self, cv: &mut Canvas, sp: &Sprites, t: i32, layer_a: f32) {
        if self.mania.is_some() || self.catch.is_some() || self.taiko.is_some() {
            return;
        }
        let places: Vec<Place> = self
            .places(sp, Hud::AimError)
            .into_iter()
            .filter(|p| *p != Place::Native)
            .collect();
        if places.is_empty() {
            return;
        }
        const INNER: f32 = 0.85;
        let out_quint = |x: f32| 1.0 - (1.0 - x.clamp(0.0, 1.0)).powi(5);
        let (s, _) = hud_layout::units(cv.w, cv.h);
        // unit circle steps: (sin, cos) of π i/8 (capsule ends), (cos, sin) of τ i/64 (discs)
        let half_turn: [(f32, f32); 9] =
            std::array::from_fn(|i| (std::f32::consts::PI * i as f32 / 8.0).sin_cos());
        let full_turn: [(f32, f32); 65] = std::array::from_fn(|i| {
            let (sn, cs) = (std::f32::consts::TAU * i as f32 / 64.0).sin_cos();
            (cs, sn)
        });
        for p in places {
            let Place::At(item) = p else { continue };
            let set = item.aim;
            // the markers shown at `t` (hits from the last 5.1 s; a quick fade only once it began), and the average marker's last move
            let hits = &self.ev.aim[..self.ev.aim.partition_point(|h| h.t <= t)];
            let style = set.normalised as usize;
            let avg_move = hits.last().map_or(((0.0, 0.0), (0.0, 0.0), i32::MIN), |h| {
                (h.avg[style].0, h.avg[style].1, h.t)
            });
            let quick = |h: &AimHit| h.quick.filter(|q| *q <= t);
            let ends = |h: &AimHit| quick(h).map_or(h.t + 5100, |q| q + 300);
            let markers = &hits[hits.partition_point(|h| h.t + 5100 <= t)..];
            // Absolute: the meter upright about its box centre
            let n = Native {
                at: (0.0, 0.0),
                k: s,
                rot: 0.0,
            };
            let b = Bounds::new(100.0, 100.0);
            let item = if set.normalised {
                item.clone()
            } else {
                let up = hud_layout::Item {
                    rot: 0.0,
                    ..item.clone()
                };
                let (c1, c0) = (
                    hud_layout::map_point(cv, item, n, b, (50.0 * s, 50.0 * s)),
                    hud_layout::map_point(cv, &up, n, b, (50.0 * s, 50.0 * s)),
                );
                hud_layout::Item {
                    pos: (up.pos.0 + (c1.0 - c0.0) / s, up.pos.1 + (c1.1 - c0.1) / s),
                    ..up
                }
            };
            let k = s * item.scale.1.abs();
            let turn = item.rot.to_radians();
            // a box-local point (units from the box's centre) on screen
            let dims = Canvas::new(cv.w, cv.h, 0);
            let at = |x: f32, y: f32| {
                hud_layout::map_point(&dims, &item, n, b, ((50.0 + x) * s, (50.0 + y) * s))
            };
            // lazer's `Circle`: a box with fully rounded ends; `len` along its axis, turned `ang` rad clockwise from upright
            let capsule = |cv: &mut Canvas,
                           c: (f32, f32),
                           len: f32,
                           thick: f32,
                           ang: f32,
                           rgb: [f32; 3],
                           alpha: f32| {
                let (len, thick) = (len * k, thick * k);
                let r = thick.min(len) / 2.0;
                let half = (len / 2.0 - r).max(0.0);
                let (ax, ay) = (ang.sin(), -ang.cos());
                let mut pts = Vec::with_capacity(18);
                for (end, dir) in [(half, 0.0f32), (-half, std::f32::consts::PI)] {
                    let (sb, cb) = (ang - std::f32::consts::FRAC_PI_2 + dir).sin_cos();
                    // (each end's half circle: its start angle plus the table's steps)
                    for &(si, ci) in &half_turn {
                        pts.push((
                            c.0 + ax * end + r * (sb * ci + cb * si),
                            c.1 + ay * end - r * (cb * ci - sb * si),
                        ))
                    }
                }
                let tris = (1..pts.len() - 1)
                    .flat_map(|i| [pts[0], pts[i], pts[i + 1]])
                    .collect();
                cv.cmds.push(Cmd::Tris {
                    pts: tris,
                    rgb,
                    alpha: alpha * layer_a,
                    additive: false,
                });
            };
            let disc = |cv: &mut Canvas, r0: f32, r1: f32, rgb: [f32; 3], alpha: f32| {
                let c = at(0.0, 0.0);
                let pt =
                    |r: f32, i: usize| (c.0 + r * k * full_turn[i].0, c.1 + r * k * full_turn[i].1);
                let tris = (0..64)
                    .flat_map(|i| {
                        [
                            pt(r0, i),
                            pt(r1, i),
                            pt(r1, i + 1),
                            pt(r0, i),
                            pt(r1, i + 1),
                            pt(r0, i + 1),
                        ]
                    })
                    .collect();
                cv.cmds.push(Cmd::Tris {
                    pts: tris,
                    rgb,
                    alpha: alpha * layer_a,
                    additive: false,
                });
            };
            let r = 50.0 * INNER;
            disc(cv, 0.0, r, [127.5; 3], 0.3);
            disc(cv, r - 2.0, r, [255.0; 3], 1.0);
            let deg = |d: f32| d.to_radians();
            if set.normalised {
                // the arrow, turned 45°: a 105 unit shaft, its head two 5 unit strokes hung 0.5 below the shaft's top end
                let rot = |(x, y): (f32, f32), a: f32| {
                    (x * a.cos() - y * a.sin(), x * a.sin() + y * a.cos())
                };
                capsule(
                    cv,
                    at(0.0, 0.0),
                    50.0 * (INNER + 0.2) * 2.0,
                    1.0,
                    turn + deg(45.0),
                    [255.0; 3],
                    1.0,
                );
                for side in [-45.0, 45.0] {
                    let o = rot((0.0, -50.0 * (INNER + 0.2) + 0.5), deg(45.0));
                    let d = rot(rot((0.0, 2.0), deg(side)), deg(45.0));
                    capsule(
                        cv,
                        at(o.0 + d.0, o.1 + d.1),
                        5.0,
                        1.0,
                        turn + deg(45.0 + side),
                        [255.0; 3],
                        1.0,
                    );
                }
            }
            for (thick, alpha, a) in [
                (2.0, 0.5, 0.0),
                (2.0, 0.5, 90.0),
                (1.0, 0.2, 45.0),
                (1.0, 0.2, 135.0),
            ] {
                capsule(
                    cv,
                    at(0.0, 0.0),
                    100.0 * INNER * 0.9,
                    thick,
                    turn + deg(a),
                    [255.0; 3],
                    alpha,
                );
            }
            for m in markers {
                let dt = (t - m.t) as f32;
                if t >= ends(m) {
                    continue;
                }
                let pos = m.pos[style];
                let d = pos.0.hypot(pos.1);
                let rgb = if d >= 0.5 * INNER {
                    [237.0, 17.0, 33.0]
                } else if d >= 0.35 * INNER {
                    [255.0, 204.0, 34.0]
                } else if d >= 0.2 * INNER {
                    [136.0, 179.0, 0.0]
                } else {
                    [102.0, 204.0, 255.0]
                };
                // grows in over 100 ms, then fades out over 5 s; a quick fade stops it where it was and fades that out over 300 ms
                let frame = |x: f32| {
                    if x < 100.0 {
                        (out_quint(x / 100.0), out_quint(x / 100.0))
                    } else {
                        (1.0 - (x - 100.0) / 5000.0, 1.0)
                    }
                };
                let (alpha, size) = match quick(m) {
                    Some(q) => {
                        let (a, sz) = frame((q - m.t) as f32);
                        (a * (1.0 - (t - q) as f32 / 300.0), sz)
                    }
                    None => frame(dt),
                };
                let size = size * set.hit_size;
                let c = at(pos.0 * 100.0, pos.1 * 100.0);
                for a in [-45.0, 45.0] {
                    capsule(
                        cv,
                        c,
                        size,
                        size * 0.25,
                        deg(a + if set.hit_plus { 45.0 } else { 0.0 }),
                        rgb,
                        alpha.max(0.0),
                    )
                }
            }
            let (f, to, at0) = avg_move;
            let kk = if at0 == i32::MIN {
                1.0
            } else {
                out_quint((t - at0) as f32 / 800.0)
            };
            let c = at(
                (f.0 + (to.0 - f.0) * kk) * 100.0,
                (f.1 + (to.1 - f.1) * kk) * 100.0,
            );
            for a in [0.0, 90.0] {
                capsule(
                    cv,
                    c,
                    set.average_size,
                    set.average_size * 0.25,
                    deg(a + if set.average_plus { 0.0 } else { 45.0 }),
                    [255.0; 3],
                    1.0,
                )
            }
        }
    }

    /// `AimErrorMeter`'s markers for the whole event list (`EventCache::aim`; nothing here depends on the frame's time).
    pub(crate) fn aim_hits(&self) -> Vec<AimHit> {
        const INNER: f32 = 0.85;
        let out_quint = |x: f32| 1.0 - (1.0 - x.clamp(0.0, 1.0)).powi(5);
        let radius = osm_beatmap::judge::lazer::radius(self.cs_scale * 5.0 + 5.0);
        let ends = |h: &AimHit| h.quick.map_or(h.t + 5100, |q| q + 300);
        let mut hits: Vec<AimHit> = vec![];
        // the markers still showing (a marker that has ended never shows or counts again)
        let mut live: Vec<usize> = vec![];
        let mut average: [Option<(f32, f32)>; 2] = [None; 2];
        let mut avg_move = [((0.0, 0.0), (0.0, 0.0), i32::MIN); 2];
        let mut last_obj: Option<(f32, f32)> = None;
        for e in self.judged.events.iter() {
            let Some(aim) = e.aim.filter(|_| {
                e.code > 0
                    && matches!(
                        e.part,
                        osm_beatmap::judge::Part::Circle | osm_beatmap::judge::Part::Head
                    )
            }) else {
                continue;
            };
            let Some(o) = self.objs.get(e.obj) else {
                continue;
            };
            live.retain(|&i| ends(&hits[i]) > e.t);
            if live.len() > 30 {
                if let Some(&old) = live.iter().find(|&&i| ends(&hits[i]) > e.t + 330) {
                    hits[old].quick = Some(e.t)
                }
            }
            let absolute = (
                (aim.0 - o.x) / radius / 2.0 * INNER,
                (aim.1 - o.y) / radius / 2.0 * INNER,
            );
            let normalised = last_obj.map_or(absolute, |prev| {
                let a1 = (o.y - aim.1).atan2(aim.0 - o.x) as f64;
                let a2 = (o.y - prev.1).atan2(prev.0 - o.x) as f64;
                let a = a2 - a1 - 45f64.to_radians();
                let d = (aim.0 - o.x).hypot(aim.1 - o.y) / radius;
                (
                    -d * a.cos() as f32 * INNER / 2.0,
                    -d * a.sin() as f32 * INNER / 2.0,
                )
            });
            let pos = [absolute, normalised].map(|h| (h.0.clamp(-0.5, 0.5), h.1.clamp(-0.5, 0.5)));
            let avg = [0, 1].map(|s| {
                let (f, to, at) = avg_move[s];
                // (no move yet: `at` is i32::MIN, as in the meter's own drawing)
                let k = if at == i32::MIN {
                    1.0
                } else {
                    out_quint((e.t - at) as f32 / 800.0)
                };
                let now = (f.0 + (to.0 - f.0) * k, f.1 + (to.1 - f.1) * k);
                let a = average[s].map_or(pos[s], |a| {
                    (0.1 * pos[s].0 + 0.9 * a.0, 0.1 * pos[s].1 + 0.9 * a.1)
                });
                (average[s], avg_move[s]) = (Some(a), (now, a, e.t));
                (now, a)
            });
            last_obj = Some((o.x, o.y));
            live.push(hits.len());
            hits.push(AimHit {
                t: e.t,
                pos,
                quick: None,
                avg,
            });
        }
        hits
    }

    pub(crate) fn draw_break_rank(
        &self,
        cv: &mut Canvas,
        sp: &Sprites,
        t: i32,
        ratio: f32,
        layer_a: f32,
        acc_y: f32,
    ) {
        // a skin layout with its own rank display replaces the break letter (both would show the same grade)
        if self
            .places(sp, Hud::Rank)
            .iter()
            .any(|p| *p != Place::Native)
        {
            return;
        }
        let vw = cv.w as f32 / ratio;
        // break rank letter: field 8 (x from the right edge) at the progress pie + (28, 0) (with the other progress styles: at the pie's spot,
        // right of the accuracy), Centre, depth 0.9; the glow copy goes in the ruleset layer, the letter in the HUD layer
        for (s, e, g) in self
            .break_ranks()
            .into_iter()
            .filter(|b| (b.0..=b.1).contains(&t))
        {
            let Some((_, r)) = sp.ranks.iter().find(|r| r.0 == g) else {
                continue;
            };
            let acc_mult = 0.96 * 0.6 * 0.625;
            let aw = text_layout(
                &sp.font,
                "00.00%",
                true,
                sp.ini.overlap("ScoreOverlap") as f32,
            )
            .1 * acc_mult;
            let ah = sp
                .font
                .iter()
                .find(|(c, _)| *c == '0')
                .map_or(0.0, |(_, g)| g.img.h as f32 / g.scale as f32)
                * acc_mult;
            let (x, y) = (
                (vw - 6.0 - aw - 24.0 - if self.progress_bar == 1 { 28.0 } else { 0.0 }) * ratio,
                (acc_y + ah / 2.0) * ratio,
            );
            let (a, ga, gs) = break_rank_frame(t - s, e - s);
            // interface hidden: no glow copy, the letter at scale 1 (in the hidden interface layer); decided when the break began
            let on = self
                .break_interface
                .iter()
                .find(|b| b.0 == s)
                .map_or(self.interface, |b| b.1);
            if on {
                sprite(
                    cv,
                    r,
                    x,
                    y,
                    ratio,
                    0.625 * gs,
                    0.0,
                    (255, 255, 255),
                    ga,
                    true,
                )
            }
            blit(
                cv,
                r,
                x,
                y,
                ratio,
                0.625 * if on { 0.8 } else { 1.0 },
                (255, 255, 255),
                a * layer_a,
            );
        }
    }

    pub(crate) fn draw_sections(
        &self,
        cv: &mut Canvas,
        sp: &Sprites,
        t: i32,
        w: usize,
        h: usize,
        ratio: f32,
    ) {
        // section pass / fail: Centre of the 640x480 space (field 10), depth 1 in Player's layer, scale 1
        if let Some((ps, fs)) = &sp.sections {
            for (at, pass) in self
                .sections()
                .into_iter()
                .filter(|s| (s.0..s.0 + 1480).contains(&t))
            {
                blit(
                    cv,
                    if pass { ps } else { fs },
                    w as f32 / 2.0,
                    h as f32 / 2.0,
                    ratio,
                    0.625,
                    (255, 255, 255),
                    section_alpha(pass, t - at),
                );
            }
        }
    }

    /// osu!'s hit errors up to `t`: (time, hit time − object time) of hit circles and slider heads, from 128 before the first
    /// one still drawn (10 s): the arrow's running average gives an older hit a weight under 0.8^128, nothing in f32.
    fn hit_errors(&self, t: i32) -> &[(i32, f32)] {
        shown_errors(&self.ev.hits, t)
    }

    /// The HUD over a mania frame: progress, mod icons, score and accuracy, the hit-error bar, the break rank (no section pass / fail:
    /// stable shows those only where the ruleset has warning arrows, which mania hasn't).
    pub(crate) fn draw_hud(
        &self,
        cv: &mut Canvas,
        sp: &Sprites,
        t: i32,
        w: usize,
        h: usize,
        errors: &[(i32, f32)],
        windows: (i32, i32, i32),
    ) {
        let ratio = h as f32 / 480.0;
        let (layer_a, acc_y) = (self.layers.1, Self::acc_y(sp));
        self.draw_progress(cv, sp, t, ratio, layer_a, acc_y);
        self.draw_mod_icons(cv, sp, ratio, layer_a);
        self.draw_score(cv, sp, t, ratio, layer_a, acc_y);
        self.draw_layout_items(cv, sp, t, layer_a);
        let errors: Vec<(i32, f32)> = errors.iter().copied().take_while(|e| e.0 <= t).collect();
        self.draw_hit_error(cv, sp, t, ratio, w as f32 / ratio, &errors, windows);
        self.draw_break_rank(cv, sp, t, ratio, layer_a, acc_y);
    }
}

/// The score meter's alpha and colour factor at `t` with its last update at `last` (`ScoreMeter.Update`): shown at 1 until 4 s pass, then
/// −0.04 per 60 fps frame, darkening (the manager's blackness 0.8 − 4·alpha) as it goes.
fn meter_alpha(t: i32, last: i32) -> (f32, f32) {
    let a = (1.0 - 0.04 * ((t - last - 4000).max(0) as f32 / (1000.0 / 60.0))).max(0.0);
    (a, 1.0 - (0.8 - 4.0 * a).max(0.0))
}

/// One `AimErrorMeter` marker: a circle or slider head hit at `t`, where the cursor was against the object (−0.5..0.5 of the meter) as hit
/// and relative to the movement into it (`[Absolute, Normalised]`), when a quick fade began (more than 30 showing), and the average
/// marker's move at it (from, to).
pub(crate) struct AimHit {
    pub t: i32,
    pub pos: [(f32, f32); 2],
    pub quick: Option<i32>,
    pub avg: [((f32, f32), (f32, f32)); 2],
}

/// A score change's colour on the Colour meter: misses red, hits by result (osu!, taiko and catch codes, mania judgements); None for changes
/// without one (ticks, slider heads / ends, spinner spins).
pub(crate) fn meter_colour(code: i32) -> Option<[u8; 3]> {
    if code < 0 {
        return Some([255, 9, 9]);
    }
    Some(match code & !0x00C1_0000 {
        1024 | 1025 | 1026 | 1028 | 32768 | 0x10_0000 | 0x20_0000 => [50, 188, 231],
        512 | 513 | 514 | 2048 => [87, 227, 19],
        16 | 256 | 257 => [218, 174, 70],
        0x1000_0000 => [255, 133, 0],
        0x800_0000 => [255, 209, 55],
        0x400_0000 => [121, 208, 32],
        0x200_0000 => [31, 104, 198],
        0x100_0000 => [109, 120, 135],
        _ => return None,
    })
}

/// `combo_display` over judged events, `runs` = `EventCache::runs`.
pub(crate) fn combo_display_runs(ev: &[judge::Event], t: i32, runs: &[usize]) -> (i32, f32, i32) {
    combo_display(ev, |e| (e.t, e.combo), t, |i| runs[i])
}

/// Hit errors (time-ordered) the error bar needs at `t` (see `Scene::hit_errors`).
pub(crate) fn shown_errors<T>(h: &[(i32, T)], t: i32) -> &[(i32, T)] {
    let end = h.partition_point(|h| h.0 <= t);
    let shown = h
        .partition_point(|h| h.0 <= t - 10000)
        .min(end.saturating_sub(1));
    &h[shown.saturating_sub(128)..end]
}

/// Combo counter state (called every update outside breaks) at `t` from the judged (time, combo)
/// sequence: (number shown, alpha, time the combo last went up, for the pop). After a break the shown number counts down
/// one per update (480/s: play's rate with the default "Optimal" limiter at 60 Hz) to 0, then "0x" fades out over 120 ms; the first hit after
/// a zero combo fades it back in over 120 ms (from 0 at the map's start).
/// The alpha stays at 1 during the count-down: stable re-adds a FadeIn / FadeOut every update there, each from the current alpha and drawn
/// at its own start, so nothing moves.
/// `run(i)`: index of the first event of the run (all combos > 0, or all 0) holding event i.
fn combo_display<E>(
    ev: &[E],
    key: impl Fn(&E) -> (i32, i32),
    t: i32,
    run: impl Fn(usize) -> usize,
) -> (i32, f32, i32) {
    const UPDATES_PER_MS: f64 = 0.48;
    let n = ev.partition_point(|e| key(e).0 <= t);
    // number shown and alpha at `at` for the zero run starting at index z
    let zero = |z: usize, at: i32| -> (i32, f32) {
        let prev = if z == 0 { 0 } else { key(&ev[z - 1]).1 };
        if prev == 0 {
            return (0, 0.0);
        }
        let tb = key(&ev[z]).0;
        let shown = (prev - 1 - ((at - tb) as f64 * UPDATES_PER_MS).floor() as i32).max(0);
        let end = tb as f64 + (prev - 1) as f64 / UPDATES_PER_MS;
        (
            shown,
            if shown > 0 {
                1.0
            } else {
                (1.0 - (at as f64 - end) / 120.0).clamp(0.0, 1.0) as f32
            },
        )
    };
    let Some(last) = n.checked_sub(1) else {
        return (0, 0.0, i32::MIN);
    };
    let combo = key(&ev[last]).1;
    // first index of the run (all zero / all non-zero combos) ending at `last`
    let start = run(last);
    if combo == 0 {
        let (shown, a) = zero(start, t);
        return (shown, a, i32::MIN);
    }
    let rs = key(&ev[start]).0;
    // the zero run before it (runs alternate, so the event before a non-zero run has combo 0)
    let a0 = start.checked_sub(1).map_or(0.0, |z| zero(run(z), rs).1);
    // the pop starts when the combo last went up: events that keep it (spinner spins, bonus) don't pop it, like stable (combo is
    // non-decreasing within a run, so that's the run's first event at this combo)
    let up = start + ev[start..=last].partition_point(|e| key(e).1 < combo);
    (
        combo,
        a0 + (1.0 - a0) * ((t - rs) as f32 / 120.0).clamp(0.0, 1.0),
        key(&ev[up]).0,
    )
}

/// Skin-font text (`score-*` sprites, stable's FontScore). `mult` is the sprite scale (0.625 * element scale). `right`: x is the text's right edge, else left.
/// Old spacing rule (advance = width - 2) kept for the callers not checked against the source (spinner).
fn hud_text_a(
    cv: &mut Canvas,
    sp: &Sprites,
    text: &str,
    x: f32,
    y: f32,
    ratio: f32,
    mult: f32,
    right: bool,
    tint: (u8, u8, u8),
    alpha: f32,
) {
    hud_text_l(
        cv,
        &text_layout(&sp.font, text, false, 2.0),
        x,
        y,
        ratio,
        mult,
        right,
        tint,
        alpha,
    )
}

/// Draws a `text_layout` result.
pub(crate) fn hud_text_l(
    cv: &mut Canvas,
    l: &(Vec<(&Sp, f32)>, f32),
    x: f32,
    y: f32,
    ratio: f32,
    mult: f32,
    right: bool,
    tint: (u8, u8, u8),
    alpha: f32,
) {
    let left = if right { x - l.1 * mult * ratio } else { x };
    for &(g, gx) in &l.0 {
        let (gwp, ghp) = (
            g.img.w as f32 / g.scale as f32 * mult * ratio,
            g.img.h as f32 / g.scale as f32 * mult * ratio,
        );
        blit(
            cv,
            g,
            left + gx * mult * ratio + gwp / 2.0,
            y + ghp / 2.0,
            ratio,
            mult,
            tint,
            alpha,
        );
    }
}

/// pSpriteText layout, in 1x texture units: glyph x offsets and total width. `overlap` = skin font overlap
/// (FontScoreOverlap/FontComboOverlap, 0 by default). `fixed` (constant spacing): digits take the width of `5`, centred by
/// max(0, (w5 - w) / 2) (integer); other glyphs keep their own width.
pub(crate) fn text_layout<'a>(
    font: &'a [(char, Sp)],
    text: &str,
    fixed: bool,
    overlap: f32,
) -> (Vec<(&'a Sp, f32)>, f32) {
    let w = |g: &Sp| (g.img.w / g.scale) as i32;
    let w5 = font
        .iter()
        .find(|(c, _)| *c == '5')
        .map_or(40, |(_, g)| w(g));
    let mut x = 0.0;
    let mut out = Vec::new();
    for c in text.chars() {
        let Some((_, g)) = font.iter().find(|(f, _)| *f == c) else {
            continue;
        };
        let (off, adv) = if fixed && c.is_ascii_digit() {
            (0.max((w5 - w(g)) / 2), w5)
        } else {
            (0, w(g))
        };
        out.push((g, x + off as f32));
        x += adv as f32 - overlap;
    }
    if !fixed && !out.is_empty() {
        x += overlap
    } // proportional text: no overlap after the last glyph
    (out, x)
}

/// Width in virtual px of `hud_text` output (same advance rule).
fn hud_width(sp: &Sprites, text: &str, mult: f32) -> f32 {
    text_layout(&sp.font, text, false, 2.0).1 * mult
}

/// Combo number: `<HitCirclePrefix>-N` sprites at 0.8 text scale, advance = width - HitCircleOverlap (−2 by default).
/// `hud_text` variant: additive, fixed alpha, left aligned.
fn hud_text_add(
    cv: &mut Canvas,
    sp: &Sprites,
    text: &str,
    x: f32,
    y: f32,
    ratio: f32,
    mult: f32,
    alpha: f32,
) {
    for (g, gx) in text_layout(
        &sp.combo_font,
        text,
        false,
        sp.ini.overlap("ComboOverlap") as f32,
    )
    .0
    {
        let (gw, gh) = (
            g.img.w as f32 / g.scale as f32 * mult * ratio,
            g.img.h as f32 / g.scale as f32 * mult * ratio,
        );
        blit_mode(
            cv,
            g,
            x + gx * mult * ratio + gw / 2.0,
            y + gh / 2.0,
            ratio,
            mult,
            (255, 255, 255),
            alpha,
            true,
        );
    }
}

pub(crate) fn number(
    cv: &mut Canvas,
    sp: &Sprites,
    cx: f32,
    cy: f32,
    unit: f32,
    n: i32,
    alpha: f32,
    ts: f32,
) {
    let ds: Vec<&Sp> = n
        .to_string()
        .bytes()
        .map(|b| &sp.digits[(b - b'0') as usize])
        .collect();
    let lw = |d: &Sp| d.img.w as f32 / d.scale as f32 * ts; // logical px at text scale
    let gap = -sp.ini.overlap("HitCircleOverlap") as f32 * ts;
    let total: f32 = ds.iter().map(|d| lw(d)).sum::<f32>() + gap * (ds.len() as f32 - 1.0);
    let mut x = -total / 2.0;
    for d in ds {
        blit(
            cv,
            d,
            cx + (x + lw(d) / 2.0) * unit,
            cy,
            unit,
            ts,
            (255, 255, 255),
            alpha,
        );
        x += lw(d) + gap;
    }
}

pub fn draw_cursor_inputs(
    cv: &mut Canvas,
    sp: &Sprites,
    inp: &[judge::Input],
    t: i32,
    ratio: f32,
    at: impl Fn(f32, f32) -> (f32, f32),
) {
    draw_cursor_fading(
        cv,
        sp,
        inp,
        t,
        ratio,
        at,
        1.0,
        f64::NEG_INFINITY..f64::INFINITY,
    )
}

/// The cursor between frames `n − 1` and `n` at time `t`, on a cubic Hermite curve in time (field units): each frame's velocity is the
/// central difference of its neighbours (one-sided where a neighbour is over 100 ms away), so the path passes through every frame
/// and turns smoothly; a gap over 100 ms (a break, the replay's leading frames) stays straight.
fn smooth_path_pos(inp: &[judge::Input], n: usize, t: f64) -> (f32, f32) {
    let (a, b) = (&inp[n - 1], &inp[n]);
    let dt = (b.t - a.t) as f64;
    let s = if dt > 0.0 {
        ((t - a.t as f64) / dt).clamp(0.0, 1.0)
    } else {
        0.0
    } as f32;
    if dt <= 0.0 || dt > 100.0 {
        return (a.x + (b.x - a.x) * s, a.y + (b.y - a.y) * s);
    }
    let near = |i: usize, j: usize| {
        inp.get(j)
            .filter(|q| (q.t - inp[i].t).abs() <= 100 && q.t != inp[i].t)
    };
    let vel = |i: usize| -> (f32, f32) {
        let (p, q) = (
            i.checked_sub(1).and_then(|j| near(i, j)).unwrap_or(&inp[i]),
            near(i, i + 1).unwrap_or(&inp[i]),
        );
        let d = (q.t - p.t) as f32;
        if d <= 0.0 {
            (0.0, 0.0)
        } else {
            ((q.x - p.x) / d, (q.y - p.y) / d)
        }
    };
    let (va, vb, d) = (vel(n - 1), vel(n), dt as f32);
    let (s2, s3) = (s * s, s * s * s);
    let (h00, h10, h01, h11) = (
        2.0 * s3 - 3.0 * s2 + 1.0,
        s3 - 2.0 * s2 + s,
        -2.0 * s3 + 3.0 * s2,
        s3 - s2,
    );
    (
        h00 * a.x + h10 * d * va.0 + h01 * b.x + h11 * d * vb.0,
        h00 * a.y + h10 * d * va.1 + h01 * b.y + h11 * d * vb.1,
    )
}

/// `draw_cursor_inputs` with the cursor sprite at alpha `a` (`cursormiddle` copies it); trail pieces spawn only while
/// the cursor is visible (alpha > 0.001): within `trail` (from showing up to going), and they keep their own fades.
pub fn draw_cursor_fading(
    cv: &mut Canvas,
    sp: &Sprites,
    inp: &[judge::Input],
    t: i32,
    ratio: f32,
    at: impl Fn(f32, f32) -> (f32, f32),
    a: f32,
    trail: std::ops::Range<f64>,
) {
    draw_cursor_frac(cv, sp, inp, t, 0.0, false, ratio, at, a, trail)
}

/// `draw_cursor_fading` at `t` + `frac` ms for the cursor's position and its trail's head and ages (the expand and the legacy trail
/// stay on whole ms): motion-blurred video sub-frames under a ms apart each get their own cursor position. `smooth`: the path curves
/// through the frames (`smooth_path_pos`) instead of running straight between them.
#[allow(clippy::too_many_arguments)]
fn draw_cursor_frac(
    cv: &mut Canvas,
    sp: &Sprites,
    inp: &[judge::Input],
    t: i32,
    frac: f32,
    smooth: bool,
    ratio: f32,
    at: impl Fn(f32, f32) -> (f32, f32),
    a: f32,
    trail: std::ops::Range<f64>,
) {
    let tf = t as f64 + frac as f64;
    cv.cursor = Some(cv.cmds.len());
    if inp.is_empty() {
        return;
    }
    cv.presses = Some((
        t,
        presses(inp, t).map(|(pt, p)| (pt, at(p.0, p.1))).collect(),
    ));
    let Some(c) = &sp.cursor else { return };
    let screen = |i: &judge::Input| at(i.x, i.y);
    let pos_at_f = |t: f64| {
        let n = inp.partition_point(|i| i.t as f64 <= t);
        if n == 0 {
            screen(&inp[0])
        } else if n == inp.len() {
            screen(&inp[n - 1])
        } else if smooth {
            let (x, y) = smooth_path_pos(inp, n, t);
            at(x, y)
        } else {
            let (a, b) = (&inp[n - 1], &inp[n]);
            let f = if b.t == a.t {
                0.0
            } else {
                ((t - a.t as f64) / (b.t - a.t) as f64) as f32
            };
            at(a.x + (b.x - a.x) * f, a.y + (b.y - a.y) * f)
        }
    };
    let pos_at = |t: i32| pos_at_f(t as f64);
    let expand = sp.ini.bool("CursorExpand", true);
    // trail pieces are at most 500 ms old
    let expansion = Expand::new(inp, t.saturating_sub(1000), t);
    let scale_at = |t: i32| if expand { expansion.at(t) } else { 1.0 };
    // the size option scales the sprites and the trail's quads, not the trail's spacing
    let size = cursor_size();
    let trail_w = c.trail.img.w as f32 / c.trail.scale as f32;
    // No trail when `cursortrail` is narrower than 5 px (or with osmium's cursor trail option off)
    if trail_w >= 5.0 && CURSOR_TRAIL.load(std::sync::atomic::Ordering::Relaxed) {
        if c.middle.is_some() {
            // stable lays pieces every frame along the drawn (interpolated) cursor path, up to where the cursor is now: each at the
            // last piece, a spacing of trail width · 0.625 · cursor scale / 2.5 behind the cursor, stamped with the time the cursor
            // got a spacing past it. A position more than 100 px outside the window restarts the trail there (replay movement; a
            // live mouse never gets that far out).
            let (cw, ch) = (cv.w as f32, cv.h as f32);
            let inside = |p: (f32, f32)| {
                (-100.0..cw + 100.0).contains(&p.0.round())
                    && (-100.0..ch + 100.0).contains(&p.1.round())
            };
            let mut path: Vec<(f64, (f32, f32))> = inp
                [inp.partition_point(|i| i.t < t - 500).saturating_sub(1)..]
                .iter()
                .take_while(|i| i.t <= t)
                .map(|i| (i.t as f64, screen(i)))
                .collect();
            // a smoothed path: the trail follows the curve too (4 points per frame gap)
            if smooth {
                path = path
                    .windows(2)
                    .flat_map(|w| (0..4).map(move |k| w[0].0 + (w[1].0 - w[0].0) * k as f64 / 4.0))
                    .chain(path.last().map(|p| p.0))
                    .map(|tt| (tt, pos_at_f(tt)))
                    .collect();
            }
            if path.last().is_some_and(|p| p.0 < tf) {
                path.push((tf, pos_at_f(tf)))
            }
            path.retain(|p| trail.contains(&p.0));
            let lerp = |a: (f32, f32), b: (f32, f32), f: f32| {
                (a.0 + (b.0 - a.0) * f, a.1 + (b.1 - a.1) * f)
            };
            let mut pts = vec![];
            let mut last = path.first().map_or((0.0, 0.0), |p| p.1);
            for w in path.windows(2) {
                let ((ta, a), (tb, p)) = (w[0], w[1]);
                if !inside(p) {
                    last = p;
                    continue;
                }
                if !inside(last) {
                    // the cursor comes in from outside: the trail starts where it crosses into the lenient window
                    // (rounded coordinates: x ≥ −100.5 and x < size + 99.5)
                    let enter = |a: f32, b: f32, hi: f32| {
                        if a < -100.5 {
                            (-100.5 - a) / (b - a)
                        } else if a >= hi + 99.5 {
                            (a - hi - 99.5) / (a - b)
                        } else {
                            0.0
                        }
                    };
                    last = lerp(a, p, enter(a.0, p.0, cw).max(enter(a.1, p.1, ch)));
                }
                let spacing = trail_w * 0.625 * ratio * scale_at(tb as i32) / 2.5;
                let n2 = ((p.0 - last.0).powi(2) + (p.1 - last.1).powi(2)).sqrt() / spacing;
                let seg = ((p.0 - a.0).powi(2) + (p.1 - a.1).powi(2)).max(1e-6);
                for i in 0..n2 as i32 {
                    // when the cursor passed the next piece's spot (projected onto this segment)
                    let q = lerp(last, p, (i + 1) as f32 / n2);
                    let g = (((q.0 - a.0) * (p.0 - a.0) + (q.1 - a.1) * (p.1 - a.1)) / seg)
                        .clamp(0.0, 1.0) as f64;
                    // aged in the caller's clock (game time in play: `Scene::cursor_inputs`)
                    let age = (tf - (ta + (tb - ta) * g)) as f32;
                    if age < 500.0 {
                        pts.push((lerp(last, p, i as f32 / n2), age))
                    }
                }
                if n2 >= 1.0 {
                    last = lerp(last, p, n2.floor() / n2)
                }
            }
            // a ring of 2048 quads: older pieces are overwritten. Each quad is the trail's width · H/768 · the cursor's scale (its
            // expand) when laid down, additive (SrcAlpha/One), alpha 1 − age/500
            for ((x, y), age) in pts.iter().skip(pts.len().saturating_sub(2048)) {
                let s = scale_at((t as f32 - age) as i32);
                blit_mode(
                    cv,
                    &c.trail,
                    *x,
                    *y,
                    ratio,
                    0.625 * s * size,
                    (255, 255, 255),
                    1.0 - age / 500.0,
                    true,
                )
            }
        } else {
            // legacy trail (no `cursormiddle`): every 16.67 ms a `cursortrail` copy of the cursor (its scale, origin, and rotation
            // with CursorTrailRotate) fading 1 -> 0 over 150 ms, normal blending, just below the cursor; oldest first
            const STEP: f64 = 1000.0 / 60.0;
            let last = (t as f64 / STEP).floor();
            for k in (0..10).rev() {
                let ts = ((last - k as f64) * STEP) as i32;
                let a = 1.0 - (t - ts) as f32 / 150.0;
                if a <= 0.0 || ts < inp[0].t || !trail.contains(&(ts as f64)) {
                    continue;
                }
                let ang = if sp.ini.bool("CursorTrailRotate", false) {
                    cursor_angle(sp, ts, t - ts)
                } else {
                    0.0
                };
                cursor_sprite(
                    cv,
                    sp,
                    &c.trail,
                    pos_at(ts),
                    ratio,
                    scale_at(ts) * size,
                    ang,
                    a,
                );
            }
        }
    }
    let pos = pos_at_f(tf);
    // the hit object brightness takes the cursor and its trail along
    let from = cv.cursor.unwrap_or(cv.cmds.len());
    // dimmer: its colours; brighter: its highlights (a boost marker before it, ended after)
    if let Some(k) = object_boost() {
        cv.cmds.insert(from, Cmd::Boost(k))
    }
    let brighten_cursor = |cv: &mut Canvas| {
        let k = object_dim();
        if k != 1.0 {
            let n = cv.cmds.len();
            brighten(cv, from..n, k)
        }
        if object_boost().is_some() {
            cv.cmds.push(Cmd::Boost(1.0))
        }
    };
    if a <= 0.001 {
        return brighten_cursor(cv);
    }
    let n0 = cv.cmds.len();
    cursor_sprite(
        cv,
        sp,
        &c.cursor,
        pos,
        ratio,
        scale_at(t) * size,
        cursor_angle(sp, t, 0),
        a,
    );
    // (a tag play greys the cursor while the others play)
    let grey = CURSOR_GREY.load(std::sync::atomic::Ordering::Relaxed);
    if grey != 0 {
        let k = f32::from_bits(grey);
        for c in &mut cv.cmds[n0..] {
            if let Cmd::Sprite { tint, .. } = c {
                *tint = tint.map(|v| v * k)
            }
        }
    }
    if let Some(mid) = &c.middle {
        cursor_sprite(cv, sp, mid, pos, ratio, size, 0.0, a)
    }
    brighten_cursor(cv)
}

/// Song time -> game-clock ms (stable's sprite clock 0, which keeps running through pauses and ignores the mod rate; osmium's wall clock):
/// segments (song ms, game ms, song ms per game ms) — the mod rate while the song plays, 0 while it stands still.
#[derive(Clone, Debug, Default)]
pub struct GameClock {
    segs: Vec<(i32, f64, f64)>,
    prev: i32,
    /// game ms of the updates that were stable's 60 Hz ticks (shared, append-only); empty: a tick on every 60 Hz grid point
    ticks: Arc<std::sync::Mutex<Vec<f64>>>,
}

impl GameClock {
    /// The update at game ms `now` was a 60 Hz tick (`judge::SixtyClock`).
    pub fn sixty_tick(&self, now: f64) {
        self.ticks.lock().unwrap().push(now)
    }

    /// The song clock at the mod rate, game time 0 at song time 0 (offline renders).
    pub fn song_rate(mods: i32) -> Self {
        Self {
            segs: vec![(0, 0.0, osm_beatmap::score::to_rate(1.0, mods))],
            ..Self::default()
        }
    }

    /// One play-loop frame at song `t`, wall `now`, the song playing at `rate` song ms per wall ms (the mods' rate times a replay's
    /// playback speed): a new segment when the frame is more than 2 ms off the current one (pause, resume, skip, a speed change, the fail
    /// slow-down), standing still when the song did not move since the previous frame.
    pub fn step(&mut self, t: i32, now: f64, rate: f64) {
        if self
            .segs
            .last()
            .is_none_or(|&(s0, g0, k)| (s0 as f64 + k * (now - g0) - t as f64).abs() > 2.0)
        {
            self.segs.push((
                t,
                now,
                if !self.segs.is_empty() && t == self.prev {
                    0.0
                } else {
                    rate
                },
            ));
        }
        self.prev = t;
    }

    /// Song ms at game ms `g` (the first segment's start before it).
    pub fn song_at(&self, g: f64) -> i32 {
        let Some(i) = self.segs.partition_point(|s| s.1 <= g).checked_sub(1) else {
            return self.segs.first().map_or(0, |s| s.0);
        };
        let (s0, g0, k) = self.segs[i];
        (s0 as f64 + k * (g - g0)).floor() as i32
    }

    /// Game ms at song ms `s` (the first moment the song was there).
    pub fn game_at(&self, s: i32) -> f64 {
        let Some(i) = self.segs.partition_point(|x| x.0 <= s).checked_sub(1) else {
            return self.segs.first().map_or(0.0, |x| x.1);
        };
        // a segment that never reached `s` (cut short by the next one) ends where the next starts
        let (s0, g0, k) = self.segs[i];
        let g = if k == 0.0 {
            g0
        } else {
            g0 + (s - s0) as f64 / k
        };
        self.segs.get(i + 1).map_or(g, |n| g.min(n.1))
    }
}

/// Cursor smoke (std ruleset), replayed from the input history on stable's 60 Hz update ticks of the game clock
/// (`clock`, the frame at game ms `now`). While the smoke bit (16) is held, each tick lays quads from the last one toward the cursor,
/// `max(2, w * 0.625 * ratio / 4)` window px apart (none while the cursor stands still): alpha 0.6 -> 0 linear over 4 s, random rotation in [0, 10)
/// turning by ±0.25 over 500 ms (ease out). Release, or a closed loop (> 50 quads, the last within 10 px of the first), rewrites the fade of every
/// still-visible quad to 1 -> 0 over 8 s (ease in) starting 2 ms after the previous one's; until its start a quad keeps the alpha it had (stable's update
/// skips transforms that have not begun), so the re-lighting runs along the stroke from its oldest end. Returns (window x, y, rotation, alpha), oldest first.
/// shortcut: the walk starts ≤ 20 s back (strokes re-fading more than 6000 quads at once lose their tail); fine unless that shows.
fn smoke(
    inp: &[judge::Input],
    last_held: Option<usize>,
    clock: &GameClock,
    now: f64,
    tex_w: f32,
    ratio: f32,
    at: impl Fn(f32, f32) -> (f32, f32),
    turn: &dyn Fn(u64) -> (f32, f32),
) -> Vec<(f32, f32, f32, f32)> {
    struct Puff {
        x: f32,
        y: f32,
        s: f64,
        rot: f32,
        turn: f32,
        refade: Option<(f64, f32)>,
    }
    const TICK: f64 = 1000.0 / 60.0;
    if inp.is_empty() {
        return vec![];
    }
    let held = |i: &judge::Input| i.keys & 16 != 0;
    let fade = |p: &Puff, g: f64| 0.6 * (1.0 - linear(((g - p.s) / 4000.0) as f32));
    // start at an unheld frame so the stroke state (last quad, loop count) is right
    let mut from = inp.partition_point(|i| i.t <= clock.song_at(now - 20000.0));
    // `last_held`: the last frame with the key held; none from the walk's start on leaves nothing to draw
    if last_held.is_none_or(|l| l + 1 < from) {
        return vec![];
    }
    while from > 0 && held(&inp[from - 1]) {
        from -= 1
    }
    let (mut done, mut stroke, mut last) =
        (Vec::<Puff>::new(), Vec::<Puff>::new(), None::<(f32, f32)>);
    let clear = |stroke: &mut Vec<Puff>, done: &mut Vec<Puff>, g: f64| {
        let mut k = 0.0;
        for mut p in stroke.drain(..).filter(|p| g < p.s + 4000.0) {
            p.refade = Some((g + k, fade(&p, g)));
            k += 2.0;
            done.push(p)
        }
    };
    let mut j = from.saturating_sub(1);
    // the updates that were ticks (at most one per update, so below 60 fps they fall behind the grid), or the grid when none were recorded (offline renders)
    let start = clock.game_at(inp[j].t);
    let recorded = clock.ticks.lock().unwrap();
    let ticks: Vec<f64> = if recorded.is_empty() {
        ((start / TICK).ceil() as i64..=(now / TICK).floor() as i64)
            .map(|k| k as f64 * TICK)
            .collect()
    } else {
        recorded[recorded.partition_point(|&g| g < start)..recorded.partition_point(|&g| g <= now)]
            .to_vec()
    };
    drop(recorded);
    for g in ticks {
        let st = clock.song_at(g);
        while j + 1 < inp.len() && inp[j + 1].t <= st {
            j += 1
        }
        if !held(&inp[j]) || inp[j].t > st {
            clear(&mut stroke, &mut done, g);
            last = None;
            continue;
        }
        let cur = match inp.get(j + 1) {
            Some(b) => {
                let a = &inp[j];
                let f = (st - a.t) as f32 / (b.t - a.t).max(1) as f32;
                at(a.x + (b.x - a.x) * f, a.y + (b.y - a.y) * f)
            }
            None => at(inp[j].x, inp[j].y),
        };
        let d = last.map_or(0.0, |l| {
            ((cur.0 - l.0).powi(2) + (cur.1 - l.1).powi(2)).sqrt()
        });
        let step = if last.is_some() {
            (tex_w * 0.625 * ratio / 4.0).max(2.0)
        } else {
            2.0
        };
        let n = ((d / step) as i32).max(1);
        if last != Some(cur) {
            let from = last.map_or(cur, |l| {
                let k = d.min(step) / d;
                (l.0 + (cur.0 - l.0) * k, l.1 + (cur.1 - l.1) * k)
            });
            for i in 0..n {
                let f = i as f32 / n as f32;
                let (rot, turn) = turn(g.to_bits() ^ (i as u64) << 54);
                let p = Puff {
                    x: from.0 + (cur.0 - from.0) * f,
                    y: from.1 + (cur.1 - from.1) * f,
                    s: g,
                    rot,
                    turn,
                    refade: None,
                };
                last = Some((p.x, p.y));
                stroke.push(p);
            }
        }
        if stroke.len() > 50
            && last.is_some_and(|l| {
                ((l.0 - stroke[0].x).powi(2) + (l.1 - stroke[0].y).powi(2)).sqrt() < 10.0
            })
        {
            clear(&mut stroke, &mut done, g)
        }
        done.retain(|p| p.refade.is_some_and(|r| g < r.0 + 8000.0));
    }
    done.iter()
        .chain(&stroke)
        .filter_map(|p| {
            let a = match p.refade {
                Some((r, a0)) => {
                    if now < r {
                        a0
                    } else {
                        1.0 - ease_in(((now - r) / 8000.0) as f32)
                    }
                }
                None => fade(p, now),
            };
            (a > 0.0).then(|| {
                (
                    p.x,
                    p.y,
                    p.rot + p.turn * ease_out(((now - p.s) / 500.0) as f32),
                    a,
                )
            })
        })
        .collect()
}

/// New presses in the last 250 ms of the history (the game loop takes the ones after its previous frame): one per new left (M1/K1) and one
/// per new right (M2/K2) press, the same edges as the cursor expand: (press time, position).
fn presses(inp: &[judge::Input], t: i32) -> impl Iterator<Item = (i32, (f32, f32))> + '_ {
    let from = inp.partition_point(|i| i.t <= t - 250).max(1);
    let n = inp.partition_point(|i| i.t <= t);
    (from..n.max(from))
        .flat_map(move |i| {
            [5, 10].map(|m| {
                (inp[i].keys & m != 0 && inp[i - 1].keys & m == 0)
                    .then_some((inp[i].t, (inp[i].x, inp[i].y)))
            })
        })
        .flatten()
}

/// Ripple sprite `age` ms after the press: field 5 (window pixels, no ratio), additive, alpha 0.2 -> 0 linear and
/// scale 0.05 -> 0.5 ease out over 700 ms: (alpha, scale).
fn ripple_frame(age: f64) -> (f32, f32) {
    let f = (age / 700.0).clamp(0.0, 1.0) as f32;
    (0.2 * (1.0 - f), 0.05 + 0.45 * ease_out(f))
}

/// The cursor ripples (spawn wall ms, window px) at wall ms `now`, Centre at the press position.
pub fn draw_ripples(cv: &mut Canvas, sp: &Sprites, ripples: &[(f64, (f32, f32))], now: f64) {
    let Some(r) = &sp.ripple else { return };
    for &(t0, (x, y)) in ripples {
        let (a, sc) = ripple_frame(now - t0);
        sprite(cv, r, x, y, 1.0, sc, 0.0, (255, 255, 255), a, true)
    }
}

/// Cursor expand (skin.ini CursorExpand): 1 -> 1.3 over 100 ms (ease out) on a press, back to 1 over 100 ms on
/// release of both sides; the latest edge decides the phase. A side going down restarts the expand from 1, even while the other is held;
/// K1 added to a held M1 (same side) is no edge.
fn expand_at(inp: &[judge::Input], t: i32) -> f32 {
    Expand::new(inp, t, t).at(t)
}

/// `expand_at` for the times `since..=until`, with the edges it can land on found once (a frame asks for every trail piece's time).
struct Expand<'a> {
    inp: &'a [judge::Input],
    since: i32,
    until: i32,
    edges: Vec<usize>,
}

impl<'a> Expand<'a> {
    fn new(inp: &'a [judge::Input], since: i32, until: i32) -> Self {
        let sides = |i: usize| judge::sides(inp[i].keys);
        // an edge 100 ms or more back has played out to the held / released value, and a release looks one more edge back from its own time
        let from = inp
            .partition_point(|i| i.t <= since.saturating_sub(200))
            .max(1);
        let edges = (from..inp.partition_point(|i| i.t <= until))
            .filter(|&i| sides(i) & !sides(i - 1) != 0 || (sides(i) == 0 && sides(i - 1) != 0))
            .collect();
        Self {
            inp,
            since,
            until,
            edges,
        }
    }
    fn at(&self, t: i32) -> f32 {
        if t < self.since || t > self.until {
            return expand_at(self.inp, t);
        }
        self.below(t, self.inp.partition_point(|i| i.t <= t))
    }
    /// at `t`, from the frames before index `n`
    fn below(&self, t: i32, n: usize) -> f32 {
        let (inp, sides) = (self.inp, |i: usize| judge::sides(self.inp[i].keys));
        let edge = self.edges[..self.edges.partition_point(|&i| i < n)]
            .last()
            .copied()
            .filter(|&i| inp[i].t > t - 100);
        // no edge that recent: a press still held is fully expanded
        edge.map_or(if n > 0 && sides(n - 1) != 0 { 1.3 } else { 1.0 }, |i| {
            let ease = |ms: i32| ease_out(ms as f32 / 100.0);
            if sides(i) != 0 {
                1.0 + 0.3 * ease(t - inp[i].t)
            } else {
                // value reached when the keys came up, then back to 1
                let from = self.below(inp[i].t, i);
                1.0 + (from - 1.0) * (1.0 - ease(t - inp[i].t))
            }
        })
    }
}

static GAME_CLOCK: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

/// The game cursor's size factor (stable's cursor VectorScale: cfg CursorSize × the automatic sizing in play), f32 bits; 1 by default.
static CURSOR_SIZE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x3f80_0000);
/// Sets the game cursor's size factor (`InputManager.UpdateCursorSize`).
pub fn set_cursor_size(v: f32) {
    CURSOR_SIZE.store(v.to_bits(), std::sync::atomic::Ordering::Relaxed)
}
fn cursor_size() -> f32 {
    f32::from_bits(CURSOR_SIZE.load(std::sync::atomic::Ordering::Relaxed))
}
/// The cursor's trail is drawn (osmium's "Cursor trail" option, cfg CursorTrail; stable always draws it): on by default.
/// the play cursor's colour factor while it's drawn (f32 bits; 0: white)
static CURSOR_GREY: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
static CURSOR_TRAIL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
/// Turns the cursor trail on / off (osmium's option; with `extras` off it stays on, as in stable).
pub fn set_cursor_trail(on: bool) {
    CURSOR_TRAIL.store(
        on || !crate::extras::enabled(),
        std::sync::atomic::Ordering::Relaxed,
    )
}
/// Spin the cursor on one process-wide clock from now on (the game): stable's cursor is a single global sprite whose rotation loop runs on
/// the game clock (sprite clock 0), so it never jumps between screens / song time / pause. Without it (offline renders) it follows `t`.
pub fn use_game_clock() {
    GAME_CLOCK.get_or_init(std::time::Instant::now);
}

/// skin.ini CursorRotate (default on): one turn per 10 s; `age`: ms before the frame (trail copies).
fn cursor_angle(sp: &Sprites, t: i32, age: i32) -> f32 {
    let at = GAME_CLOCK
        .get()
        .map_or(t, |c| c.elapsed().as_millis() as i32 - age);
    if sp.ini.bool("CursorRotate", true) {
        (at.rem_euclid(10000) as f32 / 10000.0) * std::f32::consts::TAU
    } else {
        0.0
    }
}

/// Cursor sprite at `pos`: origin Centre, or TopLeft when skin.ini CursorCentre is off.
fn cursor_sprite(
    cv: &mut Canvas,
    sp: &Sprites,
    s: &Sp,
    pos: (f32, f32),
    ratio: f32,
    scale: f32,
    ang: f32,
    alpha: f32,
) {
    let (mut x, mut y) = pos;
    if !sp.ini.bool("CursorCentre", true) {
        let (hw, hh) = (
            s.img.w as f32 / s.scale as f32 * 0.625 * ratio * scale / 2.0,
            s.img.h as f32 / s.scale as f32 * 0.625 * ratio * scale / 2.0,
        );
        (x, y) = (
            x + hw * ang.cos() - hh * ang.sin(),
            y + hw * ang.sin() + hh * ang.cos(),
        );
    }
    blit_rot(
        cv,
        s,
        x,
        y,
        ratio,
        0.625 * scale,
        ang,
        (255, 255, 255),
        alpha,
    );
}

#[cfg(test)]
mod judgement_tests {
    use super::judgement_frame;
    use super::{hit_lighting_frame, star_frame};

    #[test]
    fn pre_hit_dim() {
        use super::dimmed;
        assert_eq!(dimmed((255, 189, 149), false, 1000, 0), (191, 141, 111));
        assert_eq!(dimmed((255, 189, 149), false, 1000, 650), (223, 165, 130));
        assert_eq!(dimmed((255, 189, 149), false, 1000, 700), (255, 189, 149));
        assert_eq!(dimmed((255, 255, 255), true, 1000, 0), (195, 195, 195));
        assert_eq!(dimmed((255, 255, 255), true, 1000, 2000), (255, 255, 255));
    }

    #[test]
    fn reverse_arrow_pulse_and_end() {
        use super::{arrow_phase, end_gone};
        // cycles from the appear time 100; the last one (700..850) is cut to 150 ms
        assert_eq!(arrow_phase(100, 850, 50), 0.0);
        assert_eq!(arrow_phase(100, 850, 250), 0.5);
        assert_eq!(arrow_phase(100, 850, 775), 0.5);
        assert_eq!(arrow_phase(100, 850, 900), 1.0);
        // repeat at 1000, slider end 2000: tracked through it -> 240 ms hit animation; released at 1100 -> cut; untracked / Hidden -> gone at 1000
        assert_eq!(end_gone(1000, 2000, [(500, 1500)].into_iter(), false), 1240);
        assert_eq!(end_gone(1000, 2000, [(500, 1100)].into_iter(), false), 1100);
        assert_eq!(
            end_gone(1000, 2000, [(500, 900), (1050, 2000)].into_iter(), false),
            1000
        );
        assert_eq!(end_gone(1000, 2000, [(500, 1500)].into_iter(), true), 1000);
        // the end itself: the span closes when the slider is judged
        assert_eq!(end_gone(2000, 2000, [(500, 2000)].into_iter(), false), 2240);
    }

    #[test]
    fn smoke_strokes() {
        use super::GameClock;
        let i = |t, x, keys| osm_beatmap::judge::Input { t, x, y: 0.0, keys };
        let id = |x: f32, y: f32| (x, y);
        let c = GameClock::song_rate(0);
        let smoke = |inp: &[osm_beatmap::judge::Input], t: i32| {
            super::smoke(
                inp,
                inp.iter().rposition(|i| i.keys & 16 != 0),
                &c,
                t as f64,
                12.8,
                2.0,
                id,
                &|_| (0.0, 0.1),
            )
        };
        // held 0..1000 moving 0 -> 100 px (1.67 px per tick, under the 4 px step of a 12.8 px texture at ratio 2): one quad per tick on the cursor
        let inp = [i(0, 0.0, 16), i(1000, 100.0, 16), i(1001, 100.0, 0)];
        let held = smoke(&inp, 500);
        assert!(held.len() == 30 && held.iter().all(|p| p.3 <= 0.6 && p.3 > 0.5));
        assert!(held
            .windows(2)
            .all(|w| (w[1].0 - w[0].0 - 100.0 / 60.0).abs() < 0.1));
        // a 40 px jump in one tick: first quad at last + 4, then n = 40 / 4 quads lerped from there toward the cursor (4 + 3.6 i)
        let jump = smoke(&[i(0, 0.0, 16), i(16, 0.0, 16), i(17, 40.0, 16)], 40);
        assert_eq!(
            jump.iter().map(|p| p.0.round() as i32).collect::<Vec<_>>(),
            [0, 4, 8, 11, 15, 18, 22, 26, 29, 33, 36]
        );
        // released at the 1016.7 tick: quad k keeps its alpha until 1016 + 2k, then 1 -> 0 (ease in) over 8 s; so 20 ms after the release the
        // first 10 have re-lit and the rest still hold their 4 s fade value
        let after = smoke(&inp, 1036);
        assert!(
            after[..10].iter().all(|p| p.3 > 0.99) && after[10..].iter().all(|p| p.3 < 0.6),
            "{:?}",
            after.iter().map(|p| p.3).collect::<Vec<_>>()
        );
        assert!(smoke(&inp, 10000).is_empty());
        // never held: nothing
        assert!(smoke(&[i(0, 0.0, 1), i(500, 50.0, 1)], 400).is_empty());
        // 30 fps updates: the 60 Hz clock ticks once per update, so half the grid's quads, each at its update's cursor
        let c30 = GameClock::song_rate(0);
        let mut sixty = osm_beatmap::judge::SixtyClock::default();
        for f in 0..=15 {
            let now = f as f64 * 1000.0 / 30.0;
            if sixty.tick(now) {
                c30.sixty_tick(now)
            }
        }
        let slow = super::smoke(
            &inp,
            inp.iter().rposition(|i| i.keys & 16 != 0),
            &c30,
            500.0,
            12.8,
            2.0,
            id,
            &|_| (0.0, 0.1),
        );
        assert_eq!(slow.len(), 16);
        assert!(slow
            .windows(2)
            .all(|w| (w[1].0 - w[0].0 - 100.0 / 30.0).abs() < 0.1));
    }

    #[test]
    fn game_clock_through_pause_and_rate() {
        use super::GameClock;
        let mut c = GameClock::default();
        // DT (1.5 song ms per wall ms) from song 0 at wall 100; paused at song 1500 (wall 1100) until wall 3100, then playing again
        for g in (100..=1100).step_by(5) {
            c.step((g - 100) * 3 / 2, g as f64, 1.5)
        }
        for g in (1105..3100).step_by(5) {
            c.step(1500, g as f64, 1.5)
        }
        for g in (3100..4000).step_by(5) {
            c.step(1500 + (g - 3100) * 3 / 2, g as f64, 1.5)
        }
        // segments start where the drift passes 2 ms, so a few ms of slack after each change
        assert_eq!((c.song_at(600.0), c.song_at(2000.0)), (750, 1500));
        assert!((c.song_at(3600.0) - 2250).abs() <= 3);
        assert!(
            (c.game_at(750) - 600.0).abs() < 1.0 && (c.game_at(2250) - 3600.0).abs() < 4.0,
            "{c:?}"
        );
        // a replay at 2x (song 3 ms per wall ms with DT): one segment, the song ms between frames on the right game ms
        let mut c = GameClock::default();
        for g in (0..=1000).step_by(16) {
            c.step(g * 3, g as f64, 3.0)
        }
        assert_eq!(c.segs.len(), 1);
        assert!((c.game_at(1500) - 500.0).abs() < 1e-9);
    }

    #[test]
    fn cursor_expand_follows_sides() {
        let i = |t, keys| osm_beatmap::judge::Input {
            t,
            x: 0.0,
            y: 0.0,
            keys,
        };
        // M1 at 0, K1 added at 50 (same side): no restart; M2 at 200 restarts from 1; M1 up at 300 with M2 held: no shrink
        let inp = [
            i(-10, 0),
            i(0, 1),
            i(50, 5),
            i(200, 7),
            i(300, 6),
            i(400, 0),
        ];
        assert_eq!(super::expand_at(&inp, 100), 1.3);
        assert!(super::expand_at(&inp, 210) < 1.3);
        assert_eq!(super::expand_at(&inp, 350), 1.3);
        assert!(super::expand_at(&inp, 450) < 1.3 && super::expand_at(&inp, 500) == 1.0);
        // the bounded edge search gives what a search over the whole history does, bit for bit
        fn full(inp: &[osm_beatmap::judge::Input], t: i32) -> f32 {
            let n = inp.partition_point(|i| i.t <= t);
            let sides = |i: usize| osm_beatmap::judge::sides(inp[i].keys);
            let edge = (1..n)
                .rev()
                .find(|&i| sides(i) & !sides(i - 1) != 0 || (sides(i) == 0 && sides(i - 1) != 0));
            edge.map_or(if n > 0 && sides(n - 1) != 0 { 1.3 } else { 1.0 }, |i| {
                let ease = |ms: i32| super::ease_out(ms as f32 / 100.0);
                if sides(i) != 0 {
                    1.0 + 0.3 * ease(t - inp[i].t)
                } else {
                    1.0 + (full(&inp[..i], inp[i].t) - 1.0) * (1.0 - ease(t - inp[i].t))
                }
            })
        }
        let (mut seed, mut time) = (1u32, 0);
        let mut rnd = |m: u32| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 16) % m
        };
        let inp: Vec<_> = (0..400)
            .map(|_| {
                time += rnd(90) as i32;
                i(time, rnd(16) as i32)
            })
            .collect();
        for t in -5..time + 300 {
            assert_eq!(
                super::expand_at(&inp, t).to_bits(),
                full(&inp, t).to_bits(),
                "at {t}"
            )
        }
        let frame = super::Expand::new(&inp, 2000, 3000);
        for t in 1500..3500 {
            assert_eq!(frame.at(t).to_bits(), full(&inp, t).to_bits(), "at {t}")
        }
    }

    #[test]
    fn ripples_on_new_presses() {
        let i = |t, keys| osm_beatmap::judge::Input {
            t,
            x: t as f32,
            y: 0.0,
            keys,
        };
        // K1 down at 10 (bits 1|4), M2 joins at 20, both held, K1 again after a release at 40; the press at 10 is out of the 250 ms window at 265
        let inp = [i(0, 0), i(10, 5), i(20, 7), i(30, 7), i(35, 0), i(40, 4)];
        let at = |t| {
            super::presses(&inp, t)
                .map(|(pt, p)| (pt, p.0 as i32))
                .collect::<Vec<_>>()
        };
        assert_eq!(at(100), [(10, 10), (20, 20), (40, 40)]);
        assert_eq!(at(265), [(20, 20), (40, 40)]);
        assert_eq!(super::ripple_frame(0.0), (0.2, 0.05));
        assert_eq!(super::ripple_frame(800.0), (0.0, 0.5));
    }

    #[test]
    fn hud_break_tween() {
        let hb = Some((1000, 5001));
        assert_eq!(
            super::hud_tween(None, 3000, 500.0, super::linear, super::linear),
            0.0
        );
        assert_eq!(
            super::hud_tween(hb, 1250, 500.0, super::linear, super::linear),
            0.5
        );
        assert_eq!(
            super::hud_tween(hb, 5000, 500.0, super::linear, super::linear),
            1.0
        );
        assert_eq!(
            super::hud_tween(hb, 5251, 500.0, super::linear, super::linear),
            0.5
        );
        assert_eq!(
            super::hud_tween(hb, 9000, 1000.0, super::ease_in, super::ease_out),
            0.0
        );
        // a show starting mid-hide eases back from where the hide got to
        assert_eq!(
            super::hud_tween(Some((0, 250)), 250, 500.0, super::linear, super::linear),
            0.5
        );
    }
    #[test]
    fn hit_lighting_and_stars() {
        // new-style skin branch: fade in 200, out over [400, 1400]; scale 0.8 -> 1.2 over 600, kiai-independent
        assert_eq!(hit_lighting_frame(0, false, true), (0.0, 0.8));
        assert_eq!(
            hit_lighting_frame(300, true, true),
            (1.0, hit_lighting_frame(300, false, true).1)
        );
        assert_eq!(hit_lighting_frame(600, false, true), (0.8, 1.2));
        assert_eq!(hit_lighting_frame(1400, true, true), (0.0, 1.2));
        // star 3 starts 30 ms after the kiai start at its corner, then rises
        let d = super::fountain_draws(&mut osm_beatmap::random::Random::new(5), false);
        assert!(star_frame(&d, 1000, false, 3, 853.0, 1029).is_none());
        let (x, y, sc, a, _) = star_frame(&d, 1000, false, 3, 853.0, 1030).unwrap();
        assert_eq!((x, y, sc, a), (30.0, 490.0, 1.0, 1.0));
        let (x, y, ..) = star_frame(&d, 1000, true, 3, 853.0, 1230).unwrap();
        assert!(x < 823.0 && y < 400.0);
        // a pair shares its life, scale and rotation; only the velocity differs
        let (l, r) = (
            star_frame(&d, 1000, false, 3, 853.0, 1100).unwrap(),
            star_frame(&d, 1000, true, 3, 853.0, 1100).unwrap(),
        );
        assert!(l.2 == r.2 && l.3 == r.3 && l.4 == r.4 && l.0 != r.0);
    }

    #[test]
    fn break_rank_timing() {
        use super::break_rank_frame;
        assert_eq!(break_rank_frame(0, 8000), (0.0, 0.0, 0.8));
        assert_eq!(break_rank_frame(700, 8000).0, 1.0);
        assert!(
            (break_rank_frame(1600, 8000).2 - 1.3).abs() < 1e-6
                && break_rank_frame(1600, 8000).1 == 0.0
        );
        assert_eq!(break_rank_frame(7000, 8000).0, 1.0);
        assert_eq!(break_rank_frame(7300, 8000).0, 0.0);
    }

    #[test]
    fn warning_flash_timing() {
        // preempt 1200 → extra 2; 3000 ms break: 5 + 2 blinks from end − 1000; 300 ms break: 2 + 2 from end − 400
        assert_eq!(
            super::warning_flashes(&[(1000, 4000), (5000, 5300)], 7000, 1200, false),
            [(3000, 7), (4900, 4), (4900, 7)]
        );
        assert_eq!(super::warning_flashes(&[], 7000, 450, true), []);
    }

    #[test]
    fn section_pass_fail_timing() {
        use super::{section_alpha, section_time};
        assert_eq!(section_time(0, 2880), None);
        assert_eq!(section_time(0, 4000), Some(1120));
        assert_eq!(section_time(0, 10000), Some(5000));
        assert_eq!(
            [0, 20, 100, 160, 230, 280, 1280].map(|d| section_alpha(true, d)),
            [0.0, 1.0, 0.0, 1.0, 0.0, 1.0, 1.0]
        );
        assert_eq!(
            [20, 130, 230, 280, 1380, 1480].map(|d| section_alpha(false, d)),
            [0.0, 1.0, 0.0, 1.0, 0.5, 0.0]
        );
    }

    #[test]
    fn particle_frames() {
        use super::{judgement_glow_frame, particle_burst, particle_judgement_frame};
        assert_eq!(particle_judgement_frame(0), (0.0, 0.9));
        assert_eq!(particle_judgement_frame(80).0, 1.0);
        assert_eq!(particle_judgement_frame(1100), (0.0, 1.05));
        assert!(
            (judgement_glow_frame(40).0 - 0.5).abs() < 1e-6 && judgement_glow_frame(340).0 == 0.0
        );
        let d = super::particle_draws(&mut osm_beatmap::random::Random::new(1234));
        let start: Vec<_> = particle_burst(&d, 0).collect();
        assert_eq!(start.len(), 150);
        // every particle stays within 70 texels, and all have faded by 1200 ms
        assert!(particle_burst(&d, 600).all(|(x, y, a)| x.hypot(y) <= 70.0 && a < 1.0));
        assert_eq!(particle_burst(&d, 1200).count(), 0);
    }

    #[test]
    fn judgement_timeline() {
        assert_eq!(judgement_frame(0), (0.0, 0.6));
        assert!((judgement_frame(60).0 - 0.5).abs() < 1e-6);
        assert_eq!(judgement_frame(100).1, 1.1);
        assert_eq!(judgement_frame(168), (1.0, 1.0));
        assert_eq!(judgement_frame(500), (1.0, 1.0));
        assert!((judgement_frame(800).0 - 0.5).abs() < 1e-6);
        assert_eq!(judgement_frame(1100).0, 0.0);
    }
}

#[cfg(test)]
mod slider_anim_tests {
    use super::*;

    #[test]
    fn smoothed_cursor_path_passes_the_frames_and_curves_between() {
        let f = |t: i32, x: f32, y: f32| judge::Input { t, x, y, keys: 0 };
        // a straight, even path stays straight
        let line = [
            f(0, 0.0, 0.0),
            f(16, 16.0, 0.0),
            f(32, 32.0, 0.0),
            f(48, 48.0, 0.0),
        ];
        let p = smooth_path_pos(&line, 2, 24.0);
        assert!((p.0 - 24.0).abs() < 1e-4 && p.1.abs() < 1e-4);
        // a corner: through the frames, and rounded off (bulges past the straight segment)
        let corner = [
            f(0, 0.0, 0.0),
            f(16, 16.0, 0.0),
            f(32, 16.0, 16.0),
            f(48, 16.0, 32.0),
        ];
        assert_eq!(smooth_path_pos(&corner, 1, 0.0), (0.0, 0.0));
        assert_eq!(smooth_path_pos(&corner, 2, 32.0), (16.0, 16.0));
        assert!(smooth_path_pos(&corner, 2, 24.0).0 > 16.0);
        // a gap over 100 ms stays straight
        let gap = [
            f(0, 0.0, 0.0),
            f(16, 16.0, 0.0),
            f(500, 16.0, 100.0),
            f(516, 0.0, 100.0),
        ];
        assert_eq!(smooth_path_pos(&gap, 2, 258.0), (16.0, 50.0));
    }

    #[test]
    fn combo_counts_down_and_fades() {
        let ev = [
            (1000, 1),
            (1100, 2),
            (1200, 50),
            (2000, 0),
            (2100, 0),
            (3000, 1),
        ];
        let run = |last: usize| {
            (0..=last)
                .rev()
                .take_while(|&i| (ev[i].1 > 0) == (ev[last].1 > 0))
                .last()
                .unwrap_or(last)
        };
        let at = |t| combo_display(&ev, |e| *e, t, run);
        assert_eq!(at(500), (0, 0.0, i32::MIN));
        assert_eq!(at(1060), (1, 0.5, 1000)); // fade in
        assert_eq!(at(1500).0, 50);
        assert_eq!(at(2000).0, 49); // one per update from the break
        assert_eq!(at(2050).0, 25);
        let end = 2000.0 + 49.0 / 0.48f64;
        assert_eq!(at(end.ceil() as i32).0, 0);
        assert!(
            (at((end + 60.0) as i32).1 - 0.5).abs() < 0.02,
            "0x fading out"
        );
        assert_eq!(at(2500).1, 0.0);
        assert_eq!(at(3060), (1, 0.5, 3000));
        // events that keep the combo (spinner spins) don't restart the pop
        let ev = [(1000, 5), (1100, 5), (1200, 5)];
        let run = |_: usize| 0;
        assert_eq!(combo_display(&ev, |e| *e, 1250, run).2, 1000);
    }

    #[test]
    fn layer_fade_is_frame_rate_independent() {
        // 0 -> 1 in 1/0.07 = 14.3 frames of 60 Hz, the same at 240 Hz
        let run = |hz: f64| {
            let (mut a, mut n) = (0.0f32, 0);
            while a < 1.0 {
                a = step_layer(a, 1.0, 1000.0 / hz);
                n += 1
            }
            n as f64 / hz
        };
        assert!(
            (run(60.0) - 15.0 / 60.0).abs() < 1e-9 && (run(240.0) - 0.2417).abs() < 0.005,
            "{} {}",
            run(60.0),
            run(240.0)
        );
        assert_eq!(step_layer(0.05, 0.0, 16.67), 0.0);
        assert_eq!(
            (
                playfield_target(-1001, 6001, false),
                playfield_target(-1000, 6001, false),
                playfield_target(-5000, 6000, false),
                playfield_target(9000, 0, true)
            ),
            (0.0, 1.0, 1.0, 0.0)
        );
    }

    #[test]
    fn fail_fx_is_continuous_and_spin_follows_the_object() {
        // a fixed draw per sprite key, like `Draws`
        let spin = |k: u64| if k.is_multiple_of(3) { 0.015 } else { -0.012 };
        let img = Arc::new(Image {
            w: 1,
            h: 1,
            rgba: vec![255; 4],
        });
        let sp = |cx: f32| Cmd::Sprite {
            img: img.clone(),
            cx,
            cy: 200.0,
            w: 1.0,
            h: 1.0,
            ang: 0.0,
            uv: [0.0, 0.0, 1.0, 1.0],
            tint: [1.0; 3],
            alpha: 1.0,
            additive: false,
        };
        let run = |cx: f32, n: f32| {
            let mut c = [sp(cx)];
            fail_fx(
                &mut c,
                n,
                &[(0..1, Some(7), 0.0)],
                std::slice::from_ref(&(0..1)),
                100.0,
                1.0,
                &spin,
            );
            match &c[0] {
                Cmd::Sprite { cy, ang, alpha, .. } => (*cy, *ang, *alpha),
                _ => unreachable!(),
            }
        };
        assert_eq!(run(10.0, 0.0), (200.0, 0.0, 1.0));
        // a moving sprite of the same object keeps its spin; between ticks the values lie between the ticks' values
        assert_eq!(run(10.0, 3.0).1, run(300.0, 3.0).1);
        let (a, b, m) = (run(10.0, 3.0), run(10.0, 4.0), run(10.0, 3.5));
        assert!(
            a.0 < m.0
                && m.0 < b.0
                && a.1.abs() < m.1.abs()
                && m.1.abs() < b.1.abs()
                && b.2 < m.2
                && m.2 < a.2
        );
        assert!((b.0 - (100.0 + 100.0 * 1.01f32.powi(4))).abs() < 1e-3);
        // a slider body turns rigidly around its texture's top-left corner, which falls from the window top
        let mut b = [Cmd::Body {
            path: vec![(110.0, 110.0), (310.0, 110.0)],
            radius: 10.0,
            tex: Box::new([[1.0; 4]; 128]),
            alpha: 1.0,
            tint: [1.0; 3],
            additive: false,
        }];
        fail_fx(
            &mut b,
            100.0,
            &[(0..1, Some(3), 0.0)],
            &[],
            100.0,
            1.0,
            &spin,
        );
        if let Cmd::Body { path, .. } = &b[0] {
            let (d, len) = (
                (path[0].0 - 100.0).hypot(path[0].1 - 100.0 * 1.01f32.powi(100)),
                (path[1].0 - path[0].0).hypot(path[1].1 - path[0].1),
            );
            assert!(
                (d - 200f32.sqrt()).abs() < 1e-2
                    && (len - 200.0).abs() < 1e-2
                    && (path[1].1 - path[0].1).abs() > 150.0
            );
        }
        // an already rotated sprite: no random, 0.01 per tick away from 0
        let mut c = [sp(10.0)];
        if let Cmd::Sprite { ang, .. } = &mut c[0] {
            *ang = -1.0
        }
        fail_fx(&mut c, 3.0, &[(0..1, Some(7), 0.0)], &[], 100.0, 1.0, &spin);
        assert!(matches!(c[0], Cmd::Sprite { ang, .. } if (ang + 1.03).abs() < 1e-6));
    }

    fn slider() -> osm_beatmap::slider::SliderInfo {
        let bm = osm_beatmap::parse("osu file format v14\n[Difficulty]\nCircleSize:4\nSliderMultiplier:1\nSliderTickRate:1\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n100,100,1000,2,0,L|300:100,2,200\n");
        osm_beatmap::slider::SliderInfo::new(&bm, 0).unwrap()
    }

    #[test]
    fn shake_keyframes() {
        let sh = [(1, 1000), (2, 1000), (2, 1010)];
        assert_eq!(
            [999, 1000, 1010, 1020, 1030, 1050, 1080, 1110, 1120].map(|t| shake_x(&sh, 1, t)),
            [0.0, 0.0, 4.0, 8.0, 0.0, 0.0, 8.0, 4.0, 0.0]
        );
        assert_eq!(shake_x(&sh, 2, 1015), 2.0); // the 1010 shake replaced the 1000 one
    }

    #[test]
    fn ball_cycles_forward_then_backward() {
        let sl = slider();
        // 200 px at 200 px/s * ... pass length from the path; 16.67 ms per frame when fast
        let f: Vec<usize> = (0..6)
            .map(|i| ball_frame(&sl, 10, sl.start + i * 17))
            .collect();
        assert_eq!(f, vec![0, 1, 2, 3, 4, 5], "{f:?}");
        let pass = (1000.0 * 200.0 / sl.velocity) as i32;
        let (a, b) = (
            ball_frame(&sl, 10, sl.start + pass - 2),
            ball_frame(&sl, 10, sl.start + pass + 40),
        );
        assert!(
            b == (a + 10 - 2) % 10 || b == (a + 10 - 3) % 10,
            "second pass runs backwards: {a} -> {b}"
        );
    }

    #[test]
    fn follow_circle_only_fades_after_tracking_stopped() {
        let sl = slider();
        let to_open = sl.score_points[0] + 50; // still tracking: "now"
                                               // 60 ms before the next score point nothing fades while the span is open
        let t = sl.score_points[1] - 60;
        let (a, s) = follow_frame(&sl, sl.start, t + 1, t).unwrap();
        assert_eq!(a, 1.0);
        assert!(s <= 1.1);
        let _ = to_open;
        // once tracking stopped (to < t) the fade/grow towards the next point applies
        let (a2, s2) = follow_frame(&sl, sl.start, sl.score_points[0], t).unwrap();
        assert!(a2 < 1.0 && s2 > 1.0);
    }
}

#[cfg(test)]
mod cinema_tests {
    use crate::{draw::Cmd, Scene};

    #[test]
    fn animated_skin_health_bar_uses_the_ki_layout() {
        // a skin with only `scorebar-colour-0` (no plain file, no marker) owns the bar: no built-in marker knob
        let dir = std::env::temp_dir().join(format!("osm-kibar-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("scorebar-colour-0.png"),
            crate::screenshot::encode(&[0; 3], 1, 1, false).unwrap(),
        )
        .unwrap();
        let res = osm_assets::builtin();
        let b: Vec<&osm_assets::Resources> = res.iter().collect();
        let sp = super::Sprites::load(&osm_assets::SkinLookup {
            beatmap_dir: None,
            skin_dir: Some(dir.clone()),
            builtin: &b,
            hires: true,
        })
        .unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(!sp.bar.unwrap().3);
    }

    #[test]
    fn live_fed_scene_draws_like_a_fresh_one() {
        // what a live scene keeps between snapshots (derived results, combo runs, HP gains, hit errors, meter) must match a rebuild
        use osm_beatmap::judge::{Input, Opts, Session};
        let res = osm_assets::builtin();
        let b: Vec<&osm_assets::Resources> = res.iter().collect();
        let sp = super::Sprites::load(&osm_assets::SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: false,
        })
        .unwrap();
        let objs: String = (0..12)
            .map(|i| format!("{},192,{},1,0,0:0:0:0:\n", 40 + 40 * i, 1000 + 400 * i))
            .collect();
        let bm = osm_beatmap::parse(&format!("osu file format v14\n[Difficulty]\nApproachRate:9\nOverallDifficulty:5\nHPDrainRate:5\n[TimingPoints]\n0,400,4,1,0,100,1,0\n[HitObjects]\n{objs}"));
        // every fourth circle missed, the rest hit 20 ms late
        let mut inputs = vec![];
        for (i, o) in bm.hit_objects.iter().enumerate() {
            let (x, y) = (o.x as f32, o.y as f32);
            inputs.push(Input {
                t: o.time - 200,
                x,
                y,
                keys: 0,
            });
            if i % 4 != 3 {
                inputs.push(Input {
                    t: o.time + 20,
                    x,
                    y,
                    keys: 1,
                });
                inputs.push(Input {
                    t: o.time + 60,
                    x,
                    y,
                    keys: 0,
                })
            }
        }
        let mut session = Session::new(&bm, 0, Opts::default());
        let mut live = Scene::from_judged(&bm, 0, session.snapshot(&bm, true));
        let (mut sent, mut k) = (session.input_count(), 0);
        for t in 0..7000 {
            while k < inputs.len() && inputs[k].t <= t {
                session.push(inputs[k]);
                k += 1
            }
            session.advance_to(t + 1);
            if t % 5 == 0 {
                live.update(session.snapshot_after(&bm, true, sent));
                sent = session.input_count()
            }
            if t % 400 != 0 {
                continue;
            }
            for meter in [1, 2] {
                let mut fresh = Scene::from_judged(&bm, 0, session.snapshot(&bm, true));
                (live.score_meter, fresh.score_meter, live.draws) =
                    (meter, meter, Default::default());
                let a = live.draw_skinned(t, 320, 240, &sp).raster();
                fresh.draws = live.draws.copy();
                assert!(
                    a == fresh.draw_skinned(t, 320, 240, &sp).raster(),
                    "t {t} meter {meter}"
                );
            }
        }
        assert!(
            session.events().iter().any(|e| e.code < 0)
                && session.events().iter().any(|e| e.code > 0)
        );
    }

    #[test]
    fn cinema_draws_only_faint_objects_and_hides_the_cursor() {
        let res = osm_assets::builtin();
        let b: Vec<&osm_assets::Resources> = res.iter().collect();
        let sp = super::Sprites::load(&osm_assets::SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        })
        .unwrap();
        let bm = osm_beatmap::parse("[Difficulty]\nApproachRate:5\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n256,192,1000,1,0\n");
        let alpha = |c: &Cmd| match c {
            Cmd::Sprite { alpha, .. } | Cmd::Tris { alpha, .. } | Cmd::Body { alpha, .. } => {
                Some(*alpha)
            }
            _ => None,
        };
        let plain = Scene::new(&bm, 0x800).draw_skinned(900, 640, 480, &sp);
        let mut scene = Scene::new(&bm, 0x800 | crate::modselect::CINEMA);
        let cv = scene.draw_skinned(900, 640, 480, &sp);
        let cur = cv.cursor.unwrap();
        assert!(
            cur > 0 && cv.cmds[..cur].iter().filter_map(alpha).all(|a| a <= 0.01),
            "objects at 0.01"
        );
        assert!(
            cv.cmds.len() - cur == plain.cmds.len() - plain.cursor.unwrap(),
            "cursor drawn until the player hides it"
        );
        assert!(cur < plain.cursor.unwrap(), "HUD dropped");
        // the player hid it 300 ms ago: nothing visible from the cursor on
        scene.cursor_out = Some(0.0);
        scene.clock = Some((super::GameClock::song_rate(0), 300.0));
        let cv = scene.draw_skinned(900, 640, 480, &sp);
        assert!(
            cv.cmds[cv.cursor.unwrap()..]
                .iter()
                .filter_map(alpha)
                .all(|a| a == 0.0),
            "cursor hidden"
        );
    }

    #[test]
    fn mod_icons_pop_in_then_fade_out_outside_replays() {
        use super::mod_icon_frame as f;
        assert_eq!(f(-1.0, false), Some((0.0, 2.0)));
        assert_eq!(f(200.0, false), Some((0.5, 1.25)));
        assert_eq!(f(400.0, false), Some((1.0, 1.0)));
        // the 5 s fade-out takes over: 1 − 401/5000
        assert!((f(401.0, false).unwrap().0 - (1.0 - 401.0 / 5000.0)).abs() < 1e-6);
        assert_eq!(f(5001.0, false), None);
        assert_eq!(f(60000.0, true), Some((1.0, 1.0)), "replay mode keeps them");
    }

    #[test]
    fn hud_follows_the_interface_layer_alpha() {
        let res = osm_assets::builtin();
        let b: Vec<&osm_assets::Resources> = res.iter().collect();
        let sp = super::Sprites::load(&osm_assets::SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        })
        .unwrap();
        let bm = osm_beatmap::parse("[Difficulty]\nApproachRate:5\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n256,192,1000,1,0\n");
        // score / accuracy (top right) and combo (bottom left) at the start of the play
        let visible = |hud: f32| {
            let mut scene = Scene::new(&bm, 0x40);
            scene.layers = (1.0, hud, 1.0);
            scene
                .draw_skinned(0, 640, 480, &sp)
                .cmds
                .iter()
                .filter(|c| {
                    matches!(c, Cmd::Sprite { cx, cy, alpha, .. }
                if *alpha > 0.0 && ((*cx > 440.0 && *cy < 60.0) || (*cx < 200.0 && *cy > 420.0)))
                })
                .count()
        };
        assert!(visible(1.0) > 0);
        assert_eq!(
            visible(0.0),
            0,
            "nothing of the HUD before the interface layer fades in"
        );
    }

    #[test]
    fn the_health_bar_knob_is_over_the_rest_of_the_hud() {
        let res = osm_assets::builtin();
        let b: Vec<&osm_assets::Resources> = res.iter().collect();
        let sp = super::Sprites::load(&osm_assets::SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        })
        .unwrap();
        let bm = osm_beatmap::parse("[Difficulty]\nApproachRate:5\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n256,192,1000,1,0\n");
        let mut scene = Scene::new(&bm, 0x40);
        scene.layers = (1.0, 1.0, 1.0);
        let cmds = scene.draw_skinned(500, 640, 480, &sp).cmds;
        let pos = |img: &std::sync::Arc<osm_assets::Image>| {
            cmds.iter().rposition(
                |c| matches!(c, Cmd::Sprite { img: i, .. } if std::sync::Arc::ptr_eq(i, img)),
            )
        };
        let (_, cols, knobs, _) = sp.bar.as_ref().unwrap();
        let knob = pos(&knobs[0].as_ref().unwrap().img).expect("the knob is drawn");
        // the score / accuracy digits (score font), the combo (combo font) and the bar's colour all come before it
        let digits = sp
            .font
            .iter()
            .chain(&sp.combo_font)
            .filter_map(|(_, g)| pos(&g.img))
            .max()
            .expect("score digits are drawn");
        assert!(
            knob > digits && knob > pos(&cols[0].img).unwrap(),
            "knob at {knob}, last digit at {digits}"
        );
    }

    #[test]
    fn with_a_lazer_layout_the_knob_is_over_its_ruleset_section() {
        let res = osm_assets::builtin();
        let b: Vec<&osm_assets::Resources> = res.iter().collect();
        let mut sp = super::Sprites::load(&osm_assets::SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        })
        .unwrap();
        let bm = osm_beatmap::parse("[Difficulty]\nApproachRate:5\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n256,192,1000,1,0\n");
        let mut scene = Scene::new(&bm, 0x40);
        scene.layers = (1.0, 1.0, 1.0);
        let knob_img = sp.bar.as_ref().unwrap().2[0].as_ref().unwrap().img.clone();
        // no global section (the health bar stays stable's), and an osu! section without / with a text item
        let mut draw = |osu: &str| {
            sp.layout = crate::extras::hud_layout::Layout::parse(&format!(
                r#"{{ "Version": 1, "DrawableInfo": {{ {osu} }} }}"#
            ));
            let cmds = scene.draw_skinned(500, 640, 480, &sp).cmds;
            (cmds.iter().rposition(|c| matches!(c, Cmd::Sprite { img, .. } if std::sync::Arc::ptr_eq(img, &knob_img))).expect("the knob is drawn"), cmds.len())
        };
        let text = r#"{ "Type": "osu.Game.Skinning.Components.TextElement, osu.Game" }"#;
        let (k0, n0) = draw(r#""osu": []"#);
        let (k1, n1) = draw(&format!(r#""osu": [{text}]"#));
        assert!(n1 > n0, "the text item is drawn");
        assert_eq!(
            k1 - k0,
            n1 - n0,
            "the text item goes before (under) the knob"
        );
        // the layout places the bar itself (global section), a text item after it: the knob is still on top
        let bar = r#"{ "Type": "osu.Game.Skinning.LegacyHealthDisplay, osu.Game" }"#;
        let (k2, n2) = draw(&format!(r#""global": [{bar}], "osu": []"#));
        let (k3, n3) = draw(&format!(r#""global": [{bar}, {text}], "osu": [{text}]"#));
        assert!(n3 > n2, "the text items are drawn");
        assert_eq!(
            k3 - k2,
            n3 - n2,
            "the text items go before (under) the knob"
        );
    }

    #[test]
    fn fading_cursor_keeps_its_trail_and_stops_spawning() {
        let res = osm_assets::builtin();
        let b: Vec<&osm_assets::Resources> = res.iter().collect();
        let sp = super::Sprites::load(&osm_assets::SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        })
        .unwrap();
        let inp: Vec<osm_beatmap::judge::Input> = (0..=100)
            .map(|t| osm_beatmap::judge::Input {
                t,
                x: t as f32 * 3.0,
                y: 100.0,
                keys: 0,
            })
            .collect();
        let alphas = |cv: &crate::draw::Canvas| {
            cv.cmds
                .iter()
                .filter_map(|c| {
                    if let Cmd::Sprite { alpha, .. } = c {
                        Some(*alpha)
                    } else {
                        None
                    }
                })
                .collect::<Vec<_>>()
        };
        let mut full = crate::draw::Canvas::new(640, 480, 0);
        super::draw_cursor_inputs(&mut full, &sp, &inp, 100, 1.0, |x, y| (x, y));
        let mut half = crate::draw::Canvas::new(640, 480, 0);
        super::draw_cursor_fading(
            &mut half,
            &sp,
            &inp,
            100,
            1.0,
            |x, y| (x, y),
            0.5,
            f64::NEG_INFINITY..f64::INFINITY,
        );
        let (f, h) = (alphas(&full), alphas(&half));
        // same trail, only the cursor sprite(s) at the end at 0.5
        assert_eq!(f.len(), h.len());
        assert_eq!(h.last(), Some(&0.5));
        let n_cursor = f.iter().rev().take_while(|&&a| a == 1.0).count().max(1);
        assert_eq!(f[..f.len() - n_cursor], h[..h.len() - n_cursor]);
        // invisible: no cursor, and no trail spawned past the window's end
        let mut gone = crate::draw::Canvas::new(640, 480, 0);
        super::draw_cursor_fading(
            &mut gone,
            &sp,
            &inp,
            100,
            1.0,
            |x, y| (x, y),
            0.0,
            f64::NEG_INFINITY..50.0,
        );
        assert!(alphas(&gone).len() < f.len() - n_cursor);
        // shown again at 90 after moving while hidden: only the trail from 90 on, not the hidden movement's
        let mut back = crate::draw::Canvas::new(640, 480, 0);
        super::draw_cursor_fading(
            &mut back,
            &sp,
            &inp,
            100,
            1.0,
            |x, y| (x, y),
            1.0,
            90.0..f64::INFINITY,
        );
        let b = alphas(&back);
        assert!(
            b.len() > n_cursor && b.len() < f.len() / 2,
            "{} of {}",
            b.len(),
            f.len()
        );
    }

    #[test]
    fn trail_follows_a_glide_between_far_apart_frames() {
        let res = osm_assets::builtin();
        let b: Vec<&osm_assets::Resources> = res.iter().collect();
        let sp = super::Sprites::load(&osm_assets::SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        })
        .unwrap();
        // Auto's opening: from below the screen (y 900) up to the centre over 500 ms, no frames in between
        let inp =
            [(-100000, 900.0), (0, 900.0), (500, 240.0)].map(|(t, y)| osm_beatmap::judge::Input {
                t,
                x: 320.0,
                y,
                keys: 0,
            });
        let mut cv = crate::draw::Canvas::new(640, 480, 0);
        super::draw_cursor_inputs(&mut cv, &sp, &inp, 400, 1.0, |x, y| (x, y));
        let pieces: Vec<(f32, f32)> = cv
            .cmds
            .iter()
            .filter_map(|c| {
                if let Cmd::Sprite {
                    cy,
                    alpha,
                    additive: true,
                    ..
                } = c
                {
                    Some((*cy, *alpha))
                } else {
                    None
                }
            })
            .collect();
        assert!(pieces.len() > 10, "trail drawn mid-glide");
        // starts where the cursor came within 100 px of the window, older pieces lower and fainter
        assert!(pieces.iter().all(|p| p.0 < 580.0) && pieces.iter().any(|p| p.0 > 560.0));
        assert!(pieces
            .windows(2)
            .all(|w| w[0].0 > w[1].0 && w[0].1 <= w[1].1));
    }
}

/// Alpha of an unjudged spinner's black strips at `t` (in over the 400 ms before `start`, out over the 240 after `end`), while they
/// count as visible (alpha above 0.001); `judged_at`: when its result came (the first update past `end`).
fn strip_alpha(start: i32, end: i32, judged_at: Option<i32>, t: i32) -> Option<f32> {
    if judged_at.is_some_and(|j| t >= j) {
        return None;
    }
    let a = ((t - (start - 400)) as f32 / 400.0).clamp(0.0, 1.0)
        * (1.0 - (t - end) as f32 / 240.0).clamp(0.0, 1.0);
    (a > 0.001).then_some(a)
}

/// Whether the hit-object layer draws at all: its alpha (less 0.007 per fail tick) is at least 0.01.
fn layer_visible(alpha: f32, fail: f32) -> bool {
    alpha * (1.0 - 0.007 * fail).max(0.0) >= 0.01
}

#[test]
fn spinner_strips_cover_until_the_spinner_is_judged() {
    assert_eq!(strip_alpha(1000, 2000, None, 600), None);
    assert_eq!(strip_alpha(1000, 2000, None, 800), Some(0.5));
    // still covered at the end time itself: the result comes on the first update after it
    assert_eq!(strip_alpha(1000, 2000, Some(2001), 2000), Some(1.0));
    assert_eq!(strip_alpha(1000, 2000, Some(2001), 2001), None);
    // not judged yet (a late update): the strips are fading out, no longer a full cover
    assert_eq!(strip_alpha(1000, 2000, None, 2120), Some(0.5));
    assert_eq!(strip_alpha(1000, 2000, None, 2240), None);
    assert!(layer_visible(1.0, 0.0) && layer_visible(0.01, 0.0) && !layer_visible(0.005, 0.0));
    assert!(layer_visible(1.0, 141.0) && !layer_visible(1.0, 142.0));
}
