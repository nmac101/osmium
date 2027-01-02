//! Video export (osmium's own; stable can't record): `osmium --render <replay.osr> <out.mp4> [options]` plays a replay back on a
//! simulated clock, the way the game shows a watched replay but with nothing to click (no replay overlay, no skip button), then shows its
//! results screen. Frames are drawn by the game's GL renderer without a window (the CPU rasteriser where there's no GPU), optionally
//! motion-blurred from oversampled sub-frames, and encoded with the mixed audio (music, hitsounds, the Player's sounds) by `ffmpeg`. Anything not given on the command line comes from the game's settings.
use super::super::*;
use osm_render::{
    draw::{Canvas, Cmd},
    modselect,
};
use std::io::Write;

const USAGE: &str = "usage: osmium --render <replay.osr> <out.mp4> [options]
  --map <file.osu>             the beatmap (default: found in Songs/ by the replay's MD5)
  --size <w>x<h>               output size (default: Options > Video export, 1280x720)
  --fps <n>                    output frame rate (default: Options > Video export, 60)
  --blend <n>                  motion blur: n frames drawn per video frame, each video frame a Gaussian-weighted blend of the 1.5 n
                               around its time (default: Options > Video export, 1: off)
  --dim <0-100>                background dim, in play and on the results screen (default: Options > Video export > Background dim,
                               else the map's / the game's setting)
  --storyboard on|off  --video on|off   (default: Options > Video export, else the game's settings)
  --beatmap-skin on|off  --beatmap-hitsounds on|off   (default: the game's settings)
  --skin <name>                skin folder in Skins/ (default: Options > Video export, else the game's skin)
  --hud on|off                 the HUD: score, combo, health bar, key overlay, hit error meter... (default: off with Options > Video
                               export > Hide in-game interface, else as the game shows it)
  --lazer-layout on|off        skins' osu!(lazer) HUD layouts (default: Options > Video export, else the game's setting)
  --volume <0-100>  --music-volume <0-100>  --effects-volume <0-100>   (default: master 100, music and effects as in the game;
                               the game's master volume is how loud it plays on your speakers, not part of the video's mix)
  --cpu                        draw the frames on the CPU (default: on the GPU when there is one, like the game)
  --parallax <0-500>           how far the background moves against the cursor, in % of the title screen's (0: off; default:
                               Options > Video export > Parallax sensitivity, 0; off when --compress has to lower the resolution)
  --smooth-parallax on|off     the background eases after the cursor instead of following it exactly (default: Options > Video
                               export > Smooth parallax, off)
  --cursor-trail on|off        the cursor's trail (default: Options > Video export > Cursor trail, else Options > Skin > Cursor trail)
  --smooth-cursor on|off       the cursor's path curves through the replay's frames instead of running straight between them (default:
                               Options > Video export > Smooth cursor path, off)
  --skip                       skip the intro, like pressing Skip (default: Options > Video export)
  --player-id <id> --player-country <XX>   the player's user id and country on the bancho server (on osu.ppy.sh without one; for
                               a lazer layout's avatar and flag; default: looked up by the replay's player name on the bancho
                               server, then osu.ppy.sh)
  --ppy-first                  look the player up on osu.ppy.sh before the bancho server (a replay that didn't come from it)
  --rate <x>                   the Double Time / Nightcore or Half Time speed (default: the replay's own, else 1.5 / 0.75)
  --results <seconds>          how long the results screen shows (default: Options > Video export, 5)
  --compress <MB>              compress the video to about this file size when it would be bigger (1 MB = 1,000,000 bytes; a second encode;
                               a long video that would get too few bits is scaled down to as low as 360 lines, which looks better;
                               default: Options > Video export, 20; 0: off, best quality)
  --encoder auto|cpu|<name>    the video encoder: auto = the GPU's (NVIDIA, AMD, Intel, Apple) when ffmpeg can use it, else x264 on
                               the CPU; cpu = x264; or an ffmpeg encoder name (default: Options > Video export, auto)
  --set <Key>=<Value>          any other game setting (osu!.<user>.cfg key) for this render, e.g. --set CursorSize=1.5";

/// The copies of one cursor sprite (in time order, with their weights) merged into a single sprite drawn like `centre` (its angle, tint,
/// blending). The path between neighbouring copies is filled in texel by texel (a fast cursor leaves one smooth streak, not separate
/// stamps). Each texel's opacity is the most opaque sample there (texture alpha × the copy's alpha × its weight), so overlapping copies
/// don't pile up and the streak stays solid; its colour is the samples' weighted average in linear light, so the cursor's bright core
/// smears along the streak as its glow does. shortcut: every copy is taken at `centre`'s angle and size (the cursor turns once per 10 s
/// and only grows on a press). None (the centre as it is): a mirrored or empty texture region. Works at about screen resolution: a
/// texture larger than drawn is shrunk first (box filter, kept in `small` by texture and factor).
fn merge_streak(
    centre: &Cmd,
    copies: &[(&Cmd, f32)],
    small: &mut std::collections::HashMap<(usize, u32), Arc<osm_assets::Image>>,
) -> Option<Cmd> {
    let Cmd::Sprite {
        img,
        cx,
        cy,
        w,
        h,
        ang,
        uv,
        tint,
        additive,
        ..
    } = centre
    else {
        return None;
    };
    if uv[2] <= uv[0] || uv[3] <= uv[1] || *w <= 0.0 || *h <= 0.0 {
        return Some(centre.clone());
    }
    // the texture region, shrunk by a whole factor to about its drawn size
    let f = ((((uv[2] - uv[0]) * img.w as f32) / w).floor() as u32).max(1);
    let img = &if f == 1 {
        img.clone()
    } else {
        small
            .entry((Arc::as_ptr(img) as usize, f))
            .or_insert_with(|| Arc::new(shrink(img, f)))
            .clone()
    };
    let (sx0, sy0) = ((uv[0] * img.w as f32) as i64, (uv[1] * img.h as f32) as i64);
    let (rw, rh) = (
        (((uv[2] - uv[0]) * img.w as f32).round() as i64).max(1),
        (((uv[3] - uv[1]) * img.h as f32).round() as i64).max(1),
    );
    let (kx, ky) = (rw as f32 / w, rh as f32 / h);
    let (sn, cs) = ang.sin_cos();
    // each copy's offset from the centre in texels (in the sprite's own axes) and strength
    let pts: Vec<(f32, f32, f32)> = copies
        .iter()
        .filter_map(|(c, k)| {
            let Cmd::Sprite {
                cx: x,
                cy: y,
                alpha,
                ..
            } = c
            else {
                return None;
            };
            let (dx, dy) = (x - cx, y - cy);
            Some((
                (dx * cs + dy * sn) * kx,
                (-dx * sn + dy * cs) * ky,
                alpha * k,
            ))
        })
        .collect();
    // (a cursor that stayed put: the centre copy as it is, no new texture)
    if pts
        .iter()
        .all(|p| p.0.round() == pts[0].0.round() && p.1.round() == pts[0].1.round())
    {
        return Some(centre.clone());
    }
    // samples at most a texel apart along the path: (x, y, opacity, share of the time), each gap between copies one copy's time
    let mut offs: Vec<(i64, i64, f32, f32)> = vec![];
    for (i, &(x, y, m)) in pts.iter().enumerate() {
        let Some(&(nx, ny, nm)) = pts.get(i + 1) else {
            offs.push((x.round() as i64, y.round() as i64, m, m));
            break;
        };
        let n = (nx - x).abs().max((ny - y).abs()).ceil().max(1.0) as usize;
        for s in 0..n {
            let t = s as f32 / n as f32;
            let m = m + (nm - m) * t;
            offs.push((
                (x + (nx - x) * t).round() as i64,
                (y + (ny - y) * t).round() as i64,
                m,
                m / n as f32,
            ));
        }
    }
    let (x0, x1) = (
        offs.iter().map(|o| o.0).min()?,
        offs.iter().map(|o| o.0).max()?,
    );
    let (y0, y1) = (
        offs.iter().map(|o| o.1).min()?,
        offs.iter().map(|o| o.1).max()?,
    );
    let (ow, oh) = ((rw + x1 - x0) as usize, (rh + y1 - y0) as usize);
    let mut rgba = vec![0u8; ow * oh * 4];
    let (decode, encode) = srgb_tables();
    // (the output's rows split across the cores, each band taking every sample's rows that land in it)
    let threads = std::thread::available_parallelism()
        .map_or(4, |n| n.get())
        .min(oh.max(1));
    let band = oh.div_ceil(threads);
    std::thread::scope(|sc| {
        for (b, out) in rgba.chunks_mut(band * ow * 4).enumerate() {
            let (offs, img) = (&offs, &img);
            sc.spawn(move || {
                let rows = out.len() / (ow * 4);
                let (b0, b1) = ((b * band) as i64, (b * band + rows) as i64);
                // per texel: linear colour × weight, weight, most opaque
                let mut acc = vec![[0f32; 5]; ow * rows];
                for &(ox, oy, m, share) in offs {
                    // source rows y landing on output rows y + oy − y0 within the band
                    let (from, to) = ((b0 - (oy - y0)).max(0), (b1 - (oy - y0)).min(rh));
                    for y in from..to {
                        let srow = ((sy0 + y) as usize * img.w as usize + sx0 as usize) * 4;
                        let drow = (y + oy - y0 - b0) as usize * ow + (ox - x0) as usize;
                        for x in 0..rw as usize {
                            let s = &img.rgba[srow + x * 4..][..4];
                            if s[3] == 0 {
                                continue;
                            }
                            let a = s[3] as f32 / 255.0;
                            let (d, wt) = (&mut acc[drow + x], a * share);
                            for c in 0..3 {
                                d[c] += decode[s[c] as usize] * wt
                            }
                            d[3] += wt;
                            d[4] = d[4].max(a * m);
                        }
                    }
                }
                for (o, d) in out.chunks_exact_mut(4).zip(&acc) {
                    if d[3] <= 0.0 {
                        continue;
                    }
                    for c in 0..3 {
                        o[c] = encode
                            [((d[c] / d[3]).clamp(0.0, 1.0) * SRGB_STEPS as f32).round() as usize]
                    }
                    o[3] = (d[4].clamp(0.0, 1.0) * 255.0).round() as u8;
                }
            });
        }
    });
    // the merged image's centre, from the centre copy's (in texels, then back to screen px through the angle)
    let (lx, ly) = ((x1 + x0) as f32 / 2.0 / kx, (y1 + y0) as f32 / 2.0 / ky);
    Some(Cmd::Sprite {
        img: Arc::new(osm_assets::Image {
            w: ow as u32,
            h: oh as u32,
            rgba,
        }),
        cx: cx + lx * cs - ly * sn,
        cy: cy + lx * sn + ly * cs,
        w: ow as f32 / kx,
        h: oh as f32 / ky,
        ang: *ang,
        uv: [0.0, 0.0, 1.0, 1.0],
        tint: *tint,
        alpha: 1.0,
        additive: *additive,
    })
}

const SRGB_STEPS: usize = 1 << 16;

/// sRGB byte → linear light, and linear light in `SRGB_STEPS` steps → sRGB byte.
fn srgb_tables() -> &'static ([f32; 256], Vec<u8>) {
    static LUTS: std::sync::OnceLock<([f32; 256], Vec<u8>)> = std::sync::OnceLock::new();
    LUTS.get_or_init(|| {
        let decode = std::array::from_fn(|v| {
            let c = v as f32 / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        });
        let encode = (0..=SRGB_STEPS)
            .map(|i| {
                let l = i as f32 / SRGB_STEPS as f32;
                let c = if l <= 0.0031308 {
                    l * 12.92
                } else {
                    1.055 * l.powf(1.0 / 2.4) - 0.055
                };
                (c * 255.0).round() as u8
            })
            .collect();
        (decode, encode)
    })
}

/// `img` shrunk `f` times (each pixel the average of an `f` × `f` block, colour weighted by alpha; the edges' partial blocks dropped).
fn shrink(img: &osm_assets::Image, f: u32) -> osm_assets::Image {
    let (w, h) = ((img.w / f).max(1), (img.h / f).max(1));
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let mut s = [0f32; 4];
            for yy in y * f..((y + 1) * f).min(img.h) {
                for xx in x * f..((x + 1) * f).min(img.w) {
                    let p = &img.rgba[((yy * img.w + xx) * 4) as usize..][..4];
                    let a = p[3] as f32;
                    for c in 0..3 {
                        s[c] += p[c] as f32 * a
                    }
                    s[3] += a;
                }
            }
            let n = (f * f) as f32;
            let px = &mut rgba[((y * w + x) * 4) as usize..][..4];
            for c in 0..3 {
                px[c] = if s[3] > 0.0 {
                    (s[c] / s[3]).round() as u8
                } else {
                    0
                }
            }
            px[3] = (s[3] / n).round() as u8;
        }
    }
    osm_assets::Image { w, h, rgba }
}

#[test]
fn merged_streak_keeps_a_still_cursor_and_spans_a_moving_one() {
    // a 3 × 1 texture, opaque in the middle, faint at the sides
    let img = Arc::new(osm_assets::Image {
        w: 3,
        h: 1,
        rgba: vec![255, 0, 0, 50, 255, 0, 0, 255, 255, 0, 0, 50],
    });
    let at = |x: f32, alpha: f32| Cmd::Sprite {
        img: img.clone(),
        cx: x,
        cy: 0.0,
        w: 3.0,
        h: 1.0,
        ang: 0.0,
        uv: [0.0, 0.0, 1.0, 1.0],
        tint: [1.0; 3],
        alpha,
        additive: false,
    };
    // still: the same texels, the faint edge not piled up
    let (a, b) = (at(10.0, 1.0), at(10.0, 1.0));
    // (unmoved: the centre as it is)
    assert!(matches!(
        merge_streak(&a, &[(&a, 1.0), (&b, 0.5)], &mut Default::default()),
        Some(Cmd::Sprite { cx: 10.0, .. })
    ));
    // moved 2 px: 5 texels wide, centred between them, the gap between the copies filled in: opaque all along the middle
    let c = at(12.0, 1.0);
    let Some(Cmd::Sprite { img: m, cx, w, .. }) =
        merge_streak(&a, &[(&a, 1.0), (&c, 1.0)], &mut Default::default())
    else {
        panic!()
    };
    assert_eq!(
        (
            m.w,
            m.rgba.chunks(4).map(|p| p[3]).collect::<Vec<_>>(),
            cx,
            w
        ),
        (5, vec![50, 255, 255, 255, 50], 11.0, 5.0)
    );
    // a far jump leaves no gaps: every texel between the copies' cores is covered
    let d = at(40.0, 1.0);
    let Some(Cmd::Sprite { img: m, .. }) =
        merge_streak(&a, &[(&a, 1.0), (&d, 1.0)], &mut Default::default())
    else {
        panic!()
    };
    assert!(m.rgba.chunks(4).skip(1).take(31).all(|p| p[3] == 255));
    // colours average over the samples there: a white and a black copy cross into grey, not the colour of whichever came last
    let wb = Arc::new(osm_assets::Image {
        w: 2,
        h: 1,
        rgba: vec![255, 255, 255, 255, 0, 0, 0, 255],
    });
    let px = |x: f32| Cmd::Sprite {
        img: wb.clone(),
        cx: x,
        cy: 0.0,
        w: 2.0,
        h: 1.0,
        ang: 0.0,
        uv: [0.0, 0.0, 1.0, 1.0],
        tint: [1.0; 3],
        alpha: 1.0,
        additive: false,
    };
    let Some(Cmd::Sprite { img: m, .. }) = merge_streak(
        &px(10.0),
        &[(&px(10.0), 1.0), (&px(11.0), 1.0)],
        &mut Default::default(),
    ) else {
        panic!()
    };
    assert_eq!(
        m.rgba.chunks(4).map(|p| p[0]).collect::<Vec<_>>(),
        [255, 188, 0]
    );
}

