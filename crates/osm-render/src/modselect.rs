//! Mod selection (a pDialog opened by song select's Mods button / F1 with flags 15), its per-slot
//! buttons and the mod rules of ModManager.
//! Look (640×480 virtual units, field 6): pDialog's (0,0,0,240) backdrop and title (`ModSelection_Title`, 24, shadowed, (2,2), wrapped)
//! fading in over 300 ms; top = title height + 52. "Score Multiplier: {0:0.00}x" (30, Centre at (vw/2, top − 20), colour to GreenYellow
//! above 1 / OrangeRed below / White over 400 ms); row 0 at y0 = top + 35 (the empty text measures 0). Section labels (24) at (20, y0 + 60·row
//! − 13): Difficulty Reduction (LimeGreen), Difficulty Increase (OrangeRed), Special (White). Slot icons `selection-mod-<mod>` Centre at
//! (240 + 66·col, y0 + 60·row), TransparentWhite: the slot's mod (or its first one when none) FadeIn 100, the others FadeOut 100; the
//! selected one ScaleTo 1.2 / RotateTo 0.1 over 400 ms OutElastic (back to 1 / 0 when not), each from its current value. The built-in `lighting` (SkyBlue,
//! additive) at the slot FadeTo 0.2 while a mod of it is on, 0 off, over 100 ms. Then the options "1. Reset All Mods" (OrangeRed, stays open)
//! and "2. Close" (Gray) at y0 + 180 / + 230, pDialog's buttons and entry animation.
//! Input (the dialog takes all of it): an icon click cycles its slot (right button: backwards), "check-on" / "check-off" when it changed,
//! hover "click-short" and the mod's `ModSelection_Mod_<Mod>` tooltip. Keys: the ModSelect bindings (Shift: Perfect, Nightcore, Cinema),
//! F1 / Enter / Esc close, 1 / 2 click the options.
//! osu!mania (its play mode in song select) swaps Hidden for Fade In / Hidden, drops Relax / Autopilot / Spun Out and puts the key mods,
//! Co-op, Mirror and Random first on the Special row; its multiplier is mania's (key count against the map's own).
//! osu!taiko and osu!catch drop Autopilot and Spun Out; catch has its own multipliers, taiko osu!'s (ScoreV2 only drops No Fail).
//! osmium's own (with `extras`): while DT / NC or HT is on, a speed slider under the options sets that mod's rate (`rates`, kept as
//! the RateDoubleTime / RateHalfTime settings), drawn like stable's options sliders (`pSliderBar`): the label, then a 200-unit line, pink up
//! to the `circle-empty` nub (pink), pink at half alpha after it, the nub easing to a new value over 100 ms; drag it, or Left / Right
//! for 0.01 steps, `sliderbar` at 1 + 0.2 × the position.
//! osmium's own (with `extras`): the add-ons' mods (`crate::extras::addons`) get a compact "Add-ons" row under Special (icons at ¾ size, eight a
//! row, so the options and the speed slider still fit on screen; they move down 25 units, 42 more per further row); an icon toggles its mod (the same switch as in Options > Add-ons), Reset All Mods turns them off too.
//! Their icon is the add-on's own image, else a badge with the mod's acronym, made the size of the skin's mod icons (`addon_icon`).
use crate::{
    back::out_elastic,
    bindings::{Bindings, LIST},
    dialog::{button_caps, button_tint, draw_button_sized, out_bounce, prog, shadowed},
    draw::{Canvas, Cmd},
    select::wrapped_text,
    skinned::{ease_out, Sp},
};
use osm_assets::{Image, Resources, SkinLookup};
use std::{collections::HashMap, sync::Arc};

pub const NF: i32 = 1;
pub const EZ: i32 = 2;
pub const TD: i32 = 4;
pub const HD: i32 = 8;
pub const HR: i32 = 16;
pub const SD: i32 = 32;
pub const DT: i32 = 64;
pub const RX: i32 = 128;
pub const HT: i32 = 256;
pub const NC: i32 = 512;
pub const FL: i32 = 1024;
pub const AUTO: i32 = 2048;
pub const SO: i32 = 4096;
pub const AP: i32 = 8192;
pub const PF: i32 = 16384;
pub const FI: i32 = 0x100000;
pub const RANDOM: i32 = 0x200000;
pub const CINEMA: i32 = 0x400000;
pub const TARGET: i32 = 0x800000;
pub const KEY_MOD: i32 = 0x1F0F8000 | 0x2000000;
pub const SCORE_V2: i32 = 0x20000000;
pub const MIRROR: i32 = 0x40000000;
/// osmium's Lazer mod: osu!(lazer)'s gameplay rules (osu! only; `osm_beatmap::judge::lazer`)
pub const LAZER: i32 = osm_beatmap::score::Mods::LAZER;
pub const COOP: i32 = 0x2000000;
/// the key mods in their slot's order
const KEYS: [i32; 9] = [
    0x8000, 0x10000, 0x20000, 0x40000, 0x80000, 0x1000000, 0x4000000, 0x10000000, 0x8000000,
];

/// The mods as text, comma-separated in stable's order (`ModManager.Format` / `FormatShort`): short ("HD,HR") or long
/// ("Hidden,HardRock") names; `map_mode` (the map's own) hides what that mode doesn't show. Nothing: "" (short) or "None" (long).
pub fn format_mods(m: i32, map_mode: i32, short: bool) -> String {
    let (osu, mania) = (map_mode == 0, map_mode == 3);
    let mut out: Vec<&str> = vec![];
    let mut add = |on: bool, s: &'static str, l: &'static str| {
        if on {
            out.push(if short { s } else { l })
        }
    };
    add(m & SCORE_V2 != 0, "ScoreV2", "ScoreV2");
    add(osu && m & LAZER != 0, "LZ", "Lazer");
    if m & CINEMA != 0 {
        add(true, "Cinema", "Cinema")
    } else {
        add(m & AUTO != 0, "Auto", "Auto")
    }
    add(osu && m & TARGET != 0, "TP", "TargetPractice");
    add(osu && m & SO != 0, "SO", "SpunOut");
    add(m & EZ != 0, "EZ", "Easy");
    add(m & NF != 0, "NF", "NoFail");
    if m & HD != 0 {
        add(true, "HD", "Hidden")
    } else {
        add((osu || mania) && m & FI != 0, "FI", "FadeIn")
    }
    if m & NC != 0 {
        add(true, "NC", "Nightcore")
    } else {
        add(m & DT != 0, "DT", "DoubleTime")
    }
    add(m & HT != 0, "HT", "HalfTime");
    add(m & HR != 0, "HR", "HardRock");
    add(!mania && m & RX != 0, "Relax", "Relax");
    add(osu && m & AP != 0, "AP", "AutoPilot");
    if m & PF != 0 {
        add(true, "PF", "Perfect")
    } else {
        add(m & SD != 0, "SD", "SuddenDeath")
    }
    add(m & FL != 0, "FL", "Flashlight");
    add(m & 4 != 0, "TD", "TouchDevice");
    if osu {
        // 1K..9K: the first one set
        let names = [
            (0x4000000, "1K"),
            (0x10000000, "2K"),
            (0x8000000, "3K"),
            (0x8000, "4K"),
            (0x10000, "5K"),
            (0x20000, "6K"),
            (0x40000, "7K"),
            (0x80000, "8K"),
            (0x1000000, "9K"),
        ];
        if let Some(&(_, n)) = names.iter().find(|(b, _)| m & b != 0) {
            add(true, n, n)
        }
    }
    if osu || mania {
        add(m & COOP != 0, "2P", "Co-op");
        add(m & RANDOM != 0, "RD", "Random");
        add(m & MIRROR != 0, "MR", "Mirror");
    }
    if out.is_empty() && !short {
        return "None".into();
    }
    out.join(",")
}

/// ModManager's `CheckForCurrentPlayMode` for play mode `mode`: drop what the mode can't use (mania mods outside mania; Relax, Spun Out,
/// Autopilot in mania), then resolve the conflicts of `changed` (0: of every mod from NoFail to Mirror).
pub fn normalize_in(mut m: i32, changed: i32, mode: i32) -> i32 {
    let mania = mode == 3;
    match mode {
        1 | 2 => m &= !(SO | AP | TARGET | LAZER),
        3 => m &= !(RX | SO | AP | TARGET | LAZER),
        _ => {}
    }
    // (the Lazer mod is osmium's own)
    if !crate::extras::enabled() {
        m &= !LAZER
    }
    if !mania {
        m &= !(KEY_MOD | FI | RANDOM | MIRROR)
    }
    let bits: Vec<i32> = if changed != 0 {
        vec![changed]
    } else {
        (0..32).map(|i| 1i32 << i).collect()
    };
    for b in bits {
        match m & b {
            HD if mania => m &= !(FL | FI),
            FI => m &= !(HD | FL),
            FL if mania => m &= !(HD | FI),
            _ => {}
        }
        m = if m & LAZER != 0 {
            lazer_bit(m, b)
        } else {
            normalize_bit(m, b)
        };
    }
    // (lazer's Autoplay takes Sudden Death / Perfect; its Cinema doesn't, nor No Fail)
    if m & AUTO != 0 {
        m &= if m & LAZER != 0 {
            !(SO | RX | AP | TD | if m & CINEMA != 0 { NF | SD | PF } else { 0 })
        } else {
            !(SO | RX | AP | SD | PF)
        }
    }
    m
}

/// The conflicts under the Lazer mod: osu!(lazer)'s (Relax goes with No Fail, Sudden Death and Perfect; No Fail only shuts out the
/// fail conditions and Cinema). Perfect keeps stable's Sudden Death bit with it (the mod slot cycles them), and Nightcore its Double Time.
fn lazer_bit(mut m: i32, b: i32) -> i32 {
    match m & b {
        CINEMA => {
            m |= AUTO;
            m &= !(NF | SD | PF | RX | AP | SO | TD)
        }
        AUTO => m &= !(RX | AP | SO | TD),
        NF => m &= !(SD | PF | CINEMA),
        SD => m &= !(NF | CINEMA | TARGET),
        PF => {
            m |= SD;
            m &= !(NF | CINEMA | TARGET)
        }
        EZ => m &= !HR,
        HR => m &= !EZ,
        DT => m &= !HT,
        NC => m |= DT,
        HT => m &= !(DT | NC),
        RX => m &= !(AP | AUTO | CINEMA),
        AP => m &= !(SO | RX | AUTO | CINEMA | TD),
        SO => m &= !(AP | AUTO | CINEMA | TARGET),
        LAZER => m &= !(SCORE_V2 | TARGET),
        SCORE_V2 | TARGET => m &= !LAZER,
        _ => {}
    }
    m
}

/// in osu! mode: drop the mania mods, then resolve the conflicts of `changed` (0: of every mod from NoFail to Mirror).
pub fn normalize(m: i32, changed: i32) -> i32 {
    normalize_in(m, changed, 0)
}

/// The conflicts every mode shares.
fn normalize_bit(mut m: i32, b: i32) -> i32 {
    {
        match m & b {
            CINEMA => m |= AUTO,
            NF => m &= !(SD | PF | AP | RX),
            EZ => m &= !HR,
            HR => m &= !EZ,
            SD => m &= !(NF | AP | RX),
            PF => m |= SD,
            DT => m &= !HT,
            NC => m |= DT,
            HT => m &= !(DT | NC),
            RX => m &= !(AP | NF | SD | PF),
            AP => m &= !(SO | RX | NF | SD | PF),
            SO => m &= !AP,
            // lazer's rules replace stable's scoring and its Target Practice
            LAZER => m &= !(SCORE_V2 | TARGET),
            SCORE_V2 | TARGET => m &= !LAZER,
            _ => {}
        }
    }
    m
}

/// in osu! mode: the long names joined by ',' ("" for none); song select shows it.
pub fn mod_string(m: i32) -> String {
    let has = |b: i32| m & b != 0;
    let names = [
        (has(SCORE_V2), "ScoreV2"),
        (has(LAZER), "Lazer"),
        (has(CINEMA), "Cinema"),
        (has(AUTO) && !has(CINEMA), "Auto"),
        (has(TARGET), "TargetPractice"),
        (has(SO), "SpunOut"),
        (has(EZ), "Easy"),
        (has(NF), "NoFail"),
        (has(HD), "Hidden"),
        (!has(HD) && has(FI), "FadeIn"),
        (has(NC), "Nightcore"),
        (has(DT) && !has(NC), "DoubleTime"),
        (has(HT), "HalfTime"),
        (has(HR), "HardRock"),
        (has(RX), "Relax"),
        (has(AP), "AutoPilot"),
        (has(PF), "Perfect"),
        (has(SD) && !has(PF), "SuddenDeath"),
        (has(FL), "Flashlight"),
        (has(4), "TouchDevice"),
    ];
    names
        .iter()
        .filter(|n| n.0)
        .map(|n| n.1)
        .collect::<Vec<_>>()
        .join(",")
}

/// The ModSelect binding of `key`, Shift picking the slot's second mod; mania's Hidden key picks Fade In (Shift: Hidden), its Relax key
/// Key4 and its Autopilot key Random.
fn key_mod(binds: &Bindings, key: &str, shift: bool, mode: i32) -> i32 {
    let bound = |name: &str| {
        LIST.iter()
            .position(|l| l.0 == name)
            .is_some_and(|i| binds.key(i) == key)
    };
    let mania = mode == 3;
    let table = [
        ("Easy", EZ, EZ),
        ("NoFail", NF, NF),
        ("HalfTime", HT, HT),
        ("HardRock", HR, HR),
        ("SuddenDeath", SD, PF),
        ("DoubleTime", DT, NC),
        ("Hidden", if mania { FI } else { HD }, HD),
        ("Flashlight", FL, FL),
        (
            "Relax",
            if mania { KEYS[0] } else { RX },
            if mania { KEYS[0] } else { RX },
        ),
        (
            "Autopilot",
            if mania { RANDOM } else { AP },
            if mania { RANDOM } else { AP },
        ),
        ("SpunOut", SO, SO),
        ("Auto", AUTO, CINEMA),
        ("ScoreV2", SCORE_V2, SCORE_V2),
    ];
    table
        .iter()
        .find(|t| bound(t.0))
        .map_or(0, |t| if shift { t.2 } else { t.1 })
}

