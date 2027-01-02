//! osu!(lazer)'s skin layouts (an osmium extra, off with `LEGACY=1`): a skin's `MainHUDComponents.json`, written by lazer's skin
//! editor, places the HUD items. The stable items lazer has a "legacy" counterpart of (score, accuracy, combo, health bar, song progress
//! pie, key overlay, hit error meters) are drawn the stable way and moved to where the layout puts them; `SkinnableSprite`s draw the skin
//! image they name; the text items (`TextElement`, `BeatmapAttributeText`, `PlayerName`, `LongestComboCounter`) are drawn in stable's default font (Aller). `PlayerAvatar`, `PlayerFlag` and `PlayerTeamFlag` show the player's avatar, country and team flags; `AimErrorMeter` is lazer's own shapes. `SpectatorList` only shows while someone spectates you (never offline), so it is not read.
//!
//! Coordinates are lazer's: the HUD fills the window at a 1024x768 draw size kept by the smaller axis (`min(w / 1024, h / 768)`
//! px per unit), each item at `anchor point + position`, rotated and scaled about its origin point on its box (content plus margin).
use crate::account::Json;
use crate::draw::{Canvas, Cmd};

/// A HUD item lazer can place that osmium draws.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Score,
    Accuracy,
    Combo,
    Health,
    Progress,
    Keys,
    ErrorBar,
    ErrorColour,
    Sprite,
    Text,
    AttributeText,
    PlayerName,
    Avatar,
    Flag,
    /// lazer's legacy-style items stable has no screen spot for: the live rank letter, the pp counter
    Rank,
    Pp,
    /// stable's own items lazer's layout may hold a copy of: the in-game scoreboard, the mod icons, the (horizontal) hit error bar
    Leaderboard,
    Mods,
    ErrorBarLegacy,
    /// lazer-styled items drawn with a stable look in lazer's own shape: the bar song progress (stable's bottom bar look), the key counter row
    /// (lazer's runs left to right: stable's overlay turned to lie along it), the Argon wedge (lazer's own, no counterpart)
    ProgressBar,
    KeysRow,
    Wedge,
    /// lazer's own: the highest combo so far, the cursor's offset from each hit circle's centre, the player's team flag
    LongestCombo,
    AimError,
    TeamFlag,
}

impl Kind {
    /// The kind of a serialised type name ("osu.Game.Skinning.LegacyScoreCounter, osu.Game, …"), with lazer's renames.
    fn of(ty: &str) -> Option<Kind> {
        let name = ty.split(',').next()?.trim().rsplit('.').next()?;
        // lazer-only items (Argon / Triangles / default styles) stand for their legacy counterpart
        Some(match name {
            "LegacyScoreCounter" | "DefaultScoreCounter" | "ArgonScoreCounter" => Kind::Score,
            "LegacyAccuracyCounter" | "DefaultAccuracyCounter" | "ArgonAccuracyCounter" => {
                Kind::Accuracy
            }
            "LegacyDefaultComboCounter"
            | "LegacyComboCounter"
            | "DefaultComboCounter"
            | "ArgonComboCounter" => Kind::Combo,
            "LegacyHealthDisplay" | "DefaultHealthDisplay" | "ArgonHealthDisplay" => Kind::Health,
            "LegacySongProgress" => Kind::Progress,
            "DefaultSongProgress" | "ArgonSongProgress" | "SongProgress" => Kind::ProgressBar,
            "LegacyKeyCounterDisplay" => Kind::Keys,
            "DefaultKeyCounterDisplay" | "ArgonKeyCounterDisplay" => Kind::KeysRow,
            "ArgonWedgePiece" => Kind::Wedge,
            "LegacyRankDisplay" | "DefaultRankDisplay" => Kind::Rank,
            "LegacyPerformancePointsCounter"
            | "TrianglesPerformancePointsCounter"
            | "ArgonPerformancePointsCounter"
            | "PerformancePointsCounter" => Kind::Pp,
            "DrawableGameplayLeaderboard" => Kind::Leaderboard,
            "SkinnableModDisplay" => Kind::Mods,
            "LegacyBarHitErrorMeter" => Kind::ErrorBarLegacy,
            "BarHitErrorMeter" => Kind::ErrorBar,
            "ColourHitErrorMeter" => Kind::ErrorColour,
            "SkinnableSprite" => Kind::Sprite,
            "TextElement" => Kind::Text,
            "BeatmapAttributeText" => Kind::AttributeText,
            "PlayerName" => Kind::PlayerName,
            "PlayerAvatar" => Kind::Avatar,
            "PlayerFlag" => Kind::Flag,
            "PlayerTeamFlag" => Kind::TeamFlag,
            "LongestComboCounter" => Kind::LongestCombo,
            "AimErrorMeter" => Kind::AimError,
            _ => return None,
        })
    }

    /// A lazer-styled counter's text height in units (its font size), for the legacy counter standing in to match; None for the others.
    /// shortcut: the Argon counters' sizes aren't known, they take the layout's scale as is; upgrade by measuring their glyph textures
    fn lazer_text_height(ty: &str) -> Option<f32> {
        let name = ty.split(',').next()?.trim().rsplit('.').next()?;
        Some(match name {
            "DefaultScoreCounter" => 40.0,
            "DefaultAccuracyCounter" | "DefaultComboCounter" => 20.0,
            "TrianglesPerformancePointsCounter" => 16.0,
            _ => return None,
        })
    }

