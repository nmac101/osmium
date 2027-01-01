//! The osu!direct screen (opened from the main menu's osu!direct tab or D). Virtual units, 480 high, x from the left
//! (widescreen-aware managers) unless noted:
//! - background: the menu background, darkened toward 60 % (the mode change's BackgroundAlpha 0.6, eased 0.04 per 60 fps frame),
//!   parallax (mouse − centre) / 180, scale 1.01. The music pauses while the screen is open.
//! - search box (pTextBox 18, (20, 20), 300 wide, focused unless the chat is open): bold white text on (50,50,50,200) with a 2 px white border (unfocused: alpha 80, (180,180,180)), a 2×27
//!   cursor pulsing 1 → 0.4 per second; info line 11 bold YellowGreen at (20, 40) ("Type to begin" → "Searching...").
//! - pButtons 100×20 at (330 / 435 / 540, 20): New (Orange), Top Rated (OrangeRed), Most Played (SkyBlue).
//! - "Status:" 11 bold at (5, 55) + dropdown (50, 54) 118 wide; "Mode:" (180, 55) + dropdown (220, 54) 85 wide; checkbox 0.88
//!   "Show already downloaded maps" at (320, 54).
//! - `searching` centred at (320, 240) of the 4:3 field, FadeIn(200) when a search starts, FadeOut(200) when it ends; the back button.
//!
//! Searches run like stable's (on load "Newest", typing waits 600 ms, Enter at once, the buttons / dropdowns / checkbox restart it):
//! `search?r=<status>&q=<text>&m=<mode>&p=<page>` on the hinai mirror, which answers stable's `web/osu-search.php` format without a
//! login (stable's own server needs one); a body that doesn't parse is dropped silently like stable's: the spinner fades out, the info
//! line stays on "Searching...".
//! Results (`OnlineMap`, one `|`-separated line each after the count line) fill a scroll area at (0, 82), (W − 124) × 350, rows
//! 30 apart at x 10 (`Row`); scrolling to the end loads the next page (more than 100 results, at most 40 pages). The wheel, a
//! drag on the content or a drag of the scrollbar thumb scroll it (`drag_scroll`).
use crate::back::BackButton;
use crate::dialog::{button_caps, button_tint, draw_button_sized, prog, shadowed};
use crate::draw::{Canvas, Cmd};
use crate::options::{drop_row_motion, rrect, rrect_line, Drag, Scroll, RAD};
use crate::select::wrapped_text;
use crate::skinned::{ease_out, Sp, Sprites};
use crate::text_edit::{Edit, TextEdit};
use osm_assets::{Image, Resources, SkinLookup};
use osm_beatmap::judge::Input;
use std::{collections::HashMap, sync::Arc};

#[path = "extras/direct/import.rs"]
mod import;
#[path = "extras/nxui/direct.rs"]
mod nxui;
#[path = "extras/direct/sources.rs"]
mod sources;
/// The top bit of an osu!direct panel row id that is an Import tab set, not a download.
pub const IMPORT_ROW: u64 = 1 << 63;
pub use sources::{
    copy_lazer_set, copy_stable_set, import_skins, lazer_file, mirror_lazer, scan_lazer,
    scan_stable, stable_songs, LazerFiles, LocalSet, Source,
};

/// A beatmap mirror osu!direct searches and downloads from instead of the bancho server (no login sent): its search endpoint
/// (stable's `osu-search.php` answer format; `r=&q=&m=&p=` appended), its lookup of one set (`osu-search-set.php`: `s=` / `b=` / `c=`) and download prefix (`<set>`, `<set>n` without video, appended).
#[derive(Debug, PartialEq)]
pub struct Mirror {
    pub search: String,
    pub lookup: String,
    pub download: String,
}

static MIRROR: std::sync::OnceLock<Mirror> = std::sync::OnceLock::new();

/// A mirror as given by the user ("https://osu.example.com", "mirror.hinamizawa.ai/", ...), or why it can't be used. It serves
/// stable's routes (`/web/osu-search.php`, `/d/<set>`, as any bancho server's website does); hinai has its own routes.
pub fn parse_mirror(raw: &str) -> Result<Mirror, String> {
    let s = raw.trim().trim_end_matches('/');
    let s = if s.contains("://") {
        s.to_string()
    } else {
        format!("https://{s}")
    };
    let host = s
        .split_once("://")
        .map_or("", |(_, r)| {
            r.split(['/', ':', '?', '#']).next().unwrap_or("")
        })
        .to_ascii_lowercase();
    if !(s.starts_with("https://") || s.starts_with("http://")) || host.is_empty() {
        return Err(format!("\"{raw}\" is not a beatmap mirror URL"));
    }
    if host == "ppy.sh" || host.ends_with(".ppy.sh") {
        return Err(
            "osmium doesn't connect to the official osu! server; pick another beatmap mirror"
                .into(),
        );
    }
    Ok(if host == "mirror.hinamizawa.ai" {
        Mirror {
            search: format!("{s}/api/v1/aeris/search"),
            lookup: format!("{s}/api/v1/aeris/search-set"),
            download: format!("{s}/api/v1/hinai/d/"),
        }
    } else {
        Mirror {
            search: format!("{s}/web/osu-search.php"),
            lookup: format!("{s}/web/osu-search-set.php"),
            download: format!("{s}/d/"),
        }
    })
}

/// Set the mirror for this run (once, at start-up).
pub fn set_mirror(m: Mirror) {
    let _ = MIRROR.set(m);
}

/// The mirror, if one was set.
pub fn mirror() -> Option<&'static Mirror> {
    MIRROR.get()
}

/// osu!direct has somewhere to search and download: the mirror, else the bancho server's website (stable's routes).
pub fn available() -> bool {
    mirror().is_some() || crate::bancho::server().is_some()
}

static IMPORTABLE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// There is an osu!(stable) install / osu!(lazer) library to import from (osu!direct's Import tab).
pub fn set_importable(on: bool) {
    IMPORTABLE.store(on, std::sync::atomic::Ordering::Relaxed)
}

/// The main menu offers osu!direct: with somewhere to search, to supporters (stable; osmium: to everyone), or (osmium) offline with
/// something to import (the Import tab); with neither, both its tabs would be dead: hidden.
pub fn shown() -> bool {
    available() && (crate::extras::enabled() || crate::bancho::supporter())
        || (crate::extras::enabled() && IMPORTABLE.load(std::sync::atomic::Ordering::Relaxed))
}

/// A set's download URL (`None`: no osu!direct). The bancho server gets the login, like stable; a mirror never does.
pub fn download_url(set: u32, no_video: bool, user: &str, password_md5: &str) -> Option<String> {
    let n = if no_video { "n" } else { "" };
    match mirror() {
        Some(m) => Some(format!("{}{set}{n}", m.download)),
        None => crate::bancho::server().map(|_| {
            format!(
                "{}/d/{set}{n}?u={}&h={password_md5}&vv=2",
                crate::bancho::web("osu"),
                crate::leaderboard::url_encode(user)
            )
        }),
    }
}

/// The User-Agent mirrors ask clients to send (the bancho server gets stable's "osu!")
pub const USER_AGENT: &str = concat!(
    "osmium/",
    env!("CARGO_PKG_VERSION"),
    " (+https://github.com/nmac101/osmium)"
);

const WHITE: [u8; 3] = [255, 255, 255];
const PINK: [u8; 3] = [236, 117, 140];
const DARK_PINK: [u8; 3] = [187, 17, 119];
/// (label key, x, colour, search)
const BUTTONS: [(&str, f32, [u8; 3], &str); 3] = [
    ("OnlineSelection_New", 330.0, [255, 165, 0], "Newest"),
    ("OnlineSelection_TopRated", 435.0, [255, 69, 0], "Top Rated"),
    (
        "OnlineSelection_MostPlayed",
        540.0,
        [135, 206, 235],
        "Most Played",
    ),
];
/// ranked status filter: (label key, value); "All" is value 4
const STATUS: [(&str, i32); 7] = [
    ("MapStatus_All", 4),
    ("MapStatus_Ranked", 0),
    ("MapStatus_RankedPlayed", 7),
    ("MapStatus_Loved", 8),
    ("MapStatus_Qualified", 3),
    ("MapStatus_Pending", 2),
    ("MapStatus_Graveyard", 5),
];
const MODES: [&str; 5] = ["All", "osu!", "osu!taiko", "osu!catch", "osu!mania"];
/// dropdowns: (x, y, width)
const DROPS: [(f32, f32, f32); 2] = [(50.0, 54.0, 118.0), (220.0, 54.0, 85.0)];
/// The osu!direct / Import tabs' width (virtual units).
const TAB_W: f32 = 58.0;
/// How much narrower than stable's narrowest screen (640) the layout is: the search box gives that up and the buttons beside it
/// move left (never in stable; NXUI's panel is narrower).
fn squeeze(vw: f32) -> f32 {
    (640.0 - vw).max(0.0)
}
const CHECK: (f32, f32, f32) = (320.0, 54.0, 0.88);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Action {
    None,
    Back,
}

/// What the screen asks its host for.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// search with this query (`r=&q=&m=&p=`), answer with `response`
    Search(String),
    /// the row thumbnail `b.ppy.sh/thumb/<set>.jpg` (cached as Data/bt/<set>.jpg), answer with `thumb`
    Thumb(u32),
    /// a row was clicked: show its beatmap dialog (`Panel::respond`)
    Respond(OnlineMap),
    /// a row was clicked while its dialog is up: download it
    Download(OnlineMap),
    /// the Import tab wants an install's sets (`scan_stable` / `scan_lazer`), answer with `import_list`
    ImportScan(Source),
    /// import these sets (by folder) from that install (`copy_stable_set` / `copy_lazer_set`), answer each with `imported`
    Import(Source, Vec<String>),
    /// an install's set was clicked or ticked: show it in the beatmap dialog (`Panel::respond_import`) with its preview; true: the
    /// dialog it replaces is of a set still ticked (it collapses into the list)
    RespondLocal(Source, LocalSet, bool),
    /// the tab changed, or the Import tab changed install: close the beatmap dialog
    ImportClosed,
}

/// Whether a search answer is a result list ("count\nrows", count ≥ 0).
pub fn is_result(body: &str) -> bool {
    body.split('\n')
        .next()
        .and_then(|l| l.trim().parse::<i64>().ok())
        .is_some_and(|n| n >= 0)
}

/// One search result (the server's line: file|artist|title|creator|status|rating|updated|set|thread|video|storyboard|size|size
/// without video|difficulties "name@mode,…").
#[derive(Clone, Debug, PartialEq)]
pub struct OnlineMap {
    pub server_file: String,
    pub artist: String,
    pub title: String,
    pub creator: String,
    /// stable's SubmissionStatus: 4 ranked, 5 approved, 6 qualified, 7 loved, 2 pending / anything else
    pub status: u8,
    pub rating: f32,
    pub updated: String,
    pub set_id: u32,
    pub thread_id: u32,
    pub post_id: u32,
    /// the difficulty it was looked up by (0: none)
    pub beatmap_id: u32,
    pub has_video: bool,
    pub has_storyboard: bool,
    pub size: u64,
    pub size_no_video: u64,
    pub diffs: Vec<String>,
}

