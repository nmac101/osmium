//! Title screen / main menu (main menu, logo visualiser and music controls).
//! Field 10 coordinates are 640x480 units with the origin at the window centre (`x * ratio`, ratio = h / 480); sprites use the usual 0.625 scale.
//! Nothing of the online side (osu!direct, tips, news) is ported; the user panel shows the signed-in user (`UserPanel`, see `bancho`).
use crate::draw::{fade_from, Canvas, Cmd};
use crate::skinned::{blit, blit_mode, blit_rot, draw_cursor_fading, ease_out, Sp, Sprites};
use osm_assets::{Image, Resources, SkinLookup};
use osm_beatmap::{judge::Input, Beatmap};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

// osmium's NXUI interface: its title screen parts
#[path = "extras/menu.rs"]
mod extras;
use extras::{logo_outline, outline_at};
#[path = "extras/nxui/menu.rs"]
mod nxui;
use nxui::turned;

pub const BARS: usize = 1024;
const IDLE_MS: f64 = 6000.0;
/// In `update`'s keys: one per key pressed this frame (whatever the key; the play tier's idle wake-up).
pub const ANY_KEY: char = '\u{F0FF}';
/// Intro length; the cover lifts 120 ms before it
const INTRO_MS: f64 = 2558.0;
const COVER_OFF: f64 = INTRO_MS - 120.0;
/// stable's 60 Hz tick (`GameBase.SixtyFramesPerSecondFrame`)
const TICK: f64 = 1000.0 / 60.0;
/// the intro stage counter is at 100 after 20 ticks from the cover lift and passes it at the 21st (+5 per tick, from 0); the intro is
/// kept a little past that
const INTRO_END: f64 = COVER_OFF + 22.0 * TICK;
/// outro: the mode transition fades to black at 0.6 per frame = 2778 ms
const OUTRO_MS: f64 = 100.0 / 0.6 * 1000.0 / 60.0;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tier {
    Main,
    Play,
}

/// What the menu wants the caller to do.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Action {
    None,
    Solo,
    /// the Edit button: song select for the editor
    Edit,
    Exit,
    /// the osu!direct tab or D: open osu!direct
    Direct,
    /// a music control (top right) or its key
    Music(crate::music::Music),
    /// the Options button: toggle the options panel
    Options,
    /// Esc / Q on the main tier, or Exit with `confirm_exit`: ask first, then call `exit` if confirmed
    ConfirmExit,
    /// F on the main tier: the FPS counter on / off
    ToggleFps,
    /// a feature this port doesn't have yet (multiplayer): "Not implemented"
    NotImplemented,
    /// Multiplayer: the lobby (when connected)
    Multiplayer,
    /// the user panel was clicked: sign in, or the profile
    User,
    /// the ppy logo was clicked: open the project's page (unless the chat is showing)
    Copyright,
    /// an online menu image with a link was clicked: `banner_clicked` (unless the chat is showing)
    Banner,
}

/// One of the title screen's online images (`menu_content`), BottomCentre at the bottom centre of the bars layer: fades in over
/// 1000 ms once loaded; a replaced one fades out over 500 ms and stays hoverable / clickable until gone, as in stable. Hover
/// scales it to 1.1× (500 ms OutBounce), leaving back (500 ms OutCubic); transforms start a frame early.
#[derive(Clone)]
struct Banner {
    img: Arc<Image>,
    /// 0.5 for a hi-res `@2x` image, else 1
    base: f32,
    link: Option<String>,
    /// fade: (start, ms, from, to)
    fade: (f64, f64, f32, f32),
    /// scale tween: (start, ms, from, to, easing)
    scale: (f64, f64, f32, f32, i32),
    hover: bool,
    press: Option<(f32, f32)>,
}

impl Banner {
    fn alpha(&self, now: f64) -> f32 {
        let (t, d, a, b) = self.fade;
        a + (b - a) * ((now - t) / d).clamp(0.0, 1.0) as f32
    }
    fn scale_at(&self, now: f64) -> f32 {
        let (t, d, a, b, e) = self.scale;
        osm_beatmap::storyboard::ease(e, (now - t).clamp(0.0, d), a as f64, (b - a) as f64, d)
            as f32
    }
    /// on-screen size in window px
    fn size(&self, now: f64, ratio: f32) -> (f32, f32) {
        let k = self.scale_at(now) * 0.625 * ratio;
        (self.img.w as f32 * k, self.img.h as f32 * k)
    }
    fn gone(&self, now: f64) -> bool {
        self.fade.3 == 0.0 && now >= self.fade.0 + self.fade.1
    }
}

/// The track playing behind the menu.
/// `offset`: stable's audio clock offset for this track (24 ms for maps older than format v5, + the map's local and online offsets,
/// − the universal offset); the beat runs on the rounded music position minus it. Starts with the format part; the caller adds the rest.
pub struct Track {
    pub path: PathBuf,
    pub bm: Beatmap,
    pub music: Arc<osm_audio::Music>,
    pub preview_ms: f64,
    pub offset: f64,
}

/// One difficulty of stable's beatmap list (`BeatmapManager.Beatmaps`), as the music player picks from it.
#[derive(Clone)]
pub struct SongEntry {
    pub path: PathBuf,
    pub sort_title: String,
    pub audio: bool,
}

/// stable's `SortTitle`: "Artist - Title", else the title, else the .osu file name.
pub fn sort_title(artist: &str, title: &str, file: &str) -> String {
    if !artist.is_empty() {
        format!("{artist} - {title}")
    } else if !title.is_empty() {
        title.to_string()
    } else {
        file.to_string()
    }
}

/// Stable's beatmap list: every difficulty in osu!.db order (those whose .osu still exists), then the .osu files the db doesn't know,
/// each inserted where `List.BinarySearch` by file name puts it (the list isn't sorted, so this is the search's own spot).
pub fn scan_maps(inst: &Path) -> Vec<SongEntry> {
    // the game's own osu!.db: the Songs folder may be elsewhere (another beatmap source)
    let (songs, db) = (osm_assets::songs_dir(inst), crate::select::osu_db(inst));
    let songs = songs.as_path();
    let mut known = std::collections::HashSet::new();
    let mut v: Vec<SongEntry> = db
        .iter()
        .flat_map(|d| &d.beatmaps)
        .filter_map(|e| {
            let dir = songs.join(&e.folder);
            // existence from the folder's remembered listing (each stat is an SD card round trip on the Wii U)
            let path = osm_assets::find_ci_name(&dir, &e.osu_file)?;
            known.insert((e.folder.to_lowercase(), e.osu_file.to_lowercase()));
            Some(SongEntry {
                sort_title: sort_title(&e.artist, &e.title, &e.osu_file),
                audio: osm_assets::find_ci_name(&dir, &e.audio_file).is_some(),
                path,
            })
        })
        .collect();
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(songs)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| osm_assets::entry_is_dir(e))
        .map(|e| e.path())
        .collect();
    dirs.sort();
    for d in dirs {
        let folder = d
            .file_name()
            .map_or(String::new(), |f| f.to_string_lossy().to_lowercase());
        let mut files: Vec<PathBuf> = osm_assets::file_names(&d)
            .into_iter()
            .map(|n| d.join(n))
            .filter(|p| p.extension().is_some_and(|x| x == "osu"))
            .collect();
        files.sort();
        for path in files {
            let file = path
                .file_name()
                .map_or(String::new(), |f| f.to_string_lossy().into_owned());
            if known.contains(&(folder.clone(), file.to_lowercase())) {
                continue;
            }
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            let bm = osm_beatmap::parse_headers(&osm_beatmap::decode(&bytes));
            let m = |k: &str| bm.metadata.get(k).cloned().unwrap_or_default();
            let audio = bm
                .general
                .get("AudioFilename")
                .is_some_and(|a| osm_assets::find_ci_name(&d, a.trim()).is_some());
            let at = binary_search_spot(&v, &file);
            v.insert(
                at,
                SongEntry {
                    sort_title: sort_title(&m("Artist"), &m("Title"), &file),
                    audio,
                    path,
                },
            );
        }
    }
    v
}

/// .NET `List.BinarySearch` insertion point (`~result`) by file name with the culture string compare; an equal name inserts at its match.
fn binary_search_spot(v: &[SongEntry], file: &str) -> usize {
    let name = |e: &SongEntry| {
        e.path
            .file_name()
            .map_or(String::new(), |f| f.to_string_lossy().into_owned())
    };
    let (mut lo, mut hi) = (0i64, v.len() as i64 - 1);
    while lo <= hi {
        let i = lo + ((hi - lo) >> 1);
        match crate::select::cmp_text(&name(&v[i as usize]), file) {
            std::cmp::Ordering::Equal => return i as usize,
            std::cmp::Ordering::Less => lo = i + 1,
            std::cmp::Ordering::Greater => hi = i - 1,
        }
    }
    lo as usize
}

pub fn load_track(path: &Path) -> Option<Track> {
    let bm = osm_beatmap::parse(&osm_beatmap::decode(&std::fs::read(path).ok()?));
    let music = osm_audio::Music::open(&path.parent()?.join(bm.general.get("AudioFilename")?))?;
    let mut t = Track {
        path: PathBuf::new(),
        bm: Beatmap::default(),
        music,
        preview_ms: 0.0,
        offset: 0.0,
    };
    t.set_map(path, bm);
    Some(t)
}

impl Track {
    /// Points the playing track at another difficulty using the same audio file (stable's `AudioTrack.Beatmap = beatmap`):
    /// its timing points, preview point and offset follow that map.
    pub fn set_map(&mut self, path: &Path, bm: Beatmap) {
        self.preview_ms = bm
            .general
            .get("PreviewTime")
            .and_then(|v| v.trim().parse::<f64>().ok())
            .filter(|&p| p > 0.0)
            .unwrap_or(self.music.len_ms() * 0.4);
        self.offset = if bm.format_version < 5 { 24.0 } else { 0.0 };
        (self.path, self.bm) = (path.to_path_buf(), bm);
    }
}

/// "nekodex - circles!", the intro track stable plays first: the `bgm_welcome_circles` resource is an osz2 package
/// with `circles.ogg` + its .osu (first timing point at 2558.8 ms = the intro length). `path` is not a real file.
/// Where a song's drop is, for an intro that lands on it: its kiai start nearest the preview point (the preview point itself without one).
pub fn intro_drop_ms(points: &[osm_beatmap::TimingPoint], preview_ms: f64) -> f64 {
    let kiai = |p: &osm_beatmap::TimingPoint| p.effects & 1 != 0;
    let starts = points
        .iter()
        .enumerate()
        .filter(|&(i, p)| kiai(p) && !(i > 0 && kiai(&points[i - 1])))
        .map(|(_, p)| p.time);
    starts
        .min_by(|a, b| (a - preview_ms).abs().total_cmp(&(b - preview_ms).abs()))
        .unwrap_or(preview_ms)
}

pub fn intro_track(res: &[&Resources]) -> Option<Track> {
    track_from(osm_assets::osz2::read(
        res.iter().find_map(|r| r.bytes("bgm_welcome_circles"))?,
    )?)
}

/// One of osu!(lazer)'s intro tracks (Triangles: the menu appears on its first beat at 3011 ms; Welcome: started as the menu
/// appears), from its unpacked package in `dir` (osmium's "Intro sequence" option). Triangles' audio and .osu can be an add-on's
/// (`triangles-track`, `triangles-map`).
pub fn lazer_track(dir: &Path) -> Option<Track> {
    let files: Vec<(String, Vec<u8>)> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter_map(|e| {
            Some((
                e.file_name().into_string().ok()?,
                std::fs::read(e.path()).ok()?,
            ))
        })
        .collect();
    let replaced = |name: &str| osm_assets::overridden(name).filter(|_| dir.ends_with("triangles"));
    let mut t = track_from(files)?;
    if let Some(s) = replaced("triangles-track").and_then(osm_audio::decode) {
        t.music = music_of(&s)
    }
    if let Some(osu) = replaced("triangles-map") {
        t.bm = osm_beatmap::parse(&osm_beatmap::decode(osu))
    }
    Some(t)
}

fn music_of(s: &osm_audio::Sample) -> Arc<osm_audio::Music> {
    Arc::new(osm_audio::Music::from_pcm(
        s.l.iter().zip(&s.r).flat_map(|(l, r)| [*l, *r]).collect(),
    ))
}

/// A built-in intro track from its package's files (a .osu and its audio). `path` is the .osu's name, not a real file.
fn track_from(files: Vec<(String, Vec<u8>)>) -> Option<Track> {
    let file = |ext: &str| files.iter().find(|(n, _)| n.ends_with(ext));
    let (name, osu) = file(".osu")?;
    let bm = osm_beatmap::parse(&osm_beatmap::decode(osu));
    let s = osm_audio::decode_compressed(
        &file(
            bm.general
                .get("AudioFilename")
                .map_or(".ogg", |f| f.as_str()),
        )?
        .1,
    )?;
    let music = music_of(&s);
    let preview_ms = bm
        .general
        .get("PreviewTime")
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(0.0);
    let offset = if bm.format_version < 5 { 24.0 } else { 0.0 };
    Some(Track {
        path: PathBuf::from(name),
        bm,
        music,
        preview_ms,
        offset,
    })
}

/// Everything the menu reads from the audio side each frame.
/// `level`: the music level 0..1 (/ 100, the screen-fade volume, not the volume setting)
pub struct Audio<'a> {
    pub track: Option<&'a Track>,
    pub song_ms: f64,
    pub playing: bool,
    pub level: f32,
}

pub struct MenuSprites {
    logo: Sp,
    /// osmium's own: the logo taken apart, for what moves inside it
    face: crate::extras::cookie::FaceCell,
    shock: Sp,
    flash: Option<Sp>,
    star: Option<Sp>,
    copyright: Option<Sp>,
    welcome: Option<Sp>,
    vis: Option<Sp>,
    buttons: Vec<(&'static str, Tier, f32, Sp, Sp)>,
    bg: Arc<Image>,
    /// the skin's `menu-background.jpg` (no per-track cycling)
    pub skin_bg: Option<Arc<Image>>,
    user: UserPanel,
    /// Aller, Aller Light (tips)
    fonts: [Option<fontdue::Font>; 2],
    awesome: Option<fontdue::Font>,
    np: Option<Sp>,
    /// the osu!direct tab: `menu-osudirect` and its `-over` (built-in only)
    direct: Option<(Sp, Sp)>,
    /// snow flakes: the skin's `menu-snow`, else the built-in `mode-*-small` icons (osu!, taiko, catch, mania)
    snow: Option<Sp>,
    mode_small: [Option<Sp>; 4],
    /// osmium's own: an add-on's replaced logo's edge (`logo_outline`), which the visualiser's bars start from (None: stable's circle)
    outline: Option<Vec<f32>>,
    /// osmium's own: an add-on's `menu-copyright-hover` (stable has none). With it, nothing is tinted on hover: `menu-copyright` fades
    /// into it instead, as the tint would have (`credit_blend`)
    copyright_hover: Option<Sp>,
    /// the permission icons, bottom right: `menu-bat` and the supporter heart `menu-subscriber` (built-in only)
    perm_icons: [Option<Sp>; 2],
    /// the blends between `copyright` and `copyright_hover` made so far, by step (`CREDIT_STEPS`)
    credit_blends: std::sync::Mutex<Vec<Option<Arc<Image>>>>,
}

/// stable's cookie's edge (its first pixel of alpha >= 128 from the outside) from its centre, as a share of its width, the same in
/// every direction: its bars start at the circle that matches it
const COOKIE_EDGE: f32 = 0.471;

/// Steps a credit fade (`MenuSprites::credit_blend`) is made of.
const CREDIT_STEPS: usize = 32;

/// `a` faded `k` (0..1) of the way into `b` (the same size) per pixel, in premultiplied colour so transparent pixels don't bleed.
fn blend_images(a: &Image, b: &Image, k: f32) -> Image {
    let mut rgba = vec![0u8; a.rgba.len()];
    for ((o, p), q) in rgba
        .chunks_exact_mut(4)
        .zip(a.rgba.chunks_exact(4))
        .zip(b.rgba.chunks_exact(4))
    {
        let (pa, qa) = (p[3] as f32 / 255.0, q[3] as f32 / 255.0);
        let alpha = pa + (qa - pa) * k;
        if alpha <= 0.0 {
            continue;
        }
        for i in 0..3 {
            o[i] = ((p[i] as f32 * pa + (q[i] as f32 * qa - p[i] as f32 * pa) * k) / alpha)
                .round()
                .clamp(0.0, 255.0) as u8
        }
        o[3] = (alpha * 255.0).round() as u8;
    }
    Image {
        w: a.w,
        h: a.h,
        rgba,
    }
}

impl MenuSprites {
    /// The credit `k` (0..1) of the way from `plain` to `hover`, rounded to a `CREDIT_STEPS` step; each step is made once. Images
    /// of different sizes don't blend: whichever is nearer.
    fn credit_blend(&self, plain: &Arc<Image>, hover: &Arc<Image>, k: f32) -> Arc<Image> {
        if (plain.w, plain.h) != (hover.w, hover.h) {
            return if k < 0.5 {
                plain.clone()
            } else {
                hover.clone()
            };
        }
        let step = (k.clamp(0.0, 1.0) * CREDIT_STEPS as f32).round() as usize;
        if step == 0 {
            return plain.clone();
        }
        if step == CREDIT_STEPS {
            return hover.clone();
        }
        let mut cache = self.credit_blends.lock().unwrap();
        if cache.is_empty() {
            cache.resize(CREDIT_STEPS, None)
        }
        cache[step]
            .get_or_insert_with(|| {
                Arc::new(blend_images(
                    plain,
                    hover,
                    step as f32 / CREDIT_STEPS as f32,
                ))
            })
            .clone()
    }

    /// `bg_index` 1..=7: the `menu-background-N` JPEG used behind everything.
    pub fn load(skin: &SkinLookup, res: &[&Resources], bg_index: u32) -> Option<Self> {
        let get = |n: &str| {
            skin.find(n).map(|f| Sp {
                img: Arc::new(f.img),
                scale: f.scale,
            })
        };
        let builtin = |n: &str| {
            skin.find_in(n, osm_assets::Source::Builtin).map(|f| Sp {
                img: Arc::new(f.img),
                scale: f.scale,
            })
        };
        let btn = |n: &'static str, t: Tier, y: f32| {
            Some((
                n,
                t,
                y,
                get(&format!("menu-button-{n}"))?,
                get(&format!("menu-button-{n}-over"))?,
            ))
        };
        // a non-Default skin's `menu-background.jpg` (skin folder only) comes first (supporters only in stable: `extras::supporter_skin`)
        let custom = skin
            .skin_dir
            .clone()
            .filter(|_| crate::extras::supporter_skin())
            .and_then(|d| {
                SkinLookup {
                    beatmap_dir: None,
                    skin_dir: Some(d),
                    builtin: &[],
                    hires: skin.hires,
                }
                .find("menu-background.jpg")
            });
        let skin_bg = custom.map(|f| Arc::new(f.img));
        let bg = skin_bg
            .clone()
            .or_else(|| Self::builtin_bg(res, bg_index).map(Arc::new))?;
        let logo = builtin("menu-osu")?;
        let replaced = ["menu-osu", "menu-osu@2x"]
            .into_iter()
            .any(osm_assets::has_override);
        let outline = (crate::extras::enabled() && replaced).then(|| logo_outline(&logo.img));
        Some(Self {
            // built-in only (source flag 1): skins never replace the cookie, its shockwave and flash, the fountain stars, the copyright, the visualiser.
            // The intro's welcome text is the skin's for supporters (source 7, the beatmap folder masked out in the menu), else built-in
            logo,
            face: Default::default(),
            outline,
            shock: builtin("menu-osmium-shockwave").or_else(|| builtin("menu-osu-shockwave"))?,
            flash: builtin("menu-flash"),
            star: builtin("star2"),
            copyright: builtin("menu-copyright"),
            perm_icons: [builtin("menu-bat"), builtin("menu-subscriber")],
            copyright_hover: builtin("menu-copyright-hover").filter(|_| crate::extras::enabled()),
            credit_blends: Default::default(),
            welcome: if crate::extras::supporter_skin() {
                get("welcome_text")
            } else {
                builtin("welcome_text")
            },
            vis: builtin("menu-vis"),
            buttons: [
                btn("play", Tier::Main, -125.0),
                btn("edit", Tier::Main, -60.0),
                btn("options", Tier::Main, 5.0),
                btn("exit", Tier::Main, 70.0),
                btn("freeplay", Tier::Play, -92.5),
                btn("multiplayer", Tier::Play, -27.5),
                btn("back", Tier::Play, 37.5),
            ]
            .into_iter()
            .collect::<Option<Vec<_>>>()
            // offline: no multiplayer; solo and back close up around the same centre
            .map(|b| {
                if !crate::bancho::offline() {
                    b
                } else {
                    b.into_iter()
                        .filter(|b| b.0 != "multiplayer")
                        .map(|(n, t, y, a, o)| {
                            (
                                n,
                                t,
                                match n {
                                    "freeplay" => -60.0,
                                    "back" => 5.0,
                                    _ => y,
                                },
                                a,
                                o,
                            )
                        })
                        .collect()
                }
            })?,
            bg,
            skin_bg,
            // stable passes (0, 0), but there the 54-high `user-bg` box (at -4, -4) pokes out of the top bar; +4 y fills the bar exactly, +4 x pads the left (the texture has ~3 units of transparent margin)
            user: UserPanel::new(skin, res, (4.0, 4.0)),
            awesome: res
                .iter()
                .find_map(|r| r.bytes("FontAwesome"))
                .and_then(|b| fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok()),
            np: get("menu-np"),
            // hidden without a mirror or bancho server to search
            direct: (|| Some((builtin("menu-osudirect")?, builtin("menu-osudirect-over")?)))()
                .filter(|_| crate::direct::available() || crate::direct::shown()),
            snow: skin
                .find_in("menu-snow", osm_assets::Source::Skin)
                .map(|f| Sp {
                    img: Arc::new(f.img),
                    scale: f.scale,
                }),
            mode_small: [
                "mode-osu-small",
                "mode-taiko-small",
                "mode-fruits-small",
                "mode-mania-small",
            ]
            .map(builtin),
            fonts: ["Aller", "Aller_Lt"].map(|n| {
                res.iter().find_map(|r| r.bytes(n)).and_then(|b| {
                    fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok()
                })
            }),
        })
    }

    /// built-in `menu-background-N`, else `menu-background`
    pub fn builtin_bg(res: &[&Resources], bg_index: u32) -> Option<Image> {
        res.iter().find_map(|r| {
            r.image_any(&format!("menu-background-{bg_index}"))
                .or_else(|| r.image_any("menu-background"))
        })
    }
}

/// The user panel (stable's `User.DrawAt` in its compact layout, called by the menu at (0, 0)): `user-bg` at (-4, -4) coloured
/// (1, 1, 1) α 200, the name 14 pt at (48, -2), the info 10 pt at (48, 12) in a 150 × 33 box, the rank 36 pt TopRight at (204, 7),
/// the play mode's small icon at (176, 0) α 70 (with a ranked score), the avatar centred at (23, 23) fit to 74 texels, `levelbar-bg`
/// α 0.4 and `levelbar` (252, 184, 6) α 0.7 (additive, cut to 198 · the level's fraction) with origin (-120, -62). A guest is "Guest" /
/// "Click to sign in!" with no avatar or rank; `user-border` is not drawn in this layout. Hover: bg colour +40 per channel over 200 ms
/// and "click-short"; click: "click-short-confirm" (the caller opens the sign-in or the profile). Asking for stats flashes the
/// background crimson over 3000 ms.
pub struct UserPanel {
    bg: Option<Sp>,
    levelbar_bg: Option<Sp>,
    levelbar: Option<Sp>,
    modes: [Option<Sp>; 4],
    /// Aller (name, info), Aller Light (rank)
    font: Option<fontdue::Font>,
    light: Option<fontdue::Font>,
    /// panel position (virtual): menu (4, 4), song select (x, 429)
    pub(crate) pos: (f32, f32),
    /// rendered texts for a window height and user generation: (h, gen, name, info, rank)
    text: std::cell::RefCell<Option<PanelText>>,
    /// (hovered, since)
    hover: (bool, f64),
}

struct PanelText {
    h: usize,
    gen: u64,
    /// the offline player name drawn
    offline: String,
    name: Option<Arc<Image>>,
    info: Option<Arc<Image>>,
    rank: Option<Arc<Image>>,
    /// per stats change: its rank, ranked score and accuracy texts and the width (virtual) of the info text then
    changes: Vec<ChangeText>,
}

struct ChangeText {
    rank: Option<Arc<Image>>,
    score: Option<Arc<Image>>,
    acc: Option<(Arc<Image>, bool)>,
    info_w: f32,
}

impl UserPanel {
    pub(crate) fn new(skin: &SkinLookup, res: &[&Resources], pos: (f32, f32)) -> Self {
        // always the built-in textures, whatever the skin
        let get = |n: &str| {
            skin.find_flags(n, 1).map(|f| Sp {
                img: Arc::new(f.img),
                scale: f.scale,
            })
        };
        let font = |n: &str| {
            res.iter()
                .find_map(|r| r.bytes(n))
                .and_then(|b| fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok())
        };
        UserPanel {
            bg: get("user-bg"),
            levelbar_bg: get("levelbar-bg"),
            levelbar: get("levelbar"),
            pos,
            modes: [
                "mode-osu-small",
                "mode-taiko-small",
                "mode-fruits-small",
                "mode-mania-small",
            ]
            .map(|n| {
                res.iter().find_map(|r| r.image_any(n)).map(|i| Sp {
                    img: Arc::new(i),
                    scale: 1,
                })
            }),
            font: font("Aller"),
            light: font("Aller_Lt"),
            text: Default::default(),
            hover: (false, f64::MIN),
        }
    }

    /// `user-bg` box in virtual units
    pub(crate) fn bounds(&self) -> Option<(f32, f32, f32, f32)> {
        let b = self.bg.as_ref()?;
        Some((
            self.pos.0 - 4.0,
            self.pos.1 - 4.0,
            b.img.w as f32 / b.scale as f32 * 0.625,
            b.img.h as f32 / b.scale as f32 * 0.625,
        ))
    }