    /// Lazer's HUD has one container for every ruleset and one per ruleset; combo counters default to the ruleset's.
    fn ruleset_section(self) -> bool {
        matches!(self, Kind::Combo | Kind::Leaderboard)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub kind: Kind,
    /// lazer's `Anchor` flags: y0 1, y1 2, y2 4 (top / centre / bottom), x0 8, x1 16, x2 32 (left / centre / right)
    pub anchor: u32,
    pub origin: u32,
    pub pos: (f32, f32),
    /// degrees, clockwise
    pub rot: f32,
    pub scale: (f32, f32),
    /// `SkinnableSprite`'s texture name
    pub sprite: Option<String>,
    /// the text items' settings
    pub text: TextSettings,
    /// Width / Height (`PlayerAvatar` / `PlayerFlag` size themselves by them; the other items autosize)
    pub size: (Option<f32>, Option<f32>),
    /// `PlayerAvatar`'s corner radius, a fraction of its default 80 unit size
    pub corner_radius: f32,
    /// a song progress bar's Width is a fraction of the screen's (`use_relative_size`, on by default)
    pub relative_width: bool,
    /// the leaderboard's `collapse_during_gameplay` (on by default): lazer shows only narrow rows while playing
    pub collapse: bool,
    /// the Argon wedge's `invert_shear`
    pub invert_shear: bool,
    /// a lazer-styled counter's text height: the legacy one drawn in its place is scaled to it (`Kind::lazer_text_height`)
    pub fit_height: Option<f32>,
    /// `AimErrorMeter`'s settings
    pub aim: AimSettings,
}

/// `AimErrorMeter`'s settings (lazer's defaults when missing).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AimSettings {
    /// hit marker size (0..12 units), its style (false: x, true: +)
    pub hit_size: f32,
    pub hit_plus: bool,
    /// average marker size (7..25 units), its style
    pub average_size: f32,
    pub average_plus: bool,
    /// positions relative to the movement into each circle (lazer's "Normalised"), else as hit ("Absolute")
    pub normalised: bool,
}

impl Default for AimSettings {
    fn default() -> Self {
        Self {
            hit_size: 7.0,
            hit_plus: false,
            average_size: 12.0,
            average_plus: true,
            normalised: false,
        }
    }
}

/// A text item's settings (lazer's defaults when missing).
#[derive(Clone, Debug, PartialEq)]
pub struct TextSettings {
    /// `TextElement`'s text, `BeatmapAttributeText`'s template
    pub text: String,
    /// `BeatmapAttribute` index (0 CircleSize … 13 MaxPP)
    pub attribute: usize,
    /// CSS-style weight: 300 Light, 400 Regular, 500 Medium, 600 SemiBold, 700 Bold, 900 Black
    pub weight: u32,
    /// RGBA 0..1
    pub colour: [f32; 4],
}

/// `BeatmapAttribute`'s names (template keys) and labels, in enum order.
pub const ATTRIBUTES: [(&str, &str); 14] = [
    ("CircleSize", "Circle Size"),
    ("HPDrain", "HP Drain"),
    ("Accuracy", "Accuracy"),
    ("ApproachRate", "Approach Rate"),
    ("StarRating", "Star Rating"),
    ("Title", "Title"),
    ("Artist", "Artist"),
    ("DifficultyName", "Difficulty"),
    ("Creator", "Creator"),
    ("Length", "Length"),
    ("RankedStatus", "Beatmap Status"),
    ("BPM", "BPM"),
    ("Source", "Source"),
    ("MaxPP", "Max PP"),
];

/// What the text items show (each `BeatmapAttribute`'s value text, the player's name), the player's avatar and country flag.
#[derive(Clone, Default)]
pub struct Info {
    pub attributes: [String; 14],
    pub player: String,
    pub avatar: Option<std::sync::Arc<osm_assets::Image>>,
    pub flag: Option<std::sync::Arc<osm_assets::Image>>,
    /// the player's team flag (osu.ppy.sh teams)
    pub team: Option<std::sync::Arc<osm_assets::Image>>,
}

impl Item {
    /// The text a text item shows (None for the other kinds).
    pub fn text(&self, info: &Info) -> Option<String> {
        Some(match self.kind {
            Kind::Text => self.text.text.clone(),
            Kind::PlayerName => info.player.clone(),
            Kind::AttributeText => {
                let a = self.text.attribute.min(13);
                let mut s = self
                    .text
                    .text
                    .replace("{Label}", ATTRIBUTES[a].1)
                    .replace("{Value}", &info.attributes[a]);
                if s.contains('{') {
                    for (i, (key, _)) in ATTRIBUTES.iter().enumerate() {
                        s = s.replace(&format!("{{{key}}}"), &info.attributes[i])
                    }
                }
                s
            }
            _ => return None,
        })
    }
}

impl Info {
    /// The map's attributes as lazer shows them: difficulty settings with the mods' changes (Hard Rock / Easy, then the rate for AR and
    /// osu!'s OD), BPM and length at the mods' rate. `span`: first object start, last object end; `unicode`: original-language title / artist
    /// when set; `status`: osu!.db ranked status; `stars_pp`: star rating and SS pp (lazer's calculator), when known.
    pub fn new(
        bm: &osm_beatmap::Beatmap,
        mods: i32,
        span: (i32, i32),
        unicode: bool,
        status: u8,
        stars_pp: Option<(f64, f64)>,
        player: String,
    ) -> Info {
        use osm_beatmap::difficulty::adjust;
        let m = |k: &str| {
            bm.metadata
                .get(k)
                .map_or(String::new(), |s| s.trim().to_owned())
        };
        let pick = |orig: String, roman: String| {
            if unicode && !orig.is_empty() {
                orig
            } else {
                roman
            }
        };
        let d = |k: &str, def: f64| bm.difficulty.get(k).copied().unwrap_or(def);
        let rate = osm_beatmap::score::rate(mods);
        let od = adjust(d("OverallDifficulty", 5.0), 1.4, mods);
        let ar = adjust(d("ApproachRate", d("OverallDifficulty", 5.0)), 1.4, mods);
        let mode = bm
            .general
            .get("Mode")
            .and_then(|v| v.trim().parse::<i32>().ok())
            .unwrap_or(0);
        // as lazer's rulesets show them: osu! / catch AR and osu! / taiko OD follow the rate through their windows (preempt, the 300 /
        // great window: osu! 80 − 6·OD, taiko 50 − 3·OD); mania's windows don't depend on the rate, its OD stays
        let ar = if mode == 0 || mode == 2 {
            let preempt = if ar > 5.0 {
                1200.0 - 150.0 * (ar - 5.0)
            } else {
                1800.0 - 120.0 * ar
            } / rate;
            if preempt > 1200.0 {
                (1800.0 - preempt) / 120.0
            } else {
                5.0 + (1200.0 - preempt) / 150.0
            }
        } else {
            ar
        };
        let od = match mode {
            0 => (80.0 - (80.0 - 6.0 * od) / rate) / 6.0,
            1 => (50.0 - (50.0 - 3.0 * od) / rate) / 3.0,
            _ => od,
        };
        let len = ((span.1 - span.0).max(0) as f64 / rate).round() as i64 / 1000;
        let length = if len >= 3600 {
            format!("{:02}:{:02}:{:02}", len / 3600, len / 60 % 60, len % 60)
        } else {
            format!("{:02}:{:02}", len / 60, len % 60)
        };
        let status = match status {
            4 => "Ranked",
            5 => "Approved",
            6 => "Qualified",
            7 => "Loved",
            2 => "Pending",
            _ => "Unknown",
        };
        let (stars, pp) = stars_pp.unwrap_or((0.0, 0.0));
        Info {
            attributes: [
                two(adjust(d("CircleSize", 5.0), 1.3, mods)),
                two(adjust(d("HPDrainRate", 5.0), 1.4, mods)),
                two(od),
                two(ar),
                format!("{:.2}", (stars * 100.0).floor() / 100.0),
                pick(m("TitleUnicode"), m("Title")),
                pick(m("ArtistUnicode"), m("Artist")),
                m("Version"),
                m("Creator"),
                length,
                status.into(),
                ((60000.0 / most_common_beat_length(&bm.timing_points, span.1 as f64)) * rate)
                    .round()
                    .to_string(),
                m("Source"),
                pp.round().to_string(),
            ],
            player,
            avatar: None,
            flag: None,
            team: None,
        }
    }
}