impl OnlineMap {
    /// `None` where stable's parser throws (a bad number), which ends the list there.
    pub fn parse(line: &str) -> Option<Self> {
        let a: Vec<&str> = line.split('|').collect();
        let g = |i: usize| a.get(i).copied();
        let status = match g(4)? {
            "1" => 4,
            "2" => 5,
            "3" => 6,
            "4" => 7,
            _ => 2,
        };
        let has_video = g(9)? == "1";
        let size_no_video = if has_video && g(12).is_some_and(|v| !v.is_empty()) {
            g(12)?.parse().ok()?
        } else {
            0
        };
        Some(Self {
            server_file: g(0)?.into(),
            artist: g(1)?.into(),
            title: g(2)?.into(),
            creator: g(3)?.into(),
            status,
            rating: g(5)?.trim().parse().unwrap_or(0.0),
            updated: g(6).map_or_else(String::new, us_date),
            set_id: g(7)?.parse().ok()?,
            thread_id: g(8)?.parse().ok()?,
            post_id: 0,
            beatmap_id: 0,
            has_video,
            has_storyboard: g(10)? == "1",
            size: g(11)?.parse().ok()?,
            size_no_video,
            diffs: g(13).map_or(vec![], |d| d.split(',').map(String::from).collect()),
        })
    }

    /// "<set> <artist> - <title>.osz" (".osz2" for osz2 files), Windows-invalid characters removed
    pub fn filename(&self) -> String {
        let ext = if self.server_file.contains(".osz2") {
            "osz2"
        } else {
            "osz"
        };
        format!("{} {} - {}.{ext}", self.set_id, self.artist, self.title)
            .chars()
            .filter(|&c| c >= ' ' && !"\"<>|:*?\\/".contains(c))
            .collect()
    }
}

/// The server's date as .NET's default en-US `DateTime.ToString()` ("M/d/yyyy h:mm:ss AM"); unparseable: kept as sent.
/// shortcut: stable falls back to the current time for an unparseable date and converts a zoned one to local time.
fn us_date(s: &str) -> String {
    let n: Vec<u32> = s
        .split(|c: char| !c.is_ascii_digit())
        .filter(|p| !p.is_empty())
        .filter_map(|p| p.parse().ok())
        .collect();
    if n.len() < 6 || n[0] < 1000 {
        return s.to_string();
    }
    let (h12, ap) = (
        if n[3].is_multiple_of(12) {
            12
        } else {
            n[3] % 12
        },
        if n[3] < 12 { "AM" } else { "PM" },
    );
    format!(
        "{}/{}/{} {h12}:{:02}:{:02} {ap}",
        n[1], n[2], n[0], n[4], n[5]
    )
}

/// A result row: slot y (from, to, start, duration ease out), shown at, leaving (start, dim = 1000 ms fade / dispose = 300 ms fade
/// + 50 right), hover (on, since, bg alpha then), the thumbnail (arrived at), download progress, the green flash of a download start
#[derive(Clone)]
struct Row {
    map: OnlineMap,
    exists: bool,
    y: (f32, f32, f64, f64),
    born: f64,
    leaving: Option<(f64, bool)>,
    hov: (bool, f64, f32),
    thumb: Option<(Arc<Image>, f64)>,
    thumb_asked: bool,
    progress: Option<f64>,
    dl_at: Option<f64>,
}

/// One frame's input: mouse in window px, held buttons, key presses for the search box, Enter / Esc presses; `taken`: an overlay has the mouse;
/// `leaving`: fading out to another screen, so clicks are refused but hovers go on (as in stable).
/// `chat`: the chat is open (the search box gives up its focus then)
pub struct In<'a> {
    pub mouse: (f32, f32),
    pub buttons: i32,
    pub wheel: f32,
    pub edits: &'a [Edit],
    pub enter: bool,
    pub escape: bool,
    pub taken: bool,
    pub leaving: bool,
    pub chat: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
/// `Regular` is pText's default face (Aller Light from 20 pt, plain Aller below); `Button` is a pButton's explicit plain Aller.
enum Face {
    Regular,
    Light,
    Button,
    Bold,
    Awesome,
}

/// Linear alpha fade from the value at the change.
#[derive(Clone, Copy)]
struct Fade {
    from: f32,
    to: f32,
    t0: f64,
    dur: f64,
}
impl Fade {
    fn at(&self, now: f64) -> f32 {
        self.from + (self.to - self.from) * prog(now, self.t0, self.dur.max(1e-9))
    }
    fn go(&mut self, to: f32, dur: f64, now: f64) {
        *self = Fade {
            from: self.at(now),
            to,
            t0: now,
            dur,
        }
    }
}

pub struct Direct {
    /// cfg MenuParallax: the background follows the mouse
    pub parallax: bool,
    fonts: HashMap<Face, fontdue::Font>,
    text: HashMap<(String, u32, Face, bool), Arc<Image>>,
    l: HashMap<&'static str, String>,
    caps: Option<(Sp, Sp, Sp)>,
    full: Option<Sp>,
    empty: Option<Sp>,
    spinner: Option<Sp>,
    /// `selection-ranked/approved/loved/question`, `mode-osu/taiko/fruits/mania-small`, `levelbar`
    status_icons: [Option<Sp>; 4],
    mode_icons: [Option<Sp>; 4],
    levelbar: Option<Sp>,
    rows: Vec<Row>,
    gone_rows: Vec<Row>,
    scroll: Scroll,
    page: u32,
    more: bool,
    info_text: Option<String>,
    events: Vec<Event>,
    /// library set ids (rows of maps you have are blue, no hover)
    have: std::collections::HashSet<u32>,
    responding: Option<u32>,
    release_on: Option<(usize, (f32, f32))>,
    /// drag-scrolling of the results
    drag: Drag,
    /// scrollbar thumb alpha, shown
    thumb_a: Fade,
    thumb_shown: bool,
    thumb_hov: bool,
    back: BackButton,
    bg: Option<Arc<Image>>,
    dark: f32,
    query: String,
    query_edit: TextEdit,
    last_search: Option<String>,
    next_search: f64,
    searching: bool,
    failed: bool,
    info: &'static str,
    spinner_a: Fade,
    /// a new search asked for while one was waiting on its response (osmium): it runs in place of that response
    queued: bool,
    status: usize,
    mode: usize,
    show_dl: bool,
    check_at: f64,
    /// open list (dropdown, since), closing list (dropdown, since, age at close), hovered row, header hovers, pressed row
    drop: Option<(usize, f64)>,
    drop_close: Option<(usize, f64, f64)>,
    drop_hov: Option<usize>,
    head_hov: [(bool, f64); 2],
    drop_press: Option<(usize, (f32, f32))>,
    /// button hovers (on, since), white flashes, pressed control (index: 0..3 buttons, 3 checkbox) and where
    btn_hov: [(bool, f64); 3],
    flash: [f64; 3],
    press: Option<(usize, (f32, f32))>,
    since: f64,
    prev_t: f64,
    /// the search box has the focus (not while the chat is open), and when it last lost it
    focused: bool,
    unfocused_at: f64,
    prev_buttons: i32,
    overlay_buttons: i32,
    inputs: Vec<Input>,
    vw: f32,
    /// the installs maps can be imported from (the tabs show when there is one), the tabs' hovers, the pressed tab, the Import tab
    /// (made on its first visit, kept after) and whether it is the one shown
    sources: Vec<Source>,
    tab_hov: [bool; 2],
    tab_press: Option<usize>,
    import: Option<Box<import::ImportTab>>,
    on_import: bool,
    /// there is somewhere to search (a mirror or bancho server): else the osu!direct tab is greyed out and Import is the one shown
    online: bool,
    /// NXUI: the title screen as it draws itself this frame (set by the caller: osu!direct is then a panel over it), and when the
    /// panel started sliding out
    pub nxui_behind: Option<Vec<Cmd>>,
    nxui_out: Option<f64>,
    /// NXUI: when the panel started sliding in (`since` starts over whenever the search box gets its focus back)
    nxui_at: f64,
    /// NXUI: the title screen's osu!direct tab (`menu-osudirect`), which the panel carries on its left edge
    nxui_tab: Option<Sp>,
}

impl Direct {
    /// The skin changed: its sprites, keeping the screen's state.
    pub fn reskin(&mut self, skin: &SkinLookup, res: &[&Resources]) {
        self.caps = button_caps(skin);
        self.back = BackButton::new(skin, res, true)
    }
    /// `l`: the localised string for a key; `bg`: the menu background and its current darkness (eased from there).
    pub fn new(
        skin: &SkinLookup,
        res: &[&Resources],
        l: impl Fn(&str) -> String,
        bg: Option<(Arc<Image>, f32)>,
        now: f64,
    ) -> Self {
        let font = |n: &str| {
            res.iter()
                .find_map(|r| r.bytes(n))
                .and_then(|b| fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok())
        };
        let fonts = [
            (Face::Regular, "Aller"),
            (Face::Light, "Aller_Lt"),
            (Face::Button, "Aller"),
            (Face::Bold, "Aller_Bd"),
            (Face::Awesome, "FontAwesome"),
        ]
        .into_iter()
        .filter_map(|(f, n)| Some((f, font(n)?)))
        .collect();
        let get = |n: &str| {
            skin.find_in(n, osm_assets::Source::Builtin).map(|f| Sp {
                img: Arc::new(f.img),
                scale: f.scale,
            })
        };
        let status_icons = [
            "selection-ranked",
            "selection-approved",
            "selection-loved",
            "selection-question",
        ]
        .map(get);
        let mode_icons = [
            "mode-osu-small",
            "mode-taiko-small",
            "mode-fruits-small",
            "mode-mania-small",
        ]
        .map(get);
        let keys = [
            "SongSelection_TypeToBegin",
            "General_Searching",
            "General_Loading",
            "OnlineSelection_Status",
            "OnlineSelection_Mode",
            "OnlineSelection_ShowAlreadyDownloadedMaps",
            "SongSelection_MatchesFound",
            "SongSelection_MatchFound",
        ]
        .into_iter()
        .chain(BUTTONS.iter().map(|b| b.0))
        .chain(STATUS.iter().map(|s| s.0));
        let l = keys.map(|k| (k, l(k))).collect();
        let (bg, dark) = bg.map_or((None, 0.4), |(b, d)| (Some(b), d));
        Self {
            parallax: true,
            fonts,
            text: HashMap::new(),
            l,
            caps: button_caps(skin),
            full: get("circle-full"),
            empty: get("circle-empty"),
            spinner: get("searching"),
            back: BackButton::new(skin, res, true),
            bg,
            dark,
            status_icons,
            mode_icons,
            levelbar: get("levelbar"),
            rows: vec![],
            gone_rows: vec![],
            scroll: Scroll {
                pos: 0.0,
                vel: 0.0,
                decay: -0.98,
                max: 0.0,
            },
            page: 0,
            more: false,
            info_text: None,
            events: vec![],
            have: Default::default(),
            responding: None,
            release_on: None,
            drag: Drag::default(),
            thumb_a: Fade {
                from: 0.0,
                to: 0.0,
                t0: now,
                dur: 50.0,
            },
            thumb_shown: false,
            thumb_hov: false,
            query: String::new(),
            query_edit: TextEdit::default(),
            last_search: None,
            next_search: -1.0,
            searching: false,
            failed: false,
            info: "SongSelection_TypeToBegin",
            queued: false,
            spinner_a: Fade {
                from: 0.0,
                to: 0.0,
                t0: now,
                dur: 0.0,
            },
            // the status list starts on All, then the screen's start selects Ranked (searching)
            status: 1,
            mode: 0,
            show_dl: false,
            check_at: f64::MIN,
            drop: None,
            drop_close: None,
            drop_hov: None,
            head_hov: [(false, f64::MIN); 2],
            drop_press: None,
            btn_hov: [(false, f64::MIN); 3],
            flash: [f64::MIN; 3],
            press: None,
            since: now,
            focused: true,
            unfocused_at: f64::MIN,
            prev_t: now,
            prev_buttons: 0,
            overlay_buttons: 0,
            inputs: vec![],
            vw: 640.0,
            sources: vec![],
            tab_hov: [false; 2],
            tab_press: None,
            import: None,
            on_import: false,
            online: available(),
            nxui_behind: None,
            nxui_out: None,
            nxui_at: now,
            nxui_tab: get("menu-osudirect"),
        }
    }