/// osmium's address, shown on the intro card
const PROJECT_URL: &str = "github.com/nmac101/osmium";
/// how long (real ms) the intro card shows before a map with no intro starts: its short version (the player card comes in ~0.3 s in,
/// as for a short intro), held, and its 500 ms fade
const CARD_PREROLL: f64 = 3500.0;

/// ms of game time per 60 Hz frame (the rate stable's per-frame steps assume)
const FRAME_60: f64 = 1000.0 / 60.0;

fn arg_err(msg: &str) -> ! {
    fatal(&format!("{msg}\n{USAGE}"))
}

/// "<w>x<h>", both even (H.264's 4:2:0) and at least 16.
fn parse_size(v: &str) -> Option<(usize, usize)> {
    v.split_once(['x', 'X'])
        .and_then(|(w, h)| Some((w.trim().parse().ok()?, h.trim().parse().ok()?)))
        .filter(|&(w, h): &(usize, usize)| w >= 16 && h >= 16 && w % 2 == 0 && h % 2 == 0)
}

pub fn run(a: &[String], inst: &Path) {
    if !osm_render::extras::enabled() {
        fatal("video export is an osmium feature, off with LEGACY set")
    }
    let (Some(osr), Some(out)) = (
        a.first().filter(|s| !s.starts_with("--")),
        a.get(1).filter(|s| !s.starts_with("--")),
    ) else {
        arg_err("missing the replay or the output file")
    };
    // (the game starts exports in the background: they shouldn't take the CPU from it)
    #[cfg(unix)]
    unsafe {
        libc::setpriority(libc::PRIO_PROCESS, 0, 10)
    };
    let mut cfg = options::Cfg::load(inst);
    // the options panel's Video export skin / HUD / layout choices stand in for the game's settings
    if let Some(s) = cfg
        .str("RenderSkin")
        .filter(|s| !s.is_empty())
        .map(str::to_string)
    {
        cfg.set("Skin", s)
    }
    let mut hide_hud = cfg.bool("RenderHideHud", false);
    let mut parallax = cfg.num("RenderParallaxAmount", 0.0).clamp(0.0, 500.0) as f32 / 100.0;
    let mut smooth_cursor = cfg.bool("RenderSmoothCursor", false);
    let mut smooth_parallax = cfg.bool("RenderSmoothParallax", false);
    if let Some(v) = cfg
        .str("RenderLazerLayout")
        .filter(|v| !v.is_empty())
        .map(str::to_string)
    {
        cfg.set("LazerSkinLayout", v)
    }
    if let Some(v) = cfg
        .str("RenderCursorTrail")
        .filter(|v| !v.is_empty())
        .map(str::to_string)
    {
        cfg.set("CursorTrail", v)
    }
    // the options panel's Video export settings, then the command line
    let (mut map, mut size, mut fps, mut blend, mut skip_intro, mut results) = (
        None::<PathBuf>,
        parse_size(cfg.str("RenderResolution").unwrap_or("")),
        cfg.num("RenderFps", 60.0).clamp(1.0, 1000.0) as u32,
        cfg.num("RenderBlend", 1.0).clamp(1.0, 64.0) as u32,
        cfg.bool("RenderSkipIntro", false),
        cfg.num("RenderResults", 5.0).clamp(0.0, 3600.0),
    );
    // storyboard, video, beatmap skin, beatmap hitsounds; dim
    // (the options panel's render dim, "" = the game's)
    // (the options panel's storyboard / video choices, "" = the game's)
    let panel = |k: &str| cfg.str(k).filter(|v| !v.is_empty()).map(|v| v == "1");
    let (mut vis, mut dim): ([Option<bool>; 4], Option<f64>) = (
        [panel("RenderStoryboard"), panel("RenderVideo"), None, None],
        cfg.str("RenderDim")
            .and_then(|v| v.trim().parse::<f64>().ok())
            .filter(|v| *v >= 0.0)
            .map(|v| v.min(100.0)),
    );
    // a file size to compress to (MB; 0: off)
    // the video's master volume (the game's own is the speakers' level: muted in the game must not mean a silent video)
    let mut master = 100;
    let mut compress = cfg.num("RenderTargetSize", 20.0).clamp(0.0, 100_000.0);
    let mut encoder_choice = cfg.str("RenderEncoder").unwrap_or("auto").to_string();
    // the replay's DT / NC / HT speed, over the one its .osr carries
    let mut rate = None::<f64>;
    // the player's user id and country code on the bancho server, when the caller knows them (else looked up by name)
    let (mut player_id, mut player_country) = (None::<i32>, None::<String>);
    // the player is looked up on osu.ppy.sh before the bancho server (a replay that didn't come from it)
    let mut ppy_first = false;
    // draw on the CPU even with a GPU
    let mut cpu = false;
    // the replay is a temporary file of the game's, deleted once read (the game may be closed before the export ends)
    let mut temp_replay = false;
    let mut i = 2;
    while i < a.len() {
        let (flag, v) = (a[i].as_str(), a.get(i + 1).map(String::as_str));
        let val = || v.unwrap_or_else(|| arg_err(&format!("{flag} needs a value")));
        let num = |lo: f64, hi: f64| {
            val()
                .parse::<f64>()
                .ok()
                .filter(|n| (lo..=hi).contains(n))
                .unwrap_or_else(|| arg_err(&format!("{flag}: a number from {lo} to {hi}")))
        };
        let on = || match val() {
            "on" | "1" | "true" | "yes" => true,
            "off" | "0" | "false" | "no" => false,
            _ => arg_err(&format!("{flag}: on or off")),
        };
        match flag {
            "--skip" => {
                skip_intro = true;
                i += 1;
                continue;
            }
            "--cpu" => {
                cpu = true;
                i += 1;
                continue;
            }
            "--temp-replay" => {
                temp_replay = true;
                i += 1;
                continue;
            }
            "--ppy-first" => {
                ppy_first = true;
                i += 1;
                continue;
            }
            "--map" => map = Some(PathBuf::from(val())),
            "--size" => {
                size =
                    Some(parse_size(val()).unwrap_or_else(|| arg_err("--size: <w>x<h>, both even")))
            }
            "--fps" => fps = num(1.0, 1000.0) as u32,
            "--blend" => blend = num(1.0, 64.0) as u32,
            "--dim" => dim = Some(num(0.0, 100.0)),
            "--storyboard" => vis[0] = Some(on()),
            "--video" => vis[1] = Some(on()),
            "--beatmap-skin" => vis[2] = Some(on()),
            "--beatmap-hitsounds" => vis[3] = Some(on()),
            "--results" => results = num(0.0, 3600.0),
            "--compress" => compress = num(0.0, 100_000.0),
            "--encoder" => encoder_choice = val().to_string(),
            "--rate" => rate = Some(num(0.5, 2.0)),
            "--player-id" => player_id = Some(num(1.0, i32::MAX as f64) as i32),
            "--player-country" => player_country = Some(val().to_uppercase()),
            "--skin" => cfg.set("Skin", val().to_string()),
            "--hud" => hide_hud = !on(),
            "--parallax" => parallax = num(0.0, 500.0) as f32 / 100.0,
            "--cursor-trail" => cfg.set("CursorTrail", if on() { "1" } else { "0" }.into()),
            "--smooth-cursor" => smooth_cursor = on(),
            "--smooth-parallax" => smooth_parallax = on(),
            "--lazer-layout" => cfg.set("LazerSkinLayout", if on() { "1" } else { "0" }.into()),
            "--volume" => master = num(0.0, 100.0) as i32,
            "--music-volume" => cfg.set("VolumeMusic", (num(0.0, 100.0) as i32).to_string()),
            "--effects-volume" => cfg.set("VolumeEffect", (num(0.0, 100.0) as i32).to_string()),
            "--set" => {
                let (k, x) = val()
                    .split_once('=')
                    .unwrap_or_else(|| arg_err("--set: <Key>=<Value>"));
                cfg.set(k.trim(), x.trim().to_string())
            }
            _ => arg_err(&format!("unknown option {flag}")),
        }
        i += 2;
    }
    let (w, h) = size.unwrap_or((1280, 720));
    load_volumes(&cfg);
    osm_audio::VOLUME[osm_audio::MASTER].store(master, Relaxed);

    let r = std::fs::read(osr)
        .ok()
        .and_then(|b| osm_db::parse_osr(&b).ok())
        .unwrap_or_else(|| fatal(&format!("can't read the replay {osr}")));
    if temp_replay {
        let _ = std::fs::remove_file(osr);
    }
    // an Auto play's .osr from the game has no frames: Auto plays it again, as the game's Player does
    let auto = r.frames.is_empty() && r.score.mods & modselect::AUTO != 0;
    if r.frames.is_empty() && !auto {
        fatal("the replay has no frames")
    }
    // osmium's add-ons, as the game loads them (their replaced assets, HUDs); the replay's recorded add-on mods run instead of the player's
    let _ =
        osm_render::extras::addons::load(&addons_dir(inst), &|k| cfg.str(k).map(str::to_string));
    let addon_mods =
        osm_render::extras::addons::RecordedMod::from_lazer_info(r.score.lazer_info.as_deref());
    osm_render::extras::addons::set_replay_mods(Some(addon_mods.clone()));
    let missing = osm_render::modselect::unsupported_mods(r.score.lazer_info.as_deref());
    if !missing.is_empty() {
        eprintln!("osmium: warning: {}", unsupported_text(&missing))
    }
    eprintln!("osmium: looking up the beatmap");
    // osu!.db's entry for the map first (its offsets and visual settings), the whole Songs folder read only when it has none
    let from_db = std::fs::read(inst.join("osu!.db"))
        .ok()
        .and_then(|b| osm_db::parse_osu_db(&b).ok())
        .and_then(|db| {
            let songs = osm_assets::songs_dir(&inst);
            db.beatmaps.iter().find_map(|e| {
                let path = songs.join(&e.folder).join(&e.osu_file);
                let ok = match &map {
                    Some(p) => *p == path,
                    None => e.md5 == r.score.beatmap_md5,
                };
                ok.then(|| osm_render::select::read_diff(inst, &path, Some(e)))
                    .flatten()
            })
        })
        .filter(|d| map.is_some() || map_md5(d) == r.score.beatmap_md5);
    let diff = from_db.or_else(|| {
        let sets = osm_render::select::scan(inst, "Title");
        match &map {
            Some(p) => sets.iter().flatten().find(|d| d.path == *p).cloned(),
            None => sets
                .iter()
                .flatten()
                .find(|d| map_md5(d) == r.score.beatmap_md5)
                .cloned(),
        }
    });
    let map_path = map
        .or_else(|| diff.as_ref().map(|d| d.path.clone()))
        .unwrap_or_else(|| fatal("the replay's beatmap isn't in Songs/ (give it with --map)"));

    // a watched replay: its own mods (without Auto / Cinema), speed (stable's unless given) and seed
    let mods = r.score.mods & !(modselect::CINEMA | if auto { 0 } else { modselect::AUTO });
    let (dt, ht) = rate
        .or(r.score.speed)
        .map_or(osm_beatmap::score::STABLE_RATES, |x| {
            osm_beatmap::score::rates_with(mods, x)
        });
    osm_beatmap::score::set_rates(dt, ht);
    PLAY_SEED.store(r.seed, Relaxed);
    let src = osm_beatmap::decode(
        &std::fs::read(&map_path).unwrap_or_else(|_| fatal("can't read the beatmap")),
    );
    let folder = map_path.parent().unwrap_or(Path::new(".")).to_path_buf();
    let osb = read_osb(&src, &folder).map(|b| osm_beatmap::decode(&b));
    let mut bm = osm_beatmap::parse_with(
        &src,
        &osm_beatmap::Load {
            hard_rock: mods & modselect::HR != 0,
            storyboard: osb.as_deref(),
        },
    );
    if bm.load_error.is_some() || bm.hit_objects.is_empty() || bm.timing_points.is_empty() {
        fatal("can't load the beatmap")
    }
    let map_mode = bm
        .general
        .get("Mode")
        .and_then(|m| m.trim().parse::<i32>().ok())
        .unwrap_or(0);
    // an osu! map plays in the replay's mode (a convert)
    let mode = if map_mode == 0 {
        r.score.mode as i32
    } else {
        map_mode
    };
    let (taiko, catch, mania) = (mode == 1, mode == 2, mode == 3);
    let addon_hooks = !addon_mods.is_empty();
    if addon_hooks {
        osm_render::extras::addons::beatmap(&mut bm, mode, mods, r.seed);
    }
    let addon_base = {
        let m = |k: &str| bm.metadata.get(k).cloned().unwrap_or_default();
        osm_render::extras::addons::PlayInfo {
            mods,
            mode,
            replay: true,
            artist: m("Artist"),
            title: m("Title"),
            version: m("Version"),
            creator: m("Creator"),
            ..Default::default()
        }
    };
    osm_render::extras::addons::play_start(addon_base.clone(), addon_hooks);
    let (mut addon_seen, mut addon_max_combo) = (0usize, 0);

    // the skin and its sprites (the map's own images too, unless beatmap skins are off)
    let res: &'static [Resources] = Box::leak(osm_assets::builtin().into_boxed_slice());
    let builtin: &'static [&'static Resources] =
        Box::leak(res.iter().collect::<Vec<_>>().into_boxed_slice());
    osm_render::extras::hud_layout::set_enabled(cfg.bool("LazerSkinLayout", true));
    let skin_dir = skin_dir(inst, &cfg);
    if cfg
        .str("Skin")
        .is_some_and(|s| s != "Default" && !s.is_empty())
        && skin_dir.is_none()
    {
        eprintln!(
            "osmium: skin {:?} not found, using the default skin",
            cfg.str("Skin").unwrap_or("")
        )
    }
    let skin = SkinLookup {
        beatmap_dir: None,
        skin_dir: skin_dir.clone(),
        builtin,
        hires: use_hires(h, &cfg, i32::MAX),
    };
    let skin_cursor = cfg.bool("UseSkinCursor", false);
    let base_sprites = osm_render::skinned::Sprites::load_with(&skin, skin_cursor)
        .unwrap_or_else(|| fatal("can't load the skin"));
    let mut vs = match diff.as_ref().map(|d| d.db_visual) {
        Some([s, k, b, v, true]) => {
            osm_render::visual::Settings::from_map(&cfg, [s, k, b, v], None)
        }
        _ => osm_render::visual::Settings::from_cfg(&cfg),
    };
    if let Some(d) = dim {
        vs.dim = d
    }
    for (k, on) in vis.iter().enumerate() {
        if let Some(on) = on {
            *[
                &mut vs.storyboard_off,
                &mut vs.video_off,
                &mut vs.skin_off,
                &mut vs.hitsounds_off,
            ][k] = !on
        }
    }
    let map_skin = SkinLookup {
        beatmap_dir: (!vs.skin_off).then(|| folder.clone()),
        skin_dir: skin_dir.clone(),
        builtin,
        hires: skin.hires,
    };
    let sprites = if vs.skin_off {
        base_sprites
    } else {
        osm_render::skinned::Sprites::load_with(&map_skin, skin_cursor).unwrap_or(base_sprites)
    };
    let binds = osm_render::bindings::Bindings::load(&cfg);
    let sample_dir = skin_dir.clone().filter(|_| cfg.bool("SkinSamples", true));
    let bank = osm_audio::Bank::new(
        (!vs.hitsounds_off).then_some(folder.as_path()),
        sample_dir.as_deref(),
        builtin,
    );
    bank.preload_map(&bm);
    // the Player's own sounds (skin, then built in)
    let ui = osm_audio::Bank::new(None, sample_dir.as_deref(), builtin);
    let named = |n: &str| bank.map_file(n).or_else(|| ui.named(n));

    // the music, decoded whole first (the render waits for nothing)
    let music = bm
        .general
        .get("AudioFilename")
        .and_then(|f| osm_audio::Music::open(&folder.join(f)))
        .unwrap_or_else(|| fatal("can't load the beatmap's audio"));
    while !music.decoded() {
        std::thread::sleep(Duration::from_millis(5))
    }
    // stable's loader ends spinners 50 ms before the track's end
    bm.clamp_spinner_ends(music.len_ms() as i32);
    // Target Practice: the objects become its circles, from the replay's seed
    if mode == 0 && mods & modselect::TARGET != 0 {
        bm = osm_beatmap::target::generate(&bm, mods, r.seed, h as u32)
    }

    // the replay's frames (a mania frame's x is the key value: back to held columns)
    let stage_cfg = mania.then(|| {
        osm_render::mania::StageConfig::new(&sprites.ini, osm_beatmap::mania::keys(&bm, mods))
    });
    let mut inputs: Vec<Input> = r
        .frames
        .iter()
        .map(|f| match &stage_cfg {
            Some(c) => {
                let st = osm_beatmap::mania::Stage::new(
                    osm_beatmap::mania::keys(&bm, mods),
                    c.split(mods),
                    c.special,
                );
                Input {
                    t: f.time,
                    x: 0.0,
                    y: f.y,
                    keys: scores::mania_keys(f.x as i32, st.columns, st.special_right())
                        & ((1 << st.columns) - 1),
                }
            }
            None => Input {
                t: f.time,
                x: f.x,
                y: f.y,
                keys: f.buttons,
            },
        })
        .collect();
    let bpm_scale = cfg.bool("ManiaSpeedBPMScale", false);
    let mut speed = {
        let v = cfg.num("ManiaSpeed", 12.0).clamp(1.0, 40.0) as i32;
        if v == 1 {
            12
        } else {
            v
        }
    };
    let mut relative_speed = osm_beatmap::mania::relative_speed(&bm, mods, speed, bpm_scale);
    let mania_opts = stage_cfg.as_ref().map(|c| osm_beatmap::judge::ManiaOpts {
        relative_speed,
        hit_position: c.hit_position,
        split: c.split(mods),
        special: c.special,
        seed: PLAY_SEED.load(Relaxed),
    });
    let catch_colours: Vec<(u8, u8, u8)> = if !vs.skin_off && bm.has_colours {
        (1..=8)
            .filter_map(|i| bm.colours.get(&format!("Combo{i}")).copied())
            .collect()
    } else {
        Some(sprites.ini.combo_colours())
            .filter(|c| !c.is_empty())
            .unwrap_or_else(|| vec![(255, 192, 0), (0, 202, 0), (18, 124, 255), (242, 24, 57)])
    };
    let catch_opts = catch.then_some(osm_beatmap::judge::CatchOpts {
        combo_colours: catch_colours.len(),
    });
    let mut session = Session::new(
        &bm,
        mods,
        Opts {
            version: r.score.version,
            window_height: h as u32,
            mania: mania_opts,
            catch: catch_opts,
            taiko,
            ..Opts::default()
        },
    );
    if let Some(e) = session.mania_load_error().or(session.catch_load_error()) {
        fatal(&format!("can't load the beatmap: {e}"))
    }
    session.replay = true;
    if auto {
        inputs = if mania {
            osm_beatmap::mania::judge::auto_inputs(session.mania_notes(), 0)
        } else if catch {
            osm_beatmap::catch::judge::auto_inputs(
                session.catch_objects(),
                mods,
                osm_beatmap::catch::catcher_width(&bm, mods, h as u32),
                0,
            )
        } else if taiko {
            osm_beatmap::taiko::judge::auto_inputs(session.taiko_objects(), mods, 0)
        } else {
            osm_beatmap::judge::auto_inputs(&bm, mods, 0)
        };
        session.generated = true;
    }
    for &f in &inputs {
        session.push(f)
    }
    // the frame in effect at a time, as the game's replay playback walks the list (in its order, on to the next frame once its time has
    // come): the frames before the first one still ahead of `t`. Replays aren't always in time order (stable's leading placeholder
    // frames at 0 and -1 come before earlier real ones), so it's found on the running maximum of their times
    let reach: Vec<i32> = inputs
        .iter()
        .scan(i32::MIN, |m, i| {
            *m = (*m).max(i.t);
            Some(*m)
        })
        .collect();
    let frames_by = |t: i32| reach.partition_point(|&m| m <= t);

    let first = bm.hit_objects.first().map_or(0, |o| o.time);
    let sb = osm_beatmap::storyboard::parse(&src, osb.as_deref());
    let preempt = first - session.t_start - 1;
    let song_start = osm_render::skip::song_start_in(&bm, preempt, sb.earliest, mania);
    let skip_to = osm_render::skip::target(&bm, song_start, preempt)
        .filter(|_| skip_intro && song_start <= 0);
    // a long intro left in (one the game offers to skip): the intro card covers it, the HUD out of the way, until the skip point
    let intro_at = osm_render::skip::target(&bm, song_start, preempt)
        .filter(|_| skip_to.is_none() && song_start <= 0);
    // no intro to cover (no skip point): the card gets `CARD_PREROLL` ms of its own before the map starts, the clock running from that
    // much earlier (silence, nothing on the playfield yet), fading out as the map starts
    let preroll = osm_render::skip::target(&bm, song_start, preempt).is_none();
    let intro_at = intro_at.or(preroll.then_some(song_start));

    // the scene, set up as the game's Player sets it up for a watched replay
    // shortcut: the in-game leaderboard the game shows when watching isn't drawn; port the game's `make_board` (local scores) here if wanted
    let mut scene = Scene::from_judged(&bm, mods, session.snapshot(&bm, true));
    let mut frames_sent = session.input_count();
    scene_options(&mut scene, &cfg);
    scene.beatmap_skin = !vs.skin_off;
    scene.lead_in = -song_start;
    (
        scene.key_overlay,
        scene.key_overlay_on_top,
        scene.mod_icons_stay,
        scene.mouse_lamps,
    ) = (true, true, true, true);
    scene.interface = cfg.bool("ShowInterface", true);
    scene.ruleset_hud_off = hide_hud;
    // the cursor between whole ms: motion blur's sub-frames are closer together than that
    scene.cursor_sub_ms = true;
    scene.cursor_smooth = smooth_cursor;
    scene.mod_icons_at = Some(0.0);
    let cs = osm_beatmap::difficulty::adjust(
        bm.difficulty.get("CircleSize").copied().unwrap_or(5.0),
        1.3,
        mods,
    );
    let auto_size = if cfg.bool("AutomaticCursorSizing", false) && mode == 0 {
        1.0 - 0.7 * (cs - 4.0) as f32 / 5.0
    } else {
        1.0
    };
    osm_render::skinned::set_cursor_size(
        cfg.num("CursorSize", 1.0).clamp(0.1, 2.0) as f32 * auto_size,
    );
    osm_render::skinned::set_cursor_trail(cfg.bool("CursorTrail", true));
    osm_render::extras::addons::set_logo_animation(cfg.bool("LogoAnimation", true));
    let player = Some(r.score.player.clone())
        .filter(|p| !p.trim().is_empty())
        .unwrap_or_else(|| "Guest".into());
    // the profile the HUD's player images came from, so the intro card shows that same player
    let mut source = None;
    if let Some(l) = sprites.layout.as_ref() {
        let stars_pp = if l.wants_difficulty() {
            std::fs::read(&map_path)
                .ok()
                .and_then(|b| osm_beatmap::pp::best(&b, mode, mods))
        } else {
            None
        };
        // the player's avatar and flag, when the layout shows them (from the bancho server, else osu.ppy.sh)
        let shows = |k| {
            l.places(
                ["osu", "taiko", "fruits", "mania"][mode.clamp(0, 3) as usize],
                k,
            )
            .iter()
            .any(|p| *p != osm_render::extras::hud_layout::Place::Native)
        };
        let want_team = shows(osm_render::extras::hud_layout::Kind::TeamFlag);
        let [avatar, flag, team] = if shows(osm_render::extras::hud_layout::Kind::Avatar)
            || shows(osm_render::extras::hud_layout::Kind::Flag)
            || want_team
        {
            let (found, images) = player_images(
                inst,
                &player,
                player_id.map(|id| (id, player_country.clone())),
                ppy_first,
                want_team,
            );
            source = found;
            images
        } else {
            [None, None, None]
        };
        scene.set_hud_info(
            &bm,
            show_unicode(&cfg),
            diff.as_ref().map_or(0, |d| d.status),
            stars_pp,
            player.clone(),
            avatar.clone(),
            flag.clone(),
        );
        if want_team {
            scene.set_hud_images(avatar, flag, team)
        }
        if l.places(
            ["osu", "taiko", "fruits", "mania"][mode.clamp(0, 3) as usize],
            osm_render::extras::hud_layout::Kind::Pp,
        )
        .iter()
        .any(|p| *p != osm_render::extras::hud_layout::Place::Native)
        {
            let _ = super::score_pp::load(inst).join();
            scene.set_live_pp(
                std::fs::read(&map_path)
                    .ok()
                    .map(|b| osm_beatmap::pp::LiveFeed::spawn(b, mode, mods)),
            );
        }
    }
    if let Some(c) = &stage_cfg {
        let split = c.split(mods);
        let lay = osm_render::mania::layout(c, split, w as f32 / (h as f32 / 480.0));
        let ms = osm_render::mania::ManiaSprites::load(
            &map_skin,
            c,
            &lay,
            osm_beatmap::mania::is_native(&bm),
        );
        let mut m = osm_render::mania::ManiaScene::new(
            &bm,
            session.mania_notes(),
            c.clone(),
            ms,
            split,
            relative_speed,
        );
        m.key_names = osm_render::mania::column_keys(&cfg, c, &lay, split)
            .iter()
            .map(|k| {
                k.iter()
                    .map(|n| osm_render::bindings::display(n))
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .collect();
        m.labels_from = Some(0.0);
        m.no_barlines = cfg.bool("IgnoreBarline", false);
        (m.combo_burst, m.burst_random) = (
            cfg.bool("ComboBurst", false),
            sprites.ini.bool("ComboBurstRandom", false),
        );
        scene.set_mania(Some(m));
    }
    let catcher_width = osm_beatmap::catch::catcher_width(&bm, mods, h as u32);
    if catch {
        let cs = osm_beatmap::difficulty::cs_scale(
            bm.difficulty.get("CircleSize").copied().unwrap_or(5.0),
            mods,
        );
        scene.set_catch(Some(osm_render::catch::CatchScene::new(
            session.catch_objects(),
            osm_render::catch::CatchSprites::load(&map_skin, &sprites.ini),
            &catch_colours,
            cs,
            mods,
            catcher_width,
        )));
    }
    if taiko {
        let windows = osm_beatmap::taiko::judge::Judge::new(&bm, mods, vec![]).windows();
        let mut ts = osm_render::taiko::TaikoScene::new(
            &bm,
            session.taiko_objects(),
            osm_render::taiko::TaikoSprites::load(&map_skin, &sprites.ini),
            mods,
            windows,
        );
        ts.storyboard = sb.sprites.len() >= 10;
        ts.key_names = [
            TAIKO_INNER_LEFT,
            TAIKO_INNER_RIGHT,
            TAIKO_OUTER_LEFT,
            TAIKO_OUTER_RIGHT,
        ]
        .map(|k| osm_render::bindings::display(binds.key(k)));
        scene.set_taiko(Some(ts));
    }

    // the background: the map's image, storyboard and video
    let (bg_path, bg_offset) = bm
        .event_images
        .iter()
        .rev()
        .filter(|e| !e.video)
        .find_map(|e| {
            Some((
                osm_render::storyboard::find_ci(&folder, &e.file)?,
                e.offset?,
            ))
        })
        .map_or((None, (0, 0)), |(p, o)| {
            (Some(p), if o == (1, 1) { (0, 0) } else { o })
        });
    let no_fun = cfg.bool("IHateHavingFun", false);
    let img = bg_path
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|b| osm_assets::decode_png(&b).or_else(|| osm_assets::decode_jpeg(&b)))
        .map(Arc::new);
    let mut bg = osm_render::playbg::PlayBg::new(img, &scene, bm.breaks.clone(), vs.dim, no_fun);
    bg.offset = (bg_offset.0 as f32, bg_offset.1 as f32);
    bg.burst_k = if scene.combo_burst { 0.8 } else { 0.4 };
    bg.scale_mode = match cfg.str("ScaleMode") {
        Some("Letterbox" | "0") => 0,
        Some("WidescreenAlways" | "2") => 2,
        _ => 1,
    };
    bg.loaded = true;
    bg.title = (map_mode != 1
        && bm.metadata.get("Title").map(String::as_str) != Some("osu! tutorial"))
    .then(|| {
        diff.as_ref()
            .map(|d| d.title_font.clone())
            .filter(|f| !f.is_empty())
    })
    .flatten()
    .map(|font| osm_render::title::SongTitle::new(&font, builtin, h as f32));
    if sb.has_sprites() || !sb.videos.is_empty() {
        let sb_skin = osm_render::storyboard::SkinSprites {
            skin_dir: skin_dir.clone(),
            builtin,
            game_dir: inst.to_path_buf(),
            beatmap_skin_off: vs.skin_off,
        };
        let mut b = osm_render::storyboard::Board::new(
            sb.clone(),
            &bm,
            &folder,
            Some(sb_skin),
            skin.find("masking-border"),
            true,
        );
        b.enabled = !vs.storyboard_off;
        b.video_on = !vs.video_off && cfg.bool("Video", true);
        if let Some(v) = b.video.as_mut() {
            v.video.rate = osm_beatmap::score::to_rate(1.0, mods);
            v.video.wait = true
        }
        bg.sb = Some(b);
    }
    let mut epilepsy = bm
        .general
        .get("EpilepsyWarning")
        .is_some_and(|v| v.starts_with('1'))
        .then(|| skin.find_in("epilepsy", osm_assets::Source::Builtin))
        .flatten()
        .map(|f| Epilepsy {
            img: Arc::new(f.img),
            scale: f.scale,
            start: 0.0,
            out: None,
        });

    // the clock: the music position `pos` runs at the mod's speed; song time = its rounded value minus the map's offsets (the
    // universal offset is the player's hardware latency, nothing to make up for in a file)
    let clock_offset = (if bm.format_version < 5 { 24.0 } else { 0.0 }
        + diff.as_ref().map_or(0, |d| d.offsets.0 + d.offsets.1) as f64)
        .trunc();
    let (tempo, freq) = if mods & modselect::NC != 0 {
        (1.0, osm_beatmap::score::rate(mods))
    } else {
        (osm_beatmap::score::rate(mods), 1.0)
    };
    // shortcut: the skip lands exactly on the skip point (the game adds stable's random −80..90 ms) so renders repeat exactly
    let start_at = skip_to.unwrap_or(song_start) as f64
        - if preroll {
            CARD_PREROLL * tempo * freq
        } else {
            0.0
        };
    if skip_to.is_some() {
        session.skip(song_start, start_at as i32);
        if let Some(e) = epilepsy.as_mut() {
            e.skip(0.0)
        }
    }
    let mut pos = start_at + clock_offset;
    let mut mix = osm_audio::Mixer::with_speed(Some(music.clone()), pos, tempo, freq);
    // the intro card's cookie dances to the map's music like the title screen's (its offset: the map's, so its beat is the play's)
    let mut intro_card = intro_at.and_then(|at| {
        let track = osm_render::menu::Track {
            path: map_path.clone(),
            bm: bm.clone(),
            music: music.clone(),
            preview_ms: 0.0,
            offset: clock_offset,
        };
        // (the card fades out from 500 ms before the skip point: that far in, in real ms)
        let fade_by = (at as f64 - 500.0 - start_at) / (tempo * freq);
        // the player's card (avatar and stats from the bancho server, else osu.ppy.sh; the HUD's profile when it found one)
        let (avatar, stats) = player_profile(
            inst,
            &player,
            player_id,
            mode.clamp(0, 3) as u8,
            ppy_first,
            source,
        );
        let card_player = osm_render::extras::intro_card::Player {
            name: player.clone(),
            avatar,
            stats,
        };
        Some((
            at,
            osm_render::extras::intro_card::IntroCard::new(
                &skin,
                builtin,
                track,
                "rendered with osmium!",
                PROJECT_URL,
                Some(card_player),
                fade_by,
                h,
                0.0,
            )?,
        ))
    });
    // song time the intro card is gone by: the skip point, or its own fade's end (`fade_at` + 500 real ms) if sooner
    let card_gone = intro_card
        .as_ref()
        .map(|(at, c)| (*at).min((start_at + (c.fade_at() + 500.0) * tempo * freq).ceil() as i32));
    // the scrolling song title comes in with the HUD, when the map starts
    if intro_card.is_some() {
        bg.title_from = session.t_start.max(0)
    }
    // the sound effect stream (plays on while the music is held)
    let mut sfx = osm_audio::Mixer::new(None, 0.0);
    let music_hz = music.native_hz() as f32;

    let mut sched = osm_audio::Scheduler::new(&bm);
    sched.sample_rate = osm_audio::samples_rate(&bm, mods);
    let mut nightcore = (mods & modselect::NC != 0).then(|| osm_audio::NightcoreBeat::new(&bm));
    let mut countdown: Vec<(i32, &str, Option<&str>)> = if skip_to.is_some() {
        vec![]
    } else {
        osm_render::countdown::Countdown::new(&bm)
            .filter(|_| bm.target.is_none())
            .map_or(vec![], |c| c.sounds().to_vec())
    };
    // Target Practice counts every beat from its countdown's "3" instead (with the last beat counted)
    let mut target_count = osm_render::countdown::Countdown::new(&bm)
        .filter(|_| bm.target.is_some())
        .map(|c| (c.go - 3 * c.beat, i32::MIN));
    let countdown_fallback = bank
        .map_file("count3s")
        .or_else(|| ui.named("count3s"))
        .is_none();
    let sb_samples: std::collections::HashMap<String, Option<Arc<osm_audio::Sample>>> = sb
        .samples
        .iter()
        .map(|x| {
            (
                x.path.clone(),
                osm_render::storyboard::find_ci(&folder, &x.path)
                    .and_then(|p| std::fs::read(p).ok())
                    .and_then(|b| osm_audio::decode(&b))
                    .map(Arc::new),
            )
        })
        .collect();
    let mut sb_played = vec![false; sb.samples.len()];
    let spinner_spans = if catch || taiko {
        vec![]
    } else {
        osm_beatmap::judge::spinner_spans(&bm)
    };
    let custom_burst = sprites.ini.int_list("CustomComboBurstSounds");
    let taiko_native = map_mode == 1;
    let objects = scene.object_info();

    // ffmpeg: the frames to a video-only file, muxed with the audio at the end
    let tmp = std::env::temp_dir().join(format!("osmium-render-{}", std::process::id()));
    let (video_tmp, audio_tmp) = (tmp.with_extension("mkv"), tmp.with_extension("f32le"));
    // (the frames arrive as YUV 4:2:0, BT.709 limited range, converted here on every core: ffmpeg's own conversion and the pipe's
    // bandwidth for RGBA held the export back)
    let tags = [
        "-color_range",
        "tv",
        "-colorspace",
        "bt709",
        "-color_primaries",
        "bt709",
        "-color_trc",
        "bt709",
    ];
    let enc = pick_encoder(&encoder_choice);
    eprintln!("osmium: encoding with {}", enc.name);
    let mut ff = osm_assets::command("ffmpeg")
        .args([
            "-y",
            "-v",
            "error",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "yuv420p",
            "-s",
            &format!("{w}x{h}"),
            "-r",
            &fps.to_string(),
        ])
        .args(tags)
        .args(["-i", "-"])
        .args(["-c:v", enc.name])
        .args(enc.quality)
        .args(tags)
        .arg(&video_tmp)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap_or_else(|e| {
            fatal(&format!(
                "can't run ffmpeg ({e}); it must be installed for video export"
            ))
        });
    let video_out = ff.stdin.take().unwrap();
    let mut audio_out = std::io::BufWriter::new(
        std::fs::File::create(&audio_tmp)
            .unwrap_or_else(|e| fatal(&format!("can't write {}: {e}", audio_tmp.display()))),
    );
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    // the frames go out while the replay plays on: worker threads raster each output frame's sub-frames and blend them, a writer
    // thread hands the frames to ffmpeg in order (bounded queues: the playback waits when the workers or ffmpeg fall behind)
    let (work_tx, work_rx) = mpsc::sync_channel::<(usize, Vec<(Arc<Canvas>, f32)>)>(threads * 2);
    let work_rx = Arc::new(Mutex::new(work_rx));
    let (done_tx, done_rx) = mpsc::sync_channel::<(usize, Vec<u8>)>(threads * 2);
    // the frames are drawn by the game's own GL renderer on a context without a window (one thread owns it; it blends and converts
    // them to YUV too), or, without one (or with --cpu), by the CPU rasteriser on every core
    let mut workers = vec![];
    // (no windowless GL context in the browser, on the Wii U, Android or macOS: the CPU rasteriser draws)
    #[cfg(any(
        target_os = "wasi",
        target_os = "cafe",
        target_os = "android",
        target_os = "macos"
    ))]
    {
        cpu = true
    }
    #[cfg(not(any(
        target_os = "wasi",
        target_os = "cafe",
        target_os = "android",
        target_os = "macos"
    )))]
    if !cpu {
        let (rx, tx, (ready_tx, ready_rx)) = (
            work_rx.clone(),
            done_tx.clone(),
            mpsc::channel::<Result<(), String>>(),
        );
        workers.push(std::thread::spawn(move || {
            let mut gl = match osm_render::headless::Headless::new(builtin) {
                Ok(g) => {
                    let _ = ready_tx.send(Ok(()));
                    g
                }
                Err(e) => {
                    let _ = ready_tx.send(Err(e));
                    return;
                }
            };
            loop {
                let Ok((i, group)) = rx.lock().unwrap().recv() else {
                    break;
                };
                let frames: Vec<(&Canvas, f32)> = group.iter().map(|(c, wt)| (&**c, *wt)).collect();
                // (without a half-float target: each frame read back and blended on the CPU)
                let yuv = gl.blend_yuv420(&frames).unwrap_or_else(|| {
                    to_yuv420(
                        &blend_weighted(frames.iter().map(|&(c, wt)| (gl.frame(c), wt)).collect()),
                        w,
                        h,
                    )
                });
                if tx.send((i, yuv)).is_err() {
                    break;
                }
            }
        }));
        match ready_rx.recv() {
            Ok(Ok(())) => eprintln!("osmium: drawing on the GPU"),
            Ok(Err(e)) => {
                eprintln!("osmium: no GPU rendering ({e}), drawing on the CPU");
                cpu = true
            }
            Err(_) => {
                eprintln!("osmium: no GPU rendering, drawing on the CPU");
                cpu = true
            }
        }
    }
    if cpu {
        workers.extend((0..threads).map(|_| {
            let (rx, tx) = (work_rx.clone(), done_tx.clone());
            std::thread::spawn(move || loop {
                let Ok((i, group)) = rx.lock().unwrap().recv() else {
                    break;
                };
                if tx
                    .send((
                        i,
                        to_yuv420(
                            &blend_weighted(
                                group
                                    .iter()
                                    .map(|(c, wt)| (to_rgba(&c.raster(), w), *wt))
                                    .collect(),
                            ),
                            w,
                            h,
                        ),
                    ))
                    .is_err()
                {
                    break;
                }
            })
        }));
    }
    // (only the workers keep the queue: when they stop because ffmpeg did, queueing a frame fails instead of waiting forever)
    drop((done_tx, work_rx));
    let writer = std::thread::spawn(move || {
        let (mut video_out, mut waiting, mut next) =
            (video_out, std::collections::BTreeMap::new(), 0usize);
        for (i, f) in done_rx {
            waiting.insert(i, f);
            while let Some(f) = waiting.remove(&next) {
                if video_out.write_all(&f).is_err() {
                    return None;
                }
                next += 1;
            }
        }
        Some(next)
    });
    // motion blur as danser does it: `blend` frames drawn per video frame, each video frame the Gaussian-weighted sum of a window of
    // 1.5 × as many (so neighbouring windows overlap), here centred on the frame's time (danser's trails it). Sub-frame `m` is at
    // (m + `off`) · `sub_ms`; video frame k's window starts at sub-frame k · blend − window / 2 (times before 0 show the start).
    let weights = blur_weights(blend);
    let off = if weights.len().is_multiple_of(2) {
        0.5
    } else {
        0.0
    };
    // (each sub-frame with the range of its cursor's commands and the song's whole ms it was drawn at, None: the song's clock isn't
    // what moves the frame)
    let (mut window, mut queued): (
        std::collections::VecDeque<(i64, Arc<Canvas>, std::ops::Range<usize>, Option<i32>)>,
        usize,
    ) = (Default::default(), 0);

    // Player state (as in the game's play loop, replay mode)
    let (mut now, mut audio_frames) = (0.0f64, 0usize);
    let sub_ms = 1000.0 / (fps * blend) as f64;
    let sub_at = |m: i64| ((m as f64 + off) * sub_ms).max(0.0);
    let mut sub = -(weights.len() as i64 / 2);
    let mut next_sub = sub_at(sub);
    let mut sixty_clock = osm_beatmap::judge::SixtyClock::default();
    let mut gclock = osm_render::skinned::GameClock::default();
    let mut layers = (0.0f32, 0.0f32, 1.0f32);
    let (mut done, mut passed, mut passed_at) = (false, false, f64::INFINITY);
    let mut completed: Option<i32> = None;
    // song time the fade to the results began: the Player stops updating there (Target Practice's pieces stop moving)
    let mut frozen: Option<i32> = None;
    let mut fail: Option<Fail> = None;
    let mut fail_alpha_from = None;
    // Easy's recovery: (display HP, last step, knob pulse start), lives seen used
    let mut recovery: (Option<(f32, f64, f64)>, usize) = (None, 0);
    let mut fl_t = 0.0;
    // the cursor's textures shrunk to about their drawn size, for the motion blur's merged streaks
    let mut shrunk = std::collections::HashMap::new();
    // the replay cursor at the last update (window px), for the background parallax
    let mut last_cursor = (w as f32 / 2.0, h as f32 / 2.0);
    // smooth parallax: the eased position and when it was last stepped (real ms); it starts on the cursor
    let mut eased: Option<((f32, f32), f64)> = None;
    // the replay's first frame with a real cursor position (stable starts replays with placeholder frames at (256, -500))
    // (when playback reaches it)
    let first_real = inputs
        .iter()
        .position(|i| i.y > -500.0)
        .map_or(i32::MIN, |k| reach[k]);
    let lazer_fl = mods & modselect::LAZER != 0 && !catch && !taiko;
    let mut flashlight = (mods & modselect::FL != 0 && !mania).then(|| {
        if lazer_fl {
            osm_render::flashlight::Flashlight::new_lazer((w as f32, h as f32), -100000.0)
        } else {
            osm_render::flashlight::Flashlight::new((w as f32, h as f32))
        }
    });
    let mut fl_song = None::<i32>;
    let mut sparkles = osm_render::sparkles::Sparkles::new(0.0);
    let mut sparkle_seen = 0;
    let (mut mania_sounds, mut catch_sounds, mut taiko_drums, mut taiko_results) =
        (0usize, 0usize, 0usize, 0usize);
    // combo-burst sounds: events scanned, bursts played, next `comboburst-N`, combo the custom list last checked
    let (mut burst, mut custom_last) = ((0usize, 0usize, 0u32), -1);
    let (mut section, mut passing, mut sb_last) = ((0usize, None::<(i32, bool)>), true, i32::MIN);
    let (mut last_loops, mut catch_last) = (f64::NEG_INFINITY, None::<f64>);
    let bloom = cfg.bool("Shaders", false);
    let softening = bloom && cfg.bool("BloomSoftening", false);
    // the screen transition (level, state) as the game's: fading in from black now; music level (percent)
    let (mut fade_v, mut fade_st, mut music_k) = (140.0f64, Fade::In, 100.0f64);
    let mut ranking: Option<(osm_render::ranking::Ranking, f64)> = None;
    let mut fail_menu_at = None::<f64>;
    let mut t = start_at as i32;
    let knob = |r: &Option<(f32, f64, f64)>, now: f64| {
        r.map(|(_, _, p)| 1.2 - 0.4 * ((now - p) / 150.0).clamp(0.0, 1.0) as f32)
    };
    let r_px = h as f32 / 480.0;
    let field_px = |x: f32, y: f32| {
        (
            (w as f32 - 512.0 * r_px) / 2.0 + x * r_px,
            (h as f32 - 384.0 * r_px) / 4.0 * 3.0 - 16.0 * r_px + y * r_px,
        )
    };
    let hit = |s: Arc<osm_audio::Sample>| osm_audio::Hit {
        rate: 1.0,
        t: 0.0,
        s,
        vol: 1.0,
        pan: 0.0,
    };
    // the progress shown in the game: the play's length estimated from the map's (its last object, at the play's speed, plus about a
    // second to the results screen), then the results screen's time
    let play_ms = ((bm.total_length as f64 - start_at) / (tempo * freq)).max(0.0) + 1000.0;
    // a compression that has to lower the resolution can't spare bits for a background that moves every frame: parallax off
    if parallax > 0.0
        && compress > 0.0
        && bitrates(compress, play_ms / 1000.0)
            .is_some_and(|(k, _)| compress_size(w, h, fps, k) != (w, h))
    {
        eprintln!("osmium: {compress} MB is a tight fit for this video: background parallax off");
        parallax = 0.0;
    }
    let mut shown = None;
    eprintln!(
        "osmium: rendering {}x{} at {fps} fps{} to {out}",
        w,
        h,
        if blend > 1 {
            format!(
                " (motion blur: {blend} frames a frame, {}-frame window)",
                weights.len()
            )
        } else {
            String::new()
        }
    );

    loop {
        // ---- one update at `now` (the play's, until the results screen) ----
        if ranking.is_none() {
            t = match &fail {
                Some(f) => f.song_at(now),
                None => pos.round_ties_even() - clock_offset,
            }
            .floor() as i32;
            // (always watching: stable keeps the 60 Hz grid)
            let sixty = sixty_clock.update(now, true, false);
            if sixty {
                gclock.sixty_tick(now)
            }
            let (span_from, span_to) = session.active_span();
            let in_break = bm.breaks.iter().any(|b| (b.0..=b.1).contains(&t));
            let break_mode = in_break || !(span_from..=span_to).contains(&t);
            // the countdown and Nightcore's beat (song-time sample queue: the music's stream)
            while let Some(&(at, name, fallback)) = countdown.first().filter(|c| c.0 <= t) {
                countdown.remove(0);
                if let Some(s) = named(if countdown_fallback {
                    fallback.unwrap_or(name)
                } else {
                    name
                })
                .filter(|_| t - at < 400)
                {
                    mix.play(&hit(s))
                }
            }
            if let Some(nc) = nightcore.as_mut() {
                for n in nc.update(&bm, t) {
                    if let Some(s) = bank.named(n) {
                        mix.play(&hit(s))
                    }
                }
            }
            if let Some((from, last)) = target_count.as_mut() {
                let beat = osm_render::countdown::sync_beat(&bm.timing_points, t);
                if beat != *last && t > *from {
                    if let Some(s) = ui.named("count") {
                        mix.play(&hit(s))
                    }
                }
                *last = beat;
            }
            // a watched mania replay's scroll speed (its frames' y)
            if mania {
                if let Some(f) = frames_by(t)
                    .checked_sub(1)
                    .map(|k| inputs[k])
                    .filter(|f| f.y > 0.0)
                {
                    let bpm_k = osm_beatmap::mania::relative_speed(&bm, mods, 1, bpm_scale);
                    relative_speed = if (20141029..20151010).contains(&r.score.version) {
                        speed = (f.y as f64).round().clamp(1.0, 40.0) as i32;
                        speed as f64 * bpm_k
                    } else {
                        f.y as f64
                    };
                }
            }
            if !done && (t >= session.t_start || catch || taiko) {
                session.sixty_now = Some(sixty);
                session.elapsed_now = Some(now - catch_last.unwrap_or(now));
                catch_last = Some(now);
                session.advance_to(t + 1);
                // add-ons: the judgements, the play's state, a recorded mod's fail (as when the replay is watched in the game)
                {
                    let ev = session.events();
                    if ev.len() < addon_seen {
                        addon_seen = 0
                    }
                    for e in &ev[addon_seen..] {
                        addon_max_combo = addon_max_combo.max(e.combo);
                        if addon_hooks {
                            osm_render::extras::addons::judgement(e)
                        }
                    }
                    addon_seen = ev.len();
                    osm_render::extras::addons::play_update(addon_base.at(
                        t as f64,
                        ev.last(),
                        addon_max_combo,
                        false,
                        session.failed().is_some(),
                    ));
                    if osm_render::extras::addons::take_fail()
                        && addon_hooks
                        && session.failed().is_none()
                    {
                        session.force_fail(t)
                    }
                }
                let rate = osm_audio::samples_rate(&bm, mods);
                let hits: Vec<osm_audio::Hit> = if let Some(play) = session.mania_play() {
                    let cols = play.columns.max(1) as f32;
                    let v = play.sounds[mania_sounds.min(play.sounds.len())..]
                        .iter()
                        .flat_map(|&(_, i, which)| {
                            let n = &play.notes[i];
                            osm_audio::mania_hits(
                                &bm,
                                &bank,
                                n,
                                which == osm_beatmap::mania::judge::Sound::Head,
                                ((n.column as f32 + 1.0) / cols - 0.5) * 0.8,
                                rate,
                            )
                        })
                        .collect();
                    mania_sounds = play.sounds.len();
                    v
                } else if catch {
                    let objs = session.catch_objects();
                    let v = session.catches()[catch_sounds.min(session.catch_count())..]
                        .iter()
                        .flat_map(|c| {
                            osm_audio::catch_hits(&bm, &bank, &objs[c.obj], c.caught, c.throw, rate)
                        })
                        .collect();
                    catch_sounds = session.catch_count();
                    v
                } else if taiko {
                    let mut v: Vec<osm_audio::Hit> = session.taiko_drums()[taiko_drums..]
                        .iter()
                        .flat_map(|d| {
                            osm_audio::taiko_drum(&bm, &bank, d.t, d.keys, taiko_native, rate)
                        })
                        .collect();
                    taiko_drums = session.taiko_drums().len();
                    let (objs, ev) = (session.taiko_objects(), session.events());
                    v.extend(
                        ev[taiko_results.min(ev.len())..]
                            .iter()
                            .filter(|e| e.part == osm_beatmap::judge::Part::Circle)
                            .flat_map(|e| {
                                osm_audio::taiko_result(
                                    &bm,
                                    &bank,
                                    &objs[e.obj],
                                    e.code,
                                    taiko_native,
                                    rate,
                                )
                            }),
                    );
                    taiko_results = ev.len();
                    v
                } else {
                    sched.poll(&bm, &bank, session.events())
                };
                for x in &hits {
                    mix.play(x)
                }
                // Easy spent a life: the music holds while the bar refills
                if session.recoveries() > recovery.1 {
                    recovery = (
                        Some((
                            session.snapshot(&bm, true).hp_display_at(t) as f32,
                            now,
                            now,
                        )),
                        session.recoveries(),
                    );
                    if let Some(s) = named("readys") {
                        sfx.play(&hit(s))
                    }
                }
                // combo-burst and combo-break sounds
                if session.events().len() != burst.0 {
                    let ev = session.events();
                    for k in burst.0..ev.len() {
                        let (prev, combo) = (if k == 0 { 0 } else { ev[k - 1].combo }, ev[k].combo);
                        if combo <= prev || combo == custom_last {
                            continue;
                        }
                        custom_last = combo;
                        if let Some(s) = net_binary_search(&custom_burst, combo)
                            .and_then(|i| named(&format!("comboburst-{i}")))
                        {
                            sfx.play(&hit(s))
                        }
                    }
                    let breaks = ev[burst.0.saturating_sub(1)..]
                        .windows(2)
                        .filter(|w| w[0].combo > 20 && w[1].combo == 0)
                        .count();
                    if let Some(s) = named("combobreak").filter(|_| mods & (128 | 8192) == 0) {
                        for _ in 0..breaks {
                            sfx.play(&hit(s.clone()))
                        }
                    }
                    burst.0 = ev.len();
                    let rate = osm_beatmap::score::to_rate(1.0, mods);
                    let n = if mania {
                        osm_beatmap::judge::combo_bursts_mania(
                            osm_beatmap::judge::update_combos(session.events()),
                            rate,
                        )
                        .len()
                    } else {
                        osm_beatmap::judge::combo_bursts(
                            osm_beatmap::judge::update_combos(session.events()),
                            &spinner_spans,
                            rate,
                        )
                        .len()
                    };
                    for _ in burst.1..n {
                        if !custom_burst.is_empty() {
                            continue;
                        }
                        let s = named(&format!("comboburst-{}", burst.2))
                            .inspect(|_| burst.2 += 1)
                            .or_else(|| {
                                if burst.2 > 0 {
                                    burst.2 = 1;
                                    named("comboburst-0")
                                } else {
                                    named("comboburst")
                                }
                            });
                        if let Some(s) = s {
                            sfx.play(&hit(s))
                        }
                    }
                    burst.1 = n;
                }
                // section pass / fail
                while let Some(&(s, e)) = bm.breaks.get(section.0).filter(|b| {
                    t >= b.0
                        && bm.metadata.get("Title").map(String::as_str) != Some("osu! tutorial")
                }) {
                    section.0 += 1;
                    if s <= first || session.failed().is_some() {
                        continue;
                    }
                    let pass =
                        session.snapshot(&bm, true).hp_at(s) >= if mania { 160.0 } else { 100.0 };
                    passing = pass;
                    if let Some(at) = osm_render::skinned::section_time(s, e).filter(|_| !mania) {
                        section.1 = Some((at + osm_render::skinned::section_sound(pass), pass))
                    }
                }
                // storyboard samples (Fail-layer ones only while failing, Pass-layer ones while passing)
                if t > sb_last {
                    for (k, x) in sb.samples.iter().enumerate() {
                        let layer_ok = match x.layer {
                            osm_beatmap::storyboard::Layer::Fail => !passing,
                            osm_beatmap::storyboard::Layer::Pass => passing,
                            _ => true,
                        };
                        if sb_played[k] || x.time > t || x.time <= t - 400 || !layer_ok {
                            continue;
                        }
                        sb_played[k] = true;
                        if let Some(Some(s)) = sb_samples.get(&x.path) {
                            mix.play(&osm_audio::Hit {
                                rate: osm_audio::samples_rate(&bm, mods),
                                t: 0.0,
                                s: s.clone(),
                                vol: x.volume as f32 / 100.0,
                                pan: 0.0,
                            })
                        }
                    }
                }
                sb_last = t;
                if let Some((at, pass)) = section.1.filter(|d| t >= d.0) {
                    section.1 = None;
                    if let Some(s) = named(if pass { "sectionpass" } else { "sectionfail" })
                        .filter(|_| t < at + 500)
                    {
                        mix.play(&hit(s))
                    }
                }
                if now - last_loops >= 8.0 {
                    if let Some(play) = session.mania_play() {
                        let slide = play
                            .slides
                            .last()
                            .filter(|&&(_, from)| !play.slide_stops.iter().any(|&s| s >= from));
                        mix.set_loops(
                            slide
                                .and_then(|&(i, from)| {
                                    osm_audio::mania_slide(&bm, &bank, &play.notes[i], from)
                                })
                                .into_iter()
                                .collect(),
                        );
                    } else {
                        let follow: Vec<_> = session
                            .open_follow()
                            .into_iter()
                            .map(|(oi, from)| {
                                (oi, from, session.ball(oi, t).map_or(256.0, |p| p.0))
                            })
                            .collect();
                        mix.set_loops(osm_audio::live_loops(
                            &bm,
                            &bank,
                            &follow,
                            session.last_spin(),
                            t,
                        ));
                    }
                    last_loops = now;
                }
                // the fail: loops stop, `failsound`, the music slows down (Perfect restarts the map in the game: the video ends there)
                if session.failed().is_some() && fail.is_none() {
                    if mods & modselect::PF != 0 {
                        fail_menu_at = Some(now)
                    } else {
                        fail = Some(Fail {
                            freq: music_hz as f64,
                            initial: music_hz as f64,
                            tempo,
                            rate: tempo * freq,
                            ticks: 0,
                            last: now,
                            song: t as f64,
                            t0: now,
                        });
                        mix.set_loops(vec![]);
                        if let Some(s) = bank.map_named("failsound") {
                            sfx.play(&hit(s))
                        }
                    }
                }
                if fail.is_some() || t > session.t_end {
                    done = true
                }
            }
            if !passed
                && fail.is_none()
                && recovery.0.is_none()
                && t > session.t_end - 300
                && (!taiko || session.completed())
            {
                (passed, passed_at, completed) = (true, now, Some(t));
                sparkles.completed = Some(now);
            }
            if let Some(f) = fail.as_mut() {
                if fail_menu_at.is_none() && f.advance(now, |r| mix.set_rate(r)) {
                    fail_menu_at = Some(now)
                }
            }
            // the fade to the results starts the moment the map is passed (the game waits 3 s past the last object and for the
            // storyboard's end first)
            if passed && fail.is_none() && fade_st == Fade::Idle {
                fade_st = Fade::Out
            }
            // Target Practice: a miss without No Fail ends the play as a pass
            if session.target_ended().is_some() && fail.is_none() && fade_st == Fade::Idle {
                fade_st = Fade::Out
            }
            if fade_st != Fade::Idle && frozen.is_none() {
                frozen = Some(t)
            }
            // the replay cursor (window px) and keys
            let replay_cursor = |t: i32| {
                let k = frames_by(t);
                let (x, y) = match (k.checked_sub(1).map(|i| inputs[i]), inputs.get(k)) {
                    (Some(p), Some(n)) if n.t > p.t => {
                        let f = (t - p.t) as f32 / (n.t - p.t) as f32;
                        (p.x + (n.x - p.x) * f, p.y + (n.y - p.y) * f)
                    }
                    (Some(p), _) => (p.x, p.y),
                    (None, n) => n.map_or((256.0, 192.0), |n| (n.x, n.y)),
                };
                (
                    field_px(x, y),
                    k.checked_sub(1).map_or(0, |i| inputs[i].keys),
                )
            };
            let cursor = if mode == 0 {
                replay_cursor(t)
            } else {
                ((-1e4, -1e4), 0)
            };
            // the parallax follows the cursor from where it is when the intro card is gone: no jump as the card goes. Before the
            // replay's first real frame (stable's leading (256, -500) frames put the cursor far above the screen) it waits there
            let hold = card_gone
                .filter(|&end| t < end)
                .unwrap_or(t)
                .max(first_real);
            last_cursor = if mode == 0 {
                replay_cursor(hold).0
            } else {
                cursor.0
            };
            // smooth parallax: eases toward it, closing 1 − e^(−dt / 150 ms) of the gap per step (frame-rate independent)
            if smooth_parallax {
                let (p, t0) = eased.unwrap_or((last_cursor, now));
                let k = 1.0 - (-(now - t0) / 150.0).exp() as f32;
                last_cursor = (
                    p.0 + (last_cursor.0 - p.0) * k,
                    p.1 + (last_cursor.1 - p.1) * k,
                );
                eased = Some((last_cursor, now));
            }
            if let Some(fl) = flashlight.as_mut() {
                let combo = session.events().last().map_or(0, |e| e.combo);
                match session.catcher() {
                    Some(c) => fl.step_catch(
                        now - fl_t,
                        (
                            (w as f32 - 512.0 * r_px) / 2.0 + c.x * r_px,
                            (h as f32 - 384.0 * r_px) / 4.0 * 3.0
                                + osm_beatmap::catch::PLATE_Y * r_px,
                        ),
                        combo,
                        in_break,
                        false,
                    ),
                    None if taiko => fl.step(
                        now - fl_t,
                        (
                            (w as f32 - 512.0 * r_px) / 2.0 + 208.0 * r_px,
                            (h as f32 - 384.0 * r_px) / 4.0 * 3.0 + 208.0 * r_px,
                        ),
                        combo,
                        in_break,
                        false,
                        false,
                    ),
                    None if lazer_fl => {
                        let el = fl_song.map_or(0, |p| t - p) as f64;
                        fl.step_lazer(
                            t as f64,
                            el,
                            cursor.0,
                            combo,
                            osm_render::flashlight::lazer_break(&bm, t, session.t_end - 500),
                            osm_render::flashlight::lazer_sliding(&bm, &session.open_follow(), t),
                        );
                    }
                    None => fl.step(
                        now - fl_t,
                        cursor.0,
                        combo,
                        in_break,
                        !session.open_follow().is_empty(),
                        false,
                    ),
                }
            }
            fl_t = now;
            fl_song = Some(t);
            // sparkles: Relax / Autopilot hits burst in their combo colour
            {
                let relax = mods & (modselect::RX | modselect::AP) != 0;
                let events = session.events();
                let hits: Vec<_> = events[sparkle_seen.min(events.len())..]
                    .iter()
                    .filter(|e| {
                        relax
                            && e.code > 0
                            && matches!(
                                e.part,
                                osm_beatmap::judge::Part::Circle | osm_beatmap::judge::Part::Head
                            )
                    })
                    .map(|e| {
                        (
                            objects.colour(e.obj, !vs.skin_off, &sprites),
                            e.part == osm_beatmap::judge::Part::Circle,
                        )
                    })
                    .collect();
                sparkle_seen = events.len();
                let (sliding, spinning) = if fail.is_some() {
                    (false, false)
                } else {
                    objects.active(t)
                };
                let k = cursor.1;
                sparkles.update(&osm_render::sparkles::Frame {
                    now,
                    cursor: cursor.0,
                    cursor_alpha: 1.0,
                    ratio: r_px,
                    can_burst: fail.is_none(),
                    watching: true,
                    relax,
                    kiai: osm_render::menu::kiai(&bm, t as f64),
                    in_break: break_mode,
                    buttons: (k & 1 != 0, k & 2 != 0),
                    sliding,
                    spinning,
                    hits: &hits,
                    my_pc_sucks: cfg.bool("MyPcSucks", false),
                });
            }
            gclock.step(t, now, osm_beatmap::score::rate(mods));
            if let Some((d, last, pulse)) = recovery.0 {
                let d = (d as f64 + 0.08 * (now - last)).min(200.0) as f32;
                recovery.0 = Some((d, now, if now - pulse >= 150.0 { now } else { pulse }));
                if d as f64 > session.hp() - 5.0 {
                    recovery.0 = None;
                    if let Some(s) = named("gos") {
                        sfx.play(&hit(s))
                    }
                }
            }
        }

        // ---- the frames due now ----
        while next_sub <= now {
            let mut cursor_at = 0..0;
            let mut cv = match ranking.as_mut() {
                Some((rk, _)) => {
                    rk.update(now, (-1e4, -1e4), 0, 0.0, &[], (w, h), true);
                    rk.draw(now, (w, h))
                }
                None => {
                    let mut j = session.snapshot_after(&bm, true, frames_sent);
                    frames_sent = session.input_count();
                    if let Some((d, ..)) = recovery.0 {
                        j.hold_display(t, d)
                    }
                    scene.update(j);
                    if let Some(m) = scene.mania_mut() {
                        m.relative_speed = relative_speed
                    }
                    scene.completed = completed;
                    scene.frozen = frozen;
                    scene.layers = layers;
                    scene.clock = Some((gclock.clone(), now));
                    scene.flashlight = flashlight;
                    scene.knob_scale = knob(&recovery.0, now);
                    // the intro card: fully shown until 2 s after its animations end (`fade_at`) or 500 ms before the skip point, whichever is first, fading out over them while the HUD fades in; the
                    // ruleset's own HUD pieces (the hit error meter, mania's combo and health bar) come back halfway
                    let card_a = intro_card.as_ref().map_or(0.0, |(at, c)| {
                        ((*at - t) as f32 / 500.0)
                            .min(((c.fade_at() + 500.0 - now) / 500.0) as f32)
                            .clamp(0.0, 1.0)
                    });
                    if let Some((_, card)) = intro_card.as_mut().filter(|_| card_a > 0.0) {
                        card.update(now, pos, (w, h))
                    }
                    // with a card the HUD stays away until the map starts (its first object comes in), then fades in over 500 ms
                    let hud_a = if intro_card.is_some() {
                        ((t - session.t_start) as f32 / 500.0).clamp(0.0, 1.0)
                    } else {
                        1.0
                    };
                    scene.ruleset_hud_off = hide_hud || hud_a < 0.5;
                    if let Some(b) = bg.sb.as_mut() {
                        b.step(now, &bm, &scene.judged().events)
                    }
                    bg.set_passing(scene.passing_at(t), t);
                    let fade =
                        (bloom && fade_st != Fade::Out && (fade_st != Fade::Idle || fade_v > 0.0))
                            .then(|| {
                                (
                                    (fade_v.clamp(0.0, 100.0) / 100.0) as f32,
                                    fade_st == Fade::Idle,
                                )
                            });
                    let fail_ticks = fail.as_ref().map_or(0.0, |f| f.anim(now));
                    let mut cv = play_frame(
                        &scene,
                        &mut bg,
                        &sprites,
                        t,
                        now,
                        (w, h),
                        fail_ticks,
                        bloom,
                        fade,
                        mods,
                        vs.dim,
                        music_hz,
                        &mut fail_alpha_from,
                    );
                    // the title screen's background parallax with the replay cursor (stable's background manager: zoom 1.01, drawn
                    // (cursor − centre) / 180 px against it, no easing); the playfield and HUD stay. Without a game cursor (mania, catch,
                    // taiko) it stays centred. Sensitivity k scales the move, and the zoom with it (1 + 0.01 k: still covers the edges). The
                    // song title stays put
                    if parallax > 0.0 {
                        let c = (w as f32 / 2.0, h as f32 / 2.0);
                        let at = if mode == 0 { last_cursor } else { c };
                        let to = cv.title;
                        osm_render::draw::zoom_shift(
                            &mut cv,
                            ..to,
                            1.0 + 0.01 * parallax,
                            c,
                            (
                                -(at.0 - c.0) / 180.0 * parallax,
                                -(at.1 - c.1) / 180.0 * parallax,
                            ),
                        );
                    }
                    // the cursor goes over the Player's own layers; mania / catch / taiko show no game cursor when watching
                    let cursor = cv
                        .cursor
                        .map(|c| cv.cmds.split_off(c.min(cv.cmds.len())))
                        .unwrap_or_default();
                    let (cursor, bloom_pass): (Vec<Cmd>, Vec<Cmd>) = cursor
                        .into_iter()
                        .partition(|c| !matches!(c, Cmd::Bloom { .. }));
                    // Hide HUD: everything the Player draws over the playfield goes (the hit error meter is the ruleset's, just under it)
                    if hide_hud {
                        if let Some(at) = cv.hud {
                            cv.cmds.truncate(at)
                        }
                    }
                    // (the warning arrows before the map's start aren't the HUD: they show at once)
                    if hud_a < 1.0 {
                        for c in cv.cmds.iter_mut().skip(cv.hud.unwrap_or(usize::MAX)) {
                            match c {
                                Cmd::Sprite { img, .. } if sprites.is_warning_arrow(img) => {}
                                Cmd::Sprite { alpha, .. }
                                | Cmd::Video { alpha, .. }
                                | Cmd::Tris { alpha, .. }
                                | Cmd::Body { alpha, .. } => *alpha *= hud_a,
                                _ => {}
                            }
                        }
                    }
                    sparkles.draw(&mut cv, &sprites, now, 1.0);
                    // add-ons draw over the play (their HUDs, a mod's cover), as on the game's play screen
                    let addon_cfg = |k: &str| cfg.str(k).map(str::to_string);
                    // (the cursor was taken off already: drawn at the end, the cursor index left as it was)
                    let cursor_index = cv.cursor.take();
                    let _ = osm_render::extras::addons::frame(
                        &mut cv,
                        &osm_render::extras::addons::FrameInput {
                            screen: "play",
                            now,
                            size: (w, h),
                            mouse: (-1e4, -1e4),
                            buttons: 0,
                            clicked: 0,
                            wheel: 0.0,
                            keys_down: vec![],
                            keys_pressed: vec![],
                            typed: "",
                            cfg: &addon_cfg,
                        },
                    );
                    cv.cursor = cursor_index;
                    if let Some(e) = &epilepsy {
                        e.draw(&mut cv, now, true)
                    }
                    // the cursor stays hidden under the intro card, coming in as it fades
                    let mut cursor = cursor;
                    if card_a > 0.0 {
                        for c in &mut cursor {
                            if let Cmd::Sprite { alpha, .. }
                            | Cmd::Video { alpha, .. }
                            | Cmd::Tris { alpha, .. }
                            | Cmd::Body { alpha, .. } = c
                            {
                                *alpha *= 1.0 - card_a
                            }
                        }
                    }
                    if mode == 0 {
                        cv.cursor = Some(cv.cmds.len());
                        cv.cmds.extend(cursor);
                        cursor_at = cv.cursor.unwrap_or(0)..cv.cmds.len()
                    }
                    // the intro card over the cursor, everything under it blurred (σ up to 2 % of the frame's height) and darkened (30 %
                    // black); its fade sharpens and lightens it (the blur's radius shrinks with the card, nothing crossfades)
                    if let Some((_, card)) = intro_card.as_ref().filter(|_| card_a > 0.0) {
                        cv.cmds.push(Cmd::Blur(0.02 * h as f32 * card_a, 1.0));
                        cv.rect(0.0, 0.0, w as f32, h as f32, [0.0; 3], 0.3 * card_a, false);
                        card.draw(&mut cv, now, card_a, &sprites)
                    }
                    cv.cmds.extend(bloom_pass);
                    cv
                }
            };
            // the transition overlay (black at its level) and, with Shaders, its bloom while the play fades out / softening
            if softening {
                cv.cmds.push(Cmd::Bloom {
                    mag: 0.004,
                    alpha: 0.15,
                    redtint: 0.0,
                    additive: false,
                })
            }
            if bloom && fade_st == Fade::Out {
                cv.cmds.retain(|c| !matches!(c, Cmd::Bloom { .. }));
                let alpha = (fade_v.clamp(0.0, 100.0) / 100.0) as f32;
                BLOOM_ALPHA.store(alpha.to_bits(), Relaxed);
                cv.cmds.push(Cmd::Bloom {
                    mag: 0.004,
                    alpha,
                    redtint: 0.0,
                    additive: false,
                });
            }
            if fade_v > 0.0 {
                cv.rect(
                    0.0,
                    0.0,
                    w as f32,
                    h as f32,
                    [0.0; 3],
                    (fade_v.min(100.0) / 100.0) as f32,
                    false,
                )
            }
            // (the results screen, the fail's slow-down and Easy's held music animate on the wall clock while the song's stands still)
            let song_ms =
                (ranking.is_none() && fail.is_none() && recovery.0.is_none()).then_some(t);
            window.push_back((sub, Arc::new(cv), cursor_at, song_ms));
            let start = queued as i64 * blend as i64 - weights.len() as i64 / 2;
            // the video frame's window is complete
            if sub == start + weights.len() as i64 - 1 {
                let members: Vec<_> = window.iter().filter(|e| e.0 >= start).collect();
                // averaging spreads a fast cursor so thin it looks see-through: instead every sub-frame shows the same streak, the
                // cursor's copies from all the window's sub-frames merged into one image per texture, each texel the most opaque copy there
                // (alpha × its blend weight / the middle's: solid in the middle, fading to the ends; a still cursor stays its own size);
                // being the same in all of them, the blend keeps it at full strength. The rest of the cursor's commands (the trail) come
                // from the middle sub-frame alone.
                let streak: Vec<Cmd> = if members.len() > 1
                    && members.iter().all(|e| !e.2.is_empty())
                {
                    let (mid, top) = (
                        members.len() / 2,
                        weights.iter().cloned().fold(0.0f32, f32::max),
                    );
                    let mid_cmds = &members[mid].1.cmds[members[mid].2.clone()];
                    let copies: Vec<(&Cmd, f32)> = members.iter().enumerate().flat_map(|(j, e)| {
                        let k = weights[j] / top;
                        e.1.cmds[e.2.clone()].iter().filter(|c| matches!(c, Cmd::Sprite { img, .. } if sprites.is_cursor(img))).map(move |c| (c, k))
                    }).collect();
                    let mut out: Vec<Cmd> = mid_cmds
                        .iter()
                        .filter(|c| !matches!(c, Cmd::Sprite { img, .. } if sprites.is_cursor(img)))
                        .cloned()
                        .collect();
                    for c in mid_cmds {
                        if let Cmd::Sprite { img, .. } = c {
                            if sprites.is_cursor(img) {
                                let same: Vec<(&Cmd, f32)> = copies.iter().filter(|(d, _)| matches!(d, Cmd::Sprite { img: i2, .. } if Arc::ptr_eq(i2, img))).cloned().collect();
                                out.extend(merge_streak(c, &same, &mut shrunk));
                            }
                        }
                    }
                    out
                } else {
                    vec![]
                };
                // the play moves on whole ms of song time (only the cursor and a few wall-clock fades in between): sub-frames under a ms
                // apart (blend 32 at 60 fps: 0.52 ms) mostly show the same frame, so neighbours from the same song ms are drawn once with
                // their weights summed. Only where their cursors are the same too: the shared streak, or no cursor at all.
                let same_cursor = !streak.is_empty() || members.iter().all(|e| e.2.is_empty());
                let mut group: Vec<(Arc<Canvas>, f32)> = vec![];
                let mut last_ms = None;
                for (e, &wt) in members.iter().zip(&weights) {
                    if same_cursor && e.3.is_some() && last_ms == e.3 {
                        group.last_mut().unwrap().1 += wt;
                        continue;
                    }
                    last_ms = e.3;
                    if streak.is_empty() {
                        group.push((e.1.clone(), wt));
                        continue;
                    }
                    let mut cv = (*e.1).clone();
                    cv.cmds.splice(e.2.clone(), streak.iter().cloned());
                    group.push((Arc::new(cv), wt));
                }
                if work_tx.send((queued, group)).is_err() {
                    fatal("the frame workers stopped")
                }
                queued += 1;
                let next_start = start + blend as i64;
                window.retain(|e| e.0 >= next_start);
                let done = match &ranking {
                    Some((_, at)) => play_ms + (now - at),
                    None => now.min(play_ms),
                };
                report(
                    Stage::Render,
                    done / (play_ms + results * 1000.0),
                    &mut shown,
                );
                if queued % 60 == 0 {
                    eprint!(
                        "\rosmium: {queued} frames, song {:.1} s   ",
                        t as f64 / 1000.0
                    )
                }
            }
            sub += 1;
            next_sub = sub_at(sub);
        }

        let finished = ranking
            .as_ref()
            .is_some_and(|(_, at)| now >= at + results * 1000.0)
            || fail_menu_at.is_some_and(|at| now >= at);
        if finished {
            break;
        }

        // ---- time moves on to the next update (1 ms, or the next frame) ----
        let next = (now + 1.0).min(next_sub).max(now + 1e-3);
        let dt = next - now;
        let f = dt / FRAME_60;
        // the screen transition and the music level (the game's `present`); faded out: the results screen opens, the music plays on at 50 %
        match fade_st {
            Fade::In => {
                fade_v = (fade_v - 4.0 * f).max(-1.0);
                if fade_v <= 0.0 {
                    fade_st = Fade::Idle
                }
            }
            Fade::Out => {
                fade_v = (fade_v + 10.0 * f).min(100.0);
                if music_k > 50.0 {
                    music_k = (music_k - 8.0 * f).max(50.0)
                }
                if fade_v >= 100.0 {
                    let j = session.snapshot(&bm, false);
                    ranking = Some((
                        results_screen(
                            &bm, &map_path, &j, mods, &r.score, &player, &skin, builtin, &cfg, dim,
                            next,
                        ),
                        next,
                    ));
                    (fade_v, fade_st) = (140.0, Fade::In);
                }
            }
            _ => {}
        }
        // the Player's layer fades (the playfield toward its target, the HUD with the interface toggle; once passed the HUD follows the playfield)
        if ranking.is_none() && fail.is_none() {
            let field = osm_render::skinned::step_layer(
                layers.0,
                osm_render::skinned::playfield_target(t, first, passed),
                dt,
            );
            let iface = if scene.interface { 1.0 } else { 0.0 };
            layers = (
                field,
                if passed {
                    field * iface
                } else {
                    osm_render::skinned::step_layer(layers.1, iface, dt)
                },
                1.0 - ((next - passed_at) / 100.0).clamp(0.0, 1.0) as f32,
            );
        }
        mix.music_vol = (music_k / 100.0) as f32;
        // the audio up to `next`: the music stream holds during Easy's recovery and once failed to the menu
        let held = recovery.0.is_some();
        if !held {
            pos += dt * fail.as_ref().map_or(tempo * freq, |f| f.rate)
        }
        let to = (next * osm_audio::RATE as f64 / 1000.0).round() as usize;
        if to > audio_frames {
            let n = to - audio_frames;
            let (mut a, mut b) = (vec![0.0f32; n * 2], vec![0.0f32; n * 2]);
            if !held {
                mix.render(&mut a)
            }
            sfx.render(&mut b);
            let bytes: Vec<u8> = a
                .iter()
                .zip(&b)
                .flat_map(|(x, y)| (x + y).to_le_bytes())
                .collect();
            if audio_out.write_all(&bytes).is_err() {
                fatal("can't write the audio")
            }
            audio_frames = to;
        }
        now = next;
    }
    drop(work_tx);
    for h in workers {
        let _ = h.join();
    }
    let written = writer
        .join()
        .ok()
        .flatten()
        .unwrap_or_else(|| fatal("ffmpeg stopped taking frames"));
    drop(audio_out);
    eprintln!("\rosmium: {written} frames rendered, encoding                ");
    let encoded = ff.wait().is_ok_and(|s| s.success());
    let audio_in = |c: &mut std::process::Command| {
        c.args([
            "-f",
            "f32le",
            "-ar",
            &osm_audio::RATE.to_string(),
            "-ac",
            "2",
            "-i",
        ])
        .arg(&audio_tmp);
    };
    // (only a video that would come out bigger is compressed: a smaller one keeps its quality, not padded up to the size)
    let secs = written as f64 / fps as f64;
    // (on the safe side: AAC runs a little over its 192 kb/s, and the container adds ~1 %)
    let plain_mb = (std::fs::metadata(&video_tmp).map_or(0, |m| m.len()) as f64
        + secs * 200_000.0 / 8.0)
        * 1.02
        / 1e6;
    if compress > 0.0 && plain_mb <= compress {
        eprintln!("osmium: {plain_mb:.1} MB, already under {compress} MB: not compressed")
    }
    let mut shown = None;
    let ok = encoded
        && match (compress > 0.0 && plain_mb > compress).then(|| bitrates(compress, secs)) {
            None => {
                let mut c = osm_assets::command("ffmpeg");
                c.args(["-y", "-v", "error", "-i"]).arg(&video_tmp);
                audio_in(&mut c);
                c.args([
                    "-map",
                    "0:v",
                    "-map",
                    "1:a",
                    "-c:v",
                    "copy",
                    "-c:a",
                    "aac",
                    "-b:a",
                    "192k",
                    "-shortest",
                ])
                .arg(out)
                .status()
                .is_ok_and(|s| s.success())
            }
            Some(None) => fatal(&format!(
                "{compress} MB is too small for a {secs:.0} s video"
            )),
            // a GPU encoder at a constant bitrate that fills the size (it lands on it)
            Some(Some((video_k, audio_k))) if enc.name != "libx264" => {
                let (sw, sh) = compress_size(w, h, fps, video_k);
                let scale = ["-vf".to_string(), format!("scale={sw}:{sh}:flags=lanczos")];
                eprintln!("osmium: compressing to {compress} MB ({video_k} kb/s video at {sw}x{sh}, {audio_k} kb/s audio)");
                let mut c = osm_assets::command("ffmpeg");
                c.args(["-y", "-v", "error", "-progress", "pipe:1", "-nostats", "-i"])
                    .arg(&video_tmp);
                audio_in(&mut c);
                c.args(&scale)
                    .args(["-c:v", enc.name])
                    .args((enc.bitrate)(video_k))
                    .args(tags)
                    .args([
                        "-map",
                        "0:v",
                        "-map",
                        "1:a",
                        "-c:a",
                        "aac",
                        "-b:a",
                        &format!("{audio_k}k"),
                        "-shortest",
                    ])
                    .arg(out);
                encode_reporting(&mut c, secs, 0.0, 1.0, &mut shown)
            }
            // x264: two passes at the bitrate that fills the size: the first one measures, the second one encodes
            Some(Some((video_k, audio_k))) => {
                let (sw, sh) = compress_size(w, h, fps, video_k);
                let scale = ["-vf".to_string(), format!("scale={sw}:{sh}:flags=lanczos")];
                eprintln!("osmium: compressing to {compress} MB ({video_k} kb/s video at {sw}x{sh}, {audio_k} kb/s audio)");
                let log = tmp.with_extension("pass");
                let mut pass = |n: &str| {
                    let mut c = osm_assets::command("ffmpeg");
                    c.args(["-y", "-v", "error", "-progress", "pipe:1", "-nostats", "-i"])
                        .arg(&video_tmp);
                    if n == "2" {
                        audio_in(&mut c)
                    }
                    c.args(&scale)
                        .args([
                            "-c:v",
                            "libx264",
                            "-preset",
                            "slow",
                            "-b:v",
                            &format!("{video_k}k"),
                            "-pass",
                            n,
                            "-passlogfile",
                        ])
                        .arg(&log)
                        .args(tags);
                    if n == "1" {
                        c.args(["-an", "-f", "null", "-"]);
                    } else {
                        c.args([
                            "-map",
                            "0:v",
                            "-map",
                            "1:a",
                            "-c:a",
                            "aac",
                            "-b:a",
                            &format!("{audio_k}k"),
                            "-shortest",
                        ])
                        .arg(out);
                    }
                    // (the passes take about as long as each other: half the progress each)
                    encode_reporting(
                        &mut c,
                        secs,
                        if n == "1" { 0.0 } else { 0.5 },
                        0.5,
                        &mut shown,
                    )
                };
                let ok = pass("1") && pass("2");
                for ext in ["-0.log", "-0.log.mbtree"] {
                    let mut p = log.clone().into_os_string();
                    p.push(ext);
                    let _ = std::fs::remove_file(p);
                }
                ok
            }
        };
    let _ = (
        std::fs::remove_file(&video_tmp),
        std::fs::remove_file(&audio_tmp),
    );
    if !ok {
        fatal("ffmpeg failed to encode the video")
    }
    let size = std::fs::metadata(out).map_or(0.0, |m| m.len() as f64 / 1e6);
    eprintln!("osmium: wrote {out} ({size:.1} MB)");
}

