//! Playfield renderer: beatmap + song time -> a `draw::Canvas` draw list, executed on the CPU (`Canvas::raster`, headless/testable) or on
//! OpenGL ES 2.0 (`gpu`, `window`; feature `window`).
//! Visual rules (approach circle 4x -> 1x over preempt, fade in over 400 ms) follow stable's behaviour only loosely: this is a skeleton, not a port.
pub mod account;
pub mod back;
pub mod bancho;
pub mod beatmap_import;
pub mod bindings;
#[cfg(target_os = "cafe")]
pub mod cafe;
pub mod chat;
pub mod click;
pub mod collections;
pub mod countdown;
#[cfg(feature = "window")]
pub mod crash;
pub mod dialog;
pub mod direct;
pub mod downloads;
pub mod draw;
pub mod editor;
pub mod extras;
pub mod flashlight;
pub mod form;
pub mod fps;
#[cfg(feature = "window")]
pub mod gpu;
#[cfg(all(
    feature = "window",
    not(any(
        target_os = "wasi",
        target_os = "cafe",
        target_os = "android",
        target_os = "macos"
    ))
))]
pub mod headless;
pub mod menubar;
#[cfg(all(feature = "window", target_os = "linux"))]
mod wayland;
#[cfg(target_os = "wasi")]
pub mod web;
#[cfg(all(feature = "window", not(any(target_os = "wasi", target_os = "cafe"))))]
pub mod window;
#[cfg(all(feature = "window", target_os = "wasi"))]
#[path = "web/window.rs"]
pub mod window;
#[cfg(all(feature = "window", target_os = "cafe"))]
#[path = "cafe/window.rs"]
pub mod window;
// the Wii U's shader translation is plain string work: tested on the host
#[cfg(all(test, not(target_os = "cafe")))]
#[path = "cafe/glsl.rs"]
mod cafe_glsl;
pub mod catch;
pub mod hitcircle;
pub mod jump_to;
pub mod keybinds;
pub mod leaderboard;
pub mod links;
pub mod lobby;
pub mod mania;
pub mod mania_layout;
pub mod match_setup;
pub mod menu;
pub mod menu_content;
pub mod modselect;
pub mod multi;
pub mod music;
pub mod notice;
pub mod notification;
pub mod offset_wizard;
pub mod online_overlay;
pub mod options;
pub mod pause;
pub mod play_flags;
pub mod playbg;
pub mod taiko;

static WINDOW_ACTIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
/// The game window has the focus (stable's `GameBase.Instance.IsActive`: some hover sounds only play then); set by the game each frame.
pub fn window_active() -> bool {
    WINDOW_ACTIVE.load(std::sync::atomic::Ordering::Relaxed)
}
pub fn set_window_active(on: bool) {
    WINDOW_ACTIVE.store(on, std::sync::atomic::Ordering::Relaxed)
}

static BG_DARKNESS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// stable's one background manager darkness (`TransitionManager`): each screen eases it on from where the last one left it.
pub fn bg_darkness() -> f32 {
    f32::from_bits(BG_DARKNESS.load(std::sync::atomic::Ordering::Relaxed))
}
pub fn set_bg_darkness(d: f32) {
    BG_DARKNESS.store(d.to_bits(), std::sync::atomic::Ordering::Relaxed)
}
pub mod ranking;
pub mod replay_overlay;
pub mod retries;
pub mod scoreboard;
pub mod screenshot;
pub mod select;
pub mod skinned;
pub mod skip;
pub mod slider_body;
pub mod snow;
pub mod sparkles;
pub mod starcalc;
pub mod storyboard;
pub mod submit;
pub mod tag;
pub mod text_edit;
pub mod title;
pub mod tooltip;
pub mod video;
mod video_mp4;
pub mod visual;
pub mod volume;
pub mod widgets;
use osm_beatmap::{
    difficulty,
    judge::{self, Input, Judged, Part},
    slider::SliderInfo,
    stacking, Beatmap, Kind,
};

/// the frame clear colour under the Player: black (stable clears with GL's default)
const BG: u32 = 0x00_00_00_00;
// stable's default skin combo colours (`SkinOsu`); skinned drawing uses the skin's (`Sprites::combo`)
const DEFAULT_COLOURS: [(u8, u8, u8); 4] =
    [(255, 192, 0), (0, 202, 0), (18, 124, 255), (242, 24, 57)];

/// `colour`: the combo colour with the beatmap's colours (stable's defaults when it has none), for the plain renderer;
/// `combo_ix` / `combo_ix_plain`: stable's colour index with / without the beatmap's colour skips (`Scene::col`)
struct Obj {
    x: f32,
    y: f32,
    start: i32,
    end: i32,
    colour: (u8, u8, u8),
    combo_ix: usize,
    combo_ix_plain: usize,
    combo_no: i32,
    new_combo: bool,
    slider: Option<SliderInfo>,
    /// a long slider path as drawn
    long_body: Option<slider_body::LongBody>,
    spinner: bool,
    /// rotations required to clear
    req: i32,
}