    /// The installs maps can be imported from (the osu!direct / Import tabs show when there is one).
    pub fn set_import_sources(&mut self, sources: Vec<Source>) {
        self.sources = sources
    }
    /// Tab `k`'s box (virtual units; 0 osu!direct, 1 Import), styled like the dropdown headers: top right, above the downloads panel
    /// (y ≥ 50): beside the buttons when there is room, else above them (4:3, 16:10).
    fn tab_rect(&self, k: usize) -> [f32; 4] {
        let left = self.vw - 8.0 - 2.0 * (TAB_W + 4.0) + 4.0;
        let (x, y) = (
            left + k as f32 * (TAB_W + 4.0),
            if left >= BUTTONS[2].1 - squeeze(self.vw) + 108.0 {
                22.5
            } else {
                2.0
            },
        );
        [x, y, x + TAB_W, y + 15.0]
    }
    /// The Import tab is the current one.
    fn import_tab(&self) -> bool {
        self.on_import
    }
    /// An install's sets (the Import tab's list), or why they couldn't be read.
    pub fn import_list(&mut self, now: f64, source: Source, sets: Result<Vec<LocalSet>, String>) {
        if let Some(o) = self.import.as_mut() {
            o.set_list(now, source, sets)
        }
    }
    /// A set's import finished (`ok`: copied into Songs/).
    pub fn imported(&mut self, now: f64, source: Source, folder: &str, ok: bool) {
        let vw = self.vw;
        if let Some(o) = self.import.as_mut() {
            o.imported(now, source, folder, ok, vw)
        }
    }
    /// A set being imported has `p` (0..1) of its bytes copied: its row's green bar.
    pub fn import_progress(&mut self, source: Source, folder: &str, p: f64) {
        if let Some(o) = self.import.as_mut() {
            o.copy_progress(source, folder, p)
        }
    }
    /// The beatmap dialog's Import: every ticked set when the dialog's is ticked, else that set (unless it is in osmium or importing).
    pub fn import_pick(&mut self, now: f64, folder: &str) {
        let Some(mut o) = self.import.take() else {
            return;
        };
        o.import_from_dialog(self, now, folder);
        self.import = Some(o);
    }
    /// The Import tab's rows for the osu!direct panel (on either tab): the sets being imported.
    pub fn import_panel_rows(&self) -> Vec<crate::downloads::Item> {
        self.import.as_ref().map_or(vec![], |o| o.panel_rows())
    }
    /// A ticked set's panel row was clicked (`IMPORT_ROW` ids): untick it; true when it was.
    pub fn import_unpick(&mut self, now: f64, id: u64) -> bool {
        let Some(mut o) = self.import.take() else {
            return false;
        };
        let r = o.unpick(self, now, id);
        self.import = Some(o);
        r
    }
    /// The ticked sets listed under the panel's dialog (newest first; the newest tick is the dialog itself).
    pub fn import_panel_stack(&self) -> Vec<(u64, OnlineMap)> {
        self.import
            .as_ref()
            .filter(|_| self.on_import)
            .map_or(vec![], |o| o.panel_stack())
    }
    /// The Import tab's loaded row thumbnail of a set (the beatmap dialog's stand-in until its large one is read).
    pub fn import_row_thumb(&self, set: u32) -> Option<Arc<Image>> {
        self.import.as_ref().and_then(|o| o.row_thumb(set))
    }
    /// The panel id of a listed set (`IMPORT_ROW` | its hash).
    pub fn import_row_id(source: Source, folder: &str) -> u64 {
        import::row_id(source, folder)
    }