/// A video encoder: its ffmpeg name, its constant-quality arguments and its arguments for a constant bitrate (kb/s).
struct Encoder {
    name: &'static str,
    quality: &'static [&'static str],
    bitrate: fn(u32) -> Vec<String>,
}

/// The GPUs' H.264 encoders (NVIDIA, AMD, Intel, Apple), tried in that order, then x264 on the CPU.
/// shortcut: only NVENC was tried for quality and size here (cq 24 ≈ x264 crf 18 by eye; CBR lands on the size); the AMD, Intel and Apple
/// settings are their encoders' usual constant-quality / bitrate options, unchecked on real hardware.
const ENCODERS: [Encoder; 5] = [
    Encoder {
        name: "h264_nvenc",
        quality: &["-preset", "p4", "-rc", "vbr", "-cq", "26", "-b:v", "0"],
        bitrate: |k| {
            [
                "-preset",
                "p4",
                "-rc",
                "cbr",
                "-multipass",
                "fullres",
                "-b:v",
            ]
            .map(String::from)
            .into_iter()
            .chain([format!("{k}k")])
            .collect()
        },
    },
    Encoder {
        name: "h264_amf",
        quality: &[
            "-quality", "quality", "-rc", "cqp", "-qp_i", "20", "-qp_p", "22", "-qp_b", "24",
        ],
        bitrate: |k| {
            vec![
                "-quality".into(),
                "quality".into(),
                "-rc".into(),
                "cbr".into(),
                "-b:v".into(),
                format!("{k}k"),
            ]
        },
    },
    Encoder {
        name: "h264_qsv",
        quality: &["-preset", "slow", "-global_quality", "22"],
        bitrate: |k| {
            vec![
                "-preset".into(),
                "slow".into(),
                "-b:v".into(),
                format!("{k}k"),
                "-maxrate".into(),
                format!("{k}k"),
            ]
        },
    },
    Encoder {
        name: "h264_videotoolbox",
        quality: &["-q:v", "65"],
        bitrate: |k| vec!["-b:v".into(), format!("{k}k")],
    },
    Encoder {
        name: "libx264",
        quality: &["-preset", "medium", "-crf", "18"],
        bitrate: |k| {
            vec![
                "-preset".into(),
                "medium".into(),
                "-b:v".into(),
                format!("{k}k"),
            ]
        },
    },
];