pub struct Scene {
    objs: Vec<Obj>,
    judged: Judged,
    /// index of the last input frame with the smoke key held (None: never held), so frames without smoke skip its walk
    smoke_last: Option<usize>,
    /// the judged ended follow-circle spans by object (stable sort: each object's in their order), rebuilt when that list changes
    follow_ix: Vec<(usize, i32, i32)>,
    /// per object: spinner frames (empty for non-spinners)
    spins: Vec<Vec<judge::SpinSample>>,
    /// per object: (time, code) of its circle / slider-final / spinner result
    results: Vec<Option<(i32, i32)>>,
    /// per slider: (time, hit) of its head's judgement
    head_hit: Vec<Option<(i32, bool)>>,
    /// what the HUD reads from the whole event list, rebuilt only when the list changes (a live play's frames mostly add nothing)
    ev: EventCache,
    /// per object: the latest end of it and every object before it (objects ending long before a frame are never drawn in it)
    end_max: Vec<i32>,
    /// Target Practice: per circle, the beat length its dim runs a beat before (None: a normal play)
    target: Option<Vec<i32>>,
    mods: i32,
    span: (i32, i32),
    preempt: i32,
    radius: f32,
    /// stable's CS size factor (`difficulty::cs_scale`)
    cs_scale: f64,
    stack_offset: f32,
    windows: (i32, i32, i32),
    /// kiai sections [on, off) from the effective timing point (effect bit 1)
    kiai: Vec<(i32, i32)>,
    /// beat events inside kiai: (time, flash length `beatLength * 0.75 * 100 / rate`),
    kiai_beats: Vec<(i32, i32)>,
    /// the longest of them
    kiai_longest: i32,
    /// "SnakingSliders" option: bodies grow from the head over the first third of the preempt
    pub snaking: bool,
    /// osmium's "Snaking out sliders" option (cfg SnakingOutSliders, off with LEGACY=1): on the last pass the body shrinks behind the ball
    pub snaking_out: bool,
    /// "ComboBurst" option: the `comboburst` sprite slides in at each burst (the stars, flash and sound come regardless)
    pub combo_burst: bool,
    /// "HitLighting" option: `lighting` on hits and on the kiai beat flash
    pub hit_lighting: bool,
    /// "MyPcSucks": the hit lighting's kiai variant is off, kiai fountain stars grow to 2.1 (not 2.8)
    pub my_pc_sucks: bool,
    /// "ComboColourSliderBall" option (default on): the slider ball takes the combo colour (built-in ball or skin AllowSliderBallTint)
    pub combo_ball: bool,
    /// key overlay shown: "KeyOverlay" option or replay mode (watching a replay / Auto / Cinema),
    pub key_overlay: bool,
    /// replay mode (watching / Auto): the key overlay is drawn over the HUD, else under it (above the scoreboard)
    pub key_overlay_on_top: bool,
    /// M1/M2 lamps light: off while DisableMouseButtons is on in local play (always on when watching)
    pub mouse_lamps: bool,
    /// the cursor drawn at the clock's fraction of a ms too (video export sub-frames; stable's clock is whole ms)
    pub cursor_sub_ms: bool,
    /// the cursor's path curved through the replay frames (video export option; stable draws straight lines between them)
    pub cursor_smooth: bool,
    /// none of the HUD pieces the ruleset draws under the Player's HUD (the hit error meter, a skin layout's included; mania's combo
    /// and health bar), for the video export's Hide HUD (it cuts the Player's HUD itself at `Canvas::hud`)
    pub ruleset_hud_off: bool,
    /// the interface is shown (stable's `showInterfaceToggle`, Shift + Toggle Scoreboard): the break rank letter's glow copy, its scale
    pub interface: bool,
    /// per break start: `interface` when the break began (stable decides the break letter's look then; `set_interface`)
    break_interface: Vec<(i32, bool)>,
    /// the play starts at song time −lead_in (`skip::song_start`; Player): the progress pie runs green backwards over it.
    /// Defaults to no storyboard; osmium sets it with the storyboard's earliest command.
    pub lead_in: i32,
    /// Player layer alphas (playfield -> hit objects, scorebar -> health bar + pie), stepped in real time by
    /// `skinned::step_layer` (osmium), and the health bar's own fade (out over 100 ms once the play is passed); 1 for still renders
    pub layers: (f32, f32, f32),
    /// the game clock and its time this frame (osmium: wall ms), for the sprites stable runs on it (cursor smoke); None: song time / mod rate
    pub clock: Option<(skinned::GameClock, f64)>,
    /// when a spinner holds combo bursts (`judge::spinner_spans`)
    spinner_spans: Vec<(i32, i32)>,
    /// `[Events]` breaks (section pass / fail; none on the tutorial)
    breaks: Vec<(i32, i32)>,
    /// warning arrow flashes (start, blinks), `skinned::warning_flashes`
    warnings: Vec<(i32, i32)>,
    /// the countdown before the first object, if the map plays one
    pub countdown: Option<countdown::Countdown>,
    /// the health bar knob's scale while Easy's recovery refills the bar (its pulses run in real time while the song waits)
    pub knob_scale: Option<f32>,
    /// song time the play completed (stable's `Ruleset.OnCompletion`): the additive layer's sprites fade out over 700 ms from there
    pub completed: Option<i32>,
    /// song time the Player stopped updating (its exit fade began): Target Practice's pieces stop moving there (they still fade)
    pub frozen: Option<i32>,
    /// the Flashlight mod's overlay this frame (stepped by the play loop)
    pub flashlight: Option<flashlight::Flashlight>,
    /// cfg HiddenShowFirstApproach (default on): with Hidden, the first object still gets its approach circle
    pub hidden_first_approach: bool,
    /// game-clock ms the game cursor starts its 300 ms fade-out (Cinema hides it for the whole play); None: shown
    pub cursor_out: Option<f64>,
    /// game-clock ms the Player finished loading (its mod icons start appearing); None: icons shown still. `mod_icons_stay`: replay mode
    /// (a replay or Auto), where they don't fade out
    pub mod_icons_at: Option<f64>,
    pub mod_icons_stay: bool,
    /// mods whose icon a click dimmed to half while watching (their mod bypassed)
    pub mod_half: i32,
    /// the beatmap's OverlayPosition: Some(true) Above, Some(false) Below, None NoChange (the skin decides)
    overlay_above: Option<bool>,
    /// cfg ProgressBarType: 0 Off, 1 Pie (default), 2 TopRight, 3 BottomRight, 4 Bottom
    pub progress_bar: u8,
    /// cfg ScoreMeter: 0 None, 1 Colour, 2 Error (default); cfg ScoreMeterScale (0.5..5, default 1)
    pub score_meter: u8,
    pub score_meter_scale: f32,
    /// what a lazer skin layout's text items show (`extras::hud_layout::Info`, set by the game)
    pub hud_info: std::sync::Arc<extras::hud_layout::Info>,
    /// a lazer layout's pp counter: the gradual calculation and the (time, pp) changes worked out so far (`set_live_pp`)
    live_pp: Option<
        std::sync::Arc<(
            osm_beatmap::pp::LiveFeed,
            std::sync::Mutex<(usize, i32, (u32, u32, u32))>,
        )>,
    >,
    /// beatmap skin elements are used (not IgnoreBeatmapSkins / the Visual Settings toggle): its colours and colour skips
    pub beatmap_skin: bool,
    /// the beatmap has a `[Colours]` section (its Combo1-8, possibly none, replace the skin's); those colours; its SliderBorder / SliderTrackOverride
    bm_colours: bool,
    bm_combo: Vec<(u8, u8, u8)>,
    bm_border: Option<(u8, u8, u8)>,
    bm_track: Option<(u8, u8, u8)>,
    /// the random effects' draws (`skinned::Draws`)
    draws: skinned::Draws,
    /// an osu!mania play's stage (None: osu!)
    mania: Option<mania::ManiaScene>,
    /// an osu!catch play's playfield (None: osu!)
    catch: Option<catch::CatchScene>,
    /// an osu!taiko play's playfield (None: osu!)
    taiko: Option<taiko::TaikoScene>,
    /// a tag match's play: the objects' colours, the cursor's grey, the team's score on the HUD
    pub tag: Option<std::sync::Arc<tag::Look>>,
}

/// `Scene::object_info`: per object (start, end, slider, spinner) and its colour indices; the beatmap's combo colours.
#[derive(Clone, Default)]
pub struct ObjectInfo {
    spans: Vec<(i32, i32, bool, bool)>,
    ix: Vec<(usize, usize)>,
    bm_combo: Vec<(u8, u8, u8)>,
    bm_colours: bool,
}

impl ObjectInfo {
    /// stable's active object (the first slider / spinner whose span holds `t`): (sliding, spinning)
    pub fn active(&self, t: i32) -> (bool, bool) {
        self.spans
            .iter()
            .find(|s| s.0 != s.1 && (s.2 || s.3) && s.0 <= t && t <= s.1)
            .map_or((false, false), |s| (s.2, s.3))
    }
    /// An object's combo colour (`Scene::col`'s rule).
    pub fn colour(&self, obj: usize, beatmap_skin: bool, sp: &skinned::Sprites) -> (u8, u8, u8) {
        let Some(&(ix, plain)) = self.ix.get(obj) else {
            return (255, 255, 255);
        };
        combo_colour(
            if beatmap_skin { ix } else { plain },
            beatmap_skin && self.bm_colours,
            &self.bm_combo,
            sp,
        )
    }
}

/// The colour at combo index `ix`: the beatmap's list when it is used, else the skin's (the default colours without any).
fn combo_colour(
    ix: usize,
    beatmap: bool,
    bm_combo: &[(u8, u8, u8)],
    sp: &skinned::Sprites,
) -> (u8, u8, u8) {
    let list: &[(u8, u8, u8)] = if beatmap {
        bm_combo
    } else if sp.combo.is_empty() {
        &DEFAULT_COLOURS
    } else {
        &sp.combo
    };
    if list.is_empty() {
        (255, 255, 255)
    } else {
        list[ix % list.len()]
    }
}