/// .NET's "0.##".
fn two(v: f64) -> String {
    let s = format!("{:.2}", (v * 100.0).round() / 100.0); // (away from zero on ties, like .NET)
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// Lazer's most common beat length: each uninherited point's beat length for its time up to the next one (the first from 0, the last to the
/// last object's end), summed per beat length (rounded to 1e-3 ms); 1000 without any.
fn most_common_beat_length(tps: &[osm_beatmap::TimingPoint], last: f64) -> f64 {
    let t: Vec<_> = tps.iter().filter(|t| t.uninherited).collect();
    let mut sums: Vec<(f64, f64)> = vec![];
    for (i, p) in t.iter().enumerate() {
        let dur = if p.time > last {
            0.0
        } else {
            t.get(i + 1).map_or(last, |n| n.time) - if i == 0 { 0.0 } else { p.time }
        };
        let bl = (p.beat_length * 1000.0).round() / 1000.0;
        match sums.iter_mut().find(|s| s.0 == bl) {
            Some(s) => s.1 += dur,
            None => sums.push((bl, dur)),
        }
    }
    // (OrderByDescending is stable: the first of equal durations wins)
    let Some(best) = sums
        .iter()
        .fold(None::<(f64, f64)>, |a, s| {
            if a.is_none_or(|a| s.1 > a.1) {
                Some(*s)
            } else {
                a
            }
        })
        .map(|s| s.0)
        .filter(|b| *b != 0.0)
    else {
        return 1000.0;
    };
    let (lo, hi) = t.iter().fold((f64::MAX, f64::MIN), |a, p| {
        (a.0.min(p.beat_length), a.1.max(p.beat_length))
    });
    best.clamp(lo, hi)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    /// the every-ruleset section; None: not in the file (stable's own placement)
    global: Option<Vec<Item>>,
    /// per ruleset ("osu", "taiko", "fruits", "mania")
    rulesets: Vec<(String, Vec<Item>)>,
}

/// Where one copy of an item goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place<'a> {
    Native,
    At(&'a Item),
}

/// How the item was drawn: local point (0, 0) (content top-left, inside the margin) at `at` screen px, `k` px per local unit,
/// local axes turned `rot` rad clockwise.
#[derive(Clone, Copy, Debug)]
pub struct Native {
    pub at: (f32, f32),
    pub k: f32,
    pub rot: f32,
}

/// The item's content size in local units and its margin (left, top, right, bottom).
#[derive(Clone, Copy, Debug)]
pub struct Bounds {
    pub w: f32,
    pub h: f32,
    pub margin: [f32; 4],
}

impl Bounds {
    pub fn new(w: f32, h: f32) -> Self {
        Self {
            w,
            h,
            margin: [0.0; 4],
        }
    }
}

/// The pp counter's suffix from osu!(lazer)'s classic skin (`score-pp@2x`), for skins without their own (stable's has none).
pub(crate) static PP_SUFFIX: std::sync::OnceLock<crate::skinned::Sp> = std::sync::OnceLock::new();

/// Set the suffix image (an @2x one).
pub fn set_pp_suffix(img: osm_assets::Image) {
    let _ = PP_SUFFIX.set(crate::skinned::Sp {
        img: std::sync::Arc::new(img),
        scale: 2,
    });
}

/// The "Use lazer skin layouts" option (cfg `LazerSkinLayout`), read by `Layout::load`.
static ENABLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// Set the option; true when it changed (the skin must reload for it to apply).
pub fn set_enabled(on: bool) -> bool {
    ENABLED.swap(on, std::sync::atomic::Ordering::Relaxed) != on
}

impl Layout {
    /// `MainHUDComponents.json` in the skin folder (None without one, when osmium's extras are off, or with the option off).
    pub fn load(skin_dir: Option<&std::path::Path>) -> Option<Layout> {
        if !crate::extras::enabled() || !ENABLED.load(std::sync::atomic::Ordering::Relaxed) {
            return None;
        }
        let bytes = osm_assets::read_ci(&skin_dir?.join("MainHUDComponents.json"))?;
        Self::parse(String::from_utf8_lossy(&bytes).trim_start_matches('\u{feff}'))
    }

    pub fn parse(s: &str) -> Option<Layout> {
        let num = |v: Option<&Json>| match v {
            Some(Json::Num(n)) => Some(*n as f32),
            _ => None,
        };
        let get = |o: &[(String, Json)], k: &str| o.iter().find(|e| e.0 == k).map(|e| e.1.clone());
        let vec2 = |v: Option<Json>, d: f32| match v {
            Some(Json::Obj(o)) => (
                num(get(&o, "x").as_ref()).unwrap_or(d),
                num(get(&o, "y").as_ref()).unwrap_or(d),
            ),
            _ => (d, d),
        };
        let items = |v: &Json| -> Vec<Item> {
            let Json::Arr(a) = v else { return vec![] };
            a.iter()
                .filter_map(|d| {
                    let Json::Obj(o) = d else { return None };
                    let Some(Json::Str(ty)) = get(o, "Type") else {
                        return None;
                    };
                    let settings = match get(o, "Settings") {
                        Some(Json::Obj(s)) => s,
                        _ => vec![],
                    };
                    let str_of = |k: &str| match get(&settings, k) {
                        Some(Json::Str(n)) => Some(n),
                        _ => None,
                    };
                    let sprite = str_of("sprite_name");
                    let opt = |k: &str| num(get(o, k).as_ref()).filter(|v| *v != 0.0);
                    let (size, corner_radius) = (
                        (opt("Width"), opt("Height")),
                        num(get(&settings, "corner_radius").as_ref())
                            .unwrap_or(0.25)
                            .clamp(0.0, 0.5),
                    );
                    let flag = |k: &str, d: bool| match get(&settings, k) {
                        Some(Json::Bool(b)) => b,
                        _ => d,
                    };
                    let (relative_width, invert_shear, collapse) = (
                        flag("use_relative_size", true),
                        flag("invert_shear", false),
                        flag("collapse_during_gameplay", true),
                    );
                    let kind = Kind::of(&ty)?;
                    let setting = |k: &str, d: f32| num(get(&settings, k).as_ref()).unwrap_or(d);
                    let aim = AimSettings {
                        hit_size: setting("hit_marker_size", 7.0).clamp(0.0, 12.0),
                        hit_plus: setting("hit_marker_style", 0.0) == 1.0,
                        average_size: setting("average_marker_size", 12.0).clamp(7.0, 25.0),
                        average_plus: setting("average_marker_style", 1.0) == 1.0,
                        normalised: setting("position_display_style", 0.0) == 1.0,
                    };
                    let text = TextSettings {
                        text: str_of(if kind == Kind::Text {
                            "text"
                        } else {
                            "template"
                        })
                        .unwrap_or_else(|| {
                            if kind == Kind::Text {
                                "Circles!"
                            } else {
                                "{Label}: {Value}"
                            }
                            .into()
                        }),
                        attribute: num(get(&settings, "attribute").as_ref())
                            .map_or(4, |n| n.max(0.0) as usize),
                        weight: num(get(&settings, "text_weight").as_ref())
                            .map_or(400, |n| n as u32),
                        colour: str_of("text_colour")
                            .or_else(|| str_of("accent_colour"))
                            .and_then(|c| hex_colour(&c))
                            .unwrap_or(if kind == Kind::Wedge {
                                [0.4, 0.8, 1.0, 1.0]
                            } else {
                                [1.0; 4]
                            }),
                    };
                    Some(Item {
                        kind,
                        anchor: num(get(o, "Anchor").as_ref()).unwrap_or(9.0) as u32,
                        origin: num(get(o, "Origin").as_ref()).unwrap_or(9.0) as u32,
                        pos: vec2(get(o, "Position"), 0.0),
                        rot: num(get(o, "Rotation").as_ref()).unwrap_or(0.0),
                        scale: vec2(get(o, "Scale"), 1.0),
                        sprite,
                        text,
                        size,
                        corner_radius,
                        relative_width,
                        collapse,
                        invert_shear,
                        fit_height: Kind::lazer_text_height(&ty),
                        aim,
                    })
                })
                .collect()
        };
        let mut l = Layout::default();
        let version = match Json::parse(s)? {
            // the old format: a bare list, all in the every-ruleset section
            a @ Json::Arr(_) => {
                l.global = Some(items(&a));
                0
            }
            Json::Obj(o) => {
                let Some(Json::Obj(d)) = get(&o, "DrawableInfo") else {
                    return None;
                };
                for (k, v) in &d {
                    if k == "global" {
                        l.global = Some(items(v))
                    } else {
                        l.rulesets.push((k.clone(), items(v)))
                    }
                }
                num(get(&o, "Version").as_ref()).unwrap_or(0.0) as i32
            }
            _ => return None,
        };
        // version 1 moved the combo counters out of the every-ruleset section into each ruleset's
        if version < 1 {
            if let Some(g) = &mut l.global {
                let combos: Vec<Item> = g
                    .iter()
                    .filter(|i| i.kind == Kind::Combo)
                    .cloned()
                    .collect();
                g.retain(|i| i.kind != Kind::Combo);
                for rs in ["osu", "taiko", "fruits", "mania"] {
                    match l.rulesets.iter_mut().find(|r| r.0 == rs) {
                        Some(r) => r.1.extend(combos.iter().cloned()),
                        None => l.rulesets.push((rs.into(), combos.clone())),
                    }
                }
            }
        }
        Some(l)
    }

    /// The textures the `SkinnableSprite`s name.
    pub fn sprite_names(&self) -> impl Iterator<Item = &str> {
        self.global
            .iter()
            .flatten()
            .chain(self.rulesets.iter().flat_map(|r| &r.1))
            .filter_map(|i| i.sprite.as_deref())
    }

    /// Whether a text item shows the star rating or max pp (they need a difficulty calculation).
    pub fn wants_difficulty(&self) -> bool {
        self.global
            .iter()
            .flatten()
            .chain(self.rulesets.iter().flat_map(|r| &r.1))
            .any(|i| {
                i.kind == Kind::AttributeText
                    && (matches!(i.text.attribute, 4 | 13) && i.text.text.contains("{Value}")
                        || i.text.text.contains("{StarRating}")
                        || i.text.text.contains("{MaxPP}"))
            })
    }

    /// Every copy of `kind` to draw in ruleset `rs`: stable's own one while its section isn't in the layout, plus every item placing it.
    pub fn places(&self, rs: &str, kind: Kind) -> Vec<Place<'_>> {
        let ruleset = self.rulesets.iter().find(|r| r.0 == rs).map(|r| &r.1);
        let own = if kind.ruleset_section() {
            ruleset
        } else {
            self.global.as_ref()
        };
        // (lazer's own mod display is always there; a layout's is an extra copy)
        let native = (own.is_none() || kind == Kind::Mods).then_some(Place::Native);
        native
            .into_iter()
            .chain(
                self.global
                    .iter()
                    .chain(ruleset)
                    .flatten()
                    .filter(|i| i.kind == kind)
                    .map(Place::At),
            )
            .collect()
    }
}

