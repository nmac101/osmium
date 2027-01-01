//! osu!mania's stage, ported from stable's mania stage, column, skin and HUD classes: the skin's `[Mania]` settings for the key count,
//! the stage layout (columns from `ColumnStart`, squeezed to fit the window), and per frame: column backgrounds and lines, the
//! judgement line, stage borders, key images and stage lights following the keys, barlines, notes and hold notes scrolling at the
//! play's speed (heads stop at the hit position while held, bodies clip there), hit and hold lighting, the judgement sprite, the
//! combo number and the vertical health bar. Positions are stable's virtual units (480 high), x from the screen's left edge.
use crate::draw::{Canvas, Cmd};
use crate::skinned::{text_layout, Sp, Sprites};
use osm_assets::{skin::SkinIni, SkinLookup};
use osm_beatmap::judge::{Event, Part};
use osm_beatmap::mania::{
    self,
    judge::{self as mj, ManiaPlay},
    Note, NoteKind, SpecialStyle,
};
use osm_beatmap::TimingPoint;
use std::{collections::HashMap, sync::Arc};

type Rgba = (u8, u8, u8, u8);

/// The skin's mania settings for one key count (`[Mania]` with `Keys: n`, else stable's defaults).
#[derive(Clone, Debug)]
pub struct StageConfig {
    pub keys: usize,
    pub version: f64,
    pub column_width: Vec<f32>,
    pub column_spacing: Vec<f32>,
    pub column_line_width: Vec<f32>,
    pub lighting_n_width: Vec<f32>,
    pub lighting_l_width: Vec<f32>,
    pub special: SpecialStyle,
    /// 0 left, 1 right, 2 both
    pub combo_burst: u8,
    pub barline_height: f32,
    pub judgement_line: bool,
    pub upside_down: bool,
    pub separate_score: bool,
    pub keys_under_notes: bool,
    /// the skin's SplitStages (None: split for Co-op and 10+ keys)
    pub split_from_skin: Option<bool>,
    pub column_start: f32,
    pub column_right: f32,
    pub hit_position: i32,
    pub light_position: i32,
    pub combo_position: i32,
    pub score_position: i32,
    pub stage_separation: f32,
    pub width_for_note_height_scale: f32,
    pub light_fps: i32,
    images: HashMap<String, String>,
    colours: HashMap<String, Rgba>,
    flips: HashMap<String, bool>,
    body_styles: HashMap<String, i32>,
}

/// .NET `Convert.ChangeType` to float / int with the invariant culture.
fn f32_of(v: &str) -> Option<f32> {
    v.trim().parse().ok()
}
fn i32_of(v: &str) -> Option<i32> {
    v.trim().parse().ok()
}
/// skin.ini bool: "true" / "false" (any case), else an integer
fn bool_of(v: &str) -> Option<bool> {
    v.trim()
        .to_ascii_lowercase()
        .parse()
        .ok()
        .or_else(|| v.trim().parse::<i32>().ok().map(|n| n != 0))
}
/// skin.ini colour: r,g,b[,a] with byte wrap (mania colours keep their alpha)
fn colour_of(v: &str) -> Option<Rgba> {
    let p: Vec<i32> = v
        .split(',')
        .map(|s| s.trim().parse().ok())
        .collect::<Option<_>>()?;
    match p.len() {
        3 => Some((p[0] as u8, p[1] as u8, p[2] as u8, 255)),
        4 => Some((p[0] as u8, p[1] as u8, p[2] as u8, p[3] as u8)),
        _ => None,
    }
}
/// `Enum.Parse(.., ignoreCase)`: a name or a number
fn enum_of(v: &str, names: &[&str]) -> Option<i32> {
    names
        .iter()
        .position(|n| n.eq_ignore_ascii_case(v.trim()))
        .map(|i| i as i32)
        .or_else(|| i32_of(v))
}

impl StageConfig {
    pub fn new(ini: &SkinIni, keys: usize) -> Self {
        let n = keys;
        let mut c = Self {
            keys,
            version: ini.version,
            column_width: vec![30.0; n],
            column_spacing: vec![0.0; n.saturating_sub(1)],
            column_line_width: vec![2.0; n + 1],
            lighting_n_width: vec![0.0; n],
            lighting_l_width: vec![0.0; n],
            special: SpecialStyle::None,
            combo_burst: 1,
            barline_height: 1.2,
            judgement_line: true,
            upside_down: false,
            separate_score: true,
            keys_under_notes: false,
            split_from_skin: None,
            column_start: 136.0,
            column_right: 19.0,
            hit_position: 402,
            light_position: 413,
            combo_position: 111,
            score_position: 325,
            stage_separation: 40.0,
            width_for_note_height_scale: 0.0,
            light_fps: 60,
            images: HashMap::new(),
            colours: HashMap::new(),
            flips: HashMap::new(),
            body_styles: HashMap::new(),
        };
        for i in 1..=n {
            c.colours.insert(format!("Colour{i}"), (0, 0, 0, 255));
            c.colours
                .insert(format!("ColourLight{i}"), (255, 255, 255, 255));
        }
        for (k, v) in [
            ("ColourColumnLine", (255, 255, 255, 255)),
            ("ColourJudgementLine", (255, 255, 255, 255)),
            ("ColourBarline", (255, 255, 255, 255)),
            ("ColourBreak", (255, 0, 0, 255)),
            ("ColourHold", (255, 199, 51, 255)),
            ("ColourKeyWarning", (0, 0, 0, 255)),
        ] {
            c.colours.insert(k.into(), v);
        }
        let Some(s) = ini.mania(keys) else { return c };
        let get = |k: &str| s.get(k).map(String::as_str);
        // a list overwrites the defaults it has values for (an unreadable entry reads as 0)
        let list = |k: &str, l: &mut Vec<f32>, f: &dyn Fn(f32) -> f32| {
            if let Some(v) = get(k) {
                let vals: Vec<f32> = v.split(',').map(|x| f32_of(x).unwrap_or(0.0)).collect();
                let m = if l.is_empty() {
                    vals.len()
                } else {
                    vals.len().min(l.len())
                };
                for (i, &x) in vals.iter().enumerate().take(m) {
                    if i == l.len() {
                        l.push(f(x))
                    } else {
                        l[i] = f(x)
                    }
                }
            }
        };
        list("ColumnLineWidth", &mut c.column_line_width, &|w| {
            if w > 0.0 && w < 2.0 {
                2.0
            } else {
                w
            }
        });
        if let Some(v) = get("BarlineHeight").and_then(f32_of) {
            c.barline_height = v
        }
        if let Some(v) = get("SpecialStyle").and_then(|v| enum_of(v, &["None", "Left", "Right"])) {
            c.special = match v {
                1 => SpecialStyle::Left,
                2 => SpecialStyle::Right,
                _ => SpecialStyle::None,
            }
        }
        list("ColumnWidth", &mut c.column_width, &|w| w.clamp(5.0, 100.0));
        list("ColumnSpacing", &mut c.column_spacing, &|w| w);
        for i in 0..n.saturating_sub(1) {
            if let Some(&w) = c.column_width.get(i + 1) {
                c.column_spacing[i] = c.column_spacing[i].max(-w)
            }
        }
        list("LightingNWidth", &mut c.lighting_n_width, &|w| w);
        list("LightingLWidth", &mut c.lighting_l_width, &|w| w);
        let mut image_keys = vec![];
        for i in 0..n {
            for suf in ["", "D"] {
                image_keys.push(format!("KeyImage{i}{suf}"))
            }
            for suf in ["", "H", "L", "T"] {
                image_keys.push(format!("NoteImage{i}{suf}"))
            }
        }
        for k in [
            "StageLeft",
            "StageRight",
            "StageBottom",
            "StageHint",
            "StageLight",
            "Hit0",
            "Hit50",
            "Hit100",
            "Hit200",
            "Hit300",
            "Hit300g",
            "LightingN",
            "LightingL",
            "WarningArrow",
        ] {
            image_keys.push(k.into())
        }
        for k in image_keys {
            if let Some(v) = get(&k).filter(|v| !v.is_empty()) {
                c.images.insert(k, v.replace('\\', "/"));
            }
        }
        let colour_keys: Vec<String> = c.colours.keys().cloned().collect();
        for k in colour_keys {
            if let Some(v) = get(&k).and_then(colour_of) {
                c.colours.insert(k, v);
            }
        }
        for i in -1..n as i32 {
            let num = if i < 0 { String::new() } else { i.to_string() };
            for k in [
                format!("KeyFlipWhenUpsideDown{num}"),
                format!("NoteFlipWhenUpsideDown{num}"),
                format!("NoteFlipWhenUpsideDown{num}H"),
                format!("NoteFlipWhenUpsideDown{num}L"),
                format!("NoteFlipWhenUpsideDown{num}T"),
            ] {
                if let Some(v) = get(&k).and_then(bool_of) {
                    c.flips.insert(k, v);
                }
            }
            let k = format!("NoteBodyStyle{num}");
            if let Some(v) = get(&k).and_then(|v| {
                enum_of(
                    v,
                    &[
                        "Stretch",
                        "",
                        "RepeatTop",
                        "RepeatBottom",
                        "RepeatTopAndBottom",
                    ],
                )
            }) {
                c.body_styles.insert(k, v);
            }
        }
        if let Some(v) = get("WidthForNoteHeightScale").and_then(f32_of) {
            c.width_for_note_height_scale = v
        }
        if let Some(v) = get("StageSeparation").and_then(f32_of) {
            c.stage_separation = v
        }
        c.stage_separation = c.stage_separation.max(5.0);
        if let Some(v) = get("SeparateScore").and_then(bool_of) {
            c.separate_score = v
        }
        c.split_from_skin = get("SplitStages").and_then(bool_of);
        if let Some(v) = get("KeysUnderNotes").and_then(bool_of) {
            c.keys_under_notes = v
        }
        if let Some(v) = get("ColumnStart").and_then(f32_of) {
            c.column_start = v
        }
        if let Some(v) = get("ColumnRight").and_then(f32_of) {
            c.column_right = v
        }
        if let Some(v) = get("JudgementLine").and_then(bool_of) {
            c.judgement_line = v
        }
        if let Some(v) = get("HitPosition").and_then(i32_of) {
            c.hit_position = v
        }
        c.hit_position = c.hit_position.clamp(240, 480);
        if let Some(v) = get("LightPosition").and_then(i32_of) {
            c.light_position = v
        }
        if let Some(v) = get("ComboPosition").and_then(i32_of) {
            c.combo_position = v
        }
        if let Some(v) = get("ScorePosition").and_then(i32_of) {
            c.score_position = v
        }
        if let Some(v) = get("UpsideDown").and_then(bool_of) {
            c.upside_down = v
        }
        if let Some(v) = get("LightFramePerSecond").and_then(i32_of) {
            c.light_fps = v
        }
        if c.light_fps <= 0 {
            c.light_fps = 24
        }
        if let Some(v) = get("ComboBurstStyle").and_then(|v| enum_of(v, &["Left", "Right", "Both"]))
        {
            c.combo_burst = v as u8
        }
        c
    }

    /// Split into two stages: never at 1 key, else the skin's choice, else for Co-op and 10+ keys.
    pub fn split(&self, mods: i32) -> bool {
        if self.keys <= 1 {
            return false;
        }
        self.split_from_skin
            .unwrap_or(self.keys >= 10 || mods & mania::mods::KEY_COOP != 0)
    }

    fn colour(&self, name: &str) -> Rgba {
        self.colours
            .get(&format!("Colour{name}"))
            .copied()
            .unwrap_or((255, 255, 255, 255))
    }
    /// A sprite's flip when the stage is upside down (`*FlipWhenUpsideDown<n><suffix>`, else without the number, else `default`).
    fn flip(&self, kind: &str, n: usize, suffix: &str, default: bool) -> bool {
        if !self.upside_down {
            return false;
        }
        self.flips
            .get(&format!("{kind}FlipWhenUpsideDown{n}{suffix}"))
            .or_else(|| self.flips.get(&format!("{kind}FlipWhenUpsideDown{suffix}")))
            .copied()
            .unwrap_or(default)
    }
    fn note_flip(&self, n: usize, suffix: &str, default: bool) -> bool {
        self.version >= 2.5 && self.flip("Note", n, suffix, default)
    }
    /// 0 stretch, 2 repeat from the top, 3 from the bottom (skins from 2.5), 4 centred
    fn body_style(&self, n: usize) -> i32 {
        if self.version < 2.5 {
            return 0;
        }
        self.body_styles
            .get(&format!("NoteBodyStyle{n}"))
            .or_else(|| self.body_styles.get("NoteBodyStyle"))
            .copied()
            .unwrap_or(3)
    }
    fn lighting_scale(&self, n: usize, widths: &[f32]) -> f32 {
        if self.version < 2.5 {
            return 1.0;
        }
        (if widths[n] > 0.0 {
            widths[n]
        } else {
            self.column_width[n]
        }) / 30.0
    }
}

/// One stage of the play (two when split).
#[derive(Clone, Debug, PartialEq)]
pub struct StageGeom {
    pub left: f32,
    pub width: f32,
    /// physical columns `first .. first + count`
    pub first: usize,
    pub count: usize,
    pub special: SpecialStyle,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    pub stages: Vec<StageGeom>,
    /// per column: (left, width)
    pub columns: Vec<(f32, f32)>,
    pub width_scale: f32,
}