/// Kiai sections and the kiai beat events. A beat event fires when `floor((t - tp.time) / beatLength)` changes,
/// i.e. on every beat of the uninherited point in effect and when a new one starts.
fn kiai_timeline(bm: &Beatmap, mods: i32, last: i32) -> (Vec<(i32, i32)>, Vec<(i32, i32)>) {
    let mut kiai: Vec<(i32, i32)> = vec![];
    for p in &bm.timing_points {
        let on = p.effects & 1 != 0;
        match kiai.last_mut() {
            Some(k) if k.1 == i32::MAX => {
                if !on {
                    k.1 = p.time as i32
                }
            }
            _ => {
                if on {
                    kiai.push((p.time as i32, i32::MAX))
                }
            }
        }
    }
    let rate = osm_beatmap::score::rate(mods) * 100.0;
    let red: Vec<_> = bm
        .timing_points
        .iter()
        .filter(|p| p.uninherited && p.beat_length > 0.0)
        .collect();
    let mut beats = vec![];
    for (i, p) in red.iter().enumerate() {
        let end = red.get(i + 1).map_or(last as f64 + 1000.0, |n| n.time);
        let len = (p.beat_length * 0.75 * 100.0 / rate) as i32;
        if p.beat_length < 1.0 {
            // stable looks for a new beat once an update, however many passed: every ms has one (Aspire maps go down to 1e-300 ms a beat)
            for k in &kiai {
                let (from, to) = (p.time.ceil() as i32, end.ceil() as i32);
                beats.extend((from.max(k.0)..to.min(k.1)).map(|t| (t, len)))
            }
            continue;
        }
        let mut bt = p.time;
        while bt < end {
            let t = bt.ceil() as i32;
            if kiai.iter().any(|k| (k.0..k.1).contains(&t)) {
                beats.push((t, len))
            }
            bt += p.beat_length;
        }
    }
    (kiai, beats)
}

/// The kiai beats (start, length; in time order) that can still flash at `t`, for 2 x their length or 50 ms: an Aspire map has one every ms.
/// `longest`: the longest beat.
fn beats_on(beats: &[(i32, i32)], longest: i32, t: i32) -> &[(i32, i32)] {
    let span = longest.max(25).saturating_mul(2);
    let to = beats.partition_point(|b| b.0 <= t);
    let from = beats[..to].partition_point(|b| b.0 <= t.saturating_sub(span));
    &beats[from..to]
}

/// Per object: (time, code) of its circle / slider-final / spinner result, and (time, hit) of a slider head's judgement.
fn derive_results(
    n: usize,
    judged: &Judged,
) -> (Vec<Option<(i32, i32)>>, Vec<Option<(i32, bool)>>) {
    let mut results = vec![None; n];
    let mut head_hit = vec![None; n];
    // mania events index the converted notes, which can outnumber the beatmap's objects; its playfield doesn't use these
    for e in judged.events.iter().filter(|e| e.obj < n) {
        if matches!(e.part, Part::Circle | Part::Final | Part::Spin) {
            results[e.obj] = Some((e.t, e.code))
        }
        if e.part == Part::Head {
            head_hit[e.obj] = Some((e.t, e.code > 0))
        }
    }
    (results, head_hit)
}

/// `Scene::follow_ix` for a judged play.
fn follow_index(j: &Judged) -> Vec<(usize, i32, i32)> {
    let mut v = j.follow_parts().0.to_vec();
    v.sort_by_key(|f| f.0);
    v
}

/// Per object: its spinner frames.
fn derive_spins(n: usize, judged: &Judged) -> Vec<Vec<judge::SpinSample>> {
    let mut spins = vec![vec![]; n];
    for x in judged.spins.iter() {
        spins[x.obj].push(*x)
    }
    spins
}

/// The event list's HUD inputs, all in event (= time) order.
#[derive(Default)]
struct EventCache {
    /// (time, combo) of each combo burst
    bursts: Vec<(i32, i32)>,
    /// results that raised the HP: (time, HP after)
    gains: Vec<(i32, f64)>,
    /// osu! hit errors: (time, hit time − object time) of hit circles and slider heads
    hits: Vec<(i32, f32)>,
    /// Colour meter results: (time, colour)
    meter: Vec<(i32, [u8; 3])>,
    /// per event: index of the first event of its combo run (all combos > 0, or all 0)
    runs: Vec<usize>,
    /// osu! circle and slider head hits for a lazer layout's `AimErrorMeter`
    aim: Vec<skinned::AimHit>,
    /// (time, grade) of each judgement that changed the running grade (the live rank display)
    grades: Vec<(i32, osm_beatmap::score::Grade)>,
    /// per event: the highest combo up to it
    best_combo: Vec<i32>,
}

impl Scene {
    /// Perfect play (auto-generated inputs).
    pub fn new(bm: &Beatmap, mods: i32) -> Self {
        Self::with_inputs(bm, mods, &judge::auto_inputs(bm, mods, 0))
    }

    /// Play driven by recorded inputs (replay frames in absolute song ms).
    pub fn with_inputs(bm: &Beatmap, mods: i32, inputs: &[Input]) -> Self {
        Self::with_replay(bm, mods, inputs, judge::Opts::default())
    }

    /// Rebuilds the map-derived state from `bm` (e.g. after the loader clamped spinner ends), keeping the settings and the result.
    pub fn reload_map(&mut self, bm: &Beatmap) {
        let mut s = Self::from_judged(bm, self.mods, self.judged.clone());
        s.draws = std::mem::take(&mut self.draws);
        s.set_mania(self.mania.take().map(|m| m.reset_cache()));
        s.set_catch(self.catch.take().map(|c| c.reloaded(bm)));
        s.set_taiko(self.taiko.take().map(|c| c.reloaded(bm)));
        s.snaking_out = self.snaking_out;
        (
            s.hit_lighting,
            s.my_pc_sucks,
            s.score_meter_scale,
            s.hud_info,
            s.live_pp,
        ) = (
            self.hit_lighting,
            self.my_pc_sucks,
            self.score_meter_scale,
            self.hud_info.clone(),
            self.live_pp.clone(),
        );
        (
            s.snaking,
            s.combo_burst,
            s.combo_ball,
            s.key_overlay,
            s.key_overlay_on_top,
            s.mouse_lamps,
            s.cursor_sub_ms,
            s.cursor_smooth,
            s.ruleset_hud_off,
            s.interface,
            s.lead_in,
            s.layers,
            s.clock,
            s.beatmap_skin,
            s.progress_bar,
            s.score_meter,
            s.hidden_first_approach,
            s.cursor_out,
        ) = (
            self.snaking,
            self.combo_burst,
            self.combo_ball,
            self.key_overlay,
            self.key_overlay_on_top,
            self.mouse_lamps,
            self.cursor_sub_ms,
            self.cursor_smooth,
            self.ruleset_hud_off,
            self.interface,
            self.lead_in,
            self.layers,
            self.clock.take(),
            self.beatmap_skin,
            self.progress_bar,
            self.score_meter,
            self.hidden_first_approach,
            self.cursor_out,
        );
        *self = s;
    }

    pub fn with_replay(bm: &Beatmap, mods: i32, inputs: &[Input], opts: judge::Opts) -> Self {
        Self::from_judged(bm, mods, judge::judge_with(bm, mods, inputs, opts))
    }