/// "#RGB", "#RGBA", "#RRGGBB" or "#RRGGBBAA" as RGBA 0..1.
fn hex_colour(s: &str) -> Option<[f32; 4]> {
    let h = s.trim().trim_start_matches('#');
    let d: Vec<u8> = h
        .chars()
        .map(|c| c.to_digit(16).map(|v| v as u8))
        .collect::<Option<_>>()?;
    let v: Vec<u8> = match d.len() {
        3 | 4 => d.iter().map(|x| x * 17).collect(),
        6 | 8 => d.chunks(2).map(|p| p[0] * 16 + p[1]).collect(),
        _ => return None,
    };
    Some([v[0], v[1], v[2], *v.get(3).unwrap_or(&255)].map(|x| x as f32 / 255.0))
}

/// `img` cropped to fill a `w` x `h` px box (centred, aspect kept: lazer's `FillMode.Fill`) with corners rounded by `r` px, the edge
/// smoothed over a pixel like osu-framework's masking.
pub fn rounded_fill(img: &osm_assets::Image, w: u32, h: u32, r: f32) -> osm_assets::Image {
    let (iw, ih) = (img.w.max(1) as f32, img.h.max(1) as f32);
    let k = (iw / w as f32).min(ih / h as f32); // source texels per output px
    let (ox, oy) = ((iw - w as f32 * k) / 2.0, (ih - h as f32 * k) / 2.0);
    let r = r.min(w.min(h) as f32 / 2.0);
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            // distance outside the rounded rectangle (negative inside)
            let (dx, dy) = (
                (r - px).max(px - (w as f32 - r)).max(0.0),
                (r - py).max(py - (h as f32 - r)).max(0.0),
            );
            let cover = if dx > 0.0 && dy > 0.0 {
                (r + 0.5 - dx.hypot(dy)).clamp(0.0, 1.0)
            } else {
                1.0
            };
            if cover <= 0.0 {
                continue;
            }
            let (sx, sy) = (
                ((ox + px * k) as u32).min(img.w - 1),
                ((oy + py * k) as u32).min(img.h - 1),
            );
            let si = ((sy * img.w + sx) * 4) as usize;
            let di = ((y * w + x) * 4) as usize;
            rgba[di..di + 3].copy_from_slice(&img.rgba[si..si + 3]);
            rgba[di + 3] = (img.rgba[si + 3] as f32 * cover).round() as u8;
        }
    }
    osm_assets::Image { w, h, rgba }
}