/// The encoder for `choice` ("auto": the first GPU one ffmpeg can open here, "cpu": x264, else that name; one it can't open falls back
/// to x264), checked with a 3-frame test encode.
fn pick_encoder(choice: &str) -> &'static Encoder {
    let x264 = &ENCODERS[4];
    let works = |e: &Encoder| {
        osm_assets::command("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=black:s=320x240:r=60",
                "-frames:v",
                "3",
                "-pix_fmt",
                "yuv420p",
                "-c:v",
                e.name,
            ])
            .args(e.quality)
            .args(["-f", "null", "-"])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    };
    match choice {
        "cpu" | "libx264" => x264,
        "auto" | "" => ENCODERS[..4].iter().find(|e| works(e)).unwrap_or(x264),
        name => match ENCODERS.iter().find(|e| e.name == name) {
            Some(e) if works(e) => e,
            _ => {
                eprintln!("osmium: the encoder {name} isn't usable here, using libx264");
                x264
            }
        },
    }
}

/// The (video, audio) bitrates (kb/s) that fill `mb` megabytes (10^6 bytes) over `secs` seconds, 3 % kept for the container and the
/// encoder's error; the audio gets 192 / 128 / 64 kb/s as the budget allows. None: not even 50 kb/s of video would fit.
fn bitrates(mb: f64, secs: f64) -> Option<(u32, u32)> {
    let total = mb * 8000.0 * 0.97 / secs.max(0.001);
    let audio = if total >= 2000.0 {
        192.0
    } else if total >= 800.0 {
        128.0
    } else {
        64.0
    };
    let video = total - audio;
    (video >= 50.0).then_some((video as u32, audio as u32))
}