    /// A search: "Searching..." (a new one: page 0, the spinner fades in, the rows dim); none while one runs.
    /// (osmium: a new one while a request is out is queued instead of dropped, so a Display / mode pick made during a search applies)
    fn search(&mut self, now: f64, new: bool) {
        if self.searching {
            if new && !self.failed && crate::extras::enabled() {
                self.queued = true
            }
            return;
        }
        if new {
            (self.page, self.more) = (0, false)
        }
        self.searching = true;
        self.info = if new {
            "General_Searching"
        } else {
            "General_Loading"
        };
        self.info_text = None;
        if new {
            self.spinner_a.go(1.0, 200.0, now);
            for r in &mut self.rows {
                if r.leaving.is_none() {
                    r.leaving = Some((now, true))
                }
            }
        }
        let q: String = self
            .last_search
            .clone()
            .unwrap_or_default()
            .bytes()
            .map(|b| {
                if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
                    (b as char).to_string()
                } else {
                    format!("%{b:02X}")
                }
            })
            .collect();
        self.events.push(Event::Search(format!(
            "r={}&q={q}&m={}&p={}",
            STATUS[self.status].1,
            self.mode as i32 - 1,
            self.page
        )));
    }

    /// The search response (`None`: the request failed). Page 0 replaces the rows; "count\nrow…" (count < 0: "Error: " + line 1);
    /// anything unparseable is dropped silently, keeping the rows read before it.
    pub fn response(&mut self, now: f64, body: Option<&str>) {
        // the answer to a superseded search: dropped, the queued one goes out with the current settings
        if std::mem::take(&mut self.queued) {
            self.searching = false;
            return self.search(now, true);
        }
        if self.page == 0 {
            for mut r in self.rows.drain(..) {
                r.leaving = Some((now, false));
                self.gone_rows.push(r)
            }
            self.scroll = Scroll {
                pos: 0.0,
                vel: 0.0,
                decay: -0.98,
                max: 0.0,
            };
        }
        let lines: Vec<&str> = body.unwrap_or("").split('\n').collect();
        if let Ok(count) = lines[0].trim().parse::<i64>() {
            if count < 0 {
                self.info_text = Some(format!("Error: {}", lines.get(1).unwrap_or(&"")))
            } else {
                for l in lines[1..].iter().filter(|l| !l.is_empty()) {
                    let Some(map) = OnlineMap::parse(l) else {
                        break;
                    };
                    let exists = self.have.contains(&map.set_id);
                    if self.show_dl || !exists {
                        self.rows.push(Row {
                            map,
                            exists,
                            y: (f32::NAN, f32::NAN, now, 0.0),
                            born: now,
                            leaving: None,
                            hov: (false, f64::MIN, 0.0),
                            thumb: None,
                            thumb_asked: false,
                            progress: None,
                            dl_at: None,
                        })
                    }
                }
                self.more = count > 100 && self.page != 39;
                let total = self.page as i64 * 100 + count.min(100);
                let key = if self.more || total != 1 {
                    "SongSelection_MatchesFound"
                } else {
                    "SongSelection_MatchFound"
                };
                let n = if self.more {
                    format!("{total}+")
                } else {
                    total.to_string()
                };
                self.info_text = Some(
                    self.l
                        .get(key)
                        .cloned()
                        .unwrap_or_else(|| key.into())
                        .replace("{0}", &n),
                );
            }
        }
        self.failed = true;
    }

    /// A row thumbnail arrived (or failed: `None`).
    pub fn thumb(&mut self, now: f64, set: u32, img: Option<Image>) {
        let img = img.map(Arc::new);
        for r in self.rows.iter_mut().filter(|r| r.map.set_id == set) {
            if let Some(i) = &img {
                r.thumb = Some((i.clone(), now))
            }
        }
        if let (Some(o), Some(i)) = (self.import.as_mut(), img) {
            o.thumb(now, set, i)
        }
    }

    /// The library's set ids, for the rows' "you have this" look. Rows of sets that just joined it (an import finishing while the
    /// screen is open) leave like a finished download's unless "Show already downloaded maps" is on.
    pub fn set_library(&mut self, now: f64, have: std::collections::HashSet<u32>) {
        for r in self.rows.iter_mut() {
            r.exists = have.contains(&r.map.set_id)
        }
        if !self.show_dl {
            for mut r in self.rows.extract_if(.., |r| r.exists) {
                r.leaving = Some((now, false));
                self.gone_rows.push(r);
                self.failed = true
            }
        }
        self.have = have;
    }
    /// Download progress per set from the download list (`None`: not listed); a row's download that ended successfully removes the row.
    pub fn set_downloads(&mut self, now: f64, progress: impl Fn(u32) -> Option<f64>) {
        for r in &mut self.rows {
            r.progress = progress(r.map.set_id);
            if r.progress.is_none() {
                r.dl_at = None
            }
        }
        let _ = now;
    }
    /// A row's download finished: success removes the row (300 ms fade + 50 right), failure resets it.
    pub fn download_done(&mut self, now: f64, set: u32, ok: bool) {
        if ok {
            if let Some(i) = self.rows.iter().position(|r| r.map.set_id == set) {
                let mut r = self.rows.remove(i);
                r.leaving = Some((now, false));
                self.gone_rows.push(r);
                self.failed = true
            }
        } else {
            for r in self.rows.iter_mut().filter(|r| r.map.set_id == set) {
                (r.progress, r.dl_at) = (None, None)
            }
        }
    }
    /// The beatmap dialog shows this set (a second click on its row downloads it).
    pub fn set_responding(&mut self, set: Option<u32>) {
        self.responding = set
    }
    /// A download of this set started from a row or its dialog: the row flashes green and says "[Downloading]".
    pub fn download_started(&mut self, now: f64, set: u32) {
        for r in self.rows.iter_mut().filter(|r| r.map.set_id == set) {
            r.dl_at = Some(now)
        }
    }

    pub fn take_events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.events)
    }

    fn row_w(vw: f32) -> f32 {
        vw - 150.0
    }

    /// A New / Top Rated / Most Played button: that search, the box back to its default (empty), the status list to Ranked (searches).
    fn preset(&mut self, now: f64, s: &str) {
        self.last_search = Some(s.into());
        self.query.clear();
        self.status = 1;
        self.search(now, true);
    }

    fn drop_rows(j: usize) -> usize {
        if j == 0 {
            STATUS.len()
        } else {
            MODES.len()
        }
    }

    fn drop_row(&self, j: usize, k: usize, now: f64) -> Option<(f32, f32)> {
        let n = Self::drop_rows(j);
        match (self.drop, self.drop_close) {
            (Some((o, t)), _) if o == j => drop_row_motion(k, n, now - t, None),
            (_, Some((o, t, age))) if o == j => drop_row_motion(k, n, age, Some(now - t)),
            _ => None,
        }
    }

    fn close_drop(&mut self, now: f64) {
        if let Some((j, t)) = self.drop.take() {
            self.drop_close = Some((j, now, now - t))
        }
        self.drop_hov = None;
    }

    /// (`vw`: the layout's width, see `squeeze`)
    fn button_rect(i: usize, vw: f32) -> [f32; 4] {
        let x = BUTTONS[i].1 - squeeze(vw);
        [x, 20.0, x + 100.0, 40.0]
    }
    fn check_rect(&mut self, h: f32) -> [f32; 4] {
        let l = self.l["OnlineSelection_ShowAlreadyDownloadedMaps"].clone();
        self.check_rect_for(&l, h)
    }
    fn check_rect_for(&mut self, label: &str, h: f32) -> [f32; 4] {
        let (x, y, s) = CHECK;
        let w = 20.0 * s + self.text_w(label, 15.0 * s, Face::Regular, h);
        [x, y, x + w, y + 16.0 * s]
    }

    /// One frame; returns the sounds to play and the action.
    pub fn update(
        &mut self,
        now: f64,
        i: &In,
        (w, h): (usize, usize),
    ) -> (Vec<&'static str>, Action) {
        let mut sounds = vec![];
        let r = h as f32 / 480.0;
        // NXUI: the panel leaves the screen's left side free, and is laid out in what it covers
        let off = self.nxui_off(w as f32, h as f32);
        let local = In {
            mouse: (i.mouse.0 - off, i.mouse.1),
            ..*i
        };
        let (i, w) = (&local, w - off as usize);
        self.vw = w as f32 / r;
        let dtf = ((now - self.prev_t).clamp(0.0, 100.0) / (1000.0 / 60.0)) as f32;
        self.prev_t = now;
        // toward BackgroundAlpha 0.6 (blackness 0.4)
        let d = 0.4 - self.dark;
        self.dark = if d.abs() > 0.001 {
            self.dark + d * dtf.min(1.0) * 0.04
        } else {
            0.4
        };
        // a press that began here keeps the mouse until its release, also over an overlay (the downloads list): a drag-scroll goes on
        let taken = i.taken && self.prev_buttons == 0;
        // and one an overlay took stays the overlay's until its release: Options closing on its back button's press isn't a press on ours
        self.overlay_buttons = i.buttons & if taken { !0 } else { self.overlay_buttons };
        let buttons = if i.leaving {
            0
        } else {
            i.buttons & !self.overlay_buttons
        };
        let (pressed, released) = (
            buttons & !self.prev_buttons & 3,
            self.prev_buttons & !buttons & 3,
        );
        self.prev_buttons = buttons;
        let m = if taken {
            (-1e4, -1e4)
        } else {
            (i.mouse.0 / r, i.mouse.1 / r)
        };
        let inside = |b: [f32; 4]| m.0 >= b[0] && m.0 < b[2] && m.1 >= b[1] && m.1 < b[3];
        let mut action = Action::None;
        self.inputs.push(Input {
            t: now as i32,
            x: i.mouse.0,
            y: i.mouse.1,
            keys: i.buttons,
        });
        let cut = self.inputs.partition_point(|p| (p.t as f64) < now - 700.0);
        self.inputs.drain(..cut.saturating_sub(1));
        // (the search box keeps following the chat)
        if self.focused == i.chat {
            self.focused = !i.chat;
            if self.focused {
                self.since = now
            } else {
                self.unfocused_at = now
            }
        }
        // the osu!direct / Import tabs (osmium): hover "click-short", a click (release over the pressed tab) switches at once; the Import
        // tab reads the installs on its first visit and keeps its lists and picks after
        // (offline: the Import tab, the osu!direct one greyed out and taking no clicks)
        let mut switch = (!self.online && !self.sources.is_empty() && !self.on_import).then_some(1);
        let quiet = switch.is_some();
        let mut on_tabs = false;
        if !self.sources.is_empty() && self.drop.is_none() {
            for k in (!self.online) as usize..2 {
                let on = inside(self.tab_rect(k));
                on_tabs |= on;
                if on != self.tab_hov[k] {
                    self.tab_hov[k] = on;
                    if on {
                        sounds.push("click-short")
                    }
                }
                if on && pressed != 0 {
                    self.tab_press = Some(k);
                    crate::click::landed()
                }
                if on && released != 0 && self.tab_press == Some(k) {
                    switch = Some(k)
                }
            }
            if released != 0 {
                self.tab_press = None
            }
        }
        if let Some(k) = switch.filter(|&k| (k == 1) != self.on_import) {
            if !quiet {
                sounds.push("click-short-confirm")
            }
            self.on_import = k == 1;
            let mut o = match self.import.take() {
                Some(o) => o,
                None => {
                    // every install is read: the one with more sets is shown
                    self.events
                        .extend(self.sources.iter().map(|&s| Event::ImportScan(s)));
                    Box::new(import::ImportTab::new(now, self.sources.clone()))
                }
            };
            // the beatmap dialog belongs to the tab that opened it
            if self.on_import {
                self.events.push(Event::ImportClosed);
                o.show(self)
            } else {
                o.hide(self, now)
            }
            self.import = Some(o);
            self.drop = None;
        }
        if self.on_import {
            let mut o = self.import.take().expect("the Import tab");
            let (b, p, rl) = if on_tabs {
                (0, 0, 0)
            } else {
                (buttons, pressed, released)
            };
            let leave = o.update(self, now, i, m, b, p, rl, taken, dtf, h as f32, &mut sounds);
            self.import = Some(o);
            return (sounds, if leave { Action::Back } else { Action::None });
        }
        // new results: the spinner fades out, the rows take their slots (moving over the row width in ms, ease out)
        if std::mem::take(&mut self.failed) {
            self.spinner_a.go(0.0, 200.0, now);
            let vw = self.vw;
            for (k, r) in self.rows.iter_mut().enumerate() {
                let slot = k as f32 * 30.0;
                if r.y.1.is_nan() {
                    r.y = (slot, slot, now, 0.0)
                } else if r.y.1 != slot {
                    r.y = (row_y(r, now), slot, now, Self::row_w(vw) as f64)
                }
            }
            self.scroll.max = (self.rows.len() as f32 * 30.0 + 30.0 - 350.0).max(0.0);
            self.searching = false;
        }
        // the box keeps the focus except while the chat is open (stable's MaintainFocus); getting it back restarts the cursor's pulse
        // (checked above)
        // typing; a change searches 600 ms later, Enter at once
        let before = self.query.clone();
        sounds.extend(self.query_edit.apply(&mut self.query, i.edits, true, 0));
        if self.query != before {
            self.next_search = now + 600.0
        }
        if i.enter {
            self.next_search = now
        }
        // (NXUI: so does a click beside the panel)
        if i.escape || (off > 0.0 && pressed != 0 && i.mouse.0 < 0.0) {
            sounds.push("menuback");
            action = Action::Back
        }
        if self.last_search.is_none() {
            self.last_search = Some("Newest".into());
            self.search(now, true);
        } else if self.next_search >= 0.0 && self.next_search <= now {
            let changed = self.last_search.as_deref() != Some(self.query.as_str());
            if self.query.is_empty() {
                if changed
                    && !matches!(
                        self.last_search.as_deref(),
                        Some("Newest" | "Top Rated" | "Most Played")
                    )
                {
                    self.last_search = Some("Newest".into());
                    self.search(now, true)
                }
            } else if !self.searching && changed {
                self.last_search = Some(self.query.clone());
                self.search(now, true);
                self.next_search = -1.0;
            }
        }
        // an open list is on top: its hovered row takes the highlight colour with a "click-short"
        let opt = self.drop.and_then(|(j, _)| {
            let (x, y, bw) = DROPS[j];
            (0..Self::drop_rows(j)).rev().find(|&k| {
                m.0 >= x
                    && m.0 <= x + bw + 2.0
                    && self
                        .drop_row(j, k, now)
                        .is_some_and(|(oy, _)| m.1 >= y + oy && m.1 < y + oy + 17.0)
            })
        });
        if self.drop.is_some() && opt != self.drop_hov {
            if opt.is_some() {
                sounds.push("click-short")
            }
            self.drop_hov = opt
        }
        for (j, &(x, y, bw)) in DROPS.iter().enumerate() {
            let on = opt.is_none()
                && self.drop.is_none_or(|d| d.0 == j)
                && inside([x, y, x + bw + 2.0, y + 15.0]);
            if on != self.head_hov[j].0 {
                self.head_hov[j] = (on, now);
                if on {
                    sounds.push("click-short")
                }
            }
        }
        for b in 0..3 {
            let on = self.drop.is_none() && inside(Self::button_rect(b, self.vw));
            if on != self.btn_hov[b].0 {
                self.btn_hov[b] = (on, now);
                if on {
                    sounds.push("click-short")
                }
            }
        }
        let check = self.check_rect(h as f32);
        // results: the wheel scrolls (100 per notch, from the scroll's target), the end of the list loads the next page; a row of a map
        // you don't have lights up (bg alpha 25 → 50 over 100 ms, "click-short"); a click (on release over it) opens its dialog
        let dt = (dtf * 1000.0 / 60.0).max(0.0);
        let pane = [0.0, 82.0, self.vw - 124.0, 432.0];
        let in_pane = self.drop.is_none() && inside(pane);
        if in_pane && i.wheel != 0.0 && !crate::click::held() {
            // (not while a press on a clickable is held, as stable's scroll areas)
            if self.scroll.vel * i.wheel > 0.0 {
                self.scroll.vel = 0.0
            }
            let to = self.scroll.target() - 100.0 * i.wheel;
            self.scroll.go(to, 0.0);
        }
        let thumb = self.scrollbar();
        self.drag.update(
            &mut self.scroll,
            buttons,
            pressed,
            m,
            in_pane && opt.is_none(),
            taken,
            pane,
            thumb,
            dt,
        );
        if self.drag.grab.is_none() {
            self.scroll.step(dt)
        }
        self.thumb_hov = !taken
            && self.drop.is_none()
            && self
                .scrollbar()
                .is_some_and(|(x, y, h)| m.0 >= x && m.0 < x + 6.0 && m.1 >= y && m.1 < y + h);
        // the thumb shows (50 ms fade) while the mouse is over the results or they scroll
        let shown = self.scrollbar().is_some()
            && (inside(pane) || self.scroll.vel.abs() > 0.01 || self.drag.grab.is_some());
        if shown != self.thumb_shown {
            self.thumb_shown = shown;
            self.thumb_a.go(if shown { 1.0 } else { 0.0 }, 50.0, now)
        }
        if self.more
            && !self.searching
            && self.scroll.pos >= self.scroll.max
            && !self.rows.is_empty()
        {
            self.page += 1;
            self.search(now, false)
        }
        let rw = Self::row_w(self.vw);
        // a row dimmed by a new search takes hovers and clicks until its fade-out has made it invisible (stable's sprites stop at alpha 0.001)
        let visible = |r: &Row| {
            r.leaving
                .is_none_or(|(t, _)| 1.0 - prog(now, t, 1000.0) > 0.001)
        };
        let over_row = if in_pane {
            self.rows.iter().position(|r| {
                let y = 82.0 + row_y(r, now) - self.scroll.pos;
                visible(r) && m.0 >= 10.0 && m.0 < 10.0 + rw && m.1 >= y && m.1 < y + 28.0
            })
        } else {
            None
        };
        for (k, row) in self.rows.iter_mut().enumerate() {
            let on = over_row == Some(k);
            if on != row.hov.0 && !row.exists {
                if on {
                    sounds.push("click-short")
                }
                if on || row.progress.is_none() {
                    row.hov = (on, now, row_alpha(row, now))
                }
            }
        }
        let (back_hov, back_click) = self.back.update(
            now,
            m,
            pressed != 0 && self.drop.is_none(),
            None,
            &mut sounds,
        );
        if back_click {
            action = Action::Back
        }
        // presses: a list's row waits for its release within 10 units; anywhere else closes the list. A header opens its list;
        // buttons and the checkbox click on release over themselves (pSprite click confirmation)
        if pressed != 0 {
            if self.drop.is_some() {
                if let Some(k) = opt {
                    self.drop_press = Some((k, m));
                    crate::click::landed()
                } else {
                    self.close_drop(now)
                }
            } else if let Some(j) = (0..2).find(|&j| self.head_hov[j].0) {
                (self.drop, self.drop_close) = (Some((j, now)), None);
                sounds.push("select-expand");
            } else if let Some(b) = (0..3).find(|&b| self.btn_hov[b].0) {
                self.press = Some((b, m));
                crate::click::landed()
            } else if inside(check) {
                self.press = Some((3, m));
                crate::click::landed()
            } else if let Some(k) = over_row {
                self.release_on = Some((k, m))
            }
        }
        if released != 0 {
            if let (Some((k, p)), Some((j, _))) = (self.drop_press.take(), self.drop) {
                if opt == Some(k) && (m.0 - p.0).hypot(m.1 - p.1) < 10.0 {
                    sounds.push("click-short-confirm");
                    self.close_drop(now);
                    if j == 0 {
                        self.status = k
                    } else {
                        self.mode = k
                    }
                    if self.last_search.as_deref().is_none_or(str::is_empty) {
                        self.last_search = Some("Newest".into())
                    }
                    self.search(now, true);
                }
            }
            // a row clicks on release over it within 10 units of the press (so a drag-scroll doesn't open it)
            if let (Some((k, p)), true) = (self.release_on.take(), over_row.is_some()) {
                if over_row == Some(k) && (m.0 - p.0).hypot(m.1 - p.1) < 10.0 {
                    sounds.push("click-short-confirm");
                    let map = self.rows[k].map.clone();
                    self.events.push(if self.responding == Some(map.set_id) {
                        Event::Download(map)
                    } else {
                        Event::Respond(map)
                    });
                }
            }
            if let Some((c, _)) = self.press.take() {
                if c < 3 && inside(Self::button_rect(c, self.vw)) {
                    sounds.push("!click-short-confirm");
                    self.flash[c] = now;
                    self.preset(now, BUTTONS[c].3);
                } else if c == 3 && inside(check) {
                    self.show_dl = !self.show_dl;
                    self.check_at = now;
                    sounds.push(if self.show_dl {
                        "!check-on"
                    } else {
                        "!check-off"
                    });
                    self.search(now, true);
                }
            }
        }
        let _ = back_hov;
        (sounds, action)
    }

    /// The scrollbar thumb (x, y, height) in virtual units while the results are taller than their 350 high area: 6 wide, 8 from
    /// the area's right, height 350²/content − 4 (at least 14), moving over the area minus its height and 4.
    fn scrollbar(&self) -> Option<(f32, f32, f32)> {
        scrollbar_of(&self.scroll, self.vw)
    }

    /// pSpriteText at stable `size`: pt = size·H/768, px = pt·4/3; shadowed unless `plain`.
    fn text_img(
        &mut self,
        s: &str,
        size: f32,
        face: Face,
        h: f32,
        plain: bool,
    ) -> Option<Arc<Image>> {
        let px = size * h / 768.0 * 4.0 / 3.0;
        let face = if face == Face::Regular && size * h / 768.0 >= 20.0 {
            Face::Light
        } else {
            face
        };
        let key = (s.to_string(), (px * 16.0) as u32, face, plain);
        if let Some(i) = self.text.get(&key) {
            return Some(i.clone());
        }
        let img = wrapped_text(self.fonts.get(&face)?, s, px, None)?;
        let img = Arc::new(if plain {
            img
        } else {
            shadowed(&img, px * 0.75)
        });
        self.text.insert(key, img.clone());
        Some(img)
    }

    fn text_w(&mut self, s: &str, size: f32, face: Face, h: f32) -> f32 {
        self.text_img(s, size, face, h, true)
            .map_or(0.0, |i| i.w as f32 * 480.0 / h)
    }

    /// Text at virtual (x, y) with origin (ax, ay) of its box.
    #[allow(clippy::too_many_arguments)]
    fn text(
        &mut self,
        cv: &mut Canvas,
        s: &str,
        size: f32,
        face: Face,
        (x, y): (f32, f32),
        (ax, ay): (f32, f32),
        rgb: [u8; 3],
        alpha: f32,
        plain: bool,
    ) {
        if s.is_empty() || alpha <= 0.0 {
            return;
        }
        let (h, r) = (cv.h as f32, cv.h as f32 / 480.0);
        let Some(img) = self.text_img(s, size, face, h, plain) else {
            return;
        };
        let (iw, ih) = (img.w as f32, img.h as f32);
        cv.cmds.push(Cmd::Sprite {
            img,
            cx: (x * r - iw * ax).round() + iw / 2.0,
            cy: (y * r - ih * ay).round() + ih / 2.0,
            w: iw,
            h: ih,
            ang: 0.0,
            uv: [0.0, 0.0, 1.0, 1.0],
            tint: rgb.map(|v| v as f32 / 255.0),
            alpha,
            additive: false,
        });
    }

    fn sprite(cv: &mut Canvas, s: &Sp, (cx, cy): (f32, f32), scale: f32, rgb: [u8; 3], alpha: f32) {
        if alpha <= 0.0 {
            return;
        }
        let k = 0.625 / s.scale as f32 * scale * cv.h as f32 / 480.0;
        cv.cmds.push(Cmd::Sprite {
            img: s.img.clone(),
            cx,
            cy,
            w: s.img.w as f32 * k,
            h: s.img.h as f32 * k,
            ang: 0.0,
            uv: [0.0, 0.0, 1.0, 1.0],
            tint: rgb.map(|v| v as f32 / 255.0),
            alpha,
            additive: false,
        });
    }

    /// The result rows in their scroll area (clipped), leaving rows included.
    fn draw_rows(&mut self, cv: &mut Canvas, now: f64) {
        let r = cv.h as f32 / 480.0;
        let (vw, rw) = (self.vw, Self::row_w(self.vw));
        cv.cmds.push(Cmd::Clip(Some([
            0.0,
            82.0 * r,
            (vw - 124.0) * r,
            432.0 * r,
        ])));
        self.gone_rows.retain(|g| {
            g.leaving
                .is_some_and(|(t, dim)| now - t < if dim { 1000.0 } else { 300.0 })
        });
        // (the results are away on the Import tab)
        let hidden = self.on_import;
        let rows: Vec<(usize, bool)> = (0..if hidden { 0 } else { self.rows.len() })
            .map(|k| (k, false))
            .chain((0..self.gone_rows.len()).map(|k| (k, true)))
            .collect();
        for (k, gone) in rows {
            let row = if gone {
                &self.gone_rows[k]
            } else {
                &self.rows[k]
            };
            // fade in over 300 ms; leaving: out over 1000 (dimmed) / 300 (+ 50 right)
            let (mut a, mut dx) = (prog(now, row.born, 300.0), 0.0);
            if let Some((t, dim)) = row.leaving {
                let k = prog(now, t, if dim { 1000.0 } else { 300.0 });
                a *= 1.0 - k;
                if !dim {
                    dx = 50.0 * k
                }
            }
            if a <= 0.0 {
                continue;
            }
            let (x, y) = (10.0 + dx, 82.0 + row_y(row, now) - self.scroll.pos);
            if y > 432.0 || y + 30.0 < 82.0 {
                continue;
            }
            let map = row.map.clone();
            let bg = row_colour(row, now, rw);
            let (progress, thumb, born, downloading) = (
                row.progress,
                row.thumb.clone(),
                row.born,
                row.dl_at.is_some() || row.progress.is_some(),
            );
            let ranked_order = ![2, 5, 4].contains(&STATUS[self.status].1);
            let sub = format!(
                "{}{}",
                if ranked_order {
                    "Ranked: "
                } else {
                    "Last Updated: "
                },
                map.updated
            );
            self.draw_row(
                cv,
                (x, y),
                rw,
                a,
                &map,
                bg,
                progress,
                thumb,
                born,
                if downloading { " [Downloading]" } else { "" },
                &sub,
                true,
                now,
            );
            // a thumbnail is asked for 500 ms after the row appears
            if !gone && !self.rows[k].thumb_asked && now - self.rows[k].born >= 500.0 {
                self.rows[k].thumb_asked = true;
                self.events.push(Event::Thumb(map.set_id))
            }
        }
        self.draw_scrollbar(cv, self.scrollbar(), self.thumb_a.at(now), self.thumb_hov);
        cv.cmds.push(Cmd::Clip(None));
    }

    /// The scrollbar thumb: white, YellowGreen while hovered.
    fn draw_scrollbar(&self, cv: &mut Canvas, bar: Option<(f32, f32, f32)>, a: f32, hov: bool) {
        let r = cv.h as f32 / 480.0;
        if let (Some((x, y, th)), true) = (bar, a > 0.0) {
            cv.cmds.push(crate::extras::nxui::thumb(
                [x * r, y * r, (x + 6.0) * r, (y + th) * r],
                r,
                if hov {
                    [154.0, 205.0, 50.0]
                } else {
                    [255.0; 3]
                },
                a,
            ))
        }
    }

    /// One result row at (x, y), alpha `a`: its background `bg`, download `progress`, thumbnail, status icon, title + `suffix`, creator,
    /// the `sub` line, difficulty icons and (`bar`) the rating bar.
    #[allow(clippy::too_many_arguments)]
    fn draw_row(
        &mut self,
        cv: &mut Canvas,
        (x, y): (f32, f32),
        rw: f32,
        a: f32,
        map: &OnlineMap,
        (bgc, bga): ([u8; 3], f32),
        progress: Option<f64>,
        thumb: Option<(Arc<Image>, f64)>,
        born: f64,
        suffix: &str,
        sub: &str,
        bar: bool,
        now: f64,
    ) {
        let r = cv.h as f32 / 480.0;
        let rect = |cv: &mut Canvas, x0: f32, y0: f32, w: f32, h: f32, c: [u8; 3], al: f32| {
            if al > 0.0 && w > 0.0 {
                cv.rect(
                    x0 * r,
                    y0 * r,
                    (x0 + w) * r,
                    (y0 + h) * r,
                    c.map(f32::from),
                    al,
                    false,
                )
            }
        };
        rect(cv, x, y, rw, 28.0, bgc, bga * a);
        if let Some(p) = progress {
            rect(
                cv,
                x,
                y,
                p as f32 * rw,
                28.0,
                [163, 236, 85],
                200.0 / 255.0 * a,
            )
        }
        // thumbnail (1x JPEG at 0.65), fading in over 400 ms when it arrives
        if let Some((img, t)) = thumb {
            let (tw, th) = (img.w as f32 * 0.65 * 0.625, img.h as f32 * 0.65 * 0.625);
            cv.cmds.push(Cmd::Sprite {
                img,
                cx: (x + tw / 2.0) * r,
                cy: (y + th / 2.0) * r,
                w: tw * r,
                h: th * r,
                ang: 0.0,
                uv: [0.0, 0.0, 1.0, 1.0],
                tint: [1.0; 3],
                alpha: a * prog(now, t, 400.0),
                additive: false,
            });
        }
        let icon = match map.status {
            4 => 0,
            5 | 6 => 1,
            7 => 2,
            _ => 3,
        };
        if let Some(s) = self.status_icons[icon].clone() {
            Self::sprite(cv, &s, ((x + rw - 12.0) * r, (y + 19.0) * r), 0.8, WHITE, a)
        }
        let title = if map.artist.is_empty() {
            map.title.clone()
        } else {
            format!("{} - {}", map.artist, map.title)
        } + suffix;
        // (NXUI: a title too long for the room before the creator's name scrolls there, its ends fading, as the downloads panel's
        // names do; stable lets it run under the name)
        let hf = cv.h as f32;
        let room = rw - 32.0 - self.text_w(&map.creator, 12.0, Face::Bold, hf) - 6.0;
        match self
            .text_img(&title, 12.0, Face::Bold, hf, false)
            .filter(|i| crate::extras::nxui::on() && room > 0.0 && i.w as f32 / r > room)
        {
            Some(img) => crate::downloads::marquee_image(
                cv,
                img,
                (x + 32.0, y),
                room,
                WHITE,
                a,
                (now, born),
                None,
            ),
            None => self.text(
                cv,
                &title,
                12.0,
                Face::Bold,
                (x + 32.0, y),
                (0.0, 0.0),
                WHITE,
                a,
                false,
            ),
        }
        self.text(
            cv,
            &map.creator,
            12.0,
            Face::Bold,
            (x + rw, y),
            (1.0, 0.0),
            WHITE,
            a,
            false,
        );
        self.text(
            cv,
            sub,
            10.0,
            Face::Regular,
            (x + 32.0, y + 11.0),
            (0.0, 0.0),
            WHITE,
            a,
            false,
        );
        // difficulty icons from the right (Width − 60, 20 apart, at most 13): the mode after '@' (none: taiko's, as stable starts it)
        let mut ix = rw - 60.0;
        let mut mode = 1;
        for d in map.diffs.iter().rev() {
            if let Some(p) = d.rfind('@').filter(|&p| p > 0 && p < d.len() - 1) {
                mode = match &d[p + 1..] {
                    "1" => 1,
                    "2" => 2,
                    "3" => 3,
                    _ => 0,
                }
            }
            if let Some(s) = self.mode_icons[mode].clone() {
                let k = 0.625 / s.scale as f32 * 0.78;
                let (iw, ih) = (s.img.w as f32 * k, s.img.h as f32 * k);
                cv.cmds.push(Cmd::Sprite {
                    img: s.img.clone(),
                    cx: (x + ix + iw / 2.0) * r,
                    cy: (y + 19.0) * r,
                    w: iw * r,
                    h: ih * r,
                    ang: 0.0,
                    uv: [0.0, 0.0, 1.0, 1.0],
                    tint: [1.0; 3],
                    alpha: a,
                    additive: false,
                });
            }
            ix -= 20.0;
            if ix < rw - 70.0 - 240.0 {
                break;
            }
        }
        // rating bar (ranked / approved / loved): `levelbar` cut to 180 wide and mirrored, black (square left end, rounded right), then
        // the rating's colour 180·(rating − 4)/6 wide growing over rating·100 ms (ease out). Stable mirrors that one too, but its grow
        // (a scale 0 → 1) overwrites the mirroring, so it draws unmirrored: rounded left end, square right
        // shortcut: unmirrored from its first frame (stable's very first frame may still be mirrored)
        if let (Some(lb), true) = (
            self.levelbar.clone(),
            bar && [4, 5, 7].contains(&map.status),
        ) {
            let col = if map.rating > 9.0 {
                [250, 83, 38]
            } else if map.rating > 8.0 {
                [250, 218, 38]
            } else if map.rating > 7.0 {
                [38, 123, 250]
            } else {
                [178, 207, 222]
            };
            let tw = lb.img.w as f32 / lb.scale as f32;
            let bar = |cv: &mut Canvas, dw: f32, sx: f32, c: [u8; 3], mirrored: bool| {
                let dw = dw.clamp(0.0, tw);
                if dw <= 0.0 || sx <= 0.0 {
                    return;
                }
                let (bw, bh) = (dw * 0.625 * sx, lb.img.h as f32 / lb.scale as f32 * 0.625);
                cv.cmds.push(Cmd::Sprite {
                    img: lb.img.clone(),
                    cx: (x + bw / 2.0) * r,
                    cy: (y + 23.0 + bh / 2.0) * r,
                    w: bw * r,
                    h: bh * r,
                    ang: 0.0,
                    uv: if mirrored {
                        [dw / tw, 0.0, 0.0, 1.0]
                    } else {
                        [0.0, 0.0, dw / tw, 1.0]
                    },
                    tint: c.map(|v| v as f32 / 255.0),
                    alpha: a,
                    additive: false,
                });
            };
            bar(cv, 180.0, 1.0, [0; 3], true);
            bar(
                cv,
                180.0 * (map.rating - 4.0) / 6.0,
                ease_out(prog(now, born, map.rating as f64 * 100.0)),
                col,
                false,
            );
        }
    }

    pub fn draw(&mut self, now: f64, (w, h): (usize, usize), sprites: &Sprites) -> Canvas {
        let mut cv = Canvas::new(w, h, 0);
        let (wf, hf, r) = (w as f32, h as f32, h as f32 / 480.0);
        let mouse = self
            .inputs
            .last()
            .map_or((wf / 2.0, hf / 2.0), |p| (p.x, p.y));
        // NXUI: a panel over the title screen, without a background of its own
        let off = self.nxui_off(wf, hf);
        let wf = wf - off;
        let panel = if crate::extras::nxui::on() {
            self.nxui_backing(&mut cv, wf, now)
        } else {
            None
        };
        if let (None, Some(bg)) = (panel, &self.bg) {
            let (par, zoom) = if self.parallax {
                (
                    ((mouse.0 - wf / 2.0) / 180.0, (mouse.1 - hf / 2.0) / 180.0),
                    1.01,
                )
            } else {
                ((0.0, 0.0), 1.0)
            };
            let s = (wf / bg.w as f32).max(hf / bg.h as f32) * zoom;
            cv.cmds.push(Cmd::Sprite {
                img: bg.clone(),
                cx: wf / 2.0 - par.0,
                cy: hf / 2.0 - par.1,
                w: bg.w as f32 * s,
                h: bg.h as f32 * s,
                ang: 0.0,
                uv: [0.0, 0.0, 1.0, 1.0],
                tint: [1.0 - self.dark; 3],
                alpha: 1.0,
                additive: false,
            });
        }
        let controls = cv.cmds.len();
        // spinner: GameBase's (4:3) manager, under this screen's
        if let Some(sp) = self.spinner.clone() {
            Self::sprite(
                &mut cv,
                &sp,
                (wf / 2.0, 240.0 * r),
                1.0,
                WHITE,
                self.spinner_a.at(now),
            )
        }
        let labels = self.l.clone();
        let l = |k: &str| labels.get(k).cloned().unwrap_or_default();
        let (info, status_l, mode_l, check_l) = (
            l(self.info),
            l("OnlineSelection_Status"),
            l("OnlineSelection_Mode"),
            l("OnlineSelection_ShowAlreadyDownloadedMaps"),
        );
        let info = self.info_text.clone().unwrap_or(info);
        self.text(
            &mut cv,
            &info,
            11.0,
            Face::Bold,
            (20.0, 40.0),
            (0.0, 0.0),
            [154, 205, 50],
            1.0,
            false,
        );
        self.draw_rows(&mut cv, now);
        let buttons: Vec<(String, [u8; 3])> = BUTTONS.iter().map(|b| (l(b.0), b.2)).collect();
        self.draw_buttons(&mut cv, &buttons, self.btn_hov, self.flash, 1.0, now);
        self.text(
            &mut cv,
            &status_l,
            11.0,
            Face::Bold,
            (5.0, 55.0),
            (0.0, 0.0),
            WHITE,
            1.0,
            false,
        );
        self.text(
            &mut cv,
            &mode_l,
            11.0,
            Face::Bold,
            (180.0, 55.0),
            (0.0, 0.0),
            WHITE,
            1.0,
            false,
        );
        self.draw_checkbox(&mut cv, self.show_dl, self.check_at, &check_l, 1.0, now);
        let q = self.query.clone();
        let before = self.query_edit.before_caret(&q).to_string();
        self.draw_search_box(&mut cv, &q, &before, 1.0, now);
        // dropdown headers: (0,0,0,128) box rounded 5, 13 pt text, chevron_down at (width − 8, 8); hovered: (187,17,119)
        let picks = [l(STATUS[self.status].0), MODES[self.mode].to_string()];
        for (j, &(x, y, bw)) in DROPS.iter().enumerate() {
            let (bg, a) = if self.head_hov[j].0 {
                (DARK_PINK, 1.0)
            } else {
                ([0; 3], 128.0 / 255.0)
            };
            rrect(&mut cv, x, y, x + bw + 2.0, y + 15.0, [RAD; 4], bg, a, r);
            self.text(
                &mut cv,
                &picks[j],
                13.0,
                Face::Regular,
                (x + 2.0, y),
                (0.0, 0.0),
                WHITE,
                1.0,
                false,
            );
            self.text(
                &mut cv,
                "\u{f078}",
                14.0,
                Face::Awesome,
                (x + bw - 8.0, y + 8.0),
                (0.5, 0.5),
                WHITE,
                1.0,
                false,
            );
        }
        // the open list: rows (width + 2) × 17, (0,0,0,240), hovered (187,17,119), 12 pt text padded (12, 3) × H/768 px, bold for the
        // current value, a black chevron_right 10 at (6, 9)
        if let Some(j) = self.drop.map(|d| d.0).or(self.drop_close.map(|c| c.0)) {
            let (x0, y0, bw) = DROPS[j];
            let n = Self::drop_rows(j);
            let hov = if self.drop.is_some() {
                self.drop_hov
            } else {
                None
            };
            for k in 0..n {
                let Some((oy, fa)) = self.drop_row(j, k, now) else {
                    continue;
                };
                let ry = y0 + oy;
                let (bg, ba) = if hov == Some(k) {
                    (DARK_PINK, 1.0)
                } else {
                    ([0; 3], 240.0 / 255.0)
                };
                let (top, bottom) = (
                    if k == 0 { RAD } else { 0.0 },
                    if k + 1 == n { RAD } else { 0.0 },
                );
                rrect(
                    &mut cv,
                    x0,
                    ry,
                    x0 + bw + 2.0,
                    ry + 17.0,
                    [top, top, bottom, bottom],
                    bg,
                    ba * fa,
                    r,
                );
                let (text, cur) = if j == 0 {
                    (l(STATUS[k].0), k == self.status)
                } else {
                    (MODES[k].to_string(), k == self.mode)
                };
                self.text(
                    &mut cv,
                    &text,
                    12.0,
                    if cur { Face::Bold } else { Face::Regular },
                    (x0 + 12.0 * 480.0 / 768.0, ry + 3.0 * 480.0 / 768.0),
                    (0.0, 0.0),
                    WHITE,
                    fa,
                    false,
                );
                self.text(
                    &mut cv,
                    "\u{f054}",
                    10.0,
                    Face::Awesome,
                    (x0 + 6.0, ry + 9.0),
                    (0.5, 0.5),
                    [0; 3],
                    fa,
                    false,
                );
            }
        }
        // the Import tab: in place of osu!direct's controls and rows (the background stays)
        if self.on_import {
            cv.cmds.truncate(controls);
            if let Some(mut o) = self.import.take() {
                o.draw(self, &mut cv, now);
                self.import = Some(o)
            }
        }
        // the osu!direct / Import tabs: dropdown-header boxes, the current one dark pink with bold text
        if !self.sources.is_empty() {
            let cur = self.import_tab() as usize;
            for (k, label) in ["osu!direct", "Import"].into_iter().enumerate() {
                let [x0, y0, x1, y1] = self.tab_rect(k);
                let (bg, a) = if k == cur {
                    (DARK_PINK, 1.0)
                } else if self.tab_hov[k] {
                    ([0; 3], 220.0 / 255.0)
                } else {
                    ([0; 3], 128.0 / 255.0)
                };
                // (greyed out offline)
                let ta = if k == 0 && !self.online { 0.35 } else { 1.0 };
                rrect(&mut cv, x0, y0, x1, y1, [RAD; 4], bg, a * ta, r);
                self.text(
                    &mut cv,
                    label,
                    13.0,
                    if k == cur { Face::Bold } else { Face::Regular },
                    ((x0 + x1) / 2.0, y0),
                    (0.5, 0.0),
                    WHITE,
                    ta,
                    false,
                );
            }
        }
        match panel {
            Some(from) => self.nxui_place(&mut cv, from, off, now),
            None => self.back.draw(&mut cv, now, 1.0),
        }
        crate::skinned::draw_cursor_inputs(
            &mut cv,
            sprites,
            &self.inputs,
            now as i32,
            r,
            |x, y| (x + off, y),
        );
        cv
    }

    /// The three 100 × 20 pButtons at (330 / 435 / 540, 20): (label, colour), hovers, white flashes.
    fn draw_buttons(
        &mut self,
        cv: &mut Canvas,
        buttons: &[(String, [u8; 3])],
        hov: [(bool, f64); 3],
        flash: [f64; 3],
        alpha: f32,
        now: f64,
    ) {
        let r = cv.h as f32 / 480.0;
        let Some(caps) = self.caps.clone() else {
            return;
        };
        for (b, (label, col)) in buttons.iter().enumerate() {
            let x = BUTTONS[b].1 - squeeze(self.vw);
            draw_button_sized(
                cv,
                &caps,
                x,
                20.0,
                100.0,
                20.0,
                button_tint(*col, hov[b], flash[b], now),
                alpha,
                r,
            );
            self.text(
                cv,
                label,
                14.0 * 20.0 / 18.0,
                Face::Button,
                (x + 50.0, 30.0),
                (0.5, 0.5),
                WHITE,
                alpha,
                false,
            );
        }
    }

    /// The checkbox at `CHECK`: circle-full / -empty pink at (+8, +8), popping from ×1.2 (on) / ×0.8 (off) over 350 ms since `at`;
    /// the label 15·size CentreLeft at (+20·size, +8).
    fn draw_checkbox(
        &mut self,
        cv: &mut Canvas,
        on: bool,
        at: f64,
        label: &str,
        alpha: f32,
        now: f64,
    ) {
        let (cx, cy, cs) = CHECK;
        self.draw_check(cv, (cx + 8.0, cy + 8.0), cs, on, at, alpha, now);
        self.text(
            cv,
            label,
            15.0 * cs,
            Face::Regular,
            (cx + 20.0 * cs, cy + 8.0),
            (0.0, 0.5),
            WHITE,
            alpha,
            false,
        );
    }

    /// A pCheckbox's box: circle-full / -empty, pink, centred at `c` (virtual), `size`, popping from ×1.2 (on) / ×0.8 (off) to ×1 over
    /// 350 ms (ease out) since it changed at `at`.
    #[allow(clippy::too_many_arguments)]
    fn draw_check(
        &mut self,
        cv: &mut Canvas,
        (cx, cy): (f32, f32),
        size: f32,
        on: bool,
        at: f64,
        alpha: f32,
        now: f64,
    ) {
        let r = cv.h as f32 / 480.0;
        let pop = if at == f64::MIN {
            1.0
        } else {
            let k = ease_out(prog(now, at, 350.0));
            let s0 = if on { 1.2 } else { 0.8 };
            s0 + (1.0 - s0) * k
        };
        if let Some(b) = if on {
            self.full.clone()
        } else {
            self.empty.clone()
        } {
            Self::sprite(cv, &b, (cx * r, cy * r), size * pop, PINK, alpha)
        }
    }

    /// The search box at (20, 20), 300 wide, one line high, with `q` (`before`: the text before the caret).
    fn draw_search_box(&mut self, cv: &mut Canvas, q: &str, before: &str, alpha: f32, now: f64) {
        let (hf, r) = (cv.h as f32, cv.h as f32 / 480.0);
        let (bx, by) = (20.0, 20.0);
        let line = self
            .fonts
            .get(&Face::Bold)
            .and_then(|f| f.horizontal_line_metrics(18.0 * hf / 768.0 * 4.0 / 3.0))
            .map_or(18.0, |m| m.new_line_size / r);
        // focused: (50,50,50,200) with a white border; unfocused: alpha 80, border (180,180,180)
        let (bg_a, border) = if self.focused {
            (200.0, WHITE)
        } else {
            (80.0, [180, 180, 180])
        };
        rrect(
            cv,
            bx,
            by,
            bx + 300.0 - squeeze(self.vw),
            by + line,
            [0.0; 4],
            [50, 50, 50],
            bg_a / 255.0 * alpha,
            r,
        );
        crate::text_edit::text_box(
            [bx, by, bx + 300.0 - squeeze(self.vw), by + line],
            r,
            q,
            false,
        );
        rrect_line(
            cv,
            bx,
            by,
            bx + 300.0 - squeeze(self.vw),
            by + line,
            [0.0; 4],
            2.0,
            border,
            alpha,
            r,
        );
        self.text(
            cv,
            q,
            18.0,
            Face::Bold,
            (bx, by),
            (0.0, 0.0),
            WHITE,
            alpha,
            true,
        );
        // cursor: 2×27 white pixel (×0.625), fading 1 → 0.4 over each second (ease out); none while the box is empty (stable hides it at the
        // length limit, which is 0 here)
        if !q.is_empty() {
            let cur_x = bx + (self.text_w(before, 18.0, Face::Bold, hf) - 3.0).max(0.0);
            let pulse =
                |t: f64| 1.0 - 0.6 * ease_out((((t - self.since) % 1000.0) / 1000.0) as f32);
            // losing the focus fades it out over 50 ms from where the pulse was
            let blink = if self.focused {
                pulse(now)
            } else {
                pulse(self.unfocused_at) * (1.0 - prog(now, self.unfocused_at, 50.0))
            };
            cv.rect(
                cur_x * r,
                (by + 2.0) * r,
                (cur_x + 1.25) * r,
                (by + 2.0 + 16.875) * r,
                [255.0; 3],
                blink * alpha,
                false,
            );
        }
    }
}