/// The Argon wedge's shape baked white at `kx` x `ky` px per unit: a `bw` x `bh` unit box with 10 unit corners, its rows shifted by
/// `−shear · y` units (y down from the top), alpha rising from 0 at the top to 0.25 at the bottom; edges antialiased by pixel coverage.
/// The image's left edge is at x = min(0, −shear · bh) units.
pub fn wedge(bw: f32, bh: f32, shear: f32, kx: f32, ky: f32) -> osm_assets::Image {
    let x0 = (-shear * bh).min(0.0);
    let (w, h) = (
        ((bw + shear.abs() * bh) * kx).ceil().max(1.0) as u32,
        (bh * ky).ceil().max(1.0) as u32,
    );
    let radius = 10.0f32.min(bw / 2.0).min(bh / 2.0);
    let (hx, hy) = (0.5 / kx, 0.5 / ky);
    let overlap = |c: f32, half: f32, lo: f32, hi: f32| {
        ((c + half).min(hi) - (c - half).max(lo)).clamp(0.0, 2.0 * half) / (2.0 * half)
    };
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for j in 0..h {
        let v = (j as f32 + 0.5) / ky;
        // the rounded corners: inset near the top and bottom
        let d = (radius - v).max(v - (bh - radius)).max(0.0);
        let inset = radius - (radius * radius - d * d).max(0.0).sqrt();
        let row = overlap(v, hy, 0.0, bh) * 0.25 * v.clamp(0.0, bh) / bh;
        for i in 0..w {
            let x = x0 + (i as f32 + 0.5) / kx + shear * v;
            rgba.extend_from_slice(&[
                255,
                255,
                255,
                (255.0 * row * overlap(x, hx, inset, bw - inset)).round() as u8,
            ]);
        }
    }
    osm_assets::Image { w, h, rgba }
}

/// `img` fitted inside a `w` x `h` px box over `bg` (centred, aspect kept: lazer's `FillMode.Fit`; the team flag's dark backing).
pub fn fit_on(img: &osm_assets::Image, w: u32, h: u32, bg: [u8; 3]) -> osm_assets::Image {
    let k = (img.w.max(1) as f32 / w as f32).max(img.h.max(1) as f32 / h as f32); // source texels per output px
    let (fw, fh) = (img.w as f32 / k, img.h as f32 / k);
    let (ox, oy) = ((w as f32 - fw) / 2.0, (h as f32 - fh) / 2.0);
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let (px, py) = (x as f32 + 0.5 - ox, y as f32 + 0.5 - oy);
            let src = (px >= 0.0 && py >= 0.0 && px < fw && py < fh).then(|| {
                let si = ((((py * k) as u32).min(img.h - 1) * img.w
                    + ((px * k) as u32).min(img.w - 1))
                    * 4) as usize;
                &img.rgba[si..si + 4]
            });
            let a = src.map_or(0.0, |s| s[3] as f32 / 255.0);
            for c in 0..3 {
                rgba.push(
                    (src.map_or(0.0, |s| s[c] as f32) * a + bg[c] as f32 * (1.0 - a)).round() as u8,
                )
            }
            rgba.push(255);
        }
    }
    osm_assets::Image { w, h, rgba }
}

/// `places` without a layout: stable's own placement.
pub fn places<'a>(l: Option<&'a Layout>, rs: &str, kind: Kind) -> Vec<Place<'a>> {
    l.map_or(vec![Place::Native], |l| l.places(rs, kind))
}