/// What an export is doing, for the game's progress message.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Stage {
    Render,
    Compress,
}

/// The start of an export's progress lines on stdout: `osmium-progress render|compress <0-100>`, read by the game (`poll_renders`).
const PROGRESS: &str = "osmium-progress";

/// Prints the progress line for `frac` (0-1) of `stage`, only when its whole percent changed since the last one (`shown`).
fn report(stage: Stage, frac: f64, shown: &mut Option<(Stage, u32)>) {
    let now = (stage, (frac.clamp(0.0, 1.0) * 100.0) as u32);
    if *shown == Some(now) {
        return;
    }
    *shown = Some(now);
    // (the game may have been closed since: nobody reads it then, and the export goes on to the end)
    let _ = writeln!(
        std::io::stdout(),
        "{PROGRESS} {} {}",
        if stage == Stage::Render {
            "render"
        } else {
            "compress"
        },
        now.1
    );
}

/// A progress line's stage and percent.
fn parse_progress(line: &str) -> Option<(Stage, u32)> {
    let (stage, pct) = line.strip_prefix(PROGRESS)?.trim().split_once(' ')?;
    Some((
        match stage {
            "render" => Stage::Render,
            "compress" => Stage::Compress,
            _ => return None,
        },
        pct.trim().parse().ok()?,
    ))
}