    /// Scene around an existing judging result (e.g. a live `Session` snapshot; refresh it with `update`).
    pub fn from_judged(bm: &Beatmap, mods: i32, judged: Judged) -> Self {
        let follow_ix = follow_index(&judged);
        let d = |k: &str, def: f64| bm.difficulty.get(k).copied().unwrap_or(def);
        let df = difficulty::compute(
            d("CircleSize", 5.0),
            d("OverallDifficulty", 5.0),
            bm.difficulty
                .get("ApproachRate")
                .copied()
                .unwrap_or(d("OverallDifficulty", 5.0)),
            d("SliderMultiplier", 1.4),
            d("SliderTickRate", 1.0),
            mods,
        );
        let stacks = stacking::stack_heights(bm, mods);
        // the Lazer mod: osu!(lazer)'s circle size and slider shapes
        let lazer = mods & osm_beatmap::score::Mods::LAZER != 0;
        let lazer_points = lazer.then(|| osm_beatmap::lazer_curve::control_points(bm));
        let radius = if lazer {
            judge::lazer::map_radius(bm, mods)
        } else {
            df.circle_radius as f32
        };
        let bm_combo: Vec<(u8, u8, u8)> = (1..=8)
            .filter_map(|i| bm.colours.get(&format!("Combo{i}")).copied())
            .collect();
        let colours = if bm.has_colours {
            bm_combo.clone()
        } else {
            DEFAULT_COLOURS.to_vec()
        };
        // stable's combo numbering and colour index: the object after each break starts a combo; a spinner never advances the
        // index (before v9 it makes the next object start a combo); the first object's index is 1 + its skip
        let (mut ci, mut ci_plain, mut n, mut pending, mut brk) =
            (0usize, 0usize, 0, false, 0usize);
        let objs: Vec<Obj> = bm
            .hit_objects
            .iter()
            .enumerate()
            .map(|(i, h)| {
                let mut new_combo = h.new_combo;
                while brk < bm.breaks.len() && bm.breaks[brk].1 < h.time {
                    brk += 1;
                    new_combo = true
                }
                if matches!(h.kind, Kind::Spinner { .. }) {
                    if bm.format_version <= 8 {
                        pending = true
                    } else if new_combo {
                        ci += h.combo_skip as usize;
                        pending = true
                    }
                } else if pending || new_combo || i == 0 {
                    (ci, ci_plain, n, pending) =
                        (ci + 1 + h.combo_skip as usize, ci_plain + 1, 1, false);
                } else {
                    n += 1
                }
                let off = stacks[i] as f32 * (radius / 10.0);
                let slider = match &lazer_points {
                    Some((t, v)) => SliderInfo::lazer_with(bm, i, t, v),
                    None => SliderInfo::new(bm, i),
                };
                let end = match &h.kind {
                    Kind::Slider { .. } => slider.as_ref().map_or(h.time, |s| s.end_time),
                    Kind::Spinner { end_time } | Kind::Hold { end_time } => *end_time,
                    Kind::Circle => h.time,
                };
                let (x, y) = bm
                    .target
                    .as_ref()
                    .map_or((h.x as f32 - off, h.y as f32 - off), |g| g.pos[i]);
                Obj {
                    x,
                    y,
                    start: h.time,
                    end,
                    colour: if colours.is_empty() {
                        (255, 255, 255)
                    } else {
                        colours[ci % colours.len()]
                    },
                    combo_ix: ci,
                    combo_ix_plain: ci_plain,
                    combo_no: n,
                    new_combo: new_combo || i == 0,
                    long_body: slider
                        .as_ref()
                        .and_then(|s| slider_body::LongBody::new(&s.path)),
                    slider,
                    spinner: matches!(h.kind, Kind::Spinner { .. }),
                    req: if matches!(h.kind, Kind::Spinner { .. }) {
                        (((end - h.time) as f32 / 1000.0) as f64 * df.spinner_ratio) as i32
                    } else {
                        0
                    },
                }
            })
            .collect();
        let ((results, head_hit), spins) = (
            derive_results(objs.len(), &judged),
            derive_spins(objs.len(), &judged),
        );
        let span = (
            objs.first().map_or(0, |o| o.start),
            objs.iter().map(|o| o.end).max().unwrap_or(0),
        );
        let (kiai, kiai_beats) = kiai_timeline(bm, mods, span.1);
        let smoke_last = judged.inputs.iter().rposition(|i| i.keys & 16 != 0);
        let end_max = objs
            .iter()
            .scan(i32::MIN, |m, o| {
                *m = (*m).max(o.end);
                Some(*m)
            })
            .collect();
        let preempt = if bm.target.is_some() {
            osm_beatmap::target::PREEMPT
        } else {
            df.preempt
        };
        let target = bm.target.as_ref().map(|_| {
            objs.iter()
                .map(|o| {
                    osm_beatmap::slider::beat_length_at(&bm.timing_points, o.start as f64, false)
                        as i32
                })
                .collect()
        });
        let mut scene = Self {
            objs,
            judged,
            smoke_last,
            follow_ix,
            target,
            spins,
            results,
            head_hit,
            ev: EventCache::default(),
            end_max,
            mods,
            span,
            preempt,
            radius,
            cs_scale: difficulty::cs_scale(d("CircleSize", 5.0), mods),
            stack_offset: 0.0,
            windows: (df.hit300, df.hit100, df.hit50),
            kiai,
            kiai_longest: kiai_beats.iter().map(|b| b.1).max().unwrap_or(0),
            kiai_beats,
            snaking: true,
            snaking_out: false,
            combo_burst: false,
            combo_ball: true,
            key_overlay: true,
            key_overlay_on_top: false,
            mouse_lamps: true,
            cursor_sub_ms: false,
            cursor_smooth: false,
            ruleset_hud_off: false,
            interface: true,
            break_interface: vec![],
            lead_in: -skip::song_start(bm, preempt, 0),
            layers: (1.0, 1.0, 1.0),
            clock: None,
            spinner_spans: judge::spinner_spans(bm),
            breaks: if bm.metadata.get("Title").map(String::as_str) == Some("osu! tutorial") {
                vec![]
            } else {
                bm.breaks.clone()
            },
            bm_colours: bm.has_colours,
            // countdown on when the key is missing (stable's default)
            warnings: skinned::warning_flashes(
                &bm.breaks,
                span.0,
                preempt,
                countdown::Countdown::new(bm).is_some(),
            ),
            countdown: countdown::Countdown::new(bm),
            progress_bar: 1,
            score_meter: 2,
            score_meter_scale: 1.0,
            hud_info: Default::default(),
            live_pp: None,
            hit_lighting: true,
            my_pc_sucks: false,
            hidden_first_approach: true,
            cursor_out: None,
            mod_icons_at: None,
            mod_icons_stay: false,
            mod_half: 0,
            flashlight: None,
            knob_scale: None,
            completed: None,
            frozen: None,
            draws: Default::default(),
            mania: None,
            catch: None,
            taiko: None,
            tag: None,
            overlay_above: match bm
                .general
                .get("OverlayPosition")
                .map(|v| v.trim().to_ascii_lowercase())
                .as_deref()
            {
                Some("above" | "2") => Some(true),
                Some("below" | "1") => Some(false),
                _ => None,
            },
            bm_combo,
            beatmap_skin: true,
            bm_border: bm.colours.get("SliderBorder").copied(),
            bm_track: bm.colours.get("SliderTrackOverride").copied(),
        };
        scene.ev = scene.event_cache();
        scene
    }