/// Replaces the commands from `from` (one item drawn the stable way, as `native` says) with a copy per place.
pub fn place(cv: &mut Canvas, from: usize, places: &[Place], native: Native, b: Bounds) {
    if places == [Place::Native] {
        return;
    }
    let (s, parent) = units(cv.w, cv.h);
    // (one copy, the common case: moved where they are, no copying)
    if let [Place::At(item)] = places {
        let m = transform(item, native, b, s, parent);
        for c in &mut cv.cmds[from..] {
            *c = apply(&m, std::mem::replace(c, Cmd::Blur(0.0, 1.0)))
        }
        return;
    }
    let drawn: Vec<Cmd> = cv.cmds.drain(from..).collect();
    for p in places {
        let Place::At(item) = p else {
            cv.cmds.extend(drawn.iter().cloned());
            continue;
        };
        let m = transform(item, native, b, s, parent);
        cv.cmds.extend(drawn.iter().cloned().map(|c| apply(&m, c)));
    }
}

/// `place` for several groups of places, each with its own idea of how the drawn commands sit in the item's box.
pub fn place_groups(cv: &mut Canvas, from: usize, groups: &[(Vec<Place>, Native, Bounds)]) {
    let drawn: Vec<Cmd> = cv.cmds.drain(from..).collect();
    for (places, n, b) in groups {
        let f = cv.cmds.len();
        cv.cmds.extend(drawn.iter().cloned());
        place(cv, f, places, *n, *b);
    }
}

/// The HUD's units: px per unit and the screen's size in units (lazer's 1024x768 draw size kept by the smaller axis).
pub fn units(w: usize, h: usize) -> (f32, (f32, f32)) {
    let s = (w as f32 / 1024.0).min(h as f32 / 768.0);
    (s, (w as f32 / s, h as f32 / s))
}

/// Where the native screen point `pt` (px) goes for `item` (`place`'s map).
pub fn map_point(cv: &Canvas, item: &Item, n: Native, b: Bounds, pt: (f32, f32)) -> (f32, f32) {
    let (s, parent) = units(cv.w, cv.h);
    let m = transform(item, n, b, s, parent);
    (
        m[0] * pt.0 + m[1] * pt.1 + m[2],
        m[3] * pt.0 + m[4] * pt.1 + m[5],
    )
}

/// A 2x3 affine map: (x, y) -> (a x + b y + c, d x + e y + f).
type Affine = [f32; 6];

/// Native screen px -> the item's px: local u = Rn⁻¹ (P − at) / k, then s · (anchor + position + R S (u − origin)).
fn transform(item: &Item, n: Native, b: Bounds, s: f32, parent: (f32, f32)) -> Affine {
    let frac = |a: u32, lo: u32| {
        if a & (lo << 2) != 0 {
            1.0
        } else if a & (lo << 1) != 0 {
            0.5
        } else {
            0.0
        }
    };
    let [ml, mt, mr, mb] = b.margin;
    let size = (b.w + ml + mr, b.h + mt + mb);
    let origin = (
        frac(item.origin, 8) * size.0 - ml,
        frac(item.origin, 1) * size.1 - mt,
    );
    let anchor = (
        frac(item.anchor, 8) * parent.0,
        frac(item.anchor, 1) * parent.1,
    );
    // a legacy counter standing in for a lazer one: its text as tall as the lazer one's
    let fit = item
        .fit_height
        .filter(|_| b.h > 0.0)
        .map_or(1.0, |f| f / b.h);
    let scale = (item.scale.0 * fit, item.scale.1 * fit);
    let (sr, cr) = item.rot.to_radians().sin_cos();
    let (sn, cn) = (-n.rot).sin_cos();
    // R S Rn⁻¹ · s / k
    let rs = [cr * scale.0, -sr * scale.1, sr * scale.0, cr * scale.1];
    let ninv = [cn, -sn, sn, cn];
    let k = s / n.k;
    let l = [
        (rs[0] * ninv[0] + rs[1] * ninv[2]) * k,
        (rs[0] * ninv[1] + rs[1] * ninv[3]) * k,
        (rs[2] * ninv[0] + rs[3] * ninv[2]) * k,
        (rs[2] * ninv[1] + rs[3] * ninv[3]) * k,
    ];
    let base = (
        s * (anchor.0 + item.pos.0 - (rs[0] * origin.0 + rs[1] * origin.1)),
        s * (anchor.1 + item.pos.1 - (rs[2] * origin.0 + rs[3] * origin.1)),
    );
    [
        l[0],
        l[1],
        base.0 - (l[0] * n.at.0 + l[1] * n.at.1),
        l[2],
        l[3],
        base.1 - (l[2] * n.at.0 + l[3] * n.at.1),
    ]
}