#[test]
fn progress_lines_round_trip() {
    assert_eq!(
        parse_progress("osmium-progress compress 42"),
        Some((Stage::Compress, 42))
    );
    assert_eq!(
        parse_progress("osmium-progress render 7"),
        Some((Stage::Render, 7))
    );
    assert_eq!(parse_progress("pci id for fd 11"), None);
}

/// Runs an ffmpeg encode (given `-progress pipe:1`) of a `secs`-long video, reporting it as `from` to `from + span` of the compression.
fn encode_reporting(
    c: &mut std::process::Command,
    secs: f64,
    from: f64,
    span: f64,
    shown: &mut Option<(Stage, u32)>,
) -> bool {
    let Ok(mut child) = c.stdout(std::process::Stdio::piped()).spawn() else {
        return false;
    };
    for line in std::io::BufRead::lines(std::io::BufReader::new(child.stdout.take().unwrap()))
        .map_while(Result::ok)
    {
        if let Some(us) = line
            .strip_prefix("out_time_us=")
            .and_then(|v| v.trim().parse::<f64>().ok())
        {
            report(
                Stage::Compress,
                from + span * (us / 1e6 / secs.max(0.001)).clamp(0.0, 1.0),
                shown,
            );
        }
    }
    child.wait().is_ok_and(|s| s.success())
}