    /// Hover + click for the mouse at virtual (x, y).
    pub(crate) fn update(
        &mut self,
        now: f64,
        (x, y): (f32, f32),
        pressed: bool,
        sounds: &mut Vec<&'static str>,
    ) -> bool {
        let inside = self
            .bounds()
            .is_some_and(|(bx, by, bw, bh)| x >= bx && x < bx + bw && y >= by && y < by + bh);
        if inside != self.hover.0 {
            if inside {
                sounds.push("click-short")
            }
            self.hover = (inside, now);
        }
        if inside && pressed {
            sounds.push("click-short-confirm")
        }
        inside
    }

    pub(crate) fn draw(&self, cv: &mut Canvas, now: f64, ratio: f32) {
        let me = crate::bancho::ME.read().unwrap().clone();
        let (px, py) = self.pos;
        let put = |cv: &mut Canvas,
                   sp: &Sp,
                   x: f32,
                   y: f32,
                   tint: [f32; 3],
                   a: f32,
                   additive: bool,
                   cut: f32| {
            let (x, y) = (x + px, y + py);
            let k = 0.625 * ratio / sp.scale as f32;
            let (w, h) = (sp.img.w as f32 * k * cut, sp.img.h as f32 * k);
            cv.cmds.push(Cmd::Sprite {
                img: sp.img.clone(),
                cx: x * ratio + w / 2.0,
                cy: y * ratio + h / 2.0,
                w,
                h,
                ang: 0.0,
                uv: [0.0, 0.0, cut, 1.0],
                tint,
                alpha: a,
                additive,
            });
        };
        if let Some(b) = &self.bg {
            let p = ((now - self.hover.1) / 200.0).clamp(0.0, 1.0) as f32;
            let c = if self.hover.0 {
                1.0 + 40.0 * p
            } else {
                41.0 - 40.0 * p
            };
            let mut tint = [c / 255.0; 3];
            // FlashColour(Crimson, 3000): from crimson back to the colour
            let f = me.as_ref().and_then(|m| m.flash).map_or(1.0, |t| {
                (t.elapsed().as_secs_f64() * 1000.0 / 3000.0).clamp(0.0, 1.0) as f32
            });
            if f < 1.0 {
                tint = [0, 1, 2].map(|i| [220.0, 20.0, 60.0][i] / 255.0 * (1.0 - f) + tint[i] * f)
            }
            // additive: invisible at rest, a grey box on hover (titlescreen.png shows no dark box; blend mode not found in the code)
            // (the flash colour is opaque: its alpha goes back to 200 with it)
            put(
                cv,
                b,
                -4.0,
                -4.0,
                tint,
                (255.0 - 55.0 * f) / 255.0,
                true,
                1.0,
            );
        }
        let stats = me.as_ref().and_then(|m| m.stats.clone());
        // the avatar, fit to 74 texels
        if let Some(av) = me.as_ref().and_then(|m| m.avatar.clone()) {
            let k = 74.0 / av.w.max(av.h).max(1) as f32 * 0.625;
            let (w, h) = (av.w as f32 * k * ratio, av.h as f32 * k * ratio);
            cv.cmds.push(Cmd::Sprite {
                img: av,
                cx: (px + 23.0) * ratio,
                cy: (py + 23.0) * ratio,
                w,
                h,
                ang: 0.0,
                uv: [0.0, 0.0, 1.0, 1.0],
                tint: [1.0; 3],
                alpha: 1.0,
                additive: false,
            });
        }
        if let Some(s) = stats
            .as_ref()
            .filter(|s| s.ranked_score > 0 || s.status.action == crate::bancho::action::PLAYING)
        {
            if let Some(m) = &self.modes[s.status.mode.min(3) as usize] {
                put(cv, m, 176.0, 0.0, [1.0; 3], 70.0 / 255.0, false, 1.0)
            }
        }
        // origin (-120, -62) texture px: the top-left sits at +(120, 62) · 0.625
        if let Some(l) = &self.levelbar_bg {
            put(
                cv,
                l,
                120.0 * 0.625,
                62.0 * 0.625,
                [1.0; 3],
                0.4,
                false,
                1.0,
            )
        }
        if let (Some(l), Some(s)) = (&self.levelbar, &stats) {
            let lv = crate::bancho::level(s.total_score);
            let cut = (198.0 * lv.fract()).floor() / l.img.w as f32 * l.scale as f32;
            if cut > 0.0 {
                put(
                    cv,
                    l,
                    120.0 * 0.625,
                    62.0 * 0.625,
                    [252.0 / 255.0, 184.0 / 255.0, 6.0 / 255.0],
                    0.7,
                    true,
                    cut.min(1.0),
                )
            }
        }
        let Some(font) = &self.font else { return };
        let h = cv.h;
        let gen = me.as_ref().map_or(0, |m| m.gen);
        let offline = crate::bancho::OFFLINE_NAME.read().unwrap().clone();
        let mut cache = self.text.borrow_mut();
        if cache
            .as_ref()
            .is_none_or(|c| c.h != h || c.gen != gen || c.offline != offline)
        {
            // pText: pt = size · h / 768, px = pt · 4/3; the default face is Aller Light, plain Aller below 20 pt (so the name and
            // the info lines switch to the light face on tall windows). Name and info are white, so they get the shadow; the
            // rank and a rank change are created without it.
            let px_of = |size: f32| size * h as f32 / 768.0 * 4.0 / 3.0;
            let face = |size: f32| {
                if size * h as f32 / 768.0 >= 20.0 {
                    self.light.as_ref().unwrap_or(font)
                } else {
                    font
                }
            };
            let img = |s: &str, size: f32| {
                crate::select::gdi_text(face(size), s, px_of(size), true).map(Arc::new)
            };
            let (name, info) = match &me {
                // offline: the name plays are saved under, once one is given
                None if !offline.is_empty() => {
                    (offline.clone(), "Click to change your name!".to_string())
                }
                None => ("Guest".to_string(), "Click to sign in!".to_string()),
                Some(m) => (
                    m.name.clone(),
                    m.info.clone().unwrap_or_else(|| {
                        m.stats.as_ref().map_or(String::new(), |s| {
                            crate::bancho::info_text(s, "Never played")
                        })
                    }),
                ),
            };
            // "#rank" once stats arrived, the rank from them or the presence, whichever came last; none for rank 0
            let rank = me
                .as_ref()
                .filter(|m| m.stats.is_some() && m.rank != 0)
                .and_then(|m| {
                    crate::select::text_image(face(36.0), &format!("#{}", m.rank), px_of(36.0))
                        .map(Arc::new)
                });
            let lines = crate::select::wrap_lines(
                face(10.0),
                &info,
                px_of(10.0),
                Some(150.0 * h as f32 / 480.0),
            )
            .join("\n");
            let info = crate::select::gdi_text(face(10.0), &lines, px_of(10.0), true).map(Arc::new);
            let wrap = |t: &str| {
                crate::select::wrap_lines(
                    face(10.0),
                    t,
                    px_of(10.0),
                    Some(150.0 * h as f32 / 480.0),
                )
                .join("\n")
            };
            let changes = me.as_ref().map_or(vec![], |m| {
                m.changes
                    .iter()
                    .map(|c| ChangeText {
                        rank: c.rank.as_ref().and_then(|t| {
                            crate::select::text_image(face(30.0), t, px_of(30.0)).map(Arc::new)
                        }),
                        score: c.score.as_ref().and_then(|t| img(t, 10.0)),
                        acc: c
                            .acc
                            .as_ref()
                            .and_then(|(t, up)| img(&format!("\n{t}%"), 10.0).map(|i| (i, *up))),
                        info_w: crate::select::gdi_text(
                            face(10.0),
                            &wrap(&c.info_before),
                            px_of(10.0),
                            true,
                        )
                        .map_or(0.0, |i| i.w as f32 * 480.0 / h as f32),
                    })
                    .collect()
            });
            *cache = Some(PanelText {
                h,
                gen,
                offline,
                name: img(&name, 14.0),
                info,
                rank,
                changes,
            });
        }
        let t = cache.as_ref().unwrap();
        let text =
            |cv: &mut Canvas, img: &Arc<Image>, x: f32, y: f32, ax: f32, tint: [f32; 3], a: f32| {
                let (iw, ih) = (img.w as f32, img.h as f32);
                cv.cmds.push(Cmd::Sprite {
                    img: img.clone(),
                    cx: ((px + x) * ratio - iw * ax).round() + iw / 2.0,
                    cy: ((py + y) * ratio).round() + ih / 2.0,
                    w: iw,
                    h: ih,
                    ang: 0.0,
                    uv: [0.0, 0.0, 1.0, 1.0],
                    tint,
                    alpha: a,
                    additive: false,
                });
            };
        if let (Some(r), Some(m)) = (&t.rank, &me) {
            let (c, a) = crate::bancho::rank_colour(m.rank);
            text(
                cv,
                r,
                204.0,
                7.0,
                1.0,
                c.map(|v| v as f32 / 255.0),
                a as f32 / 255.0,
            );
        }
        if let Some(n) = &t.name {
            text(cv, n, 48.0, -2.0, 0.0, [1.0; 3], 1.0)
        }
        if let Some(i) = &t.info {
            text(cv, i, 48.0, 12.0, 0.0, [1.0; 3], 1.0)
        }
        // a rank change: 30 pt white TopRight at the rank, rising 19 over 1000 ms (Out) while fading out over 4000 ms (overlay layer)
        // shortcut: stable leaves it on the overlay where it spawned; here it follows whichever screen's panel is drawn
        // ranked score (YellowGreen) and accuracy (YellowGreen up, OrangeRed down, a line lower) changes: 10 pt from the middle of the
        // info text then to 2 past its end over 1000 ms (Out), fading out over 6000 ms
        for (c, at) in t.changes.iter().zip(
            me.as_ref()
                .map_or(&[][..], |m| &m.changes[..])
                .iter()
                .map(|c| c.at),
        ) {
            let ms = at.elapsed().as_secs_f64() * 1000.0;
            let p = (ms / 1000.0).min(1.0) as f32;
            let out = p * (2.0 - p);
            if ms < 6000.0 {
                let x = 48.0 + c.info_w / 2.0 + (c.info_w / 2.0 + 2.0) * out;
                let a = 1.0 - ms as f32 / 6000.0;
                if let Some(i) = &c.score {
                    text(
                        cv,
                        i,
                        x,
                        12.0,
                        0.0,
                        [154.0 / 255.0, 205.0 / 255.0, 50.0 / 255.0],
                        a,
                    )
                }
                if let Some((i, up)) = &c.acc {
                    text(
                        cv,
                        i,
                        x,
                        12.0,
                        0.0,
                        if *up {
                            [154.0 / 255.0, 205.0 / 255.0, 50.0 / 255.0]
                        } else {
                            [1.0, 69.0 / 255.0, 0.0]
                        },
                        a,
                    )
                }
            }
            if let Some(r) = c.rank.as_ref().filter(|_| ms < 4000.0) {
                text(
                    cv,
                    r,
                    204.0,
                    7.0 - 19.0 * out,
                    1.0,
                    [1.0; 3],
                    1.0 - ms as f32 / 4000.0,
                )
            }
        }
    }
}

/// Fade from `a0` to 1 (visible) or 0 (hidden) over `fade`, slide from `dx0` to `dx1` over `slide`; like pSprite's FadeIn/FadeOut
/// and MoveTo, both start from wherever the button was when the change happened. The fade starts `lead` ms (one frame) early.
#[derive(Clone, Copy, Default)]
struct Btn {
    vis: bool,
    since: f64,
    fade: f64,
    lead: f64,
    slide: f64,
    a0: f32,
    dx0: f32,
    dx1: f32,
    /// NXUI: no slide; it turns in from
    /// behind the logo instead (`turn`)
    elastic: bool,
}

/// Button hover: HoverEffect = move to +20 x over 580 ms (OutElastic), HoverLost = back over 400 ms (OutCubic);
/// both start from the current position (pSprite). The `-over` sprite copies those moves, FadeIn(30) on hover, FadeOut(500) on leave.
#[derive(Clone, Copy, Default)]
struct Hover {
    on: bool,
    since: f64,
    x0: f32,
    a0: f32,
    /// (x offset, over alpha) held after the collapse cleared the transforms
    frozen: Option<(f32, f32)>,
}

impl Hover {
    fn dx(&self, now: f64) -> f32 {
        if let Some(f) = self.frozen {
            return f.0;
        }
        let t = (now - self.since) as f32;
        if self.on {
            self.x0 + (20.0 - self.x0) * out_elastic(t / 580.0)
        }
        // (NXUI: smoother, OutQuint over 500 ms)
        else if crate::extras::nxui::on() {
            self.x0 * (1.0 - out_quint(t / 500.0))
        } else {
            self.x0 * (1.0 - out_cubic(t / 400.0))
        }
    }
    fn over_a(&self, now: f64) -> f32 {
        if let Some(f) = self.frozen {
            return f.1;
        }
        let t = (now - self.since) as f32;
        if self.on {
            self.a0 + (1.0 - self.a0) * (t / 30.0).clamp(0.0, 1.0)
        }
        // (NXUI: on the slide back's OutQuint, so the glow drops off as the button settles)
        else if crate::extras::nxui::on() {
            self.a0 * (1.0 - out_quint(t / 500.0))
        } else {
            self.a0 * (1.0 - (t / 500.0).clamp(0.0, 1.0))
        }
    }
    fn set(&mut self, on: bool, now: f64) {
        if on != self.on && self.frozen.is_none() {
            *self = Hover {
                on,
                since: now,
                x0: self.dx(now),
                a0: self.over_a(now),
                frozen: None,
            }
        }
    }
}

/// Easing 7 (OutCubic) and 25 (OutElastic, period 0.3), t in 0..1.
fn out_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0) - 1.0;
    t * t * t + 1.0
}
/// OutQuint (osmium's NXUI: the cookie's slide and the buttons' hover-lost)
fn out_quint(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(5)
}
fn out_elastic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t >= 1.0 {
        return 1.0;
    }
    2f32.powf(-10.0 * t) * ((t - 0.075) * std::f32::consts::TAU / 0.3).sin() + 1.0
}

/// Leave-menu collapse: every button but `keep` has its transforms cleared, so it holds the (alpha, x offset) it had at `t0`,
/// then moves 50 left over 100 ms from `t0` and fades out over 100 ms from one frame (`frame` ms) before `t0` (pSprite FadeOut).
struct Collapse {
    t0: f64,
    keep: Option<usize>,
    frame: f64,
    from: Vec<(f32, f32)>,
}

pub struct Menu {
    sp: MenuSprites,
    /// cfg MenuSnow, and the play mode (the flakes are its mode icon unless the skin has `menu-snow`); the snow itself
    pub snow_on: bool,
    pub play_mode: i32,
    snow: crate::snow::Snow,
    /// cfg MenuParallax: off, the logo / buttons and the background sit still (offset 0, background unzoomed)
    pub parallax_on: bool,
    /// "MyPcSucks": no ghost logo, fountain stars grow to 2.1 (not 2.8)
    pub my_pc_sucks: bool,
    pub tier: Tier,
    idle: bool,
    last_active: f64,
    logo_x: (f32, f32, f64, f64), // from, to, start ms, duration
    pop: f32,
    btn: Vec<Btn>,
    hover: Vec<Hover>,
    /// leave-menu collapse
    collapse: Option<Collapse>,
    /// click flashes: (button, start, x offset at the click)
    clicks: Vec<(usize, f64, f32)>,
    /// game cursor alpha: FadeIn(100) when shown, FadeOut(300) when hidden
    cursor_a: f32,
    /// update ms the cursor last went invisible (trail spawning stops), ∞ while visible
    cursor_gone: f64,
    /// last raw input (any mouse move, button, key), for hiding the cursor
    last_input: f64,
    /// music controls and now-playing banner; song position / length for the seek bar
    music: crate::music::MusicControls,
    progress: Option<f32>,
    /// ppy logo hover (`menu-copyright`): (hovered, since, tint at the change)
    ppy: (bool, f64, [f32; 3]),
    /// where a press on the ppy logo was (window px); it clicks on the release within 10 units of it
    ppy_press: Option<(f32, f32)>,
    /// menu tip: text, when the menu loaded, rendered lines for a window size
    tip: Option<(String, f64)>,
    tip_lines: std::cell::RefCell<Option<((usize, usize), Vec<Arc<Image>>)>>,
    /// the tip's FadeOut(200) when an online image loaded: (start, ms, alpha then)
    tip_out: Option<(f64, f64, f32)>,
    /// online menu images: the current one (last), the replaced ones fading out before it; the additive click flashes
    banners: Vec<Banner>,
    banner_current: bool,
    banner_flashes: Vec<Banner>,
    banner_click: Option<usize>,
    /// general information: format, "{0} seconds" (None = signed out), beatmap count, game start (menu ms); see `info_text`
    info: Option<(String, Option<String>, usize, f64)>,
    /// info text fade (shown, since, alpha at the change) and its rendered image for (text, window height)
    info_vis: (bool, f64, f32),
    info_img: std::cell::RefCell<Option<(String, usize, Option<Arc<Image>>)>>,
    /// alpha of the bars layer (bars, copyright, user panel) and the music controls, faded on inactivity
    ui_a: f32,
    /// osu!direct tab: fade-in start (the menu's start, or the intro cover lifting) and the `-over` sprite's hover (on, since, alpha then)
    direct_at: f64,
    direct_hov: (bool, f64, f32),
    /// the permission icons (bat, heart): the permission bits they were last set for (2, 4), and each one's (shown, since, alpha
    /// then); the one under the mouse
    perm_bits: i32,
    perms: [(bool, f64, f32); 2],
    perm_hover: Option<usize>,
    /// the count of permission messages the icons were last set at (None: not yet in this menu)
    perm_seen: Option<u64>,
    /// osu!direct offered last frame; while not: when it stopped and the tab's alphas then (FadeOut(100) on both)
    direct_on: bool,
    direct_off: Option<(f64, f32, f32)>,
    /// NXUI: osu!direct's panel is out over this screen and carries the tab on its edge, so it isn't drawn here
    pub nxui_no_tab: bool,
    /// background darkness (of the background manager), kept across `reenter` like stable's global background
    bg_dark: f32,
    /// fade-in start of the current background (FadeInFromZero 50) and the replaced ones fading out (image, start, alpha then; FadeOut 250)
    bg_in: f64,
    /// that fade's length: 50 ms, or the 100 ms FadeTo when the intro's cover lifts (backgrounds made during the intro start at alpha 0)
    bg_fade: f64,
    /// the sign-in panel is due 800 ms after the intro's cover lifts (stable opens it when signed out)
    login_due: Option<f64>,
    bg_out: Vec<(Arc<Image>, f64, f32)>,
    /// the background is a seasonal (online) one
    bg_online: bool,
    /// bar lengths (sprite vector scale x), the spectrum they read, its read offset (bins) and the ms into the current 10 ms column
    bars: Vec<f32>,
    data: Vec<f32>,
    /// the bars' radius and centre (field units from the screen centre): stable re-places the bars only when the radius changes
    bar_place: std::cell::Cell<(f32, f32, f32)>,
    fft_off: usize,
    off_acc: f64,
    v: f32,
    /// (music level, updated on 60 Hz ticks), its running average, and the 60 Hz tick phase (ms)
    lvl: f32,
    avg: f32,
    tick_acc: f64,
    beat: i64,
    /// stable's sync beat (no look-ahead; edge flashes and the ghost level latch on its changes)
    sync_beat: i64,
    /// (start, alpha, logo scale, logo x) at the beat
    shocks: Vec<(f64, f32, f32, f32)>,
    flashes: [(f64, f32, f64); 2],
    prev_mouse: (f32, f32),
    prev_buttons: i32,
    prev_t: f64,
    /// the last update's frame time (ms)
    frame_ms: f64,
    hover_logo: bool,
    inputs: Vec<Input>,
    exit_at: Option<f64>,
    /// cfg `ConfirmExit` (default off): the Exit button asks too; Esc / Q always ask
    pub confirm_exit: bool,
    /// signed in with a connection (stable's `BanchoClient.Connected`): Multiplayer opens the lobby, else it only says why not
    pub connected: bool,
    /// the Jump To window is open: it has the input (`taken`), but the music controls over it still take the mouse and show at full alpha
    pub music_over_dialog: bool,
    /// last played music level (0..1), for the kiai-less glow
    level_smooth: f32,
    /// `level_smooth` latched while the music plays (ghost logo alpha factor)
    ghost_level: f32,
    /// kiai time of the playing track (and not paused)
    kiai: bool,
    /// raw kiai flag of the timing point in effect last frame and the last star fountain
    kiai_prev: bool,
    fountain_at: f64,
    stars: Vec<Star>,
    /// intro start (wall ms), see `start_intro`
    intro: Option<f64>,
    /// osmium's own "Intro sequence" option on Triangles: lazer's intro over the cover instead of the welcome text (set before the intro)
    pub triangles: Option<crate::extras::intro_triangles::Triangles>,
    /// the same option on Welcome: lazer's Welcome intro
    pub welcome_intro: Option<crate::extras::intro_welcome::Welcome>,
    /// Triangles Reloaded: the logo all in white, for its flash as it lands
    white_logo: Option<Sp>,
    /// `hold_intro`: the intro waits for its transition
    intro_held: bool,
    /// the frame (ms) the welcome text's fade-in starts early by, and the cover lift: (the first update past 2438 ms, that frame's
    /// length), which its fade-outs start early by (pSprite fades begin one frame back)
    intro_lead: f64,
    lift: Option<(f64, f64)>,
    /// the game's start on this menu's clock (stable's `GameBase.Time` = `now - game_start`): the background parallax and the intro
    /// visualiser alpha run on it
    pub game_start: f64,
    welcomed: bool,
    /// the cursor warp at the cover lift is still due (`cursor_warp`)
    warp_due: bool,
    /// exit animation of the logo: rotation (rad), alpha
    rot: f32,
    logo_a: f32,
    /// osmium's own: what moves inside the logo
    floating: crate::extras::cookie::Floating,
    /// when the bars start fading from blue to grey (200 ms)
    vis_grey_at: f64,
}

/// An online menu image: BottomCentre at the screen's bottom centre.
fn draw_banner(cv: &mut Canvas, b: &Banner, now: f64, (w, h): (usize, usize), additive: bool) {
    let alpha = b.alpha(now);
    if alpha <= 0.0 {
        return;
    }
    let (bw, bh) = b.size(now, h as f32 / 480.0);
    cv.cmds.push(Cmd::Sprite {
        img: b.img.clone(),
        cx: w as f32 / 2.0,
        cy: h as f32 - bh / 2.0,
        w: bw,
        h: bh,
        ang: 0.0,
        uv: [0.0, 0.0, 1.0, 1.0],
        tint: [1.0; 3],
        alpha,
        additive,
    });
}

fn tw(from: f32, to: f32, t0: f64, dur: f64, now: f64) -> f32 {
    from + (to - from) * ease_out(((now - t0) / dur.max(1.0)) as f32)
}

/// In-place radix-2 FFT (a power-of-two length).
pub(crate) fn fft(x: &mut [(f32, f32)]) {
    let n = x.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1
        }
        j ^= bit;
        if i < j {
            x.swap(i, j)
        }
    }
    let mut len = 2;
    while len <= n {
        let ang = -2.0 * std::f32::consts::PI / len as f32;
        let (wr, wi) = (ang.cos(), ang.sin());
        for s in (0..n).step_by(len) {
            let (mut cr, mut ci) = (1.0f32, 0.0f32);
            for k in 0..len / 2 {
                let (a, b) = (x[s + k], x[s + k + len / 2]);
                let t = (b.0 * cr - b.1 * ci, b.0 * ci + b.1 * cr);
                x[s + k] = (a.0 + t.0, a.1 + t.1);
                x[s + k + len / 2] = (a.0 - t.0, a.1 - t.1);
                (cr, ci) = (cr * wr - ci * wi, cr * wi + ci * wr);
            }
        }
        len <<= 1;
    }
}

/// 1024 FFT magnitudes (0..~1) of the 2048 mono samples ending at `song_ms` (BASS `FFT2048`: Hann window).
pub fn spectrum(music: &osm_audio::Music, song_ms: f64) -> Vec<f32> {
    let mut pcm = vec![0f32; 4096];
    music.read((song_ms * 44.1) as i64 - 2048, &mut pcm);
    let mut x: Vec<(f32, f32)> = (0..2048usize)
        .map(|i| {
            let m = (pcm[i * 2] + pcm[i * 2 + 1]) * 0.5;
            (
                m * (0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / 2048.0).cos()),
                0.0,
            )
        })
        .collect();
    fft(&mut x);
    x[..1024]
        .iter()
        .map(|c| (c.0 * c.0 + c.1 * c.1).sqrt() / 512.0)
        .collect()
}

/// Peak |sample| of left / right over the 20 ms before `song_ms` (BASS `ChannelGetLevel`).
pub fn levels(music: &osm_audio::Music, song_ms: f64) -> (f32, f32) {
    let end = ((song_ms * 44.1) as i64).max(0);
    let mut pcm = vec![0f32; (end - (end - 882).max(0)) as usize * 2];
    music.read((end - 882).max(0), &mut pcm);
    pcm.as_chunks::<2>()
        .0
        .iter()
        .fold((0f32, 0f32), |(l, r), s| {
            (l.max(s[0].abs()), r.max(s[1].abs()))
        })
}

/// (phase 0..1 within the beat, beat index, beat length ms) from the map's uninherited timing points.
/// Kiai at `song_ms`: effect bit 1 of the timing point in effect.
/// One `star2` of the kiai fountain, in field units of the back layer: Scale 1 → `s1`, Fade 1 → 0 and
/// Rotation `r0` → `r1` over `t0..t1` (all OutQuad), moved by the physics list while its transforms run:
/// vy += 8·(1 + 80/100) per 60 fps frame, position += v·dt/1000, x velocity flips at the screen sides.
struct Star {
    t0: f64,
    t1: f64,
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    s1: f32,
    r0: f32,
    r1: f32,
}