    /// Makes this an osu!mania play's scene (or not): its combo bursts and Colour meter are mania's.
    /// What a lazer skin layout's text items show (`extras::hud_layout::Info::new`; the span and mods are the scene's).
    /// `avatar`, `flag`: the player's avatar and country flag, when known.
    pub fn set_hud_info(
        &mut self,
        bm: &Beatmap,
        unicode: bool,
        status: u8,
        stars_pp: Option<(f64, f64)>,
        player: String,
        avatar: Option<std::sync::Arc<osm_assets::Image>>,
        flag: Option<std::sync::Arc<osm_assets::Image>>,
    ) {
        self.hud_info = std::sync::Arc::new(extras::hud_layout::Info {
            avatar,
            flag,
            ..extras::hud_layout::Info::new(
                bm, self.mods, self.span, unicode, status, stars_pp, player,
            )
        });
    }
    /// The player's avatar, country and team flags for a layout's items, when they arrive after `set_hud_info`.
    pub fn set_hud_images(
        &mut self,
        avatar: Option<std::sync::Arc<osm_assets::Image>>,
        flag: Option<std::sync::Arc<osm_assets::Image>>,
        team: Option<std::sync::Arc<osm_assets::Image>>,
    ) {
        self.hud_info = std::sync::Arc::new(extras::hud_layout::Info {
            avatar,
            flag,
            team,
            ..(*self.hud_info).clone()
        });
    }
    /// The pp counter's calculation (`osm_beatmap::pp::Live`) for a layout that shows one.
    pub fn set_live_pp(&mut self, live: Option<osm_beatmap::pp::LiveFeed>) {
        self.live_pp =
            live.map(|l| std::sync::Arc::new((l, std::sync::Mutex::new((0, 0, (0, 0, 0))))));
    }

    /// The pp at `t`: each judged object's pp (worked out as the events come), rolled to over 1000 ms with an ease out like lazer's
    /// counter. None without a calculation.
    pub(crate) fn live_pp_at(&self, t: i32) -> Option<f64> {
        let (feed, sent) = &**self.live_pp.as_ref()?;
        let ev = &self.judged.events;
        // each new event's counts go to the calculation (events only grow; (sent events, running max combo))
        {
            let mut g = sent.lock().ok()?;
            let (seen, max_combo, (objects, ticks, ends)) = &mut *g;
            for e in ev.iter().skip(*seen) {
                *max_combo = (*max_combo).max(e.combo);
                // (under the Lazer mod slider heads have results too: the objects judged are the circle / slider / spinner results; its pp
                // also counts the slider ticks / repeats and tails hit)
                let lazer = self.judged.lazer.is_some().then(|| {
                    use osm_beatmap::judge::lazer::{LARGE_BONUS, SMALL_BONUS};
                    if matches!(e.part, Part::Circle | Part::Final)
                        || (e.part == Part::Spin && !matches!(e.code, SMALL_BONUS | LARGE_BONUS))
                    {
                        *objects += 1
                    }
                    if e.code > 0 && matches!(e.part, Part::Tick | Part::Repeat) {
                        *ticks += 1
                    }
                    if e.code > 0 && e.part == Part::End {
                        *ends += 1
                    }
                    (*ticks, *ends)
                });
                let n = if lazer.is_some() {
                    *objects as i32
                } else {
                    self.judged_count(e)
                };
                if n <= 0 {
                    continue;
                }
                feed.send(
                    e.t,
                    n as usize,
                    osm_beatmap::pp::Hits {
                        n300: e.n300 as u32,
                        n100: e.n100 as u32,
                        n50: e.n50 as u32,
                        geki: e.geki as u32,
                        katu: e.katu as u32,
                        miss: e.miss as u32,
                        max_combo: *max_combo as u32,
                        lazer_ticks: lazer,
                    },
                );
            }
            *seen = (*seen).max(ev.len());
        }
        let changes = feed.changes.lock().ok()?;
        let i = changes.partition_point(|c| c.0 <= t);
        // rolls restart from the shown value; the value before the last 32 changes is taken as settled (the ease out has long converged)
        let roll = |from: f64, to: f64, t0: i32, at: i32| {
            from + (to - from) * skinned::ease_out((at - t0) as f32 / 1000.0) as f64
        };
        let start = i.saturating_sub(32);
        let settled = if start == 0 {
            0.0
        } else {
            changes[start - 1].1
        };
        let (mut from, mut to, mut t0) = (settled, settled, None);
        for &(ct, v) in &changes[start..i] {
            from = t0.map_or(to, |t0| roll(from, to, t0, ct));
            (to, t0) = (v, Some(ct));
        }
        Some(t0.map_or(to, |t0| roll(from, to, t0, t)).round())
    }

    pub fn set_mania(&mut self, m: Option<mania::ManiaScene>) {
        self.mania = m;
        self.ev = self.event_cache()
    }
    pub fn mania(&self) -> Option<&mania::ManiaScene> {
        self.mania.as_ref()
    }
    pub fn mania_mut(&mut self) -> Option<&mut mania::ManiaScene> {
        self.mania.as_mut()
    }

    /// `EventCache` of the current event list.
    fn event_cache(&self) -> EventCache {
        let ev = &self.judged.events;
        let mut runs = Vec::with_capacity(ev.len());
        for (i, e) in ev.iter().enumerate() {
            runs.push(if i > 0 && (e.combo > 0) == (ev[i - 1].combo > 0) {
                runs[i - 1]
            } else {
                i
            })
        }
        let mania = self.mania.is_some();
        EventCache {
            bursts: self.compute_combo_bursts(),
            gains: ev
                .iter()
                .enumerate()
                .filter(|&(i, e)| {
                    let before = match i.checked_sub(1).map(|j| &ev[j]) {
                        Some(p) if p.t == e.t => p.hp,
                        _ => self.judged.hp_at(e.t - 1),
                    };
                    // catch: a tiny droplet doesn't bump the health bar
                    e.hp > before + 1e-9
                        && !(self.catch.is_some() && e.code == osm_beatmap::catch::judge::TINY)
                })
                .map(|(_, e)| (e.t, e.hp))
                .collect(),
            hits: if let Some(ts) = &self.taiko {
                // (taiko: the notes' hits, each press that scored)
                let objs = ts.objects();
                ev.iter()
                    .filter(|e| {
                        e.part == Part::Circle
                            && e.code > 0
                            && objs
                                .get(e.obj)
                                .is_some_and(|o| o.kind == osm_beatmap::taiko::TaikoKind::Circle)
                    })
                    .map(|e| (e.t, (e.t - objs[e.obj].start) as f32))
                    .collect()
            } else {
                ev.iter()
                    .filter(|e| {
                        matches!(e.part, Part::Circle | Part::Head)
                            && e.code > 0
                            && e.obj < self.objs.len()
                    })
                    .map(|e| (e.t, (e.t - self.objs[e.obj].start) as f32))
                    .collect()
            },
            meter: ev
                .iter()
                .filter(|e| {
                    e.code != 0 && !(mania && e.code == osm_beatmap::mania::judge::HOLD_BREAK)
                })
                .filter_map(|e| Some((e.t, skinned::meter_colour(e.code)?)))
                .collect(),
            runs,
            aim: self.aim_hits(),
            best_combo: ev
                .iter()
                .scan(0, |m, e| {
                    *m = (*m).max(e.combo);
                    Some(*m)
                })
                .collect(),
            grades: {
                let mut cur = osm_beatmap::score::grade(1, 0, 0, 0, self.mods);
                ev.iter()
                    .filter(|e| self.judged_count(e) > 0)
                    .filter_map(|e| {
                        let g = self.grade_of(e);
                        (g != cur).then(|| {
                            cur = g;
                            (e.t, g)
                        })
                    })
                    .collect()
            },
        }
    }