/// A results scrollbar thumb (x, y, height) in virtual units while the content is taller than its 350 high area at (0, 82): 6 wide, 8 from
/// the area's right, height 350²/content − 4 (at least 14), moving over the area minus its height and 4.
fn scrollbar_of(sc: &Scroll, vw: f32) -> Option<(f32, f32, f32)> {
    let content = sc.max + 350.0;
    if sc.max <= 0.0 {
        return None;
    }
    let h = (350.0 / content * 350.0 - 4.0).max(14.0);
    Some((
        vw - 124.0 - 8.0,
        82.0 + 2.0 + sc.pos / sc.max * (350.0 - h - 4.0),
        h,
    ))
}

fn row_y(r: &Row, now: f64) -> f32 {
    let (a, b, t0, d) = r.y;
    a + (b - a) * ease_out(if d <= 0.0 { 1.0 } else { prog(now, t0, d) })
}

/// bg alpha (of 255) of a row you don't have: 25, hovered 50, 100 ms from the value at the change
fn row_alpha(r: &Row, now: f64) -> f32 {
    hover_alpha(r.hov, now)
}
/// that from a row's hover (on, since, alpha then)
fn hover_alpha((on, t, from): (bool, f64, f32), now: f64) -> f32 {
    if t == f64::MIN {
        return 25.0;
    }
    from + (if on { 50.0 } else { 25.0 } - from) * prog(now, t, 100.0)
}