pub fn kiai(bm: &Beatmap, song_ms: f64) -> bool {
    // (loaded in time order; an Aspire map can have tens of thousands)
    bm.timing_points
        .partition_point(|p| p.time <= song_ms)
        .checked_sub(1)
        .is_some_and(|i| bm.timing_points[i].effects & 1 != 0)
}

/// stable's active points at audio time `time` (looked up 5 ms ahead): the timing point's index among all points (the first point
/// when none has started yet) and the latest point of any kind (kiai), the first one before any.
pub(crate) fn active_points(bm: &Beatmap, time: f64) -> Option<(usize, usize)> {
    let tps = &bm.timing_points;
    if tps.is_empty() {
        return None;
    }
    let at = time + 5.0;
    Some((
        tps.iter()
            .rposition(|p| p.uninherited && p.time <= at)
            .unwrap_or(0),
        tps.iter().rposition(|p| p.time <= at).unwrap_or(0),
    ))
}

/// stable's audio clock for a beatmap's music: `time` = the rounded song position minus the clock offset (`Track::offset`), the active
/// timing point's offset and beat length (looked up 5 ms ahead; the first point before any), and the sync beat (`AudioEngine.SyncBeat`:
/// whole beats since that point, one less before it; no frame look-ahead). None without a positive beat length (no beat sync).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Clock {
    pub time: f64,
    pub offset: f64,
    pub beat_len: f64,
    pub sync_beat: i64,
}

pub fn audio_clock(bm: &Beatmap, clock_offset: f64, song_ms: f64) -> Option<Clock> {
    let time = song_ms.round() - clock_offset;
    let tp = &bm.timing_points[active_points(bm, time)?.0];
    let bl = tp.beat_length;
    (bl > 0.0).then(|| Clock {
        time,
        offset: tp.time,
        beat_len: bl,
        sync_beat: ((time - tp.time) / bl).trunc() as i64 - (time < tp.time) as i64,
    })
}

impl Menu {
    /// Another skin's sprites (Options > Skin), keeping the menu's state.
    pub fn reskin(&mut self, mut sp: MenuSprites) {
        if self.bg_online {
            sp.bg = self.sp.bg.clone()
        }
        self.music.np_sprite = sp.np.clone();
        self.sp = sp
    }

    /// Swap the background: the new one fades in from 0 over 50 ms behind the old one, which
    /// fades out over 250 ms.
    pub fn set_bg(&mut self, img: Arc<Image>, online: bool, now: f64) {
        if Arc::ptr_eq(&img, &self.sp.bg) {
            return;
        }
        self.bg_online = online;
        let old = std::mem::replace(&mut self.sp.bg, img);
        let a = self.bg_alpha(now);
        self.bg_out.retain(|o| now - o.1 < 250.0);
        self.bg_out.push((old, now, a));
        // during the intro the new one waits at alpha 0 for the cover to lift
        (self.bg_in, self.bg_fade) = match self.intro.filter(|&i| now < i + self.reveal_ms()) {
            Some(i) => (i + self.reveal_ms(), self.lift_fade()),
            None => (now, 50.0),
        };
    }

    pub fn skin_bg(&self) -> Option<Arc<Image>> {
        self.sp.skin_bg.clone()
    }
    /// The background shown and its darkness (another screen keeps showing it, e.g. osu!direct).
    pub fn bg(&self) -> (Arc<Image>, f32) {
        (self.sp.bg.clone(), self.bg_dark)
    }

    /// The osu!direct tab: `menu-osudirect` CentreRight at the right edge's middle, FadeIn(200) once the menu shows while osu!direct is
    /// offered (stable: to supporters, fading in when that starts and out over 100 ms when it stops), its `-over` copy at 0.01 that fades
    /// from its alpha to 1 over 140 ms on hover (back on leave).
    fn direct_alpha(&self, now: f64) -> (f32, f32) {
        if let Some((t, a, o)) = self.direct_off {
            let k = (1.0 - (now - t) / 100.0).clamp(0.0, 1.0) as f32;
            return (a * k, o * k);
        }
        let (on, t, a0) = self.direct_hov;
        let over = if t == f64::MIN {
            0.01
        } else {
            a0 + (if on { 1.0 } else { 0.01 } - a0) * ((now - t) / 140.0).clamp(0.0, 1.0) as f32
        };
        // (come in with lazer's Welcome sequence: that sequence's fade alone, `intro_appear`)
        if self.welcome_intro.is_some() && self.intro == Some(self.direct_at) {
            return (1.0, over);
        }
        (
            ((now - self.direct_at) / 200.0).clamp(0.0, 1.0) as f32,
            over,
        )
    }

    /// the current background is a seasonal one that has not started fading in
    pub fn online_bg_pending(&self, now: f64) -> bool {
        self.bg_online && self.bg_alpha(now) <= 0.0
    }

    pub(crate) fn bg_alpha(&self, now: f64) -> f32 {
        ((now - self.bg_in) / self.bg_fade).clamp(0.0, 1.0) as f32
    }

    /// True once, 800 ms after the intro's cover lifted: time for stable's sign-in panel (when signed out and the options aren't open).
    pub fn take_login_due(&mut self, now: f64) -> bool {
        if self.login_due.is_some_and(|t| now >= t) {
            self.login_due = None;
            true
        } else {
            false
        }
    }

    /// The snow flake texture: the skin's `menu-snow`, else the play mode's small icon.
    fn flake(&self) -> Option<&Sp> {
        self.sp
            .snow
            .as_ref()
            .or(self.sp.mode_small[self.play_mode.clamp(0, 3) as usize].as_ref())
    }

    pub fn new(sp: MenuSprites, now: f64) -> Self {
        let btn = sp
            .buttons
            .iter()
            .map(|_| Btn {
                since: now,
                ..Btn::default()
            })
            .collect();
        let hover = vec![Hover::default(); sp.buttons.len()];
        let music =
            crate::music::MusicControls::new(sp.awesome.clone(), sp.fonts.clone(), sp.np.clone());
        Self {
            sp,
            nxui_no_tab: false,
            snow_on: false,
            parallax_on: true,
            play_mode: 0,
            snow: Default::default(),
            my_pc_sucks: false,
            tier: Tier::Main,
            idle: true,
            last_active: 0.0,
            logo_x: (0.0, 0.0, now, 1.0),
            pop: 0.0,
            btn,
            hover,
            collapse: None,
            clicks: vec![],
            cursor_a: 1.0,
            cursor_gone: f64::INFINITY,
            last_input: now,
            ui_a: 1.0,
            bg_dark: 0.0,
            bg_in: f64::MIN,
            bg_fade: 50.0,
            login_due: None,
            bg_out: vec![],
            bg_online: false,
            tip: None,
            tip_lines: Default::default(),
            tip_out: None,
            banners: vec![],
            banner_current: false,
            banner_flashes: vec![],
            banner_click: None,
            info: None,
            info_vis: (false, now, 0.0),
            info_img: Default::default(),
            progress: None,
            ppy: (false, f64::MIN, [255.0; 3]),
            ppy_press: None,
            music,
            bars: vec![0.0; BARS],
            bar_place: std::cell::Cell::new((f32::NAN, 0.0, 0.0)),
            data: vec![0.0; BARS],
            fft_off: 0,
            off_acc: 0.0,
            v: 0.0,
            lvl: 0.0,
            avg: 0.0,
            tick_acc: 0.0,
            beat: 0,
            sync_beat: 0,
            floating: Default::default(),
            white_logo: None,
            shocks: vec![],
            flashes: [(f64::MIN, 0.0, 300.0); 2],
            prev_mouse: (f32::NAN, 0.0),
            prev_buttons: 0,
            prev_t: now,
            frame_ms: 0.0,
            hover_logo: false,
            inputs: vec![],
            exit_at: None,
            confirm_exit: false,
            connected: false,
            music_over_dialog: false,
            level_smooth: 0.5,
            ghost_level: 0.0,
            kiai: false,
            kiai_prev: false,
            fountain_at: f64::MIN,
            stars: vec![],
            intro: None,
            triangles: None,
            welcome_intro: None,
            intro_held: false,
            intro_lead: 0.0,
            lift: None,
            game_start: 0.0,
            welcomed: false,
            warp_due: false,
            rot: 0.0,
            logo_a: 1.0,
            vis_grey_at: now,
            direct_at: now,
            direct_on: crate::direct::shown(),
            direct_off: (!crate::direct::shown()).then_some((f64::MIN, 0.0, 0.0)),
            direct_hov: (false, f64::MIN, 0.01),
            perm_bits: 0,
            perms: [(false, f64::MIN, 0.0); 2],
            perm_hover: None,
            perm_seen: None,
        }
    }

    /// Play the startup intro from `now`: black cover + `welcome_text`, the "welcome" voice at +100 ms,
    /// the menu appears at 2438 ms. Input is ignored until then.
    /// The intro is set up but its transition has not started (stable waits for 5 rendered frames): the black cover with an invisible
    /// welcome text, no cursor, no background, no sound; `start_intro` begins it.
    pub fn hold_intro(&mut self) {
        self.intro = Some(f64::INFINITY);
        self.intro_held = true;
        self.cursor_a = 0.0;
        self.bg_in = f64::INFINITY;
        self.direct_at = f64::INFINITY
    }