/// stable's stage layout for a `vw`-wide (virtual) window: columns from `ColumnStart` with their spacing, the whole squeezed when it would pass
/// `ColumnRight` from the right edge; a split stage continues `StageSeparation` to the right.
pub fn layout(cfg: &StageConfig, split: bool, vw: f32) -> Layout {
    // stable's stage fits in WidthScaled
    let vw = crate::width_scaled(vw);
    let n = cfg.keys;
    let primary = if split { n.div_ceil(2) } else { n };
    let secondary = n > primary;
    let left = cfg.column_start.min(vw - cfg.column_right);
    let right = cfg.column_right.min(vw - cfg.column_start);
    let total: f32 = (0..n)
        .map(|j| {
            cfg.column_width[j]
                + if j > 0 {
                    cfg.column_spacing[j - 1]
                } else {
                    0.0
                }
        })
        .sum::<f32>()
        + if secondary { cfg.stage_separation } else { 0.0 };
    let over = (left + total + right - vw).max(0.0);
    let ws = (total - over) / total;
    let mut out = Layout {
        stages: vec![],
        columns: vec![],
        width_scale: ws,
    };
    let mut x = left;
    for (s, range) in [(0, 0..primary), (1, primary..n)]
        .into_iter()
        .filter(|(_, r)| !r.is_empty())
    {
        let mut st = StageGeom {
            left: x,
            width: 0.0,
            first: range.start,
            count: range.len(),
            special: SpecialStyle::None,
        };
        // the second stage mirrors the special style
        let style = if s == 0 {
            cfg.special
        } else {
            match cfg.special {
                SpecialStyle::Left => SpecialStyle::Right,
                SpecialStyle::Right => SpecialStyle::Left,
                o => o,
            }
        };
        if st.count > 4 && st.count.is_multiple_of(2) {
            st.special = style
        }
        for k in range {
            let gap = if k > 0 {
                cfg.column_spacing[k - 1] * ws
            } else {
                0.0
            };
            let w = cfg.column_width[k] * ws;
            out.columns.push((st.left + st.width + gap, w));
            st.width += w + gap;
        }
        x = st.left + st.width + cfg.stage_separation * ws;
        out.stages.push(st);
    }
    out
}

impl Layout {
    /// stable's `MinimumRatio`: min(the columns' width over 30 px each, the stage height ratio (1)).
    pub fn min_ratio(&self, cfg: &StageConfig) -> f32 {
        (cfg.column_width.iter().sum::<f32>() * self.width_scale / (30.0 * cfg.keys.max(1) as f32))
            .min(1.0)
    }
}

/// A column's key style: 0 plain (`1` sprites), 1 alternate (`2`, pink), 2 special (`S`, yellow) — by its place in its stage.
pub(crate) fn key_type(st: &StageGeom, col: usize) -> u8 {
    let (num, p) = ((col - st.first) as i32, st.count as i32);
    let special = st.special != SpecialStyle::None;
    let mut sc = if p % 2 == 0 {
        if special {
            if st.special == SpecialStyle::Left {
                0
            } else {
                p - 1
            }
        } else {
            -1
        }
    } else {
        2 + (p - 5) / 2
    };
    if special {
        sc = if st.special == SpecialStyle::Right {
            p - 1
        } else {
            0
        }
    }
    if num == sc {
        return 2;
    }
    let alt = if special {
        (num % 2 == 1 && st.special == SpecialStyle::Right)
            || (num % 2 == 0 && st.special == SpecialStyle::Left)
    } else {
        let half = p / 2;
        (p % 2 == 1 && num != half && num % 2 == 1)
            || (p % 2 == 0 && ((num < half && num % 2 == 1) || (num >= half && num % 2 == 0)))
    };
    alt as u8
}

/// stable's default mania keys (XNA names), filled outwards from index 4 (first stage) / 13 (second stage).
const DEFAULT_KEYS: [&str; 18] = [
    "A",
    "S",
    "D",
    "F",
    "Space",
    "J",
    "K",
    "L",
    "OemSemicolon",
    "Q",
    "W",
    "E",
    "R",
    "RightAlt",
    "U",
    "I",
    "O",
    "P",
];

/// The special column's place in its stage (-1: none): the scratch side for even counts with a special style, the middle for odd ones.
pub(crate) fn special_column(st: &StageGeom) -> i32 {
    let p = st.count as i32;
    if p % 2 == 0 {
        if st.special != SpecialStyle::None {
            if st.special == SpecialStyle::Left {
                0
            } else {
                p - 1
            }
        } else {
            -1
        }
    } else {
        2 + (p - 5) / 2
    }
}

/// Each column's keys (XNA names; the special column also has an alternate): the cfg's selected `ManiaLayouts<n>K[Split]` layout, else
/// stable's defaults (outwards from the middle of A S D F Space J K L ; for the first stage, of Q W E R RAlt U I O P for the second, the middle
/// key skipped for even counts below 10; a special column on Left / Right Shift with Left / Right Control).
pub fn column_keys(
    cfg: &crate::options::Cfg,
    stage: &StageConfig,
    lay: &Layout,
    split: bool,
) -> Vec<Vec<&'static str>> {
    let n = stage.keys;
    let name = |k: &str| crate::bindings::KEYS.iter().copied().find(|x| *x == k);
    let suffix = if split { "Split" } else { "" };
    let layouts: Vec<&str> = cfg
        .str(&format!("ManiaLayouts{n}K{suffix}"))
        .map_or(vec![], |v| v.split(';').collect());
    let selected = cfg
        .str(&format!("ManiaLayoutSelected{n}K{suffix}"))
        .and_then(|v| v.trim().parse::<i32>().ok())
        .filter(|&i| i >= 0 && (i as usize) < layouts.len());
    let mut out: Vec<Vec<&'static str>> = vec![vec![]; n];
    if let Some(l) = selected.map(|i| layouts[i as usize]) {
        // the layout's keys: one per column, then the alternates (one per stage); a key used twice keeps only its last place
        let mut keys: Vec<Option<&'static str>> = vec![None; n + if split { 2 } else { 1 }];
        for (i, k) in l.split_whitespace().enumerate().take(keys.len()) {
            let k = name(k);
            if k.is_some() {
                for x in keys.iter_mut() {
                    if *x == k {
                        *x = None
                    }
                }
            }
            keys[i] = k;
        }
        for (c, o) in out.iter_mut().enumerate() {
            o.extend(keys[c])
        }
        for (si, st) in lay.stages.iter().enumerate() {
            let sc = special_column(st);
            if st.special != SpecialStyle::None && sc >= 0 {
                out[st.first + sc as usize].extend(keys[n + si.min(1)])
            }
        }
        return out;
    }
    for (si, st) in lay.stages.iter().enumerate() {
        let num = si.min(1);
        let mut count = st.count as i32;
        let mut first = 0usize;
        if st.special != SpecialStyle::None {
            let sc = special_column(st) as usize;
            count -= 1;
            first = (sc == 0) as usize;
            out[st.first + sc] = vec![
                ["LeftShift", "RightShift"][num],
                ["LeftControl", "RightControl"][num],
            ];
        }
        let middle = [4, 13];
        let mut k = (middle[num] - count / 2).max(0) as usize;
        let skip = count % 2 == 0 && count < 10;
        for i in 0..count as usize {
            if skip && (k == 4 || k == 13) {
                k += 1
            }
            if let Some(&d) = DEFAULT_KEYS.get(k) {
                out[st.first + first + i] = vec![d]
            }
            k += 1;
        }
    }
    out
}

fn suffix(kind: u8) -> &'static str {
    match kind {
        1 => "2",
        2 => "S",
        _ => "1",
    }
}

/// The saved key layouts for `n` keys (cfg `ManiaLayouts<n>K[Split]`: layouts split by ';', each the column keys then the alternate
/// special keys (one per stage), XNA names, "None" for none) and the one in use (`ManiaLayoutSelected…`, −1 = the defaults).
pub struct KeyLayouts {
    pub layouts: Vec<Vec<Option<&'static str>>>,
    pub selected: i32,
    n: usize,
    split: bool,
}

impl KeyLayouts {
    fn slots(n: usize, split: bool) -> usize {
        n + if split { 2 } else { 1 }
    }
    fn keys(n: usize, split: bool) -> (String, String) {
        let s = if split { "Split" } else { "" };
        (
            format!("ManiaLayouts{n}K{s}"),
            format!("ManiaLayoutSelected{n}K{s}"),
        )
    }

    pub fn load(cfg: &crate::options::Cfg, n: usize, split: bool) -> Self {
        let (lk, sk) = Self::keys(n, split);
        let mut l = Self {
            layouts: vec![],
            selected: -1,
            n,
            split,
        };
        for s in cfg.str(&lk).map_or(vec![], |v| v.split(';').collect()) {
            let mut keys = vec![None; Self::slots(n, split)];
            let names: Vec<&str> = s.split_whitespace().collect();
            for i in 0..keys.len() {
                l.set_in(
                    &mut keys,
                    i,
                    names
                        .get(i)
                        .and_then(|k| crate::bindings::KEYS.iter().copied().find(|x| x == k)),
                )
            }
            l.layouts.push(keys);
        }
        let sel = cfg
            .str(&sk)
            .and_then(|v| v.trim().parse::<i32>().ok())
            .unwrap_or(-1);
        l.selected = if (sel as usize) < l.layouts.len() && sel >= 0 {
            sel
        } else {
            -1
        };
        l
    }