/// The size a compressed video is encoded at: the render's own while it gets at least 0.017 bits a pixel a frame, else the largest of
/// 1080, 900, 720, 540, 480 and 360 lines (same aspect, even sizes) that does, 360 at the least. Measured (VMAF on a 149 s replay at
/// 720p60, blur 32): at 450 kb/s 720p scores 72.6, 480p 77.0 (worst 5 % 60 -> 72); at 1400 kb/s 720p stays best; 900 kb/s is the turn.
fn compress_size(w: usize, h: usize, fps: u32, video_k: u32) -> (usize, usize) {
    let fits = |sw: usize, sh: usize| {
        video_k as f64 * 1000.0 / (sw as f64 * sh as f64 * fps as f64) >= 0.017
    };
    if fits(w, h) {
        return (w, h);
    }
    let at = |lines: usize| {
        (
            ((w as f64 * lines as f64 / h as f64 / 2.0).round() as usize * 2).max(2),
            lines,
        )
    };
    [1080, 900, 720, 540, 480]
        .into_iter()
        .filter(|&l| l < h)
        .map(at)
        .find(|&(sw, sh)| fits(sw, sh))
        .unwrap_or(if h > 360 { at(360) } else { (w, h) })
}

#[test]
fn compress_lowers_the_size_only_when_the_bitrate_is_short() {
    assert_eq!(compress_size(1280, 720, 60, 1400), (1280, 720));
    assert_eq!(compress_size(1280, 720, 60, 900), (960, 540));
    assert_eq!(compress_size(1280, 720, 60, 450), (854, 480));
    assert_eq!(compress_size(1280, 720, 60, 100), (640, 360));
    assert_eq!(compress_size(320, 240, 60, 10), (320, 240));
}

#[test]
fn compress_fills_the_size_and_refuses_too_little() {
    // 10 MB over 60 s: 1293 kb/s in all, 128 of it audio
    assert_eq!(bitrates(10.0, 60.0), Some((1165, 128)));
    assert_eq!(bitrates(100.0, 60.0), Some((12741, 192)));
    assert_eq!(bitrates(0.5, 600.0), None);
}

/// sRGB frames (RGBA bytes) summed with their weights (summing to 1) in linear light, as the GPU's accumulator does (`Gpu::blend_yuv420`).
fn blend_weighted(mut group: Vec<(Vec<u8>, f32)>) -> Vec<u8> {
    if group.len() == 1 {
        return group.pop().unwrap().0;
    }
    let (decode, encode) = srgb_tables();
    let mut sum = vec![0f32; group[0].0.len()];
    for (f, wt) in &group {
        for (s, &v) in sum.iter_mut().zip(f) {
            *s += decode[v as usize] * wt
        }
    }
    sum.into_iter()
        .map(|s| encode[(s.clamp(0.0, 1.0) * SRGB_STEPS as f32).round() as usize])
        .collect()
}