    /// When the intro's cover lifts (ms from its start): 120 ms before stable's intro length, or as lazer's Triangles logo goes.
    pub fn lift_ms(&self) -> f64 {
        self.lazer_lift().unwrap_or(COVER_OFF)
    }
    /// When the menu's interface (bars, osu!direct tab, permission icons) comes in, ms from the intro's start: as the cover lifts;
    /// with lazer's Welcome intro at once, fading in over its sequence (`intro_appear`).
    fn ui_ms(&self) -> f64 {
        if self.welcome_intro.is_some() {
            0.0
        } else {
            self.lift_ms()
        }
    }
    /// The alpha of what the menu draws over the intro's cover: 1, but during a lazer sequence 0 (Triangles) or rising to 1 over the
    /// Welcome sequence's 1800 ms.
    pub fn intro_appear(&self, now: f64) -> f32 {
        match (
            self.lazer_lift().map(|l| l.min(self.reveal_ms())),
            self.intro_t(now),
        ) {
            (Some(l), Some(t)) if t < l => {
                if self.welcome_intro.is_some() && !self.intro_held {
                    (t / 1800.0).clamp(0.0, 1.0) as f32
                } else {
                    0.0
                }
            }
            _ => 1.0,
        }
    }
    /// A permission icon's (alpha, scale): shown, Fade 0 -> 1 over 200 ms and Scale 0.25 -> 1 over 1200 ms (OutElastic) from its
    /// start (as it was until then); hidden, a 100 ms fade-out.
    fn perm_look(&self, i: usize, now: f64) -> (f32, f32) {
        let (on, t0, a0) = self.perms[i];
        if !on {
            return (
                a0 * (1.0 - ((now - t0) / 100.0).clamp(0.0, 1.0)) as f32,
                1.0,
            );
        }
        if now < t0 {
            return (a0, 1.0);
        }
        // (started during lazer's Welcome sequence: only that sequence's fade, `intro_appear`; the pop still plays)
        let own_fade = !(self.welcome_intro.is_some()
            && self
                .intro
                .is_some_and(|i| t0 < i + crate::extras::intro_welcome::LIFT_MS));
        if !own_fade {
            return (
                1.0,
                0.25 + 0.75 * crate::back::out_elastic(((now - t0) / 1200.0) as f32),
            );
        }
        (
            ((now - t0) / 200.0).clamp(0.0, 1.0) as f32,
            0.25 + 0.75 * crate::back::out_elastic(((now - t0) / 1200.0) as f32),
        )
    }
    /// The string key of the hovered permission icon's tooltip.
    pub fn perm_tooltip(&self) -> Option<&'static str> {
        self.perm_hover.map(|i| ["Menu_BAT", "Menu_Supporter"][i])
    }
    /// A permission icon's centre (window px) and its sprite: 20 (heart) / 50 (bat) units from the right edge, 30 from the bottom.
    fn perm_place(&self, i: usize, (w, h): (usize, usize)) -> Option<((f32, f32), &Sp)> {
        let ratio = h as f32 / 480.0;
        Some((
            (w as f32 - [50.0, 20.0][i] * ratio, h as f32 - 30.0 * ratio),
            self.sp.perm_icons[i].as_ref()?,
        ))
    }
    /// One of lazer's intros plays: when its sequence ends.
    fn lazer_lift(&self) -> Option<f64> {
        if let Some(t) = &self.triangles {
            Some(t.lift_ms())
        } else {
            self.welcome_intro
                .as_ref()
                .map(|_| crate::extras::intro_welcome::LIFT_MS)
        }
    }
    /// When the background starts to show (ms from the intro's start): as the cover lifts, or a bit before (`Triangles::reveal_ms`).
    fn reveal_ms(&self) -> f64 {
        self.triangles
            .as_ref()
            .map_or(self.lift_ms(), |t| t.reveal_ms())
    }
    fn reloaded(&self) -> bool {
        self.triangles
            .as_ref()
            .is_some_and(|t| t.reloaded.is_some())
    }
    fn intro_ms(&self) -> f64 {
        self.lift_ms() + 120.0
    }
    fn intro_end(&self) -> f64 {
        self.lazer_lift().map_or(INTRO_END, |l| l + 22.0 * TICK)
    }
    /// The background's fade-in as the cover lifts: 100 ms, at once with Triangles (lazer shows it as its flash starts).
    fn lift_fade(&self) -> f64 {
        if self.lazer_lift().is_some() {
            1e-3
        } else {
            100.0
        }
    }

    pub fn start_intro(&mut self, now: f64) {
        self.intro_held = false;
        (self.intro_lead, self.lift) = (self.frame_ms.floor(), None);
        self.intro = Some(now);
        self.welcomed = false;
        self.warp_due = true;
        self.cursor_a = 0.0;
        self.cursor_gone = now;
        self.vis_grey_at = now + self.lift_ms();
        self.direct_at = now + self.ui_ms();
        // the background is hidden under the cover and fades in over 100 ms as it lifts
        (self.bg_in, self.bg_fade) = (now + self.reveal_ms(), self.lift_fade());
        self.login_due = Some(now + self.lift_ms() + 800.0);
        self.white_logo = self
            .triangles
            .as_ref()
            .filter(|t| t.reloaded.is_some())
            .map(|_| {
                let l = &self.sp.logo;
                Sp {
                    img: Arc::new(Image {
                        w: l.img.w,
                        h: l.img.h,
                        rgba: l
                            .img
                            .rgba
                            .chunks_exact(4)
                            .flat_map(|p| [255, 255, 255, p[3]])
                            .collect(),
                    }),
                    scale: l.scale,
                }
            });
    }

    /// Where to move the OS cursor, once, as the intro cover lifts: (w/2, h/2 + (int)(60·ratio)) just below the logo (only with the
    /// window active and cursor inside it). This is why stable's parallax doesn't jump when the intro stage ends.
    pub fn cursor_warp(&mut self, now: f64, (w, h): (usize, usize)) -> Option<(f32, f32)> {
        if !self.warp_due || self.intro_t(now).is_none_or(|t| t < self.lift_ms()) {
            return None;
        }
        self.warp_due = false;
        // the warp also resets the previous cursor position: no trail from the old spot
        self.inputs.clear();
        Some((
            (w / 2) as f32,
            (h / 2) as f32 + (60.0 * h as f32 / 480.0).trunc(),
        ))
    }

    /// Input is handled: the intro's cover has lifted (stable turns `InputManager.HandleInput` on there), or there was no intro.
    pub fn handles_input(&self, now: f64) -> bool {
        !self.intro_held && self.intro.is_none_or(|t| now >= t + self.lift_ms())
    }

    /// The welcome sequence (the intro, from its hold to the end of its fade-in) is over, or there was none.
    /// When a close asked for at `at` may start the Exit: stable defers a mode change asked for before the intro's end (`IntroLength`)
    /// to 170 ms after it; None while the intro is held.
    pub fn exit_due(&self, at: f64) -> Option<f64> {
        if self.intro_held {
            return None;
        }
        Some(match self.intro {
            Some(s) if at < s + self.intro_ms() => s + self.intro_ms() + 170.0,
            _ => at,
        })
    }

    pub fn welcome_done(&self, now: f64) -> bool {
        !self.intro_held && self.intro.is_none_or(|t| now >= t + self.intro_end())
    }

    /// ms since the intro started, while it runs.
    pub fn intro_t(&self, now: f64) -> Option<f64> {
        if self.intro_held {
            return Some(0.0);
        }
        self.intro
            .map(|t| now - t)
            .filter(|&t| t < self.intro_end() + 500.0)
    }

    /// stable's intro stage counter (`initialFadeLevel`): −1 until the cover lifts (and while held), then +5 on every 60 Hz tick from the
    /// lift's own update on (ticks on a grid from the intro start); 101 without an intro.
    fn stage(&self, now: f64) -> f32 {
        if self.intro_held {
            return -1.0;
        }
        let Some(i) = self.intro else { return 101.0 };
        if now - i < self.lift_ms() {
            return -1.0;
        }
        // stable's 60 Hz ticks run on the game clock
        let g = now - self.game_start;
        let ticks =
            (g / TICK).floor() - ((i + self.lift_ms() - self.game_start) / TICK).ceil() + 1.0;
        (5.0 * ticks.max(0.0)).min(1000.0) as f32
    }

    /// Parallax ("MenuParallax", on by default) in screen px: the logo/button layer and the flash/shockwave layer are drawn at pos - (mouse - centre) / ratio / 60
    /// field units (sprite managers draw at `pos - offset`); set each update once the intro stage counter is past 100, zero before.
    fn parallax(&self, now: f64, mouse: (f32, f32), (w, h): (usize, usize)) -> (f32, f32) {
        if !self.parallax_on || self.stage(now) <= 100.0 || !mouse.0.is_finite() {
            return (0.0, 0.0);
        }
        (
            (mouse.0 - w as f32 / 2.0) / 60.0,
            (mouse.1 - h as f32 / 2.0) / 60.0,
        )
    }

    /// The background manager's parallax (same units as `parallax`, drawn at a third): it has its own gate, game time ≥ the intro length
    /// (`TransitionManager.Update`), so on a first menu it switches on (with the 1.01 zoom) about when the cover lifts and the background
    /// starts fading in, whatever the menu's stage counter says. A lazer intro shows the background at once at its own reveal, which can
    /// come first (Welcome's): the gate opens there too, so the zoom and offset don't snap in on a visible background.
    fn bg_parallax(
        &self,
        now: f64,
        mouse: (f32, f32),
        (w, h): (usize, usize),
    ) -> Option<(f32, f32)> {
        let revealed = !self.intro_held
            && self.lazer_lift().is_some()
            && self.intro.is_some_and(|i| now >= i + self.reveal_ms());
        if !self.parallax_on
            || (now - self.game_start < INTRO_MS && !revealed)
            || !mouse.0.is_finite()
        {
            return None;
        }
        Some((
            (mouse.0 - w as f32 / 2.0) / 60.0,
            (mouse.1 - h as f32 / 2.0) / 60.0,
        ))
    }

    /// Coming back to the menu (stable builds a new, idle menu each time): main tier, logo centred, no buttons.
    /// Show a tip as the menu (re)loads at `now` (stable picks a new one each time the menu screen is created).
    pub fn set_tip(&mut self, tip: Option<String>, now: f64) {
        self.tip = tip.map(|t| (t, now));
        self.tip_out = None;
        *self.tip_lines.borrow_mut() = None
    }

    /// Online menu images: hover (the first one under the mouse with a link; the old ones fading out come first) and click (a press on
    /// one, released within 10 units of it).
    #[allow(clippy::too_many_arguments)]
    fn update_banners(
        &mut self,
        now: f64,
        hm: (f32, f32),
        mouse: (f32, f32),
        pressed: bool,
        raw: i32,
        gate: bool,
        (w, h): (usize, usize),
        action: &mut Action,
    ) {
        let ratio = h as f32 / 480.0;
        let (n, cur) = (self.banners.len(), self.banner_current);
        let mut i = 0;
        self.banners.retain(|b| {
            i += 1;
            i == n && cur || !b.gone(now)
        });
        self.banner_flashes.retain(|b| !b.gone(now));
        let lead = self.frame_ms.floor();
        let mut hovered = None;
        for (i, b) in self.banners.iter().enumerate() {
            let (bw, bh) = b.size(now, ratio);
            if !gate
                && hovered.is_none()
                && b.link.is_some()
                && (hm.0 - w as f32 / 2.0).abs() <= bw / 2.0
                && hm.1 >= h as f32 - bh
                && hm.1 <= h as f32
            {
                hovered = Some(i)
            }
        }
        for (i, b) in self.banners.iter_mut().enumerate() {
            let on = hovered == Some(i);
            if on != b.hover {
                b.hover = on;
                // ScaleTo from the current scale (nothing when already there)
                let (cur, to, e) = (
                    b.scale_at(now),
                    if on { 1.1 * b.base } else { b.base },
                    if on { 33 } else { 7 },
                );
                if cur != to {
                    b.scale = (now - lead, 500.0 + lead, cur, to, e)
                }
            }
            if on && pressed {
                b.press = Some(mouse);
                crate::click::landed()
            }
            if raw & 3 == 0 {
                if let Some(p) = b.press.take() {
                    if (mouse.0 - p.0).hypot(mouse.1 - p.1) / ratio < 10.0 {
                        *action = Action::Banner;
                        self.banner_click = Some(i)
                    }
                }
            }
        }
    }

    /// A new online menu image finished loading (`base` scale 0.5 for a hi-res `@2x` one): FadeInFromZero(1000), and the tip fades
    /// out (200 ms). Hoverable / clickable only with a link.
    pub fn banner_in(&mut self, img: Arc<Image>, base: f32, link: Option<String>, now: f64) {
        let lead = self.frame_ms.floor();
        self.banners.push(Banner {
            img,
            base,
            link: link.filter(|l| !l.is_empty()),
            fade: (now - lead, 1000.0 + lead, 0.0, 1.0),
            scale: (now, 0.0, base, base, 0),
            hover: false,
            press: None,
        });
        self.banner_current = true;
        if self.tip.is_some() {
            let a = self.tip_alpha(now);
            self.tip_out = Some((now - lead, 200.0 + lead, a))
        }
    }

    /// The current online menu image is replaced or dropped: FadeOut(500) from its alpha.
    pub fn banner_out(&mut self, now: f64) {
        let lead = self.frame_ms.floor();
        // (an invisible one just goes)
        if std::mem::take(&mut self.banner_current) {
            if let Some(b) = self.banners.last_mut() {
                let a = b.alpha(now);
                b.fade = if a < f32::EPSILON {
                    (now, 0.0, 0.0, 0.0)
                } else {
                    (now - lead, 500.0 + lead, a, 0.0)
                }
            }
        }
    }

    /// Drops the online images at once (they belong to the old menu when stable builds a new one).
    pub fn clear_banners(&mut self) {
        (
            self.banners,
            self.banner_current,
            self.banner_flashes,
            self.banner_click,
        ) = (vec![], false, vec![], None)
    }

    /// The current online menu image is hovered (stable then skips its 7.5 s rotation).
    pub fn banner_hovered(&self) -> bool {
        self.banner_current && self.banners.last().is_some_and(|b| b.hover)
    }

    /// After `Action::Banner`: the clicked image's link, and its additive copy flashing out (FadeOutFromOne(400)) on top.
    pub fn banner_clicked(&mut self, now: f64) -> Option<String> {
        let b = self.banners.get(self.banner_click.take()?)?.clone();
        let lead = self.frame_ms.floor();
        self.banner_flashes.push(Banner {
            fade: (now - lead, 400.0 + lead, 1.0, 0.0),
            ..b.clone()
        });
        b.link
    }

    /// The general information text: `fmt` = `Menu_GeneralInformation` (online: `secs` = `Menu_RunningSeconds`) or `..._Offline` (`secs` None),
    /// `maps` = beatmaps (difficulties) available, `start` = when the game started, in menu ms.
    pub fn set_info(&mut self, fmt: String, secs: Option<String>, maps: usize, start: f64) {
        self.info = Some((fmt, secs, maps, start))
    }

    /// Uptime "{h:00}:{m:00}:{s:00}", "{m:00}:{s:00}" or "{s} seconds"; clock = `DateTime.Now.ToShortTimeString()`.
    /// Stable refreshes it every second; building it per frame shows the same.
    fn info_text(&self, now: f64) -> Option<String> {
        let (fmt, secs, maps, start) = self.info.as_ref()?;
        let mut s = fmt.replace("{0}", &maps.to_string());
        if let Some(secs) = secs {
            let ms = (now - start).max(0.0) as i64;
            let (h, m, sec) = (ms / 3_600_000, ms % 3_600_000 / 60_000, ms % 60_000 / 1000);
            let up = if h > 0 {
                format!("{h:02}:{m:02}:{sec:02}")
            } else if m > 0 {
                format!("{m:02}:{sec:02}")
            } else {
                secs.replace("{0}", &sec.to_string())
            };
            // the culture's short time ("h:mm tt" in en-US)
            let clock = crate::ranking::short_time_string(
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_secs() as i64),
            );
            s = s.replace("{1}", &up).replace("{2}", &clock);
        }
        Some(s)
    }

    /// The info text is in the list that FadeIn(500)s when the logo is clicked and FadeOut(500)s when the menu goes idle.
    fn info_alpha(&self, now: f64) -> f32 {
        let (on, since, a0) = self.info_vis;
        let f = ((now - since) / 500.0).clamp(0.0, 1.0) as f32;
        if on {
            a0 + (1.0 - a0) * f
        } else {
            a0 * (1.0 - f)
        }
    }

    /// `keep_beat` (NXUI's switch back from song select, which kept it running): the cookie's beat/level state and shockwaves go on.
    pub fn reenter(&mut self, now: f64, keep_beat: bool) {
        // the background manager's darkness goes on from the screen before
        self.bg_dark = crate::bg_darkness();
        self.info_vis = (false, now, 0.0);
        (self.direct_at, self.direct_hov) = (now, (false, f64::MIN, 0.01));
        // (a new menu in stable: the permission icons come in again)
        (self.perm_bits, self.perms, self.perm_seen) = (0, [(false, f64::MIN, 0.0); 2], None);
        (
            self.collapse,
            self.idle,
            self.tier,
            self.last_active,
            self.logo_x,
        ) = (None, true, Tier::Main, 0.0, (0.0, 0.0, now, 1.0));
        self.hover.fill(Hover::default());
        // stable builds a new menu: the cookie's beat/level state starts over too
        if !keep_beat {
            (
                self.v,
                self.lvl,
                self.avg,
                self.level_smooth,
                self.ghost_level,
                self.beat,
                self.pop,
            ) = (0.0, 0.0, 0.0, 0.5, 0.0, 0, 0.0);
            self.shocks.clear();
        }
        for b in &mut self.btn {
            *b = Btn {
                since: now,
                ..Btn::default()
            }
        }
        self.clear_banners();
    }

    /// 100 star pairs from (100, 490) and (vw − 100, 490), the i-th starting i·10 ms from now; both stars of a pair share the transforms.
    fn fountain(&mut self, now: f64, vw: f32) {
        let mut rng = osm_beatmap::random::shared();
        let dir = rng.next_range(-1, 2) as f32; // -1, 0 or 1
        for i in 0..100 {
            let t0 = now + i as f64 * 10.0;
            let t1 = t0 + rng.next_range(300, 1300) as f64;
            let (s1, r0, r1) = (
                rng.next_single(1.0, if self.my_pc_sucks { 2.1 } else { 2.8 }),
                rng.next_single(-2.0, 2.0),
                rng.next_single(-2.0, 2.0),
            );
            for (x, sgn) in [(100.0, 1.0), (crate::width_scaled(vw) - 100.0, -1.0)] {
                let vx =
                    sgn * dir * (i as f32 - 50.0) / 50.0 * 450.0 + rng.next_range(-50, 50) as f32;
                let vy = rng.next_range(-800, -700) as f32;
                self.stars.push(Star {
                    t0,
                    t1,
                    x,
                    y: 490.0,
                    vx,
                    vy,
                    s1,
                    r0,
                    r1,
                });
            }
        }
    }

    fn logo_x_at(&self, now: f64) -> f32 {
        let (from, to, t0, dur) = self.logo_x;
        // (NXUI: its own curves)
        if crate::extras::nxui::on() && dur > 1.0 {
            return self.nxui_logo_x(from, to, t0, dur, now);
        }
        tw(from, to, t0, dur, now)
    }

    fn show_tier(&mut self, now: f64, forward: bool, instant: bool) {
        let lead = self.frame_ms.floor();
        for i in 0..self.btn.len() {
            let (a0, dx) = self.btn_vis(i, now);
            let on = self.sp.buttons[i].1 == self.tier;
            // the new tier snaps back and slides in; the others stop moving and fade out from where they are
            if on && !self.idle {
                self.btn[i] = Btn {
                    vis: true,
                    since: self.appear_at(i, now),
                    fade: if crate::extras::nxui::on() { 0.0 } else { 80.0 },
                    lead,
                    slide: 200.0,
                    a0,
                    dx0: if forward { 15.0 } else { -30.0 },
                    dx1: 0.0,
                    elastic: crate::extras::nxui::on(),
                }
            } else if !on {
                self.btn[i] = Btn {
                    vis: false,
                    since: now,
                    fade: if instant { 0.0 } else { 160.0 },
                    lead,
                    slide: 0.0,
                    a0,
                    dx0: dx,
                    dx1: dx,
                    elastic: false,
                }
            }
        }
    }

    /// The menu is idle (its buttons collapsed after 10 s without input).
    pub fn idle(&self) -> bool {
        self.idle
    }

    fn set_idle(&mut self, idle: bool, now: f64) {
        if self.idle == idle {
            return;
        }
        self.idle = idle;
        self.info_vis = (!idle, now, self.info_alpha(now));
        let x = self.logo_x_at(now);
        if idle {
            self.logo_x = (x, 0.0, now, 2000.0);
            // FadeOut(500) and move 100 left over 2000 ms (OutQuad), into the logo returning to the centre
            for i in 0..self.btn.len() {
                if !self.btn[i].vis {
                    continue;
                }
                let (a0, dx0) = self.btn_vis(i, now);
                self.btn[i] = Btn {
                    vis: false,
                    since: now,
                    fade: 500.0,
                    lead: self.frame_ms.floor(),
                    slide: 2000.0,
                    a0,
                    dx0,
                    dx1: -100.0,
                    elastic: false,
                };
            }
        } else {
            self.logo_x = (x, -120.0, now, 400.0);
            for i in 0..self.btn.len() {
                if self.sp.buttons[i].1 != self.tier {
                    continue;
                }
                let a0 = self.btn_vis(i, now).0;
                // (NXUI: no fade, the turn brings them in)
                self.btn[i] = Btn {
                    vis: true,
                    since: self.appear_at(i, now),
                    fade: if crate::extras::nxui::on() {
                        0.0
                    } else {
                        350.0
                    },
                    lead: self.frame_ms.floor(),
                    slide: 400.0,
                    a0,
                    dx0: -100.0,
                    dx1: 0.0,
                    elastic: crate::extras::nxui::on(),
                };
            }
        }
    }

    fn goto(&mut self, tier: Tier, now: f64) {
        if self.tier == tier {
            return;
        }
        let forward = tier == Tier::Play;
        self.tier = tier;
        self.show_tier(now, forward, false);
    }

    /// Button state at `now`: (alpha, dx).
    fn btn_vis(&self, i: usize, now: f64) -> (f32, f32) {
        let b = &self.btn[i];
        let t = now - b.since;
        let to = if b.vis { 1.0 } else { 0.0 };
        // a zero-length fade sets the alpha at once
        let p = if b.fade == 0.0 {
            1.0
        } else {
            ((t + b.lead) / (b.fade + b.lead)).clamp(0.0, 1.0) as f32
        };
        let dx = if b.elastic {
            b.dx1
        } else {
            tw(b.dx0, b.dx1, b.since, b.slide, now)
        };
        (b.a0 + (to - b.a0) * p, dx)
    }

    /// The collapse first clears every affected sprite's transforms, so a running tier / idle slide or fade and a hover move/fade
    /// stop where they are (seen in a recording of stable: the hovered Exit keeps its +20 offset while sliding).
    fn start_collapse(&mut self, now: f64, keep: Option<usize>) {
        let from = (0..self.btn.len()).map(|i| self.btn_vis(i, now)).collect();
        self.collapse = Some(Collapse {
            t0: now,
            keep,
            frame: self.frame_ms.floor(),
            from,
        });
        for (i, h) in self.hover.iter_mut().enumerate() {
            if keep != Some(i) {
                h.frozen = Some((h.dx(now), h.over_a(now)))
            }
        }
    }

    /// `btn_vis` plus the leave-menu collapse: every button but the clicked one moves 50 left
    /// (MoveToRelative, linear) and fades out over 100 ms; Exit runs it on all of them (hooked to the exit event).
    fn btn_state(&self, i: usize, now: f64) -> (f32, f32) {
        match &self.collapse {
            Some(c) if c.keep != Some(i) => {
                let (a, dx) = c.from[i];
                let fade = ((now - c.t0 + c.frame) / (100.0 + c.frame)).clamp(0.0, 1.0) as f32;
                (
                    a * (1.0 - fade),
                    dx - 50.0 * ((now - c.t0) / 100.0).clamp(0.0, 1.0) as f32,
                )
            }
            _ => self.btn_vis(i, now),
        }
    }

    /// Advance the menu to `now` (ms of wall time). `mouse` in window pixels, `buttons` = held mouse buttons (bit 0 left: clicks; any bit expands the cursor), `taken`: an overlay took the mouse (no clicks here, the cursor still expands), `keys` = characters pressed this frame (p, e, o, q, `\x1b` for escape).
    /// Returns the sounds to play and the requested action.
    pub fn update(
        &mut self,
        now: f64,
        mouse: (f32, f32),
        buttons: i32,
        keys: &[char],
        (w, h): (usize, usize),
        audio: &Audio,
        taken: bool,
    ) -> (Vec<&'static str>, Action) {
        // stable expands the cursor on any raw press, before input reaches a screen
        let raw = buttons;
        let ratio = h as f32 / 480.0;
        let dt = (now - self.prev_t).clamp(0.0, 100.0);
        let dtf = (dt / (1000.0 / 60.0)) as f32;
        self.prev_t = now;
        self.frame_ms = dt;
        let mut sounds = vec![];
        let mut action = Action::None;
        let it = self.intro_t(now);
        // (Triangles' track has the voice in it; without the track lazer's voice plays as the sequence starts)
        let voice_at = if self.lazer_lift().is_some() {
            0.0
        } else {
            100.0
        };
        if let Some(t) = it {
            if t >= voice_at && !self.welcomed && !self.intro_held {
                self.welcomed = true;
                if self.triangles.as_ref().is_none_or(|tr| tr.voice) {
                    sounds.push("!welcome")
                }
                // (Welcome's piano plays whatever the voice option says)
                if self.welcome_intro.is_some() {
                    sounds.push("!welcome_piano")
                }
            }
        }
        if let (Some(tr), Some(t), false) = (self.triangles.as_mut(), it, self.intro_held) {
            tr.update(t)
        }
        if it.is_some_and(|t| t >= self.lift_ms()) && self.lift.is_none() && !self.intro_held {
            self.lift = Some((now, dt.floor()))
        }
        let covered = it.is_some_and(|t| t < self.lift_ms());
        // activity: the mouse moved more than 5 px per frame or something was clicked
        let gate = covered || self.exit_at.is_some();
        let music_press = !gate && (raw & 3) & !self.prev_buttons != 0;
        let (buttons, keys) = if gate {
            (0, &[][..])
        } else {
            (if taken { 0 } else { buttons }, keys)
        };
        // either button clicks: stable queues the same OnClick for a new left or right press
        let buttons = buttons & 3;
        if mouse != self.prev_mouse || raw != 0 || !keys.is_empty() {
            self.last_input = now
        }
        // the cursor is hidden while covered, in Exit mode, and in the menu after 5 s without input;
        // linear fades from the current alpha
        let show_cursor = !gate && now - self.last_input < 5000.0;
        self.cursor_a = if show_cursor {
            (self.cursor_a + dt as f32 / 100.0).min(1.0)
        } else {
            (self.cursor_a - dt as f32 / 300.0).max(0.0)
        };
        self.cursor_gone = if self.cursor_a > 0.001 {
            f64::INFINITY
        } else {
            self.cursor_gone.min(now)
        };
        let moved = !gate
            && self.prev_mouse.0.is_finite()
            && ((mouse.0 - self.prev_mouse.0).powi(2) + (mouse.1 - self.prev_mouse.1).powi(2))
                .sqrt()
                > 5.0 * dtf.max(0.2);
        // only refreshes the timer while awake: when idle, nothing but the logo (or P/E/O) brings the buttons back
        if moved && !self.idle {
            self.last_active = now
        }
        // bars layer + music controls: +0.08 per frame up to 1 while the mouse moves or within 6 s of activity,
        // else −0.001 per frame down to 0.01 (moving the mouse lights them up even while the menu stays idle)
        self.ui_a = if moved || now - self.last_active < 6000.0 {
            (self.ui_a + 0.08 * dtf).min(1.0)
        } else {
            (self.ui_a - 0.001 * dtf).max(0.01)
        };
        let pressed = buttons & !self.prev_buttons != 0;
        if self.last_active > 0.0 {
            self.set_idle(now - self.last_active > IDLE_MS, now)
        }
        // background brightness 1 while idle, 0.4 while awake; the darkness eases to 1 − brightness by
        // Δ·min(1, frame ratio)·0.04 a frame, snapping within 0.001
        let target = if self.idle { 0.0 } else { 0.6 };
        let diff = target - self.bg_dark;
        self.bg_dark = if diff.abs() > 0.001 {
            self.bg_dark + diff * dtf.min(1.0) * 0.04
        } else {
            target
        };
        crate::set_bg_darkness(self.bg_dark);
        let par = self.parallax(now, mouse, (w, h));
        let (cx, cy) = (w as f32 / 2.0 - par.0, h as f32 / 2.0 - par.1);
        let lx = self.logo_x_at(now);
        // hover pop of the logo
        // circular hit test with the logo's current scale (radius = scale · 300 · ratio / 2)
        let logo_scale = 0.625 * (1.05 + self.pop - 0.05 * ease_out(self.v));
        // an overlay over the menu (options panel, volume knob, ...) has the mouse: nothing here gets hover (stable's input priority)
        let hm = if taken { (-1e4, -1e4) } else { mouse };
        let (dx, dy) = (hm.0 - (cx + lx * ratio), hm.1 - cy);
        // no hover while the cursor is hidden (welcome sequence, exiting): sprites only get hover with a visible cursor
        self.hover_logo = !gate && (dx * dx + dy * dy).sqrt() < logo_scale / 0.625 * 150.0 * ratio;
        self.floating.hover(
            &self.sp.logo,
            self.hover_logo.then_some((dx, dy)),
            logo_scale * ratio,
            self.rot,
            mouse,
        );
        // exiting: the logo shrinks, turns and fades
        if self.exit_at.is_some() {
            self.pop -= 0.003 * dtf;
            self.rot += 0.001 * dtf;
            self.logo_a -= 0.002 * dtf
        } else {
            self.pop = if self.hover_logo || self.pop < 0.0 {
                (self.pop + 0.012 * dtf).min(0.1)
            } else {
                (self.pop - 0.012 * dtf).max(0.0)
            }
        }
        // stable plays ["menu-<name>-click", back ? "menuback" : "menuhit"]: a skin's menuhit beats the built-in menu-<name>-click
        let click_btn = |n: &str| -> &'static str {
            match n {
                "play" => "menu-play-click|menuhit",
                "edit" => "menu-edit-click|menuhit",
                "options" => "menu-options-click|menuhit",
                "exit" => "menu-exit-click|menuhit",
                "freeplay" => "menu-freeplay-click|menuhit",
                "multiplayer" => "menu-multiplayer-click|menuhit",
                "back" => "menu-back-click|menuback",
                _ => "menuhit",
            }
        };
        let activate = |this: &mut Self,
                        name: &str,
                        now: f64,
                        sounds: &mut Vec<&'static str>,
                        action: &mut Action| {
            sounds.push(click_btn(name));
            let idx = this
                .sp
                .buttons
                .iter()
                .position(|b| b.0 == name && b.1 == this.tier);
            // click flash: buttons other than play/back leave a copy, additive (0,78,165), alpha 0.6, FadeOut(500), under the logo
            if let Some(i) = idx.filter(|_| name != "play" && name != "back") {
                let dx = this.btn_state(i, now).1 + this.hover[i].dx(now);
                this.clicks.push((i, now, dx))
            }
            match name {
                "play" => this.goto(Tier::Play, now),
                "back" => this.goto(Tier::Main, now),
                "freeplay" => {
                    *action = Action::Solo;
                    this.start_collapse(now, idx)
                }
                "edit" => {
                    *action = Action::Edit;
                    this.start_collapse(now, idx)
                }
                "exit" if this.confirm_exit => *action = Action::ConfirmExit,
                "exit" => {
                    this.start_exit(now, sounds);
                    *action = Action::Exit
                }
                // Opens the options panel (expanded)
                "options" => *action = Action::Options,
                // stable's `multiplayer_OnClick`: not connected, only the centre message (the buttons stay)
                "multiplayer" => {
                    *action = Action::Multiplayer;
                    if this.connected {
                        this.start_collapse(now, idx)
                    }
                }
                _ => *action = Action::NotImplemented,
            }
        };
        // buttons: hover + click (front-most first). The logo (depth 0.98) is above the buttons (0.8), so it takes the mouse first.
        let mut clicked_btn = None;
        let mut hovered = None;
        for i in (0..self.btn.len()).rev() {
            let (a, ox) = self.btn_state(i, now);
            let (_, tier, y, s, _) = &self.sp.buttons[i];
            let on = self.btn[i].vis && *tier == self.tier && a > 0.3;
            let x0 = cx + (-100.0 + ox + self.hover[i].dx(now)) * ratio;
            let (bw, bh) = (
                s.img.w as f32 / s.scale as f32 * 0.625 * ratio,
                s.img.h as f32 / s.scale as f32 * 0.625 * ratio,
            );
            let inside = on
                && !self.hover_logo
                && hovered.is_none()
                && hm.0 >= x0
                && hm.0 < x0 + bw
                && hm.1 >= cy + y * ratio
                && hm.1 < cy + y * ratio + bh;
            if inside {
                hovered = Some(i)
            }
            if inside && pressed {
                clicked_btn = Some(i)
            }
        }
        for i in 0..self.hover.len() {
            let on = hovered == Some(i);
            // OnHover sound: `menu-<name>-hover` (skin only), else "menuclick"
            if on && !self.hover[i].on && crate::window_active() {
                sounds.push(match self.sp.buttons[i].0 {
                    "play" => "menu-play-hover|menuclick",
                    "edit" => "menu-edit-hover|menuclick",
                    "options" => "menu-options-hover|menuclick",
                    "exit" => "menu-exit-hover|menuclick",
                    "freeplay" => "menu-freeplay-hover|menuclick",
                    "multiplayer" => "menu-multiplayer-hover|menuclick",
                    "back" => "menu-back-hover|menuclick",
                    _ => "menuclick",
                })
            }
            self.hover[i].set(on, now);
        }
        // the user panel (top-left, clear of the logo and buttons)
        let on_user = !gate
            && self
                .sp
                .user
                .update(now, (hm.0 / ratio, hm.1 / ratio), pressed, &mut sounds);
        if on_user && pressed {
            action = Action::User
        }
        let logo_hit = self.hover_logo && pressed && clicked_btn.is_none() && !on_user;
        if clicked_btn.is_some() || (on_user && pressed) || logo_hit {
            crate::click::landed()
        }
        if let Some(i) = clicked_btn {
            let n = self.sp.buttons[i].0;
            activate(self, n, now, &mut sounds, &mut action)
        } else if logo_hit {
            self.pop -= 0.08;
            if self.idle {
                sounds.push("menu-osu|menuhit");
                self.last_active = now;
                self.set_idle(false, now)
            } else {
                let n = if self.tier == Tier::Main {
                    "play"
                } else {
                    "freeplay"
                };
                activate(self, n, now, &mut sounds, &mut action)
            }
        }
        for k in keys {
            // idle: the main tier's P / E / O only wake the menu ("menu-osu", else "menuhit"); on the play tier every key press does (and
            // does nothing else here; `ANY_KEY` is one per key pressed)
            if self.idle
                && (matches!(k, 'p' | 'e' | 'o') && self.tier == Tier::Main
                    || *k == ANY_KEY && self.tier != Tier::Main)
            {
                sounds.push("menu-osu|menuhit");
                self.last_active = now;
                self.set_idle(false, now);
                continue;
            }
            if self.idle && self.tier != Tier::Main {
                continue;
            }
            if self.tier == Tier::Main {
                match k {
                    'p' => activate(self, "play", now, &mut sounds, &mut action),
                    'e' => activate(self, "edit", now, &mut sounds, &mut action),
                    'o' => activate(self, "options", now, &mut sounds, &mut action),
                    'q' | '\x1b' => action = Action::ConfirmExit,
                    'f' => action = Action::ToggleFps,
                    _ => {}
                }
            } else {
                match k {
                    'p' => activate(self, "freeplay", now, &mut sounds, &mut action),
                    'm' => activate(self, "multiplayer", now, &mut sounds, &mut action),
                    '\x1b' | 'b' => activate(self, "back", now, &mut sounds, &mut action),
                    _ => {}
                }
            }
        }
        // top-right music controls (hidden by the intro cover; their manager is visible whenever the bars layer is)
        let (mm, mp) = if self.music_over_dialog {
            (mouse, music_press)
        } else {
            (hm, pressed && !taken)
        };
        let (m, _) = self.music.update(
            now,
            (w as f32 / ratio, h),
            (mm.0 / ratio, mm.1 / ratio),
            mp,
            keys,
            !gate,
            &mut sounds,
        );
        if m != crate::music::Music::None {
            action = Action::Music(m)
        }
        let len = audio.track.map_or(0.0, |t| t.music.len_ms());
        self.progress = (len > 0.0).then(|| (audio.song_ms / len) as f32);
        // ppy logo (`menu-copyright`): BottomLeft at (2, 2) from the bottom left, hover = tint and a springy scale (see `ppy_look`);
        // a press on it clicks on the release (anywhere) within 10 units of the press point: stable opens its website there, osmium the project's page
        if let Some(c) = &self.sp.copyright {
            let s = self.ppy_look(now).1;
            let (cw, ch) = (
                c.img.w as f32 / c.scale as f32 * 0.625 * s,
                c.img.h as f32 / c.scale as f32 * 0.625 * s,
            );
            let (vx, vy) = (hm.0 / ratio, hm.1 / ratio);
            let on = !gate && vx >= 2.0 && vx < 2.0 + cw && vy <= 478.0 && vy > 478.0 - ch;
            if on != self.ppy.0 {
                self.ppy = (on, now, self.ppy_look(now).0)
            }
            if on && pressed {
                self.ppy_press = Some(mouse)
            }
        }
        if raw & 3 == 0 {
            if let Some(p) = self.ppy_press.take() {
                if (mouse.0 - p.0).hypot(mouse.1 - p.1) / ratio < 10.0 {
                    action = Action::Copyright
                }
            }
        }
        self.update_banners(now, hm, mouse, pressed, raw, gate, (w, h), &mut action);
        // the permission icons, once the interface is in and whenever the server sends the user's permissions (or they go with the
        // connection): the bat (2) from 250 ms on, the heart (4) 400 ms after it when both show, again each time; one not held fades out
        let ui_in = !self.intro_held && self.intro.is_none_or(|i| now >= i + self.ui_ms());
        let bits = crate::bancho::ME
            .read()
            .ok()
            .and_then(|m| m.as_ref().map(|m| m.privileges & 6))
            .unwrap_or(0);
        let events = crate::bancho::PERMISSION_EVENTS.load(std::sync::atomic::Ordering::Relaxed);
        if ui_in && (self.perm_seen != Some(events) || bits != self.perm_bits) {
            let mut at = now + 250.0;
            for (i, bit) in [2, 4].into_iter().enumerate() {
                let a = self.perm_look(i, now).0;
                if bits & bit != 0 {
                    self.perms[i] = (true, at, a);
                    at += 400.0
                } else {
                    self.perms[i] = (false, now, a)
                }
            }
            (self.perm_bits, self.perm_seen) = (bits, Some(events));
        }
        // (not under an overlay that has the mouse: its own sprites are the hovered ones)
        self.perm_hover = (0..2)
            .filter(|&i| !gate && !taken && self.perm_look(i, now).0 > 0.0)
            .find(|&i| {
                self.perm_place(i, (w, h)).is_some_and(|((x, y), sp)| {
                    // (the rectangle it is drawn in, at its current scale)
                    let k = 0.625 * ratio * self.perm_look(i, now).1 / sp.scale as f32 / 2.0;
                    let half = (sp.img.w as f32 * k, sp.img.h as f32 * k);
                    (mouse.0 - x).abs() <= half.0 && (mouse.1 - y).abs() <= half.1
                })
            });
        // osu!direct tab (window px: right edge, vertically centred); a press opens osu!direct ("menu-direct-click", else "menuhit")
        // offered or not (stable re-checks on every permission change); the tab is hoverable only while drawn
        let offered = crate::direct::shown();
        if offered != self.direct_on {
            self.direct_on = offered;
            if offered {
                (self.direct_off, self.direct_at, self.direct_hov) =
                    (None, self.direct_at.max(now), (false, f64::MIN, 0.01))
            } else {
                let (a, o) = self.direct_alpha(now);
                self.direct_off = Some((now, a, o));
            }
        }
        if let Some((_, over)) = self
            .sp
            .direct
            .as_ref()
            .filter(|_| self.direct_alpha(now).1 > 0.0)
        {
            let (tw, th) = (
                over.img.w as f32 / over.scale as f32 * 0.625 * ratio,
                over.img.h as f32 / over.scale as f32 * 0.625 * ratio,
            );
            let on = !gate
                && hm.0 >= w as f32 - tw
                && hm.0 < w as f32
                && (hm.1 - h as f32 / 2.0).abs() < th / 2.0;
            if on != self.direct_hov.0 {
                self.direct_hov = (on, now, self.direct_alpha(now).1);
                if on && crate::window_active() {
                    sounds.push("menu-direct-hover|menuclick")
                }
            }
            if on && pressed && offered {
                sounds.push("menu-direct-click|menuhit");
                action = Action::Direct
            }
        }
        if self.tier == Tier::Main && keys.contains(&'d') && crate::direct::shown() {
            sounds.push("menu-direct-click|menuhit");
            action = Action::Direct
        }
        self.prev_mouse = mouse;
        // raw: a press an overlay took is not a new press here once the overlay lets go
        self.prev_buttons = raw & 3;

        self.floating.update(
            &self.sp.logo,
            &self.sp.face,
            now,
            audio
                .track
                .filter(|_| audio.playing)
                .map(|t| (t, audio.song_ms)),
            self.logo_a.max(0.0),
        );

        // --- audio reactive part ---
        // music not running (paused / stopped): the logo beats every 1000 ms of (integer) game time (`GameBase.Time`, not this menu's clock). The level reads 32768 without
        // a track, but 0xFFFF per channel with a paused one (BASS's level query fails with -1 on a channel that isn't playing)
        let running = audio.playing && audio.track.is_some();
        let idle_lr = if audio.track.is_some() {
            (65535.0 / 32768.0, 65535.0 / 32768.0)
        } else {
            (0.5, 0.5)
        };
        let (mut phase, mut bidx, mut blen, mut lr) = if running {
            (0.5f32, 0i64, 500.0f64, (0.0f32, 0.0f32))
        } else {
            let g = (now - self.game_start).floor();
            (
                (g % 1000.0 / 1000.0) as f32,
                (g / 1000.0) as i64,
                1000.0,
                idle_lr,
            )
        };
        // index of the timing point in effect (among all points), for the heartbeat condition; the sync beat (None: no beat length)
        let (mut tp_idx, mut meter, mut sync) = (0, 4, None);
        // stable's audio clock: the rounded music position minus the track's offset (the levels / spectrum read the channel itself)
        let atime = audio
            .track
            .map_or(audio.song_ms, |tr| audio.song_ms.round() - tr.offset);
        let mut kiai_point = None;
        if let (Some(tr), true) = (audio.track, audio.playing) {
            if let Some((ti, ki)) = active_points(&tr.bm, atime) {
                let tp = &tr.bm.timing_points[ti];
                (tp_idx, meter, kiai_point) = (ti, tp.meter.max(1), Some(&tr.bm.timing_points[ki]));
                let bl = tp.beat_length;
                if bl > 0.0 {
                    blen = bl;
                    // past the timing point: the beat is read one frame ahead (time + frame ratio · 16.67), the time into the beat and
                    // the beat length truncated to whole ms, the index truncated toward zero
                    if atime - tp.time > 0.0 {
                        let x = atime + dt - tp.time;
                        (phase, bidx) = (
                            ((x % bl).trunc() / bl.trunc()) as f32,
                            (x / bl).trunc() as i64,
                        );
                    }
                    sync = audio_clock(&tr.bm, tr.offset, audio.song_ms).map(|c| c.sync_beat);
                }
            }
            lr = levels(&tr.music, audio.song_ms);
            self.kiai = kiai_point.is_some_and(|p| p.effects & 1 != 0);
            // the playing track's spectrum (stable's `Visualisation.data`), × epicness: 2 during the intro, 1.6 after
            let gain = if covered { 2.0 } else { 1.6 };
            self.data = spectrum(&tr.music, audio.song_ms)
                .into_iter()
                .map(|v| v * gain)
                .collect();
        } else if let Some((wl, t)) = self.welcome_intro.as_ref().zip(it).filter(|&(_, t)| {
            covered && !self.intro_held && t < crate::extras::intro_welcome::LIFT_MS
        }) {
            // lazer's Welcome sequence: no track yet, the bars follow its piano sample (as they follow circles! in stable's intro)
            // the sample swells from silence over 1.5 s: raised to its loud part's level (peak 0.65), so the bars are there from the
            // start and come in by the sequence's fade like everything else
            let (l, r) = levels(&wl.piano, t);
            let gain = 2.0 * (0.65 / l.max(r).max(0.005)).max(1.0);
            self.data = spectrum(&wl.piano, t)
                .into_iter()
                .map(|v| v * gain)
                .collect();
        } else {
            // no music running: the last spectrum decays by 0.95 per frame (gone below 0.01) and keeps feeding the bars
            let d = 0.95f32.powf((dt / (1000.0 / 60.0)) as f32);
            for v in self.data.iter_mut() {
                *v = if *v < 0.01 { 0.0 } else { *v * d }
            }
        }
        self.step_bars(dt);
        if !(audio.playing && audio.track.is_some()) {
            self.kiai = false
        }
        // , only on stable's 60 Hz ticks (a late frame leaves at most one
        // tick pending): level = num4 / 65536 · music level, num4 = left + right peak in 0..32768 each (32768 when the music is not running);
        // eases to 1 in kiai, else 0.6 + 0.4 · how far num4 is above 30000
        self.tick_acc += dt;
        let sixty = self.tick_acc >= 1000.0 / 60.0;
        if sixty {
            self.tick_acc = (self.tick_acc - 1000.0 / 60.0).min(1000.0 / 60.0);
            self.lvl = (lr.0 + lr.1) * 0.5 * audio.level;
            self.avg = self.avg * 0.9 + 0.1 * self.lvl;
            let num11 = if self.kiai {
                1.0
            } else {
                0.6 + (((lr.0 + lr.1) * 32768.0 - 30000.0) / 35536.0).clamp(0.0, 1.0) * 0.4
            };
            self.level_smooth = self.level_smooth * 0.8 + 0.2 * num11;
        }
        // the snow, once the intro's cover lifted (its level query throws without a track: 0)
        if !covered {
            let flake_h = self
                .flake()
                .map_or(0.0, |f| f.img.h as f32 / f.scale as f32);
            let si = crate::snow::SnowIn {
                tick: sixty,
                frame_ratio: dtf,
                on: self.snow_on,
                levels: if audio.track.is_some() {
                    lr
                } else {
                    (0.0, 0.0)
                },
                kiai: self.kiai,
                mouse: (mouse.0 / ratio, mouse.1 / ratio),
                size: (w as f32 / ratio, 480.0),
            };
            self.snow.update(&si, flake_h, now);
        }
        // the logo scale before this frame's beat value, for a shockwave spawned below
        let logo_s_prev = 1.05 + self.pop - 0.05 * ease_out(self.v);
        // logo beat value (`num13`): beat phase mixed with how far the level is above its running average
        let num15 = 1.0 - (self.lvl - self.avg) / 0.5;
        let target = (1.0 - (phase * 0.5 + num15 * 0.5)).clamp(0.0, 1.0);
        let k = 0.5f32.powf(dtf);
        self.v = self.v * k + target * (1.0 - k);
        // music stopped: stable re-issues FadeOut(50) every frame, from the alpha now and started the frame's (whole) elapsed ms back,
        // so each frame keeps 50 / (50 + elapsed) of it; held as a level with no fade of its own
        if !running {
            let keep = (50.0 / (50.0 + dt.floor())) as f32;
            for f in &mut self.flashes {
                *f = (now - 64.0, flash_alpha(*f, now) * keep, f64::INFINITY)
            }
        }
        // kiai start: a star fountain, unless one fired < 500 ms ago or the song is > 500 ms past the timing point that starts it
        let raw_kiai = audio
            .track
            .and_then(|tr| {
                active_points(&tr.bm, atime).map(|(_, k)| tr.bm.timing_points[k].effects & 1 != 0)
            })
            .unwrap_or(false);
        if raw_kiai != self.kiai_prev {
            self.kiai_prev = raw_kiai;
            let tp_time = audio
                .track
                .and_then(|tr| {
                    active_points(&tr.bm, atime).map(|(_, k)| tr.bm.timing_points[k].time)
                })
                .unwrap_or(f64::MIN);
            if raw_kiai && now - self.fountain_at > 500.0 && (atime - tp_time).abs() < 500.0 {
                self.fountain(now, w as f32 / ratio);
                self.fountain_at = now;
            }
        }
        let vw = w as f32 / ratio;
        for st in self
            .stars
            .iter_mut()
            .filter(|st| now >= st.t0 && now <= st.t1)
        {
            st.vy += 8.0 * dtf * 1.8;
            st.x += st.vx * dt as f32 / 1000.0;
            st.y += st.vy * dt as f32 / 1000.0;
            if (st.x < 0.0 && st.vx < 0.0) || (st.x > vw && st.vx > 0.0) {
                st.vx = -st.vx
            }
        }
        self.stars.retain(|st| now <= st.t1);
        // every change of the beat index: shockwave, and "heartbeat" while the cookie is hovered, once past the first timing point
        // or 16 beats in
        if bidx != self.beat {
            self.shocks.push((
                now,
                0.1 * self.level_smooth,
                logo_s_prev,
                self.logo_x_at(now),
            ));
            // (the caller drops it without window focus)
            if self.hover_logo && crate::window_active() && (tp_idx > 0 || bidx >= 16) {
                sounds.push("!heartbeat")
            }
            self.beat = bidx;
        }
        // a new sync beat (the music playing): the ghost level latches, and the edge flashes: in kiai every beat, alternating left
        // (even) / right (odd), C#'s sign-keeping remainder, so none on negative beats; otherwise both sides on each bar's first beat.
        // Fade to the side's level over 64 ms, then out (InQuad) until max(300, beat length).
        if let Some(sb) = sync.filter(|&sb| running && sb != self.sync_beat) {
            self.ghost_level = self.level_smooth;
            if self.kiai || (sb % meter as i64 == 0 && sb > 0) {
                for side in 0..2 {
                    if self.kiai && sb % 2 != side as i64 {
                        continue;
                    }
                    let l = if side == 0 { lr.0 } else { lr.1 };
                    self.flashes[side] = (
                        now,
                        ((2.0 * l * 32768.0 - 20000.0) / 45536.0).clamp(0.0, 1.0) / 2.0,
                        blen.max(300.0),
                    );
                }
            }
            self.sync_beat = sb;
        }
        self.shocks.retain(|s| now - s.0 < 1000.0);
        self.clicks.retain(|c| now - c.1 < 500.0);
        // cursor history; with input handling off (intro cover, exiting) stable's cursor follows the mouse but its buttons stay as they were
        // (an Exit click keeps it expanded)
        let keys = if gate {
            self.inputs.last().map_or(0, |i| i.keys)
        } else {
            raw
        };
        self.inputs.push(Input {
            t: now as i32,
            x: mouse.0,
            y: mouse.1,
            keys,
        });
        let cut = self.inputs.partition_point(|i| (i.t as f64) < now - 700.0);
        self.inputs.drain(..cut.saturating_sub(1));
        (sounds, action)
    }

    /// Fade-out progress once Exit was chosen (0..1).
    /// ppy logo tint and scale. Hover: tint → (255,179,59) over 100 ms from the current one; scale keyframes
    /// 1 → 1.15 (0–180, out) → 1.05 (–360, in) → 1.1 (–540, out) → 1.07 (–720, in) → 1.085 (–900, out). Leave:
    /// tint → white over 400, scale 1.085 → 1 over 600 (out).
    fn ppy_look(&self, now: f64) -> ([f32; 3], f32) {
        let (on, since, from) = self.ppy;
        if since == f64::MIN {
            return ([255.0; 3], 1.0);
        }
        let t = now - since;
        let lerp = |a: [f32; 3], b: [f32; 3], k: f32| {
            std::array::from_fn(|i| a[i] + (b[i] - a[i]) * k.clamp(0.0, 1.0))
        };
        if !on {
            return (
                lerp(from, [255.0; 3], (t / 400.0) as f32),
                1.085 - 0.085 * ease_out((t / 600.0) as f32),
            );
        }
        let tint = lerp(from, [255.0, 179.0, 59.0], (t / 100.0) as f32);
        let keys = [1.0, 1.15, 1.05, 1.1, 1.07, 1.085];
        let seg = ((t / 180.0) as usize).min(4);
        let k = (((t - seg as f64 * 180.0) / 180.0).clamp(0.0, 1.0)) as f32;
        let e = if seg.is_multiple_of(2) {
            ease_out(k)
        } else {
            k * k
        };
        (
            tint,
            if t >= 900.0 {
                1.085
            } else {
                keys[seg] + (keys[seg + 1] - keys[seg]) * e
            },
        )
    }

    /// tooltip of the hovered music control
    pub fn tooltip(&self) -> Option<&'static str> {
        self.music.tooltip()
    }

    /// Show the now-playing banner for `text` (a new track); during the intro it waits for the cover to lift.
    pub fn now_playing(&mut self, text: String, now: f64) {
        let at = self.intro.map_or(now, |i| now.max(i + self.lift_ms()));
        self.music.now_playing(text, at);
    }

    /// PermanentSongInfo from the config
    pub fn set_permanent_info(&mut self, on: bool) {
        self.music.permanent = on
    }

    /// The exit sequence (mode change to Exit, hooked): buttons collapse, "seeya", the outro starts.
    fn start_exit(&mut self, now: f64, sounds: &mut Vec<&'static str>) {
        if self.exit_at.is_none() {
            self.exit_at = Some(now);
            self.start_collapse(now, None);
            sounds.push("!seeya")
        }
    }

    /// Exit confirmed (the prompt's "Let's do it!"); returns the sounds to play.
    pub fn exit(&mut self, now: f64) -> Vec<&'static str> {
        let mut s = vec![];
        self.start_exit(now, &mut s);
        s
    }

    pub fn exit_progress(&self, now: f64) -> Option<f32> {
        self.exit_at
            .map(|t| ((now - t) / OUTRO_MS).clamp(0.0, 1.0) as f32)
    }

    pub fn render(&self, now: f64, size: (usize, usize), sprites: &Sprites) -> Vec<u32> {
        self.draw(now, size, sprites).raster()
    }

    /// Draw list for the frame (execute with `Canvas::raster` or the GPU backend).
    pub fn draw(&self, now: f64, (w, h): (usize, usize), sprites: &Sprites) -> Canvas {
        let ratio = h as f32 / 480.0;
        let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
        let mut cv = Canvas::new(w, h, 0);
        // background: cover-fit the JPEG
        let bg = &self.sp.bg;
        // background parallax: a third of the menu's (/180), scaled 1.01 so the edges stay covered (before its gate: offset 0, scale 1)
        let (bpar, bs) = match self.bg_parallax(now, self.prev_mouse, (w, h)) {
            Some(p) => (p, 1.01),
            None => ((0.0, 0.0), 1.0),
        };
        // (NXUI: enlarged a little more, see `nxui::bg_zoom`)
        let bs = bs * crate::extras::nxui::bg_zoom(w as f32, h as f32);
        // Triangles Reloaded: pinched (a reverse fisheye) as the logo hits
        let pinch = self
            .flash_ms(now)
            .filter(|&t| self.reloaded() && crate::extras::intro_triangles::bg_pinch(t) > 0.0);
        // sprites draw as colour·(1 − darkness), not at all at ≥ 0.99
        if self.bg_dark < 0.99 {
            let out = self
                .bg_out
                .iter()
                .map(|(img, t, a0)| (img, a0 * (1.0 - ((now - t) / 250.0).clamp(0.0, 1.0) as f32)));
            // depth 0.8 − time/1e7, drawn in ascending depth order: the newest background is at the back, so the
            // visible crossfade is the old one fading out over it
            for (bg, alpha) in [(bg, self.bg_alpha(now))]
                .into_iter()
                .chain(out.rev())
                .filter(|b| b.1 > 0.0)
            {
                let s = (w as f32 / bg.w as f32).max(h as f32 / bg.h as f32);
                let (bx, by, bw, bh) = (
                    cx - bpar.0 / 3.0,
                    cy - bpar.1 / 3.0,
                    bg.w as f32 * s * bs,
                    bg.h as f32 * s * bs,
                );
                if let Some(t) = pinch {
                    // with the drop's motion blur: copies over the last shutter (none before the hit), each at 1/(i + 1) to average
                    use crate::extras::intro_triangles::{
                        bg_pinch, draw_pinched, DROP_BLUR_SAMPLES as N, DROP_SHUTTER_MS,
                    };
                    for i in 0..N {
                        let ti =
                            (t - DROP_SHUTTER_MS * (N - 1 - i) as f64 / (N - 1) as f64).max(0.0);
                        draw_pinched(
                            &mut cv,
                            bg,
                            (bx, by, bw, bh),
                            [1.0 - self.bg_dark; 3],
                            alpha / (i + 1) as f32,
                            bg_pinch(ti),
                        );
                    }
                    continue;
                }
                cv.cmds.push(Cmd::Sprite {
                    img: bg.clone(),
                    cx: bx,
                    cy: by,
                    w: bw,
                    h: bh,
                    ang: 0.0,
                    uv: [0.0, 0.0, 1.0, 1.0],
                    tint: [1.0 - self.bg_dark; 3],
                    alpha,
                    additive: false,
                });
            }
        }
        cv.backdrop = Some(bg.clone());
        // the logo / button layer's parallax (none during the intro stage); the welcome text and cover are in the intro layer, which has none
        let par = self.parallax(now, self.prev_mouse, (w, h));
        let (scx, scy) = (cx, cy);
        let (cx, cy) = (cx - par.0, cy - par.1);
        let lx = self.logo_x_at(now);
        let (lcx, lcy) = (cx + lx * ratio, cy);
        let pop = self.pop;
        // Scale = OutQuad(v) from 1.05 + pop to 1 + pop (= easing 4, quad out)
        let logo_s = 1.05 + pop - 0.05 * ease_out(self.v);
        // edge flashes
        if let Some(f) = &self.sp.flash {
            for (side, &(t0, lvl, dur)) in self.flashes.iter().enumerate() {
                let a = flash_alpha((t0, lvl, dur), now);
                if a <= 0.001 {
                    continue;
                }
                let fw = f.img.w as f32 / f.scale as f32 * 0.625 * ratio;
                // the flashes ignore the layer's parallax offset
                let (px, flip) = if side == 0 {
                    (fw / 2.0, true)
                } else {
                    (w as f32 - fw / 2.0, false)
                };
                // Y scale 4 so the 192 px tall image covers the screen height
                stretch(
                    &mut cv,
                    &f.img,
                    px,
                    h as f32 / 2.0,
                    fw,
                    h as f32,
                    flip,
                    a,
                    true,
                );
            }
        }
        // beat shockwaves: back layer at depth 0.2, i.e. under the visualiser, buttons and logo
        // alpha 0.1 · level, FadeOut(1000); Scale from the logo's scale at the beat to 1.4× over 1000 ms (easing 1), at the logo's position then
        for &(t0, a, s, slx) in &self.shocks {
            let f = ((now - t0) / 1000.0) as f32;
            blit_mode(
                &mut cv,
                &self.sp.shock,
                cx + slx * ratio,
                cy,
                ratio,
                0.625 * s * (1.0 + 0.4 * ease_out(f)),
                (255, 255, 255),
                a * (1.0 - f),
                true,
            );
        }
        // kiai stars (depth 1, above the other back-layer sprites), additive, parallax like the rest of the layer
        if let Some(star) = &self.sp.star {
            for st in self.stars.iter().filter(|st| now >= st.t0) {
                let e = ease_out(((now - st.t0) / (st.t1 - st.t0)) as f32);
                let (sc, rot) = (1.0 + (st.s1 - 1.0) * e, st.r0 + (st.r1 - st.r0) * e);
                crate::skinned::sprite(
                    &mut cv,
                    star,
                    st.x * ratio - par.0,
                    st.y * ratio - par.1,
                    ratio,
                    0.625 * sc,
                    rot,
                    (255, 255, 255),
                    1.0 - e,
                    true,
                );
            }
        }
        for &(i, t0, dx) in &self.clicks {
            let s = &self.sp.buttons[i].3;
            let (bw, bh) = (
                s.img.w as f32 / s.scale as f32 * 0.625 * ratio,
                s.img.h as f32 / s.scale as f32 * 0.625 * ratio,
            );
            let (px, py) = (
                cx + (-100.0 + dx) * ratio + bw / 2.0,
                cy + self.sp.buttons[i].2 * ratio + bh / 2.0,
            );
            blit_mode(
                &mut cv,
                s,
                px,
                py,
                ratio,
                0.625,
                (0, 78, 165),
                0.6 * (1.0 - ((now - t0) / 500.0).clamp(0.0, 1.0) as f32),
                true,
            );
        }
        let it = self.intro_t(now);
        // draw order: during the intro the logo layer, then the black cover + welcome text, then the visualiser (above the cover);
        // afterwards the visualiser, then the logo layer
        // one of lazer's intros, while its sequence runs; with those the visualiser goes behind the logo as soon as the menu shows
        let triangles = self
            .lazer_lift()
            .zip(it)
            .filter(|&(l, t)| t < l)
            .map(|x| x.1);
        let early = if self.lazer_lift().is_some() {
            triangles.is_some()
        } else {
            self.stage(now) < 100.0
        };
        // after the Welcome sequence the background and logo come in from black over 200 ms, the visualiser between them at full
        // shortcut: lazer fades only those two; here the shockwaves, flashes and stars behind the cover too
        let shown = it
            .filter(|_| !early && self.welcome_intro.is_some())
            .map_or(1.0, |t| {
                ((t - crate::extras::intro_welcome::LIFT_MS)
                    / crate::extras::intro_welcome::FADE_MS)
                    .clamp(0.0, 1.0) as f32
            });
        if shown < 1.0 {
            cv.rect(0.0, 0.0, w as f32, h as f32, [0.0; 3], 1.0 - shown, false)
        }
        // the bars' colour: skin.ini MenuGlow on a non-Default skin (supporters only, `extras::supporter_skin`), else (128,128,160)
        let glow = if sprites.default_skin || !crate::extras::supporter_skin() {
            None
        } else {
            sprites.ini.colour("MenuGlow")
        }
        .unwrap_or((128, 128, 160));
        let bars = cv.cmds.len();
        if !early {
            self.draw_bars(&mut cv, lcx, lcy, ratio, lx, pop, it, now, glow)
        }
        let logo = cv.cmds.len();
        self.draw_logo_layer(&mut cv, now, cx, cy, lcx, lcy, ratio, logo_s);
        cv.cookie = logo..cv.cmds.len();
        // Triangles Reloaded: it slammed down too far, and bounces back
        if let Some(t) = self.flash_ms(now).filter(|_| self.reloaded()) {
            crate::draw::zoom_shift(
                &mut cv,
                bars..,
                crate::extras::intro_triangles::bounce(t),
                (lcx, lcy),
                (0.0, 0.0),
            )
        }
        // and sends a shockwave out, over the splash like the cookie
        if let Some((k, a)) = self
            .flash_ms(now)
            .filter(|_| self.reloaded())
            .and_then(crate::extras::intro_triangles::wave)
        {
            blit_mode(
                &mut cv,
                &self.sp.shock,
                lcx,
                lcy,
                ratio,
                0.625 * logo_s * k,
                (255, 255, 255),
                a,
                true,
            );
            cv.cookie.end = cv.cmds.len();
        }
        // (darkened, not faded: the bars' roots must not show through it)
        if shown < 1.0 {
            for c in &mut cv.cmds[logo..] {
                crate::ranking::darken(c, shown)
            }
        }
        // a lazer intro: the alpha of everything drawn over the cover during its sequence
        let appear = self.intro_appear(now);
        // Triangles Reloaded's logo drops: the background already shows around it (the caller's splash over that, under the logo)
        let dropping = triangles.is_some_and(|t| t >= self.reveal_ms());
        // (its pulse with the music grows in on the way down, from none in the scene before to the menu's own as it lands)
        let drop_s = 1.05
            + (logo_s - 1.05)
                * triangles.map_or(1.0, |t| crate::extras::intro_triangles::arrival(t).2);
        if let Some(t) = triangles {
            // black until the sequence ends; then the menu at once under the flash (Triangles), or fading in (Welcome, above)
            if !dropping {
                cv.rect(0.0, 0.0, w as f32, h as f32, [0.0; 3], 1.0, false)
            } else {
                cv.cmds.truncate(logo);
                let (k, ang, _) = crate::extras::intro_triangles::arrival(t);
                blit_rot(
                    &mut cv,
                    &self.sp.logo,
                    lcx,
                    lcy,
                    ratio,
                    0.625 * drop_s * k,
                    ang,
                    (0, 0, 0),
                    1.0,
                );
            }
            if !dropping {
                if let (Some(tr), false) = (&self.triangles, self.intro_held) {
                    tr.draw(&mut cv, t, (w, h))
                }
            } else {
                // motion blur: the drop drawn at `DROP_BLUR_SAMPLES` moments over the last `DROP_SHUTTER_MS` (never before it began),
                // each over the earlier ones at 1/(i + 1) so they average out
                use crate::extras::intro_triangles::{
                    arrival, DROP_BLUR_SAMPLES as N, DROP_SHUTTER_MS,
                };
                for i in 0..N {
                    let ti = (t - DROP_SHUTTER_MS * (N - 1 - i) as f64 / (N - 1) as f64)
                        .max(self.reveal_ms());
                    let drop_s = 1.05 + (logo_s - 1.05) * arrival(ti).2;
                    let from = cv.cmds.len();
                    if let (Some(tr), false) = (&self.triangles, self.intro_held) {
                        tr.draw(&mut cv, ti, (w, h))
                    }
                    // the logo's outline is as big as the cookie under it (1.05: the cookie's size without a beat)
                    crate::draw::zoom_shift(&mut cv, from.., drop_s / 1.05, (lcx, lcy), (0.0, 0.0));
                    let (k, ang, a) = arrival(ti);
                    if a > 0.0 {
                        blit_rot(
                            &mut cv,
                            &self.sp.logo,
                            lcx,
                            lcy,
                            ratio,
                            0.625 * drop_s * k,
                            ang,
                            (255, 255, 255),
                            a,
                        );
                        self.floating.draw(
                            &mut cv,
                            &self.sp.face,
                            lcx,
                            lcy,
                            ratio,
                            0.625 * drop_s * k,
                            ang,
                            a,
                        );
                    }
                    crate::draw::blur_sample_from(&mut cv, from, i, N);
                }
            }
            if dropping {
                cv.cookie = logo..cv.cmds.len()
            }
            if let (Some(wl), false) = (&self.welcome_intro, self.intro_held) {
                wl.draw(&mut cv, t, (w, h))
            }
        } else if let Some(t) = it.filter(|_| self.lazer_lift().is_none()) {
            // cover: FadeOut(240) and welcome_text FadeOut(120) from the first update past 2438 ms, a frame early
            let fade = |d: f64| {
                self.lift.map_or(1.0, |(at, lead)| {
                    (1.0 - ((now - at + lead) / (d + lead)).clamp(0.0, 1.0)) as f32
                })
            };
            if fade(240.0) > 0.0 {
                cv.rect(0.0, 0.0, w as f32, h as f32, [0.0; 3], fade(240.0), false)
            }
            if let Some(wt) = &self.sp.welcome {
                // scale 0.9 + 0.0008 per frame, vector scale Y 0 -> 1 (ease out) over 200..600 ms, alpha 0 -> 1 over 1800 ms
                // (a FadeIn from zero, linear)
                // the growth stops when the cover lifts (the intro stage counter is no longer negative)
                let sc = 0.9 + 0.0008 * (t.min(COVER_OFF) / (1000.0 / 60.0)) as f32;
                let sy = ease_out(((t - 200.0) / 400.0) as f32);
                let k = ratio * 0.625 * sc / wt.scale as f32;
                let a = ((t + self.intro_lead) / (1800.0 + self.intro_lead)).clamp(0.0, 1.0) as f32
                    * fade(120.0);
                if sy > 0.0 && a > 0.0 {
                    cv.cmds.push(Cmd::Sprite {
                        img: wt.img.clone(),
                        cx: scx,
                        cy: scy,
                        w: wt.img.w as f32 * k,
                        h: wt.img.h as f32 * k * sy,
                        ang: 0.0,
                        uv: [0.0, 0.0, 1.0, 1.0],
                        tint: [1.0; 3],
                        alpha: a,
                        additive: false,
                    });
                }
            }
        }
        // (no visualiser over lazer's Triangles; over its Welcome sequence the menu's own, as over stable's intro)
        if early && (triangles.is_none() || self.welcome_intro.is_some()) {
            self.draw_bars(&mut cv, lcx, lcy, ratio, lx, pop, it, now, glow)
        }
        let over_cover = cv.cmds.len();
        let exit_fade = self.exit_progress(now).unwrap_or(0.0);
        // top / bottom bars: alpha 0 during the intro, FadeTo(0.4, 500) when the menu appears
        // (with lazer's Welcome intro they come in over its sequence, by `appear`)
        let bar_a = if self.welcome_intro.is_some() {
            if self.intro_held {
                0.0
            } else {
                0.4
            }
        } else {
            it.map_or(0.4, |t| {
                0.4 * ((t - self.lift_ms()) / 500.0).clamp(0.0, 1.0) as f32
            })
        };
        let layer = cv.cmds.len();
        cv.ui = layer..layer;
        // WidthScaled × 54 white pixels (past the right edge by under a unit)
        let bw = crate::width_scaled(w as f32 / ratio) * ratio;
        if crate::extras::nxui::on() {
            self.nxui_bars(&mut cv, bw, h as f32, ratio, bar_a);
        } else {
            cv.rect(0.0, 0.0, bw, 54.0 * ratio, [0.0; 3], bar_a, false);
            cv.rect(
                0.0,
                h as f32 - 54.0 * ratio,
                bw,
                h as f32,
                [0.0; 3],
                bar_a,
                false,
            );
        }
        // the ppy logo (`menu-copyright`) lives in the bars layer, drawn after the black cover, so it shows during the welcome sequence too
        // (not over lazer's Triangles intro, which shows nothing else)
        if let Some(c) = self
            .sp
            .copyright
            .as_ref()
            .filter(|_| triangles.is_none() || dropping || self.welcome_intro.is_some())
        {
            let (tint, s) = self.ppy_look(now);
            let (cw, ch) = (
                c.img.w as f32 / c.scale as f32 * 0.625 * ratio * s,
                c.img.h as f32 / c.scale as f32 * 0.625 * ratio * s,
            );
            // with a hover sprite: no tint; the image fades into the hover one as far as the tint has gone from white to its hover colour
            let (img, tint) = match &self.sp.copyright_hover {
                Some(hov) => (
                    self.sp
                        .credit_blend(&c.img, &hov.img, (255.0 - tint[2]) / (255.0 - 59.0)),
                    [255.0; 3],
                ),
                None => (c.img.clone(), tint),
            };
            cv.cmds.push(Cmd::Sprite {
                img,
                cx: 2.0 * ratio + cw / 2.0,
                cy: h as f32 - 2.0 * ratio - ch / 2.0,
                w: cw,
                h: ch,
                ang: 0.0,
                uv: [0.0, 0.0, 1.0, 1.0],
                tint: tint.map(|v| v / 255.0),
                alpha: 1.0,
                additive: false,
            });
        }
        for i in 0..2 {
            let (a, sc) = self.perm_look(i, now);
            if let (Some(((x, y), sp)), true) = (self.perm_place(i, (w, h)), a > 0.0) {
                let k = 0.625 * ratio * sc / sp.scale as f32;
                cv.cmds.push(Cmd::Sprite {
                    img: sp.img.clone(),
                    cx: x,
                    cy: y,
                    w: sp.img.w as f32 * k,
                    h: sp.img.h as f32 * k,
                    ang: 0.0,
                    uv: [0.0, 0.0, 1.0, 1.0],
                    tint: [1.0; 3],
                    alpha: a,
                    additive: false,
                });
            }
        }
        if let Some((bg, over)) = self.sp.direct.as_ref().filter(|_| !self.nxui_no_tab) {
            let (a, oa) = self.direct_alpha(now);
            for (s, a) in [(bg, a), (over, oa)] {
                let (tw, th) = (
                    s.img.w as f32 / s.scale as f32 * 0.625 * ratio,
                    s.img.h as f32 / s.scale as f32 * 0.625 * ratio,
                );
                if a > 0.0 {
                    cv.cmds.push(Cmd::Sprite {
                        img: s.img.clone(),
                        cx: w as f32 - tw / 2.0,
                        cy: h as f32 / 2.0,
                        w: tw,
                        h: th,
                        ang: 0.0,
                        uv: [0.0, 0.0, 1.0, 1.0],
                        tint: [1.0; 3],
                        alpha: a,
                        additive: false,
                    })
                }
            }
        }
        self.draw_tip(&mut cv, now, (w, h), ratio);
        // online menu images (depth 0.99, over the tip), their click flashes (depth 1) on top
        for b in &self.banners {
            draw_banner(&mut cv, b, now, (w, h), false)
        }
        for b in &self.banner_flashes {
            draw_banner(&mut cv, b, now, (w, h), true)
        }
        self.draw_info(&mut cv, now, ratio);
        fade_from(&mut cv, layer, self.ui_a);
        // (the music controls and user panel stay out until the cover lifts, except with the Welcome intro, where they fade in over it)
        if it.is_some_and(|t| t < self.reveal_ms()) && self.welcome_intro.is_none() {
            if appear < 1.0 {
                fade_from(&mut cv, over_cover, appear)
            }
            return cv;
        }
        let layer = cv.cmds.len();
        self.music.draw(&mut cv, now, ratio, self.progress);
        let user = cv.cmds.len();
        self.sp.user.draw(&mut cv, now, ratio);
        if !self.music_over_dialog {
            crate::draw::fade_from_range(&mut cv, layer, user, self.ui_a)
        }
        fade_from(&mut cv, user, self.ui_a);
        if let Some(f) = self.flake() {
            self.snow.draw(&mut cv, f, ratio, now)
        }
        if appear < 1.0 {
            fade_from(&mut cv, over_cover, appear)
        }
        // Triangles Reloaded: the flash over the whole menu, behind the cookie
        if let Some(t) = self
            .flash_ms(now)
            .filter(|&t| self.reloaded() && t < crate::extras::intro_triangles::FLASH_MS)
        {
            cv.cmds.push(Cmd::Dodge {
                rgb: [255.0; 3],
                alpha: crate::extras::intro_triangles::BG_FLASH
                    * crate::extras::intro_triangles::flash_alpha(t),
            });
            crate::extras::intro_triangles::cookie_on_top(&mut cv);
            // (white at most, as Triangles' flash)
            cv.sdr = true;
        }
        cv.ui.end = cv.cmds.len();
        // the cursor is hidden once exiting
        draw_cursor_fading(
            &mut cv,
            sprites,
            &self.inputs,
            now as i32,
            ratio,
            |x, y| (x, y),
            self.cursor_a,
            f64::NEG_INFINITY..self.cursor_gone,
        );
        if exit_fade > 0.0 {
            shade(&mut cv, 0, h, exit_fade)
        }
        cv
    }

    /// ms since Triangles' game-wide flash, or Triangles Reloaded's splash, started, for the caller to draw it over everything but the cursor.
    pub fn reveal_since(&self, now: f64) -> Option<f64> {
        self.intro
            .filter(|_| self.triangles.is_some())
            .map(|i| now - i - self.reveal_ms())
            .filter(|&t| t >= 0.0)
    }

    /// ms since the menu appeared after Triangles.
    fn flash_ms(&self, now: f64) -> Option<f64> {
        self.intro
            .filter(|_| self.triangles.is_some())
            .map(|i| now - i - self.lift_ms())
            .filter(|&t| t >= 0.0)
    }

    /// Only the title screen's cookie, centred, as `draw` animates it (beat bounce, ghost logo, shockwaves, the spectrum bars): no
    /// background, bars, buttons, texts or cursor (the video export's intro card).
    pub fn draw_logo(&self, now: f64, (w, h): (usize, usize), sprites: &Sprites) -> Canvas {
        let ratio = h as f32 / 480.0;
        let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
        let mut cv = Canvas::new(w, h, 0);
        let (lx, pop) = (self.logo_x_at(now), self.pop);
        let logo_s = 1.05 + pop - 0.05 * ease_out(self.v);
        for &(t0, a, s, slx) in &self.shocks {
            let f = ((now - t0) / 1000.0) as f32;
            blit_mode(
                &mut cv,
                &self.sp.shock,
                cx + slx * ratio,
                cy,
                ratio,
                0.625 * s * (1.0 + 0.4 * ease_out(f)),
                (255, 255, 255),
                a * (1.0 - f),
                true,
            );
        }
        let glow = if sprites.default_skin || !crate::extras::supporter_skin() {
            None
        } else {
            sprites.ini.colour("MenuGlow")
        }
        .unwrap_or((128, 128, 160));
        self.draw_bars(
            &mut cv,
            cx + lx * ratio,
            cy,
            ratio,
            lx,
            pop,
            None,
            now,
            glow,
        );
        self.draw_logo_layer(&mut cv, now, cx, cy, cx + lx * ratio, cy, ratio, logo_s);
        cv
    }

    /// The music controls again, over a dialog that draws them on top of itself (the Jump To window), under the cursor.
    pub fn draw_music_over(&self, cv: &mut Canvas, now: f64) {
        let cursor = cv.cmds.split_off(cv.cursor.unwrap_or(cv.cmds.len()));
        self.music.draw(cv, now, cv.h as f32 / 480.0, self.progress);
        cv.cursor = Some(cv.cmds.len());
        cv.cmds.extend(cursor);
    }

    /// General information: pSpriteText 14 pt at (210, 0) TopLeft, white, in the bars layer.
    fn draw_info(&self, cv: &mut Canvas, now: f64, ratio: f32) {
        let a = self.info_alpha(now);
        if a <= 0.0 {
            return;
        }
        // pt = size · H/768, px = pt · 4/3; Aller Light from 20 pt
        let pt = 14.0 * cv.h as f32 / 768.0;
        let light = (pt >= 20.0) as usize;
        let (Some(text), Some(font)) = (self.info_text(now), self.sp.fonts[light].as_ref()) else {
            return;
        };
        let mut cache = self.info_img.borrow_mut();
        if cache.as_ref().is_none_or(|c| c.0 != text || c.1 != cv.h) {
            // white text: shadow effect
            let img = crate::select::gdi_text(font, &text, pt * 4.0 / 3.0, true).map(Arc::new);
            *cache = Some((text, cv.h, img));
        }
        let Some(img) = &cache.as_ref().unwrap().2 else {
            return;
        };
        let (iw, ih) = (img.w as f32, img.h as f32);
        cv.cmds.push(Cmd::Sprite {
            img: img.clone(),
            cx: (210.0 * ratio).round() + iw / 2.0,
            cy: ih / 2.0,
            w: iw,
            h: ih,
            ang: 0.0,
            uv: [0.0, 0.0, 1.0, 1.0],
            tint: [1.0; 3],
            alpha: a,
            additive: false,
        });
    }

    /// Menu tip: pSpriteText 16, field 13 (bottom centre) at (0, 52), TopCentre, centred in a box the screen's
    /// width wide, white, in the bars layer. Fade 0 → 1 over [load + 2558, +1000], 1 → 0 over [load + 14558, +500] (= 2558
    /// whether or not the intro plays).
    fn tip_alpha(&self, now: f64) -> f32 {
        if let Some((t, d, a)) = self.tip_out {
            return a * (1.0 - ((now - t) / d).clamp(0.0, 1.0)) as f32;
        }
        let Some((_, at)) = &self.tip else { return 0.0 };
        // (one of lazer's intros: not before its sequence ends, however late that started)
        let from = self
            .lazer_lift()
            .zip(self.intro)
            .map_or(f64::MIN, |(lift, i)| i + lift)
            .max(at + INTRO_MS);
        let t = now - from;
        ((t / 1000.0).clamp(0.0, 1.0) - ((t - 12000.0) / 500.0).clamp(0.0, 1.0)) as f32
    }

    fn draw_tip(&self, cv: &mut Canvas, now: f64, (w, h): (usize, usize), ratio: f32) {
        let Some((text, _)) = &self.tip else { return };
        let a = self.tip_alpha(now);
        if a <= 0.0 {
            return;
        }
        let mut cache = self.tip_lines.borrow_mut();
        if cache.as_ref().is_none_or(|c| c.0 != (w, h)) {
            // pSpriteText: pt = size · H/768, px = pt · 4/3; Aller Light from 20 pt; word-wrapped to the screen width
            let pt = 16.0 * h as f32 / 768.0;
            let lines = self.sp.fonts[(pt >= 20.0) as usize]
                .as_ref()
                .map_or(vec![], |f| {
                    let px = pt * 4.0 / 3.0;
                    let wid = |s: &str| crate::select::gdi_width(f, s, px);
                    let mut out: Vec<String> = vec![];
                    for word in text.split(' ') {
                        match out.last_mut() {
                            Some(l) if wid(&format!("{l} {word}")) <= w as f32 => {
                                l.push(' ');
                                l.push_str(word)
                            }
                            _ => out.push(word.to_string()),
                        }
                    }
                    out.iter()
                        .filter_map(|l| crate::select::text_image(f, l, px).map(Arc::new))
                        .collect()
                });
            *cache = Some(((w, h), lines));
        }
        let mut y = h as f32 - 52.0 * ratio;
        for img in &cache.as_ref().unwrap().1 {
            let (iw, ih) = (img.w as f32, img.h as f32);
            cv.cmds.push(Cmd::Sprite {
                img: img.clone(),
                cx: ((w as f32 - iw) / 2.0).round() + iw / 2.0,
                cy: y.round() + ih / 2.0,
                w: iw,
                h: ih,
                ang: 0.0,
                uv: [0.0, 0.0, 1.0, 1.0],
                tint: [1.0; 3],
                alpha: a,
                additive: false,
            });
            y += ih;
        }
    }

    /// stable's `MenuVisualisation.updateVisualisation` for one frame of `elapsed` ms (none above 1 s): the frame is cut at every 10 ms
    /// column boundary; each piece raises every bar to 3 × its bin (read 50 bins further on after each boundary) and decays it by
    /// 0.95 per 16.67 ms; a bar under 0.01 is reset to 0.
    fn step_bars(&mut self, mut elapsed: f64) {
        if elapsed > 1000.0 {
            return;
        }
        while elapsed > 0.0 {
            self.off_acc += elapsed;
            let over = (self.off_acc - 10.0).max(0.0);
            elapsed -= over;
            let d = 0.949999988079071f64.powf(elapsed / (1000.0 / 60.0));
            for i in (0..BARS).rev() {
                let b = BARS - i - 1;
                let x = (self.bars[b].max(self.data[(i + self.fft_off) % BARS] * 3.0) as f64 * d)
                    as f32;
                self.bars[b] = if x < 0.01 { 0.0 } else { x };
            }
            if over == 0.0 {
                break;
            }
            self.off_acc = 0.0;
            self.fft_off = (self.fft_off + 50) % BARS;
            elapsed = over;
        }
    }

    /// Spectrum bars: 1024 `menu-vis` sprites, CentreLeft at the logo edge, rotated outwards, vector scale (level, 0.5), additive, (0,114,255) fading to `glow`.
    #[allow(clippy::too_many_arguments)]
    fn draw_bars(
        &self,
        cv: &mut Canvas,
        lcx: f32,
        lcy: f32,
        ratio: f32,
        lx: f32,
        pop: f32,
        it: Option<f64>,
        now: f64,
        glow: (u8, u8, u8),
    ) {
        // bars are created (0,114,255); the menu fades them to `glow` over 200 ms when it loads, or on the intro's cover lift
        let g = ((now - self.vis_grey_at) / 200.0).clamp(0.0, 1.0) as f32;
        let (from, to) = ([0.0, 114.0, 255.0], [glow.0, glow.1, glow.2].map(f32::from));
        let rgb: [f32; 3] = std::array::from_fn(|k| (from[k] + (to[k] - from[k]) * g) / 255.0);
        // alpha 0.2 * t / 2558 during the intro stage, (1 - x / -120 * 0.7) * 0.7 after (kiai-less); radius +8 while covered
        // (the intro alpha runs on game time, not the intro's)
        // (with lazer's Welcome intro: its usual alpha, coming in by that sequence's fade alone)
        let base_a = if self.stage(now) < 100.0 && self.welcome_intro.is_none() {
            0.2 * ((now - self.game_start) / INTRO_MS) as f32
        } else {
            self.intro_appear(now) * (1.0 - lx / -120.0 * 0.7) * if self.kiai { 1.0 } else { 0.7 }
        };
        // InQuad(1 - v) from 1.05 + pop to 1.08 + pop (= easing 3)
        let r = (1.05 + 0.03 * (1.0 - self.v).powi(2) + pop) * 150.0
            + if it.is_some_and(|t| t < self.lift_ms()) {
                8.0
            } else {
                0.0
            };
        // the centre is only taken over when the radius changes (stable moves the bars in the radius setter alone)
        // the bars' centre is WidthScaled / 2 (the logo's is the real width's middle)
        let (sx, sy) = (
            crate::half_width_scaled(cv.w as f32 / ratio) * ratio,
            cv.h as f32 / 2.0,
        );
        if r != self.bar_place.get().0 {
            self.bar_place
                .set((r, (lcx - sx) / ratio, (lcy - sy) / ratio))
        }
        let (_, ox, oy) = self.bar_place.get();
        let (lcx, lcy, radius) = (sx + ox * ratio, sy + oy * ratio, r * ratio);
        let vis = self.sp.vis.as_ref();
        for (i, &lv) in self.bars.iter().enumerate() {
            if lv < 0.01 {
                continue;
            }
            let a = (base_a * 0.4 * ((lv - 0.04) / 0.08).clamp(0.0, 1.0)).max(0.0);
            if a <= 0.0 {
                continue;
            }
            let ang = std::f32::consts::TAU * (0.4 + i as f32 / BARS as f32 * 4.0);
            let (c, s) = (ang.cos(), ang.sin());
            // osmium's own: a replaced logo's bars start at its edge (where stable's sit against its cookie), turning with it
            let radius = self.sp.outline.as_ref().map_or(radius, |o| {
                radius * outline_at(o, ang - self.rot) / COOKIE_EDGE
            });
            let (x0, y0) = (lcx + c * radius, lcy + s * radius);
            match vis {
                Some(v) => {
                    let k = ratio * 0.625 / v.scale as f32;
                    let (bw, bh) = (v.img.w as f32 * k * lv, v.img.h as f32 * k * 0.5);
                    cv.cmds.push(Cmd::Sprite {
                        img: v.img.clone(),
                        cx: x0 + c * bw / 2.0,
                        cy: y0 + s * bw / 2.0,
                        w: bw,
                        h: bh,
                        ang,
                        uv: [0.0, 0.0, 1.0, 1.0],
                        tint: rgb,
                        alpha: a,
                        additive: true,
                    });
                }
                None => {
                    let len = lv * 115.0 * 0.625 * ratio;
                    line_add(
                        cv,
                        x0,
                        y0,
                        x0 + c * len,
                        y0 + s * len,
                        rgb.map(|c| (c * 255.0).round() as u8).into(),
                        a,
                    )
                }
            }
        }
    }

    /// Buttons, shockwaves and the logo.
    #[allow(clippy::too_many_arguments)]
    fn draw_logo_layer(
        &self,
        cv: &mut Canvas,
        now: f64,
        cx: f32,
        cy: f32,
        lcx: f32,
        lcy: f32,
        ratio: f32,
        logo_s: f32,
    ) {
        // buttons (behind the logo)
        for i in 0..self.btn.len() {
            let (a, ox) = self.btn_state(i, now);
            if a <= 0.0 {
                continue;
            }
            let (_, _, y, s, over) = &self.sp.buttons[i];
            let hov = &self.hover[i];
            let (bw, bh) = (
                s.img.w as f32 / s.scale as f32 * 0.625 * ratio,
                s.img.h as f32 / s.scale as f32 * 0.625 * ratio,
            );
            let x0 = cx + (-100.0 + ox + hov.dx(now)) * ratio;
            let (px, py) = (x0 + bw / 2.0, cy + y * ratio + bh / 2.0);
            let turn = if self.collapse.is_some() {
                0.0
            } else {
                self.turn(i, now)
            };
            if turn != 0.0 {
                // the hinge is just behind the cookie's edge (its innermost point over the button's height), so everything
                // left of it stays hidden and only the part that comes out turns; the logo's own outline when it's replaced
                let lw =
                    self.sp.logo.img.w as f32 / self.sp.logo.scale as f32 * 0.625 * logo_s * ratio;
                let dy = ((py - lcy).abs() + bh / 2.0).copysign(py - lcy);
                let edge = |e: f32| {
                    let r = e * lw;
                    lcx + (r * r - dy.abs().min(r) * dy.abs().min(r)).sqrt()
                };
                let mut hinge = edge(COOKIE_EDGE);
                if let Some(o) = &self.sp.outline {
                    hinge = edge(outline_at(o, dy.atan2(hinge - lcx) - self.rot))
                }
                for (sp, k) in [(s, a), (over, a * hov.over_a(now))] {
                    turned(cv, sp, x0, hinge, py, ratio, turn, k)
                }
                continue;
            }
            // the `-over` sprite (depth 0.81) is drawn over the normal one, which stays at full alpha
            blit(cv, s, px, py, ratio, 0.625, (255, 255, 255), a);
            blit(
                cv,
                over,
                px,
                py,
                ratio,
                0.625,
                (255, 255, 255),
                a * hov.over_a(now),
            );
        }
        // logo (the shockwaves are in the back layer, see `draw`)
        let logo_a = self.logo_a.max(0.0);
        let rot = self.rot + self.nxui_lean(now);
        blit_rot(
            cv,
            &self.sp.logo,
            lcx,
            lcy,
            ratio,
            0.625 * logo_s,
            rot,
            (255, 255, 255),
            logo_a,
        );
        self.floating.draw(
            cv,
            &self.sp.face,
            lcx,
            lcy,
            ratio,
            0.625 * logo_s,
            rot,
            logo_a,
        );
        // ghost logo (second `menu-osu`, depth 0.981 above the logo): fades out and grows as the beat value v rises,
        // alpha OutQuad(v) from 0.4 (0.1 in kiai) to 0 times the smoothed level, scale OutQuad(v) from 1.05 + pop to 1.08 + pop, additive in kiai.
        // Its alpha is set absolutely every frame, so the exit fade does not apply (the rotation does).
        let e = ease_out(self.v);
        let ga = if self.kiai { 0.1 } else { 0.4 } * (1.0 - e) * self.ghost_level;
        let gs = 1.05 + self.pop + 0.03 * e;
        // (MyPcSucks: bypassed)
        if !self.my_pc_sucks
            && !self.floating.draw_copy(
                cv,
                &self.sp.face,
                lcx,
                lcy,
                ratio,
                0.625 * gs,
                rot,
                ga,
                self.kiai,
            )
        {
            crate::skinned::sprite(
                cv,
                &self.sp.logo,
                lcx,
                lcy,
                ratio,
                0.625 * gs,
                rot,
                (255, 255, 255),
                ga,
                self.kiai,
            )
        }
        // Triangles Reloaded: the logo's own flash
        if let Some((white, t)) = self
            .white_logo
            .as_ref()
            .zip(self.flash_ms(now))
            .filter(|x| x.1 < crate::extras::intro_triangles::FLASH_MS)
        {
            crate::skinned::sprite(
                cv,
                white,
                lcx,
                lcy,
                ratio,
                0.625 * logo_s,
                rot,
                (255, 255, 255),
                crate::extras::intro_triangles::flash_alpha(t) * logo_a,
                false,
            )
        }
    }
}