/// Slots in osu! mode: (row, col, mods cycled through).
const SLOTS: [(u8, u8, &[i32]); 14] = [
    (0, 0, &[EZ]),
    (0, 1, &[NF]),
    (0, 2, &[HT]),
    (1, 0, &[HR]),
    (1, 1, &[SD, PF]),
    (1, 2, &[DT, NC]),
    (1, 3, &[HD]),
    (1, 4, &[FL]),
    (2, 0, &[RX]),
    (2, 1, &[AP]),
    (2, 2, &[SO]),
    (2, 3, &[AUTO, CINEMA]),
    (2, 4, &[SCORE_V2]),
    (2, 5, &[LAZER]),
];
/// Slots in osu!mania.
const SLOTS_MANIA: [(u8, u8, &[i32]); 14] = [
    (0, 0, &[EZ]),
    (0, 1, &[NF]),
    (0, 2, &[HT]),
    (1, 0, &[HR]),
    (1, 1, &[SD, PF]),
    (1, 2, &[DT, NC]),
    (1, 3, &[FI, HD]),
    (1, 4, &[FL]),
    (2, 0, &KEYS),
    (2, 1, &[COOP]),
    (2, 2, &[MIRROR]),
    (2, 3, &[RANDOM]),
    (2, 4, &[AUTO, CINEMA]),
    (2, 5, &[SCORE_V2]),
];

/// Slots in osu!taiko and osu!catch (no Autopilot / Spun Out).
const SLOTS_FRUITS: [(u8, u8, &[i32]); 11] = [
    (0, 0, &[EZ]),
    (0, 1, &[NF]),
    (0, 2, &[HT]),
    (1, 0, &[HR]),
    (1, 1, &[SD, PF]),
    (1, 2, &[DT, NC]),
    (1, 3, &[HD]),
    (1, 4, &[FL]),
    (2, 0, &[RX]),
    (2, 1, &[AUTO, CINEMA]),
    (2, 2, &[SCORE_V2]),
];

fn slots_for(mode: i32) -> &'static [(u8, u8, &'static [i32])] {
    match mode {
        3 => &SLOTS_MANIA,
        1 | 2 => &SLOTS_FRUITS,
        _ => &SLOTS,
    }
}