/// danser's motion blur weights (its default "GaussSymmetric" blend function, multiplier 1.5: 1 + 100 · e^−(1.5 (2t − 1))², t across the
/// window), normalised, for a window of 1.5 × `oversample` frames (danser's recommended BlendFrames); one frame of weight 1 without blur.
fn blur_weights(oversample: u32) -> Vec<f32> {
    if oversample <= 1 {
        return vec![1.0];
    }
    let n = (1.5 * oversample as f64).round() as usize;
    let w: Vec<f64> = (0..n)
        .map(|i| 1.0 + 100.0 * (-(1.5 * (2.0 * i as f64 / (n - 1) as f64 - 1.0)).powi(2)).exp())
        .collect();
    let sum: f64 = w.iter().sum();
    w.into_iter().map(|v| (v / sum) as f32).collect()
}

/// The CPU rasteriser's 0x00RRGGBB pixels (`w` a row, top row first) as RGBA bytes bottom row first, like a GL read-back.
fn to_rgba(px: &[u32], w: usize) -> Vec<u8> {
    let mut out = vec![0u8; px.len() * 4];
    for (o, row) in out.chunks_exact_mut(w * 4).zip(px.chunks_exact(w).rev()) {
        for (o, &p) in o.as_chunks_mut::<4>().0.iter_mut().zip(row) {
            *o = [(p >> 16) as u8, (p >> 8) as u8, p as u8, 255]
        }
    }
    out
}

/// RGBA (bottom row first, as GL reads it back) as YUV 4:2:0 planes, top row first: BT.709, limited range, each chroma sample from
/// its 2 × 2 pixels (`w`, `h` even).
fn to_yuv420(rgba: &[u8], w: usize, h: usize) -> Vec<u8> {
    let mut out = vec![0u8; w * h * 3 / 2];
    let (luma, chroma) = out.split_at_mut(w * h);
    let (cb, cr) = chroma.split_at_mut(w * h / 4);
    // (the coefficients × 65536)
    let px = |x: usize, y: usize| {
        let p = &rgba[((h - 1 - y) * w + x) * 4..][..3];
        [p[0] as i32, p[1] as i32, p[2] as i32]
    };
    for y in 0..h {
        for x in 0..w {
            let [r, g, b] = px(x, y);
            luma[y * w + x] = (16 + ((11966 * r + 40254 * g + 4064 * b + 32768) >> 16)) as u8
        }
    }
    for y in 0..h / 2 {
        for x in 0..w / 2 {
            let mut s = [0i32; 3];
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let p = px(2 * x + dx, 2 * y + dy);
                for c in 0..3 {
                    s[c] += p[c]
                }
            }
            let [r, g, b] = s;
            cb[y * w / 2 + x] =
                (128 + ((-6596 * r - 22189 * g + 28784 * b + (1 << 17)) >> 18)).clamp(0, 255) as u8;
            cr[y * w / 2 + x] =
                (128 + ((28784 * r - 26145 * g - 2639 * b + (1 << 17)) >> 18)).clamp(0, 255) as u8;
        }
    }
    out
}

#[test]
fn yuv_is_bt709_limited_and_flipped() {
    // a 2 × 2 frame: white top row, black bottom row (bottom row first in the buffer)
    let rgba = [
        [0, 0, 0, 255],
        [0, 0, 0, 255],
        [255, 255, 255, 255],
        [255, 255, 255, 255],
    ]
    .concat();
    assert_eq!(to_yuv420(&rgba, 2, 2), [235, 235, 16, 16, 128, 128]);
    let red = [[255, 0, 0, 255]; 4].concat();
    assert_eq!(to_yuv420(&red, 2, 2), [63, 63, 63, 63, 102, 240]);
}

#[test]
fn blending_weighs_each_frame() {
    assert_eq!(blend_weighted(vec![(vec![7, 200], 1.0)]), [7, 200]);
    // in linear light: half of white over black is 50 % of the light (188), not 128; the same value stays put
    assert_eq!(
        blend_weighted(vec![(vec![0, 255, 77], 0.5), (vec![255, 0, 77], 0.5)]),
        [188, 188, 77]
    );
    // danser's window: 1.5 × the frames, symmetric, peaking in the middle, summing to 1
    let w = blur_weights(16);
    assert_eq!(w.len(), 24);
    assert!(
        (w.iter().sum::<f32>() - 1.0).abs() < 1e-5
            && (w[0] - w[23]).abs() < 1e-7
            && w[11] > w[5]
            && w[5] > w[0]
    );
    assert_eq!(blur_weights(1), [1.0]);
}

/// The results screen of a watched replay, as the game opens it (animations done, no Retry / Replay / back button, no ranking dialog).
#[allow(clippy::too_many_arguments)]
fn results_screen(
    bm: &osm_beatmap::Beatmap,
    map_path: &Path,
    j: &osm_beatmap::judge::Judged,
    mods: i32,
    sc: &osm_db::Score,
    player: &str,
    skin: &SkinLookup,
    builtin: &[&Resources],
    cfg: &options::Cfg,
    dim: Option<f64>,
    now: f64,
) -> osm_render::ranking::Ranking {
    use osm_render::ranking::{self, Ranking, Score};
    let mania = j.mania.is_some();
    let mut s = Score::from_judged(j, if mania { 0 } else { ranking::max_combo(bm, j) }, mods);
    if mania {
        s.mods = osm_beatmap::mania::canonical_key_mods(bm, mods)
    }
    let m = |k: &str| bm.metadata.get(k).map_or("", |s| s.as_str()).to_string();
    let (artist, title, version) = (m("Artist"), m("Title"), m("Version"));
    s.title = format!(
        "{}{}",
        if artist.is_empty() {
            title
        } else {
            format!("{artist} - {title}")
        },
        if version.is_empty() {
            String::new()
        } else {
            format!(" [{version}]")
        }
    );
    s.creator = m("Creator");
    s.pp = std::fs::read(map_path).ok().and_then(|b| s.performance(&b));
    s.player = player.to_string();
    // the replay's own date (Windows ticks → Unix seconds)
    s.date = ranking::date_string((sc.timestamp_ticks - 621_355_968_000_000_000) / 10_000_000);
    // (the render's dim when one is set, else the game's, as the game's results screen takes it)
    let level = dim
        .unwrap_or_else(|| cfg.num("DimLevel", 80.0))
        .clamp(0.0, 100.0);
    let dark = (if cfg.bool("IHateHavingFun", false) {
        level
    } else {
        (level - 30.0).max(0.0)
    } / 100.0) as f32;
    let bg = bm
        .background
        .as_ref()
        .and_then(|f| std::fs::read(osm_render::storyboard::find_ci(map_path.parent()?, f)?).ok())
        .and_then(|b| osm_assets::decode_png(&b).or_else(|| osm_assets::decode_jpeg(&b)))
        .map(Arc::new);
    let loc = std::collections::HashMap::new();
    let mut rk = Ranking::new(
        s,
        skin,
        builtin,
        now,
        true,
        false,
        bg,
        dark,
        ranking::DialogText {
            local_rank: -1,
            name: "",
            loc: &loc,
            online: None,
        },
    );
    rk.no_back = true;
    rk.skip(now);
    rk
}

impl Ctx<'_> {
    /// stable's replay export: the file in Replays/ and a notification (a click opens its folder), or the failure notice.
    pub(crate) fn export_replay(&self, p: &scores::Play, title: &str, h: f32) {
        let now = self.t0.elapsed().as_secs_f64() * 1000.0;
        let o = self.opts.borrow();
        let mut n = self.notes.borrow_mut();
        match scores::export(self.inst, p, title) {
            Ok(path) => n.show(
                &o.l("ScoreManager_SavedReplayToFile")
                    .replace("{0}", &path.to_string_lossy()),
                [138, 43, 226],
                6000.0,
                Some(format!("file:{}", path.display())),
                now,
                h,
            ),
            Err(_) => n.show_default(&o.l("ScoreManager_ReplayFailed"), now, h),
        }
    }

    /// osmium's Export button: the watched replay (`osr`) rendered to `Videos/<player> - <title>.mp4` by a separate `osmium --render`
    /// process (the options panel's Video export settings apply); `poll_renders` tells when it's done.
    /// (with the bancho server, and the player's id when the game knows it, for a lazer layout's avatar and flag; `ppy_first`: a replay
    /// not downloaded from the server, its player looked up on osu.ppy.sh first). One at a time: refused with a centre message while one runs.
    pub(crate) fn start_render(
        &self,
        osr: &[u8],
        title: &str,
        player: &str,
        ppy_first: bool,
        h: f32,
    ) {
        let now = self.t0.elapsed().as_secs_f64() * 1000.0;
        if !self.renders.borrow().is_empty() {
            return self.notice.borrow_mut().show(
                "A video export is already running!",
                2000.0,
                now,
                h,
            );
        }
        // the export reads the settings from the cfg file: options changed since the last save must be in it
        if let Err(e) = self.opts.borrow_mut().save() {
            eprintln!("saving the cfg: {e}")
        }
        let dir = self.inst.join("Videos");
        let stem: String = format!(
            "{} - {title}",
            if player.trim().is_empty() {
                "Guest"
            } else {
                player
            }
        )
        .chars()
        .filter(|c| !"\\/:*?\"<>|".contains(*c) && !c.is_control())
        .collect();
        let out = (0..)
            .map(|n| {
                dir.join(if n == 0 {
                    format!("{stem}.mp4")
                } else {
                    format!("{stem} ({n}).mp4")
                })
            })
            .find(|p| !p.exists())
            .unwrap_or_default();
        let tmp = std::env::temp_dir().join(format!(
            "osmium-export-{}-{}.osr",
            std::process::id(),
            self.renders.borrow().len() + now as usize
        ));
        let log = std::fs::create_dir_all(self.inst.join("Logs"))
            .and_then(|_| std::fs::File::create(self.inst.join("Logs").join("render.log")));
        let child = std::fs::create_dir_all(&dir)
            .and_then(|_| std::fs::write(&tmp, osr))
            .and_then(|_| std::env::current_exe())
            .and_then(|exe| {
                osm_assets::command(exe)
                    .args(["--no-copy", "--render"])
                    .arg(&tmp)
                    .arg(&out)
                    .arg("--temp-replay")
                    .args(render_args(
                        if ppy_first {
                            None
                        } else {
                            self.known_player(player).map(|k| k.0)
                        },
                        ppy_first,
                    ))
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::piped())
                    .stderr(log.map_or(std::process::Stdio::null(), std::process::Stdio::from))
                    .spawn()
            });
        match child {
            Ok(mut c) => {
                // its progress lines, read on a thread (the latest kept for `poll_renders`)
                let progress = Arc::new(Mutex::new(None));
                if let Some(o) = c.stdout.take() {
                    let p = progress.clone();
                    std::thread::spawn(move || {
                        for line in std::io::BufRead::lines(std::io::BufReader::new(o))
                            .map_while(Result::ok)
                        {
                            if let Some(x) = parse_progress(&line) {
                                *p.lock().unwrap() = Some(x)
                            }
                        }
                    });
                }
                self.renders.borrow_mut().push((c, out, tmp, progress));
            }
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                self.notes.borrow_mut().show_default(
                    &format!("Couldn't start the video export: {e}"),
                    now,
                    h,
                )
            }
        }
    }

    /// The running video exports' progress in the centre message (the first one's), and the ones that finished: a notification each (the
    /// video opens on a click), their temporary replay files removed.
    pub(crate) fn poll_renders(&self, h: f32) {
        let mut rs = self.renders.borrow_mut();
        let now = self.t0.elapsed().as_secs_f64() * 1000.0;
        rs.retain_mut(|(c, out, tmp, _)| {
            let Ok(Some(st)) = c.try_wait() else {
                return true;
            };
            let _ = std::fs::remove_file(&*tmp);
            let mut n = self.notes.borrow_mut();
            if st.success() {
                n.show(
                    &format!("Saved video to {}.", out.display()),
                    [138, 43, 226],
                    6000.0,
                    Some(format!("file:{}", out.display())),
                    now,
                    h,
                )
            } else {
                n.show_default(
                    "Video export failed. Please check Logs/render.log for details.",
                    now,
                    h,
                )
            }
            false
        });
        // a lazer intro's download finished: a notification and sound like an osu!direct download's
        if let Some(name) = super::lazer_intro::take_finished() {
            self.notes.borrow_mut().show(
                &format!(
                    "Finished downloading {name}. Please restart osmium! to apply the change."
                ),
                [255; 3],
                3000.0,
                Some("restart".into()),
                now,
                h,
            );
            if !(self.playing.get() && !self.opts.borrow().cfg.bool("PopupDuringGameplay", true)) {
                if let Some(s) = self.bank.named("match-confirm") {
                    self.ui_sfx.hits(vec![osm_audio::Hit {
                        rate: 1.0,
                        t: 0.0,
                        s,
                        vol: 1.0,
                        pan: 0.0,
                    }])
                }
            }
        }
        let mut notice = self.notice.borrow_mut();
        match rs.first() {
            Some((.., p)) => {
                let (stage, pct) = p.lock().unwrap().unwrap_or((Stage::Render, 0));
                let doing = if stage == Stage::Render {
                    "Rendering"
                } else {
                    "Compressing"
                };
                notice.progress(
                    &format!("{doing} MP4, please wait... ({pct}%)\nThis might slow down your PC."),
                    now,
                    h,
                );
            }
            // (else a lazer intro's download, while it runs)
            None => match super::lazer_intro::progress() {
                Some(pct) => {
                    notice.progress(&format!("Downloading intro sequence... ({pct}%)"), now, h)
                }
                None => notice.end_progress(now),
            },
        }
    }

    /// A replay file's export (a saved score's, a watched replay's), like `export_replay`.
    pub(crate) fn export_osr(&self, osr: std::io::Result<Vec<u8>>, title: &str, h: f32) {
        let now = self.t0.elapsed().as_secs_f64() * 1000.0;
        let o = self.opts.borrow();
        let mut n = self.notes.borrow_mut();
        // (the file is named after the replay's own player, date and mode)
        match osr
            .ok()
            .and_then(|b| osm_db::parse_osr(&b).ok().map(|r| (b, r.score)))
            .ok_or(())
            .and_then(|(b, sc)| {
                scores::export_bytes(
                    self.inst,
                    &b,
                    &sc.player,
                    title,
                    sc.timestamp_ticks,
                    sc.mode,
                )
                .map_err(|_| ())
            }) {
            Ok(path) => n.show(
                &o.l("ScoreManager_SavedReplayToFile")
                    .replace("{0}", &path.to_string_lossy()),
                [138, 43, 226],
                6000.0,
                Some(format!("file:{}", path.display())),
                now,
                h,
            ),
            Err(_) => n.show_default(&o.l("ScoreManager_ReplayFailed"), now, h),
        }
    }
}

/// `start_render`'s extra arguments: the bancho server (the export looks the player up there) and the player's id and country when the
/// game knows them (`Ctx::known_player`), `--ppy-first` for a replay that didn't come from the server.
fn render_args(known: Option<(i32, Option<String>)>, ppy_first: bool) -> Vec<String> {
    let mut a = vec![];
    if let Some(s) = osm_render::bancho::server() {
        a.extend(["--devserver".to_string(), s.to_string()])
    }
    if ppy_first {
        a.push("--ppy-first".to_string())
    }
    if let Some((id, country)) = known {
        a.extend(["--player-id".to_string(), id.to_string()]);
        if let Some(c) = country {
            a.extend(["--player-country".to_string(), c])
        }
    }
    a
}