    /// Object `oi`'s follow-circle spans (from, to): ended ones, then one still tracking (as `Judged::follow_spans` filtered to it).
    fn follow_of(&self, oi: usize) -> impl Iterator<Item = (i32, i32)> + '_ {
        let ix = &self.follow_ix;
        let ended = &ix[ix.partition_point(|f| f.0 < oi)..ix.partition_point(|f| f.0 <= oi)];
        ended
            .iter()
            .chain(
                self.judged
                    .follow_parts()
                    .1
                    .iter()
                    .filter(move |f| f.0 == oi),
            )
            .map(|f| (f.1, f.2))
    }

    /// The objects' spans and combo colours, for the main thread's cursor sparkles.
    pub fn object_info(&self) -> ObjectInfo {
        ObjectInfo {
            spans: self
                .objs
                .iter()
                .map(|o| (o.start, o.end, o.slider.is_some(), o.spinner))
                .collect(),
            ix: self
                .objs
                .iter()
                .map(|o| (o.combo_ix, o.combo_ix_plain))
                .collect(),
            bm_combo: self.bm_combo.clone(),
            bm_colours: self.bm_colours,
        }
    }

    pub fn kiai_at(&self, t: i32) -> bool {
        self.kiai.iter().any(|k| (k.0..k.1).contains(&t))
    }
    pub fn kiai_starts(&self) -> impl Iterator<Item = i32> + '_ {
        self.kiai.iter().map(|k| k.0)
    }

    /// Replace the judging result (live play: a new snapshot every frame). A snapshot that leaves out the input frames this scene already
    /// has (`Session::snapshot_after`) gets them back from the previous result.
    pub fn update(&mut self, mut judged: Judged) {
        // a snapshot that judged nothing new shares the last one's lists: what was derived from them still holds
        let new_events = !judged.events.same(&self.judged.events);
        if new_events {
            (self.results, self.head_hit) = derive_results(self.objs.len(), &judged)
        }
        if !judged.spins.same(&self.judged.spins) {
            self.spins = derive_spins(self.objs.len(), &judged)
        }
        if !std::sync::Arc::ptr_eq(judged.follow_parts().0, self.judged.follow_parts().0) {
            self.follow_ix = follow_index(&judged)
        }
        let refresh = new_events || judged.fail != self.judged.fail;
        // the frames this scene has not seen yet start here
        let new = judged.inputs_from.min(self.judged.inputs.len());
        if judged.inputs_from > 0 {
            let mut inputs = std::mem::take(&mut self.judged.inputs);
            inputs.truncate(judged.inputs_from);
            inputs.append(&mut judged.inputs);
            (judged.inputs, judged.inputs_from) = (inputs, 0);
        }
        self.smoke_last = judged.inputs[new..]
            .iter()
            .rposition(|i| i.keys & 16 != 0)
            .map(|i| i + new)
            .or(self.smoke_last.filter(|&l| l < new));
        self.judged = judged;
        if refresh {
            self.ev = self.event_cache()
        }
    }

    /// Window pixel -> playfield coordinates for a `w` x `h` frame (inverse of the renderer's playfield transform).
    pub fn screen_to_field(x: f32, y: f32, w: usize, h: usize) -> (f32, f32) {
        let ratio = h as f32 / 480.0;
        let (ox, oy) = (
            (w as f32 - 512.0 * ratio) / 2.0,
            (h as f32 - 384.0 * ratio) / 4.0 * 3.0 - 16.0 * ratio,
        );
        ((x - ox) / ratio, (y - oy) / ratio)
    }

    /// What the judge made of the play (events, spinner frames, follow spans); used for audio.
    pub fn judged(&self) -> &Judged {
        &self.judged
    }

    pub fn score_at(&self, t: i32) -> i32 {
        self.judged.score_at(t)
    }

    /// (combo, time of the last change)
    pub fn combo_at(&self, t: i32) -> (i32, i32) {
        self.judged.combo_at(t)
    }

    /// Section pass / fail per break: (shown at, pass). Judged at the break's start (Player: song time past the first object, not
    /// failed): pass = real HP ≥ 100 (base ruleset). None on the "osu! tutorial" map.
    pub fn sections(&self) -> Vec<(i32, bool)> {
        // (taiko has none: its ruleset allows no warning arrows, which also gates the section results)
        if self.taiko.is_some() {
            return vec![];
        }
        self.breaks
            .iter()
            .filter(|b| b.0 > self.span.0 && !self.judged.fail.is_some_and(|f| f <= b.0))
            .filter_map(|&(s, e)| {
                skinned::section_time(s, e)
                    .map(|at| (at, self.judged.hp_at(s) >= self.passing_hp()))
            })
            .collect()
    }

    /// Player's pass state at `t`: true at the start, set to real HP ≥ 100 as each break past the first object starts
    /// before a fail.
    pub fn passing_at(&self, t: i32) -> bool {
        self.breaks
            .iter()
            .filter(|b| {
                b.0 > self.span.0 && b.0 <= t && !self.judged.fail.is_some_and(|f| f <= b.0)
            })
            .last()
            .is_none_or(|b| self.judged.hp_at(b.0) >= self.passing_hp())
    }

    /// HUD hide / show around the latest break started by `t`: hidden on the first frame of a break
    /// ([start, end], storyboard) past the first object, shown again on the first frame after it: (start, end + 1).
    pub fn hud_break(&self, t: i32) -> Option<(i32, i32)> {
        self.breaks
            .iter()
            .filter(|b| {
                b.0 > self.span.0 && b.0 <= t && !self.judged.fail.is_some_and(|f| f <= b.0)
            })
            .last()
            .map(|b| (b.0, b.1 + 1))
    }

    /// Break rank letters: (break start, end, grade) for breaks over 5000 ms starting past the
    /// first object, not failed, with more than 5 results judged; the grade as of the break start by the normal rule (never F there). None with
    /// Cinema or on the tutorial.
    /// Warning arrows shown at `t` (100 ms on / 100 off per blink).
    /// The warning arrows' flashes (start, blinks) replaced (a tag play's turns).
    pub fn set_warnings(&mut self, v: Vec<(i32, i32)>) {
        self.warnings = v
    }
    pub fn warning_on(&self, t: i32) -> bool {
        self.warnings
            .iter()
            .any(|&(s, n)| t >= s && (t - s) / 200 < n && (t - s) % 200 < 100)
    }

    /// This frame's interface toggle at song `t`: breaks that have begun keep the value they began with.
    pub fn set_interface(&mut self, on: bool, t: i32) {
        self.interface = on;
        for &(s, _) in self.breaks.iter().filter(|b| b.0 <= t) {
            if !self.break_interface.iter().any(|b| b.0 == s) {
                self.break_interface.push((s, on))
            }
        }
    }

    pub fn break_ranks(&self) -> Vec<(i32, i32, osm_beatmap::score::Grade)> {
        if self.mods & modselect::CINEMA != 0 {
            return vec![];
        }
        self.breaks
            .iter()
            .filter(|b| {
                b.1 - b.0 > 5000 && b.0 > self.span.0 && !self.judged.fail.is_some_and(|f| f <= b.0)
            })
            .filter_map(|&(s, e)| {
                let ev = &self.judged.events;
                let last = ev[..ev.partition_point(|x| x.t <= s)].last()?;
                (self.judged_count(last) > 5).then(|| (s, e, self.grade_of(last)))
            })
            .collect()
    }

    /// The objects judged as of event `e` (its running counts: catch adds missed droplets, mania its 320s and 200s).
    pub(crate) fn judged_count(&self, e: &judge::Event) -> i32 {
        e.n300
            + e.n100
            + e.n50
            + e.miss
            + if self.judged.mania.is_some() {
                e.geki + e.katu
            } else if self.judged.catch.is_some() {
                e.katu
            } else {
                0
            }
    }

    /// The grade of the running counts at event `e`.
    pub(crate) fn grade_of(&self, e: &judge::Event) -> osm_beatmap::score::Grade {
        if self.judged.catch.is_some() {
            return osm_beatmap::catch::judge::grade(e, self.mods);
        }
        if let Some(m) = &self.judged.mania {
            return osm_beatmap::mania::judge::grade(e, m.v2, self.mods);
        }
        if let Some(l) = &self.judged.lazer {
            // (an event of the list: its index from its address; anything else: the last event by then)
            let ev = &self.judged.events;
            let at = (e as *const judge::Event as usize).wrapping_sub(ev.as_ptr() as usize)
                / std::mem::size_of::<judge::Event>();
            let i = Some(at)
                .filter(|&i| ev.get(i).is_some_and(|x| std::ptr::eq(x, e)))
                .or_else(|| ev.partition_point(|x| x.t <= e.t).checked_sub(1));
            return osm_beatmap::judge::lazer::grade(
                i.and_then(|i| l.accuracy.get(i)).copied().unwrap_or(1.0),
                e.miss,
                self.mods,
            );
        }
        // (Target Practice: the score isn't perfect until the play completes)
        if self.judged.target.is_some() {
            return osm_beatmap::score::target_grade(
                self.judged.target_accuracy(e),
                e.n50,
                e.n300 + e.n100 + e.n50 + e.miss,
                false,
                self.mods,
            );
        }
        osm_beatmap::score::grade(e.n300, e.n100, e.n50, e.miss, self.mods)
    }

    /// (time, combo) of each combo burst; none with Cinema
    /// When a spinner is Player's current object at `t`: its (rotation count, required rotations) as of its last update.
    pub fn spinning_at(&self, t: i32) -> Option<(i32, i32)> {
        self.spinner_spans
            .iter()
            .find(|s| (s.0..s.1).contains(&t))?;
        let i = self
            .objs
            .iter()
            .position(|o| o.spinner && o.start <= t && t <= o.end + 1)?;
        Some(
            self.spins[i]
                .iter()
                .rev()
                .find(|s| s.t <= t)
                .map_or((0, self.objs[i].req), |s| (s.rot as i32, s.req)),
        )
    }

    pub fn combo_bursts(&self) -> &[(i32, i32)] {
        &self.ev.bursts
    }

    fn compute_combo_bursts(&self) -> Vec<(i32, i32)> {
        if self.mods & modselect::CINEMA != 0 {
            return vec![];
        }
        let rate = osm_beatmap::score::to_rate(1.0, self.mods);
        if self.mania.is_some() {
            return judge::combo_bursts_mania(judge::update_combos(&self.judged.events), rate);
        }
        // taiko's milestones: 50, then every hundred
        if self.taiko.is_some() {
            let mut last = 0;
            return judge::update_combos(&self.judged.events)
                .filter(|&(_, c)| {
                    let hit = c != last && (c == 50 || (c > 99 && c % 100 == 0));
                    last = c;
                    hit
                })
                .collect();
        }
        self.judged.combo_bursts(&self.spinner_spans, rate)
    }

    /// The HP a break needs for a section pass (stable's `IsPassing`): 100, mania 160.
    fn passing_hp(&self) -> f64 {
        if self.mania.is_some() {
            160.0
        } else {
            100.0
        }
    }

    pub fn accuracy_at(&self, t: i32) -> f64 {
        self.judged.accuracy_at(t)
    }

    /// real HP 0..200
    pub fn hp_at(&self, t: i32) -> f64 {
        self.judged.hp_at(t)
    }

    /// replay key bits (M1=1 M2=2 K1=4 K2=8)
    pub fn keys_at(&self, t: i32) -> i32 {
        self.judged.keys_at(t)
    }

    /// Render the playfield at song time `t` (ms) into a `w*h` buffer.
    pub fn render(&self, t: i32, w: usize, h: usize) -> Vec<u32> {
        let mut buf = vec![BG; w * h];
        let s = (w as f32 / 640.0).min(h as f32 / 480.0);
        let (ox, oy) = ((w as f32 - 512.0 * s) / 2.0, (h as f32 - 384.0 * s) / 2.0);
        let r = self.radius * s;
        let _ = self.stack_offset;
        for o in self.objs.iter().rev() {
            let fade_out = if o.slider.is_some() || o.end > o.start {
                200
            } else {
                150
            };
            if t < o.start - self.preempt || t > o.end + fade_out {
                continue;
            }
            let a_in = ((t - (o.start - self.preempt)) as f32 / 400.0).clamp(0.0, 1.0);
            let a_out = if t > o.end {
                1.0 - (t - o.end) as f32 / fade_out as f32
            } else {
                1.0
            };
            let alpha = a_in * a_out;
            let c = rgb(o.colour);
            if let Some(sl) = &o.slider {
                // body: stamp discs along the polyline
                for seg in sl.path.windows(2) {
                    let (a, b) = (seg[0], seg[1]);
                    let n = (((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt() * s)
                        .ceil()
                        .max(1.0) as i32;
                    for i in 0..=n {
                        let f = i as f32 / n as f32;
                        disc(
                            &mut buf,
                            w,
                            h,
                            ox + (a.0 + (b.0 - a.0) * f) * s,
                            oy + (a.1 + (b.1 - a.1) * f) * s,
                            r * 0.9,
                            0x00_30_30_40,
                            alpha * 0.8,
                        );
                    }
                }
                if t >= o.start && t <= o.end {
                    let p = sl.position_at(t);
                    disc(
                        &mut buf,
                        w,
                        h,
                        ox + p.0 * s,
                        oy + p.1 * s,
                        r,
                        0x00_ff_ff_ff,
                        0.5,
                    );
                }
            }
            let (cx, cy) = (ox + o.x * s, oy + o.y * s);
            if o.end == o.start || o.slider.is_some() {
                disc(&mut buf, w, h, cx, cy, r, c, alpha);
                ring(
                    &mut buf,
                    w,
                    h,
                    cx,
                    cy,
                    r,
                    (r * 0.08).max(1.0),
                    0x00_ff_ff_ff,
                    alpha,
                );
            }
            if t < o.start {
                let k = 1.0 + 3.0 * (o.start - t) as f32 / self.preempt as f32;
                ring(&mut buf, w, h, cx, cy, r * k, (r * 0.06).max(1.0), c, alpha);
            }
            let _ = o.combo_no; // shortcut: combo numbers need a font; not drawn yet
        }
        buf
    }
}

fn rgb(c: (u8, u8, u8)) -> u32 {
    (c.0 as u32) << 16 | (c.1 as u32) << 8 | c.2 as u32
}

fn blend(dst: u32, src: u32, a: f32) -> u32 {
    let m = |sh: u32| {
        let d = ((dst >> sh) & 255) as f32;
        let s = ((src >> sh) & 255) as f32;
        (d + (s - d) * a) as u32 & 255
    };
    m(16) << 16 | m(8) << 8 | m(0)
}

fn disc(buf: &mut [u32], w: usize, h: usize, cx: f32, cy: f32, r: f32, c: u32, a: f32) {
    for y in ((cy - r).floor().max(0.0) as usize)..=((cy + r).ceil().min(h as f32 - 1.0) as usize) {
        for x in
            ((cx - r).floor().max(0.0) as usize)..=((cx + r).ceil().min(w as f32 - 1.0) as usize)
        {
            if (x as f32 - cx).powi(2) + (y as f32 - cy).powi(2) <= r * r {
                buf[y * w + x] = blend(buf[y * w + x], c, a)
            }
        }
    }
}

fn ring(buf: &mut [u32], w: usize, h: usize, cx: f32, cy: f32, r: f32, th: f32, c: u32, a: f32) {
    let ro = r + th / 2.0;
    for y in ((cy - ro).floor().max(0.0) as usize)..=((cy + ro).ceil().min(h as f32 - 1.0) as usize)
    {
        for x in
            ((cx - ro).floor().max(0.0) as usize)..=((cx + ro).ceil().min(w as f32 - 1.0) as usize)
        {
            let d = ((x as f32 - cx).powi(2) + (y as f32 - cy).powi(2)).sqrt();
            if (d - r).abs() <= th / 2.0 {
                buf[y * w + x] = blend(buf[y * w + x], c, a)
            }
        }
    }
}

/// Binary PPM (P6) bytes, for viewing/diffing frames without a window.
/// stable's `WidthScaled`: the window width in virtual units (480 high) rounded up, e.g. 854 at 1920x1080. Stable positions
/// left-anchored things with it (`WidthScaled - n`, `WidthScaled / 2`); right-anchored ones use the real width.
pub(crate) fn width_scaled(vw: f32) -> f32 {
    vw.ceil()
}
/// `WidthScaled / 2` (integer division).
pub(crate) fn half_width_scaled(vw: f32) -> f32 {
    (vw.ceil() / 2.0).floor()
}

pub fn to_ppm(buf: &[u32], w: usize, h: usize) -> Vec<u8> {
    let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
    for p in buf {
        out.extend([(p >> 16) as u8, (p >> 8) as u8, *p as u8])
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bm() -> Beatmap {
        osm_beatmap::parse("osu file format v14\n[General]\nStackLeniency: 0.7\n[Difficulty]\nCircleSize:4\nOverallDifficulty:5\nApproachRate:9\nSliderMultiplier:1\nSliderTickRate:1\n[TimingPoints]\n0,1000,4,1,0,100,1,0\n[HitObjects]\n256,192,2000,1,0,0:0:0:0:\n100,100,3000,2,0,L|200:100,1,100\n")
    }

    #[test]
    fn update_keeps_the_frames_a_snapshot_leaves_out() {
        use osm_beatmap::judge::{Input, Opts, Session};
        let bm = bm();
        let mut session = Session::new(&bm, 0, Opts::default());
        let mut scene = Scene::from_judged(&bm, 0, session.snapshot(&bm, true));
        let mut sent = session.input_count();
        for t in 0..300 {
            session.push(Input {
                t,
                x: t as f32,
                y: 0.0,
                keys: (t / 50 % 2),
            });
            session.advance_to(t + 1);
            if t % 7 == 0 {
                scene.update(session.snapshot_after(&bm, true, sent));
                sent = session.input_count()
            }
        }
        scene.update(session.snapshot_after(&bm, true, sent));
        let full = session.snapshot(&bm, true);
        let key = |j: &Judged| {
            (
                j.inputs
                    .iter()
                    .map(|i| (i.t, i.x, i.keys))
                    .collect::<Vec<_>>(),
                j.inputs_from,
                j.key_spans().clone(),
                j.events.len(),
            )
        };
        assert_eq!(key(scene.judged()), key(&full));
    }

    #[test]
    fn kiai_sections_and_beats() {
        // kiai on at 1000 (red line), off at 2500 (green line); 500 ms beats
        let bm = osm_beatmap::parse("osu file format v14\n[TimingPoints]\n0,500,4,1,0,100,1,0\n1000,500,4,1,0,100,1,1\n2500,-100,4,1,0,100,0,0\n[HitObjects]\n256,192,3000,1,0,0:0:0:0:\n");
        let (k, b) = kiai_timeline(&bm, 0, 3000);
        assert_eq!(k, vec![(1000, 2500)]);
        assert_eq!(b, vec![(1000, 375), (1500, 375), (2000, 375)]);
        assert_eq!(
            kiai_timeline(&bm, 0x40, 3000).1[0],
            (1000, 250),
            "DT shortens the flash"
        );
        // next to no time a beat: one each ms, and it ends
        let bm = osm_beatmap::parse("osu file format v14\n[TimingPoints]\n0,1E-298,4,1,0,100,1,0\n1000,1E-298,4,1,0,100,1,1\n1003,500,4,1,0,100,1,0\n[HitObjects]\n256,192,3000,1,0,0:0:0:0:\n");
        assert_eq!(
            kiai_timeline(&bm, 0, 3000).1,
            [(1000, 0), (1001, 0), (1002, 0)]
        );
    }

    #[test]
    fn circle_visible_only_in_window() {
        let s = Scene::new(&bm(), 0);
        let (w, h) = (640, 480);
        let centre = 240 * w + 320; // playfield centre = (256,192) at scale 1
        assert_eq!(s.render(0, w, h)[centre], BG, "before preempt");
        assert_ne!(s.render(1800, w, h)[centre], BG, "visible");
        assert_eq!(s.render(2500, w, h)[centre], BG, "after fade out");
    }

    #[test]
    fn slider_body_and_ball_drawn() {
        let s = Scene::new(&bm(), 0);
        let (w, h) = (640, 480);
        let f = s.render(3500, w, h); // mid-slide: path (100,100)->(200,100); playfield offset (64,48)
        assert_ne!(f[(48 + 100) * w + 64 + 150], BG);
        assert!(
            s.render(500, w, h).iter().all(|&p| p == BG),
            "nothing before the first preempt"
        );
    }

    #[test]
    fn beats_on_finds_every_flashing_beat() {
        let beats: Vec<(i32, i32)> = (0..300).map(|i| (i * 7, i % 40)).collect();
        for t in -5..2200 {
            let on = |b: &&(i32, i32)| t >= b.0 && t < b.0 + 2 * b.1.max(25);
            let all: Vec<_> = beats.iter().filter(on).collect();
            let fast: Vec<_> = beats_on(&beats, 39, t).iter().filter(on).collect();
            assert_eq!(all, fast, "{t}");
        }
    }

    #[test]
    fn snaking_out_cuts_at_the_ball() {
        let mut s = Scene::new(&bm(), 0);
        let i = s.objs.iter().position(|o| o.slider.is_some()).unwrap();
        let sl = s.objs[i].slider.clone().unwrap();
        let mid = (sl.start + sl.end_time) / 2;
        assert_eq!(
            s.body_path(i, sl.start, &sl, mid).len(),
            sl.path.len(),
            "off: the whole body"
        );
        s.snaking_out = true;
        assert_eq!(s.body_path(i, sl.start, &sl, mid)[0], sl.ball_at(mid));
        // a missed head still snakes out (stable's ball moves anyway), except under the Lazer mod
        s.head_hit[i] = Some((sl.start, false));
        assert_eq!(s.body_path(i, sl.start, &sl, mid)[0], sl.ball_at(mid));
        s.mods |= crate::modselect::LAZER;
        assert_eq!(
            s.body_path(i, sl.start, &sl, mid).len(),
            sl.path.len(),
            "Lazer mod: a missed head keeps the whole body"
        );
    }

    #[test]
    fn follow_points_between_circles() {
        // circles 200 px apart, 1000 ms apart: dots at d = 48, 80, ..., 144 (< 200 - 32); the third circle starts a new combo
        let bm = osm_beatmap::parse("osu file format v14\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n100,100,1000,1,0,0:0:0:0:\n300,100,2000,1,0,0:0:0:0:\n100,300,3000,5,0,0:0:0:0:\n");
        let s = Scene::new(&bm, 0);
        // d = 48 -> T = 1240: fully in at 1000 (eased into place), half out at 1440
        let at = |t| {
            s.follow_points(t, true)
                .into_iter()
                .find(|p| (p.0 - 148.0).abs() < 0.01)
                .unwrap()
        };
        assert_eq!(s.follow_points(1000, true).len(), 4);
        assert_eq!((at(1000).3, at(1000).4), (1.0, 1.0));
        assert!((at(1440).3 - 0.5).abs() < 1e-3);
        assert!(
            s.follow_points(2500, true).is_empty(),
            "no points into a new combo"
        );
    }

    #[test]
    fn ppm_header() {
        assert!(to_ppm(&[0; 6], 3, 2).starts_with(b"P6\n3 2\n255\n"));
    }
}