    /// A key into a slot; the same key elsewhere in the layout is cleared.
    fn set_in(&self, keys: &mut [Option<&'static str>], slot: usize, key: Option<&'static str>) {
        for k in keys.iter_mut() {
            if *k == key {
                *k = None
            }
        }
        keys[slot] = key;
    }

    /// `slot`: a column (0..n), or n + the stage for its alternate special key.
    pub fn set(&mut self, slot: usize, key: Option<&'static str>) {
        let Some(mut keys) =
            (self.selected >= 0).then(|| self.layouts[self.selected as usize].clone())
        else {
            return;
        };
        self.set_in(&mut keys, slot, key);
        self.layouts[self.selected as usize] = keys;
    }

    /// A new layout in front, selected, holding `keys` (the bindings in use, `CopyBindingToLayout`).
    pub fn insert_current(&mut self, keys: Vec<Option<&'static str>>) {
        let mut new = vec![None; Self::slots(self.n, self.split)];
        for (i, k) in keys.into_iter().enumerate().take(new.len()) {
            if k.is_some() {
                self.set_in(&mut new, i, k)
            }
        }
        self.layouts.insert(0, new);
        self.selected = 0;
    }

    /// Back into the cfg (stable writes only a non-empty list): the column keys, then the alternates up to the last one set.
    pub fn save(&self, cfg: &mut crate::options::Cfg) {
        let s = self
            .layouts
            .iter()
            .map(|k| {
                let last = (self.n..k.len())
                    .rev()
                    .find(|&i| k[i].is_some())
                    .unwrap_or(self.n - 1);
                k[..=last]
                    .iter()
                    .map(|x| x.unwrap_or("None"))
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect::<Vec<_>>()
            .join(";");
        let s = s.trim_end_matches(';');
        if s.is_empty() {
            return;
        }
        let (lk, sk) = Self::keys(self.n, self.split);
        cfg.set(&lk, s.to_string());
        cfg.set(&sk, self.selected.to_string());
    }
}

/// The bindings in use as layout slots: each column's key, then each stage's alternate special key (`CopyBindingToLayout`).
pub fn layout_slots(
    keys: &[Vec<&'static str>],
    lay: &Layout,
    split: bool,
) -> Vec<Option<&'static str>> {
    let n = keys.len();
    let mut out: Vec<Option<&'static str>> = keys.iter().map(|k| k.first().copied()).collect();
    out.resize(n + if split { 2 } else { 1 }, None);
    for (si, st) in lay.stages.iter().enumerate() {
        let sc = special_column(st);
        if st.special != SpecialStyle::None && sc >= 0 {
            out[n + si.min(1)] = keys[st.first + sc as usize].get(1).copied()
        }
    }
    out
}

/// The stage's textures for the play.
pub struct ManiaSprites {
    key_up: Vec<Option<Sp>>,
    key_down: Vec<Option<Sp>>,
    note: Vec<Vec<Sp>>,
    head: Vec<Vec<Sp>>,
    tail: Vec<Vec<Sp>>,
    body: Vec<Vec<Sp>>,
    light: Vec<Sp>,
    left: Option<Sp>,
    right: Option<Sp>,
    bottom: Vec<Sp>,
    hint: Option<Sp>,
    hits: [Vec<Sp>; 6],
    lighting_n: Vec<Sp>,
    lighting_l: Vec<Sp>,
    warning: Option<Sp>,
    hidden: Option<Sp>,
    bar_bg: Option<Sp>,
    bar_fill: Vec<Sp>,
    bar_new: bool,
    white: Arc<osm_assets::Image>,
    /// `comboburst-mania` frames (any source), the built-in `flashlightv2_mania` overlay
    bursts: Vec<Sp>,
    flashlight: Option<Sp>,
    /// Aller Bold for the key labels, and the labels rendered so far by (column, px)
    label_font: Option<fontdue::Font>,
    labels: std::sync::Mutex<HashMap<(usize, u32), Option<Arc<osm_assets::Image>>>>,
}

impl ManiaSprites {
    /// `native`: a mania map (its folder's images count); converts use only the skin and the built-in art.
    pub fn load(skin: &SkinLookup, cfg: &StageConfig, lay: &Layout, native: bool) -> Self {
        let l = SkinLookup {
            beatmap_dir: skin.beatmap_dir.clone().filter(|_| native),
            skin_dir: skin.skin_dir.clone(),
            builtin: skin.builtin,
            hires: skin.hires,
        };
        let sp = |f: osm_assets::Found| Sp {
            img: Arc::new(f.img),
            scale: f.scale,
        };
        let one = |key: &str, def: &str| {
            cfg.images
                .get(key)
                .and_then(|p| l.find(p))
                .or_else(|| l.find(def))
                .map(sp)
        };
        let all = |key: &str, def: &str| -> Vec<Sp> {
            let v = cfg
                .images
                .get(key)
                .map(|p| l.frames(p, true))
                .unwrap_or_default();
            if v.is_empty() { l.frames(def, true) } else { v }
                .into_iter()
                .map(sp)
                .collect()
        };
        let n = cfg.keys;
        let kinds: Vec<u8> = (0..n)
            .map(|c| {
                lay.stages
                    .iter()
                    .find(|s| (s.first..s.first + s.count).contains(&c))
                    .map_or(0, |s| key_type(s, c))
            })
            .collect();
        let key = |c: usize, d: &str| {
            one(
                &format!("KeyImage{c}{d}"),
                &format!("mania-key{}{d}", suffix(kinds[c])),
            )
        };
        let note = |c: usize, s: &str| {
            all(
                &format!("NoteImage{c}{s}"),
                &format!("mania-note{}{s}", suffix(kinds[c])),
            )
        };
        let source3 = SkinLookup {
            beatmap_dir: None,
            skin_dir: skin.skin_dir.clone(),
            builtin: skin.builtin,
            hires: skin.hires,
        };
        let bar_fill: Vec<Sp> = source3
            .frames("scorebar-colour", true)
            .into_iter()
            .map(sp)
            .collect();
        let bar_new = source3
            .frames("scorebar-colour", true)
            .first()
            .is_some_and(|f| f.source == osm_assets::Source::Builtin)
            || source3
                .find("scorebar-marker")
                .is_some_and(|f| f.source == osm_assets::Source::Skin);
        // a built-in animated colour bar stands for the plain one
        let bar_fill = if bar_new
            && source3
                .frames("scorebar-colour", true)
                .first()
                .is_some_and(|f| f.source == osm_assets::Source::Builtin)
        {
            source3
                .find("scorebar-colour")
                .map(sp)
                .into_iter()
                .collect()
        } else {
            bar_fill
        };
        let lighting_n = all("LightingN", "lightingN");
        let lighting_l = {
            let v = all("LightingL", "lightingL");
            if v.is_empty() {
                lighting_n.clone()
            } else {
                v
            }
        };
        Self {
            key_up: (0..n).map(|c| key(c, "")).collect(),
            key_down: (0..n).map(|c| key(c, "D")).collect(),
            note: (0..n).map(|c| note(c, "")).collect(),
            head: (0..n).map(|c| note(c, "H")).collect(),
            tail: (0..n)
                .map(|c| {
                    let v = note(c, "T");
                    if v.is_empty() {
                        note(c, "H")
                    } else {
                        v
                    }
                })
                .collect(),
            body: (0..n).map(|c| note(c, "L")).collect(),
            light: all("StageLight", "mania-stage-light"),
            left: one("StageLeft", "mania-stage-left"),
            right: one("StageRight", "mania-stage-right"),
            bottom: all("StageBottom", "mania-stage-bottom"),
            hint: one("StageHint", "mania-stage-hint"),
            hits: ["0", "50", "100", "200", "300", "300g"]
                .map(|h| all(&format!("Hit{h}"), &format!("mania-hit{h}"))),
            lighting_n,
            lighting_l,
            warning: one("WarningArrow", "mania-warningarrow"),
            hidden: skin
                .find_in("mania-stage-hidden", osm_assets::Source::Builtin)
                .map(sp),
            bar_bg: source3.find("scorebar-bg").map(sp),
            bar_fill,
            bar_new,
            white: Arc::new(osm_assets::Image {
                w: 1,
                h: 1,
                rgba: vec![255; 4],
            }),
            bursts: skin
                .frames("comboburst-mania", true)
                .into_iter()
                .map(sp)
                .collect(),
            flashlight: skin
                .builtin
                .iter()
                .find_map(|r| r.image("flashlightv2_mania"))
                .map(|i| Sp {
                    img: Arc::new(i),
                    scale: 1,
                }),
            label_font: skin
                .builtin
                .iter()
                .find_map(|r| r.bytes("Aller_Bd"))
                .and_then(|b| fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok()),
            labels: Default::default(),
        }
    }
}

/// The play's mania state the renderer keeps (notes come with each judged snapshot).
pub struct ManiaScene {
    pub cfg: StageConfig,
    pub sprites: ManiaSprites,
    pub split: bool,
    pub relative_speed: f64,
    /// (offset, beat length) scroll speed sections, the last at +inf, and the unit-speed distance at each section's start; barline times;
    /// warning arrow times
    speed: Vec<(f64, f64)>,
    cum: Vec<f64>,
    barlines: Vec<f64>,
    arrows: Vec<f64>,
    /// unit-speed distances of each note's start and end (the notes stay the same for the play)
    note_dist: std::sync::OnceLock<Vec<(f64, f64)>>,
    /// the notes' and barlines' scroll keyframes, for one scroll speed and set of sprite heights
    key_cache: std::sync::Mutex<Option<Arc<KeyCache>>>,
    /// the barlines' keyframes for one scroll speed
    bar_cache: std::sync::Mutex<Option<(u64, Arc<Vec<(Keys, bool)>>)>>,
    /// the Hidden / Fade In mask's state at a 60 Hz step at least 1 s behind the last drawn frame, to go on from
    hidden_cache: std::sync::Mutex<Option<HiddenResume>>,
    /// (note states, keyframes, song ms, first note): every note before it was finished or past its last keyframe then, so stays so
    /// later on with the same note states and keyframes
    live_from: std::sync::Mutex<(usize, usize, i32, usize)>,
    /// beat lengths of the uninherited points (the stage light's fade length)
    reds: Vec<TimingPoint>,
    /// the columns' key names (labels shown over the keys for 3.5 s from `labels_from` game-clock ms)
    pub key_names: Vec<String>,
    pub labels_from: Option<f64>,
    /// "IgnoreBarline" option
    pub no_barlines: bool,
    /// "ComboBurst" option: the `comboburst-mania` sprite slides along the stage at each burst; skin.ini ComboBurstRandom picks it at random
    pub combo_burst: bool,
    pub burst_random: bool,
}

/// Scroll sections (stable `ReCalculate`): every control point of a mania map (uninherited only for a convert), inherited ones at the last
/// red beat length × their slider-velocity factor (0.1 .. 100), a point at an equal offset replacing the previous, equal speeds merged; the
/// first starts a whole measure before 0. Returns (speed sections, timing sections (offset, beat length, meter, effects)).
fn sections(
    bm: &osm_beatmap::Beatmap,
    native: bool,
) -> (Vec<(f64, f64)>, Vec<(f64, f64, i32, i32)>) {
    let list: Vec<&TimingPoint> = bm
        .timing_points
        .iter()
        .filter(|p| native || p.uninherited)
        .collect();
    let (mut speed, mut timing): (Vec<(f64, f64)>, Vec<(f64, f64, i32, i32)>) = (vec![], vec![]);
    let Some(first) = list.first() else {
        return (speed, timing);
    };
    let mut bl = first.beat_length;
    for p in &list {
        let b = if p.beat_length < 0.0 {
            bl * ((-p.beat_length as f32).clamp(10.0, 10000.0) / 100.0) as f64
        } else {
            p.beat_length
        };
        if speed.last().is_some_and(|s| p.time <= s.0) {
            speed.pop();
        }
        if speed.last().is_none_or(|s| b != s.1) {
            speed.push((p.time, b))
        }
        if p.beat_length >= 0.0 {
            timing.push((p.time, b, p.meter, p.effects));
            bl = b
        }
    }
    let m = first.beat_length * first.meter as f64;
    let mut o = first.time;
    if m > 0.0 {
        while o >= 0.0 {
            o -= m
        }
        o -= m
    }
    if let Some(s) = speed.first_mut() {
        s.0 = o
    }
    if let Some(t) = timing.first_mut() {
        t.0 = o
    }
    speed.push((f64::INFINITY, 0.0));
    (speed, timing)
}

impl ManiaScene {
    pub fn new(
        bm: &osm_beatmap::Beatmap,
        notes: &[Note],
        cfg: StageConfig,
        sprites: ManiaSprites,
        split: bool,
        relative_speed: f64,
    ) -> Self {
        let native = mania::is_native(bm);
        let (speed, timing) = sections(bm, native);
        let last_note = notes.iter().map(|n| n.end).max().unwrap_or(i32::MIN);
        let first_note = notes.iter().map(|n| n.start).min().unwrap_or(i32::MAX);
        let mut barlines = vec![];
        for (i, &(off, bl, meter, fx)) in timing.iter().enumerate() {
            let end = timing
                .get(i + 1)
                .map_or(last_note as f64 + 1.0, |n| n.0 - 1.0);
            if end < -1001.0 {
                continue;
            }
            let mut t = off;
            while t < end {
                if t > off || fx & 8 == 0 {
                    barlines.push(t)
                }
                let step = bl * meter as f64;
                if step < 0.001 {
                    break;
                }
                t += step;
            }
        }
        let mut arrows = vec![];
        let mut t = first_note - 1000;
        while speed.first().is_some_and(|s| t as f64 > s.0) && arrows.len() < 3 {
            arrows.push(t as f64);
            t -= 1000
        }
        let mut cum = vec![0.0];
        for w in speed.windows(2).take(speed.len().saturating_sub(2)) {
            cum.push(cum.last().unwrap() + mania::distance(1.0, w[0].1, w[1].0 - w[0].0))
        }
        Self {
            cfg,
            sprites,
            split,
            relative_speed,
            speed,
            cum,
            note_dist: Default::default(),
            key_cache: Default::default(),
            bar_cache: Default::default(),
            hidden_cache: Default::default(),
            live_from: Default::default(),
            barlines,
            arrows,
            reds: bm
                .timing_points
                .iter()
                .filter(|p| p.uninherited)
                .cloned()
                .collect(),
            key_names: vec![],
            labels_from: None,
            no_barlines: false,
            combo_burst: false,
            burst_random: false,
        }
    }

    /// The same scene for a reloaded map (its notes may have changed).
    pub fn reset_cache(mut self) -> Self {
        self.note_dist = Default::default();
        self.key_cache = Default::default();
        self.bar_cache = Default::default();
        self.hidden_cache = Default::default();
        self.live_from = Default::default();
        self
    }

    /// The barlines' scroll keyframes (and whether they are `in_order`), cached.
    fn bar_keys(&self) -> Arc<Vec<(Keys, bool)>> {
        let mut c = self.bar_cache.lock().unwrap();
        if let Some((s, k)) = c.as_ref().filter(|c| c.0 == self.relative_speed.to_bits()) {
            let _ = s;
            return k.clone();
        }
        let k = Arc::new(
            self.barlines
                .iter()
                .map(|&b| {
                    let k = self.keys(b, self.cfg.barline_height as f64, 0.0, 0.0);
                    let o = in_order(&k);
                    (k, o)
                })
                .collect::<Vec<_>>(),
        );
        *c = Some((self.relative_speed.to_bits(), k.clone()));
        k
    }

    /// The scroll keyframes of every note (`heights`: per column the note, hold head and tail sprite heights) and barline, cached.
    fn key_cache(&self, notes: &[Note], heights: &[(f32, f32, f32)]) -> Arc<KeyCache> {
        let mut c = self.key_cache.lock().unwrap();
        if let Some(k) = c
            .as_ref()
            .filter(|k| k.speed == self.relative_speed.to_bits() && k.heights == heights)
        {
            return k.clone();
        }
        let notes = notes
            .iter()
            .map(|n| {
                let (nh, lh, th) = heights.get(n.column).copied().unwrap_or_default();
                let hh = if n.kind == NoteKind::Normal { nh } else { lh };
                let (s, e, i) = (
                    n.start as f64,
                    n.end as f64,
                    self.offset_index(n.start as f64),
                );
                let head_back = self.keys_back(s, i, hh as f64, 0.0);
                let mut nk = NoteKeys {
                    in_order: false,
                    head: self.keys(s, hh as f64, 0.0, 0.0),
                    head_back,
                    body: if n.is_long() {
                        self.keys(s, hh as f64 / 2.0, -hh / 2.0, e - s)
                    } else {
                        vec![]
                    },
                    tail: if n.is_long() {
                        self.keys(e, th as f64, 0.0, 0.0)
                    } else {
                        vec![]
                    },
                };
                nk.in_order = [&nk.head, &nk.body, &nk.tail].iter().all(|k| in_order(k));
                nk
            })
            .collect();
        let k = Arc::new(KeyCache {
            speed: self.relative_speed.to_bits(),
            heights: heights.to_vec(),
            notes,
        });
        *c = Some(k.clone());
        k
    }

    /// Unit-speed scroll distance from the first section's start to `t` (before it the first section's speed goes on).
    fn unit_dist(&self, t: f64) -> f64 {
        let n = self.cum.len();
        if n == 0 {
            return t;
        }
        let i = self.speed[..n]
            .partition_point(|s| s.0 <= t)
            .saturating_sub(1);
        let (a, bl) = self.speed[i];
        self.cum[i] + mania::distance(1.0, bl, t - a)
    }

    /// The section in effect just before `time` (stable's `findOffsetIndex`: the last starting before it, else the first).
    fn offset_index(&self, time: f64) -> usize {
        self.speed.partition_point(|s| s.0 < time).saturating_sub(1)
    }

    /// stable's scroll transforms of a sprite timed at `time` (`addTransformations`): vertical movement keyframes in whole ms from where
    /// it comes in (min(`extra`, 0)) to the hit position at `time`, on for `extra_time` of scrolling, then out to 480 + max(`extra`, 0).
    fn keys(&self, time: f64, extra: f64, offset_y: f32, extra_time: f64) -> Keys {
        let i = self.offset_index(time);
        let mut k = self.keys_back(time, i, extra, offset_y);
        k.extend(self.keys_forward(time, i, extra, offset_y, extra_time));
        k.sort_by_key(|k| (k.0, k.1));
        k
    }

    fn keys_back(&self, mut end: f64, index: usize, extra: f64, offset_y: f32) -> Keys {
        let (rs, mut pos, top) = (
            self.relative_speed,
            self.cfg.hit_position as f64,
            extra.min(0.0),
        );
        let mut k = vec![];
        for &(off, bl) in self.speed[..=index.min(self.speed.len().saturating_sub(1))]
            .iter()
            .rev()
        {
            let (mut from, mut p) = (off, pos - mania::distance(rs, bl, end - off));
            if from == end {
                continue;
            }
            if p < top {
                (from, p) = (end - mania::time_for(rs, bl, pos - top), top)
            }
            k.push((
                from as i32,
                end as i32,
                (p + offset_y as f64) as f32,
                (pos + offset_y as f64) as f32,
            ));
            if p == top {
                break;
            }
            (end, pos) = (from, p);
        }
        k
    }

    fn keys_forward(
        &self,
        mut start: f64,
        index: usize,
        extra: f64,
        offset_y: f32,
        extra_time: f64,
    ) -> Keys {
        let (rs, hp) = (self.relative_speed, self.cfg.hit_position as f64);
        let (mut pos, mut limit, mut until) = (hp, f64::INFINITY, start + extra_time);
        let mut k = vec![];
        for i in index..self.speed.len().saturating_sub(1) {
            let bl = self.speed[i].1;
            loop {
                let mut to = self.speed[i + 1].0.min(until);
                let mut p = pos + mania::distance(rs, bl, to - start);
                if start != to {
                    if p > limit {
                        (to, p) = (start + mania::time_for(rs, bl, limit - pos), limit)
                    }
                    k.push((
                        start as i32,
                        to as i32,
                        pos as f32 + offset_y,
                        p as f32 + offset_y,
                    ));
                    if p == limit {
                        return k;
                    }
                    (start, pos) = (to, p);
                }
                if to != until {
                    break;
                }
                (limit, until) = (p - hp + 480.0 + extra.max(0.0), f64::INFINITY);
            }
        }
        k
    }

    /// The time the unit-speed distance reaches `d` (inverse of `unit_dist`).
    fn unit_time(&self, d: f64) -> f64 {
        if self.cum.is_empty() {
            return d;
        }
        let i = self.cum.partition_point(|&c| c <= d).saturating_sub(1);
        let (a, bl) = self.speed[i];
        a + mania::time_for(1.0, bl, d - self.cum[i])
    }
}

/// Where `hidden_state` stopped: (lead-in start, step bits), the step's time, the events up to it (inclusive), mask alpha and size before it.
#[derive(Clone, Copy)]
struct HiddenResume {
    key: (i32, u64),
    f: f64,
    k: usize,
    a: f32,
    size: f32,
}

/// Vertical movement keyframes (start ms, end ms, from y, to y), sorted.
type Keys = Vec<(i32, i32, f32, f32)>;

/// A note's keyframes: the head's (and its way in alone: its way out is dropped while it is held), the hold body's and the tail's.
struct NoteKeys {
    /// `key_y_in_order` works for these (but `head_back`)
    in_order: bool,
    head: Keys,
    head_back: Keys,
    body: Keys,
    tail: Keys,
}

struct KeyCache {
    speed: u64,
    heights: Vec<(f32, f32, f32)>,
    notes: Vec<NoteKeys>,
}

/// A sprite's y at `t` from its keyframes (stable's transform update): the first one running wins, between two the last one ended
/// holds; None (not drawn) before the first starts or after the last ends.
fn key_y(k: &[(i32, i32, f32, f32)], t: i32) -> Option<f32> {
    let (first, last) = (k.iter().map(|k| k.0).min()?, k.iter().map(|k| k.1).max()?);
    if t < first || t > last {
        return None;
    }
    let running = k.iter().find(|k| k.0 <= t && t <= k.1);
    y_of(running, || k.iter().rev().find(|k| k.1 < t), t)
}

/// `key_y` for `in_order` keyframes: an Aspire note can have tens of thousands.
fn key_y_in_order(k: &[(i32, i32, f32, f32)], t: i32) -> Option<f32> {
    if t < k.first()?.0 || t > k.last()?.1 {
        return None;
    }
    let i = k.partition_point(|k| k.1 < t);
    y_of(
        k.get(i).filter(|k| k.0 <= t),
        || k.get(i.checked_sub(1)?),
        t,
    )
}

/// The starts and the ends both only go up.
fn in_order(k: &Keys) -> bool {
    k.is_sorted_by(|a, b| a.0 <= b.0 && a.1 <= b.1)
}

fn key_y_as(in_order: bool, k: &Keys, t: i32) -> Option<f32> {
    if in_order {
        key_y_in_order(k, t)
    } else {
        key_y(k, t)
    }
}

/// The y at `t` in the keyframe running then, else the end of the one before.
fn y_of<'a>(
    running: Option<&(i32, i32, f32, f32)>,
    before: impl FnOnce() -> Option<&'a (i32, i32, f32, f32)>,
    t: i32,
) -> Option<f32> {
    if let Some(&(a, b, y0, y1)) = running {
        return Some(if y0 == y1 || t == a {
            y0
        } else if a == b {
            y1
        } else {
            osm_beatmap::storyboard::ease(
                0,
                (t - a) as f64,
                y0 as f64,
                (y1 - y0) as f64,
                (b - a) as f64,
            ) as f32
        });
    }
    before().map(|k| k.3)
}

/// Converts stage px to screen px, mirroring vertically when the stage is upside down.
struct View {
    ratio: f32,
    ud: bool,
}

impl View {
    /// A sprite rect (virtual units, normal orientation) to screen: (cx, cy, w, h).
    fn rect(&self, x0: f32, y0: f32, x1: f32, y1: f32) -> (f32, f32, f32, f32) {
        let (y0, y1) = if self.ud {
            (480.0 - y1, 480.0 - y0)
        } else {
            (y0, y1)
        };
        (
            (x0 + x1) / 2.0 * self.ratio,
            (y0 + y1) / 2.0 * self.ratio,
            (x1 - x0) * self.ratio,
            (y1 - y0) * self.ratio,
        )
    }
    fn clip(&self, x0: f32, y0: f32, x1: f32, y1: f32) -> [f32; 4] {
        let (y0, y1) = if self.ud {
            (480.0 - y1, 480.0 - y0)
        } else {
            (y0, y1)
        };
        [
            x0 * self.ratio,
            y0 * self.ratio,
            x1 * self.ratio,
            y1 * self.ratio,
        ]
    }
}

fn tint(c: Rgba) -> [f32; 3] {
    [c.0, c.1, c.2].map(|v| v as f32 / 255.0)
}

/// The part of a repeating body from `top` to `bottom` within `room` px of the screen: its top and bottom, and the texture row (`row` at `top`) it starts at.
fn body_rows(top: f64, bottom: f64, row: f64, tex_h: f64, room: f64) -> (f32, f32, f32) {
    let y = top.max(-room);
    let row = (row + (y - top) * 1.6).rem_euclid(tex_h);
    (y as f32, bottom.min(480.0 + room) as f32, row as f32)
}

/// Push a textured quad covering virtual rect (x0, y0)-(x1, y1); `flip` mirrors the texture vertically, `uv_v` = the texture rows shown.
#[allow(clippy::too_many_arguments)]
fn quad(
    cv: &mut Canvas,
    v: &View,
    img: &Arc<osm_assets::Image>,
    (x0, y0, x1, y1): (f32, f32, f32, f32),
    uv_v: (f32, f32),
    flip: bool,
    tint: [f32; 3],
    alpha: f32,
    additive: bool,
) {
    if alpha <= 0.0 || x1 <= x0 || y1 <= y0 {
        return;
    }
    let (cx, cy, w, h) = v.rect(x0, y0, x1, y1);
    // an upside-down stage mirrors only where a sprite sits; its picture turns over just when `flip` says so (stable's FlipVertical)
    let (t0, t1) = if flip { (uv_v.1, uv_v.0) } else { uv_v };
    cv.cmds.push(Cmd::Sprite {
        img: img.clone(),
        cx,
        cy,
        w,
        h,
        ang: 0.0,
        uv: [0.0, t0, 1.0, t1],
        tint,
        alpha,
        additive,
    });
}

fn disp(s: &Sp) -> (f32, f32) {
    (
        s.img.w as f32 / s.scale as f32,
        s.img.h as f32 / s.scale as f32,
    )
}
fn frame(v: &[Sp], since: f64, delay: f64, once: bool) -> Option<&Sp> {
    if v.is_empty() {
        return None;
    }
    let i = if delay > 0.0 {
        (since.max(0.0) / delay) as usize
    } else {
        0
    };
    Some(
        &v[if once {
            i.min(v.len() - 1)
        } else {
            i % v.len()
        }],
    )
}
fn out_quad(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * (2.0 - x)
}
fn in_quad(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x
}
fn lerp(a: f32, b: f32, t: f64, t0: f64, t1: f64) -> f32 {
    if t1 <= t0 {
        return if t >= t1 { b } else { a };
    }
    a + (b - a) * ((t - t0) / (t1 - t0)).clamp(0.0, 1.0) as f32
}

/// The judgement sprite's (alpha, scale, rotation) `dt` ms after a trigger; `a0`: its alpha at the trigger; `rot`: a miss's tilt.
fn judgement_frame(dt: f64, miss: bool, a0: f32, rot: f32) -> (f32, f32, f32) {
    let alpha = if dt <= 20.0 {
        a0 + (1.0 - a0) * out_quad((dt / 20.0) as f32)
    } else if dt < 180.0 {
        1.0
    } else {
        1.0 - in_quad(((dt - 180.0) / 40.0) as f32)
    };
    if miss {
        return (
            alpha,
            1.2 - 0.2 * out_quad((dt / 100.0) as f32),
            rot * out_quad((dt / 100.0) as f32),
        );
    }
    // the first active scale transform wins: 0.8 -> 1 over 40, then the 1 -> 0.7 one (from the trigger) over 80, held, 0.7 -> 0.4 (ease in) at 180
    let scale = if dt <= 40.0 {
        0.8 + 0.2 * (dt / 40.0) as f32
    } else if dt <= 80.0 {
        1.0 - 0.3 * (dt / 80.0) as f32
    } else if dt < 180.0 {
        0.7
    } else {
        0.7 - 0.3 * in_quad(((dt - 180.0) / 40.0) as f32)
    };
    (alpha, scale, 0.0)
}

/// The keys' press / release history: per column the last press and the release after it, at `t`.
fn key_history(
    inputs: &[osm_beatmap::judge::Input],
    n: usize,
    t: i32,
) -> Vec<(Option<i32>, Option<i32>)> {
    let k = inputs.partition_point(|i| i.t <= t);
    let mut out = vec![(None, None); n];
    let cur = k.checked_sub(1).map_or(0, |i| inputs[i].keys);
    let mut done = vec![false; n];
    // walk back over the frames (2.5 s is enough for every effect that follows a press or release)
    let mut later = cur;
    for i in (0..k).rev() {
        let f = &inputs[i];
        let before = if i == 0 { 0 } else { inputs[i - 1].keys };
        for c in 0..n {
            if done[c] {
                continue;
            }
            let (b, a) = (before & 1 << c != 0, f.keys & 1 << c != 0);
            if !b && a {
                out[c].0 = Some(f.t);
                done[c] = true
            }
            if b && !a && out[c].1.is_none() && later & 1 << c == 0 {
                out[c].1 = Some(f.t)
            }
        }
        later = f.keys;
        if t - f.t > 2500 || done.iter().all(|&d| d) {
            break;
        }
    }
    for c in 0..n {
        if cur & 1 << c != 0 {
            out[c].1 = None
        }
    }
    out
}

impl crate::Scene {
    /// The mania frame at song time `t` (stage, notes, effects and the HUD).
    pub(crate) fn draw_mania(
        &self,
        m: &ManiaScene,
        t: i32,
        w: usize,
        h: usize,
        sp: &Sprites,
        fail: f32,
    ) -> Canvas {
        let mut cv = Canvas::new(w, h, crate::BG);
        let ratio = h as f32 / 480.0;
        let vw = w as f32 / ratio;
        let Some(play) = self.judged.mania.clone() else {
            return cv;
        };
        let cfg = &m.cfg;
        let s = &m.sprites;
        let lay = layout(cfg, m.split, vw);
        let v = View {
            ratio,
            ud: cfg.upside_down,
        };
        let tf = t as f64;
        let n = cfg.keys.min(lay.columns.len());
        let alpha = self.layers.0;
        let hp = cfg.hit_position as f32;
        let keys = key_history(&self.judged.inputs, n, t);
        let white = s.white.clone();
        let rect = |cv: &mut Canvas, x0: f32, y0: f32, x1: f32, y1: f32, c: Rgba, a: f32| {
            quad(
                cv,
                &v,
                &white,
                (x0, y0, x1, y1),
                (0.0, 1.0),
                false,
                tint(c),
                a * c.3 as f32 / 255.0,
                false,
            )
        };
        // the Player's layer under the playfield: the countdown, the combo-burst sprite
        self.draw_countdown(&mut cv, sp, t);
        let bursts = self.combo_bursts();
        self.mania_burst_sprites(&mut cv, m, &lay, &bursts, t, ratio);
        let stage_from = cv.cmds.len();
        // -- below: stage borders, the health bar
        for st in &lay.stages {
            if let Some(l) = &s.left {
                let (dw, _) = disp(l);
                quad(
                    &mut cv,
                    &v,
                    &l.img,
                    (st.left + 0.05 - dw / 1.6, 0.0, st.left + 0.05, 480.0),
                    (0.0, 1.0),
                    false,
                    [1.0; 3],
                    alpha,
                    false,
                )
            }
            if let Some(r) = &s.right {
                let (dw, _) = disp(r);
                quad(
                    &mut cv,
                    &v,
                    &r.img,
                    (
                        st.left + st.width + 0.05,
                        0.0,
                        st.left + st.width + 0.05 + dw / 1.6,
                        480.0,
                    ),
                    (0.0, 1.0),
                    false,
                    [1.0; 3],
                    alpha,
                    false,
                )
            }
        }
        if let Some(st) = lay.stages.last().filter(|_| !self.ruleset_hud_off) {
            self.mania_hp_bar(&mut cv, s, st, t, ratio, alpha * self.layers.2)
        }
        // -- the stage: column backgrounds, column lines, the judgement line, stage lights (and keys if under the notes)
        for st in &lay.stages {
            for c in st.first..st.first + st.count {
                let (cl, cw) = lay.columns[c];
                let line_h = 480.0 - (480.0 - hp).abs();
                let line = |cv: &mut Canvas, x: f32, lw: f32| {
                    if lw > 0.0 {
                        rect(
                            cv,
                            x,
                            hp - line_h,
                            x + 0.74 * lw * 0.625,
                            hp,
                            cfg.colour("ColumnLine"),
                            alpha,
                        )
                    }
                };
                rect(
                    &mut cv,
                    cl,
                    0.0,
                    cl + cw,
                    480.0,
                    cfg.colour(&(c + 1).to_string()),
                    alpha,
                );
                line(&mut cv, cl, cfg.column_line_width[c]);
                if (cfg.column_line_width[c + 1] > 0.0 && cfg.version >= 2.4) || c == cfg.keys - 1 {
                    line(
                        &mut cv,
                        cl + cw - if c == cfg.keys - 1 { 0.1 } else { 0.0 },
                        cfg.column_line_width[c + 1],
                    )
                }
            }
            if let Some(hint) = &s.hint {
                let (_, dh) = disp(hint);
                let hh = dh * 0.9 * 1.6026 / 1.6;
                quad(
                    &mut cv,
                    &v,
                    &hint.img,
                    (
                        st.left,
                        hp - hh / 2.0,
                        st.left + st.width * 1.6026 / 1.6,
                        hp + hh / 2.0,
                    ),
                    (0.0, 1.0),
                    cfg.upside_down,
                    [1.0; 3],
                    0.9 * alpha,
                    false,
                );
            }
            if cfg.judgement_line {
                rect(
                    &mut cv,
                    st.left,
                    hp,
                    st.left + st.width * 1.6026 / 1.6,
                    hp + 0.7 * 1.6026 * 0.625,
                    cfg.colour("JudgementLine"),
                    0.9 * alpha,
                )
            }
            for c in st.first..st.first + st.count {
                let (cl, cw) = lay.columns[c];
                // stage light: on at a press (frames from it), on release fading and shrinking to its base over 400 ms × 100 / BPM
                if let (Some(p), Some(img)) = (keys[c].0, s.light.first()) {
                    let (a, sy) = match keys[c].1 {
                        None => (1.0, 1.0),
                        Some(r) => {
                            let bl = osm_beatmap::slider::beat_length_at(&m.reds, r as f64, false);
                            let len = if bl > 0.0 {
                                (400.0 * (100.0 / (60000.0 / bl))) as i32
                            } else {
                                0
                            };
                            (
                                lerp(1.0, 0.0, tf, r as f64, (r + len) as f64),
                                lerp(1.0, 0.0, tf, r as f64, (r + len) as f64),
                            )
                        }
                    };
                    let f = frame(
                        &s.light,
                        tf - p as f64,
                        1000.0 / cfg.light_fps as f64,
                        false,
                    )
                    .unwrap_or(img);
                    let (_, dh) = disp(f);
                    let lp = cfg.light_position as f32;
                    quad(
                        &mut cv,
                        &v,
                        &f.img,
                        (cl, lp - dh / 1.6 * sy, cl + cw, lp),
                        (0.0, 1.0),
                        cfg.upside_down,
                        tint(cfg.colour(&format!("Light{}", c + 1))),
                        a * alpha,
                        false,
                    );
                }
            }
            if cfg.keys_under_notes {
                self.mania_keys(&mut cv, &v, m, &lay, st, &keys, t, alpha)
            }
        }
        // -- notes: barlines, warning arrows, then bodies, tails and heads of every note (each layer under the next)
        for st in &lay.stages {
            let clip = v.clip(st.left, 0.0, st.left + st.width, 480.0);
            cv.cmds.push(Cmd::Clip(Some(clip)));
            if !m.no_barlines {
                for (k, o) in m.bar_keys().iter() {
                    let Some(y) = key_y_as(*o, k, t).filter(|y| (-2.0..=482.0).contains(y)) else {
                        continue;
                    };
                    let hh = cfg.barline_height * 0.625;
                    rect(
                        &mut cv,
                        st.left,
                        y - hh / 2.0,
                        st.left + st.width,
                        y + hh / 2.0,
                        cfg.colour("Barline"),
                        alpha,
                    );
                }
            }
            if let Some(a) = &s.warning {
                let (dw, dh) = disp(a);
                let k = if cfg.version >= 2.4 {
                    lay.min_ratio(cfg)
                } else {
                    1.0
                };
                for &at in &m.arrows {
                    let hgt = dh / 1.6 * k;
                    let Some(y) = key_y(&m.keys(at, -(hgt as f64), 0.0, 0.0), t) else {
                        continue;
                    };
                    let cx = st.left + st.width / 2.0;
                    quad(
                        &mut cv,
                        &v,
                        &a.img,
                        (cx - dw / 1.6 * k / 2.0, y, cx + dw / 1.6 * k / 2.0, y + hgt),
                        (0.0, 1.0),
                        cfg.upside_down,
                        [1.0; 3],
                        alpha,
                        false,
                    );
                }
            }
            for layer in 0..3 {
                self.mania_notes(&mut cv, &v, m, &play, &lay, st, layer, t, alpha, fail)
            }
            cv.cmds.push(Cmd::Clip(None));
        }
        // -- above: hidden masks, keys, labels, stage bottom, lighting, the judgement
        for st in &lay.stages {
            self.mania_hidden(&mut cv, &v, m, &play, st, t, alpha);
            if !cfg.keys_under_notes {
                self.mania_keys(&mut cv, &v, m, &lay, st, &keys, t, alpha)
            }
            self.mania_labels(&mut cv, &v, m, &lay, st, alpha);
            if let Some(b) = frame(&s.bottom, tf, 1000.0 / 60.0, false) {
                let (dw, dh) = disp(b);
                let cx = st.left + st.width / 2.0;
                quad(
                    &mut cv,
                    &v,
                    &b.img,
                    (cx - dw / 2.0, 480.0 - dh, cx + dw / 2.0, 480.0),
                    (0.0, 1.0),
                    false,
                    [1.0; 3],
                    alpha,
                    false,
                );
            }
            self.mania_lighting(&mut cv, &v, m, &play, &lay, st, t, alpha);
            self.mania_judgement(&mut cv, &v, m, &play, &lay, st, t, alpha);
        }
        let stage_end = cv.cmds.len();
        // failing: the stage fades 0.007 per 60 Hz tick (stable's hit-object layer alpha, which mania's ruleset gives the stage)
        if fail > 0.0 {
            crate::draw::fade_from_range(
                &mut cv,
                stage_from,
                stage_end,
                (1.0 - 0.007 * fail).max(0.0),
            )
        }
        cv.overlay = cv.cmds.len();
        // the ruleset's additive layer (drawn after the playfield): kiai fountains and the combo-burst stars
        self.draw_kiai_fountains(&mut cv, sp, t, ratio);
        self.mania_burst_stars(&mut cv, &lay, sp, &bursts, t, ratio);
        // Flashlight: a fixed overlay (no combo sizing in mania), CentreLeft at (0, 220) of the playfield, scale 1.4
        if let Some(f) = m
            .sprites
            .flashlight
            .as_ref()
            .filter(|_| self.mods & 0x400 != 0)
        {
            let k = 1.4 * ratio;
            let (fw, fh) = (f.img.w as f32 * k, f.img.h as f32 * k);
            cv.cmds.push(Cmd::Sprite {
                img: f.img.clone(),
                cx: fw / 2.0,
                cy: 220.0 * ratio,
                w: fw,
                h: fh,
                ang: 0.0,
                uv: [0.0, 0.0, 1.0, 1.0],
                tint: [1.0; 3],
                alpha: if self.mod_half & 0x400 != 0 { 0.4 } else { 1.0 },
                additive: false,
            });
        }
        if !self.ruleset_hud_off {
            self.mania_combo(&mut cv, m, &play, &lay, sp, t, ratio)
        }
        cv.hud = Some(cv.cmds.len());
        self.draw_hud(
            &mut cv,
            sp,
            t,
            w,
            h,
            &crate::skinned::shown_errors(&play.errors, t)
                .iter()
                .map(|&(a, b)| (a, b as f32))
                .collect::<Vec<_>>(),
            (play.windows.w300, play.windows.w100, play.windows.w50),
        );
        cv
    }

    #[allow(clippy::too_many_arguments)]
    fn mania_keys(
        &self,
        cv: &mut Canvas,
        v: &View,
        m: &ManiaScene,
        lay: &Layout,
        st: &StageGeom,
        keys: &[(Option<i32>, Option<i32>)],
        t: i32,
        alpha: f32,
    ) {
        for c in st.first..st.first + st.count {
            let (cl, cw) = lay.columns[c];
            // down from the press until 80 ms after the release
            let down = keys[c].0.is_some() && keys[c].1.is_none_or(|r| t < r + 80);
            let flip = m.cfg.flip("Key", c, "", true);
            for (spr, show) in [
                (&m.sprites.key_up[c], !down),
                (&m.sprites.key_down[c], down),
            ] {
                let Some(k) = spr.as_ref().filter(|_| show) else {
                    continue;
                };
                let (_, dh) = disp(k);
                quad(
                    cv,
                    v,
                    &k.img,
                    (cl, 480.0 - dh / 1.6, cl + cw, 480.0),
                    (0.0, 1.0),
                    flip,
                    [1.0; 3],
                    alpha,
                    false,
                );
            }
        }
    }

    /// Key names over the keys (bold, KeyWarning colour), fading out over [500, 3500] ms after the stage is made.
    fn mania_labels(
        &self,
        cv: &mut Canvas,
        v: &View,
        m: &ManiaScene,
        lay: &Layout,
        st: &StageGeom,
        alpha: f32,
    ) {
        let (Some(font), Some(from), Some((_, now))) =
            (&m.sprites.label_font, m.labels_from, &self.clock)
        else {
            return;
        };
        let a = (1.0 - ((now - from - 500.0) / 3000.0).clamp(0.0, 1.0)) as f32 * alpha;
        if a <= 0.0 {
            return;
        }
        let col = m.cfg.colour("KeyWarning");
        for c in st.first..st.first + st.count {
            let Some(name) = m.key_names.get(c).filter(|n| !n.is_empty()) else {
                continue;
            };
            let (cl, cw) = lay.columns[c];
            let px = cw / 2.0 * cv.h as f32 / 576.0;
            let img = m
                .sprites
                .labels
                .lock()
                .unwrap()
                .entry((c, px.to_bits()))
                .or_insert_with(|| crate::select::text_image(font, name, px).map(Arc::new))
                .clone();
            let Some(img) = img else { continue };
            let kh = m.sprites.key_up[c]
                .as_ref()
                .map_or(0.0, |k| disp(k).1 / 1.6);
            let (cx, cy) = (
                (cl + cw / 2.0) * v.ratio,
                if v.ud { kh / 2.0 } else { 480.0 - kh / 2.0 } * v.ratio,
            );
            let (iw, ih) = (img.w as f32, img.h as f32);
            cv.cmds.push(Cmd::Sprite {
                img,
                cx: (cx - iw / 2.0).round() + iw / 2.0,
                cy: (cy - ih / 2.0).round() + ih / 2.0,
                w: iw,
                h: ih,
                ang: 0.0,
                uv: [0.0, 0.0, 1.0, 1.0],
                tint: tint(col),
                alpha: a,
                additive: false,
            });
        }
    }

    /// One layer of the notes (0 hold bodies, 1 hold tails, 2 heads), scrolling at the play's speed.
    #[allow(clippy::too_many_arguments)]
    fn mania_notes(
        &self,
        cv: &mut Canvas,
        v: &View,
        m: &ManiaScene,
        play: &ManiaPlay,
        lay: &Layout,
        st: &StageGeom,
        layer: u8,
        t: i32,
        alpha: f32,
        fail: f32,
    ) {
        // the fail animation turns every note's sprites about their origin (bottom centre): a random ±0.02 the first tick, then 0.01 more per tick
        let turn = |cv: &mut Canvas, from: usize, i: usize, px: f32, py: f32| {
            if fail > 0.0 {
                let r0 = self.draws.get(
                    crate::skinned::Fx::FailSpin,
                    (i as u64) << 2 | layer as u64,
                    |r| vec![r.next_single(-0.02, 0.02)],
                )[0];
                let a = r0 * fail.min(1.0) + r0.signum() * 0.01 * (fail - 1.0).max(0.0);
                let (sn, cs) = a.sin_cos();
                let (px, py) = (px * v.ratio, if v.ud { 480.0 - py } else { py } * v.ratio);
                for c in &mut cv.cmds[from..] {
                    if let Cmd::Sprite { cx, cy, ang, .. } = c {
                        let (dx, dy) = (*cx - px, *cy - py);
                        (*cx, *cy) = (px + dx * cs - dy * sn, py + dx * sn + dy * cs);
                        *ang += a
                    }
                }
            }
        };
        let cfg = &m.cfg;
        let tf = t as f64;
        let hp = cfg.hit_position as f64;
        let min_w = cfg.column_width.iter().copied().fold(f32::MAX, f32::min) * lay.width_scale;
        let note_w = if cfg.width_for_note_height_scale > 0.0 {
            cfg.width_for_note_height_scale
        } else {
            min_w
        };
        let w50 = play.windows.w50;
        let nd = m.note_dist.get_or_init(|| {
            play.notes
                .iter()
                .map(|n| (m.unit_dist(n.start as f64), m.unit_dist(n.end as f64)))
                .collect()
        });
        let (d_now, rs) = (m.unit_dist(tf), m.relative_speed);
        let height = |v: &[Sp]| {
            v.first().map_or(0.0, |f| {
                let (dw, dh) = disp(f);
                dh / dw * note_w
            })
        };
        let heights: Vec<(f32, f32, f32)> = (0..cfg.keys)
            .map(|c| {
                (
                    height(&m.sprites.note[c]),
                    height(&m.sprites.head[c]),
                    height(&m.sprites.tail[c]),
                )
            })
            .collect();
        let kc = m.key_cache(&play.notes, &heights);
        if m.speed.first().is_none_or(|s| tf < s.0) {
            return;
        }
        let last_key = |k: &Keys| k.iter().map(|k| k.1).max().unwrap_or(i32::MIN);
        let gone = |i: usize| {
            let (n, vis, nk) = (&play.notes[i], &play.vis[i], &kc.notes[i]);
            if vis.finished.is_some_and(|f| t >= f) {
                return true;
            }
            // (a held head's keyframes, as drawn below)
            let head = if n.kind != NoteKind::Normal && vis.freeze.is_some() {
                last_key(&nk.head_back).max(vis.unfreeze.map_or(n.end + w50, |u| {
                    last_key(&m.keys_forward(
                        u as f64,
                        m.offset_index(u as f64),
                        heights[n.column].1 as f64,
                        0.0,
                        0.0,
                    ))
                }))
            } else {
                last_key(&nk.head)
            };
            t > head.max(last_key(&nk.body)).max(last_key(&nk.tail))
        };
        let skip = {
            let mut c = m.live_from.lock().unwrap();
            let id = (Arc::as_ptr(&play.vis) as usize, Arc::as_ptr(&kc) as usize);
            let mut l = if (c.0, c.1) == id && c.2 <= t { c.3 } else { 0 };
            while l < play.notes.len() && gone(l) {
                l += 1
            }
            *c = (id.0, id.1, t, l);
            l
        };
        for (i, n) in play.notes.iter().enumerate().skip(skip) {
            // more than a screen above the top: not yet (nor any note after it: they're in start order)
            let (ds, de) = nd[i];
            if hp - (ds - d_now) * rs < -500.0 {
                break;
            }
            if !(st.first..st.first + st.count).contains(&n.column) {
                continue;
            }
            let vis = &play.vis[i];
            if vis.finished.is_some_and(|f| t >= f) {
                continue;
            }
            let (cl, cw) = lay.columns[n.column];
            let start = n.start as f64;
            // grey while missing (60 ms colour fades)
            let mut g = 1.0f32;
            for &(at, on) in &vis.grey {
                if t >= at {
                    let k = lerp(0.0, 1.0, tf, at as f64, at as f64 + 60.0);
                    g = if on {
                        g + (128.0 / 255.0 - g) * k
                    } else {
                        g + (1.0 - g) * k
                    }
                }
            }
            let tintc = [g; 3];
            let frames_of = |v: &[Sp]| -> Option<(Sp, f32)> {
                let f = v.first()?;
                let (dw, dh) = disp(f);
                Some((f.clone(), dh / dw * note_w))
            };
            let head_frames = if n.kind == NoteKind::Normal {
                &m.sprites.note[n.column]
            } else {
                &m.sprites.head[n.column]
            };
            let Some((_, head_h)) = frames_of(head_frames) else {
                continue;
            };
            let head_h = head_h as f64;
            // head: held, its way out is replaced by a stop at the hit position (shown until end + the 50 window); let go, it scrolls
            // out from the hit position from then
            let nk = &kc.notes[i];
            let y_at = |k: &Keys| key_y_as(nk.in_order, k, t);
            let head_y = if n.kind != NoteKind::Normal && vis.freeze.is_some() {
                let mut k = nk.head_back.clone();
                match vis.unfreeze {
                    Some(u) => k.extend(m.keys_forward(
                        u as f64,
                        m.offset_index(u as f64),
                        head_h,
                        0.0,
                        0.0,
                    )),
                    None => k.push((n.end + w50, n.end + w50, hp as f32, hp as f32)),
                }
                k.sort_by_key(|k| (k.0, k.1));
                key_y(&k, t)
            } else {
                y_at(&nk.head)
            };
            let head_y = head_y.map(|y| y as f64);
            let cx = cl + cw / 2.0;
            if layer == 2 {
                let Some(head_y) = head_y.filter(|&y| y >= 0.0 && y - head_h <= 482.0) else {
                    continue;
                };
                // multi-frame heads animate at 60 fps from when they come in at the top
                let came = m.unit_time(ds - hp / rs).max(m.speed[0].0);
                let fr = frame(head_frames, tf - came, 1000.0 / 60.0, false).unwrap();
                let flip = if n.kind == NoteKind::Normal {
                    cfg.note_flip(n.column, "", true)
                } else {
                    cfg.note_flip(n.column, "H", cfg.note_flip(n.column, "", true))
                };
                // a head standing still (held) creeps down 1 % per fail tick: stable scales positions without a running transform
                let head_y = if fail > 0.0
                    && n.kind != NoteKind::Normal
                    && vis.freeze.is_some()
                    && vis.unfreeze.is_none()
                    && tf >= start
                {
                    head_y * 1.01f64.powf(fail as f64)
                } else {
                    head_y
                };
                let from = cv.cmds.len();
                quad(
                    cv,
                    v,
                    &fr.img,
                    (
                        cx - cw / 2.0,
                        (head_y - head_h) as f32,
                        cx + cw / 2.0,
                        head_y as f32,
                    ),
                    (0.0, 1.0),
                    flip,
                    tintc,
                    alpha,
                    false,
                );
                turn(cv, from, i, cx, head_y as f32);
                continue;
            }
            if n.kind == NoteKind::Normal {
                continue;
            }
            let len = (de - ds) * rs;
            // the body and tail clip below the head's centre while it is held (and follow it down once it is let go)
            let clip_bottom = vis.freeze.map(|_| head_y.unwrap_or(hp) - head_h / 2.0);
            let set_clip = |cv: &mut Canvas| {
                if let Some(b) = clip_bottom {
                    let [x0, _, x1, _] = v.clip(st.left, 0.0, st.left + st.width, 480.0);
                    let r = v.clip(
                        st.left,
                        0.0,
                        st.left + st.width,
                        (b as f32).clamp(0.0, 480.0),
                    );
                    cv.cmds.push(Cmd::Clip(Some([x0, r[1], x1, r[3]])));
                }
            };
            let reset_clip = |cv: &mut Canvas| {
                if clip_bottom.is_some() {
                    cv.cmds.push(Cmd::Clip(Some(v.clip(
                        st.left,
                        0.0,
                        st.left + st.width,
                        480.0,
                    ))))
                }
            };
            if layer == 0 {
                let Some(body) = m.sprites.body[n.column].first() else {
                    continue;
                };
                let Some(bottom) = y_at(&nk.body).map(|y| y as f64) else {
                    continue;
                };
                let top = bottom - len;
                if top > 482.0 || bottom < 0.0 {
                    continue;
                }
                // animated while held (frames advance only then)
                let run: f64 = vis
                    .anim
                    .iter()
                    .map(|&(a, b)| (tf.min(b as f64) - a as f64).max(0.0))
                    .chain(
                        play.open_anims
                            .iter()
                            .filter(|o| o.0 == i)
                            .map(|o| (tf - o.1 as f64).max(0.0)),
                    )
                    .sum();
                let fr = frame(&m.sprites.body[n.column], run, 30.0, false).unwrap_or(body);
                let (_, dh) = disp(fr);
                let flip = cfg.note_flip(n.column, "L", true);
                set_clip(cv);
                let from = cv.cmds.len();
                let (y0, y1) = (top as f32, bottom as f32);
                match cfg.body_style(n.column) {
                    0 => quad(
                        cv,
                        v,
                        &fr.img,
                        (cl, y0, cl + cw, y1),
                        (0.0, 1.0),
                        flip,
                        tintc,
                        alpha,
                        false,
                    ),
                    style => {
                        // the texture repeats down the body from texture row `top_row` (display px)
                        let tex_h = dh;
                        let drawn = len as f32 * 1.6;
                        let top_row = match style {
                            2 => tex_h - drawn,
                            4 => (tex_h - drawn) / 2.0,
                            _ => 0.0,
                        }
                        .trunc();
                        // only what can reach the screen (an Aspire map's body can be millions of px long, past f32 steps); failing
                        // needs room for its turn
                        let room = if fail > 0.0 { 2000.0 } else { 2.0 };
                        let (y, y1, row) =
                            body_rows(top, bottom, top_row as f64, tex_h as f64, room);
                        let (mut y, mut row) = (y, row);
                        while y < y1 - 1e-3 {
                            let r0 = row.rem_euclid(tex_h);
                            let take = (tex_h - r0).min((y1 - y) * 1.6);
                            quad(
                                cv,
                                v,
                                &fr.img,
                                (cl, y, cl + cw, y + take / 1.6),
                                (r0 / tex_h, (r0 + take) / tex_h),
                                flip,
                                tintc,
                                alpha,
                                false,
                            );
                            y += take / 1.6;
                            row += take;
                        }
                    }
                }
                turn(cv, from, i, cl + cw / 2.0, y1);
                reset_clip(cv);
            } else {
                let Some((tail, tail_h)) = frames_of(&m.sprites.tail[n.column]) else {
                    continue;
                };
                let Some(ty) = y_at(&nk.tail).map(|y| y as f64) else {
                    continue;
                };
                if ty - (tail_h as f64) > 482.0 || ty < 0.0 {
                    continue;
                }
                set_clip(cv);
                let from = cv.cmds.len();
                quad(
                    cv,
                    v,
                    &tail.img,
                    (cl, (ty - tail_h as f64) as f32, cl + cw, ty as f32),
                    (0.0, 1.0),
                    !cfg.note_flip(n.column, "T", true),
                    tintc,
                    alpha,
                    false,
                );
                turn(cv, from, i, cl + cw / 2.0, ty as f32);
                reset_clip(cv);
            }
        }
    }

    /// Hit lighting (a burst per good result, frames over 170 ms, fading in 80 ms and out by 200) and the hold lighting (on while a hold is held).
    #[allow(clippy::too_many_arguments)]
    fn mania_lighting(
        &self,
        cv: &mut Canvas,
        v: &View,
        m: &ManiaScene,
        play: &ManiaPlay,
        lay: &Layout,
        st: &StageGeom,
        t: i32,
        alpha: f32,
    ) {
        let (cfg, s) = (&m.cfg, &m.sprites);
        let tf = t as f64;
        let hp = cfg.hit_position as f32;
        let ws = lay.width_scale;
        for c in st.first..st.first + st.count {
            let (cl, cw) = lay.columns[c];
            let cx = cl + cw / 2.0;
            let spans = || {
                play.long_lights[c]
                    .iter()
                    .copied()
                    .chain(play.open_lights[c].map(|s| (s, i32::MAX)))
            };
            if let Some((on, off)) = spans().rev().find(|sp| sp.0 <= t) {
                // fade in 80 ms (from wherever the last fade-out was), out 120 ms
                let prev_a = spans()
                    .rev()
                    .find(|sp| sp.1 <= on)
                    .map_or(0.0, |p| 1.0 - ((on - p.1) as f32 / 120.0).clamp(0.0, 1.0));
                let a = if t < off {
                    prev_a + (1.0 - prev_a) * ((t - on) as f32 / 80.0).clamp(0.0, 1.0)
                } else {
                    (prev_a + (1.0 - prev_a) * ((off - on) as f32 / 80.0).clamp(0.0, 1.0))
                        * (1.0 - ((t - off) as f32 / 120.0).clamp(0.0, 1.0))
                };
                if let Some(f) = frame(
                    &s.lighting_l,
                    tf - on as f64,
                    (170.0 / s.lighting_l.len().max(1) as f64).max(1000.0 / 60.0),
                    false,
                ) {
                    let k = cfg.lighting_scale(c, &cfg.lighting_l_width) * ws;
                    let (dw, dh) = disp(f);
                    let (hw, hh) = (dw / 1.6 * k / 2.0, dh / 1.6 * k / 2.0);
                    quad(
                        cv,
                        v,
                        &f.img,
                        (cx - hw, hp - hh, cx + hw, hp + hh),
                        (0.0, 1.0),
                        false,
                        [1.0; 3],
                        a * alpha,
                        true,
                    );
                }
            }
        }
        let ev = &self.judged.events;
        let recent = &ev[ev.partition_point(|e| e.t <= t - 200)..ev.partition_point(|e| e.t <= t)];
        for e in recent.iter().filter(|e| {
            e.code > 0 && e.code != mj::TICK && matches!(e.part, Part::Circle | Part::Head)
        }) {
            let Some(n) = play
                .notes
                .get(e.obj)
                .filter(|n| (st.first..st.first + st.count).contains(&n.column))
            else {
                continue;
            };
            let (cl, cw) = lay.columns[n.column];
            let a = if t - e.t < 80 {
                (t - e.t) as f32 / 80.0
            } else {
                1.0 - (t - e.t - 80) as f32 / 120.0
            };
            if let Some(f) = frame(
                &s.lighting_n,
                tf - e.t as f64,
                (170.0 / s.lighting_n.len().max(1) as f64).max(1000.0 / 60.0),
                true,
            ) {
                let k = cfg.lighting_scale(n.column, &cfg.lighting_n_width) * ws;
                let (dw, dh) = disp(f);
                let (hw, hh) = (dw / 1.6 * k / 2.0, dh / 1.6 * k / 2.0);
                let cx = cl + cw / 2.0;
                quad(
                    cv,
                    v,
                    &f.img,
                    (cx - hw, hp - hh, cx + hw, hp + hh),
                    (0.0, 1.0),
                    false,
                    [1.0; 3],
                    a * alpha,
                    true,
                );
            }
        }
    }

    /// The judgement sprite at `ScorePosition`: retriggered by every result (a hold break shows nothing); with SeparateScore (the default)
    /// each stage shows only its own notes' results.
    #[allow(clippy::too_many_arguments)]
    fn mania_judgement(
        &self,
        cv: &mut Canvas,
        v: &View,
        m: &ManiaScene,
        play: &ManiaPlay,
        lay: &Layout,
        st: &StageGeom,
        t: i32,
        alpha: f32,
    ) {
        let mine = |e: &Event| {
            e.code != 0
                && e.code != mj::HOLD_BREAK
                && e.code != mj::TICK
                && matches!(e.part, Part::Circle | Part::Head)
                && (!m.cfg.separate_score
                    || play
                        .notes
                        .get(e.obj)
                        .is_some_and(|n| (st.first..st.first + st.count).contains(&n.column)))
        };
        let ev = &self.judged.events[..self.judged.events.partition_point(|e| e.t <= t)];
        let trig: Vec<&Event> = ev.iter().rev().filter(|e| mine(e)).take(8).collect();
        let Some(last) = trig.first() else { return };
        // alpha at each trigger: from the previous one's animation
        let mut a0 = 0.0f32;
        for w in trig.iter().rev().collect::<Vec<_>>().windows(2) {
            let (p, q) = (w[0], w[1]);
            a0 = judgement_frame((q.t - p.t) as f64, p.code == mj::MISS, a0, 0.0).0;
        }
        let miss = last.code == mj::MISS;
        let rot = if miss {
            self.draws.get(
                crate::skinned::Fx::Miss,
                (last.t as u32 as u64) << 32 | last.obj as u64,
                |r| vec![r.next_single(-0.1, 0.1)],
            )[0]
        } else {
            0.0
        };
        let dt = (t - last.t) as f64;
        let (a, sc, r) = judgement_frame(dt, miss, a0, rot);
        let idx = match last.code {
            mj::H320 => 5,
            mj::H300 => 4,
            mj::H200 => 3,
            mj::H100 => 2,
            mj::H50 => 1,
            _ => 0,
        };
        let Some(f) = frame(&m.sprites.hits[idx], dt, 50.0, false) else {
            return;
        };
        let k = if m.cfg.version >= 2.4 {
            lay.min_ratio(&m.cfg)
        } else {
            1.0
        };
        let (dw, dh) = disp(f);
        let sy = m.cfg.score_position as f32;
        let (cx, cy) = (
            (st.left + st.width / 2.0) * v.ratio,
            if v.ud { 480.0 - sy } else { sy } * v.ratio,
        );
        cv.cmds.push(Cmd::Sprite {
            img: f.img.clone(),
            cx,
            cy,
            w: dw / 1.6 * sc * k * v.ratio,
            h: dh / 1.6 * sc * k * v.ratio,
            ang: r,
            uv: [0.0, 0.0, 1.0, 1.0],
            tint: [1.0; 3],
            alpha: a * alpha,
            additive: false,
        });
    }

    /// Hidden / Fade In: a black mask over the near (Hidden) / far (Fade In) part of the stage and a gradient at its edge, both fading in
    /// while playing (out in breaks); the mask grows from 160 with the combo (up to 400).
    #[allow(clippy::too_many_arguments)]
    fn mania_hidden(
        &self,
        cv: &mut Canvas,
        v: &View,
        m: &ManiaScene,
        play: &ManiaPlay,
        st: &StageGeom,
        t: i32,
        alpha: f32,
    ) {
        if self.mods & (8 | mania::mods::FADE_IN) == 0 {
            return;
        }
        let Some(fade) = &m.sprites.hidden else {
            return;
        };
        let hidden = self.mods & 8 != 0;
        let (a, size) = self.hidden_state(play, t);
        let hp = m.cfg.hit_position as f32;
        let h = size / 1.6;
        let (x0, x1) = (st.left, st.left + st.width);
        let white = &m.sprites.white;
        let (_, fh) = disp(fade);
        let fade_h = fh * 0.72 / 1.6;
        if hidden {
            quad(
                cv,
                v,
                white,
                (x0, hp - h, x1, hp),
                (0.0, 1.0),
                false,
                [0.0; 3],
                a * alpha,
                false,
            );
            quad(
                cv,
                v,
                &fade.img,
                (x0, hp - h - fade_h, x1, hp - h),
                (0.0, 1.0),
                m.cfg.upside_down,
                [1.0; 3],
                a * alpha,
                false,
            );
        } else {
            quad(
                cv,
                v,
                white,
                (x0, 0.0, x1, h),
                (0.0, 1.0),
                false,
                [0.0; 3],
                a * alpha,
                false,
            );
            quad(
                cv,
                v,
                &fade.img,
                (x0, h, x1, h + fade_h),
                (0.0, 1.0),
                !m.cfg.upside_down,
                [1.0; 3],
                a * alpha,
                false,
            );
        }
    }

    /// The Hidden / Fade In mask's (alpha, size) at `t`: 60 Hz steps from the start of the play — alpha +0.0267 per frame while playing,
    /// −0.0167 in breaks; size down 2 per frame to 160 + combo / 2 (max 400), jumping up to it at once.
    fn hidden_state(&self, play: &ManiaPlay, t: i32) -> (f32, f32) {
        // break mode: in a break, before the first note's approach, after the last note's 50 window
        let first = play.notes.iter().map(|n| n.start).min().unwrap_or(0) - play.preempt;
        let last = play.notes.iter().map(|n| n.end).max().unwrap_or(0) + play.windows.w50;
        let ev = &self.judged.events;
        let start = -(self.lead_in.max(0));
        let step = 1000.0 / 60.0 * osm_beatmap::score::to_rate(1.0, self.mods);
        // go on from the cached step when it is for this run and the events up to it are the ones it saw (it stays 1 s behind: results
        // for the last moments may still come in)
        let cache = self.mania.as_ref().map(|m| &m.hidden_cache);
        let saved = cache.and_then(|c| *c.lock().unwrap()).filter(|r| {
            r.key == (start, step.to_bits())
                && r.f <= t as f64
                && ev.partition_point(|e| e.t <= r.f as i32) == r.k
        });
        let HiddenResume {
            mut f,
            mut k,
            mut a,
            mut size,
            ..
        } = saved.unwrap_or(HiddenResume {
            key: (start, step.to_bits()),
            f: start as f64,
            k: 0,
            a: 0.0,
            size: 160.0,
        });
        let mut resume = None;
        while f <= t as f64 {
            let ti = f as i32;
            while k < ev.len() && ev[k].t <= ti {
                k += 1
            }
            if ti <= t - 1000 {
                resume = Some(HiddenResume {
                    key: (start, step.to_bits()),
                    f,
                    k,
                    a,
                    size,
                })
            }
            let combo = k.checked_sub(1).map_or(0, |i| ev[i].combo);
            let in_break =
                self.breaks.iter().any(|b| (b.0..=b.1).contains(&ti)) || ti <= first || ti > last;
            if in_break {
                a = (a - 0.016667).max(0.0)
            } else {
                a = (a + 0.026667).min(1.0);
                let target = (160 + combo / 2).min(400) as f32;
                if size > target {
                    size -= 2.0
                }
                if size < target {
                    size = target
                }
            }
            f += step;
        }
        if let (Some(c), Some(r)) = (cache, resume) {
            *c.lock().unwrap() = Some(r)
        }
        (a, size)
    }

    /// The vertical health bar right of the last stage (`scorebar-bg` / `scorebar-colour` turned to point up, 0.7 scale).
    fn mania_hp_bar(
        &self,
        cv: &mut Canvas,
        s: &ManiaSprites,
        st: &StageGeom,
        t: i32,
        ratio: f32,
        alpha: f32,
    ) {
        let x = st.left + st.width;
        let up = |cv: &mut Canvas, sp: &Sp, x0: f32, y0: f32, frac: f32| {
            let (dw, dh) = disp(sp);
            let (len, thick) = (dw / 1.6 * 0.7 * frac, dh / 1.6 * 0.7);
            if len <= 0.0 {
                return;
            }
            // TopLeft origin turned −90° about the corner: the bar runs up from (x0, y0), its thickness to the right
            cv.cmds.push(Cmd::Sprite {
                img: sp.img.clone(),
                cx: (x0 + thick / 2.0) * ratio,
                cy: (y0 - len / 2.0) * ratio,
                w: len * ratio,
                h: thick * ratio,
                ang: -std::f32::consts::FRAC_PI_2,
                uv: [0.0, 0.0, frac, 1.0],
                tint: [1.0; 3],
                alpha,
                additive: false,
            });
        };
        if let Some(bg) = &s.bar_bg {
            up(cv, bg, x + 1.0, 480.0, 1.0)
        }
        if !s.bar_fill.is_empty() {
            let f = &s.bar_fill[((t.max(0) as f64 / (1000.0 / s.bar_fill.len() as f64)) as usize)
                % s.bar_fill.len()];
            let hp = self.judged.hp_display_at(t);
            let frac = ((f.img.w as f64 * hp / 200.0) as u32).min(f.img.w) as f32 / f.img.w as f32;
            let (bx, by) = if s.bar_new {
                (x + 6.6, 474.8)
            } else {
                (x + 8.0, 478.0)
            };
            up(cv, f, bx, by, frac);
        }
    }

    /// A burst's draws in `RulesetMania.ComboBurst` order: with style Both `NextDouble() > 0.5` (right), with ComboBurstRandom the sprite
    /// `Next(0, n)` (only when the sprites are on), then per stage min(16, combo / 16) star pairs: life `Next(300, 1000)`, y `Next(top, bottom)` ×2,
    /// left star scale `NextSingle(1, 3)` and rotation `NextSingle(-2, 2)` ×2, the right one's the same, then gravity `Next(-500, -100)`,
    /// `Next(-120, 0)`, `Next(100, 500)`, `Next(-120, 0)`. Packed as [right, pick, then 13 per pair].
    fn mania_burst_draws(&self, m: &ManiaScene, lay: &Layout, n: usize, combo: i32) -> Arc<[f32]> {
        self.draws
            .get(crate::skinned::Fx::ManiaBurst, n as u64, |r| {
                let right = match m.cfg.combo_burst {
                    0 => false,
                    1 => true,
                    _ => r.next_double() > 0.5,
                };
                let pick = if m.combo_burst && !m.sprites.bursts.is_empty() && m.burst_random {
                    r.next_range(0, m.sprites.bursts.len() as i32) as f32
                } else {
                    -1.0
                };
                let mut v = vec![right as u8 as f32, pick];
                for _ in &lay.stages {
                    for _ in 0..(combo / 16).min(16) {
                        let life = r.next_range(300, 1000) as f32;
                        let (y0, y1) = (r.next_range(0, 480) as f32, r.next_range(0, 480) as f32);
                        let (s0, a0, b0) = (
                            r.next_single(1.0, 3.0),
                            r.next_single(-2.0, 2.0),
                            r.next_single(-2.0, 2.0),
                        );
                        let (s1, a1, b1) = (
                            r.next_single(1.0, 3.0),
                            r.next_single(-2.0, 2.0),
                            r.next_single(-2.0, 2.0),
                        );
                        let g = [
                            r.next_range(-500, -100),
                            r.next_range(-120, 0),
                            r.next_range(100, 500),
                            r.next_range(-120, 0),
                        ]
                        .map(|x| x as f32);
                        v.extend([life, y0, y1, s0, a0, b0, s1, a1, b1, g[0], g[1], g[2], g[3]]);
                    }
                }
                v
            })
    }

    /// The `comboburst-mania` sprite (ComboBurst option): from the stage's far side to its near one along its bottom over 1400 ms (OutCirc),
    /// fading in over 250 ms and out over [400, 1400] (ease in); Right style: the last stage's left edge to its right, mirrored.
    fn mania_burst_sprites(
        &self,
        cv: &mut Canvas,
        m: &ManiaScene,
        lay: &Layout,
        bursts: &[(i32, i32)],
        t: i32,
        ratio: f32,
    ) {
        if !m.combo_burst || m.sprites.bursts.is_empty() {
            return;
        }
        for (n, &(s, combo)) in bursts
            .iter()
            .enumerate()
            .filter(|(_, b)| (b.0..b.0 + 1400).contains(&t))
        {
            let d = self.mania_burst_draws(m, lay, n, combo);
            let right = d[0] > 0.5;
            let b = &m.sprites.bursts[if d[1] >= 0.0 {
                d[1] as usize
            } else {
                n % m.sprites.bursts.len()
            }];
            let Some(st) = (if right {
                lay.stages.last()
            } else {
                lay.stages.first()
            }) else {
                continue;
            };
            let dt = (t - s) as f32;
            let e = {
                let x = (dt / 1400.0).min(1.0) - 1.0;
                (1.0 - x * x).sqrt()
            };
            let x = if right {
                st.left + (st.width) * e
            } else {
                st.left + st.width - st.width * e
            };
            let a = if dt <= 250.0 {
                in_quad(dt / 250.0)
            } else if dt < 400.0 {
                1.0
            } else {
                1.0 - in_quad((dt - 400.0) / 1000.0)
            };
            let (bw, bh) = disp(b);
            let (bw, bh) = (bw / 1.6, bh / 1.6);
            // BottomLeft origin when going right (mirrored), BottomRight going left
            let x0 = if right { x } else { x - bw };
            cv.cmds.push(Cmd::Sprite {
                img: b.img.clone(),
                cx: (x0 + bw / 2.0) * ratio,
                cy: (480.0 - bh / 2.0) * ratio,
                w: bw * ratio,
                h: bh * ratio,
                ang: 0.0,
                uv: if right {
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

    /// The burst's `star2` pairs per stage: one from 10 inside its left edge flying left, one from its right flying right (480 px/s² down),
    /// scale 1 → its draw, fade 1 → 0, rotation between its draws, all ease out over its life.
    fn mania_burst_stars(
        &self,
        cv: &mut Canvas,
        lay: &Layout,
        sp: &Sprites,
        bursts: &[(i32, i32)],
        t: i32,
        ratio: f32,
    ) {
        let Some(m) = &self.mania else { return };
        let Some(star) = &sp.star2 else { return };
        for (n, &(s, combo)) in bursts
            .iter()
            .enumerate()
            .filter(|(_, b)| (b.0..b.0 + 1000).contains(&t))
        {
            let d = self.mania_burst_draws(m, lay, n, combo);
            let pairs = (combo / 16).min(16) as usize;
            for (si, st) in lay.stages.iter().enumerate() {
                for k in 0..pairs {
                    let p = &d[2 + (si * pairs + k) * 13..2 + (si * pairs + k + 1) * 13];
                    let dt = (t - s) as f32;
                    if dt >= p[0] {
                        continue;
                    }
                    let e = out_quad(dt / p[0]);
                    let a = self.completion_alpha(t, s, |t| {
                        let dt = (t - s) as f32;
                        if dt < p[0] {
                            1.0 - out_quad(dt / p[0])
                        } else {
                            0.0
                        }
                    });
                    let tau = dt / 1000.0;
                    for (x0, y0, sc, r0, r1, vx, vy) in [
                        (st.left + 10.0, p[1], p[3], p[4], p[5], p[9], p[10]),
                        (
                            st.left + st.width - 10.0,
                            p[2],
                            p[6],
                            p[7],
                            p[8],
                            p[11],
                            p[12],
                        ),
                    ] {
                        let (x, y) = (x0 + vx * tau, y0 + vy * tau + 240.0 * tau * tau);
                        crate::skinned::sprite(
                            cv,
                            star,
                            x * ratio,
                            y * ratio,
                            ratio,
                            0.625 * (1.0 + (sc - 1.0) * e),
                            r0 + (r1 - r0) * e,
                            (255, 255, 255),
                            a,
                            false,
                        );
                    }
                }
            }
        }
    }

    /// The combo number at the stage's `ComboPosition`: pops (y scale 1.4 → 1 over 300 ms) on each increase, takes the hold colour
    /// while a hold is held (300 ms fades), and bursts into a fading, growing break-coloured copy when it breaks.
    #[allow(clippy::too_many_arguments)]
    fn mania_combo(
        &self,
        cv: &mut Canvas,
        m: &ManiaScene,
        play: &ManiaPlay,
        lay: &Layout,
        sp: &Sprites,
        t: i32,
        ratio: f32,
    ) {
        let (combo, mut a, since) =
            crate::skinned::combo_display_runs(&self.judged.events, t, &self.ev.runs);
        let hb = self.hud_break(t);
        // breaks: 500 ms fades out and back in
        if let Some((h, s)) = hb {
            a *= if t < s {
                1.0 - ((t - h) as f32 / 500.0).clamp(0.0, 1.0)
            } else {
                ((t - s) as f32 / 500.0).clamp(0.0, 1.0)
            }
        }
        let a = a * self.layers.1;
        let k = if m.cfg.version >= 2.4 {
            lay.min_ratio(&m.cfg)
        } else {
            1.28
        };
        let col = |c: Rgba| [c.0, c.1, c.2].map(|v| v as f32 / 255.0);
        // hold colour: white -> Hold over 300 ms from a hold's start, back over 300 ms from its end
        let hold = col(m.cfg.colour("Hold"));
        let mix = |a: [f32; 3], b: [f32; 3], f: f32| [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * f);
        let f = play
            .sliding
            .iter()
            .copied()
            .chain(play.open_sliding.map(|s| (s, i32::MAX)))
            .rev()
            .find(|s| s.0 <= t)
            .map_or(0.0, |(s, e)| {
                if t < e {
                    ((t - s) as f32 / 300.0).clamp(0.0, 1.0)
                } else {
                    ((e - s) as f32 / 300.0).min(1.0)
                        * (1.0 - ((t - e) as f32 / 300.0).clamp(0.0, 1.0))
                }
            });
        let tint = mix([1.0; 3], hold, f);
        let ov = sp.ini.overlap("ComboOverlap") as f32;
        let gh = sp
            .combo_font
            .iter()
            .find(|(c, _)| *c == '0')
            .map_or(0.0, |(_, g)| g.img.h as f32 / g.scale as f32);
        for st in &lay.stages {
            let cy = if m.cfg.upside_down {
                480.0 - m.cfg.combo_position as f32
            } else {
                m.cfg.combo_position as f32
            };
            let cx = st.left + st.width / 2.0;
            let draw = |cv: &mut Canvas, txt: &str, sx: f32, sy: f32, tint: [f32; 3], a: f32| {
                let l = text_layout(&sp.combo_font, txt, true, ov);
                let (tw, th) = (l.1 * 0.625 * sx, gh * 0.625 * sy);
                for &(g, gx) in &l.0 {
                    let (gw, gh2) = (
                        g.img.w as f32 / g.scale as f32 * 0.625,
                        g.img.h as f32 / g.scale as f32 * 0.625,
                    );
                    let (x, y) = (
                        cx - tw / 2.0 + (gx * 0.625 + gw / 2.0) * sx,
                        cy - th / 2.0 + gh2 / 2.0 * sy,
                    );
                    cv.cmds.push(Cmd::Sprite {
                        img: g.img.clone(),
                        cx: x * ratio,
                        cy: y * ratio,
                        w: gw * sx * ratio,
                        h: gh2 * sy * ratio,
                        ang: 0.0,
                        uv: [0.0, 0.0, 1.0, 1.0],
                        tint,
                        alpha: a,
                        additive: false,
                    });
                }
            };
            if a > 0.0 && combo > 0 || a > 0.0 && since == i32::MIN {
                let dt = t.saturating_sub(since) as f32;
                let pop = if since != i32::MIN && dt < 300.0 {
                    1.4 - 0.4 * out_quad(dt / 300.0)
                } else {
                    1.0
                };
                if combo > 0 || since == i32::MIN {
                    draw(cv, &combo.to_string(), k, k * pop, tint, a)
                }
            }
            // the break: the old number grows 1 -> 4 and fades 0.8 -> 0 over 200 ms in the Break colour
            // (the last zero-combo run's start, through the cached runs: they alternate between zero and non-zero combos)
            let ev = &self.judged.events;
            let zero_run = ev
                .partition_point(|e| e.t <= t)
                .checked_sub(1)
                .and_then(|l| {
                    if ev[l].combo == 0 {
                        Some(self.ev.runs[l])
                    } else {
                        self.ev.runs[l].checked_sub(1).map(|p| self.ev.runs[p])
                    }
                });
            if let Some(b) = zero_run.filter(|&z| z > 0).map(|z| [&ev[z - 1], &ev[z]]) {
                let dt = (t - b[1].t) as f32;
                if dt < 200.0 {
                    let s2 = k * (1.0 + 3.0 * dt / 200.0);
                    draw(
                        cv,
                        &b[0].combo.to_string(),
                        s2,
                        s2,
                        col(m.cfg.colour("Break")),
                        0.8 * (1.0 - dt / 200.0) * self.layers.1,
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyframes_in_order_are_found_as_one_by_one() {
        // a gap (3..10), a shared end, an empty keyframe and one ending where the next starts
        let k = [
            (0, 2, 0.0, 5.0),
            (2, 3, 6.0, 7.0),
            (10, 10, 8.0, 9.0),
            (10, 14, 9.0, 1.0),
            (12, 14, 2.0, 3.0),
            (14, 20, 4.0, 4.0),
        ];
        for t in -1..22 {
            assert_eq!(key_y_in_order(&k, t), key_y(&k, t), "{t}");
        }
        assert_eq!(key_y_in_order(&[], 0), None);
    }

    #[test]
    fn a_huge_body_draws_only_near_the_screen() {
        assert_eq!(body_rows(100.0, 300.0, 5.0, 32.0, 2.0), (100.0, 300.0, 5.0));
        // 1e9 px above the screen: starts at -2000, in step with the texture
        let (y, y1, row) = body_rows(-1e9, 300.0, 0.0, 32.0, 2000.0);
        assert_eq!((y, y1), (-2000.0, 300.0));
        assert!((row as f64 - ((1e9 - 2000.0) * 1.6f64).rem_euclid(32.0)).abs() < 1e-3);
    }

    #[test]
    fn an_upside_down_stage_moves_sprites_but_only_flip_turns_them_over() {
        let img = Arc::new(osm_assets::Image {
            w: 1,
            h: 2,
            rgba: vec![0; 8],
        });
        let rows = |ud: bool, flip: bool| {
            let mut cv = Canvas::new(8, 480, 0);
            quad(
                &mut cv,
                &View { ratio: 1.0, ud },
                &img,
                (0.0, 0.0, 8.0, 10.0),
                (0.0, 1.0),
                flip,
                [1.0; 3],
                1.0,
                false,
            );
            match &cv.cmds[0] {
                Cmd::Sprite { cy, uv, .. } => (*cy, uv[1] > uv[3]),
                _ => unreachable!(),
            }
        };
        assert_eq!(
            (
                rows(false, false),
                rows(false, true),
                rows(true, false),
                rows(true, true)
            ),
            ((5.0, false), (5.0, true), (475.0, false), (475.0, true))
        );
    }

    /// Scroll keyframes: whole-ms starts (an entry at a fractional time starts the ms before, from the top), the hit position at the
    /// note's time, a speed change mid-way, and the way out to below the stage.
    #[test]
    fn scroll_keyframes() {
        let bm = osm_beatmap::parse("osu file format v14\n[General]\nMode: 3\n[Difficulty]\nCircleSize:4\n[TimingPoints]\n0,500,4,2,0,80,1,0\n700.5,-50,4,2,0,80,0,0\n[HitObjects]\n64,192,1000,1,0,0:0:0:0:\n");
        let notes = mania::notes(
            &bm,
            &mania::Stage::new(4, false, SpecialStyle::None),
            &[0, 1, 2, 3],
        )
        .unwrap();
        let cfg = StageConfig::new(&SkinIni::default(), 4);
        let lay = layout(&cfg, false, 853.0);
        let sprites = ManiaSprites::load(
            &SkinLookup {
                beatmap_dir: None,
                skin_dir: None,
                builtin: &[],
                hires: false,
            },
            &cfg,
            &lay,
            true,
        );
        let rs = 10.0;
        let m = ManiaScene::new(&bm, &notes, cfg, sprites, false, rs);
        let hp = m.cfg.hit_position as f32;
        let k = m.keys(1000.0, 10.0, 0.0, 0.0);
        // 2x speed from 700.5 (21 px per beat × the relative speed × 2), 1x before
        let at_change = (hp as f64 - 21.0 * rs * 2.0 * 299.5 / 500.0) as f32;
        assert_eq!(key_y(&k, 1000), Some(hp));
        assert_eq!(key_y(&k, 700), Some(at_change));
        // the way in starts at the top, the ms before its exact time
        let entry = 700.5 - at_change as f64 * 500.0 / 21.0 / rs;
        assert!(entry.fract() != 0.0);
        assert_eq!(k[0].0, entry as i32);
        assert_eq!(key_y(&k, entry as i32), Some(0.0));
        assert_eq!(key_y(&k, entry as i32 - 1), None);
        // out: to 480 + the sprite's height, then gone
        let last = k.last().unwrap();
        assert!((last.3 - 490.0).abs() < 1e-3, "{k:?}");
        assert!(key_y(&k, last.1).is_some() && key_y(&k, last.1 + 1).is_none());
    }

    #[test]
    fn default_layout() {
        let cfg = StageConfig::new(&SkinIni::default(), 4);
        let l = layout(&cfg, false, 853.0);
        assert_eq!(
            l.stages,
            vec![StageGeom {
                left: 136.0,
                width: 120.0,
                first: 0,
                count: 4,
                special: SpecialStyle::None
            }]
        );
        assert_eq!(l.columns[3], (226.0, 30.0));
        // 18 keys split in two, squeezed to fit a 4:3 window
        let cfg = StageConfig::new(&SkinIni::default(), 18);
        let l = layout(&cfg, true, 640.0);
        assert_eq!(l.stages.len(), 2);
        let last = l.stages.last().unwrap();
        assert!(
            (last.left + last.width - (640.0 - 19.0)).abs() < 0.01,
            "{l:?}"
        );
    }

    #[test]
    fn default_keys() {
        let cfg = crate::options::Cfg::default();
        let keys = |n: usize, split: bool| {
            let c = StageConfig::new(&SkinIni::default(), n);
            column_keys(&cfg, &c, &layout(&c, split, 853.0), split)
        };
        let flat = |v: Vec<Vec<&str>>| v.into_iter().map(|k| k.join("+")).collect::<Vec<_>>();
        assert_eq!(flat(keys(4, false)), vec!["D", "F", "J", "K"]);
        assert_eq!(
            flat(keys(7, false)),
            vec!["S", "D", "F", "Space", "J", "K", "L"]
        );
        assert_eq!(
            flat(keys(10, true)),
            vec!["D", "F", "Space", "J", "K", "E", "R", "RightAlt", "U", "I"]
        );
        let mut cfg = crate::options::Cfg::default();
        cfg.set("ManiaLayouts4K", "Z X X C V;A B C D".into());
        cfg.set("ManiaLayoutSelected4K", "0".into());
        let c = StageConfig::new(&SkinIni::default(), 4);
        assert_eq!(
            flat(column_keys(&cfg, &c, &layout(&c, false, 853.0), false)),
            vec!["Z", "", "X", "C"]
        );
    }

    #[test]
    fn key_types() {
        let st = |n, special| StageGeom {
            left: 0.0,
            width: 0.0,
            first: 0,
            count: n,
            special,
        };
        let kinds = |n, s| (0..n).map(|c| key_type(&st(n, s), c)).collect::<Vec<_>>();
        assert_eq!(kinds(4, SpecialStyle::None), vec![0, 1, 1, 0]);
        assert_eq!(kinds(7, SpecialStyle::None), vec![0, 1, 0, 2, 0, 1, 0]);
        assert_eq!(kinds(8, SpecialStyle::Left), vec![2, 0, 1, 0, 1, 0, 1, 0]);
    }

    #[test]
    fn skin_mania_section() {
        let ini = SkinIni::parse("[Mania]\nKeys: 4\nColumnWidth: 40,40,200,1\nHitPosition: 600\nColour1: 10,20,30,128\nNoteBodyStyle: 0\n");
        let c = StageConfig::new(&ini, 4);
        assert_eq!(c.column_width, vec![40.0, 40.0, 100.0, 5.0]);
        assert_eq!(
            (c.hit_position, c.colour("1"), c.body_style(0)),
            (480, (10, 20, 30, 128), 0)
        );
        assert_eq!(StageConfig::new(&ini, 7).column_width, vec![30.0; 7]);
    }
}