/// The mods of a slot the dialog offers for `kind` (stable's `ModSelectionType` checks): the speed mods for 2 (the host), Perfect,
/// Auto / Cinema, ScoreV2 (and osmium's Lazer) for 4 (solo), the rest for 2 or 8 (free mods). None: the slot isn't there.
fn offered(ms: &'static [i32], kind: u8) -> Option<&'static [i32]> {
    let need = match ms[0] {
        HT | DT => 2,
        AUTO | SCORE_V2 | LAZER => 4,
        SD if kind & 4 == 0 => return (kind & 0xA != 0).then_some(&ms[..1]),
        _ => 0xA,
    };
    (kind & need != 0).then_some(ms)
}

/// A transform from the value at its start (stable rebases them on the current value).
#[derive(Clone, Copy)]
struct Tw {
    from: f32,
    to: f32,
    t0: f64,
    ms: f64,
    elastic: bool,
}
impl Tw {
    fn at(v: f32) -> Self {
        Tw {
            from: v,
            to: v,
            t0: f64::MIN,
            ms: 0.0,
            elastic: false,
        }
    }
    fn get(&self, now: f64) -> f32 {
        let p = if self.ms <= 0.0 {
            1.0
        } else {
            prog(now, self.t0, self.ms)
        };
        self.from + (self.to - self.from) * if self.elastic { out_elastic(p) } else { p }
    }
    fn go(&mut self, now: f64, to: f32, ms: f64, elastic: bool) {
        *self = Tw {
            from: self.get(now),
            to,
            t0: now,
            ms,
            elastic,
        }
    }
}

struct Icon {
    m: i32,
    sp: Option<Sp>,
    alpha: Tw,
    scale: Tw,
    rot: Tw,
}
struct Slot {
    row: u8,
    col: u8,
    icons: Vec<Icon>,
    state: i32,
    light: Tw,
}

impl Slot {
    /// Show `m` (0 = none: the first icon at rest); true when the state changed.
    fn set(&mut self, now: f64, m: i32) -> bool {
        for i in &mut self.icons {
            i.alpha.go(now, 0.0, 100.0, false);
            i.scale.go(now, 1.0, 400.0, true);
            i.rot.go(now, 0.0, 400.0, true)
        }
        let old = self.state;
        let k = self.icons.iter().position(|i| i.m == m && m != 0);
        self.state = k.map_or(0, |k| self.icons[k].m);
        let i = &mut self.icons[k.unwrap_or(0)];
        i.alpha.go(now, 1.0, 100.0, false);
        if k.is_some() {
            i.scale.go(now, 1.2, 400.0, true);
            i.rot.go(now, 0.1, 400.0, true)
        }
        self.light
            .go(now, if self.state == 0 { 0.0 } else { 0.2 }, 100.0, false);
        old != self.state
    }
    /// The next mod of the slot (`back`: the previous one), none after the last.
    fn cycle(&mut self, now: f64, back: bool) -> bool {
        let ms: Vec<i32> = self.icons.iter().map(|i| i.m).collect();
        let (first, last) = if back {
            (ms[ms.len() - 1], ms[0])
        } else {
            (ms[0], ms[ms.len() - 1])
        };
        let to = if self.state == 0 {
            first
        } else if self.state == last {
            0
        } else {
            let k = ms.iter().position(|&m| m == self.state).unwrap() as isize
                + if back { -1 } else { 1 };
            ms[k as usize]
        };
        self.set(now, to)
    }
    fn centre(&self, y0: f32) -> (f32, f32) {
        (
            icons_x() + 66.0 * self.col as f32,
            y0 + 60.0 * self.row as f32,
        )
    }
    /// the icon on show (the selected one, else the first)
    fn shown(&self) -> &Icon {
        self.icons
            .iter()
            .find(|i| i.m == self.state)
            .unwrap_or(&self.icons[0])
    }
}

/// An add-on mod's icon in the dialog.
struct AddonSlot {
    key: String,
    name: String,
    description: String,
    on: bool,
    sp: Option<Sp>,
    scale: Tw,
    rot: Tw,
    light: Tw,
}

impl AddonSlot {
    /// Selected (grow, tilt, glow) or not, from where it is.
    fn set(&mut self, now: f64, on: bool) {
        self.on = on;
        self.scale.go(now, if on { 1.2 } else { 1.0 }, 400.0, true);
        self.rot.go(now, if on { 0.1 } else { 0.0 }, 400.0, true);
        self.light.go(now, if on { 0.2 } else { 0.0 }, 100.0, false);
    }
}

/// Add-on mod icons a row, their size against the slots' icons, the first row's offset under row 0 and the row spacing (units).
/// The first column's centre x (NXUI: further left, with no row labels).
fn icons_x() -> f32 {
    if crate::extras::nxui::on() {
        40.0
    } else {
        240.0
    }
}
const ADDON_COLS: usize = 8;
const ADDON_SCALE: f32 = 0.75;
const ADDON_Y: f32 = 165.0;
const ADDON_ROW: f32 = 42.0;

/// The Lazer mod's icon, `like` a skin mod icon: an "LZ" badge. Made once per size.
/// The Lazer mod's icon for `skin`, made to sit among its own mod icons:
/// - the skin's own `selection-mod-lazer`, when it has one;
/// - with the default icons (built-in, or a skin's copies of them): the default style (`lazer_tile` on the Score V2 tile);
/// - otherwise from the skin's Special-row icons (Relax ... Target Practice), which share a frame and colour: their per-pixel median
///   is that frame; where they differ (each mod's glyph / label, grown over strokes they share) it's filled in from its edges and
///   "LZ" goes there in the labels' colour and opacity, in Aller of about their weight, as large as fits. All of them identical: that icon. No common frame (a picture
///   or a bare glyph per mod): the default glyph and label on their own.
pub(crate) fn lazer_icon(skin: &SkinLookup) -> Option<Sp> {
    use osm_assets::Source;
    let sp = |f: osm_assets::Found| Sp {
        img: Arc::new(f.img),
        scale: f.scale,
    };
    if let Some(f) = skin
        .find("selection-mod-lazer")
        .filter(|f| f.source != Source::Builtin)
    {
        return Some(sp(f));
    }
    const SPECIAL: [&str; 7] = [
        "relax", "relax2", "spunout", "autoplay", "cinema", "scorev2", "target",
    ];
    let own: Vec<(osm_assets::Found, Option<osm_assets::Found>)> = SPECIAL
        .iter()
        .filter_map(|n| {
            let name = format!("selection-mod-{n}");
            skin.find(&name)
                .filter(|f| f.source != Source::Builtin)
                .map(|f| (f, skin.find_in(&name, Source::Builtin)))
        })
        .collect();
    let default_like = own.iter().all(|(f, b)| {
        b.as_ref().is_some_and(|b| {
            (b.img.w, b.img.h) == (f.img.w, f.img.h)
                && f.img
                    .rgba
                    .iter()
                    .zip(&b.img.rgba)
                    .map(|(a, b)| (*a as i32 - *b as i32).unsigned_abs() as u64)
                    .sum::<u64>()
                    < 8 * f.img.rgba.len() as u64
        })
    });
    if default_like {
        let base = skin
            .find("selection-mod-scorev2")
            .or_else(|| skin.find_in("selection-mod-scorev2", Source::Builtin))?;
        return Some(cached(
            ("tile", base.img.w, base.img.h, hash(&base.img.rgba)),
            base.scale,
            || lazer_tile(&base.img),
        ));
    }
    // the most common size among the skin's own
    let mut sizes: Vec<(u32, u32, u32)> = own
        .iter()
        .map(|(f, _)| (f.img.w, f.img.h, f.scale))
        .collect();
    sizes.sort();
    let (w, h, scale) = *sizes
        .iter()
        .max_by_key(|s| sizes.iter().filter(|t| t == s).count())?;
    let group: Vec<&Image> = own
        .iter()
        .map(|(f, _)| &f.img)
        .filter(|i| (i.w, i.h) == (w, h))
        .collect();
    let key = (
        "skin",
        w,
        h,
        group
            .iter()
            .fold(0u64, |a, i| a.rotate_left(7) ^ hash(&i.rgba)),
    );
    Some(cached(key, scale, || skin_tile(&group, w, h)))
}

fn hash(b: &[u8]) -> u64 {
    b.iter().fold(0xcbf29ce484222325u64, |a, &x| {
        (a ^ x as u64).wrapping_mul(0x100000001b3)
    })
}

/// An icon image made once per key.
fn cached(key: (&'static str, u32, u32, u64), scale: u32, make: impl FnOnce() -> Image) -> Sp {
    static CACHE: std::sync::Mutex<Option<HashMap<(&'static str, u32, u32, u64), Arc<Image>>>> =
        std::sync::Mutex::new(None);
    if let Some(i) = CACHE.lock().unwrap().get_or_insert_default().get(&key) {
        return Sp {
            img: i.clone(),
            scale,
        };
    }
    let img = Arc::new(make());
    CACHE
        .lock()
        .unwrap()
        .get_or_insert_default()
        .insert(key, img.clone());
    Sp { img, scale }
}

/// Two RGBA pixels look different (colours weighed by opacity: a nearly clear pixel's own colour can't be seen).
fn differs(a: &[u8], b: &[u8]) -> bool {
    let seen = |p: &[u8], c: usize| p[c] as i32 * p[3] as i32 / 255;
    a[3].abs_diff(b[3]) >= 28 || (0..3).any(|c| (seen(a, c) - seen(b, c)).abs() >= 28)
}

/// `lazer_icon` from a skin's own icons of one size (see there).
fn skin_tile(icons: &[&Image], w: u32, h: u32) -> Image {
    let (w, h) = (w as usize, h as usize);
    if icons.len() < 3 {
        return lazer_contents(w as u32, h as u32, None);
    }
    let n = icons.len();
    // the per-pixel median, and how many icons are far from it
    let mut med = vec![0u8; w * h * 4];
    let mut off = vec![0f32; w * h];
    let mut v = vec![0u8; n];
    for p in 0..w * h {
        for c in 0..4 {
            for (k, i) in icons.iter().enumerate() {
                v[k] = i.rgba[p * 4 + c]
            }
            v.sort_unstable();
            med[p * 4 + c] = v[n / 2]
        }
        off[p] = icons
            .iter()
            .filter(|i| differs(&i.rgba[p * 4..], &med[p * 4..]))
            .count() as f32
            / n as f32;
    }
    let strong: Vec<usize> = (0..w * h).filter(|&p| off[p] > 0.4).collect();
    if strong.is_empty() {
        return Image {
            w: w as u32,
            h: h as u32,
            rgba: med,
        };
    }
    let (mut x0, mut x1, mut y0, mut y1) = (w, 0, h, 0);
    for &p in &strong {
        let (x, y) = (p % w, p / w);
        x0 = x0.min(x);
        x1 = x1.max(x);
        y0 = y0.min(y);
        y1 = y1.max(y)
    }
    // icons whose frame is another colour (a yellow Cinema among blue ones) would spoil the shared one: go by the rest
    let same_frame: Vec<&Image> = icons
        .iter()
        .copied()
        .filter(|i| {
            let (mut far, mut all) = (0, 0);
            for p in 0..w * h {
                let q = p * 4;
                if ((x0..=x1).contains(&(p % w)) && (y0..=y1).contains(&(p / w)))
                    || med[q + 3].max(i.rgba[q + 3]) <= 40
                {
                    continue;
                }
                all += 1;
                far += differs(&i.rgba[q..], &med[q..]) as usize;
            }
            far * 10 <= all
        })
        .collect();
    if same_frame.len() < n && same_frame.len() >= 3 {
        return skin_tile(&same_frame, w as u32, h as u32);
    }
    // grow over the strokes most of them share (a few still differ there)
    let weak = |x: usize, y: usize| off[y * w + x] > 0.15;
    loop {
        let mut grew = false;
        let row = |y: usize, x0: usize, x1: usize| {
            (x0..=x1).filter(|&x| weak(x, y)).count() as f32 / (x1 - x0 + 1) as f32
        };
        let col = |x: usize, y0: usize, y1: usize| {
            (y0..=y1).filter(|&y| weak(x, y)).count() as f32 / (y1 - y0 + 1) as f32
        };
        if y0 > 0 && row(y0 - 1, x0, x1) > 0.1 {
            y0 -= 1;
            grew = true
        }
        if y1 + 1 < h && row(y1 + 1, x0, x1) > 0.1 {
            y1 += 1;
            grew = true
        }
        if x0 > 0 && col(x0 - 1, y0, y1) > 0.1 {
            x0 -= 1;
            grew = true
        }
        if x1 + 1 < w && col(x1 + 1, y0, y1) > 0.1 {
            x1 += 1;
            grew = true
        }
        if !grew {
            break;
        }
    }
    (x0, y0, x1, y1) = (
        x0.saturating_sub(1),
        y0.saturating_sub(1),
        (x1 + 1).min(w - 1),
        (y1 + 1).min(h - 1),
    );
    let frame = (0..w * h)
        .filter(|&p| {
            let (x, y) = (p % w, p / w);
            !(x0..=x1).contains(&x) || !(y0..=y1).contains(&y)
        })
        .filter(|&p| med[p * 4 + 3] > 40)
        .count();
    // no frame they share (not even a border around a picture): a bare glyph per mod
    if (x1 - x0 + 1) * (y1 - y0 + 1) * 10 > w * h * 9 || frame * 100 < w * h {
        return lazer_contents(w as u32, h as u32, None);
    }
    // fill the content in from its four edges (the across and the down blends averaged)
    let mut out = med.clone();
    // (an edge pixel the frame doesn't cover isn't one to fill from; where none is left, a picture card: its shared border's colour)
    let solid = |p: usize| med[p * 4 + 3] >= 16;
    let ring: Vec<usize> = (y0..=y1)
        .flat_map(|y| (x0..=x1).map(move |x| y * w + x))
        .filter(|&p| off[p] <= 0.15 && med[p * 4 + 3] > 200)
        .collect();
    let ring_rgb = [0, 1, 2].map(|c| {
        ring.iter().map(|&p| med[p * 4 + c] as f32).sum::<f32>() / ring.len().max(1) as f32
    });
    let edge = |a: Option<usize>, b: Option<usize>, t: f32, c: usize| match (
        a.filter(|&p| solid(p)),
        b.filter(|&p| solid(p)),
    ) {
        (Some(a), Some(b)) => Some(med[a * 4 + c] as f32 * (1.0 - t) + med[b * 4 + c] as f32 * t),
        (Some(e), None) | (None, Some(e)) => Some(med[e * 4 + c] as f32),
        (None, None) => None,
    };
    for y in y0..=y1 {
        for x in x0..=x1 {
            let (l, r) = (
                (x0 > 0).then(|| y * w + x0 - 1),
                (x1 + 1 < w).then(|| y * w + x1 + 1),
            );
            let (u, d) = (
                (y0 > 0).then(|| (y0 - 1) * w + x),
                (y1 + 1 < h).then(|| (y1 + 1) * w + x),
            );
            let (tx, ty) = (
                (x - x0 + 1) as f32 / (x1 - x0 + 2) as f32,
                (y - y0 + 1) as f32 / (y1 - y0 + 2) as f32,
            );
            for c in 0..4 {
                let q = (y * w + x) * 4 + c;
                let v = match (edge(l, r, tx, c), edge(u, d, ty, c)) {
                    (Some(a), Some(b)) => (a + b) / 2.0,
                    (Some(a), None) | (None, Some(a)) => a,
                    (None, None) => {
                        out[q] = if c == 3 {
                            med[q]
                        } else {
                            ring_rgb[c].round() as u8
                        };
                        continue;
                    }
                };
                // (alpha: no more than the shared shape's, nor than the edges give: rounded corners stay, shared strokes go)
                out[q] = if c == 3 {
                    (v.round() as u8).min(med[q])
                } else {
                    v.round() as u8
                };
            }
        }
    }
    // the labels: their pixels (far from the filled-in background), their average colour and opacity, and how much of the content
    // box their strokes cover (the weight: light, regular or bold)
    let mut px: Vec<[u8; 4]> = vec![];
    for i in icons {
        for y in y0..=y1 {
            for x in x0..=x1 {
                let q = (y * w + x) * 4;
                if (0..4).any(|c| (i.rgba[q + c] as i32 - out[q + c] as i32).abs() >= 60) {
                    px.push([i.rgba[q], i.rgba[q + 1], i.rgba[q + 2], i.rgba[q + 3]])
                }
            }
        }
    }
    let cover = px.len() as f32 / (icons.len() * (x1 - x0 + 1) * (y1 - y0 + 1)) as f32;
    // (colour from the brighter half: the strokes, not their anti-aliased edges; opacity from all of them)
    let alpha = (px.iter().map(|p| p[3] as u64).sum::<u64>() / px.len().max(1) as u64) as u8;
    px.sort_by_key(|p| p[0] as u32 + p[1] as u32 + p[2] as u32);
    let bright = &px[px.len() / 2..];
    let rgb = [0, 1, 2].map(|c| {
        (bright.iter().map(|p| p[c] as u64).sum::<u64>() / bright.len().max(1) as u64) as u8
    });
    let label = [rgb[0], rgb[1], rgb[2], alpha];
    let weight = if cover < 0.3 {
        "Aller_Lt"
    } else if cover < 0.45 {
        "Aller"
    } else {
        "Aller_Bd"
    };
    // "LZ", as large as fits the content box (cap height up to its height, 90 % of its width)
    static FONTS: std::sync::OnceLock<Vec<(&'static str, fontdue::Font)>> =
        std::sync::OnceLock::new();
    let fonts = FONTS.get_or_init(|| {
        ["Aller_Lt", "Aller", "Aller_Bd"]
            .into_iter()
            .filter_map(|n| {
                let b = osm_assets::builtin()
                    .iter()
                    .find_map(|r| r.bytes(n).map(<[u8]>::to_vec))?;
                Some((
                    n,
                    fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok()?,
                ))
            })
            .collect()
    });
    let Some(f) = fonts
        .iter()
        .find(|x| x.0 == weight)
        .or(fonts.last())
        .map(|x| &x.1)
    else {
        return Image {
            w: w as u32,
            h: h as u32,
            rgba: out,
        };
    };
    let (bw, bh) = ((x1 - x0 + 1) as f32, (y1 - y0 + 1) as f32);
    let mut size = bh * 1.6;
    let layout = |size: f32| -> (Vec<(fontdue::Metrics, Vec<u8>)>, f32, f32) {
        let g: Vec<(fontdue::Metrics, Vec<u8>)> =
            "LZ".chars().map(|c| f.rasterize(c, size)).collect();
        let width = g.iter().map(|g| g.0.advance_width).sum::<f32>();
        let cap = g.iter().map(|g| g.0.height as f32).fold(0.0, f32::max);
        (g, width, cap)
    };
    let (mut glyphs, mut width, mut cap) = layout(size);
    while size > 4.0 && (cap > bh || width > bw * 0.9) {
        size -= 1.0;
        (glyphs, width, cap) = layout(size)
    }
    let (mut pen, base) = (x0 as f32 + (bw - width) / 2.0, y0 as f32 + (bh + cap) / 2.0);
    for (m, bmp) in &glyphs {
        let (gx, gy) = (
            (pen + m.xmin as f32).round() as i64,
            (base - m.ymin as f32 - m.height as f32).round() as i64,
        );
        for yy in 0..m.height {
            for xx in 0..m.width {
                let (x, y) = (gx + xx as i64, gy + yy as i64);
                if x < 0 || y < 0 || x >= w as i64 || y >= h as i64 {
                    continue;
                }
                // (towards the labels' colour and opacity: see-through labels stay see-through)
                let a = bmp[yy * m.width + xx] as f32 / 255.0;
                let q = (y as usize * w + x as usize) * 4;
                for c in 0..4 {
                    out[q + c] = (out[q + c] as f32 * (1.0 - a) + label[c] as f32 * a).round() as u8
                }
            }
        }
        pen += m.advance_width;
    }
    Image {
        w: w as u32,
        h: h as u32,
        rgba: out,
    }
}

/// The default style on the default Score V2 tile `src`: its frame kept, its contents cleared to the tile's own gradient, then
/// `lazer_contents`.
fn lazer_tile(src: &Image) -> Image {
    lazer_contents(src.w, src.h, Some(src))
}

/// The default glyph and label, on tile `src` or alone (laid out on the default icons' 136 × 132 grid).
fn lazer_contents(w: u32, h: u32, src: Option<&Image>) -> Image {
    let (w, h) = (w as usize, h as usize);
    let k = h as f32 / 132.0;
    let mut out = src.map_or_else(|| vec![0; w * h * 4], |s| s.rgba.clone());
    // clear the tile: each row's inside to the colour just inside its left edge
    let inset = (3.0 * k).ceil() as usize;
    for y in (0..h).filter(|_| src.is_some()) {
        let src = src.unwrap();
        let row = &src.rgba[y * w * 4..(y + 1) * w * 4];
        let opaque: Vec<usize> = (0..w).filter(|&x| row[x * 4 + 3] >= 250).collect();
        let (Some(&x0), Some(&x1)) = (opaque.first(), opaque.last()) else {
            continue;
        };
        if x1 < x0 + 2 * inset {
            continue;
        }
        let c = [
            row[(x0 + inset) * 4],
            row[(x0 + inset) * 4 + 1],
            row[(x0 + inset) * 4 + 2],
        ];
        for x in x0 + inset..=x1 - inset {
            out[(y * w + x) * 4..(y * w + x) * 4 + 3].copy_from_slice(&c)
        }
    }
    // the contents' coverage: a hollow upward triangle in the glyph area, the name on the text baseline
    let mut cover = vec![0f32; w * h];
    let (cx, cy, size, stroke) = (68.0 * k, 50.0 * k, 66.0 * k, 11.0 * k);
    let inside = |px: f32, py: f32, s: f32| {
        // an equilateral triangle of height `s` centred on its centroid (cx, cy + s/6)
        let (top, base) = (cy - s / 2.0, cy + s / 2.0);
        let half = s / 3f32.sqrt();
        py >= top && py <= base && (px - cx).abs() <= (py - top) / s * half
    };
    let inner = size - stroke * 3.0;
    for y in 0..h {
        for x in 0..w {
            let mut n = 0;
            for sy in 0..4 {
                for sx in 0..4 {
                    let (px, py) = (
                        x as f32 + (sx as f32 + 0.5) / 4.0,
                        y as f32 + (sy as f32 + 0.5) / 4.0,
                    );
                    // (the hole sits a little low, like a stroke of even width)
                    if inside(px, py, size) && !inside(px, py - stroke * 0.5, inner) {
                        n += 1
                    }
                }
            }
            cover[y * w + x] = n as f32 / 16.0;
        }
    }
    static FONT: std::sync::OnceLock<Option<fontdue::Font>> = std::sync::OnceLock::new();
    let font = FONT.get_or_init(|| {
        osm_assets::builtin()
            .iter()
            .find_map(|r| r.bytes("Aller_Lt").map(<[u8]>::to_vec))
            .and_then(|b| fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok())
    });
    if let Some(f) = font.as_ref() {
        let px = 36.0 * k;
        let glyphs: Vec<(fontdue::Metrics, Vec<u8>)> =
            "Lazer".chars().map(|c| f.rasterize(c, px)).collect();
        let width: f32 = glyphs.iter().map(|g| g.0.advance_width).sum();
        let (mut pen, base) = ((w as f32 - width) / 2.0, 115.0 * k);
        for (m, bmp) in &glyphs {
            let (gx, gy) = (
                (pen + m.xmin as f32).round() as i64,
                (base - m.ymin as f32 - m.height as f32).round() as i64,
            );
            for yy in 0..m.height {
                for xx in 0..m.width {
                    let (x, y) = (gx + xx as i64, gy + yy as i64);
                    if x < 0 || y < 0 || x >= w as i64 || y >= h as i64 {
                        continue;
                    }
                    let c = &mut cover[y as usize * w + x as usize];
                    *c = c.max(bmp[yy * m.width + xx] as f32 / 255.0);
                }
            }
            pen += m.advance_width;
        }
    }
    // the glow: the coverage blurred (three box passes ≈ a gaussian of σ 2.6 px at 132 px), at 0.55
    let mut glow = cover.clone();
    let r = ((2.6 * k) * 3f32.sqrt()).round().max(1.0) as i64;
    for _ in 0..3 {
        for pass in 0..2 {
            let src = glow.clone();
            for y in 0..h as i64 {
                for x in 0..w as i64 {
                    let (mut sum, mut n) = (0.0, 0);
                    for d in -r..=r {
                        let (xx, yy) = if pass == 0 { (x + d, y) } else { (x, y + d) };
                        if xx >= 0 && yy >= 0 && xx < w as i64 && yy < h as i64 {
                            sum += src[yy as usize * w + xx as usize];
                            n += 1
                        }
                    }
                    glow[y as usize * w + x as usize] = sum / n as f32;
                }
            }
        }
    }
    for i in 0..w * h {
        let a = (glow[i] * 0.55).max(cover[i]).min(1.0);
        // on the tile: over its colours; alone: white at that alpha
        if src.is_none() {
            out[i * 4..i * 4 + 4].copy_from_slice(&[255, 255, 255, (a * 255.0).round() as u8]);
            continue;
        }
        if out[i * 4 + 3] < 250 {
            continue;
        }
        for c in 0..3 {
            out[i * 4 + c] = (out[i * 4 + c] as f32 * (1.0 - a) + 255.0 * a).round() as u8
        }
    }
    Image {
        w: w as u32,
        h: h as u32,
        rgba: out,
    }
}

/// `src` scaled to fit `w` × `h` (bilinear), centred on transparency.
fn fit(src: &Image, w: u32, h: u32) -> Image {
    let k = (w as f32 / src.w as f32).min(h as f32 / src.h as f32);
    let (dw, dh) = (
        (src.w as f32 * k).round().max(1.0),
        (src.h as f32 * k).round().max(1.0),
    );
    let (ox, oy) = ((w as f32 - dw) / 2.0, (h as f32 - dh) / 2.0);
    let px = |x: i64, y: i64, c: usize| {
        src.rgba[((y.clamp(0, src.h as i64 - 1) as usize) * src.w as usize
            + x.clamp(0, src.w as i64 - 1) as usize)
            * 4
            + c] as f32
    };
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let (fx, fy) = (
                (x as f32 + 0.5 - ox) / k - 0.5,
                (y as f32 + 0.5 - oy) / k - 0.5,
            );
            if fx < -0.5 || fy < -0.5 || fx > src.w as f32 - 0.5 || fy > src.h as f32 - 0.5 {
                continue;
            }
            let (x0, y0) = (fx.floor() as i64, fy.floor() as i64);
            let (tx, ty) = (fx - fx.floor(), fy - fy.floor());
            for c in 0..4 {
                let v = px(x0, y0, c) * (1.0 - tx) * (1.0 - ty)
                    + px(x0 + 1, y0, c) * tx * (1.0 - ty)
                    + px(x0, y0 + 1, c) * (1.0 - tx) * ty
                    + px(x0 + 1, y0 + 1, c) * tx * ty;
                rgba[((y * w + x) * 4) as usize + c] = v.round() as u8;
            }
        }
    }
    Image { w, h, rgba }
}

/// A rounded badge `w` × `h` coloured from `text` (a hue of its hash), darker rim, `text` in bold white centred on it.
fn badge(text: &str, w: u32, h: u32) -> Image {
    let hash = text
        .bytes()
        .fold(2166136261u32, |a, b| (a ^ b as u32).wrapping_mul(16777619));
    let hue = (hash % 360) as f32;
    let rgb = |l: f32| {
        let c = 0.55 * l;
        let x = c * (1.0 - ((hue / 60.0) % 2.0 - 1.0).abs());
        let m = l - c / 2.0;
        let (r, g, b) = match (hue / 60.0) as u32 {
            0 => (c, x, 0.0),
            1 => (x, c, 0.0),
            2 => (0.0, c, x),
            3 => (0.0, x, c),
            4 => (x, 0.0, c),
            _ => (c, 0.0, x),
        };
        [r + m, g + m, b + m]
    };
    let (fill, rim) = (rgb(0.55), rgb(0.3));
    // (the skin's icons fill most of their image)
    let (bw, bh) = (w as f32 * 0.86, h as f32 * 0.82);
    let (x0, y0) = ((w as f32 - bw) / 2.0, (h as f32 - bh) / 2.0);
    let (rad, border) = (bh * 0.2, (h as f32 / 30.0).max(1.0));
    let mut acc = vec![[0f32; 4]; (w * h) as usize];
    for y in 0..h {
        for x in 0..w {
            let (px, py) = (
                x as f32 + 0.5 - x0 - bw / 2.0,
                y as f32 + 0.5 - y0 - bh / 2.0,
            );
            let (qx, qy) = (px.abs() - (bw / 2.0 - rad), py.abs() - (bh / 2.0 - rad));
            let d = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - rad;
            let a = (0.5 - d).clamp(0.0, 1.0);
            if a <= 0.0 {
                continue;
            }
            let inner = (0.5 - (d + border)).clamp(0.0, 1.0);
            let c: Vec<f32> = (0..3)
                .map(|i| fill[i] * inner + rim[i] * (1.0 - inner))
                .collect();
            acc[(y * w + x) as usize] = [c[0], c[1], c[2], a];
        }
    }
    static FONT: std::sync::OnceLock<Option<fontdue::Font>> = std::sync::OnceLock::new();
    let font = FONT.get_or_init(|| {
        osm_assets::builtin()
            .iter()
            .find_map(|r| r.bytes("Aller_Bd").map(<[u8]>::to_vec))
            .and_then(|b| fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok())
    });
    if let Some(t) = font.as_ref().and_then(|f| {
        wrapped_text(
            f,
            text,
            bh * if text.chars().count() > 2 { 0.36 } else { 0.46 },
            None,
        )
    }) {
        let (tx, ty) = (
            ((w as f32 - t.w as f32) / 2.0).round() as i64,
            ((h as f32 - t.h as f32) / 2.0).round() as i64,
        );
        for y in 0..t.h as i64 {
            for x in 0..t.w as i64 {
                let (dx, dy) = (x + tx, y + ty);
                if dx < 0 || dy < 0 || dx >= w as i64 || dy >= h as i64 {
                    continue;
                }
                let a = t.rgba[((y * t.w as i64 + x) * 4 + 3) as usize] as f32 / 255.0;
                let p = &mut acc[(dy as u32 * w + dx as u32) as usize];
                for c in 0..3 {
                    p[c] = p[c] * (1.0 - a) + a
                }
                p[3] = p[3].max(a);
            }
        }
    }
    Image {
        w,
        h,
        rgba: acc
            .iter()
            .flat_map(|p| {
                [
                    (p[0] * 255.0).round() as u8,
                    (p[1] * 255.0).round() as u8,
                    (p[2] * 255.0).round() as u8,
                    (p[3] * 255.0).round() as u8,
                ]
            })
            .collect(),
    }
}

/// One frame of input: mouse in window px, buttons (1 left, 2 right), the first key pressed (XNA name), Shift held.
pub struct In {
    pub mouse: (f32, f32),
    pub buttons: i32,
    pub key: Option<&'static str>,
    pub shift: bool,
}

const OPTS: [(&str, [u8; 3]); 2] = [
    ("ModSelection_Reset", [255, 69, 0]),
    ("General_Close", [128, 128, 128]),
];

pub struct ModSelect {
    /// opened at; closed at with the clicked option (fading out)
    open: Option<f64>,
    closed: Option<(f64, Option<usize>)>,
    slots: Vec<Slot>,
    lighting: Option<Sp>,
    caps: Option<(Sp, Sp, Sp)>,
    /// multiplier text colour (r, g, b)
    mult: [Tw; 3],
    /// per option: (hovered, since), flash start
    hover: [(bool, f64); 2],
    flash: [f64; 2],
    hover_slot: Option<usize>,
    prev_buttons: i32,
    /// option under a press waiting for its release, and the press point (virtual)
    pressed: Option<(usize, (f32, f32))>,
    regular: Option<fontdue::Font>,
    light: Option<fontdue::Font>,
    awesome: Option<fontdue::Font>,
    text: HashMap<(String, u32), Arc<Image>>,
    /// title text; (window size, its image) for the last size drawn
    title: String,
    title_img: Option<((usize, usize), Option<Arc<Image>>)>,
    /// the play mode the slots are for, and (for mania) the selected map's (native, own key count)
    mode: i32,
    pub mania_map: Option<(bool, usize)>,
    /// which mods the dialog offers (stable's `ModSelectionType`: 1 base, 2 the match's host, 4 solo, 8 free mods; song select 15)
    kind: u8,
    /// every slot icon's texture by mod
    icons: Vec<(i32, Option<Sp>)>,
    /// the Double Time / Nightcore and Half Time rates the speed slider shows and sets (None: no slider, stable's dialog)
    pub rates: Option<(f64, f64)>,
    /// the speed slider is being dragged; its nub's last move (from fraction, start); its nub sprite
    speed_drag: bool,
    speed_nub: (f32, f64),
    nub: Option<Sp>,
    /// the add-ons' mods (osmium's own), and the switches flipped here for the game to save (cfg key, on)
    addon: Vec<AddonSlot>,
    addon_toggles: Vec<(String, bool)>,
    /// how high the bottom bar in front of NXUI's panel is (virtual units; 0: none)
    nxui_bar: f32,
    /// NXUI's "+" was clicked: the game opens Options at the add-ons
    nxui_addons: bool,
}

#[path = "extras/modselect.rs"]
mod extras;
#[path = "extras/nxui/modselect.rs"]
mod nxui;
pub(crate) use extras::addon_icon;
use extras::speed_kind;
use nxui::NXUI_MORE;
/// the options panel's pink (stable's slider colour)
const SPEED_PINK: [u8; 3] = [236, 117, 140];

impl ModSelect {
    fn sprites(
        skin: &SkinLookup,
    ) -> (
        Vec<(i32, Option<Sp>)>,
        Option<Sp>,
        Option<(Sp, Sp, Sp)>,
        Option<Sp>,
    ) {
        let get = |n: &str| {
            skin.find(n).map(|f| Sp {
                img: Arc::new(f.img),
                scale: f.scale,
            })
        };
        let icons = SLOTS
            .iter()
            .chain(SLOTS_MANIA.iter())
            .flat_map(|s| s.2.iter().copied())
            .map(|m| {
                (
                    m,
                    crate::ranking::MODS
                        .iter()
                        .find(|x| x.0 == m)
                        .and_then(|x| get(&format!("selection-mod-{}", x.1))),
                )
            })
            .collect::<Vec<_>>();
        // (the Lazer mod has no icon of stable's: one made to sit with the skin's)
        let icons = icons
            .into_iter()
            .map(|(m, sp)| (m, if m == LAZER { lazer_icon(skin) } else { sp }))
            .collect();
        // the glow is always the built-in one: a skin's `lighting` (hit lighting) doesn't replace it
        let lighting = skin
            .find_in("lighting", osm_assets::Source::Builtin)
            .map(|f| Sp {
                img: Arc::new(f.img),
                scale: f.scale,
            });
        (icons, lighting, button_caps(skin), get("circle-empty"))
    }
    /// The skin changed: its sprites, keeping the selection and the animations.
    pub fn reskin(&mut self, skin: &SkinLookup) {
        (self.icons, self.lighting, self.caps, self.nub) = Self::sprites(skin);
        for i in self.slots.iter_mut().flat_map(|s| &mut s.icons) {
            i.sp = self
                .icons
                .iter()
                .find(|x| x.0 == i.m)
                .and_then(|x| x.1.clone())
        }
        if !self.addon.is_empty() {
            self.load_addon_mods(f64::MIN)
        }
    }

    /// The add-ons' mods as icons (none with LEGACY=1), selected as they are now (animated from rest at `now`).
    fn load_addon_mods(&mut self, now: f64) {
        let like = self
            .icons
            .iter()
            .find(|i| i.0 == HR)
            .and_then(|i| i.1.clone());
        self.addon = if crate::extras::addons::supported() {
            crate::extras::addons::mods()
        } else {
            vec![]
        }
        .into_iter()
        .map(|m| {
            let mut s = AddonSlot {
                sp: like.as_ref().map(|l| addon_icon(&m, l)),
                key: m.key,
                name: format!("{} ({})", m.name, m.acronym),
                description: m.description,
                on: false,
                scale: Tw::at(1.0),
                rot: Tw::at(0.0),
                light: Tw::at(0.0),
            };
            s.set(now, m.on);
            s
        })
        .collect();
        if crate::extras::nxui::on() && crate::extras::addons::supported() {
            self.addon.push(Self::nxui_more())
        }
    }

    /// The add-on mods switched here since the last call: (cfg key, on), for the game to save.
    pub fn take_addon_toggles(&mut self) -> Vec<(String, bool)> {
        std::mem::take(&mut self.addon_toggles)
    }

    /// How far the add-on rows move the options and the slider down (units).
    fn addon_shift(&self) -> f32 {
        match self.addon.len().div_ceil(ADDON_COLS) {
            0 => 0.0,
            n => 25.0 + ADDON_ROW * (n - 1) as f32,
        }
    }

    /// The add-on rows' (icons a row, icon scale, first row's y under `y0`, row height).
    fn addon_grid() -> (usize, f32, f32, f32) {
        if crate::extras::nxui::on() {
            Self::NXUI_ADDON_GRID
        } else {
            (ADDON_COLS, ADDON_SCALE, ADDON_Y, ADDON_ROW)
        }
    }

    fn addon_centre(i: usize, y0: f32) -> (f32, f32) {
        let (cols, scale, y, row) = Self::addon_grid();
        (
            icons_x() + 66.0 * scale * (i % cols) as f32,
            y0 + y + row * (i / cols) as f32,
        )
    }

    /// Switch add-on mod `i` (`on`), with the slot's sound.
    fn toggle_addon(&mut self, now: f64, i: usize, on: bool, sounds: &mut Vec<&'static str>) {
        let s = &mut self.addon[i];
        if s.on == on {
            return;
        }
        s.set(now, on);
        self.addon_toggles.push((s.key.clone(), on));
        sounds.push(if on { "check-on" } else { "check-off" });
    }
    pub fn new(skin: &SkinLookup, res: &[&Resources]) -> Self {
        let font = |n: &str| {
            res.iter()
                .find_map(|r| r.bytes(n))
                .and_then(|b| fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok())
        };
        let (icons, lighting, caps, nub) = Self::sprites(skin);
        let mut s = Self {
            open: None,
            closed: None,
            nxui_bar: 0.0,
            nxui_addons: false,
            slots: vec![],
            lighting,
            caps,
            mult: [Tw::at(1.0); 3],
            hover: [(false, f64::MIN); 2],
            flash: [f64::MIN; 2],
            hover_slot: None,
            prev_buttons: 0,
            pressed: None,
            regular: font("Aller"),
            light: font("Aller_Lt"),
            awesome: font("FontAwesome"),
            text: HashMap::new(),
            title: String::new(),
            title_img: None,
            mode: -1,
            kind: 15,
            mania_map: None,
            icons,
            rates: None,
            speed_drag: false,
            speed_nub: (f32::NAN, 0.0),
            nub,
            addon: vec![],
            addon_toggles: vec![],
        };
        s.set_mode(0);
        s
    }

    /// The slots of play mode `mode` (stable builds the dialog for the current mode).
    fn set_mode(&mut self, mode: i32) {
        if mode == self.mode {
            return;
        }
        self.mode = mode;
        let tex = |m: i32| {
            self.icons
                .iter()
                .find(|i| i.0 == m)
                .and_then(|i| i.1.clone())
        };
        let kind = self.kind;
        // (no Lazer slot with LEGACY=1)
        self.slots = slots_for(mode)
            .iter()
            .filter(|s| s.2 != [LAZER] || crate::extras::enabled())
            .filter_map(|&(row, col, ms)| Some((row, col, offered(ms, kind)?)))
            .map(|(row, col, ms)| Slot {
                row,
                col,
                state: 0,
                light: Tw::at(0.0),
                icons: ms
                    .iter()
                    .map(|&m| Icon {
                        m,
                        sp: tex(m),
                        alpha: Tw::at(0.0),
                        scale: Tw::at(1.0),
                        rot: Tw::at(0.0),
                    })
                    .collect(),
            })
            .collect();
    }

    /// Open for a multiplayer match (stable's `ModSelection(type)`): `kind` 1 | 2 for the host | 8 with free mods.
    pub fn show_limited(
        &mut self,
        now: f64,
        mods: &mut i32,
        buttons: i32,
        title: String,
        mode: i32,
        kind: u8,
    ) {
        if kind != self.kind {
            (self.kind, self.mode) = (kind, -1)
        }
        self.set_mode(mode);
        self.mania_map = None;
        self.show(now, mods, buttons, title)
    }

    /// Open for play mode `mode` with every mod (song select; `mania_map`: the selected map's (native, own key count) for mania's multiplier).
    pub fn show_for(
        &mut self,
        now: f64,
        mods: &mut i32,
        buttons: i32,
        title: String,
        mode: i32,
        mania_map: Option<(bool, usize)>,
    ) {
        self.show_limited(now, mods, buttons, title, mode, 15);
        self.mania_map = mania_map;
        self.refresh(now, mods);
    }

    /// Open (`ShowDialog`; then shows the current mods). `title`: `ModSelection_Title`; `buttons`: the mouse buttons held now.
    pub fn show(&mut self, now: f64, mods: &mut i32, buttons: i32, title: String) {
        (self.title, self.title_img) = (title, None);
        (
            self.open,
            self.closed,
            self.hover,
            self.flash,
            self.hover_slot,
            self.prev_buttons,
            self.pressed,
        ) = (
            Some(now),
            None,
            [(false, f64::MIN); 2],
            [f64::MIN; 2],
            None,
            buttons,
            None,
        );
        for s in &mut self.slots {
            s.state = 0;
            s.light = Tw::at(0.0);
            for i in &mut s.icons {
                (i.alpha, i.scale, i.rot) = (Tw::at(0.0), Tw::at(1.0), Tw::at(0.0))
            }
        }
        self.mult = [Tw::at(1.0); 3];
        self.load_addon_mods(now);
        self.refresh(now, mods);
    }
    pub fn active(&self) -> bool {
        self.open.is_some() && self.closed.is_none()
    }

    /// Normalise the mods and put every slot on them, then the multiplier text.
    fn refresh(&mut self, now: f64, mods: &mut i32) {
        *mods = normalize_in(*mods, 0, self.mode);
        for b in (0..32).map(|i| 1i32 << i) {
            let Some(s) = self
                .slots
                .iter_mut()
                .find(|s| s.icons.iter().any(|i| i.m == b))
            else {
                continue;
            };
            let on = *mods & b != 0;
            // a slot keeps the mod it shows while that one is still on
            if !on && s.state != 0 && *mods & s.state != 0 {
                continue;
            }
            s.set(now, if on { b } else { 0 });
        }
        let c = self.mult_colour(*mods);
        let ms = if crate::extras::nxui::on() {
            120.0
        } else {
            400.0
        };
        for (t, c) in self.mult.iter_mut().zip(c) {
            t.go(now, c / 255.0, ms, false)
        }
    }

    /// in osu! mode (ScoreV2 uses its own table)
    pub fn multiplier(mods: i32) -> f64 {
        // (the Lazer mod: lazer's multipliers)
        if mods & LAZER != 0 {
            return osm_beatmap::judge::lazer::mod_multiplier(mods);
        }
        osm_beatmap::score::mod_multiplier(mods, mods & SCORE_V2 != 0)
    }

    /// The multiplier text's colour: green above 1, orange-red below.
    fn mult_colour(&self, mods: i32) -> [f32; 3] {
        let k = self.mode_multiplier(mods);
        if k > 1.0 {
            [173.0, 255.0, 47.0]
        } else if k < 1.0 {
            [255.0, 69.0, 0.0]
        } else {
            [255.0; 3]
        }
    }

    /// The multiplier shown for the dialog's mode: mania's ignores the score-increase mods and weighs the key count against the map's.
    fn mode_multiplier(&self, mods: i32) -> f64 {
        // catch: its own table (Hard Rock 1.12, Double Time 1.06; ScoreV2 counts neither, nor Hidden)
        if self.mode == 2 {
            return if mods & SCORE_V2 != 0 {
                osm_beatmap::catch::judge::mod_multiplier_v2(mods)
            } else {
                osm_beatmap::catch::judge::mod_multiplier(mods)
            };
        }
        // taiko: osu!'s table; ScoreV2 only leaves out No Fail
        if self.mode == 1 {
            return osm_beatmap::score::mod_multiplier(
                if mods & SCORE_V2 != 0 {
                    mods & !NF
                } else {
                    mods
                },
                false,
            );
        }
        if self.mode != 3 {
            return Self::multiplier(mods);
        }
        let (native, own) = self.mania_map.unwrap_or((true, 4));
        let m = mods & !osm_beatmap::mania::mods::SCORE_INCREASE;
        if mods & SCORE_V2 != 0 {
            osm_beatmap::mania::mod_multiplier_with(native, own, m & !NF)
        } else {
            osm_beatmap::mania::mod_multiplier_with(native, own, m)
        }
    }

    /// Slot `k` changed, write it into the mods.
    fn changed(&mut self, now: f64, k: usize, mods: &mut i32) {
        let s = &self.slots[k];
        for i in &s.icons {
            *mods &= !i.m
        }
        *mods |= s.state;
        *mods = normalize_in(*mods, s.state, self.mode);
        self.refresh(now, mods);
    }

    /// A mod key, the slot's state or first mod cycles, another of its mods is picked.
    fn toggle(&mut self, now: f64, m: i32, mods: &mut i32, sounds: &mut Vec<&'static str>) {
        let Some(k) = self
            .slots
            .iter()
            .position(|s| s.icons.iter().any(|i| i.m == m))
        else {
            return;
        };
        let s = &mut self.slots[k];
        let changed = if s.state == m || s.icons[0].m == m {
            s.cycle(now, false)
        } else {
            s.set(now, m)
        };
        if changed {
            sounds.push(if s.state != 0 {
                "check-on"
            } else {
                "check-off"
            })
        }
        self.changed(now, k, mods);
    }

    fn close(&mut self, now: f64, clicked: Option<usize>) {
        self.closed = Some((now, clicked))
    }

    /// Layout: (top, first row's y) in virtual units.
    fn rows(&mut self, size: (usize, usize)) -> (f32, f32) {
        let title = self
            .title_image(size)
            .map_or(0.0, |i| i.h as f32 / (size.1 as f32 / 480.0));
        let top = title + 2.0 + 50.0;
        (top, top + 35.0)
    }

    /// The slot under the mouse (virtual): its shown icon's box at its current scale.
    /// (Past the slots: the add-on mods, `slots.len() + i`.)
    fn slot_at(&self, now: f64, m: (f32, f32), y0: f32) -> Option<usize> {
        let over = |sp: &Sp, scale: f32, c: (f32, f32)| {
            let k = 0.625 * scale / sp.scale as f32;
            (m.0 - c.0).abs() <= sp.img.w as f32 * k / 2.0
                && (m.1 - c.1).abs() <= sp.img.h as f32 * k / 2.0
        };
        self.slots
            .iter()
            .position(|s| {
                let i = s.shown();
                i.sp.as_ref()
                    .is_some_and(|sp| over(sp, i.scale.get(now), s.centre(y0)))
            })
            .or_else(|| {
                self.addon
                    .iter()
                    .enumerate()
                    .position(|(k, a)| {
                        a.sp.as_ref().is_some_and(|sp| {
                            over(
                                sp,
                                a.scale.get(now) * Self::addon_grid().1,
                                Self::addon_centre(k, y0),
                            )
                        })
                    })
                    .map(|k| self.slots.len() + k)
            })
    }

    /// The `sliderbar` sound's pitch: 1 + 0.2 × the slider's position (stable's sliders).
    pub fn slider_pitch(&self, mods: i32) -> f32 {
        1.0 + 0.2 * self.speed_frac(mods).unwrap_or(0.0)
    }

    /// One frame; returns the sounds to play. `mods` is ModManager's current mods.
    pub fn update(
        &mut self,
        now: f64,
        i: &In,
        (w, h): (usize, usize),
        binds: &Bindings,
        mods: &mut i32,
    ) -> Vec<&'static str> {
        let mut sounds = vec![];
        if self.closed.is_some_and(|(t, _)| now - t >= 600.0) {
            self.open = None;
            self.closed = None
        }
        let (press, release) = (
            i.buttons & !self.prev_buttons,
            self.prev_buttons & !i.buttons,
        );
        self.prev_buttons = i.buttons;
        if !self.active() {
            return sounds;
        }
        let r = h as f32 / 480.0;
        // (NXUI: the contents sit in a panel sliding up from the bottom)
        let dy = self.nxui_dy(now, (w, h)).unwrap_or(0.0);
        let m = (i.mouse.0 / r, i.mouse.1 / r - dy);
        let (_, y0) = self.rows((w, h));
        let opt_y = y0 + 180.0 + self.addon_shift();
        let at = self.open.unwrap();
        let vw = w as f32 / r;
        if crate::extras::nxui::on() && self.nxui_click_outside(press, m.1, now) {
            return sounds;
        }
        let mut hit = None;
        for k in 0..2 {
            let (x, y, bw, bh) = self.nxui_option(k, y0).unwrap_or((
                crate::half_width_scaled(vw) - 230.0 + dx(k, at, now),
                opt_y + 50.0 * k as f32,
                460.0,
                40.0,
            ));
            let hov = m.0 >= x && m.0 < x + bw && m.1 >= y && m.1 < y + bh;
            if hov != self.hover[k].0 {
                self.hover[k] = (hov, now);
                if hov {
                    sounds.push("click-short")
                }
            }
            if hov {
                hit = Some(k)
            }
        }
        let slot = self.slot_at(now, m, y0);
        if slot != self.hover_slot {
            self.hover_slot = slot;
            if slot.is_some() {
                sounds.push("click-short")
            }
        }
        self.nxui_recolour(now, *mods);
        if self.speed_input(now, i, m, y0, vw, h, press, *mods, &mut sounds) {
            return sounds;
        }
        let digit = match i.key {
            Some("D1") => Some(0),
            Some("D2") => Some(1),
            _ => None,
        };
        // the options are pDialog pButtons: click on release within 10 units of the press
        if press & 3 != 0 {
            self.pressed = hit.map(|k| (k, m));
            if hit.is_some() {
                crate::click::landed()
            }
        }
        let released = if release & 3 != 0 {
            self.pressed
                .take()
                .filter(|&(_, p)| (p.0 - m.0).hypot(p.1 - m.1) < 10.0)
                .map(|(k, _)| k)
        } else {
            None
        };
        let pick = released.or(digit);
        if let Some(k) = pick {
            sounds.push("!click-short-confirm");
            if k == NXUI_MORE {
                self.nxui_addons = true;
                self.close(now, None);
                return sounds;
            }
            self.flash[k] = now;
            if k == 0 {
                *mods = 0;
                self.refresh(now, mods);
                for i in 0..self.addon.len() {
                    self.toggle_addon(now, i, false, &mut vec![])
                }
            } else {
                self.close(now, Some(k))
            }
            return sounds;
        }
        if let (Some(k), true) = (slot.filter(|&k| k >= self.slots.len()), press & 3 != 0) {
            let i = k - self.slots.len();
            // (NXUI's "+" acts on release like the options, so Options doesn't open under a held button)
            if self.addon[i].key.is_empty() {
                self.pressed = Some((NXUI_MORE, m));
                crate::click::landed()
            } else {
                self.toggle_addon(now, i, !self.addon[i].on, &mut sounds)
            }
        } else if let (Some(k), true) = (slot, press & 3 != 0) {
            let s = &mut self.slots[k];
            // either button clicks (NOTES "Right mouse button clicks UI too"); backwards while the right one is held
            if s.cycle(now, i.buttons & 2 != 0) {
                sounds.push(if s.state != 0 {
                    "check-on"
                } else {
                    "check-off"
                })
            }
            self.changed(now, k, mods);
        }
        match i.key {
            Some("F1" | "Enter" | "Escape") => self.close(now, None),
            Some(k) => {
                let mm = key_mod(binds, k, i.shift, self.mode);
                if mm != 0 {
                    self.toggle(now, mm, mods, &mut sounds)
                }
                // (N: osmium's Lazer mod, where it has a slot: osu! mode, not with LEGACY=1)
                else if k == "N" {
                    self.toggle(now, LAZER, mods, &mut sounds)
                } else if self.mode == 3 {
                    // mania: 0 turns the key mod off, 3-9 pick a key count
                    let digit = k.strip_prefix('D').and_then(|d| d.parse::<usize>().ok());
                    let slot = self
                        .slots
                        .iter()
                        .position(|s| s.icons.iter().any(|i| i.m == KEYS[0]));
                    match (digit, slot) {
                        (Some(0), Some(sl)) => {
                            if self.slots[sl].set(now, 0) {
                                sounds.push("check-off");
                                self.changed(now, sl, mods)
                            }
                        }
                        (Some(n @ 3..=9), Some(sl)) => {
                            let m = [
                                KEYS[8], KEYS[0], KEYS[1], KEYS[2], KEYS[3], KEYS[4], KEYS[5],
                            ][n - 3];
                            if *mods & m == 0 && self.slots[sl].set(now, m) {
                                sounds.push("check-on");
                                self.changed(now, sl, mods)
                            }
                        }
                        _ => {}
                    }
                }
            }
            None => {}
        }
        sounds
    }

    /// The hovered icon's tooltip (`ModSelection_Mod_<Mod>`, `\n` as a line break); Cinema has none.
    pub fn tooltip(&self, loc: &HashMap<String, String>) -> Option<String> {
        if !self.active() {
            return None;
        }
        let k = self.hover_slot?;
        if let Some(a) = k
            .checked_sub(self.slots.len())
            .and_then(|i| self.addon.get(i))
        {
            return Some(if a.description.is_empty() {
                a.name.clone()
            } else {
                format!("{}\n{}", a.name, a.description)
            });
        }
        let m = self.slots[k].shown().m;
        let name = [
            (EZ, "Easy"),
            (NF, "NoFail"),
            (HT, "HalfTime"),
            (HR, "HardRock"),
            (SD, "SuddenDeath"),
            (PF, "Perfect"),
            (DT, "DoubleTime"),
            (NC, "Nightcore"),
            (HD, "Hidden"),
            (FL, "Flashlight"),
            (RX, "Relax"),
            (AP, "Relax2"),
            (SO, "SpunOut"),
            (AUTO, "Autoplay"),
            (SCORE_V2, "ScoreV2"),
            (FI, "FadeIn"),
            (COOP, "KeyCoop"),
            (MIRROR, "Mirror"),
            (RANDOM, "Random"),
            (KEYS[0], "Key4"),
        ]
        .iter()
        .find(|x| x.0 == m);
        // (osmium's own mod: its text isn't in stable's tables)
        if m == LAZER {
            return Some("Play with osu!(lazer)'s gameplay.\n** UNRANKED **".into());
        }
        let name = name?.1;
        // a mode's own text first (`_OsuMania`, …), else the general one
        let own = [(1, "Taiko"), (2, "CatchTheBeat"), (3, "OsuMania")]
            .iter()
            .find(|x| x.0 == self.mode)
            .and_then(|x| loc.get(&format!("ModSelection_Mod_{name}_{}", x.1)));
        own.or_else(|| loc.get(&format!("ModSelection_Mod_{name}")))
            .map(|s| s.replace("\\n", "\n"))
    }

    /// Text at stable size `size` (pt = size·H/768, Aller Light from 20 pt), shadowed (effect 1), wrapped at `max` px; cached.
    fn img(&mut self, s: &str, size: f32, h: usize, max: Option<f32>) -> Option<Arc<Image>> {
        self.img_face(s, size, h, max, false)
    }
    /// `button`: a button's label, Aller at any size (other text turns to Aller Light from 20 pt).
    fn img_face(
        &mut self,
        s: &str,
        size: f32,
        h: usize,
        max: Option<f32>,
        button: bool,
    ) -> Option<Arc<Image>> {
        let pt = size * h as f32 / 768.0;
        let key = (s.to_string(), (pt * 16.0) as u32 | (button as u32) << 31);
        if let Some(i) = self.text.get(&key) {
            return Some(i.clone());
        }
        let f = if s.chars().all(|c| ('\u{f000}'..='\u{f2ff}').contains(&c)) {
            &self.awesome
        } else if pt < 20.0 || button {
            &self.regular
        } else {
            &self.light
        };
        let i = Arc::new(shadowed(
            &wrapped_text(f.as_ref()?, s, pt * 4.0 / 3.0, max)?,
            pt,
        ));
        self.text.insert(key, i.clone());
        Some(i)
    }

    /// pDialog's title: 24 (NXUI: just "Mods", 20), wrapped to the width − 2 units
    fn title_image(&mut self, (w, h): (usize, usize)) -> Option<Arc<Image>> {
        if let Some((sz, i)) = &self.title_img {
            if *sz == (w, h) {
                return i.clone();
            }
        }
        let i = if self.title.is_empty() {
            None
        } else if crate::extras::nxui::on() {
            self.img("Mods", 20.0, h, None)
        } else {
            self.img(
                &self.title.clone(),
                24.0,
                h,
                Some(w as f32 - 4.0 * h as f32 / 480.0),
            )
        };
        self.title_img = Some(((w, h), i.clone()));
        i
    }

    pub fn draw(&mut self, cv: &mut Canvas, now: f64, loc: &HashMap<String, String>, mods: i32) {
        let Some(at) = self.open.filter(|_| !self.nxui_gone(now)) else {
            return;
        };
        let (w, h) = (cv.w as f32, cv.h as f32);
        let r = h / 480.0;
        let vw = w / r;
        let closed = self.closed;
        let close_k = |clicked: Option<usize>| match closed {
            None => 1.0,
            Some((t, c)) => {
                1.0 - prog(
                    now,
                    t,
                    if clicked.is_some() && clicked == c {
                        600.0
                    } else {
                        120.0
                    },
                )
            }
        };
        let base = prog(now, at, 300.0) * close_k(None);
        let l = |k: &str| loc.get(k).cloned().unwrap_or_else(|| k.to_string());
        let cursor = cv.cmds.split_off(cv.cursor.unwrap_or(cv.cmds.len()));
        let quad =
            |cv: &mut Canvas, img: &Arc<Image>, x: f32, y: f32, tint: [f32; 3], alpha: f32| {
                if alpha > 0.0 {
                    cv.cmds.push(Cmd::Sprite {
                        img: img.clone(),
                        cx: x.round() + img.w as f32 / 2.0,
                        cy: y.round() + img.h as f32 / 2.0,
                        w: img.w as f32,
                        h: img.h as f32,
                        ang: 0.0,
                        uv: [0.0, 0.0, 1.0, 1.0],
                        tint,
                        alpha,
                        additive: false,
                    })
                }
            };
        // (NXUI: a panel sliding up from the bottom instead of the screen darkened; the contents drawn into it, moved down below)
        // (song select's bottom bar goes back over it)
        let bar = if crate::extras::nxui::on() {
            self.nxui_take_bar(cv)
        } else {
            vec![]
        };
        let dy = self.nxui_dy(now, (cv.w, cv.h));
        match dy {
            Some(top) => self.nxui_panel(cv, top, now),
            None => cv.rect(0.0, 0.0, w, h, [0.0; 3], 240.0 / 255.0 * base, false),
        }
        let contents = cv.cmds.len();
        if let Some(t) = self.title_image((cv.w, cv.h)) {
            let (x, y) = if dy.is_some() {
                (17.5, 10.0)
            } else {
                (2.0, 2.0)
            };
            quad(cv, &t, x * r, y * r, [1.0; 3], base)
        }
        let (top, y0) = self.rows((cv.w, cv.h));
        let mult = format!("Score Multiplier: {:.2}x", self.mode_multiplier(mods));
        // (NXUI: the label small above the number)
        let mult = match mult.split_once(": ").filter(|_| dy.is_some()) {
            Some((label, n)) => {
                if let Some(t) = self.img(label, 14.0, cv.h, None) {
                    quad(
                        cv,
                        &t,
                        vw / 2.0 * r - t.w as f32 / 2.0,
                        (top - 41.0) * r - t.h as f32 / 2.0,
                        [1.0; 3],
                        base,
                    )
                }
                n.to_string()
            }
            None => mult,
        };
        if let Some(t) = self.img(&mult, 30.0, cv.h, None) {
            let c = self.mult.map(|t| t.get(now));
            quad(
                cv,
                &t,
                vw / 2.0 * r - t.w as f32 / 2.0,
                (top - 20.0) * r - t.h as f32 / 2.0,
                c,
                base,
            );
        }
        for (row, (k, c)) in [
            ("ModSelection_Reduction", [50.0, 205.0, 50.0]),
            ("ModSelection_Increase", [255.0, 69.0, 0.0]),
            ("ModSelection_Special", [255.0; 3]),
        ]
        .into_iter()
        .enumerate()
        {
            // (NXUI: no row labels)
            if dy.is_some() {
                break;
            }
            if let Some(t) = self.img(&l(k), 24.0, cv.h, None) {
                quad(
                    cv,
                    &t,
                    20.0 * r,
                    (y0 + 60.0 * row as f32 - 13.0) * r,
                    c.map(|v| v / 255.0),
                    base,
                )
            }
        }
        if !self.addon.is_empty() && dy.is_none() {
            if let Some(t) = self.img("Add-ons", 20.0, cv.h, None) {
                quad(
                    cv,
                    &t,
                    20.0 * r,
                    (y0 + ADDON_Y - 11.0) * r,
                    [1.0, 102.0 / 255.0, 170.0 / 255.0],
                    base,
                )
            }
        }
        let shift = self.addon_shift();
        for (k, (key, colour)) in OPTS.iter().enumerate() {
            let a = ease_out(prog(now, at + 60.0 * k as f64, 800.0)) * close_k(Some(k));
            if a <= 0.0 {
                continue;
            }
            // (NXUI: small icon buttons on the score multiplier's line)
            let (x, y, bw, bh) = self.nxui_option(k, y0).unwrap_or((
                crate::half_width_scaled(vw) - 230.0 + dx(k, at, now),
                y0 + 180.0 + shift + 50.0 * k as f32,
                460.0,
                40.0,
            ));
            if let Some(caps) = &self.caps {
                draw_button_sized(
                    cv,
                    caps,
                    x,
                    y,
                    bw,
                    bh,
                    button_tint(*colour, self.hover[k], self.flash[k], now),
                    a,
                    r,
                )
            }
            let label = match dy {
                Some(_) => Self::NXUI_ICONS[k].to_string(),
                None => format!("{}. {}", k + 1, l(key)),
            };
            let size = if dy.is_some() {
                24.0
            } else {
                14.0 * 40.0 / 18.0
            };
            if let Some(t) = self.img_face(&label, size, cv.h, None, true) {
                // (NXUI: the icon centred by its own ink, not the text line's box)
                let (cx, cy) = if dy.is_some() {
                    Self::nxui_ink_centre(&t)
                } else {
                    (t.w as f32 / 2.0, t.h as f32 / 2.0)
                };
                quad(
                    cv,
                    &t,
                    (x + bw / 2.0) * r - cx,
                    (y + bh / 2.0) * r - cy,
                    [1.0; 3],
                    a,
                );
            }
        }
        // the speed slider, as stable's options sliders: label, line pink up to the nub and pink at half alpha after it, the nub
        if let (Some(kind), Some(rates)) = (speed_kind(mods), self.rates) {
            let v = [rates.0, rates.1][kind];
            let label = Self::speed_label(mods, v);
            let (x, cy, bw) = self.speed_bar(y0, vw, cv.h, &label);
            let a = base;
            if let Some(t) = self.img(&label, 12.0, cv.h, None) {
                // (NXUI: over the line's left end)
                let (lx, ly) = if dy.is_some() {
                    (x * r, cy - 16.0)
                } else {
                    ((x - 5.0) * r - t.w as f32, cy)
                };
                quad(cv, &t, lx, ly * r - t.h as f32 / 2.0, [1.0; 3], a)
            }
            let frac = self.speed_frac(mods).unwrap_or(0.0);
            // the nub moves over 100 ms (ease out)
            let (from, t0) = self.speed_nub;
            let f = if from.is_nan() {
                frac
            } else {
                from + (frac - from) * ease_out(prog(now, t0, 100.0))
            };
            let nx = x + bw * f;
            let nw = self
                .nub
                .as_ref()
                .map_or(10.0, |n| n.img.w as f32 * 0.625 / n.scale as f32);
            let pink = SPEED_PINK.map(f32::from);
            cv.rect(
                x * r,
                cy * r,
                (nx - nw / 2.0).max(x) * r,
                (cy + 0.94) * r,
                pink,
                a,
                false,
            );
            cv.rect(
                (nx + nw / 2.0).min(x + bw) * r,
                cy * r,
                (x + bw) * r,
                (cy + 0.94) * r,
                pink,
                0.5 * a,
                false,
            );
            if let Some(n) = &self.nub {
                let (w, hh) = (nw * r, n.img.h as f32 * 0.625 / n.scale as f32 * r);
                cv.cmds.push(Cmd::Sprite {
                    img: n.img.clone(),
                    cx: nx * r,
                    cy: cy * r,
                    w,
                    h: hh,
                    ang: 0.0,
                    uv: [0.0, 0.0, 1.0, 1.0],
                    tint: SPEED_PINK.map(|c| c as f32 / 255.0),
                    alpha: a,
                    additive: false,
                });
            }
            // (the options panel's warning colour)
            let warning = if dy.is_some() {
                "Plays at a speed other than 1.50x / 0.75x\nwill not be submitted or saved."
            } else {
                "Plays at a speed other than 1.50x / 0.75x will not be submitted or saved."
            };
            if let Some(t) = self
                .img(warning, 12.0, cv.h, None)
                .filter(|_| v != [1.5, 0.75][kind])
            {
                quad(
                    cv,
                    &t,
                    if dy.is_some() {
                        x * r
                    } else {
                        vw / 2.0 * r - t.w as f32 / 2.0
                    },
                    (cy + 14.0) * r,
                    [1.0, 198.0 / 255.0, 23.0 / 255.0],
                    a,
                )
            }
        }
        // icons (depth 0.94), then the lights over them (0.99, additive); the close fades them out from where they are
        let k = close_k(None);
        for light in [false, true] {
            for s in &self.slots {
                let (cx, cy) = s.centre(y0);
                let (sp, a, sc, rot, tint) = if light {
                    let Some(sp) = &self.lighting else { continue };
                    (
                        sp,
                        s.light.get(now),
                        1.0,
                        0.0,
                        [135.0 / 255.0, 206.0 / 255.0, 235.0 / 255.0],
                    )
                } else {
                    let i = s.shown();
                    let Some(sp) = &i.sp else { continue };
                    // the icon fading out after a cycle is drawn under the shown one
                    for o in s.icons.iter().filter(|o| o.m != i.m) {
                        if let Some(osp) = &o.sp {
                            icon(
                                cv,
                                osp,
                                cx,
                                cy,
                                o.scale.get(now),
                                o.rot.get(now),
                                o.alpha.get(now) * k,
                                [1.0; 3],
                                false,
                                r,
                            )
                        }
                    }
                    (
                        sp,
                        i.alpha.get(now),
                        i.scale.get(now),
                        i.rot.get(now),
                        [1.0; 3],
                    )
                };
                icon(cv, sp, cx, cy, sc, rot, a * k, tint, light, r);
            }
            for (i, s) in self.addon.iter().enumerate() {
                let (cx, cy) = Self::addon_centre(i, y0);
                if light {
                    if let Some(sp) = &self.lighting {
                        icon(
                            cv,
                            sp,
                            cx,
                            cy,
                            Self::addon_grid().1,
                            0.0,
                            s.light.get(now) * k,
                            [135.0 / 255.0, 206.0 / 255.0, 235.0 / 255.0],
                            true,
                            r,
                        )
                    }
                }
                // (fading in over 100 ms with the dialog, like the slots' icons)
                else if let Some(sp) = &s.sp {
                    icon(
                        cv,
                        sp,
                        cx,
                        cy,
                        s.scale.get(now) * Self::addon_grid().1,
                        s.rot.get(now),
                        prog(now, at, 100.0) * k,
                        [1.0; 3],
                        false,
                        r,
                    )
                }
            }
        }
        if let Some(top) = dy {
            crate::draw::shift_from(cv, contents, (0.0, top * r))
        }
        cv.cmds.extend(bar);
        cv.cursor = Some(cv.cmds.len());
        cv.cmds.extend(cursor);
    }
}

/// pDialog's entry movement of option `k`: from x ± 40 (alternating, + first) over 800 ms OutBounce, 60·k ms late.
fn dx(k: usize, at: f64, now: f64) -> f32 {
    (if k.is_multiple_of(2) { 40.0 } else { -40.0 })
        * (1.0 - out_bounce(prog(now, at + 60.0 * k as f64, 800.0)))
}

#[allow(clippy::too_many_arguments)]
fn icon(
    cv: &mut Canvas,
    sp: &Sp,
    x: f32,
    y: f32,
    scale: f32,
    ang: f32,
    alpha: f32,
    tint: [f32; 3],
    additive: bool,
    r: f32,
) {
    if alpha <= 0.0 {
        return;
    }
    let k = 0.625 * scale / sp.scale as f32 * r;
    cv.cmds.push(Cmd::Sprite {
        img: sp.img.clone(),
        cx: x * r,
        cy: y * r,
        w: sp.img.w as f32 * k,
        h: sp.img.h as f32 * k,
        ang,
        uv: [0.0, 0.0, 1.0, 1.0],
        tint,
        alpha,
        additive,
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn multiplayer_mod_select_offers_like_stable() {
        // a player with free mods: no speed mods, Sudden Death without Perfect, no Auto / ScoreV2
        assert_eq!(super::offered(&[DT, NC], 9), None);
        assert_eq!(super::offered(&[SD, PF], 9), Some(&[SD][..]));
        assert_eq!(super::offered(&[AUTO, CINEMA], 11), None);
        assert_eq!(super::offered(&[HD], 9), Some(&[HD][..]));
        // the host: the speed mods too; song select: everything
        assert_eq!(super::offered(&[DT, NC], 3), Some(&[DT, NC][..]));
        assert_eq!(super::offered(&[SD, PF], 15), Some(&[SD, PF][..]));
    }

    /// The Lazer mod: osu! only, replaces ScoreV2 / Target Practice (and they it), shows as "LZ" (bit 31, past stable's mods).
    #[test]
    fn lazer_mod_conflicts() {
        assert_eq!(normalize_in(LAZER | SCORE_V2 | HD, LAZER, 0), LAZER | HD);
        assert_eq!(normalize_in(LAZER | TARGET, TARGET, 0), TARGET);
        assert_eq!(normalize_in(LAZER | HD, 0, 3), HD);
        assert_eq!(normalize_in(LAZER | DT, 0, 0), LAZER | DT);
        assert_eq!(format_mods(LAZER | HD, 0, true), "LZ,HD");
        assert!((ModSelect::multiplier(LAZER | HD) - 1.04).abs() < 1e-9);
        // lazer's conflicts: Relax with No Fail (either picked last), Autopilot still out
        assert_eq!(normalize_in(LAZER | NF | RX, RX, 0), LAZER | NF | RX);
        assert_eq!(normalize_in(LAZER | NF | RX, NF, 0), LAZER | NF | RX);
        assert_eq!(normalize_in(LAZER | RX | SD, 0, 0), LAZER | RX | SD);
        assert_eq!(normalize_in(LAZER | RX | AP, AP, 0), LAZER | AP);
        assert_eq!(normalize_in(LAZER | NF | SD, SD, 0), LAZER | SD);
        // (stable's stay)
        assert_eq!(normalize_in(NF | RX, RX, 0), RX);
    }

    use super::*;

    fn bare() -> ModSelect {
        let slots = SLOTS
            .iter()
            .map(|&(row, col, ms)| Slot {
                row,
                col,
                state: 0,
                light: Tw::at(0.0),
                icons: ms
                    .iter()
                    .map(|&m| Icon {
                        m,
                        sp: None,
                        alpha: Tw::at(0.0),
                        scale: Tw::at(1.0),
                        rot: Tw::at(0.0),
                    })
                    .collect(),
            })
            .collect();
        ModSelect {
            kind: 15,
            open: None,
            closed: None,
            nxui_bar: 0.0,
            nxui_addons: false,
            slots,
            lighting: None,
            caps: None,
            mult: [Tw::at(1.0); 3],
            hover: [(false, f64::MIN); 2],
            flash: [f64::MIN; 2],
            hover_slot: None,
            prev_buttons: 0,
            pressed: None,
            regular: None,
            light: None,
            awesome: None,
            text: HashMap::new(),
            title: String::new(),
            title_img: None,
            mode: 0,
            mania_map: None,
            icons: vec![],
            rates: None,
            speed_drag: false,
            speed_nub: (f32::NAN, 0.0),
            nub: None,
            addon: vec![],
            addon_toggles: vec![],
        }
    }

    #[test]
    fn reskin_swaps_the_slot_icons_and_keeps_the_selection() {
        let res = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        if b.is_empty() {
            return eprintln!("skip: no assets");
        }
        let dir = std::env::temp_dir().join(format!("osm-skin-mods-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("selection-mod-hardrock.png"),
            crate::screenshot::encode(&[255, 0, 0, 0, 255, 0], 2, 1, false).unwrap(),
        )
        .unwrap();
        let mut s = ModSelect::new(
            &SkinLookup {
                beatmap_dir: None,
                skin_dir: None,
                builtin: &b,
                hires: true,
            },
            &b,
        );
        let hr = |s: &ModSelect| {
            s.slots
                .iter()
                .flat_map(|x| &x.icons)
                .find(|i| i.m == HR)
                .and_then(|i| i.sp.as_ref().map(|p| p.img.w))
        };
        let slot = s
            .slots
            .iter()
            .position(|x| x.icons.iter().any(|i| i.m == HR))
            .unwrap();
        s.slots[slot].set(0.0, HR);
        assert_ne!(hr(&s), Some(2));
        s.reskin(&SkinLookup {
            beatmap_dir: None,
            skin_dir: Some(dir.clone()),
            builtin: &b,
            hires: true,
        });
        assert_eq!(hr(&s), Some(2), "the skin's icon");
        assert_eq!(s.slots[slot].state, HR, "still selected");
        // the skin's 2 × 1 `lighting` doesn't replace the selection glow
        std::fs::write(
            dir.join("lighting.png"),
            crate::screenshot::encode(&[255, 0, 0, 0, 255, 0], 2, 1, false).unwrap(),
        )
        .unwrap();
        s.reskin(&SkinLookup {
            beatmap_dir: None,
            skin_dir: Some(dir.clone()),
            builtin: &b,
            hires: true,
        });
        assert!(s.lighting.as_ref().is_some_and(|l| l.img.w > 2));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn speed_slider_sets_the_mods_rate() {
        let mut s = bare();
        let b = Bindings::defaults();
        s.open = Some(0.0);
        let mut mods = DT;
        let at = |s: &mut ModSelect,
                  m: (f32, f32),
                  buttons: i32,
                  key: Option<&'static str>,
                  mods: &mut i32| {
            s.update(
                1000.0,
                &In {
                    mouse: m,
                    buttons,
                    key,
                    shift: false,
                },
                (640, 480),
                &b,
                mods,
            );
        };
        let y0 = s.rows((640, 480)).1;
        let (x, y, w) = s.speed_bar(y0, 640.0, 480, &ModSelect::speed_label(DT, 1.5));
        // no rates (LEGACY): no slider, nothing changes
        at(&mut s, (x, y), 1, None, &mut mods);
        at(&mut s, (x, y), 0, None, &mut mods);
        assert_eq!(s.rates, None);
        s.rates = Some((1.5, 0.75));
        // a press at the bar's left end: the lowest DT speed; dragging to the right end: the highest; Left steps back
        at(&mut s, (x, y), 1, None, &mut mods);
        assert_eq!(s.rates, Some((1.01, 0.75)));
        at(&mut s, (x + w + 50.0, y), 1, None, &mut mods);
        at(&mut s, (x + w + 50.0, y), 0, Some("Left"), &mut mods);
        assert_eq!(s.rates, Some((1.99, 0.75)));
        // Half Time's own speed
        mods = HT;
        at(&mut s, (x + w / 2.0, y), 1, None, &mut mods);
        at(&mut s, (x + w / 2.0, y), 0, None, &mut mods);
        assert_eq!(
            s.rates,
            Some((1.99, 0.75)),
            "(0.5 + 0.99) / 2 rounds to 0.745 → 0.75"
        );
        assert_eq!(mods, HT, "the press didn't reach the slots");
    }

    /// NXUI: a press above the panel closes the mod selection, one inside it or just hovering doesn't.
    #[test]
    fn nxui_click_outside_closes() {
        let mut s = bare();
        s.open = Some(0.0);
        assert!(
            !s.nxui_click_outside(1, 5.0, 1000.0)
                && !s.nxui_click_outside(0, -5.0, 1000.0)
                && s.active()
        );
        assert!(s.nxui_click_outside(1, -5.0, 1000.0) && !s.active());
    }

    /// NXUI: the bottom bar's commands move from under the panel to over it, the others staying where they are.
    #[test]
    fn nxui_takes_the_bar() {
        let mut cv = Canvas::new(640, 480, 0);
        let img = Arc::new(Image {
            w: 1,
            h: 4,
            rgba: [0u8, 255, 255, 255]
                .into_iter()
                .flat_map(|a| [0, 0, 0, a])
                .collect(),
        });
        cv.rect(0.0, 0.0, 1.0, 1.0, [1.0; 3], 1.0, false);
        cv.cmds.push(Cmd::Sprite {
            img,
            cx: 320.0,
            cy: 450.0,
            w: 640.0,
            h: 60.0,
            ang: 0.0,
            uv: [0.0, 0.0, 1.0, 1.0],
            tint: [1.0; 3],
            alpha: 1.0,
            additive: false,
        });
        cv.rect(0.0, 0.0, 2.0, 2.0, [2.0; 3], 1.0, false);
        cv.bar = vec![1..2];
        let mut s = bare();
        assert!(matches!(s.nxui_take_bar(&mut cv)[..], [Cmd::Sprite { .. }]) && s.nxui_bar == 45.0);
        assert!(cv.cmds.len() == 3 && matches!(cv.cmds[1], Cmd::Clip(None)));
        assert!(
            s.nxui_take_bar(&mut cv).is_empty() && s.nxui_bar == 0.0,
            "no bar on this screen"
        );
        // once it has slid back down, the bar is left where it is (under the chat)
        assert!(!s.nxui_slid_out(1e6));
        s.close(1000.0, None);
        assert!(!s.nxui_slid_out(1300.0) && s.nxui_slid_out(1600.0));
    }

    #[test]
    fn addon_mods_row() {
        let _turn = crate::extras::addons::TEST_TURN
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let res = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        if b.is_empty() || !crate::extras::addons::supported() {
            return eprintln!("skip: no assets / add-ons");
        }
        let root =
            std::env::temp_dir().join(format!("osm-modselect-addons-{}", std::process::id()));
        let d = root.join("m");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(
            d.join("icon.png"),
            crate::screenshot::encode(&[255, 0, 0, 0, 255, 0], 2, 1, false).unwrap(),
        )
        .unwrap();
        std::fs::write(d.join("main.lua"), "osmium.mods.register { id = 'one', acronym = 'ON', name = 'One', description = 'first' }\nosmium.mods.register { id = 'two', name = 'Two', icon = 'icon.png' }").unwrap();
        let cfg = |k: &str| match k {
            "Addon.m" | "Addon.m.mod.two" => Some("1".to_string()),
            _ => None,
        };
        crate::extras::addons::load(&root, &cfg);
        let mut s = ModSelect::new(
            &SkinLookup {
                beatmap_dir: None,
                skin_dir: None,
                builtin: &b,
                hires: false,
            },
            &b,
        );
        let mut mods = 0;
        s.show(0.0, &mut mods, 0, String::new());
        assert_eq!(
            s.addon
                .iter()
                .map(|a| (a.key.as_str(), a.on))
                .collect::<Vec<_>>(),
            [("Addon.m.mod.one", false), ("Addon.m.mod.two", true)]
        );
        // both icons are the skin's icon size: the badge and the fitted image
        let hr = s
            .icons
            .iter()
            .find(|i| i.0 == HR)
            .and_then(|i| i.1.clone())
            .unwrap();
        assert!(s.addon.iter().all(|a| a.sp.as_ref().is_some_and(|sp| (
            sp.img.w, sp.img.h, sp.scale
        ) == (
            hr.img.w, hr.img.h, hr.scale
        ))));
        // a click on the first one switches it on; its tooltip; Reset All Mods switches both off
        let y0 = s.rows((640, 480)).1;
        let (x, y) = ModSelect::addon_centre(0, y0);
        let binds = Bindings::defaults();
        let mut step = |s: &mut ModSelect, t: f64, m: (f32, f32), buttons: i32, key| {
            s.update(
                t,
                &In {
                    mouse: m,
                    buttons,
                    key,
                    shift: false,
                },
                (640, 480),
                &binds,
                &mut mods,
            )
        };
        step(&mut s, 500.0, (x, y), 1, None);
        step(&mut s, 520.0, (x, y), 0, None);
        assert_eq!(
            s.take_addon_toggles(),
            [("Addon.m.mod.one".to_string(), true)]
        );
        assert_eq!(
            s.tooltip(&HashMap::new()).as_deref(),
            Some("One (ON)\nfirst")
        );
        // the options moved down a row: "1. Reset All Mods" by its key
        step(&mut s, 600.0, (0.0, 0.0), 0, Some("D1"));
        assert_eq!(
            s.take_addon_toggles(),
            [
                ("Addon.m.mod.one".to_string(), false),
                ("Addon.m.mod.two".to_string(), false)
            ]
        );
        assert_eq!(s.addon_shift(), 25.0);
        let _ = crate::extras::addons::load(&root, &|_| Some("0".into()));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rules() {
        assert_eq!(normalize(HR | EZ, EZ), EZ);
        assert_eq!(normalize(HR | EZ, HR), HR);
        assert_eq!(normalize(DT | HT, HT), HT);
        assert_eq!(normalize(NC, 0), NC | DT);
        // only the changed mod's case runs: Perfect adds SD but keeps NoFail (SD itself would drop it)
        assert_eq!(normalize(PF | NF, PF), PF | SD | NF);
        assert_eq!(normalize(SD | NF, SD), SD);
        assert_eq!(normalize(AUTO | SD | HD, 0), AUTO | HD);
        assert_eq!(normalize(HD | FI | MIRROR, 0), HD);
        assert_eq!(mod_string(HD | HR | DT | NC), "Hidden,Nightcore,HardRock");
        assert_eq!(mod_string(0), "");
        assert!((ModSelect::multiplier(HD | HR) - 1.06 * 1.06).abs() < 1e-9);
        let b = Bindings::defaults();
        assert_eq!(
            (
                key_mod(&b, "D", false, 0),
                key_mod(&b, "D", true, 0),
                key_mod(&b, "V", true, 0),
                key_mod(&b, "P", false, 0)
            ),
            (DT, NC, CINEMA, 0)
        );
        // mania: Fade In / Hidden share a slot and exclude each other and Flashlight; Relax, Spun Out, Autopilot go; its keys pick FI, K4, Random
        assert_eq!(
            normalize_in(HD | FI | MIRROR | RX | 0x8000, FI, 3),
            FI | MIRROR | 0x8000
        );
        assert_eq!(normalize_in(HD | FL, FL, 3), FL);
        assert_eq!(normalize_in(HD | FL, FL, 0), HD | FL);
        assert_eq!(
            (
                key_mod(&b, "F", false, 3),
                key_mod(&b, "F", true, 3),
                key_mod(&b, "Z", false, 3),
                key_mod(&b, "X", false, 3)
            ),
            (FI, HD, 0x8000, RANDOM)
        );
    }

    #[test]
    fn mania_slots_and_digits() {
        let mut s = bare();
        s.set_mode(3);
        assert_eq!(s.slots.len(), 14);
        s.mania_map = Some((false, 7));
        let mut mods = 0;
        s.show(0.0, &mut mods, 0, String::new());
        let b = Bindings::defaults();
        let key = |s: &mut ModSelect, mods: &mut i32, k: &'static str| {
            s.update(
                100.0,
                &In {
                    mouse: (0.0, 0.0),
                    buttons: 0,
                    key: Some(k),
                    shift: false,
                },
                (640, 480),
                &b,
                mods,
            );
        };
        key(&mut s, &mut mods, "D4");
        assert_eq!(mods, 0x8000);
        // 4 keys on a 7-key convert: ×(0.9 − 0.04 × 3)
        assert!((s.mode_multiplier(mods) - 0.78).abs() < 1e-9);
        key(&mut s, &mut mods, "D9");
        assert_eq!(mods, 0x1000000);
        key(&mut s, &mut mods, "D0");
        assert_eq!(mods, 0);
    }

    /// The Lazer mod's icon from the built-in Score V2 tile: same frame and corners, new contents (LZ_ICON_OUT=<path> writes it as raw RGBA).
    #[test]
    fn lazer_icon_from_the_score_v2_tile() {
        let Some(img) = osm_assets::builtin().iter().find_map(|r| {
            r.image("selection-mod-scorev2@2x")
                .or_else(|| r.image("selection-mod-scorev2"))
        }) else {
            return;
        };
        let out = lazer_tile(&img);
        assert_eq!((out.w, out.h), (img.w, img.h));
        // the corners (transparent / shadow) stay, the middle changed
        assert_eq!(&out.rgba[..4], &img.rgba[..4]);
        assert_ne!(out.rgba, img.rgba);
        // (raw RGBA, its size in the name)
        if let Ok(p) = std::env::var("LZ_ICON_OUT") {
            std::fs::write(format!("{p}.{}x{}.rgba", out.w, out.h), &out.rgba).unwrap()
        }
    }

    /// A skin's frame-and-label icons: the shared frame kept, its middle filled in, "LZ" in the labels' colour there; identical icons:
    /// that icon; nothing shared: the default glyph alone.
    #[test]
    fn lazer_icon_from_a_skins_icons() {
        let (w, h) = (40u32, 30u32);
        // grey tiles with a red 2-px border and a white block at a different place each (their "labels")
        let icon = |k: u32| Image {
            w,
            h,
            rgba: (0..w * h)
                .flat_map(|p| {
                    let (x, y) = (p % w, p / w);
                    if x < 2 || y < 2 || x >= w - 2 || y >= h - 2 {
                        [200, 0, 0, 255]
                    } else if (10 + 4 * k..16 + 4 * k).contains(&x) && (10..20).contains(&y) {
                        [255, 255, 255, 255]
                    } else {
                        [60, 60, 60, 255]
                    }
                })
                .collect(),
        };
        let icons: Vec<Image> = (0..4).map(icon).collect();
        let out = skin_tile(&icons.iter().collect::<Vec<_>>(), w, h);
        let px =
            |x: u32, y: u32| &out.rgba[((y * w + x) * 4) as usize..((y * w + x) * 4 + 4) as usize];
        assert_eq!(
            (px(0, 0), px(2, 5)),
            (&[200, 0, 0, 255][..], &[60, 60, 60, 255][..])
        );
        // the middle: grey with white "LZ" strokes in it
        assert!(
            (8..30).any(|x| (9..21).any(|y| px(x, y)[0] > 200)),
            "no label"
        );
        // one with a yellow frame, and stray colours in clear pixels: the red frame all the same
        let mut odd = icon(4);
        for p in odd.rgba.chunks_mut(4).filter(|p| p[0] == 200) {
            p[1] = 200
        }
        let mut icons2: Vec<Image> = (0..4).map(icon).collect();
        for (k, i) in icons2.iter_mut().enumerate() {
            i.rgba[..4].copy_from_slice(&[80 * k as u8, 0, 0, 1])
        }
        icons2.push(odd);
        let out = skin_tile(&icons2.iter().collect::<Vec<_>>(), w, h);
        assert_eq!(&out.rgba[4..8], &[200, 0, 0, 255]);
        assert_eq!(
            &out.rgba[((5 * w + 2) * 4) as usize..][..4],
            &[60, 60, 60, 255]
        );
        let same = skin_tile(&[&icons[0], &icons[0], &icons[0]], w, h);
        assert_eq!(same.rgba, icons[0].rgba);
    }

    /// LZ_SKINS=<skins folder> LZ_ICON_OUT=<dir>: each skin's Lazer icon as raw RGBA (`<skin index>.<w>x<h>.rgba`), for a look.
    #[test]
    fn lazer_icon_per_skin() {
        let (Ok(dir), Ok(out)) = (std::env::var("LZ_SKINS"), std::env::var("LZ_ICON_OUT")) else {
            return;
        };
        let builtin = osm_assets::builtin();
        let builtin: Vec<&osm_assets::Resources> = builtin.iter().collect();
        let mut dirs: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        dirs.sort();
        for (k, d) in dirs.iter().enumerate() {
            let skin = SkinLookup {
                beatmap_dir: None,
                skin_dir: Some(d.clone()),
                builtin: &builtin,
                hires: true,
            };
            if let Some(sp) = lazer_icon(&skin) {
                std::fs::write(
                    format!("{out}/{k}.{}x{}.rgba", sp.img.w, sp.img.h),
                    &sp.img.rgba,
                )
                .unwrap()
            }
        }
    }

    /// N toggles the Lazer mod in osu! mode (no slot, so nothing, in the other modes)
    #[test]
    fn n_toggles_lazer() {
        let mut s = bare();
        let mut mods = 0;
        s.show(0.0, &mut mods, 0, String::new());
        let b = Bindings::defaults();
        let key = |s: &mut ModSelect, mods: &mut i32, k: &'static str| {
            s.update(
                100.0,
                &In {
                    mouse: (0.0, 0.0),
                    buttons: 0,
                    key: Some(k),
                    shift: false,
                },
                (640, 480),
                &b,
                mods,
            );
        };
        key(&mut s, &mut mods, "N");
        assert_eq!(mods, LAZER);
        key(&mut s, &mut mods, "N");
        assert_eq!(mods, 0);
        s.set_mode(3);
        key(&mut s, &mut mods, "N");
        assert_eq!(mods, 0);
    }

    #[test]
    fn slots_follow_keys_and_clicks() {
        let mut s = bare();
        let mut mods = HD | HR | NC;
        s.show(0.0, &mut mods, 0, String::new());
        assert_eq!(mods, HD | HR | NC | DT);
        let state = |s: &ModSelect, m: i32| {
            s.slots
                .iter()
                .find(|x| x.icons.iter().any(|i| i.m == m))
                .unwrap()
                .state
        };
        assert_eq!((state(&s, HD), state(&s, DT), state(&s, EZ)), (HD, NC, 0));
        // D on NC: past the slot's last mod, off; again: DT
        let mut snd = vec![];
        s.toggle(10.0, DT, &mut mods, &mut snd);
        assert_eq!((mods, snd.as_slice()), (HD | HR, ["check-off"].as_slice()));
        s.toggle(20.0, DT, &mut mods, &mut snd);
        assert_eq!(mods, HD | HR | DT);
        // EZ turns HR off and its slot follows
        s.toggle(30.0, EZ, &mut mods, &mut snd);
        assert_eq!((mods, state(&s, HR)), (HD | DT | EZ, 0));
        // Shift+S picks Perfect directly (with SD); right-click cycles back to SD
        s.toggle(40.0, PF, &mut mods, &mut snd);
        assert_eq!(mods & (SD | PF), SD | PF);
        let k = s.slots.iter().position(|x| x.icons[0].m == SD).unwrap();
        s.slots[k].cycle(50.0, true);
        s.changed(50.0, k, &mut mods);
        assert_eq!(mods & (SD | PF), SD);
        // the shown icon grows to 1.2 with the selection
        assert!((s.slots[k].shown().scale.get(1000.0) - 1.2).abs() < 1e-3);
    }
}

/// The mods of a replay osmium can't play as recorded, by name: from an osu!(lazer) replay's mod list
/// (`lazer_info`, the score info JSON its .osr carries) every mod stable doesn't have and any mod setting but a rate's speed (lazer
/// stores only settings changed from their defaults); osmium's add-on mods (`addons::RecordedMod`) only when that add-on mod isn't
/// loaded. Empty: it plays as recorded.
pub fn unsupported_mods(lazer_info: Option<&str>) -> Vec<String> {
    use crate::account::Json;
    let mut out = vec![];
    let Some(Json::Obj(info)) = lazer_info.and_then(Json::parse) else {
        return out;
    };
    let Some(Json::Arr(list)) = info.iter().find(|e| e.0 == "mods").map(|e| &e.1) else {
        return out;
    };
    const STABLE: [&str; 29] = [
        "CL", "NF", "EZ", "TD", "HD", "HR", "SD", "DT", "RX", "HT", "NC", "FL", "AT", "SO", "AP",
        "PF", "FI", "RD", "CN", "1K", "2K", "3K", "4K", "5K", "6K", "7K", "8K", "9K", "DS",
    ];
    for m in list {
        let Json::Obj(m) = m else { continue };
        let Some(Json::Str(acronym)) = m.iter().find(|e| e.0 == "acronym").map(|e| &e.1) else {
            continue;
        };
        // (an add-on mod: checked below, by its add-on)
        if let Some(Json::Obj(s)) = m.iter().find(|e| e.0 == "settings").map(|e| &e.1) {
            if s.iter().any(|e| e.0 == "osmium_addon") {
                continue;
            }
        }
        // (ScoreV2 and Mirror play; lazer's own Target Practice, "TP", places its circles its own way: listed)
        if matches!(acronym.as_str(), "SV2" | "MR") {
            continue;
        }
        let settings: Vec<&str> = match m.iter().find(|e| e.0 == "settings").map(|e| &e.1) {
            Some(Json::Obj(s)) => s.iter().map(|e| e.0.as_str()).collect(),
            _ => vec![],
        };
        let rate = matches!(acronym.as_str(), "DT" | "NC" | "HT");
        if !STABLE.contains(&acronym.as_str()) {
            out.push(acronym.clone())
        } else if settings.iter().any(|s| !(rate && *s == "speed_change")) {
            out.push(format!("{acronym} ({})", settings.join(", ")))
        }
    }
    out.extend(crate::extras::addons::missing_mods(
        &crate::extras::addons::RecordedMod::from_lazer_info(lazer_info),
    ));
    out
}

#[test]
fn unsupported_mods_from_lazer_settings() {
    assert_eq!(unsupported_mods(None), Vec::<String>::new());
    let info = r#"{"mods":[{"acronym":"CL"},{"acronym":"DT","settings":{"speed_change":1.2}},{"acronym":"HD","settings":{"only_fade_approach_circles":true}},{"acronym":"WG"},{"acronym":"TP"}]}"#;
    assert_eq!(
        unsupported_mods(Some(info)),
        ["HD (only_fade_approach_circles)", "WG", "TP"]
    );
    assert_eq!(
        unsupported_mods(Some(
            r#"{"mods":[{"acronym":"DT","settings":{"speed_change":1.2,"adjust_pitch":true}}]}"#
        )),
        ["DT (speed_change, adjust_pitch)"]
    );
}