/// `img` stretched to `dw` x `dh` px centred at (cx, cy), optionally mirrored horizontally.
fn stretch(
    cv: &mut Canvas,
    img: &Arc<Image>,
    cx: f32,
    cy: f32,
    dw: f32,
    dh: f32,
    mirror: bool,
    alpha: f32,
    additive: bool,
) {
    let uv = if mirror {
        [1.0, 0.0, 0.0, 1.0]
    } else {
        [0.0, 0.0, 1.0, 1.0]
    };
    cv.cmds.push(Cmd::Sprite {
        img: img.clone(),
        cx,
        cy,
        w: dw,
        h: dh,
        ang: 0.0,
        uv,
        tint: [1.0; 3],
        alpha,
        additive,
    });
}

/// 1 px additive line.
fn line_add(cv: &mut Canvas, x0: f32, y0: f32, x1: f32, y1: f32, rgb: (u8, u8, u8), a: f32) {
    let len = (x1 - x0).hypot(y1 - y0).max(1e-3);
    let (nx, ny) = (-(y1 - y0) / len * 0.5, (x1 - x0) / len * 0.5);
    let (p, q, r, s) = (
        (x0 + nx, y0 + ny),
        (x1 + nx, y1 + ny),
        (x1 - nx, y1 - ny),
        (x0 - nx, y0 - ny),
    );
    cv.cmds.push(Cmd::Tris {
        pts: vec![p, q, r, p, r, s],
        rgb: [rgb.0, rgb.1, rgb.2].map(f32::from),
        alpha: a,
        additive: true,
    });
}