/// (colour, alpha 0..1) of a row's background: maps you have (134,180,255,100); others white at `row_alpha`. A download start fades
/// it to YellowGreen over the row width in ms, then to YellowGreen α25 over 800 ms.
fn row_colour(r: &Row, now: f64, rw: f32) -> ([u8; 3], f32) {
    bg_colour(r.exists, row_alpha(r, now), r.dl_at, now, rw)
}

/// That from its parts: in the library, hover alpha (of 255), when a download (an import) started.
fn bg_colour(exists: bool, hover_a: f32, dl_at: Option<f64>, now: f64, rw: f32) -> ([u8; 3], f32) {
    if exists {
        return ([134, 180, 255], 100.0 / 255.0);
    }
    let a = hover_a / 255.0;
    let Some(t) = dl_at else { return ([255; 3], a) };
    let lerp = |a: [f32; 4], b: [f32; 4], k: f32| -> [f32; 4] {
        std::array::from_fn(|i| a[i] + (b[i] - a[i]) * k)
    };
    let (white, green, green25) = (
        [255.0, 255.0, 255.0, a * 255.0],
        [154.0, 205.0, 50.0, 255.0],
        [154.0, 205.0, 50.0, 25.0],
    );
    let c = if now - t < rw as f64 {
        lerp(white, green, prog(now, t, rw as f64))
    } else {
        lerp(green, green25, prog(now, t + rw as f64, 800.0))
    };
    ([c[0] as u8, c[1] as u8, c[2] as u8], c[3] / 255.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn direct() -> Direct {
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &[],
            hires: true,
        };
        Direct::new(&skin, &[], |k| k.to_string(), None, 0.0)
    }
    fn frame(edits: &[Edit], enter: bool) -> In<'_> {
        In {
            mouse: (0.0, 0.0),
            buttons: 0,
            wheel: 0.0,
            edits,
            enter,
            escape: false,
            taken: false,
            leaving: false,
            chat: false,
        }
    }

    /// The search box is focused from the start, gives the focus up while the chat is open and takes it back (pulse restarted) after.
    #[test]
    fn search_box_focus_follows_the_chat() {
        let mut d = direct();
        d.update(16.0, &frame(&[], false), (1280, 720));
        assert!(d.focused);
        d.update(
            32.0,
            &In {
                chat: true,
                ..frame(&[], false)
            },
            (1280, 720),
        );
        assert_eq!((d.focused, d.unfocused_at), (false, 32.0));
        d.update(48.0, &frame(&[], false), (1280, 720));
        assert_eq!((d.focused, d.since), (true, 48.0));
    }

    #[test]
    fn result_lists_start_with_a_count() {
        assert!(is_result("101\nrow\n") && !is_result("-1\nno") && !is_result("<html>"));
    }

    #[test]
    fn mirror_urls() {
        let m = parse_mirror(" osu.example.com/ ").unwrap();
        assert_eq!(
            m,
            Mirror {
                search: "https://osu.example.com/web/osu-search.php".into(),
                lookup: "https://osu.example.com/web/osu-search-set.php".into(),
                download: "https://osu.example.com/d/".into()
            }
        );
        assert_eq!(
            parse_mirror("https://mirror.hinamizawa.ai")
                .unwrap()
                .download,
            "https://mirror.hinamizawa.ai/api/v1/hinai/d/"
        );
        assert!(
            parse_mirror("https://osu.ppy.sh").is_err()
                && parse_mirror("ftp://x.org").is_err()
                && parse_mirror("").is_err()
        );
        assert!(parse_mirror("notppy.sh").is_ok());
    }

    #[test]
    fn searches_on_load_then_after_typing() {
        let mut d = direct();
        d.update(0.0, &frame(&[], false), (640, 480));
        assert_eq!(
            (d.last_search.as_deref(), d.info, d.searching),
            (Some("Newest"), "General_Searching", true)
        );
        // Ranked (the start's pick), all modes, page 0
        assert_eq!(
            d.take_events(),
            [Event::Search("r=0&q=Newest&m=-1&p=0".into())]
        );

        // an unparseable (empty) body is dropped silently: the spinner fades back out, the info line stays
        d.response(10.0, Some(""));
        d.update(16.0, &frame(&[], false), (640, 480));
        assert!(!d.searching && d.spinner_a.to == 0.0 && d.info == "General_Searching");
        // typing waits 600 ms, then searches for the text
        d.update(32.0, &frame(&[Edit::typed("abc")], false), (640, 480));
        d.update(600.0, &frame(&[], false), (640, 480));
        assert_eq!(d.last_search.as_deref(), Some("Newest"));
        d.update(640.0, &frame(&[], false), (640, 480));
        assert_eq!((d.last_search.as_deref(), d.searching), (Some("abc"), true));
        assert!(matches!(&d.take_events()[..], [Event::Search(u)] if u.contains("&q=abc&")));
        // Esc leaves
        let mut esc = frame(&[], false);
        esc.escape = true;
        assert_eq!(d.update(700.0, &esc, (640, 480)).1, Action::Back);
    }

    /// Options' back button lies over osu!direct's: the press that closes Options, still held once it's gone, doesn't leave.
    #[test]
    fn a_press_an_overlay_took_does_not_go_back() {
        let mut d = direct();
        let at = |buttons: i32, taken: bool| In {
            mouse: (20.0, 470.0),
            buttons,
            taken,
            ..frame(&[], false)
        };
        for (t, b, taken) in [
            (0.0, 0, true),
            (16.0, 1, true),
            (32.0, 1, false),
            (48.0, 0, false),
        ] {
            assert_eq!(d.update(t, &at(b, taken), (640, 480)).1, Action::None);
        }
        assert_eq!(d.update(64.0, &at(1, false), (640, 480)).1, Action::Back);
    }

    #[test]
    fn dragging_scrolls_the_results_and_the_thumb() {
        let mut d = direct();
        let at = |x: f32, y: f32, b: i32| In {
            mouse: (x, y),
            buttons: b,
            wheel: 0.0,
            edits: &[],
            enter: false,
            escape: false,
            taken: false,
            leaving: false,
            chat: false,
        };
        d.update(0.0, &at(100.0, 200.0, 0), (640, 480));
        let body: String = (0..20)
            .map(|k| format!("\n{}", LINE.replace("|123|", &format!("|{}|", 1000 + k))))
            .collect();
        d.response(10.0, Some(&format!("20{body}")));
        d.update(16.0, &at(100.0, 200.0, 0), (640, 480));
        // 20 rows: 630 high content, 280 to scroll; a thumb 350²/630 − 4 high at the area's right
        assert_eq!(d.scroll.max, 280.0);
        let (x, y, h) = d.scrollbar().unwrap();
        assert_eq!((x, y), (640.0 - 132.0, 84.0));
        assert!((h - (350.0 * 350.0 / 630.0 - 4.0)).abs() < 1e-3);
        // pressing a row and pulling up 60 scrolls 60 (the drag starts at the first move); no click on release
        d.update(32.0, &at(100.0, 200.0, 1), (640, 480));
        d.update(48.0, &at(100.0, 190.0, 1), (640, 480));
        d.update(64.0, &at(100.0, 130.0, 1), (640, 480));
        assert_eq!(d.scroll.pos, 60.0);
        d.update(80.0, &at(100.0, 130.0, 0), (640, 480));
        assert!(d
            .take_events()
            .iter()
            .all(|e| !matches!(e, Event::Respond(_))));
        // the release keeps the speed (pulled up = scrolling on), then it settles
        for t in 0..200 {
            d.update(96.0 + t as f64 * 16.0, &at(100.0, 130.0, 0), (640, 480));
        }
        assert!(d.scroll.pos > 60.0 && d.scroll.pos <= 280.0);
        // dragging the thumb to the bottom scrolls to the end, clamped
        d.scroll = Scroll {
            pos: 0.0,
            vel: 0.0,
            decay: -0.98,
            max: 280.0,
        };
        let (x, y, _) = d.scrollbar().unwrap();
        let t0 = 5000.0;
        d.update(t0, &at(x + 3.0, y + 5.0, 0), (640, 480));
        assert!(d.thumb_hov);
        d.update(t0 + 16.0, &at(x + 3.0, y + 5.0, 1), (640, 480));
        d.update(t0 + 32.0, &at(x + 3.0, y + 6.0, 1), (640, 480));
        d.update(t0 + 48.0, &at(x + 3.0, y + 400.0, 1), (640, 480));
        assert_eq!(d.scroll.pos, 280.0);
        // the drag goes on over the downloads list (which takes the mouse from osu!direct), it doesn't let go there
        d.update(t0 + 49.0, &at(100.0, 300.0, 0), (640, 480));
        d.scroll = Scroll {
            pos: 0.0,
            vel: 0.0,
            decay: -0.98,
            max: 280.0,
        };
        let over = |x: f32, y: f32, b: i32| In {
            taken: true,
            ..at(x, y, b)
        };
        d.update(t0 + 50.0, &at(100.0, 300.0, 1), (640, 480));
        d.update(t0 + 52.0, &at(100.0, 290.0, 1), (640, 480));
        d.update(t0 + 54.0, &over(600.0, 250.0, 1), (640, 480));
        assert!(d.drag.grab.is_some());
        assert_eq!(d.scroll.pos, 40.0);
        d.update(t0 + 56.0, &over(600.0, 250.0, 0), (640, 480));
        d.update(t0 + 58.0, &over(600.0, 250.0, 1), (640, 480));
        assert!(d.drag.grab.is_none() && d.prev_buttons == 0);
        // a press outside the results never drags
        d.update(t0 + 64.0, &at(100.0, 20.0, 0), (640, 480));
        d.update(t0 + 80.0, &at(100.0, 20.0, 1), (640, 480));
        d.update(t0 + 96.0, &at(100.0, 300.0, 1), (640, 480));
        assert!(d.drag.grab.is_none());
    }

    #[test]
    fn rows_dimmed_by_a_search_click_until_faded_out() {
        let mut d = direct();
        let at = |x: f32, y: f32, b: i32| In {
            mouse: (x, y),
            buttons: b,
            wheel: 0.0,
            edits: &[],
            enter: false,
            escape: false,
            taken: false,
            leaving: false,
            chat: false,
        };
        d.update(0.0, &at(100.0, 95.0, 0), (640, 480));
        d.response(10.0, Some(&format!("1\n{LINE}")));
        for t in [16.0, 600.0] {
            d.update(t, &at(100.0, 95.0, 0), (640, 480));
        }
        d.take_events();
        // a new search dims the row: clickable during the 1 s fade, not after
        d.searching = false;
        d.search(1000.0, true);
        d.take_events();
        let click = |d: &mut Direct, t: f64| {
            d.update(t, &at(100.0, 95.0, 1), (640, 480));
            d.update(t + 16.0, &at(100.0, 95.0, 0), (640, 480));
            d.take_events()
                .iter()
                .any(|e| matches!(e, Event::Respond(_)))
        };
        assert!(click(&mut d, 1500.0));
        assert!(!click(&mut d, 2100.0));
    }

    #[test]
    fn header_click_opens_its_list_and_a_row_picks() {
        let mut d = direct();
        let at = |x: f32, y: f32, b: i32| In {
            mouse: (x, y),
            buttons: b,
            wheel: 0.0,
            edits: &[],
            enter: false,
            escape: false,
            taken: false,
            leaving: false,
            chat: false,
        };
        d.update(0.0, &at(60.0, 60.0, 0), (640, 480));
        d.update(16.0, &at(60.0, 60.0, 1), (640, 480));
        assert_eq!(d.drop.map(|x| x.0), Some(0));
        // Graveyard (row 6) after the rows slid out: press + release on it
        let y = 54.0 + 16.5 * 7.0 + 5.0;
        d.update(500.0, &at(60.0, y, 0), (640, 480));
        d.update(516.0, &at(60.0, y, 1), (640, 480));
        d.update(532.0, &at(60.0, y, 0), (640, 480));
        assert_eq!((d.status, d.drop.is_none()), (6, true));
    }

    const LINE: &str = "123 A - B.osz|Artist|Title|mapper|1|9.31|2024-05-01 13:04:05|123|456|1|0|1000|800|Easy@0,Hard@0";

    #[test]
    fn parses_result_lines() {
        let m = OnlineMap::parse(LINE).unwrap();
        assert_eq!(
            (
                m.status,
                m.set_id,
                m.thread_id,
                m.has_video,
                m.size,
                m.size_no_video
            ),
            (4, 123, 456, true, 1000, 800)
        );
        assert_eq!(
            (m.updated.as_str(), m.diffs.len(), m.filename().as_str()),
            ("5/1/2024 1:04:05 PM", 2, "123 Artist - Title.osz")
        );
        assert!((m.rating - 9.31).abs() < 1e-6);
        // a bad number is where stable's parser throws
        assert!(OnlineMap::parse("x|a|t|c|1|0|d|notanumber|1|0|0|0").is_none());
        assert_eq!(us_date("2024-12-31T00:00:00"), "12/31/2024 12:00:00 AM");
    }

    #[test]
    fn response_fills_rows_and_counts() {
        let mut d = direct();
        d.update(0.0, &frame(&[], false), (640, 480));
        d.response(
            10.0,
            Some(&format!("2\n{LINE}\n{}\n", LINE.replace("|123|", "|124|"))),
        );
        d.update(16.0, &frame(&[], false), (640, 480));
        assert_eq!(
            (d.rows.len(), d.info_text.as_deref(), d.searching),
            (2, Some("SongSelection_MatchesFound"), false)
        );
        assert_eq!(d.rows[1].y.1, 30.0);
        // you have set 124: hidden unless "Show already downloaded maps"
        // (an import finishing with the screen open: its row leaves at once)
        d.set_library(18.0, [124].into());
        assert_eq!(
            d.rows.iter().map(|r| r.map.set_id).collect::<Vec<_>>(),
            [123]
        );
        d.search(20.0, true);
        d.response(
            30.0,
            Some(&format!("2\n{LINE}\n{}", LINE.replace("|123|", "|124|"))),
        );
        assert_eq!(d.rows.len(), 1);
        d.search(40.0, true);
        d.response(50.0, Some("-1\nbad"));
        assert_eq!(d.info_text.as_deref(), Some("Error: bad"));
    }

    #[test]
    fn a_pick_during_a_search_searches_again() {
        let mut d = direct();
        d.update(0.0, &frame(&[], false), (640, 480));
        d.take_events();
        d.status = 6;
        d.search(10.0, true);
        assert!(d.take_events().is_empty());
        d.response(20.0, Some(&format!("1\n{LINE}")));
        let ev = d.take_events();
        assert!(
            matches!(ev.as_slice(), [Event::Search(q)] if q.starts_with(&format!("r={}&", STATUS[6].1)))
        );
        assert!(d.rows.is_empty() && d.searching);
    }
}
