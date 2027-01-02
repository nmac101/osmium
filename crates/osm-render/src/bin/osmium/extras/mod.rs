//! The game binary's osmium!-only screens and tools (none of it runs with `LEGACY=1`): add-ons, video export, osu!(lazer)'s intros and mode change sounds,
//! and how osmium's own options are read from the cfg.
pub mod addons;
pub mod beatmap_source;
pub mod export;
#[cfg(not(any(target_os = "wasi", target_os = "cafe")))]
pub mod install_download;
pub mod lazer_intro;
pub mod ruleset_sounds;
pub mod score_pp;
pub mod skin_import;
use super::options;

/// osmium's hit object brightness (Options > Gameplay, 0-100 % on the screen's own brightness scale; 0 = off; LEGACY=1: off): the light
/// factor showing hit objects and the cursor as the screen would at that brightness, the rest staying at the brightness it has; 1 when off
/// or no screen brightness can be controlled. Asks the system (a few ms): once per play.
pub fn object_target(cfg: &options::Cfg) -> f32 {
    let p = if osm_render::extras::enabled() {
        cfg.num("HitObjectLevel", 0.0).clamp(0.0, 100.0) as f32
    } else {
        0.0
    };
    if p <= 0.0 {
        return 1.0;
    }
    osm_render::extras::brightness::factor_to(p / 100.0).unwrap_or(1.0)
}

/// osmium's custom speeds (Options > Gameplay): the Double Time / Nightcore and Half Time rates, to the hundredth; stable's 1.5 / 0.75
/// with `LEGACY=1`.
pub fn user_rates(cfg: &options::Cfg) -> (f64, f64) {
    if !osm_render::extras::enabled() {
        return osm_beatmap::score::STABLE_RATES;
    }
    let r =
        |k: &str, d: f64, lo: f64, hi: f64| (cfg.num(k, d).clamp(lo, hi) * 100.0).round() / 100.0;
    (
        r("RateDoubleTime", 1.5, 1.01, 2.0),
        r("RateHalfTime", 0.75, 0.5, 0.99),
    )
}

/// osu!(lazer)'s preview of the speed mods (Options > Gameplay > Song Select, default on; `LEGACY=1`: off): the (tempo, frequency) the
/// song plays at in song select and match setup with `mods`, as in play: DT / HT change the tempo, NC the frequency (its pitch too).
pub fn preview_speed(cfg: &options::Cfg, mods: i32) -> (f64, f64) {
    use osm_beatmap::score::Mods;
    if !osm_render::extras::enabled() || !cfg.bool("PreviewSpeedMods", true) {
        return (1.0, 1.0);
    }
    let (dt, ht) = user_rates(cfg);
    let rate = if mods & Mods::DOUBLE_TIME != 0 {
        dt
    } else if mods & Mods::HALF_TIME != 0 {
        ht
    } else {
        1.0
    };
    if mods & osm_render::modselect::NC != 0 {
        (1.0, rate)
    } else {
        (rate, 1.0)
    }
}

/// osmium's HDR output option (Options > Graphics, default on; read at start: the window's buffers depend on it).
pub fn hdr_output(cfg: &options::Cfg) -> bool {
    osm_render::extras::enabled() && cfg.bool("HdrOutput", true)
}

/// The Threading mode option: multi-threaded unless the cfg says SingleThread (stable mode, `LEGACY=1`: always single-threaded).
pub fn multi_threaded(cfg: &options::Cfg) -> bool {
    osm_render::extras::enabled()
        && cfg.str("ThreadingMode").unwrap_or("MultiThreaded") == "MultiThreaded"
}