/// Black overlay with alpha over rows `y0..y1`.
fn shade(cv: &mut Canvas, y0: usize, y1: usize, a: f32) {
    let w = cv.w as f32;
    cv.rect(0.0, y0 as f32, w, y1 as f32, [0.0; 3], a, false)
}

/// An edge flash's alpha at `now`: to its level over 64 ms, then out (easing 2, InQuad) until `dur`.
fn flash_alpha((t0, lvl, dur): (f64, f32, f64), now: f64) -> f32 {
    let t = now - t0;
    if t < 64.0 {
        lvl * (t / 64.0) as f32
    } else {
        let f = ((t - 64.0) / (dur - 64.0)).clamp(0.0, 1.0) as f32;
        lvl * (1.0 - f * f)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn intro_drop_is_the_kiai_start_nearest_the_preview() {
        let p = |time: f64, kiai: bool| osm_beatmap::TimingPoint {
            time,
            beat_length: 500.0,
            meter: 4,
            sample_set: 0,
            sample_index: 0,
            volume: 100,
            uninherited: true,
            effects: kiai as i32,
        };
        // kiai 1000..3000 (two points) and from 9000
        let pts = [
            p(0.0, false),
            p(1000.0, true),
            p(2000.0, true),
            p(3000.0, false),
            p(9000.0, true),
        ];
        assert_eq!(
            (
                super::intro_drop_ms(&pts, 2500.0),
                super::intro_drop_ms(&pts, 8000.0)
            ),
            (1000.0, 9000.0)
        );
        assert_eq!(super::intro_drop_ms(&pts[..1], 4200.0), 4200.0);
    }

    use super::*;

    #[test]
    fn music_list_is_every_difficulty_in_db_order() {
        let e = |n: &str| SongEntry {
            path: PathBuf::from(n),
            sort_title: String::new(),
            audio: true,
        };
        // the search's own spot in an unsorted list: probes "m" (< n), "b" (< n), "y" (> n) → before "y"
        let v = [e("z"), e("a"), e("m"), e("b"), e("y")];
        assert_eq!(binary_search_spot(&v, "n"), 4);
        assert_eq!(binary_search_spot(&v, "m"), 2);
        assert_eq!(binary_search_spot(&[], "x"), 0);
        let inst = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
        let Some(db) = std::fs::read(inst.join("osu!.db"))
            .ok()
            .and_then(|b| osm_db::parse_osu_db(&b).ok())
        else {
            return eprintln!("skip: no install");
        };
        let maps = scan_maps(&inst);
        let in_db: Vec<PathBuf> = db
            .beatmaps
            .iter()
            .map(|b| inst.join("Songs").join(&b.folder).join(&b.osu_file))
            .filter(|p| p.is_file())
            .collect();
        // the db's maps keep their order; more than one per set
        assert_eq!(
            maps.iter()
                .map(|m| m.path.clone())
                .filter(|p| in_db.contains(p))
                .collect::<Vec<_>>(),
            in_db
        );
        assert!(
            maps.len()
                > maps
                    .iter()
                    .map(|m| m.path.parent())
                    .collect::<std::collections::HashSet<_>>()
                    .len()
        );
    }

    #[test]
    fn skin_menu_background_replaces_the_builtin_one() {
        let inst = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
        let jpg =
            inst.join("Songs/1015169 Thaehan - Insert Coin/alien-arcade-background-1670977.jpg");
        if !jpg.exists() {
            return eprintln!("skip: no install");
        }
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let dir = std::env::temp_dir().join(format!("osm-skin-bg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::copy(&jpg, dir.join("Menu-Background.jpg")).unwrap();
        let want = osm_assets::decode_jpeg(&std::fs::read(&jpg).unwrap()).unwrap();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: Some(dir.clone()),
            builtin: &b,
            hires: true,
        };
        let got = (
            MenuSprites::load(&skin, &b, 1).unwrap().bg.w,
            MenuSprites::load(&skin, &b, 1).unwrap().bg.h,
        );
        // (supporters only in stable: with `LEGACY` set and no supporter signed in, the built-in one)
        if crate::extras::supporter_skin() {
            assert_eq!(got, (want.w, want.h))
        } else {
            assert_ne!(got.0, want.w)
        }
        std::fs::remove_dir_all(&dir).unwrap();
        // no file in the skin: the built-in background
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: Some(dir),
            builtin: &b,
            hires: true,
        };
        assert_ne!(MenuSprites::load(&skin, &b, 1).unwrap().bg.w, want.w);
    }

    /// With "osmium! branding" the beat's shockwave has the osmium! logo's shape; without it, stable's round one (under its own
    /// name: the cursor's click ripple falls back to the round one and stays round).
    #[test]
    fn shockwave_follows_the_logo() {
        let _turn = crate::extras::addons::TEST_TURN
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let root = std::env::temp_dir().join("osm_addons_shock");
        let width = || MenuSprites::load(&skin, &b, 1).unwrap().shock.img.w;
        crate::extras::addons::load(&root, &|_| None);
        assert_eq!(width(), 1100);
        crate::extras::addons::load(&root, &|k| (k == "Addon.osmium-logo").then(|| "0".into()));
        assert_eq!(width(), 1040);
        crate::extras::addons::load(&root, &|_| None);
    }

    /// With lazer's Welcome intro the bars show from early on in its sequence, and go behind the logo as soon as the menu appears.
    #[test]
    fn welcome_visualiser_shows_early_and_stays_behind_the_logo() {
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        if b.is_empty() {
            return eprintln!("skip: no assets");
        }
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: false,
        };
        let (sprites, size) = (Sprites::load(&skin).unwrap(), (640, 480));
        let mut m = Menu::new(MenuSprites::load(&skin, &b, 1).unwrap(), 0.0);
        // a 1 kHz tone swelling from silence, as the piano does
        let pcm = (0..44100 * 5 / 2)
            .flat_map(|i| {
                let t = i as f32 / 44100.0;
                [(t * 1000.0 * std::f32::consts::TAU).sin() * 0.65 * (t / 1.5).min(1.0).powi(2); 2]
            })
            .collect();
        m.welcome_intro = Some(crate::extras::intro_welcome::Welcome {
            text: (
                Arc::new(Image {
                    w: 1,
                    h: 1,
                    rgba: vec![255; 4],
                }),
                1.0,
            ),
            piano: Arc::new(osm_audio::Music::from_pcm(pcm)),
        });
        m.set_tip(Some("tip".into()), -1000.0);
        m.start_intro(0.0);
        let audio = Audio {
            track: None,
            song_ms: 0.0,
            playing: false,
            level: 1.0,
        };
        // the last bar and the last logo in the draw list
        let at = |m: &Menu, t: f64| {
            let (cv, vis, logo) = (
                m.draw(t, size, &sprites),
                m.sp.vis.as_ref().unwrap().img.clone(),
                m.sp.logo.img.clone(),
            );
            let last = |i: &Arc<Image>| {
                cv.cmds
                    .iter()
                    .rposition(|c| matches!(c, Cmd::Sprite { img, .. } if Arc::ptr_eq(img, i)))
            };
            (last(&vis), last(&logo))
        };
        let mut t = 0.0;
        while t < 2300.0 {
            t += 16.0;
            m.update(t, (40.0, 40.0), 0, &[], size, &audio, false);
            // (the menu tip waits for the menu)
            if t <= crate::extras::intro_welcome::LIFT_MS {
                assert_eq!(m.tip_alpha(t), 0.0, "tip at {t}")
            }
            if (300.0..316.0).contains(&t) {
                assert!(at(&m, t).0.is_some(), "no bars at {t}")
            }
            if t > crate::extras::intro_welcome::LIFT_MS {
                let (bar, logo) = at(&m, t);
                assert!(bar.is_some() && bar < logo, "{bar:?} {logo:?} at {t}")
            }
        }
        assert_eq!(
            m.tip_alpha(crate::extras::intro_welcome::LIFT_MS + 500.0),
            0.5
        );
    }

    #[test]
    fn permission_icons_pop_in_and_fade_out() {
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        if b.is_empty() {
            return eprintln!("skip: no assets");
        }
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: false,
        };
        let mut m = Menu::new(MenuSprites::load(&skin, &b, 1).unwrap(), 0.0);
        // the heart, due at 1000 while at alpha 0.6: as it was until then, then Fade 0 -> 1 over 200 and Scale 0.25 -> 1 over 1200
        m.perms[1] = (true, 1000.0, 0.6);
        assert_eq!(m.perm_look(1, 999.0), (0.6, 1.0));
        assert_eq!(m.perm_look(1, 1000.0), (0.0, 0.25));
        assert_eq!(m.perm_look(1, 1100.0).0, 0.5);
        // (the elastic overshoot: past 1 early on, settled at the end)
        assert!(m.perm_look(1, 1150.0).1 > 1.0);
        assert_eq!(m.perm_look(1, 2200.0), (1.0, 1.0));
        // lost: out over 100 ms from where it was
        m.perms[1] = (false, 3000.0, 1.0);
        assert_eq!(m.perm_look(1, 3050.0).0, 0.5);
        assert_eq!(m.perm_look(1, 3100.0).0, 0.0);
        // 20 units from the right edge, 30 from the bottom (the bat 50)
        assert_eq!(m.perm_place(1, (1280, 960)).unwrap().0, (1240.0, 900.0));
        assert_eq!(m.perm_place(0, (1280, 960)).unwrap().0, (1180.0, 900.0));
    }

    #[test]
    fn visualiser_columns_split_frames_at_10ms() {
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        if b.is_empty() {
            return eprintln!("skip: no assets");
        }
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let mut m = Menu::new(MenuSprites::load(&skin, &b, 1).unwrap(), 0.0);
        m.data = vec![0.0; BARS];
        m.data[0] = 1.0;
        m.step_bars(16.0);
        let d = |ms: f64| (3.0 * 0.949999988079071f64.powf(ms / (1000.0 / 60.0))) as f32;
        // bin 0 reaches bar 1023 through offset 0 over the first 10 ms (then decays over the other 6), then bar 49 through offset 50
        assert!(
            (m.bars[BARS - 1] - d(10.0) * (d(6.0) / 3.0)).abs() < 1e-5,
            "{}",
            m.bars[BARS - 1]
        );
        assert!((m.bars[49] - d(6.0)).abs() < 1e-5, "{}", m.bars[49]);
        assert_eq!((m.fft_off, m.off_acc), (50, 6.0));
        // a frame over a second is skipped
        m.step_bars(1500.0);
        assert_eq!(m.fft_off, 50);
    }

    #[test]
    fn online_image_hover_click_and_swap() {
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        if b.is_empty() {
            return eprintln!("skip: no assets");
        }
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let mut m = Menu::new(MenuSprites::load(&skin, &b, 1).unwrap(), 0.0);
        m.set_tip(Some("tip".into()), 0.0);
        // 1000x180 @2x at half scale: 312.5 x 56.25 units, bottom centre of a 640x480 window
        m.banner_in(
            Arc::new(Image {
                w: 1000,
                h: 180,
                rgba: vec![],
            }),
            0.5,
            Some("https://x".into()),
            5000.0,
        );
        assert_eq!((m.tip_alpha(5100.0), m.tip_alpha(5200.0)), (0.5, 0.0));
        assert!((m.banners[0].alpha(5500.0) - 0.5).abs() < 1e-6);
        let mut act = Action::None;
        // press on it, release within 10 units: a click, flashing its copy
        m.update_banners(
            6000.0,
            (320.0, 470.0),
            (320.0, 470.0),
            true,
            1,
            false,
            (640, 480),
            &mut act,
        );
        assert!(m.banner_hovered() && act == Action::None);
        m.update_banners(
            6010.0,
            (325.0, 470.0),
            (325.0, 470.0),
            false,
            0,
            false,
            (640, 480),
            &mut act,
        );
        assert_eq!(
            (act, m.banner_clicked(6010.0).as_deref()),
            (Action::Banner, Some("https://x"))
        );
        assert_eq!(m.banner_flashes.len(), 1);
        // hover grows it to 1.1x over 500 ms; outside the box no hover
        assert!((m.banners[0].scale_at(6600.0) - 0.55).abs() < 1e-6);
        m.update_banners(
            6600.0,
            (100.0, 470.0),
            (100.0, 470.0),
            false,
            0,
            false,
            (640, 480),
            &mut act,
        );
        assert!(!m.banner_hovered());
        // replaced: fades out over 500 ms, then dropped
        m.banner_out(7000.0);
        m.update_banners(
            7600.0,
            (0.0, 0.0),
            (0.0, 0.0),
            false,
            0,
            false,
            (640, 480),
            &mut act,
        );
        assert!(m.banners.is_empty() && m.banner_flashes.is_empty());
    }

    /// stable's cookie measures as the circle its bars sit on; osmium's hexagon is farthest at its corners (left / right, flat top).
    #[test]
    fn logo_outline_follows_the_edge() {
        let hex = logo_outline(
            &osm_assets::decode_png(include_bytes!("../assets/osmium-logo/menu-osu@2x.png"))
                .unwrap(),
        );
        let at = |deg: f32| outline_at(&hex, deg.to_radians());
        assert!(
            at(0.0) > at(30.0) + 0.03
                && (at(0.0) - at(60.0)).abs() < 0.005
                && (at(90.0) - at(30.0)).abs() < 0.005,
            "{} {} {}",
            at(0.0),
            at(30.0),
            at(90.0)
        );
        // stable's own cookie: no add-on's replacement (the add-on tests set them)
        let _turn = crate::extras::addons::TEST_TURN
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        osm_assets::clear_overrides();
        let res: Vec<Resources> = osm_assets::builtin();
        let Some(cookie) = res.iter().find_map(|r| r.image("menu-osu@2x")) else {
            return eprintln!("skip: no assets");
        };
        assert!(logo_outline(&cookie)
            .iter()
            .all(|e| (e - COOKIE_EDGE).abs() < 0.003));
    }

    #[test]
    fn visualiser_bars_move_only_when_the_radius_changes() {
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        if b.is_empty() {
            return eprintln!("skip: no assets");
        }
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let mut m = Menu::new(MenuSprites::load(&skin, &b, 1).unwrap(), 0.0);
        m.bars[0] = 1.0;
        let first_x = |m: &Menu, lcx: f32| {
            let mut cv = Canvas::new(800, 600, 0);
            m.draw_bars(
                &mut cv,
                lcx,
                300.0,
                1.0,
                0.0,
                0.0,
                None,
                1e6,
                (128, 128, 160),
            );
            match &cv.cmds[0] {
                Cmd::Sprite { cx, .. } => *cx,
                _ => panic!(),
            }
        };
        let x0 = first_x(&m, 400.0);
        // parallax moves the logo, the radius stays: the bars stay where they were
        assert_eq!(first_x(&m, 410.0), x0);
        // the radius changes: they jump to the new centre
        m.v = 0.5;
        assert!(first_x(&m, 410.0) > x0 + 5.0);
    }

    #[test]
    fn background_change_crossfades() {
        let inst = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
        if !inst.exists() {
            return eprintln!("skip: no install");
        }
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let mut m = Menu::new(MenuSprites::load(&skin, &b, 1).unwrap(), 0.0);
        assert!(m.skin_bg().is_none());
        m.set_bg(
            Arc::new(MenuSprites::builtin_bg(&b, 2).unwrap()),
            false,
            1000.0,
        );
        // new one fades in from 0 over 50 ms, the old one out over 250 ms
        assert_eq!(m.bg_alpha(1000.0), 0.0);
        assert_eq!(m.bg_alpha(1025.0), 0.5);
        assert_eq!(m.bg_alpha(1050.0), 1.0);
        assert_eq!((m.bg_out.len(), m.bg_out[0].2), (1, 1.0));
        m.set_bg(
            Arc::new(MenuSprites::builtin_bg(&b, 3).unwrap()),
            true,
            1300.0,
        );
        assert!(!m.online_bg_pending(1301.0) && m.online_bg_pending(1300.0));
        assert_eq!(m.bg_out.len(), 1);
    }

    #[test]
    fn info_text_formats_and_fades_with_the_logo() {
        let inst = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
        if !inst.exists() {
            return eprintln!("skip: no install");
        }
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let mut m = Menu::new(MenuSprites::load(&skin, &b, 1).unwrap(), 0.0);
        m.set_info("You have {0} beatmaps available!\nosu! has been running for {1}.\nIt is currently {2}.".into(), Some("{0} seconds".into()), 139, -1000.0);
        let t = m.info_text(29_500.0).unwrap();
        assert!(t.starts_with("You have 139 beatmaps available!\nosu! has been running for 30 seconds.\nIt is currently "), "{t}");
        assert!(t.ends_with(" AM.") || t.ends_with(" PM."), "{t}");
        assert!(m.info_text(3_600_000.0).unwrap().contains("for 01:00:01."));
        assert!(m.info_text(61_000.0).unwrap().contains("for 01:02."));
        // hidden while idle, FadeIn(500) on the logo click, FadeOut(500) when it goes idle again
        assert_eq!(m.info_alpha(100.0), 0.0);
        m.set_idle(false, 1000.0);
        assert_eq!((m.info_alpha(1250.0), m.info_alpha(1500.0)), (0.5, 1.0));
        m.set_idle(true, 2000.0);
        assert_eq!((m.info_alpha(2250.0), m.info_alpha(2500.0)), (0.5, 0.0));
    }

    #[test]
    fn a_skins_welcome_text_replaces_the_built_in_one() {
        let res = osm_assets::builtin();
        let b: Vec<&osm_assets::Resources> = res.iter().collect();
        if b.is_empty() {
            return eprintln!("skip: no assets");
        }
        let dir = std::env::temp_dir().join(format!("osm-skin-welcome-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("welcome_text.png"),
            crate::screenshot::encode(&[255, 0, 0, 0, 255, 0], 2, 1, false).unwrap(),
        )
        .unwrap();
        let w = |skin_dir| {
            MenuSprites::load(
                &SkinLookup {
                    beatmap_dir: None,
                    skin_dir,
                    builtin: &b,
                    hires: true,
                },
                &b,
                1,
            )
            .unwrap()
            .welcome
            .map(|s| (s.img.w, s.scale))
        };
        // (supporters only in stable: with `LEGACY` set and no supporter signed in, the built-in one)
        if crate::extras::supporter_skin() {
            assert_eq!(w(Some(dir.clone())), Some((2, 1)), "the skin's")
        } else {
            assert_ne!(w(Some(dir.clone())), Some((2, 1)))
        }
        assert_ne!(
            w(None),
            Some((2, 1)),
            "the built-in one without a skin file"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn edit_opens_the_editor_select() {
        let inst = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
        if !inst.exists() {
            return eprintln!("skip: no install");
        }
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let mut m = Menu::new(MenuSprites::load(&skin, &b, 1).unwrap(), 0.0);
        let audio = Audio {
            track: None,
            song_ms: 0.0,
            playing: false,
            level: 1.0,
        };
        // the first E only wakes the idle menu, the next one is the Edit button
        assert!(
            m.update(100.0, (0.0, 0.0), 0, &['e'], (1280, 720), &audio, false)
                .1
                != Action::Edit
        );
        assert!(
            m.update(200.0, (0.0, 0.0), 0, &['e'], (1280, 720), &audio, false)
                .1
                == Action::Edit
        );
    }

    /// With an add-on's hover image, the credit's image fades into it as the hover tint would (100 ms in, 400 ms out), untinted.
    #[test]
    fn credit_fades_into_its_hover_image_with_the_tint() {
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        if b.is_empty() {
            return eprintln!("skip: no assets");
        }
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let mut sp = MenuSprites::load(&skin, &b, 1).unwrap();
        // white opaque -> transparent black: half-way is white at half alpha (premultiplied: no darkening)
        let (plain, hover) = (
            Arc::new(Image {
                w: 1,
                h: 1,
                rgba: vec![255; 4],
            }),
            Arc::new(Image {
                w: 1,
                h: 1,
                rgba: vec![0; 4],
            }),
        );
        sp.copyright = Some(Sp {
            img: plain.clone(),
            scale: 1,
        });
        sp.copyright_hover = Some(Sp {
            img: hover.clone(),
            scale: 1,
        });
        let sprites = crate::skinned::Sprites::load(&skin).unwrap();
        let mut m = Menu::new(sp, 0.0);
        // the credit is the first 1x1 sprite drawn
        let credit = |m: &Menu, now: f64| {
            m.draw(now, (1280, 720), &sprites)
                .cmds
                .iter()
                .find_map(|c| match c {
                    Cmd::Sprite { img, tint, .. } if img.w == 1 && img.h == 1 => {
                        Some((img.clone(), *tint))
                    }
                    _ => None,
                })
                .unwrap()
        };
        m.ppy = (true, 1000.0, [255.0; 3]);
        let (img, tint) = credit(&m, 1050.0);
        assert_eq!(
            (img.rgba.as_slice(), tint),
            (&[255u8, 255, 255, 128][..], [1.0; 3])
        );
        assert!(Arc::ptr_eq(&credit(&m, 1100.0).0, &hover));
        assert!(
            Arc::ptr_eq(&credit(&m, 1050.0).0, &img),
            "each step is made once"
        );
        m.ppy = (false, 2000.0, [255.0, 179.0, 59.0]);
        assert_eq!(credit(&m, 2200.0).0.rgba[3], 128);
        assert!(Arc::ptr_eq(&credit(&m, 2400.0).0, &plain));
        // a lone image is tinted whole, as stable does
        m.sp.copyright_hover = None;
        m.ppy = (true, 3000.0, [255.0; 3]);
        assert_eq!(credit(&m, 3200.0).1, [1.0, 179.0 / 255.0, 59.0 / 255.0]);
    }

    #[test]
    fn ppy_logo_clicks_on_a_release_near_the_press() {
        let inst = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
        if !inst.exists() {
            return eprintln!("skip: no install");
        }
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let mut m = Menu::new(MenuSprites::load(&skin, &b, 1).unwrap(), 0.0);
        let audio = Audio {
            track: None,
            song_ms: 0.0,
            playing: false,
            level: 1.0,
        };
        let at = (10.0, 710.0);
        let mut t = 100.0;
        let mut step = |m: &mut Menu, p: (f32, f32), btn: i32| {
            t += 16.0;
            m.update(t, p, btn, &[], (1280, 720), &audio, false).1
        };
        step(&mut m, at, 0);
        assert_eq!(step(&mut m, at, 1), Action::None);
        assert_eq!(step(&mut m, (at.0 + 9.0, at.1), 0), Action::Copyright);
        // dragged off by 10 units (15 px at 720p) or more: nothing
        step(&mut m, at, 1);
        assert_eq!(step(&mut m, (at.0 + 15.0, at.1), 0), Action::None);
    }

    #[test]
    fn cursor_and_bars_hide_on_inactivity_and_a_held_press_stays_expanded() {
        let inst = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
        if !inst.exists() {
            return eprintln!("skip: no install");
        }
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let sprites = Sprites::load(&skin).unwrap();
        let mut m = Menu::new(MenuSprites::load(&skin, &b, 1).unwrap(), 0.0);
        let audio = Audio {
            track: None,
            song_ms: 0.0,
            playing: false,
            level: 1.0,
        };
        let size = (1280, 720);
        let mut t = 0.0;
        let mut run = |m: &mut Menu, ms: f64, mouse: (f32, f32), btn: i32| {
            let end = t + ms;
            while t < end {
                t += 16.0;
                m.update(t, mouse, btn, &[], size, &audio, false);
            }
            t
        };
        // cursor width = the last sprite drawn (the cursor middle comes after the rotating cursor)
        let cursor_w = |m: &Menu, t: f64| {
            let cv = m.draw(t, size, &sprites);
            cv.cmds
                .iter()
                .rev()
                .filter_map(|c| {
                    if let Cmd::Sprite { w, .. } = c {
                        Some(*w)
                    } else {
                        None
                    }
                })
                .nth(1)
                .unwrap()
        };
        let t1 = run(&mut m, 500.0, (100.0, 600.0), 0);
        let rest = cursor_w(&m, t1);
        // held for 1 s: still expanded (1.3x)
        let t1 = run(&mut m, 1000.0, (100.0, 600.0), 1);
        assert!(
            (cursor_w(&m, t1) / rest - 1.3).abs() < 0.01,
            "{} vs {}",
            cursor_w(&m, t1),
            rest
        );
        let t1 = run(&mut m, 300.0, (100.0, 600.0), 0);
        assert!((cursor_w(&m, t1) / rest - 1.0).abs() < 0.01);
        // 5 s without input: the cursor fades out; the bars layer fades slowly (0.001 per frame) without recent activity
        // (the menu never woke up here, so there is none)
        run(&mut m, 5400.0, (100.0, 600.0), 0);
        assert_eq!(m.cursor_a, 0.0);
        run(&mut m, 2000.0, (100.0, 600.0), 0);
        assert!(m.ui_a < 0.9 && m.ui_a > 0.01, "{}", m.ui_a);
        // moving brings both back
        for k in 0..10 {
            run(&mut m, 16.0, (100.0 + k as f32 * 20.0, 600.0), 0);
        }
        assert!(
            m.cursor_a == 1.0 && m.ui_a == 1.0,
            "{} {}",
            m.cursor_a,
            m.ui_a
        );
    }

    /// Exiting turns stable's input handling off: the cursor keeps moving, but a press held when the exit began stays (cursor expanded).
    #[test]
    fn exiting_keeps_the_cursor_expanded() {
        let inst = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
        if !inst.exists() {
            return eprintln!("skip: no install");
        }
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let mut m = Menu::new(MenuSprites::load(&skin, &b, 1).unwrap(), 0.0);
        let audio = Audio {
            track: None,
            song_ms: 0.0,
            playing: false,
            level: 1.0,
        };
        m.update(0.0, (100.0, 600.0), 1, &[], (1280, 720), &audio, false);
        m.exit(0.0);
        m.update(16.0, (300.0, 500.0), 0, &[], (1280, 720), &audio, false);
        let last = m.inputs.last().unwrap();
        assert_eq!((last.x, last.y, last.keys), (300.0, 500.0, 1));
    }

    #[test]
    fn idle_play_tier_wakes_on_any_key() {
        let inst = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
        if !inst.exists() {
            return eprintln!("skip: no install");
        }
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let mut m = Menu::new(MenuSprites::load(&skin, &b, 1).unwrap(), 0.0);
        let audio = Audio {
            track: None,
            song_ms: 0.0,
            playing: false,
            level: 1.0,
        };
        for i in 0..200 {
            m.update(
                i as f64 * 16.0,
                (5.0, 5.0),
                0,
                &[],
                (1280, 720),
                &audio,
                false,
            );
        }
        (m.tier, m.idle) = (Tier::Play, true);
        // P (+ its any-key marker): one wake-up sound, no Solo
        let (sounds, action) = m.update(
            4000.0,
            (5.0, 5.0),
            0,
            &['p', ANY_KEY],
            (1280, 720),
            &audio,
            false,
        );
        assert_eq!(
            (sounds, action, m.idle, m.tier),
            (vec!["menu-osu|menuhit"], Action::None, false, Tier::Play)
        );
        // awake: P is Solo
        let (_, action) = m.update(
            4016.0,
            (5.0, 5.0),
            0,
            &['p', ANY_KEY],
            (1280, 720),
            &audio,
            false,
        );
        assert_eq!(action, Action::Solo);
    }

    #[test]
    fn idle_menu_wakes_only_on_logo_click() {
        let inst = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
        if !inst.exists() {
            return eprintln!("skip: no install");
        }
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let mut m = Menu::new(MenuSprites::load(&skin, &b, 1).unwrap(), 0.0);
        let audio = Audio {
            track: None,
            song_ms: 0.0,
            playing: false,
            level: 1.0,
        };
        let size = (1280, 720);
        // sweep the mouse and click away from the logo: still idle
        for i in 0..60 {
            m.update(
                i as f64 * 16.0,
                (50.0 + i as f32 * 20.0, 700.0),
                (i % 10 == 5) as i32,
                &[],
                size,
                &audio,
                false,
            );
        }
        assert!(m.idle && m.bg_dark == 0.0);
        // a press an overlay took: no click on the logo, but the cursor still sees it (it expands)
        m.update(984.0, (640.0, 360.0), 0, &[], size, &audio, false);
        let (sounds, _) = m.update(992.0, (640.0, 360.0), 1, &[], size, &audio, true);
        assert!(m.idle && sounds.is_empty() && m.inputs.last().unwrap().keys == 1);
        m.update(1000.0, (640.0, 360.0), 0, &[], size, &audio, false);
        let (sounds, action) = m.update(1016.0, (640.0, 360.0), 1, &[], size, &audio, false);
        assert!(!m.idle);
        assert_eq!((sounds, action), (vec!["menu-osu|menuhit"], Action::None));
        // after the logo moved left, a click where it overlaps the Play button hits the logo (Play tier), not the button underneath
        for i in 0..40 {
            m.update(
                1032.0 + i as f64 * 16.0,
                (565.0, 210.0),
                0,
                &[],
                size,
                &audio,
                false,
            );
        }
        assert_eq!(m.tier, Tier::Main);
        // awake: the background eases toward 0.6 darkness (40 frames at 0.04: 0.6·(1 − 0.96^40) ≈ 0.48)
        assert!(m.bg_dark > 0.45 && m.bg_dark < 0.5, "{}", m.bg_dark);
        assert!(
            m.hover.iter().all(|h| !h.on),
            "button hovered through the logo"
        );
        // right button clicks too
        let (sounds, _) = m.update(1700.0, (565.0, 210.0), 2, &[], size, &audio, false);
        assert_eq!(
            (m.tier, sounds),
            (Tier::Play, vec!["menu-play-click|menuhit"])
        );
        // a new press of the other button while one is held is another click
        let (sounds, _) = m.update(1716.0, (565.0, 210.0), 3, &[], size, &audio, false);
        assert!(!sounds.is_empty(), "no click");
    }

    #[test]
    fn collapse_freezes_a_button_mid_slide() {
        let inst = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
        if !inst.exists() {
            return eprintln!("skip: no install");
        }
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let mut m = Menu::new(MenuSprites::load(&skin, &b, 1).unwrap(), 0.0);
        let audio = Audio {
            track: None,
            song_ms: 0.0,
            playing: false,
            level: 1.0,
        };
        m.update(0.0, (640.0, 360.0), 0, &[], (1280, 720), &audio, false);
        m.update(16.0, (640.0, 360.0), 1, &[], (1280, 720), &audio, false); // wake: buttons fade in (350) and slide in (400)
        let exit = m.sp.buttons.iter().position(|b| b.0 == "exit").unwrap();
        let (a0, dx0) = m.btn_vis(exit, 116.0);
        assert!(a0 > 0.0 && a0 < 1.0 && dx0 < 0.0);
        m.frame_ms = 16.0;
        m.start_collapse(116.0, None);
        // from where it was: the slide-in stops, 50 left over 100 ms (linear), the fade starts a frame back
        let (a, dx) = m.btn_state(exit, 166.0);
        assert!((dx - (dx0 - 25.0)).abs() < 1e-4 && (a - a0 * (1.0 - 66.0 / 116.0)).abs() < 1e-4);
        assert_eq!(m.btn_state(exit, 216.0), (0.0, dx0 - 50.0));
    }

    #[test]
    fn tier_change_fades_from_current_alpha() {
        let inst = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
        if !inst.exists() {
            return eprintln!("skip: no install");
        }
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let mut m = Menu::new(MenuSprites::load(&skin, &b, 1).unwrap(), 0.0);
        let audio = Audio {
            track: None,
            song_ms: 0.0,
            playing: false,
            level: 1.0,
        };
        m.update(0.0, (640.0, 360.0), 0, &[], (1280, 720), &audio, false);
        m.update(16.0, (640.0, 360.0), 1, &[], (1280, 720), &audio, false); // wake: FadeIn(350)
        let play = m.sp.buttons.iter().position(|b| b.0 == "play").unwrap();
        let (a0, dx0) = m.btn_vis(play, 100.0);
        assert!(a0 > 0.0 && a0 < 0.5);
        m.goto(Tier::Play, 100.0);
        // FadeOut(160) starts from the part-faded-in alpha, and the slide-in stops where it was
        let (a, dx) = m.btn_vis(play, 180.0);
        // (one 16 ms frame early: 96 of 176 ms)
        assert!(
            (a - a0 * (1.0 - 96.0 / 176.0)).abs() < 1e-4 && dx == dx0,
            "{a} {dx}"
        );
    }

    #[test]
    fn exit_collapses_buttons() {
        let inst = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
        if !inst.exists() {
            return eprintln!("skip: no install");
        }
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let mut m = Menu::new(MenuSprites::load(&skin, &b, 1).unwrap(), 0.0);
        let audio = Audio {
            track: None,
            song_ms: 0.0,
            playing: false,
            level: 1.0,
        };
        let size = (1280, 720);
        m.update(0.0, (640.0, 360.0), 0, &[], size, &audio, false);
        m.update(16.0, (640.0, 360.0), 1, &[], size, &audio, false); // wake
        for i in 0..40 {
            m.update(
                32.0 + i as f64 * 16.0,
                (640.0, 700.0),
                0,
                &[],
                size,
                &audio,
                false,
            );
        }
        let exit = m.sp.buttons.iter().position(|b| b.0 == "exit").unwrap();
        assert!(m.btn_state(exit, 700.0).0 > 0.99);
        // Q / Esc only ask (no button click); the confirmed exit starts the sequence
        let (_, action) = m.update(700.0, (640.0, 700.0), 0, &['q'], size, &audio, false);
        assert_eq!(
            (action, m.clicks.len(), m.exit_progress(700.0)),
            (Action::ConfirmExit, 0, None)
        );
        assert_eq!(m.exit(700.0), vec!["!seeya"]);
        assert!(m.exit(700.0).is_empty());
        // the cursor fades out over 300 ms; a hovered button's offset stays where the collapse froze it
        assert!(m.hover.iter().all(|h| h.frozen.is_some()));
        m.hover[exit].frozen = Some((20.0, 1.0));
        for i in 1..=9 {
            m.update(
                700.0 + i as f64 * 16.0,
                (640.0, 700.0),
                0,
                &[],
                size,
                &audio,
                false,
            );
        }
        assert!((m.cursor_a - 0.52).abs() < 0.03, "{}", m.cursor_a); // 144 ms in
        for i in 10..=20 {
            m.update(
                700.0 + i as f64 * 16.0,
                (640.0, 700.0),
                0,
                &[],
                size,
                &audio,
                false,
            );
        }
        assert_eq!(m.cursor_a, 0.0);
        assert_eq!(m.hover[exit].dx(1000.0), 20.0);
        for i in 0..m.btn.len() {
            let (a, dx) = m.btn_state(i, 800.0);
            assert!(
                a == 0.0 && (dx - -50.0).abs() < 1e-3 || m.sp.buttons[i].1 != Tier::Main,
                "button {i}: {a} {dx}"
            );
        }
    }

    #[test]
    fn level_average_runs_on_60hz_ticks() {
        let inst = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
        if !inst.exists() {
            return eprintln!("skip: no install");
        }
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let audio = Audio {
            track: None,
            song_ms: 0.0,
            playing: false,
            level: 1.0,
        };
        // music stopped: level 0.5; after 100 ms (6 ticks) the average is 0.5·(1 − 0.9^6) ≈ 0.234 at any frame rate
        let avg = |step: f64| {
            let mut m = Menu::new(MenuSprites::load(&skin, &b, 1).unwrap(), 0.0);
            let mut t = 0.0;
            while t < 100.0 {
                t += step;
                m.update(t, (0.0, 0.0), 0, &[], (1280, 720), &audio, false);
            }
            m.avg
        };
        for step in [2.0, 7.0, 16.0] {
            assert!((avg(step) - 0.234).abs() < 0.03, "{step} ms: {}", avg(step))
        }
    }

    #[test]
    fn intro_stage_and_parallax_gates() {
        let inst = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
        if !inst.exists() {
            return eprintln!("skip: no install");
        }
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let mut m = Menu::new(MenuSprites::load(&skin, &b, 1).unwrap(), 0.0);
        // the game started 1500 ms before this menu; the intro starts at 100
        m.game_start = -1500.0;
        m.start_intro(100.0);
        let (mouse, size) = ((900.0, 500.0), (1280, 720));
        // stage −1 under the cover; +5 per 60 Hz tick from the lift (2438 ms into the intro = tick 146.3 → first tick 147)
        assert_eq!(m.stage(100.0 + COVER_OFF - 1.0), -1.0);
        assert_eq!(m.stage(100.0 + 147.0 * TICK + 1.0), 5.0);
        // menu parallax only once past 100: the 21st tick (≈ 350 ms after the lift, the cover gone)
        assert_eq!(
            m.parallax(100.0 + 166.0 * TICK + 1.0, mouse, size),
            (0.0, 0.0)
        );
        assert!(m.parallax(100.0 + 167.0 * TICK + 1.0, mouse, size).0 > 0.0);
        // the background's own gate: game time 2558 = menu time 1058, long before the lift
        assert!(
            m.bg_parallax(1057.0, mouse, size).is_none()
                && m.bg_parallax(1059.0, mouse, size).is_some()
        );
        // the MenuParallax toggle off: neither layer moves
        m.parallax_on = false;
        assert!(
            m.bg_parallax(1059.0, mouse, size).is_none()
                && m.parallax(100.0 + 167.0 * TICK + 1.0, mouse, size) == (0.0, 0.0)
        );
        m.parallax_on = true;
        // during the welcome sequence nothing moves with the mouse, even with the background's gate open: the welcome text stays centred
        let sprites = crate::skinned::Sprites::load(&skin).unwrap();
        let wt = m.sp.welcome.as_ref().unwrap().img.clone();
        for t in [1500.0, 2000.0] {
            m.update(
                t,
                mouse,
                0,
                &[],
                size,
                &Audio {
                    track: None,
                    song_ms: 0.0,
                    playing: false,
                    level: 1.0,
                },
                false,
            );
            let cv = m.draw(t, size, &sprites);
            let at = cv.cmds.iter().find_map(|c| match c {
                Cmd::Sprite { img, cx, cy, .. } if Arc::ptr_eq(img, &wt) => Some((*cx, *cy)),
                _ => None,
            });
            assert_eq!(at, Some((640.0, 360.0)));
        }
        // lazer's Welcome intro reveals the background at its lift, before game time 2558: the background's gate opens there
        let mut wm = Menu::new(MenuSprites::load(&skin, &b, 1).unwrap(), 0.0);
        wm.welcome_intro = Some(crate::extras::intro_welcome::Welcome {
            text: (
                Arc::new(Image {
                    w: 1,
                    h: 1,
                    rgba: vec![255; 4],
                }),
                1.0,
            ),
            piano: Arc::new(osm_audio::Music::from_pcm(vec![])),
        });
        wm.start_intro(100.0);
        let lift = 100.0 + crate::extras::intro_welcome::LIFT_MS;
        assert!(
            wm.bg_parallax(lift - 1.0, mouse, size).is_none()
                && wm.bg_parallax(lift, mouse, size).is_some()
        );
        // no intro: stage past 100 at once
        assert!(Menu::new(MenuSprites::load(&skin, &b, 1).unwrap(), 0.0).stage(0.0) > 100.0);
        // the cover lifts on the first update past 2438 ms, its fade-outs starting that frame early
        let audio = Audio {
            track: None,
            song_ms: 0.0,
            playing: false,
            level: 1.0,
        };
        let mut t = 2000.0;
        while t < 100.0 + COVER_OFF + 20.0 {
            t += 16.0;
            m.update(t, mouse, 0, &[], size, &audio, false);
        }
        let (at, lead) = m.lift.unwrap();
        assert!((100.0 + COVER_OFF..100.0 + COVER_OFF + 16.0).contains(&at) && lead == 16.0);
    }

    #[test]
    fn held_intro_waits_for_its_transition() {
        let inst = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
        if !inst.exists() {
            return eprintln!("skip: no install");
        }
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let mut m = Menu::new(MenuSprites::load(&skin, &b, 1).unwrap(), 0.0);
        m.hold_intro();
        let audio = Audio {
            track: None,
            song_ms: 0.0,
            playing: false,
            level: 1.0,
        };
        let size = (1280, 720);
        // held: no welcome voice however long, the cover stays (no cursor warp, no parallax)
        for i in 0..20 {
            assert!(!m
                .update(i as f64 * 16.0, (640.0, 360.0), 0, &[], size, &audio, false)
                .0
                .contains(&"!welcome"))
        }
        assert_eq!(m.cursor_warp(5000.0, size), None);
        // the transition at 400: the voice 100 ms later
        m.start_intro(400.0);
        let mut said = None;
        for i in 0..20 {
            if m.update(
                400.0 + i as f64 * 16.0,
                (640.0, 360.0),
                0,
                &[],
                size,
                &audio,
                false,
            )
            .0
            .contains(&"!welcome")
            {
                said = Some(i)
            }
        }
        assert_eq!(said, Some(7));
    }

    /// Triangles Reloaded's slam in loud music: the outline doesn't jump as it starts, stays on the cookie, and lands at the menu's own size.
    #[test]
    fn reloaded_outline_follows_the_cookies_pulse() {
        use crate::extras::intro_triangles::{arrival, tests::blank, Reloaded, DROP_MS};
        let inst = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
        if !inst.exists() {
            return eprintln!("skip: no install");
        }
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let sprites = crate::skinned::Sprites::load(&skin).unwrap();
        let mut m = Menu::new(MenuSprites::load(&skin, &b, 1).unwrap(), 0.0);
        m.triangles = Some(blank(Reloaded::new(&b).unwrap()));
        m.start_intro(0.0);
        // the outline's width now (the last of the motion blur's copies), and the cookie's under them all
        let sizes = |m: &Menu, t: f64| {
            let cv = m.draw(t, (1366, 768), &sprites);
            let (first, last) = (
                cv.cmds
                    .iter()
                    .position(|c| matches!(c, Cmd::Reveal { .. }))
                    .unwrap(),
                cv.cmds
                    .iter()
                    .rposition(|c| matches!(c, Cmd::Reveal { .. }))
                    .unwrap(),
            );
            let Cmd::Reveal { w: outline, .. } = cv.cmds[last] else {
                unreachable!()
            };
            (
                outline,
                if let Cmd::Sprite { w, .. } = cv.cmds[first - 1] {
                    w
                } else {
                    0.0
                },
            )
        };
        let land_at = m.lift_ms();
        let drop = land_at - DROP_MS;
        let quiet = sizes(&m, drop + 60.0);
        m.v = 1.0;
        let (before, after) = (sizes(&m, drop - 0.01).0, sizes(&m, drop).0);
        assert!((before - after).abs() < 0.1, "{before} {after}");
        for t in [0.0, 30.0, 60.0, 90.0, 119.0] {
            let (outline, cookie) = sizes(&m, drop + t);
            assert!(
                (outline / cookie - quiet.0 / quiet.1).abs() < 1e-3,
                "{t}: {outline} {cookie}"
            );
        }
        assert!(sizes(&m, drop + 60.0).0 < quiet.0);
        // the menu's own cookie is at 1.0 there, at 1.05 without a beat
        let (land, t) = (sizes(&m, land_at - 0.001).1, land_at - 0.001);
        let full = quiet.1 / arrival(drop + 60.0).0 / 1.05;
        assert!((land - full * arrival(t).0).abs() < 0.1, "{land} {full}");
    }

    #[test]
    fn paused_pulse_heartbeat_and_no_intro_hover() {
        let inst = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
        if !inst.exists() {
            return eprintln!("skip: no install");
        }
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let mut m = Menu::new(MenuSprites::load(&skin, &b, 1).unwrap(), 0.0);
        m.start_intro(0.0);
        let paused = Audio {
            track: None,
            song_ms: 0.0,
            playing: false,
            level: 1.0,
        };
        let size = (1280, 720);
        // the cursor warp below the logo fires once, at the cover lift
        assert_eq!(m.cursor_warp(COVER_OFF - 1.0, size), None);
        m.inputs.push(Input {
            t: 0,
            x: 0.0,
            y: 0.0,
            keys: 0,
        });
        assert_eq!(m.cursor_warp(COVER_OFF, size), Some((640.0, 450.0)));
        assert!(m.inputs.is_empty());
        assert_eq!(m.cursor_warp(COVER_OFF + 16.0, size), None);
        // hovering the cookie under the welcome cover: no hover, no pop
        for i in 0..60 {
            m.update(
                i as f64 * 16.0,
                (640.0, 360.0),
                0,
                &[],
                size,
                &paused,
                false,
            );
        }
        assert!(!m.hover_logo && m.pop == 0.0);
        // after the intro, music paused, cursor on the cookie: a shockwave and a heartbeat every second once 16 s in
        let (mut shocks, mut beats) = (0, 0);
        let mut t = 3000.0;
        while t < 20000.0 {
            let before = m.beat;
            let (sounds, _) = m.update(t, (640.0, 360.0), 0, &[], size, &paused, false);
            if m.beat != before {
                shocks += 1;
                assert!(m.shocks.last().is_some_and(|s| s.0 == t))
            }
            beats += sounds.iter().filter(|s| **s == "!heartbeat").count();
            t += 16.0;
        }
        assert!(m.hover_logo);
        assert_eq!(shocks, 17);
        assert_eq!(beats, 4); // beats 16..=19
    }

    #[test]
    fn kiai_fountain_and_flashes() {
        let inst = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
        if !inst.exists() {
            return eprintln!("skip: no install");
        }
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let Some(track) = intro_track(&b) else {
            return eprintln!("skip: no built-in resources");
        };
        let mut m = Menu::new(MenuSprites::load(&skin, &b, 1).unwrap(), 0.0);
        // circles!: BPM 184 from 2558.8 ms, kiai from 12993 ms
        let (mut left, mut right, mut both, mut spawned) = (0, 0, 0, 0);
        let mut t = 0.0;
        while t < 4000.0 {
            let song = 10500.0 + t;
            let f0 = m.flashes.map(|f| f.0);
            let n = m.stars.len();
            m.update(
                t,
                (640.0, 700.0),
                0,
                &[],
                (1280, 720),
                &Audio {
                    track: Some(&track),
                    song_ms: song,
                    playing: true,
                    level: 1.0,
                },
                false,
            );
            spawned += m.stars.len().saturating_sub(n);
            let (l, r) = (m.flashes[0].0 != f0[0], m.flashes[1].0 != f0[1]);
            if song < 12993.0 {
                if l || r {
                    assert!(l && r, "outside kiai both sides flash together");
                    both += 1
                }
            } else {
                assert!(!(l && r), "kiai alternates");
                left += l as i32;
                right += r as i32
            }
            t += 16.0;
        }
        assert_eq!(spawned, 200);
        assert!(
            both >= 1 && left >= 2 && right >= 2 && (left - right).abs() <= 1,
            "{both} {left} {right}"
        );
        // the music stopped: each frame keeps 50 / (50 + elapsed) of the flash
        m.flashes[0] = (t - 64.0, 0.5, f64::INFINITY);
        m.update(
            t,
            (640.0, 700.0),
            0,
            &[],
            (1280, 720),
            &Audio {
                track: Some(&track),
                song_ms: 14500.0,
                playing: true,
                level: 1.0,
            },
            false,
        );
        m.update(
            t + 16.0,
            (640.0, 700.0),
            0,
            &[],
            (1280, 720),
            &Audio {
                track: Some(&track),
                song_ms: 14500.0,
                playing: false,
                level: 1.0,
            },
            false,
        );
        assert!((flash_alpha(m.flashes[0], t + 16.0) - 0.5 * 50.0 / 66.0).abs() < 1e-6);
    }

    #[test]
    fn beat_runs_on_stables_audio_clock() {
        // timing point at 1000 (500 ms beats), an inherited kiai point at 1200, a second timing point at 3000 (400 ms)
        let osu = "osu file format v14\n[TimingPoints]\n1000,500,4,1,0,100,1,0\n1200,-100,4,1,0,100,0,1\n3000,400,4,1,0,100,1,0\n[HitObjects]\n256,192,1000,1,0\n";
        let bm = osm_beatmap::parse(osu);
        // looked up 5 ms ahead; the inherited point counts for kiai, not as the timing point
        assert_eq!(active_points(&bm, 1194.0), Some((0, 0)));
        assert_eq!(active_points(&bm, 1196.0), Some((0, 1)));
        assert_eq!(active_points(&bm, 2996.0), Some((2, 2)));
        // the sync beat (the back chevron's pulse) also counts before the first timing point: one less, truncated toward zero
        let sb = |offset: f64, song: f64| audio_clock(&bm, offset, song).map(|c| c.sync_beat);
        assert_eq!(
            (
                sb(0.0, 400.0),
                sb(0.0, 999.0),
                sb(0.0, 1000.0),
                sb(0.0, 1499.6),
                sb(0.0, 1500.0)
            ),
            (Some(-2), Some(-1), Some(0), Some(1), Some(1))
        );
        assert_eq!(
            audio_clock(&bm, 20.0, 3020.0),
            Some(Clock {
                time: 3000.0,
                offset: 3000.0,
                beat_len: 400.0,
                sync_beat: 0
            })
        );
        let inst = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
        if !inst.exists() {
            return eprintln!("skip: no install");
        }
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let music = Arc::new(osm_audio::Music::from_pcm(vec![0.0; 44100 * 2 * 5]));
        let mut track = Track {
            path: PathBuf::from("x.osu"),
            bm,
            music,
            preview_ms: 0.0,
            offset: 0.0,
        };
        let mut beat_at = |offset: f64, song: f64| {
            track.offset = offset;
            let mut m = Menu::new(MenuSprites::load(&skin, &b, 1).unwrap(), 0.0);
            m.update(
                0.0,
                (0.0, 0.0),
                0,
                &[],
                (1280, 720),
                &Audio {
                    track: Some(&track),
                    song_ms: song - 16.0,
                    playing: true,
                    level: 1.0,
                },
                false,
            );
            m.update(
                16.0,
                (0.0, 0.0),
                0,
                &[],
                (1280, 720),
                &Audio {
                    track: Some(&track),
                    song_ms: song,
                    playing: true,
                    level: 1.0,
                },
                false,
            );
            (m.beat, m.sync_beat)
        };
        // the beat index looks a frame (16 ms) ahead, the sync beat doesn't: at 1990 the beat is 2 (1006 ms in), the sync beat 1
        assert_eq!(beat_at(0.0, 1970.0), (1, 1));
        assert_eq!(beat_at(0.0, 1990.0), (2, 1));
        assert_eq!(beat_at(0.0, 2040.0), (2, 2));
        // a +50 ms offset (e.g. the universal offset at −50) moves the clock back by 50
        assert_eq!(beat_at(50.0, 2040.0), (2, 1));
    }

    #[test]
    fn hover_easing_ends() {
        let mut h = Hover::default();
        h.set(true, 0.0);
        assert!(
            (h.dx(580.0) - 20.0).abs() < 1e-4 && h.dx(100.0) > 20.0,
            "elastic overshoot"
        );
        h.set(false, 1000.0);
        assert!((h.dx(1000.0) - 20.0).abs() < 1e-4 && h.dx(1400.0).abs() < 1e-4);
        assert!((h.over_a(1000.0) - 1.0).abs() < 1e-4 && h.over_a(1500.0) == 0.0);
    }
}
#[cfg(test)]
mod exit_trail {
    use super::*;
    /// Exit: the trail keeps spawning while the cursor fades (300 ms), then its last pieces fade out on their own (500 ms), as in stable.
    #[test]
    fn trail_drains_after_the_cursor_fades_on_exit() {
        let inst = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
        if !inst.exists() {
            return eprintln!("skip: no install");
        }
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let sprites = crate::skinned::Sprites::load(&skin).unwrap();
        let mut m = Menu::new(MenuSprites::load(&skin, &b, 1).unwrap(), 0.0);
        let audio = Audio {
            track: None,
            song_ms: 0.0,
            playing: false,
            level: 1.0,
        };
        let mut sprites_after_cursor = vec![];
        // the mouse keeps circling; Exit at 1000 ms
        for i in 0..=120usize {
            let t = i as f64 * 50.0 / 3.0;
            let mouse = (
                640.0 + 200.0 * ((t / 200.0) as f32).cos(),
                360.0 + 200.0 * ((t / 200.0) as f32).sin(),
            );
            if i == 60 {
                let _ = m.exit(t);
            }
            m.update(t, mouse, 0, &[], (1280, 720), &audio, false);
            if [72, 90, 120].contains(&i) {
                let cv = m.draw(t, (1280, 720), &sprites);
                let from = cv.cursor.unwrap_or(cv.cmds.len());
                sprites_after_cursor.push(
                    cv.cmds[from..]
                        .iter()
                        .filter(|c| matches!(c, crate::draw::Cmd::Sprite { .. }))
                        .count(),
                );
            }
        }
        // 1200 ms: cursor fading, trail still laid; 1500: cursor gone (at ~1283), old pieces fading; 2000: nothing left
        assert!(
            sprites_after_cursor[0] > sprites_after_cursor[1]
                && sprites_after_cursor[1] > 0
                && sprites_after_cursor[2] == 0,
            "{sprites_after_cursor:?}"
        );
    }
}