fn apply(m: &Affine, c: Cmd) -> Cmd {
    let pt = |(x, y): (f32, f32)| (m[0] * x + m[1] * y + m[2], m[3] * x + m[4] * y + m[5]);
    let lin = |(x, y): (f32, f32)| (m[0] * x + m[1] * y, m[3] * x + m[4] * y);
    match c {
        Cmd::Sprite {
            img,
            cx,
            cy,
            w,
            h,
            ang,
            uv,
            tint,
            alpha,
            additive,
        } => {
            let (cx, cy) = pt((cx, cy));
            // the quad's edge vectors through the map (exact for whole quarter turns of the sprite itself)
            let (sa, ca) = ang.sin_cos();
            let (wv, hv) = (lin((ca * w, sa * w)), lin((-sa * h, ca * h)));
            let mirrored = wv.0 * hv.1 - wv.1 * hv.0 < 0.0;
            let uv = if mirrored {
                [uv[0], uv[3], uv[2], uv[1]]
            } else {
                uv
            };
            Cmd::Sprite {
                img,
                cx,
                cy,
                w: wv.0.hypot(wv.1),
                h: hv.0.hypot(hv.1),
                ang: wv.1.atan2(wv.0),
                uv,
                tint,
                alpha,
                additive,
            }
        }
        Cmd::Tris {
            pts,
            rgb,
            alpha,
            additive,
        } => Cmd::Tris {
            pts: pts.into_iter().map(pt).collect(),
            rgb,
            alpha,
            additive,
        },
        // (the HUD draws only sprites and flat triangles)
        c => c,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = r#"{ "Version": 1, "DrawableInfo": {
        "global": [
          { "Type": "osu.Game.Skinning.LegacyScoreCounter, osu.Game, Version=2026.804.2.0", "Position": { "x": -2.0, "y": 19.0 }, "Rotation": 0.0,
            "Scale": { "x": 1.0, "y": 1.0 }, "Anchor": 33, "Origin": 33, "Settings": {}, "Children": [] },
          { "Type": "osu.Game.Screens.Play.HUD.ArgonWedgePiece, osu.Game", "Position": { "x": 0, "y": 0 }, "Anchor": 9, "Origin": 9 },
          { "Type": "osu.Game.Skinning.SkinnableSprite, osu.Game", "Position": { "x": 0, "y": 0 }, "Anchor": 36, "Origin": 36, "Settings": { "sprite_name": "cat.png" } }
        ],
        "osu": [ { "Type": "osu.Game.Skinning.LegacyDefaultComboCounter, osu.Game", "Position": { "x": 0, "y": 0 }, "Rotation": 90.0, "Anchor": 12, "Origin": 12 } ],
        "mania": []
    } }"#;

    #[test]
    fn parses_sections_and_falls_back_per_section() {
        let l = Layout::parse(FILE).unwrap();
        let score = l.places("osu", Kind::Score);
        assert!(matches!(score[..], [Place::At(i)] if i.pos == (-2.0, 19.0) && i.anchor == 33));
        // listed nowhere but its section exists: hidden
        assert!(l.places("osu", Kind::Health).is_empty());
        // combo: the ruleset section; taiko has none, so stable's own
        assert_eq!(l.places("taiko", Kind::Combo), vec![Place::Native]);
        assert!(l.places("mania", Kind::Combo).is_empty());
        // lazer-only items stand for their legacy counterparts; the mod icons keep stable's own
        assert_eq!(
            Kind::of("osu.Game.Screens.Play.HUD.ArgonScoreCounter, osu.Game"),
            Some(Kind::Score)
        );
        assert_eq!(
            Kind::of("osu.Game.Skinning.Triangles.TrianglesPerformancePointsCounter, osu.Game"),
            Some(Kind::Pp)
        );
        assert_eq!(
            Kind::of("osu.Game.Screens.Play.HUD.ArgonWedgePiece, osu.Game"),
            Some(Kind::Wedge)
        );
        assert_eq!(
            Kind::of("osu.Game.Screens.Play.ArgonKeyCounterDisplay, osu.Game"),
            Some(Kind::KeysRow)
        );
        assert_eq!(
            Kind::lazer_text_height(
                "osu.Game.Skinning.Triangles.TrianglesPerformancePointsCounter, osu.Game"
            ),
            Some(16.0)
        );
        assert_eq!(
            Kind::of("osu.Game.Screens.Play.HUD.ArgonFooBar, osu.Game"),
            None
        );
        assert_eq!(
            Kind::of("osu.Game.Screens.Play.HUD.LongestComboCounter, osu.Game"),
            Some(Kind::LongestCombo)
        );
        assert_eq!(
            Kind::of("osu.Game.Screens.Play.HUD.PlayerTeamFlag, osu.Game"),
            Some(Kind::TeamFlag)
        );
        let aim = Layout::parse(r#"{ "Version": 1, "DrawableInfo": { "osu": [ { "Type": "osu.Game.Rulesets.Osu.HUD.AimErrorMeter, osu.Game.Rulesets.Osu",
            "Settings": { "hit_marker_size": 9.0, "hit_marker_style": 1, "average_marker_style": 0, "position_display_style": 1 } } ] } }"#).unwrap();
        let [Place::Native, Place::At(a)] = aim.places("osu", Kind::AimError)[..] else {
            panic!()
        };
        assert_eq!(
            a.aim,
            AimSettings {
                hit_size: 9.0,
                hit_plus: true,
                average_size: 12.0,
                average_plus: false,
                normalised: true
            }
        );
        assert_eq!(l.places("osu", Kind::Mods), vec![Place::Native]);
        assert_eq!(l.places("osu", Kind::Sprite).len(), 1);
        assert!(
            matches!(l.places("osu", Kind::Sprite)[0], Place::At(i) if i.sprite.as_deref() == Some("cat.png"))
        );
        // the old bare-list format: everything global, combos moved into each ruleset
        let old = Layout::parse(r#"[ { "Type": "osu.Game.Skinning.LegacyComboCounter, osu.Game", "Anchor": 12, "Origin": 12 } ]"#).unwrap();
        assert!(old.places("osu", Kind::Score).is_empty());
        assert_eq!(old.places("fruits", Kind::Combo).len(), 1);
    }

    #[test]
    fn text_items_fill_their_templates() {
        let l = Layout::parse(r##"{ "Version": 1, "DrawableInfo": { "global": [
            { "Type": "osu.Game.Skinning.Components.BeatmapAttributeText, osu.Game", "Settings": { "attribute": 5, "template": "♫ {Title} - {Artist} {{x}} {Label}: {Value}", "text_weight": 700, "text_colour": "#66CCFF" } },
            { "Type": "osu.Game.Skinning.Components.BeatmapAttributeText, osu.Game" },
            { "Type": "osu.Game.Skinning.Components.TextElement, osu.Game" },
            { "Type": "osu.Game.Skinning.Components.PlayerName, osu.Game" } ] } }"##).unwrap();
        let mut info = Info {
            player: "nmac".into(),
            ..Default::default()
        };
        info.attributes[4] = "4.20".into();
        info.attributes[5] = "Song".into();
        info.attributes[6] = "Band".into();
        let texts: Vec<String> = l
            .global
            .as_ref()
            .unwrap()
            .iter()
            .map(|i| i.text(&info).unwrap())
            .collect();
        assert_eq!(
            texts,
            [
                "♫ Song - Band {{x}} Title: Song",
                "Star Rating: 4.20",
                "Circles!",
                "nmac"
            ]
        );
        let t = &l.global.as_ref().unwrap()[0].text;
        assert_eq!((t.weight, t.colour), (700, [0.4, 0.8, 1.0, 1.0]));
        assert_eq!(
            (two(9.3), two(10.0), two(7.125)),
            ("9.3".into(), "10".into(), "7.13".into())
        );
        // 120 BPM for 1 s, 200 BPM for 3 s: the most common wins
        let tp = |time: f64, beat_length: f64| osm_beatmap::TimingPoint {
            time,
            beat_length,
            uninherited: true,
            meter: 4,
            sample_set: 0,
            sample_index: 0,
            volume: 100,
            effects: 0,
        };
        // the avatar: a 4x2 image filling a 4x4 box crops its sides; corners rounded away
        let wide = osm_assets::Image {
            w: 4,
            h: 2,
            rgba: (0..8).flat_map(|i| [i as u8 * 10, 0, 0, 255]).collect(),
        };
        let r = rounded_fill(&wide, 4, 4, 2.0);
        assert!(
            r.rgba[3] < 128 && r.rgba[(5 * 4 + 3) as usize] == 255,
            "{} {}",
            r.rgba[3],
            r.rgba[23]
        );
        assert_eq!(r.rgba[5 * 4], 10, "the second column of the centre square");
        // the team flag: a 4x2 image fitted into 4x4 sits in the middle rows over the backing
        let f = fit_on(&wide, 4, 4, [51; 3]);
        assert_eq!(
            (&f.rgba[0..4], f.rgba[(4 + 1) * 4]),
            (&[51, 51, 51, 255][..], 10)
        );
        let none = Layout::parse(r#"[ { "Type": "osu.Game.Screens.Play.HUD.PlayerAvatar, osu.Game", "Width": 80.0, "Height": 60.0, "Settings": { "corner_radius": 0.5 } } ]"#).unwrap();
        let a = &none.global.as_ref().unwrap()[0];
        assert_eq!(
            (a.kind, a.size, a.corner_radius),
            (Kind::Avatar, (Some(80.0), Some(60.0)), 0.5)
        );
        let flag = Layout::parse(
            r#"[ { "Type": "osu.Game.Screens.Play.HUD.PlayerFlag, osu.Game", "Width": 60.0 } ]"#,
        )
        .unwrap();
        assert_eq!(flag.global.as_ref().unwrap()[0].kind, Kind::Flag);
        // the wedge: transparent at the top, 0.25 at the bottom middle, its sheared-off corner empty
        let wg = wedge(40.0, 20.0, 0.8, 1.0, 1.0);
        assert_eq!((wg.w, wg.h), (56, 20));
        let a = |x: u32, y: u32| wg.rgba[((y * wg.w + x) * 4 + 3) as usize];
        assert!(
            a(28, 0) < 5 && (55..=64).contains(&a(28, 19)) && a(0, 0) == 0 && a(55, 19) == 0,
            "{} {}",
            a(28, 0),
            a(28, 19)
        );
        assert_eq!(
            most_common_beat_length(&[tp(500.0, 500.0), tp(1000.0, 300.0)], 4000.0),
            300.0
        );
    }

    #[test]
    fn places_by_anchor_origin_margin_scale_and_rotation() {
        // 1024x768: one px per unit. A 100x20 box with margin 10 drawn natively at (0, 0), 1 px per unit
        let mut cv = Canvas::new(1024, 768, 0);
        let draw = |cv: &mut Canvas| cv.rect(0.0, 0.0, 100.0, 20.0, [255.0; 3], 1.0, false);
        let b = Bounds {
            w: 100.0,
            h: 20.0,
            margin: [10.0; 4],
        };
        let n = Native {
            at: (0.0, 0.0),
            k: 1.0,
            rot: 0.0,
        };
        let item = Item {
            kind: Kind::Score,
            anchor: 33,
            origin: 33,
            pos: (-5.0, 0.0),
            rot: 0.0,
            scale: (2.0, 2.0),
            sprite: None,
            text: TextSettings {
                text: String::new(),
                attribute: 4,
                weight: 400,
                colour: [1.0; 4],
            },
            size: (None, None),
            corner_radius: 0.25,
            relative_width: true,
            collapse: true,
            invert_shear: false,
            fit_height: None,
            aim: AimSettings::default(),
        };
        draw(&mut cv);
        place(&mut cv, 0, &[Place::At(&item)], n, b);
        // top right: the box (120 x 40 units) ends 5 left of the edge at scale 2: content right edge = 1024 − 5 − 2·10
        let Cmd::Tris { pts, .. } = &cv.cmds[0] else {
            panic!()
        };
        assert_eq!((pts[1], pts[2]), ((999.0, 20.0), (999.0, 60.0)));
        assert_eq!(pts[0], (799.0, 20.0));
        // turned 90° clockwise about a centre origin at the screen's centre
        let item = Item {
            anchor: 18,
            origin: 18,
            pos: (0.0, 0.0),
            rot: 90.0,
            scale: (1.0, 1.0),
            ..item
        };
        cv.cmds.clear();
        draw(&mut cv);
        place(&mut cv, 0, &[Place::At(&item)], n, b);
        let Cmd::Tris { pts, .. } = &cv.cmds[0] else {
            panic!()
        };
        let near =
            |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3;
        assert!(near(pts[0], (512.0 + 10.0, 384.0 - 50.0)), "{:?}", pts[0]);
        // a sprite keeps its size and turns with the item; mirrored scale flips its texture
        let s = Cmd::Sprite {
            img: std::sync::Arc::new(osm_assets::Image {
                w: 1,
                h: 1,
                rgba: vec![0; 4],
            }),
            cx: 50.0,
            cy: 10.0,
            w: 100.0,
            h: 20.0,
            ang: 0.0,
            uv: [0.0, 0.0, 1.0, 1.0],
            tint: [1.0; 3],
            alpha: 1.0,
            additive: false,
        };
        let Cmd::Sprite {
            cx, cy, w, h, ang, ..
        } = apply(&transform(&item, n, b, 1.0, (1024.0, 768.0)), s.clone())
        else {
            panic!()
        };
        assert!(
            near((cx, cy), (512.0, 384.0))
                && near((w, h), (100.0, 20.0))
                && (ang - std::f32::consts::FRAC_PI_2).abs() < 1e-5
        );
        let flip = Item {
            rot: 0.0,
            scale: (1.0, -1.0),
            ..item
        };
        let Cmd::Sprite { uv, .. } = apply(&transform(&flip, n, b, 1.0, (1024.0, 768.0)), s) else {
            panic!()
        };
        assert_eq!(uv, [0.0, 1.0, 1.0, 0.0]);
    }
}
