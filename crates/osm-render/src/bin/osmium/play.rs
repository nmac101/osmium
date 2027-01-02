use super::*;
#[path = "tag_play.rs"]
mod tag_play;

/// stable's fail animation clock: each 60 Hz tick while the BASS frequency is above 101 it is applied to the music
/// and lowered by 300 (pitch and speed drop together); then the fail menu opens. It starts from the file's own frequency (`initial`),
/// so 48 kHz files fail ~9 % slower than 44.1 kHz ones. `rate` = music speed since the tick at wall ms `last`, when the song time was `song`.
/// The tempo (DT / HT) stays while the frequency drops; NC's raised frequency is replaced by the file's at the first tick.
pub(crate) struct Fail {
    pub(crate) freq: f64,
    pub(crate) initial: f64,
    pub(crate) tempo: f64,
    pub(crate) rate: f64,
    pub(crate) ticks: u32,
    pub(crate) last: f64,
    pub(crate) song: f64,
    /// wall ms of the fail
    pub(crate) t0: f64,
}

impl Fail {
    const TICK: f64 = 1000.0 / 60.0;
    /// The replay speed changed the tempo mid-fail: the song time goes on at the new rate from `now` (the ticks keep their times);
    /// returns the song time then.
    pub(crate) fn retempo(&mut self, now: f64, tempo: f64) -> f64 {
        let song = self.song_at(now);
        self.rate *= tempo / self.tempo;
        self.tempo = tempo;
        self.song = song - (now - self.last).max(0.0) * self.rate;
        song
    }
    /// The music's frequency now, relative to the file's (the last tick's).
    pub(crate) fn freq_ratio(&self) -> f64 {
        if self.ticks == 0 {
            1.0
        } else {
            (self.freq + 300.0) / self.initial
        }
    }
    pub(crate) fn song_at(&self, now: f64) -> f64 {
        self.song + (now - self.last).max(0.0) * self.rate
    }
    /// Animation ticks at `now`, fractional (drawn smoothly; stable's whole ticks with `extras` off), stopping where the ticks stopped.
    pub(crate) fn anim(&self, now: f64) -> f32 {
        let k = ((now - self.t0) / Self::TICK).clamp(0.0, self.ticks as f64);
        (if osm_render::extras::enabled() {
            k
        } else {
            k.floor()
        }) as f32
    }
    /// Runs the ticks due by `now`; true once the menu should open.
    pub(crate) fn advance(&mut self, now: f64, mut set_rate: impl FnMut(f64)) -> bool {
        while now >= self.last + Self::TICK || self.ticks == 0 {
            let at = if self.ticks == 0 {
                now
            } else {
                self.last + Self::TICK
            };
            if self.freq <= 101.0 {
                return true;
            }
            (self.song, self.last) = (self.song_at(at), at);
            set_rate(self.freq / self.initial);
            self.rate = self.tempo * self.freq / self.initial;
            self.freq -= 300.0;
            self.ticks += 1;
        }
        false
    }
}

/// The epilepsy warning (`EpilepsyWarning: 1`, not on a retry): the built-in `epilepsy` sprite at the screen centre in the Player's
/// metadata layer, fading in over 200 ms as the Player starts and out over [3000, 3400]; an intro skip fades it out over 200 ms from
/// where it is.
pub(crate) struct Epilepsy {
    pub(crate) img: Arc<osm_assets::Image>,
    pub(crate) scale: u32,
    pub(crate) start: f64,
    pub(crate) out: Option<(f64, f32)>,
}

impl Epilepsy {
    pub(crate) fn alpha(&self, now: f64) -> f32 {
        let a = ((now - self.start) / 200.0)
            .clamp(0.0, 1.0)
            .min(1.0 - ((now - self.start - 3000.0) / 400.0).clamp(0.0, 1.0))
            as f32;
        self.out.map_or(a, |(t, a0)| {
            a0 * (1.0 - ((now - t) / 200.0).clamp(0.0, 1.0) as f32)
        })
    }
    pub(crate) fn skip(&mut self, now: f64) {
        if self.out.is_none() {
            self.out = Some((now, self.alpha(now)))
        }
    }
    /// In the metadata layer (right above the song title, under the hit objects), darkened like it; while the map is still loading
    /// stable draws that layer again over everything, so it goes under the cursor then.
    pub(crate) fn draw(&self, cv: &mut osm_render::draw::Canvas, now: f64, loaded: bool) {
        let a = self.alpha(now);
        if a <= 0.0 {
            return;
        }
        let k = cv.h as f32 / 480.0 * 0.625 / self.scale as f32;
        let at = if loaded {
            cv.under
        } else {
            cv.cursor.unwrap_or(cv.cmds.len())
        }
        .min(cv.cmds.len());
        cv.cmds.insert(
            at,
            osm_render::draw::Cmd::Sprite {
                img: self.img.clone(),
                cx: cv.w as f32 / 2.0,
                cy: cv.h as f32 / 2.0,
                w: self.img.w as f32 * k,
                h: self.img.h as f32 * k,
                ang: 0.0,
                uv: [0.0, 0.0, 1.0, 1.0],
                tint: [1.0 - cv.metadata_dark; 3],
                alpha: a,
                additive: false,
            },
        );
        for c in [cv.cursor.as_mut(), cv.hud.as_mut(), Some(&mut cv.overlay)]
            .into_iter()
            .flatten()
            .filter(|c| **c >= at)
        {
            *c += 1
        }
    }
}

/// stable's bloom renderer alpha: a static (0.2 at start-up) every bloom effect sets, so a fail fades its blur in from what the last
/// effect left (`game`'s render thread).
pub(crate) static BLOOM_ALPHA: std::sync::atomic::AtomicU32 =
    std::sync::atomic::AtomicU32::new(0x3E4CCCCD);

/// The map's storyboard file "Artist - Title (Creator).osb", named from the .osu's headers (`src`), in its `folder`.
pub(crate) fn read_osb(src: &str, folder: &Path) -> Option<Vec<u8>> {
    let head = osm_beatmap::parse(src);
    let m = |k: &str| head.metadata.get(k).map_or("", |s| s.as_str());
    let name = osm_beatmap::storyboard::osb_name(m("Artist"), m("Title"), m("Creator"), {
        // the audio file's name without its folder (either separator) and extension
        let f = head
            .general
            .get("AudioFilename")
            .map_or("", |s| s.as_str())
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or("");
        f.rfind('.').map_or(f, |i| &f[..i])
    });
    osm_render::storyboard::find_ci(folder, &name).and_then(|p| std::fs::read(p).ok())
}

/// The gameplay options a play's scene takes from the cfg (game and video export).
pub(crate) fn scene_options(scene: &mut Scene, cfg: &options::Cfg) {
    scene.snaking = cfg.bool("SnakingSliders", true);
    scene.snaking_out = osm_render::extras::enabled() && cfg.bool("SnakingOutSliders", false);
    scene.hidden_first_approach = cfg.bool("HiddenShowFirstApproach", true);
    scene.progress_bar = match cfg.str("ProgressBarType") {
        Some("Off" | "0") => 0,
        Some("TopRight" | "2") => 2,
        Some("BottomRight" | "3") => 3,
        Some("Bottom" | "4") => 4,
        _ => 1,
    };
    scene.combo_burst = cfg.bool("ComboBurst", false);
    scene.score_meter = match cfg.str("ScoreMeter") {
        Some("None" | "0") => 0,
        Some("Colour" | "1") => 1,
        _ => 2,
    };
    scene.score_meter_scale = cfg.num("ScoreMeterScale", 1.0).clamp(0.5, 5.0) as f32;
    scene.hit_lighting = cfg.bool("HitLighting", true);
    scene.my_pc_sucks = cfg.bool("MyPcSucks", false);
    scene.combo_ball = cfg.bool("ComboColourSliderBall", true);
}

/// The Player's frame under its own overlays (game and video export): the scene at song time `t`, the background / storyboard under it
/// (`wall`: game clock ms) and stable's bloom pass. `fail`: fail animation ticks; `bloom`: cfg Shaders (not paused); `fade`: a screen
/// fade's bloom (alpha, transition idle); `dim`: the dim level; `music_hz`: the music file's rate; `fail_alpha_from`: the shared alpha when
/// failing started.
#[allow(clippy::too_many_arguments)]
pub(crate) fn play_frame(
    scene: &Scene,
    bg: &mut osm_render::playbg::PlayBg,
    sprites: &osm_render::skinned::Sprites,
    t: i32,
    wall: f64,
    (w, h): (usize, usize),
    fail: f32,
    bloom: bool,
    fade: Option<(f32, bool)>,
    mods: i32,
    dim: f64,
    music_hz: f32,
    fail_alpha_from: &mut Option<f32>,
) -> osm_render::draw::Canvas {
    let mut cv = scene.draw_skinned_failing(t, w, h, sprites, fail);
    let bursts: Vec<i32> = scene.combo_bursts().iter().map(|b| b.0).collect();
    bg.draw(
        &mut cv,
        t,
        wall,
        &bursts,
        scene.spinner_cover(t, sprites, fail),
    );
    // Player flash (below the low-HP and spinner cases): 1 at a combo burst (dim level < 100) or a kiai start (the fountain, any
    // dim), −0.05 per 60 Hz frame; additive bloom at 0.2 of it
    let burst = bursts
        .iter()
        .copied()
        .filter(|&b| b <= t && dim < 100.0)
        .max();
    let flash = burst
        .into_iter()
        .chain(scene.kiai_starts().filter(|&k| k <= t))
        .max()
        .map_or(0.0, |s| (1.0 - (t - s) as f32 * 0.003).max(0.0));
    // stable's bloom pass (UpdateBloomEffects), one alpha shared by all its uses and kept across plays (`BLOOM_ALPHA`):
    // - real HP < 40 (not NoFail / Relax / Autopilot): the frame again through the bloom shader, red + (40 − shown HP) / 160, alpha 1;
    //   while failing the blur widens with the dropping frequency (0.006 · (initial − freq) / initial, initial = the file's rate) and
    //   the alpha climbs 0.01 per 60 Hz frame from wherever the last effect left it
    // - else a spinner as the current object, unless a screen fade set the pass this frame: additive, 0.008,
    //   alpha min(0.5, (rotations − required + 1) / (0.6 · required))
    // - else the combo-burst flash: additive, alpha 0.2 of it
    // - else no pass, which also cancels a screen fade's
    // `fade` (alpha, transition idle): the screen fade's pass, set earlier in the same update (it writes the shared alpha); the
    // low-HP case needs the transition idle. Failing under a fade: stable's 60 Hz ticks re-set the fail pass, every other update
    // keeps the fade's (0.004, its alpha) with the last red tint; drawn as the latter, the climb continuing from the fade's alpha.
    let mut a = fade.map_or(f32::from_bits(BLOOM_ALPHA.load(Relaxed)), |f| f.0);
    if bloom && scene.hp_at(t) < 40.0 && mods & (1 | 128 | 8192) == 0 && fade.is_none_or(|f| f.1) {
        let red = ((40.0 - scene.judged().hp_display_at(t)) / 160.0).max(0.0) as f32;
        let mag = if fail > 0.0 && fade.is_some() {
            *fail_alpha_from = Some(a - 0.01 * fail.floor());
            0.004
        } else if fail > 0.0 {
            let from = *fail_alpha_from.get_or_insert(a);
            a = (from + 0.01 * fail.floor()).min(1.0);
            0.006 * 300.0 * fail.floor() / music_hz
        } else {
            a = 1.0;
            0.0001
        };
        cv.cmds.push(osm_render::draw::Cmd::Bloom {
            mag,
            alpha: a,
            redtint: red,
            additive: false,
        });
    } else if let Some((rot, req)) = scene.spinning_at(t).filter(|_| bloom && fade.is_none()) {
        a = ((rot.abs() - req + 1) as f32 / (req as f32 * 0.6)).clamp(0.0, 0.5);
        cv.cmds.push(osm_render::draw::Cmd::Bloom {
            mag: 0.008,
            alpha: a,
            redtint: 0.0,
            additive: true,
        });
    } else if bloom && flash > 0.0 {
        a = flash * 0.2;
        cv.cmds.push(osm_render::draw::Cmd::Bloom {
            mag: 0.0001,
            alpha: a,
            redtint: 0.0,
            additive: true,
        });
    }
    BLOOM_ALPHA.store(a.to_bits(), Relaxed);
    cv
}

/// stable's play seed (mania's Random mod): the game clock at a play's start, kept for Auto and replays.
pub(crate) static PLAY_SEED: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

/// The play mode song select left (cfg `LastPlayMode`: enum name, or its number).
/// A taiko replay frame's position (stable's taiko ruleset cursor): x 0 with a first button (Left1 / Right1) held, 640 with only a second
/// one, else 320; y 9999.
pub(crate) fn taiko_frame_pos(keys: i32) -> (f32, f32) {
    (
        if keys & 3 != 0 {
            0.0
        } else if keys & 12 != 0 {
            640.0
        } else {
            320.0
        },
        9999.0,
    )
}

pub(crate) fn last_play_mode(ctx: &Ctx) -> i32 {
    let o = ctx.opts.borrow();
    let lpm = o.cfg.str("LastPlayMode").unwrap_or("Osu");
    osm_render::select::MODE_CFG
        .iter()
        .position(|m| m.eq_ignore_ascii_case(lpm.trim()))
        .map(|i| i as i32)
        .or_else(|| lpm.trim().parse().ok().filter(|m| (0..4).contains(m)))
        .unwrap_or(0)
}

/// cfg ManiaSpeed (1..40, a stored 1 reads as 12).
pub(crate) fn mania_speed(ctx: &Ctx) -> i32 {
    let v = ctx
        .opts
        .borrow()
        .cfg
        .num("ManiaSpeed", 12.0)
        .clamp(1.0, 40.0) as i32;
    if v == 1 {
        12
    } else {
        v
    }
}

/// A map's mania scroll speed: osu!.db's per-map one with UsePerBeatmapManiaSpeed (once saved), else cfg ManiaSpeed.
/// `sets`: the library (song select holds `ctx.sets` borrowed and passes its own)
pub(crate) fn map_mania_speed(
    ctx: &Ctx,
    sets: &[Vec<osm_render::select::Diff>],
    map_path: &Path,
) -> i32 {
    let per_map = ctx.opts.borrow().cfg.bool("UsePerBeatmapManiaSpeed", false);
    let map_speed = sets
        .iter()
        .flatten()
        .find(|d| d.path == map_path)
        .map_or(0, |d| d.mania_speed as i32);
    if per_map && map_speed > 0 {
        map_speed.clamp(1, 40)
    } else {
        mania_speed(ctx)
    }
}

/// "12 (fixed)" / "12 (BPM scale)": the speed and how it scales.
pub(crate) fn mania_speed_text(ctx: &Ctx, speed: i32) -> String {
    let o = ctx.opts.borrow();
    format!(
        "{speed} ({})",
        o.l(if o.cfg.bool("ManiaSpeedBPMScale", false) {
            "ConfigMania_BPMscale"
        } else {
            "ConfigMania_Fixed"
        })
    )
}

/// .NET's `List.BinarySearch` (the list need not be sorted; that changes what it finds, like stable).
pub(crate) fn net_binary_search(v: &[i32], x: i32) -> Option<usize> {
    let (mut lo, mut hi) = (0i32, v.len() as i32 - 1);
    while lo <= hi {
        let mid = lo + ((hi - lo) >> 1);
        match v[mid as usize].cmp(&x) {
            std::cmp::Ordering::Equal => return Some(mid as usize),
            std::cmp::Ordering::Less => lo = mid + 1,
            _ => hi = mid - 1,
        }
    }
    None
}

/// Plays `map_path` (`replay`: watches these recorded inputs instead); true = play it again (pause / fail menu or ranking Retry).
/// Where gameplay's draw lists are recorded (Options > Graphics > Threading mode).
pub(crate) enum Renderer {
    Thread(std::thread::JoinHandle<()>),
    Inline(Box<dyn FnMut() -> bool>),
}

impl Renderer {
    /// a snapshot was just posted: wake the draw thread (single-threaded: nothing yet, `flush` records it once the slot is unlocked)
    pub(crate) fn kick(&mut self) {
        if let Renderer::Thread(t) = self {
            t.thread().unpark()
        }
    }
    /// single-threaded: record the posted snapshot's draw list now (the slot's lock must be released)
    pub(crate) fn flush(&mut self) {
        if let Renderer::Inline(step) = self {
            step();
        }
    }
}

pub(crate) fn game(
    win: &mut Window,
    ctx: &Ctx,
    map_path: &Path,
    replay: Option<Vec<Input>>,
) -> bool {
    // stable builds the mania stage (and starts its key labels' fade) as its background load begins, before the map is read
    let entered = ctx.t0.elapsed().as_secs_f64() * 1000.0;
    close_options(ctx);
    // the loader runs from here until the Player's load completes (cleared on any way out)
    struct Loading<'a>(&'a std::cell::Cell<bool>);
    impl Drop for Loading<'_> {
        fn drop(&mut self) {
            self.0.set(false)
        }
    }
    ctx.bg_loading.set(true);
    let _loading = Loading(&ctx.bg_loading);
    // stable's replay start time (a skin preview: Auto from the preview point), reset once the Player loaded
    // the editor's test play starts where the editor was (it never fails, shows no ranking and records no score)
    let test = ctx.test_time.get();
    let start_at = test.unwrap_or_else(|| ctx.replay_start.take().max(0));
    // the skin preview keeps the options open (expanded) over the play
    if start_at > 0 && test.is_none() {
        ctx.opts
            .borrow_mut()
            .open(ctx.t0.elapsed().as_secs_f64() * 1000.0)
    }
    let (mut w, mut h) = win.get_size();
    // watching a replay drops Cinema (and Auto with it) from the selected mods
    if replay.is_some() && ctx.mods.get() & osm_render::modselect::CINEMA != 0 {
        ctx.mods
            .set(ctx.mods.get() & !(osm_render::modselect::AUTO | osm_render::modselect::CINEMA))
    }
    let mods = ctx.mods.get();
    // leaving a played (not watched) map for anything but another play deselects Auto and Cinema
    let played = replay.is_none();
    let drop_auto = |ctx: &Ctx| {
        if played {
            ctx.mods.set(
                ctx.mods.get() & !(osm_render::modselect::AUTO | osm_render::modselect::CINEMA),
            )
        }
    };
    // osmium's hit object brightness past 100 %: the screen raised (eased) while playing with focus, eased back as the Player goes (any return)
    let lift_to = object_target(&ctx.opts.borrow().cfg);
    ctx.object_k.set(lift_to);
    struct Unlift<'a>(&'a std::cell::Cell<f32>);
    impl Drop for Unlift<'_> {
        fn drop(&mut self) {
            osm_render::extras::brightness::set_lift(1.0);
            self.0.set(1.0)
        }
    }
    let _unlift = Unlift(&ctx.object_k);
    // the player's own speeds for DT / NC / HT (osmium's custom speed); a watched replay plays at stable's
    // (the replay of the play just finished keeps the rates it was played at)
    if !(replay.is_some() && ctx.keep_rates.take()) {
        let (dt, ht) = if replay.is_some() {
            osm_beatmap::score::STABLE_RATES
        } else {
            user_rates(&ctx.opts.borrow().cfg)
        };
        osm_beatmap::score::set_rates(dt, ht);
    }
    let cinema = mods & osm_render::modselect::CINEMA != 0;
    let src = osm_beatmap::decode(&std::fs::read(map_path).expect("read map"));
    let folder = map_path.parent().unwrap().to_path_buf();
    // storyboard: the .osu's [Events] then "Artist - Title (Creator).osb", named from the map's headers
    let osb = read_osb(&src, &folder);
    // the .osb's MD5 goes with a score submission
    let osb_md5 = osb
        .as_deref()
        .map_or(String::new(), osm_render::bancho::md5_hex);
    let osb = osb.map(|b| osm_beatmap::decode(&b));
    // Hard Rock mirrors the playfield while the map is read, like stable; the loader reads the .osb's events too
    let mut bm = osm_beatmap::parse_with(
        &src,
        &osm_beatmap::Load {
            hard_rock: mods & osm_render::modselect::HR != 0,
            storyboard: osb.as_deref(),
        },
    );
    // the play's mode: a map's own mode, an osu! map plays in the one song select left (converted for mania)
    let map_mode = bm
        .general
        .get("Mode")
        .and_then(|m| m.trim().parse::<i32>().ok())
        .unwrap_or(0);
    let mania = if map_mode == 0 {
        last_play_mode(ctx) == 3
    } else {
        map_mode == 3
    };
    let catch = if map_mode == 0 {
        last_play_mode(ctx) == 2
    } else {
        map_mode == 2
    };
    let taiko = if map_mode == 0 {
        last_play_mode(ctx) == 1
    } else {
        map_mode == 1
    };
    // the mode the play counts in (scores, leaderboards, the status line)
    let mode_n = if mania {
        3
    } else if catch {
        2
    } else if taiko {
        1
    } else {
        map_mode.clamp(0, 3)
    };
    // the play's seed (a replay keeps its own); osmium's add-on mods take it too
    if replay.is_none()
        && ctx.mods.get() & osm_render::modselect::AUTO == 0
        && std::env::var_os("OSM_PLAY_AUTO").is_none()
    {
        PLAY_SEED.store(ctx.t0.elapsed().as_millis() as i32, Relaxed)
    }
    // a multiplayer match's play (stable's versus Player): the match's seed, the server's load / skip / finish handshakes
    let mut versus = (replay.is_none()
        && test.is_none()
        && ctx.multi.borrow().status == osm_render::multi::Status::Playing)
        .then(|| {
            PLAY_SEED.store(ctx.multi.borrow().seed, Relaxed);
            let (v, fx) = osm_render::multi::Versus::new(&ctx.multi.borrow());
            ctx.multi_apply(fx, h as f32);
            v
        });
    // (sent once the map loaded)
    let mut versus_loaded = false;
    let mut versus_ghosts = 0;
    let mut versus_emptied = None;
    // the players in the match (`PopulateScoreboard`: the playing slots, the own one tracked): (slot, user id) and the board's rows
    let me_id = osm_render::bancho::ME
        .read()
        .unwrap()
        .as_ref()
        .map_or(0, |m| m.id);
    let (versus_ids, versus_rows): (Vec<(u8, i32)>, Vec<osm_render::scoreboard::VsRow>) =
        match (&versus, &ctx.multi.borrow().current) {
            (Some(_), Some(m)) => (0..osm_render::multi::SLOTS)
                .filter(|&i| m.status[i] == osm_render::multi::slot::PLAYING && m.user[i] >= 0)
                .map(|i| {
                    let name = ctx
                        .multi_user(m.user[i])
                        .map_or_else(|| format!("#{}", m.user[i]), |u| u.name);
                    (
                        (i as u8, m.user[i]),
                        osm_render::scoreboard::VsRow {
                            slot: i as u8,
                            name,
                            team: m.team[i] as u8,
                            mods: m.slot_mods[i] as i32,
                        },
                    )
                })
                .unzip(),
            _ => Default::default(),
        };
    let versus_me = versus_ids.iter().find(|r| r.1 == me_id).map_or(0, |r| r.0);
    let versus_teams: std::collections::HashMap<u8, u8> =
        versus_rows.iter().map(|r| (r.slot, r.team)).collect();
    let versus_team = versus.is_some()
        && ctx
            .multi
            .borrow()
            .current
            .as_ref()
            .is_some_and(|m| m.team_mode());
    let versus_shape = ctx.multi.borrow().current.as_ref().map(|m| {
        (
            m.used(),
            osm_render::scoreboard::VsOpts {
                scoring: m.scoring,
                mode: m.mode,
                team: m.team_mode(),
            },
        )
    });
    let mut versus_rows = Some(versus_rows);
    // the end of the first object: the match board waits 10 s past it before it re-sorts
    let first_end = bm.hit_objects.first().map_or(0, |o| match o.kind {
        osm_beatmap::Kind::Spinner { end_time } | osm_beatmap::Kind::Hold { end_time } => end_time,
        osm_beatmap::Kind::Slider { .. } => {
            osm_beatmap::slider::SliderInfo::new(&bm, 0).map_or(o.time, |s| s.end_time)
        }
        _ => o.time,
    });
    let mut versus_skips_cleared = false;
    let mut versus_completed = false;
    // each player's HP graph from their frames (`MatchScoreUpdate`: (time, HP / 200) while an object is still to end), and whether the
    // own bar ever emptied (`MultiFailedOnce`)
    let mut versus_hp: std::collections::HashMap<u8, Vec<(f32, f32)>> = Default::default();
    let mut versus_failed_once = false;
    let last_end = bm
        .hit_objects
        .iter()
        .enumerate()
        .map(|(i, o)| match o.kind {
            osm_beatmap::Kind::Spinner { end_time } | osm_beatmap::Kind::Hold { end_time } => {
                end_time
            }
            osm_beatmap::Kind::Slider { .. } => {
                osm_beatmap::slider::SliderInfo::new(&bm, i).map_or(o.time, |s| s.end_time)
            }
            _ => o.time,
        })
        .max()
        .unwrap_or(0);
    let versus_on = versus.is_some();
    // a tag match: no continuous play (stable's tag ruleset)
    let tag_match = versus_on
        && ctx.multi.borrow().current.as_ref().is_some_and(|m| {
            matches!(
                m.team_type,
                osm_render::multi::team_type::TAG_COOP | osm_render::multi::team_type::TAG_TEAM_VS
            )
        });
    // osmium's add-ons may change the map (their mods' and "beatmap" handlers), not for the editor's test play. A watched replay runs
    // the add-on mods its .osr recorded, with their settings (none: no add-on mod), instead of the player's
    let replay_addons = replay
        .as_ref()
        .and(ctx.watch_osr.borrow().as_deref())
        .and_then(|b| osm_db::parse_osr(b).ok())
        .map(|r| {
            osm_render::extras::addons::RecordedMod::from_lazer_info(r.score.lazer_info.as_deref())
        })
        .unwrap_or_default();
    let addon_hooks = test.is_none() && (replay.is_none() || !replay_addons.is_empty());
    // a watched replay's version: under the Lazer mod it tells a lazer-format replay (Relax's presses in its frames) from a legacy one
    let lazer_version = replay
        .as_ref()
        .and(ctx.watch_osr.borrow().as_deref())
        .and_then(|b| osm_db::parse_osr(b).ok())
        .map(|r| r.score.version)
        .filter(|_| ctx.mods.get() & osm_render::modselect::LAZER != 0)
        .unwrap_or(Opts::default().version);
    struct ReplayAddons;
    impl Drop for ReplayAddons {
        fn drop(&mut self) {
            osm_render::extras::addons::set_replay_mods(None)
        }
    }
    let _replay_addons = ReplayAddons;
    osm_render::extras::addons::set_replay_mods(replay.is_some().then_some(replay_addons));
    osm_render::extras::addons::reset_altered();
    if addon_hooks {
        osm_render::extras::addons::beatmap(
            &mut bm,
            mode_n,
            ctx.mods.get(),
            PLAY_SEED.load(Relaxed),
        );
    }
    // osu! / catch plays of maps with 7000+ objects (the header count) always play with ScoreV2 (added to the selected mods, where it stays)
    if !mania && !taiko && bm.object_count >= 7000 {
        ctx.mods
            .set(ctx.mods.get() | osm_render::modselect::SCORE_V2)
    }
    let mods = ctx.mods.get();
    let replaying = replay.is_some();
    // the Auto mod plays the same inputs
    let generated = replay.is_none()
        && (std::env::var_os("OSM_PLAY_AUTO").is_some() || mods & osm_render::modselect::AUTO != 0);
    // every play dates its map as it loads, retries and test plays too, however it ends (Auto and watched replays don't)
    if !(replaying || generated) {
        if let Some(d) = ctx
            .sets
            .borrow_mut()
            .iter_mut()
            .flatten()
            .find(|d| d.path == map_path)
        {
            d.last_played = scores::now_ticks()
        }
    }
    // AutomaticCursorSizing (osu! plays): 1 − 0.7 · (CS after Easy / Hard Rock − 4) / 5
    let cs = osm_beatmap::difficulty::adjust(
        bm.difficulty.get("CircleSize").copied().unwrap_or(5.0),
        1.3,
        mods,
    );
    ctx.cursor_auto.set(
        if ctx.opts.borrow().cfg.bool("AutomaticCursorSizing", false) && !mania && !catch && !taiko
        {
            1.0 - 0.7 * (cs - 4.0) as f32 / 5.0
        } else {
            1.0
        },
    );
    // mania: the skin's stage for the key count, the scroll speed (relative to the map's main BPM unless ManiaSpeedBPMScale), the seed
    // (the game clock, except for Auto and replays, which keep the last one)
    let stage_cfg = mania.then(|| {
        osm_render::mania::StageConfig::new(&ctx.sprites().ini, osm_beatmap::mania::keys(&bm, mods))
    });
    let bpm_scale = ctx.opts.borrow().cfg.bool("ManiaSpeedBPMScale", false);
    // UsePerBeatmapManiaSpeed: the speed osu!.db keeps for this map, when one was saved
    let per_map = ctx.opts.borrow().cfg.bool("UsePerBeatmapManiaSpeed", false);
    let mut speed = map_mania_speed(ctx, &ctx.sets.borrow(), map_path);
    // a watched leaderboard mania replay carries its scroll speeds (the score's version picks how they read); the player's own speed
    // change takes over from them
    let replay_speed = ctx
        .watch_version
        .take()
        .filter(|_| replay.is_some() && mania);
    let mut speed_owned = false;
    if mania {
        // the first mania play shows how to change the speed (cfg GuideTips, tip 0)
        let tips = ctx
            .opts
            .borrow()
            .cfg
            .str("GuideTips")
            .unwrap_or("")
            .to_string();
        if !tips.starts_with('1') {
            let (now, h) = (
                ctx.t0.elapsed().as_secs_f64() * 1000.0,
                win.get_size().1 as f32,
            );
            let msg = {
                let o = ctx.opts.borrow();
                o.l("Tips_ManiaSpeedChange")
                    .replace(
                        "{0}",
                        &osm_render::bindings::display(o.binds.key(MANIA_FASTER)),
                    )
                    .replace(
                        "{1}",
                        &osm_render::bindings::display(o.binds.key(MANIA_SLOWER)),
                    )
            };
            ctx.notice.borrow_mut().show(&msg, 2500.0, now, h);
            ctx.opts
                .borrow_mut()
                .cfg
                .set("GuideTips", format!("1{}", tips.get(1..).unwrap_or("")));
        }
    }
    let relative_speed = Arc::new(osm_audio::AtomicU64::new(
        osm_beatmap::mania::relative_speed(&bm, mods, speed, bpm_scale).to_bits(),
    ));
    let mania_opts = stage_cfg.as_ref().map(|c| osm_beatmap::judge::ManiaOpts {
        relative_speed: f64::from_bits(relative_speed.load(Relaxed)),
        hit_position: c.hit_position,
        split: c.split(mods),
        special: c.special,
        seed: PLAY_SEED.load(Relaxed),
    });
    // the map's own visual settings (stable keeps them in osu!.db) once they were changed for it, else the options'
    let vs = match ctx
        .sets
        .borrow()
        .iter()
        .flatten()
        .find(|d| d.path == map_path)
        .map(|d| d.db_visual)
    {
        Some([s, k, b, v, true]) => osm_render::visual::Settings::from_map(
            &ctx.opts.borrow().cfg,
            [s, k, b, v],
            ctx.dim_level.borrow().get(&folder).copied(),
        ),
        _ => osm_render::visual::Settings::from_cfg(&ctx.opts.borrow().cfg),
    };
    // the editor's test play has no visual settings of its own: the editor's 30 % dim (the map's with "Dim Background" on), storyboard and
    // video as the editor's View menu has them, the map's skin and hitsounds
    let vs = if test.is_some() {
        let o = ctx.opts.borrow();
        let own = ctx
            .dim_level
            .borrow()
            .get(&folder)
            .map_or(o.cfg.num("DimLevel", 80.0), |&d| d as f64)
            .clamp(0.0, 100.0);
        let hide = !o.cfg.bool("EditorVideo", true);
        osm_render::visual::Settings {
            dim: if o.cfg.bool("EditorDim", false) {
                own
            } else {
                30.0
            },
            storyboard_off: hide,
            video_off: hide,
            skin_off: false,
            hitsounds_off: false,
        }
    } else {
        vs
    };
    // Cinema: dim 0, storyboard + video on, beatmap skin and hitsounds not ignored, for this play only
    let vs = if cinema {
        osm_render::visual::Settings {
            dim: 0.0,
            storyboard_off: false,
            video_off: false,
            skin_off: false,
            hitsounds_off: false,
        }
    } else {
        vs
    };
    // stable's Player leaves at once ("can't load beatmap") when the loader threw, when a colour it reads (beatmap skin on) is
    // unreadable, when a background/video that loads has an unreadable offset, or with no objects / no timing points
    let file_loads = |f: &str| osm_render::storyboard::find_ci(&folder, f).is_some();
    let bad_offset = bm
        .event_images
        .iter()
        .any(|e| e.offset.is_none() && file_loads(&e.file));
    if bm.load_error.is_some()
        || (bm.colour_error && !vs.skin_off)
        || bad_offset
        || bm.hit_objects.is_empty()
        || bm.timing_points.is_empty()
    {
        if let Some(e) = &bm.load_error {
            eprintln!("map not loaded: {e}")
        }
        let (now, h) = (
            ctx.t0.elapsed().as_secs_f64() * 1000.0,
            win.get_size().1 as f32,
        );
        ctx.notes
            .borrow_mut()
            .show_default(&ctx.opts.borrow().l("Player_CantLoadBeatmap"), now, h);
        return false;
    }
    // stable's Player title: "osu!  - " (the build's empty sub-version and name) + the map's display title, "Artist - Title [Version]"
    let shown = ctx
        .sets
        .borrow()
        .iter()
        .flatten()
        .find(|d| d.path == map_path)
        .map(display_title)
        .unwrap_or_else(|| {
            let m = |k: &str| bm.metadata.get(k).map_or("", |s| s.as_str());
            format!("{} - {} [{}]", m("Artist"), m("Title"), m("Version"))
        });
    win.set_title(&format!("osu!  - {shown}"));
    // Target Practice (osu! plays): the objects become its circles, from the play's seed
    // (the map as read is kept: once the audio length is known its spinners are clamped and the circles made again from it)
    let mut target_src = (mode_n == 0 && mods & osm_render::modselect::TARGET != 0)
        .then(|| (bm.clone(), PLAY_SEED.load(Relaxed), h as u32));
    if let Some((src, seed, height)) = &target_src {
        bm = osm_beatmap::target::generate(src, mods, *seed, *height)
    }
    let mut bank = osm_audio::Bank::new(
        map_path.parent().filter(|_| !vs.hitsounds_off),
        ctx.sample_dir.borrow().as_deref(),
        ctx.builtin,
    );
    bank.preload_map(&bm);

    // catch: the play's combo colours (the beatmap's with beatmap skins on, else the skin's), which the banana conversion counts
    let catch_colours: Vec<(u8, u8, u8)> = if !vs.skin_off && bm.has_colours {
        (1..=8)
            .filter_map(|i| bm.colours.get(&format!("Combo{i}")).copied())
            .collect()
    } else {
        Some(ctx.sprites().ini.combo_colours())
            .filter(|c| !c.is_empty())
            .unwrap_or_else(|| vec![(255, 192, 0), (0, 202, 0), (18, 124, 255), (242, 24, 57)])
    };
    let catch_opts = catch.then(|| osm_beatmap::judge::CatchOpts {
        combo_colours: catch_colours.len(),
    });
    let mut session = Session::new(
        &bm,
        mods,
        Opts {
            version: lazer_version,
            window_height: h as u32,
            replay_to_end: ctx.replay_to_end.get(),
            mania: mania_opts,
            catch: catch_opts,
            taiko,
            start: start_at,
            test: test.is_some(),
            continuous: versus.is_some() && !tag_match,
            ..Opts::default()
        },
    );
    // a tag match's turns (others' objects worth nothing, played by Autoplay)
    let mut tag_play = versus
        .as_ref()
        .and(ctx.multi.borrow().current.as_ref())
        .filter(|_| tag_match)
        .and_then(|m| {
            tag_play::TagPlay::new(
                m,
                me_id,
                &bm,
                mods,
                start_at,
                session.hit_windows(),
                ctx.multi.borrow().tag_colour,
                |id| {
                    ctx.multi_user(id)
                        .map_or_else(|| format!("#{id}"), |u| u.name)
                },
            )
        });
    if let Some(tp) = &tag_play {
        session.set_unscorable(tp.tag.unscorable())
    }
    // stable's mania converter throws on some maps (a slider without repeats), its catch converter on sliders over a minute: the map can't load
    if let Some(e) = session.mania_load_error().or(session.catch_load_error()) {
        eprintln!("map not loaded: {e}");
        let (now, h) = (
            ctx.t0.elapsed().as_secs_f64() * 1000.0,
            win.get_size().1 as f32,
        );
        ctx.notes
            .borrow_mut()
            .show_default(&ctx.opts.borrow().l("Player_CantLoadBeatmap"), now, h);
        return false;
    }
    let first = bm.hit_objects.first().map_or(0, |o| o.time);
    let first_note = session.mania_notes().first().map_or(first, |n| n.start);
    let sb = osm_beatmap::storyboard::parse(&src, osb.as_deref());
    // the play starts at −lead-in; a long intro gets a skip button instead of being cut
    let preempt = first.wrapping_sub(session.t_start).wrapping_sub(1);
    let song_start = osm_render::skip::song_start_in(&bm, preempt, sb.earliest, mania);
    // a start time past the lead-in: the song starts 5 ms after it, no intro to skip
    // (a test play starts at its time when that is past the lead-in's length, else from the lead-in)
    let (lead_in, song_start) = (
        -song_start,
        match test {
            Some(t) => {
                if t >= -song_start {
                    t
                } else {
                    song_start
                }
            }
            None => {
                if start_at > 0 && start_at + 5 >= -song_start {
                    start_at + 5
                } else {
                    song_start
                }
            }
        },
    );
    let framerate = ctx
        .sprites()
        .ini
        .get("General", "AnimationFramerate")
        .and_then(|v| v.trim().parse().ok());
    let mut skip = osm_render::skip::target(&bm, song_start, preempt)
        .filter(|_| song_start <= 0)
        .map(|tg| osm_render::skip::Skip::new(tg, ctx.t0.elapsed().as_secs_f64() * 1000.0));
    // its animation (hundreds of frames in some skins) decodes on a thread like the rest of the load, not in front of the outro
    let mut skip_load = skip.is_some().then(|| {
        let (skin_dir, builtin, hires) = (
            ctx.skin_dir.borrow().clone(),
            ctx.builtin,
            ctx.hires_applied.get(),
        );
        std::thread::spawn(move || {
            osm_render::skip::load_frames(&SkinLookup {
                beatmap_dir: None,
                skin_dir,
                builtin,
                hires,
            })
        })
    });
    // the replay's skip frame (stable's SkipBoundary: the skip point, 0 without one)
    let skip_boundary = skip.as_ref().map_or(0, |s| s.target);
    // outro skip: offered, used
    let mut outro_skip = (false, false);
    // (an ordinary map's judging starts within a second of the song's start anyway)
    session.start_from(song_start - 1000, first_note);
    let song_start = song_start as f64;
    // the Player loads in the background while song select's outro plays: music, storyboard samples and textures on threads,
    // the song waits for all three. Opening them here froze the first frame 70-370 ms and ate the outro.
    let mut music_load = Some({
        let p = bm.general.get("AudioFilename").map(|f| folder.join(f));
        std::thread::spawn(move || p.and_then(|p| osm_audio::Music::open(&p)))
    });
    let mut music = None;
    let mut scene = Scene::from_judged(&bm, mods, session.snapshot(&bm, true));
    if let Some(tp) = &tag_play {
        scene.tag = Some(tp.look.clone());
        scene.set_warnings(tp.warnings())
    }
    // input frames the render thread's scene has: each snapshot posted to it carries only the ones after
    let mut frames_sent = session.input_count();
    scene_options(&mut scene, &ctx.opts.borrow().cfg);
    scene.beatmap_skin = !vs.skin_off;
    scene.lead_in = lead_in;
    scene.key_overlay =
        (ctx.opts.borrow().cfg.bool("KeyOverlay", false) || replay.is_some() || mods & 0x800 != 0)
            && !cinema; // Cinema disposes it
    scene.key_overlay_on_top = replay.is_some() || mods & 0x800 != 0;
    // Cinema hides the game cursor for the whole play (paused too): it fades out from here
    if cinema {
        scene.cursor_out = Some(ctx.t0.elapsed().as_secs_f64() * 1000.0)
    }
    // replay mode (a replay or Auto) keeps the mod icons on screen
    scene.mod_icons_stay = replay.is_some()
        || std::env::var_os("OSM_PLAY_AUTO").is_some()
        || mods & osm_render::modselect::AUTO != 0;
    // lazer skin layouts: what their text items show (the star rating / max pp only when one shows them: that calculation takes a moment)
    // a watched player's avatar, country and team flags, for the render thread's scene once looked up
    let (images_tx, images_rx) = mpsc::channel::<(
        Option<Arc<osm_assets::Image>>,
        Option<Arc<osm_assets::Image>>,
        Option<Arc<osm_assets::Image>>,
    )>();
    // a watched replay that wasn't downloaded from the bancho server (an imported .osr, a local score): its player is looked up on
    // osu.ppy.sh first (a re-watch of this session's own play has no watched player: that's yours, from the server)
    let ppy_first =
        replay.is_some() && ctx.watch_player.borrow().is_some() && !ctx.watch_online.get().1;
    if let Some(l) = ctx.sprites().layout.as_ref() {
        // (the player as the replay overlay names them below: a watched score's player, Auto's "osu!", else the cfg name)
        let player = ctx
            .watch_player
            .borrow()
            .clone()
            .filter(|_| replay.is_some())
            .unwrap_or_else(|| {
                if mods & osm_render::modselect::AUTO != 0 {
                    "osu!".to_string()
                } else {
                    ctx.opts
                        .borrow()
                        .cfg
                        .str("Username")
                        .unwrap_or("")
                        .to_string()
                }
            });
        let stars_pp = if l.wants_difficulty() {
            std::fs::read(map_path)
                .ok()
                .and_then(|b| osm_beatmap::pp::best(&b, mode_n, mods))
        } else {
            None
        };
        let status = ctx
            .sets
            .borrow()
            .iter()
            .flatten()
            .find(|d| d.path == map_path)
            .map_or(0, |d| d.status);
        // the player's avatar and flag (lazer layouts, an osmium extra): yours when you play or watch yourself, a watched score's player's
        // looked up on the bancho server, then osu.ppy.sh, off this thread and handed to the render thread when they arrive (Auto's "osu!" gets none)
        // (stable only uses user ids it already has: the sign-in, bancho's users, leaderboard rows; the server is asked by name only when
        // none of them knows the player)
        // (what the game knows is the server's, so a ppy.sh-first lookup leaves it for the fallback)
        let known = (mods & osm_render::modselect::AUTO == 0 && !ppy_first)
            .then(|| ctx.known_player(&player))
            .flatten();
        let (id, (avatar, flag)) =
            known.map_or((None, (None, None)), |(id, images)| (Some(id), images));
        let shows = |k| {
            l.places(
                ["osu", "taiko", "fruits", "mania"][mode_n.clamp(0, 3) as usize],
                k,
            )
            .iter()
            .any(|p| *p != osm_render::extras::hud_layout::Place::Native)
        };
        let want_images = (avatar.is_none() || flag.is_none())
            && (shows(osm_render::extras::hud_layout::Kind::Avatar)
                || shows(osm_render::extras::hud_layout::Kind::Flag));
        let want_team = shows(osm_render::extras::hud_layout::Kind::TeamFlag);
        if (replay.is_some() || id.is_some())
            && mods & osm_render::modselect::AUTO == 0
            && (want_images || want_team)
        {
            let (tx, name, inst, (a0, f0)) = (
                images_tx.clone(),
                player.clone(),
                ctx.inst.to_path_buf(),
                (avatar.clone(), flag.clone()),
            );
            std::thread::spawn(move || {
                // (the known images are that same profile's: the lookup starts from the known id)
                let (_, [a, f, team]) = player_images(&inst, &name, id, ppy_first, want_team);
                let _ = tx.send((a0.or(a), f0.or(f), team));
            });
        }
        scene.set_hud_info(
            &bm,
            show_unicode(&ctx.opts.borrow().cfg),
            status,
            stars_pp,
            player,
            avatar,
            flag,
        );
        // the pp counter's calculation, when the layout has one
        if l.places(
            ["osu", "taiko", "fruits", "mania"][mode_n.clamp(0, 3) as usize],
            osm_render::extras::hud_layout::Kind::Pp,
        )
        .iter()
        .any(|p| *p != osm_render::extras::hud_layout::Place::Native)
        {
            super::extras::score_pp::load(ctx.inst);
            scene.set_live_pp(
                std::fs::read(map_path)
                    .ok()
                    .map(|b| osm_beatmap::pp::LiveFeed::spawn(b, mode_n, mods)),
            );
        }
    }
    // mania: the stage (its sprites: a mania map's folder counts unless beatmap skins are off), the columns' keys
    let column_keys: Vec<Vec<&'static str>> = if let Some(c) = &stage_cfg {
        let split = c.split(mods);
        let lay = osm_render::mania::layout(c, split, w as f32 / (h as f32 / 480.0));
        let skin = SkinLookup {
            beatmap_dir: (!vs.skin_off).then(|| folder.clone()),
            ..ctx.skin()
        };
        let sprites = osm_render::mania::ManiaSprites::load(
            &skin,
            c,
            &lay,
            osm_beatmap::mania::is_native(&bm),
        );
        let mut m = osm_render::mania::ManiaScene::new(
            &bm,
            session.mania_notes(),
            c.clone(),
            sprites,
            split,
            f64::from_bits(relative_speed.load(Relaxed)),
        );
        let keys = osm_render::mania::column_keys(&ctx.opts.borrow().cfg, c, &lay, split);
        m.key_names = keys
            .iter()
            .map(|k| {
                k.iter()
                    .map(|n| osm_render::bindings::display(n))
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .collect();
        m.labels_from = Some(entered);
        m.no_barlines = ctx.opts.borrow().cfg.bool("IgnoreBarline", false);
        (m.combo_burst, m.burst_random) = (
            ctx.opts.borrow().cfg.bool("ComboBurst", false),
            ctx.sprites().ini.bool("ComboBurstRandom", false),
        );
        scene.set_mania(Some(m));
        keys
    } else {
        vec![]
    };
    let catcher_width = osm_beatmap::catch::catcher_width(&bm, mods, h as u32);
    // catch: the playfield (its sprites: the map's folder counts unless beatmap skins are off)
    if catch {
        let skin = SkinLookup {
            beatmap_dir: (!vs.skin_off).then(|| folder.clone()),
            ..ctx.skin()
        };
        let cs = osm_beatmap::difficulty::cs_scale(
            bm.difficulty.get("CircleSize").copied().unwrap_or(5.0),
            mods,
        );
        scene.set_catch(Some(osm_render::catch::CatchScene::new(
            session.catch_objects(),
            osm_render::catch::CatchSprites::load(&skin, &ctx.sprites().ini),
            &catch_colours,
            cs,
            mods,
            catcher_width,
        )));
    }
    // taiko: the playfield (its notes may come from the map's folder unless beatmap skins are off; the bar from the skin)
    if taiko {
        let skin = SkinLookup {
            beatmap_dir: (!vs.skin_off).then(|| folder.clone()),
            ..ctx.skin()
        };
        let windows = osm_beatmap::taiko::judge::Judge::new(&bm, mods, vec![]).windows();
        let mut ts = osm_render::taiko::TaikoScene::new(
            &bm,
            session.taiko_objects(),
            osm_render::taiko::TaikoSprites::load(&skin, &ctx.sprites().ini),
            mods,
            windows,
        );
        // (stable leaves out the scrolling banner when the storyboard has 10 sprites or more)
        ts.storyboard = sb.sprites.len() >= 10;
        ts.key_names = [
            TAIKO_INNER_LEFT,
            TAIKO_INNER_RIGHT,
            TAIKO_OUTER_LEFT,
            TAIKO_OUTER_RIGHT,
        ]
        .map(|k| osm_render::bindings::display(ctx.opts.borrow().binds.key(k)));
        scene.set_taiko(Some(ts));
    }

    // render thread: always draws the latest snapshot it was handed
    // (results, song time, fail-animation ticks, bloom renderer on, layer alphas, game clock + wall ms)
    let slot: Arc<
        Mutex<
            Option<(
                osm_beatmap::judge::Judged,
                i32,
                f32,
                bool,
                (f32, f32, f32),
                (osm_render::skinned::GameClock, f64),
                Option<osm_render::flashlight::Flashlight>,
                Option<f32>,
                Option<(f32, bool)>,
            )>,
        >,
    > = Arc::default();
    let (tx, rx) = mpsc::channel::<osm_render::draw::Canvas>();
    // current window size, read by the render thread (resizing re-renders at the new size instead of stretching)
    let size = Arc::new((AtomicUsize::new(w), AtomicUsize::new(h)));
    let size_r = size.clone();
    let (slot_r, quit) = (slot.clone(), Arc::new(AtomicBool::new(false)));
    let quit_r = quit.clone();
    let sprites = ctx.sprites();
    // beatmap skin: images in the map folder replace the skin's for the elements stable lets a beatmap replace; loaded on a thread
    // during the Player's load (the song waits for it), then swapped in on both threads
    let map_has_images = std::fs::read_dir(&folder)
        .into_iter()
        .flatten()
        .flatten()
        .any(|e| {
            e.path()
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("png"))
        });
    let load_map_sprites = || {
        let (skin_dir, builtin, folder, skin_cursor, hires) = (
            ctx.skin_dir.borrow().clone(),
            ctx.builtin,
            folder.clone(),
            ctx.opts.borrow().cfg.bool("UseSkinCursor", false),
            ctx.hires_applied.get(),
        );
        std::thread::spawn(move || {
            osm_render::skinned::Sprites::load_with(
                &SkinLookup {
                    beatmap_dir: Some(folder),
                    skin_dir,
                    builtin,
                    hires,
                },
                skin_cursor,
            )
            .map(Arc::new)
        })
    };
    let mut map_sprites_load = (!vs.skin_off && map_has_images).then(load_map_sprites);
    // beatmap skin elements in use (Visual Settings can flip it before the start), read by the render thread
    let skin_on = Arc::new(AtomicBool::new(!vs.skin_off));
    let skin_on_r = skin_on.clone();
    // the overlay's M1/M2 lamps stay dark while DisableMouseButtons is on (read live: F10 toggles it), unless watching
    let mouse_lamps = Arc::new(AtomicBool::new(true));
    let mouse_lamps_r = mouse_lamps.clone();
    let interface_on = Arc::new(AtomicBool::new(true));
    let interface_r = interface_on.clone();
    let (sprites_tx, sprites_rx) = mpsc::channel::<Arc<osm_render::skinned::Sprites>>();
    let mut play_sprites = sprites.clone();
    // stable draws every background event; the last one that loads is on top, at its offset from the centre ((1, 1) = none)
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
    let (no_fun, breaks) = (
        ctx.opts.borrow().cfg.bool("IHateHavingFun", false),
        bm.breaks.clone(),
    );
    // the dim level (f64 bits), changed live by the Visual Settings slider
    let dim = Arc::new(osm_audio::AtomicU64::new(vs.dim.to_bits()));
    let dim_r = dim.clone();
    // the map's title-font string from osu!.db (set by the score server; empty offline, then nothing shows);
    // not in taiko, nor on the "osu! tutorial" map
    let title = (bm.general.get("Mode").is_none_or(|m| m.trim() != "1")
        && bm.metadata.get("Title").map(String::as_str) != Some("osu! tutorial"))
    .then(|| {
        ctx.sets
            .borrow()
            .iter()
            .flatten()
            .find(|d| d.path == map_path)
            .map(|d| d.title_font.clone())
            .filter(|f| !f.is_empty())
    })
    .flatten()
    .map(|font| osm_render::title::SongTitle::new(&font, ctx.builtin, h as f32));
    let t0 = ctx.t0;
    // Visual Settings' Storyboard and Video toggles (both live)
    let sb_on = Arc::new(AtomicBool::new(!vs.storyboard_off));
    let video_on = Arc::new(AtomicBool::new(
        !vs.video_off && ctx.opts.borrow().cfg.bool("Video", true),
    ));
    let (sb_on_r, video_on_r) = (sb_on.clone(), video_on.clone());
    let board_ready = Arc::new(AtomicBool::new(false));
    let board_ready_r = board_ready.clone();
    let load_done = Arc::new(AtomicBool::new(false));
    let load_done_r = load_done.clone();
    // game-clock ms of the load completion (f64 bits, NaN until then): the mod icons start from it
    let load_time = Arc::new(osm_audio::AtomicU64::new(f64::NAN.to_bits()));
    let load_time_r = load_time.clone();
    // the mod icons dimmed to half by a click (their mod bypassed), for the draw thread
    let mod_half = Arc::new(std::sync::atomic::AtomicI32::new(0));
    let mod_half_r = mod_half.clone();
    let sb_skin = osm_render::storyboard::SkinSprites {
        skin_dir: ctx.skin_dir.borrow().clone(),
        builtin: ctx.builtin,
        game_dir: ctx.inst.to_path_buf(),
        beatmap_skin_off: vs.skin_off,
    };
    let (sb_r, bm_r, folder_r, skin_dir_r, border) = (
        sb.clone(),
        bm.clone(),
        folder.clone(),
        Some(sb_skin),
        ctx.skin().find("masking-border"),
    );
    let scale_mode = match ctx.opts.borrow().cfg.str("ScaleMode") {
        Some("Letterbox" | "0") => 0,
        Some("WidescreenAlways" | "2") => 2,
        _ => 1,
    };
    // the map once the loader clamped its spinners to the track (sent before the song starts)
    let (reload_tx, reload_rx) = mpsc::channel::<osm_beatmap::Beatmap>();
    // the music file's own sample rate (the fail animation's initial frequency), known once the music loaded
    let music_hz = Arc::new(std::sync::atomic::AtomicU32::new(44100f32.to_bits()));
    let music_hz_r = music_hz.clone();
    // the objects' spans and colours for the cursor sparkles (the scene moves to the render thread)
    let objects = scene.object_info();
    let relative_speed_r = relative_speed.clone();
    // song time the play completed (i32::MIN: not yet), for the render thread's scene
    let completed = Arc::new(std::sync::atomic::AtomicI32::new(i32::MIN));
    let completed_r = completed.clone();
    // song time the exit fade began (i32::MIN: not yet): the Player stops updating there (Target Practice's pieces stop moving)
    let frozen = Arc::new(std::sync::atomic::AtomicI32::new(i32::MIN));
    let frozen_r = frozen.clone();
    let mut sparkles = osm_render::sparkles::Sparkles::new(ctx.t0.elapsed().as_secs_f64() * 1000.0);
    let mut sparkle_seen = 0;
    // the draw-list recorder: one call takes the posted snapshot (false: none) and sends its draw list. Multi-threaded (opt-in, like
    // lazer's threading mode) it runs on its own thread; single-threaded the main thread calls it right after posting.
    let render_step = {
        let mut scene = scene;
        let mut sprites = sprites;
        // the shared alpha when failing started
        let mut fail_alpha_from = None::<f32>;
        // the storyboard's textures go up with the next frame, while the Player still loads (the clock starts only once it is ready)
        let mut upload = false;
        // decoded here, off the input thread (the screen is still fading in)
        let img = bg_path
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|b| osm_assets::decode_png(&b).or_else(|| osm_assets::decode_jpeg(&b)))
            .map(Arc::new);
        let mut bg = osm_render::playbg::PlayBg::new(img, &scene, breaks, vs.dim, no_fun);
        bg.share_darkness();
        bg.offset = (bg_offset.0 as f32, bg_offset.1 as f32);
        bg.title = title;
        bg.burst_k = if scene.combo_burst { 0.8 } else { 0.4 };
        bg.scale_mode = scale_mode;
        bg.loaded = false;
        let bm_r = Arc::new(bm_r);
        let mut board_load = (sb_r.has_sprites() || !sb_r.videos.is_empty()).then(|| {
            let bm_r = bm_r.clone();
            std::thread::spawn(move || {
                osm_render::storyboard::Board::new(sb_r, &bm_r, &folder_r, skin_dir_r, border, true)
            })
        });
        if board_load.is_none() {
            board_ready_r.store(true, Relaxed)
        }
        move || -> bool {
            if board_load.as_ref().is_some_and(|h| h.is_finished()) {
                bg.sb = board_load.take().unwrap().join().ok();
                if let Some(v) = bg.sb.as_mut().and_then(|b| b.video.as_mut()) {
                    v.video.rate = osm_beatmap::score::to_rate(1.0, mods)
                }
                board_ready_r.store(true, Relaxed);
                upload = true
            }
            if let Ok(sp) = sprites_rx.try_recv() {
                sprites = sp
            }
            if let Ok((avatar, flag, team)) = images_rx.try_recv() {
                scene.set_hud_images(avatar, flag, team)
            }
            scene.beatmap_skin = skin_on_r.load(Relaxed);
            scene.mouse_lamps = mouse_lamps_r.load(Relaxed);
            let Some((j, t, fail, bloom, layers, clock, fl, knob, fade)) =
                slot_r.lock().unwrap().take()
            else {
                return false;
            };
            scene.set_interface(interface_r.load(Relaxed), t);
            if let Ok(nb) = reload_rx.try_recv() {
                scene.reload_map(&nb)
            }
            scene.update(j);
            if let Some(m) = scene.mania_mut() {
                m.relative_speed = f64::from_bits(relative_speed_r.load(Relaxed))
            }
            scene.completed = Some(completed_r.load(Relaxed)).filter(|&c| c != i32::MIN);
            scene.frozen = Some(frozen_r.load(Relaxed)).filter(|&c| c != i32::MIN);
            scene.layers = layers;
            scene.clock = Some(clock);
            scene.flashlight = fl;
            scene.mod_half = mod_half_r.load(Relaxed);
            scene.knob_scale = knob;
            bg.set_level(f64::from_bits(dim_r.load(Relaxed)), no_fun);
            bg.loaded = load_done_r.load(Relaxed);
            scene.mod_icons_at = Some(f64::from_bits(load_time_r.load(Relaxed)))
                .filter(|t| !t.is_nan())
                .or(Some(f64::INFINITY));
            if let Some(b) = bg.sb.as_mut() {
                b.enabled = sb_on_r.load(Relaxed);
                b.video_on = video_on_r.load(Relaxed);
                b.step(
                    t0.elapsed().as_secs_f64() * 1000.0,
                    &bm_r,
                    &scene.judged().events,
                );
            }
            bg.set_passing(scene.passing_at(t), t);
            let (w, h) = (size_r.0.load(Relaxed), size_r.1.load(Relaxed));
            if w == 0 || h == 0 {
                return true;
            }
            // the draw list is recorded here; the main thread (which owns the GL context) only submits it
            let mut cv = play_frame(
                &scene,
                &mut bg,
                &sprites,
                t,
                t0.elapsed().as_secs_f64() * 1000.0,
                (w, h),
                fail,
                bloom,
                fade,
                mods,
                f64::from_bits(dim_r.load(Relaxed)),
                f32::from_bits(music_hz_r.load(Relaxed)),
                &mut fail_alpha_from,
            );
            if std::mem::take(&mut upload) {
                cv.upload = bg.sb.iter().flat_map(|b| b.images()).cloned().collect()
            }
            let _ = tx.send(cv);
            true
        }
    };
    let mut renderer = if !multi_threaded(&ctx.opts.borrow().cfg) {
        Renderer::Inline(Box::new(render_step))
    } else {
        let mut step = render_step;
        Renderer::Thread(std::thread::spawn(move || {
            #[cfg(target_os = "cafe")]
            osm_render::cafe::pin_to_core(0);
            while !quit_r.load(Relaxed) {
                if !step() {
                    std::thread::park_timeout(Duration::from_millis(1))
                }
            }
        }))
    };

    // Visual Settings (not with Cinema); it opens at load unless watching, and the song waits while it is open
    let now0 = ctx.t0.elapsed().as_secs_f64() * 1000.0;
    // who plays: Auto's "osu!", a watched score's player, else the cfg name (a replay of this session's own play)
    let watch_online = if replaying {
        ctx.watch_online.take()
    } else {
        (0, false)
    };
    let watch_date = ctx.watch_date.take().filter(|_| replaying);
    let replay_player = ctx
        .watch_player
        .borrow_mut()
        .take()
        .filter(|_| replaying)
        .unwrap_or_else(|| {
            if mods & osm_render::modselect::AUTO != 0 {
                "osu!".to_string()
            } else {
                ctx.opts
                    .borrow()
                    .cfg
                    .str("Username")
                    .unwrap_or("")
                    .to_string()
            }
        });
    // the status for bancho: the map's title, MD5, id and mode, and who plays it when watching
    {
        let m = |k: &str| bm.metadata.get(k).map_or("", |s| s.as_str());
        let title = osm_render::replay_overlay::display_title(
            m("Artist"),
            m("Title"),
            m("Version"),
            &map_path.file_name().unwrap_or_default().to_string_lossy(),
        );
        let md5 = std::fs::read(map_path)
            .map(|b| osm_render::bancho::md5_hex(&b))
            .unwrap_or_default();
        let watching = (replaying || generated).then(|| replay_player.clone());
        *ctx.now_playing.borrow_mut() = Some((
            title,
            md5,
            m("BeatmapID").trim().parse().unwrap_or(0),
            mode_n as u8,
            watching,
        ));
        // `/np`: playing / watching it, with the difficulty, mode and mods
        let keys = (mode_n == 3).then(|| osm_beatmap::mania::keys(&bm, mods));
        let np = ctx.np_of(map_path, &bm).playing(
            m("Version"),
            mode_n as u8,
            mods,
            keys,
            replaying || generated,
        );
        *ctx.np_path.borrow_mut() = Some((map_path.to_path_buf(), true));
        ctx.chat.borrow_mut().np = Some(np);
    }
    // replay mode's marquee (the replay's player; Auto's is "osu!") and the unranked mods' sprite
    // osmium's Export button: only for a watched replay whose .osr the game has
    let watched_osr = ctx
        .watch_osr
        .borrow_mut()
        .take()
        .filter(|_| replay.is_some());
    // the watched score as saved: stable's ranking after a replay shows it, not the playback's result
    let watched = watched_osr
        .as_deref()
        .and_then(|b| osm_db::parse_osr(b).ok())
        .map(|r| r.score);
    let export_osr = watched_osr
        .clone()
        .filter(|_| osm_render::extras::enabled());
    // Auto renders too: its .osr (made on demand) carries no frames, the exporter plays Auto again
    let auto_render = generated && osm_render::extras::enabled();
    // a converted mania map ranks with 4 to 9 columns only
    let convert_keys =
        (mania && !osm_beatmap::mania::is_native(&bm)).then(|| osm_beatmap::mania::keys(&bm, mods));
    let mut replay_overlay = {
        let cant_rank = unrankable(mods, mania, convert_keys);
        // (osmium's own: a custom speed or the Lazer mod)
        let osmium_only =
            osm_beatmap::score::custom_rate(mods) || mods & osm_render::modselect::LAZER != 0;
        let name = replay_player.clone();
        let m = |k: &str| bm.metadata.get(k).map_or("", |s| s.as_str());
        let title = osm_render::replay_overlay::display_title(
            m("Artist"),
            m("Title"),
            m("Version"),
            &map_path.file_name().unwrap_or_default().to_string_lossy(),
        );
        let skin = SkinLookup {
            beatmap_dir: (!vs.skin_off).then(|| folder.clone()),
            ..ctx.skin()
        };
        // the discussion button and its comment box: logged in, on a map with an online id
        let comments = (ctx.opts.borrow().has_login()
            && m("BeatmapID").trim().parse::<i32>().unwrap_or(0) > 0)
            .then(|| osm_render::replay_overlay::CommentSetup {
                online: replaying && watch_online.1,
                supporter: osm_render::bancho::supporter(),
                show: ctx.opts.borrow().cfg.bool("ShowReplayComments", false),
            });
        let mut o = osm_render::replay_overlay::ReplayOverlay::new(
            &skin,
            ctx.builtin,
            (replaying || generated).then_some(name.as_str()),
            &title,
            cant_rank || osmium_only,
            comments,
            export_osr.is_some() || auto_render,
            now0,
        );
        if !cant_rank && osmium_only && osm_render::extras::enabled() {
            o.unranked_briefly()
        }
        o
    };
    // the comment server's answers: the fetched comments, a posted one answered, a picked colour
    let (comment_tx, comment_rx) = mpsc::channel::<CommentReply>();
    let comment_request =
        |fields: Vec<(&'static str, String)>, reply: fn(Option<String>) -> Option<CommentReply>| {
            let o = ctx.opts.borrow();
            let mut all = vec![
                ("u", o.cfg.str("Username").unwrap_or("").to_string()),
                ("p", o.password.clone().unwrap_or_default()),
            ];
            all.extend(fields);
            let (tx, url) = (
                comment_tx.clone(),
                format!("{}/web/osu-comment.php", osm_render::bancho::web("osu")),
            );
            std::thread::spawn(move || {
                if let Some(r) = reply(post_form(&url, &all)) {
                    let _ = tx.send(r);
                }
            });
        };
    let map_ids = {
        let m = |k: &str| {
            bm.metadata
                .get(k)
                .map_or(0, |s| s.trim().parse::<i32>().unwrap_or(0))
        };
        (m("BeatmapID"), m("BeatmapSetID"))
    };
    let play_mode = mode_n;
    if replay_overlay.fetch_at_start() {
        comment_request(
            vec![
                ("b", map_ids.0.to_string()),
                ("s", map_ids.1.to_string()),
                ("r", watch_online.0.to_string()),
                ("m", play_mode.to_string()),
                ("a", "get".into()),
            ],
            |body| body.map(CommentReply::Fetched),
        );
    }
    // the comment box asked for a pause this frame
    let mut want_pause = false;
    let (mut was_focused, mut focus_playing) = (win.focused(), false);
    // the Collections button's collection.db version and the collection its delete prompt asks about
    let mut coll: (i32, Option<String>) = (osm_assets::game_build(), None);
    // the in-game leaderboard (stable's `InitializeOnlineData`), made once the scores are here: the map's online scores for a ranked (or
    // better) map outside the Local ranking, else its local scores in the play's mode; shown with ScoreboardVisible or when watching,
    // the toggle key's hint above it then
    let mut make_board = |ctx: &Ctx, now: f64, h: f32| {
        use osm_render::scoreboard::{Ranks, Saved};
        // a match's board (`MultiRuleset.CreateScoreboard`): from y 150 with a row per slot in use (taiko: from 265, 6 rows)
        if let (Some(rows), Some((used, opts))) = (versus_rows.take(), versus_shape) {
            let skin = SkinLookup {
                beatmap_dir: (!vs.skin_off).then(|| folder.clone()),
                ..ctx.skin()
            };
            // (a tag match's board always starts visible)
            let visible = ctx.opts.borrow().cfg.bool("ScoreboardVisible", true) || tag_match;
            let (at, shown) = if taiko {
                ((0.0, 265.0), 6)
            } else {
                ((0.0, 150.0), used)
            };
            return osm_render::scoreboard::Scoreboard::versus(
                &skin,
                ctx.builtin,
                rows,
                versus_me,
                shown,
                opts,
                at,
                visible,
                now,
                h,
            );
        }
        let md5 = std::fs::read(map_path)
            .map(|b| osm_render::bancho::md5_hex(&b))
            .unwrap_or_default();
        let o = ctx.opts.borrow();
        let rank_type = o.cfg.str("RankType").unwrap_or("Top").to_string();
        let status = ctx
            .sets
            .borrow()
            .iter()
            .flatten()
            .find(|d| d.path == map_path)
            .map_or(0, |d| d.status);
        // the live row: the watched score's player ("osu!" for Auto), else the sign-in name
        let player = if replaying || generated {
            replay_player.clone()
        } else {
            o.cfg
                .str("Username")
                .filter(|u| !u.trim().is_empty())
                .unwrap_or("Guest")
                .to_string()
        };
        let board = (status >= 4 && rank_type != "Local")
            .then(|| {
                ctx.leaderboards
                    .borrow()
                    .boards
                    .get(&(md5.clone(), mode_n as u8))
                    .cloned()
            })
            .flatten();
        let saved: Vec<Saved> = match board.filter(|b| !b.scores.is_empty()) {
            Some(b) => {
                let row = |e: &osm_render::leaderboard::Entry| Saved {
                    name: e.score.player.clone(),
                    score: e.score.score,
                    max_combo: e.score.max_combo as i32,
                    rank: e.rank,
                    ..Default::default()
                };
                let own = |e: &osm_render::leaderboard::Entry| Saved {
                    fixed_rank: true,
                    colour: Some([255.0, 69.0, 0.0, 150.0]),
                    ..row(e)
                };
                let chat = ctx.chat.borrow();
                let mut rows = vec![];
                let mut personal = None;
                for e in &b.scores {
                    // friends' rows are pink
                    if e.score.player != player {
                        rows.push(Saved {
                            colour: chat
                                .friends()
                                .contains(&e.user_id)
                                .then_some([255.0, 97.0, 175.0, 180.0]),
                            ..row(e)
                        });
                        continue;
                    }
                    // the player's own listed score is their row, unless the Top ranking also sent it as the personal best
                    // (not the watched score itself: same date)
                    if (b
                        .personal
                        .as_ref()
                        .is_none_or(|p| p.score.score != e.score.score)
                        || rank_type != "Top")
                        && watch_date != Some(e.score.timestamp_ticks)
                    {
                        personal = Some(own(e))
                    }
                }
                let me = o.cfg.str("Username").unwrap_or("");
                if personal.is_none() && (!(replaying || generated) || replay_player != me) {
                    personal = b.personal.as_ref().map(|p| Saved {
                        personal_best: true,
                        ..own(p)
                    });
                }
                rows.extend(personal);
                rows
            }
            // local: the song select list's positions as ranks
            None => std::fs::read(ctx.inst.join("scores.db"))
                .ok()
                .and_then(|b| osm_db::parse_scores(&b).ok())
                .and_then(|(_, maps)| maps.into_iter().find(|m| m.0 == md5))
                .map(|(_, sc)| {
                    sc.into_iter()
                        .filter(|s| s.mode as i32 == mode_n)
                        .enumerate()
                        .map(|(i, s)| Saved {
                            name: s.player,
                            score: s.score,
                            max_combo: s.max_combo as i32,
                            rank: i as i32 + 1,
                            ..Default::default()
                        })
                        .collect()
                })
                .unwrap_or_default(),
        };
        // rank texts follow the ranking setting itself (an unranked map's local board under Top included)
        let ranks = Ranks {
            blank_low: !matches!(rank_type.as_str(), "Local" | "Friends"),
            replay: replaying || generated,
            auto: generated || mods & osm_render::modselect::AUTO != 0,
        };
        let visible = replaying || generated || o.cfg.bool("ScoreboardVisible", true);
        let hint = visible.then(|| {
            o.l("Player_ToggleScoreboard")
                .replace("{0}", o.binds.key(TOGGLE_SCOREBOARD))
        });
        let skin = SkinLookup {
            beatmap_dir: (!vs.skin_off).then(|| folder.clone()),
            ..ctx.skin()
        };
        let at = if mania {
            (0.0, 135.0)
        } else if catch {
            (0.0, 100.0)
        } else if taiko {
            (0.0, 264.0)
        } else {
            (0.0, 205.0)
        };
        osm_render::scoreboard::Scoreboard::new(
            &skin,
            ctx.builtin,
            &player,
            saved,
            ranks,
            at,
            visible,
            hint,
            now,
            h,
        )
    };
    let mut board = None;
    // the play's max combo so far and how many events it has looked at
    let (mut max_combo, mut combo_seen) = (0, 0);
    let instant = ctx.retry_from_play.replace(false);
    // a quick retry / watching a failed play comes straight here (a screen change in stable): the centre message goes
    ctx.notice.borrow_mut().clear(now0);
    // stable's metadata display: once the in-game leaderboard has its scores (at once for a Local ranking or an unranked map; else the
    // map's online scores, asked for unless they're here or coming, and never without a login), "{n} retries and counting..." after
    // more than one retry, and #userlog lines every 10 retries and 50 plays (not while watching)
    let mut retry_text = (ctx.retry_count.get() > 1).then(|| {
        osm_render::retries::RetryCounter::new(
            ctx.builtin,
            ctx.opts
                .borrow()
                .l("Player_RetriesCounting")
                .replace("{0}", &ctx.retry_count.get().to_string()),
        )
    });
    let mut meta_due = {
        let o = ctx.opts.borrow();
        let rank = o.cfg.str("RankType").unwrap_or("Top").to_string();
        let d = ctx
            .sets
            .borrow()
            .iter()
            .flatten()
            .find(|d| d.path == map_path)
            .map(|d| (d.status, d.ids[1]));
        if d.is_some_and(|d| d.0 >= 4) && rank != "Local" {
            let map = (
                std::fs::read(map_path)
                    .map(|b| osm_render::bancho::md5_hex(&b))
                    .unwrap_or_default(),
                mode_n as u8,
            );
            let mut lb = ctx.leaderboards.borrow_mut();
            if lb.boards.get(&map).is_some_and(|b| !b.scores.is_empty()) {
                true
            } else {
                if o.has_login() && !lb.retrieving(&map) {
                    let file = map_path
                        .file_name()
                        .map_or(String::new(), |f| f.to_string_lossy().into_owned());
                    let query = osm_render::leaderboard::query(
                        &rank,
                        &map.0,
                        &file,
                        map.1,
                        d.map_or(0, |d| d.1),
                        mods,
                    );
                    let delay = if matches!(rank.as_str(), "Friends" | "Country") {
                        1000.0
                    } else {
                        400.0
                    };
                    lb.request(map, map_path.to_path_buf(), &rank, query, now0 + delay);
                }
                false
            }
        } else {
            true
        }
    };
    let meta_shown = |ctx: &Ctx, text: &mut Option<osm_render::retries::RetryCounter>, now: f64| {
        if let Some(t) = text {
            t.show(now)
        }
        if replaying || generated {
            return;
        }
        let (retries, plays) = (ctx.retry_count.get(), ctx.play_count.get());
        let mut o = ctx.opts.borrow_mut();
        let mut lines = vec![];
        if retries > 0 && retries % 10 == 0 {
            let title = ctx
                .sets
                .borrow()
                .iter()
                .flatten()
                .find(|d| d.path == map_path)
                .map_or(String::new(), |d| d.display_title_full(false));
            lines.push(
                o.l("Userlog_RetryCount")
                    .replace("{0}", &retries.to_string())
                    .replace("{1}", &title)
                    .replace(
                        "{2}",
                        if mania {
                            "osu!mania"
                        } else if catch {
                            "osu!catch"
                        } else if taiko {
                            "osu!taiko"
                        } else {
                            "osu!"
                        },
                    ),
            );
        }
        if plays > 0 && plays % 50 == 0 {
            lines.push(o.l("Userlog_PlayCount").replace("{0}", &plays.to_string()))
        }
        for l in lines {
            ctx.chat.borrow_mut().user_log(&l, &mut o.cfg, now)
        }
    };
    if meta_due {
        meta_shown(ctx, &mut retry_text, now0);
        board = make_board(ctx, now0, h as f32)
    }
    // Qualified / Loved / lazer-only maps: a warning (not on a retry); only a map whose status is still unknown or pending waits for
    // leaderboard replies to check again (until one gives it a status)
    let status = ctx.status_warning(map_path, now0, h as f32, !instant);
    let mut status_listen = matches!(status, 0 | 2);
    // osmium extra (not in stable): the osu!mania, osu!catch and osu!taiko ports are new, so their plays open with a warning like the Loved one (after it, when shown)
    let mut alpha_notice = ((catch || taiko) && !instant && osm_render::extras::enabled())
        .then_some(if !instant && matches!(status, 6 | 7) {
            now0 + 5150.0
        } else {
            now0
        });
    // then the DisableMouseButtons reminder and the volume warning, still before the audio loads
    ctx.play_warnings(win);
    // the interface toggle (Shift + Toggle Scoreboard): its own setting under Relax / Autopilot (local play only); hidden, a reminder once per run
    let relaxing = !(replaying || generated)
        && mods & (osm_render::modselect::RX | osm_render::modselect::AP) != 0;
    let (iface_key, iface_default) = if relaxing {
        ("ShowInterfaceDuringRelax", false)
    } else {
        ("ShowInterface", true)
    };
    if !ctx.opts.borrow().cfg.bool(iface_key, iface_default)
        && !relaxing
        && !ctx.warned_interface.replace(true)
    {
        let s = {
            let o = ctx.opts.borrow();
            o.l("Player_InterfaceDisabledWarning").replace(
                "{0}",
                &format!("Shift + {}", o.binds.key(TOGGLE_SCOREBOARD)),
            )
        };
        ctx.notes
            .borrow_mut()
            .show(&s, notification::BEIGE, 10000.0, None, now0, h as f32);
    }
    let mut epilepsy = (bm
        .general
        .get("EpilepsyWarning")
        .is_some_and(|v| v.starts_with('1'))
        && !instant
        && test.is_none())
    .then(|| ctx.skin().find_in("epilepsy", osm_assets::Source::Builtin))
    .flatten()
    .map(|f| Epilepsy {
        img: Arc::new(f.img),
        scale: f.scale,
        start: now0,
        out: None,
    });
    let mut visual = (mods & osm_render::modselect::CINEMA == 0 && test.is_none()).then(|| {
        let o = ctx.opts.borrow();
        let mut v = osm_render::visual::Visual::new(
            &ctx.skin(),
            ctx.builtin,
            o.strings(),
            vs,
            sb.has_sprites(),
            !sb.videos.is_empty(),
            o.cfg.bool("Video", true),
            replaying || generated,
            win.get_mouse_pos(),
            h,
            now0,
        );
        if !replaying && !generated {
            v.show(true, instant, now0)
        }
        v
    });
    // once loaded, stable holds the clock at −lead_in (`Play(-lead_in)`) and starts it after a random 0..600 ms (
    // 0 in replay mode: replays, Auto). `loaded_at`: wall ms the clock starts at
    let (mut started, mut loaded_at): (bool, Option<f64>) = (false, None);
    // the loading spinner (fades in from 1000 ms, out once the map loaded; the song waits for it to go)
    let mut load_spinner = osm_render::beatmap_import::LoadSpinner::new(
        &ctx.skin(),
        now0,
        rng().next_range(0, 4) as usize,
    );
    // Player layer alphas (playfield, scorebar), both 0 at load, and the wall ms they were last stepped at
    let (mut layers, mut layers_t) = ((0.0f32, 0.0f32, 1.0f32), now0);
    // song time -> wall ms since the start (stable's game clock runs the smoke through pauses and at real speed under DT/HT)
    let mut gclock = osm_render::skinned::GameClock::default();
    // The previous track (song select's preview) keeps playing; its volume drops 0.02 per 60 Hz frame (to 0.4 until loaded) and the
    // song waits for it to reach 0 (~833 ms), so the drawer's title peeks after it closes
    let mut preview = ctx.preview.borrow_mut().take();
    let (mut prev_vol, mut prev_t) = (1.0f64, now0);
    // With the drawer opened at load (not a retry from the play) the loader thread sleeps until 1000 ms after it began, so the volume
    // holds at 0.4 until then and the song starts ~1333 ms in. shortcut: the 5000 ms case (spectator Player, map == 6) not ported
    let load_min = if visual.as_ref().is_some_and(|v| v.is_open()) && !instant {
        now0 + 1000.0
    } else {
        now0
    };
    // stable's play clock = the rounded music position minus an offset: 24 ms for maps older than format v5, the map's local and
    // online offsets, minus the universal offset scaled by the playback rate (DT 150 %, HT 75 %), truncated to whole ms
    // the replay speed button's factor: stable's playback rate change goes to the frequency with NC (pitch follows), else the tempo;
    // the offset follows the current rate (stable works it out on every update)
    let ff_rate = std::cell::Cell::new(1.0f64);
    // clicking a speed mod's icon while watching (stable's mod bypass): its factor on the playback rate, kept under the replay speed button's
    let mut bypass_rate = 1.0f64;
    // (the local offset changes live with the offset keys)
    let (map_offset, local_offset, universal_offset) = {
        let (local, online) = ctx
            .sets
            .borrow()
            .iter()
            .flatten()
            .find(|d| d.path == map_path)
            .map_or((0, 0), |d| d.offsets);
        let rate = osm_beatmap::score::rate(mods);
        let v4 = if bm.format_version < 5 { 24.0 } else { 0.0 };
        (
            v4 + online as f64,
            std::cell::Cell::new(local),
            ctx.opts.borrow().cfg.num("Offset", 0.0) * rate,
        )
    };
    // stable names a map's local offset as the load begins (replacing the Qualified / Loved warning shown just before)
    if local_offset.get() != 0 {
        let s = ctx
            .opts
            .borrow()
            .l("Player_LocalBeatmapOffset")
            .replace("{0}", &local_offset.get().to_string());
        ctx.notice.borrow_mut().show(&s, 1000.0, now0, h as f32);
        alpha_notice = alpha_notice.map(|a| a.max(now0 + 1150.0));
    }
    // wall ms of the last local offset change (stable: at most one per 150 ms)
    let mut offset_changed = f64::NEG_INFINITY;
    let clock_offset =
        || (map_offset + local_offset.get() as f64 - universal_offset * ff_rate.get()).trunc();
    // music engine started at song time `at` / its song time now
    // DT / HT change the tempo (pitch kept, stable's BASS_FX tempo stream), NC the channel frequency (pitch up)
    let (tempo0, freq0) = if mods & osm_render::modselect::NC != 0 {
        (1.0, osm_beatmap::score::rate(mods))
    } else {
        (osm_beatmap::score::rate(mods), 1.0)
    };
    let music_speed = || {
        if mods & osm_render::modselect::NC != 0 {
            (tempo0, freq0 * ff_rate.get())
        } else {
            (tempo0 * ff_rate.get(), freq0)
        }
    };
    let start_music = |m: Option<Arc<osm_audio::Music>>, at: f64| {
        let (tempo, freq) = music_speed();
        osm_audio::Engine::start_with_speed(m, at + clock_offset(), tempo, freq)
    };
    let music_time = |e: &osm_audio::Engine| e.song_time().round_ties_even() - clock_offset();
    let mut engine = start_music(None, song_start);
    // pause menu: its sounds and `pause-loop` go through their own stream (the music engine is stopped while paused)
    let mut pause = osm_render::pause::Pause::new(&ctx.skin());
    pause.replay = replaying || generated;
    let sfx = osm_audio::Engine::start(None, 0.0);
    // `pause-loop` while paused / failed: (volume, last update ms). It restarts at volume 0 on each pause and fades in by 0.05 per
    // 60 fps frame while the window is focused, out while it isn't
    let mut pause_loop: Option<(f32, f64)> = None;
    // the pause screen's keyboard-selection hover and the retry click are stable's only centred play sounds here (the rest are positional)
    let play_ui = |alts: &[&str]| {
        if let Some(s) = alts.iter().find_map(|n| ctx.bank.named(n)) {
            let pan = if matches!(alts.first(), Some(&("pause-hover" | "pause-retry-click"))) {
                0.0
            } else {
                ctx.ui_pan.get()
            };
            ctx.ui_sfx.hits(vec![osm_audio::Hit {
                rate: 1.0,
                t: 0.0,
                s,
                vol: 1.0,
                pan,
            }])
        }
    };
    // song time frozen at the pause; the clock never goes below the start (stable `Play(-lead_in)`) or, after a resume, the pause; song time of the last pause; retry chosen
    let (mut paused_at, mut floor, mut last_pause, mut retry): (
        Option<f64>,
        f64,
        Option<f64>,
        bool,
    ) = (None, song_start, None, false);
    // ms of the last quick-retry step
    let mut retry_last = f64::NAN;
    // live cursor while paused (window px, wall ms), last frame's buttons for click edges
    let (mut hist, mut prev_buttons): (Vec<Input>, i32) = (vec![], 0);
    // Nightcore's drum track (samples decoded now, not at their first beat)
    let mut nightcore = (mods & osm_render::modselect::NC != 0).then(|| {
        bank.preload(&[
            "nightcore-kick",
            "nightcore-finish",
            "nightcore-clap",
            "nightcore-hat",
        ]);
        osm_audio::NightcoreBeat::new(&bm)
    });
    // the Flashlight overlay (not with Cinema, which draws no ruleset layers) and the wall ms of its last step
    let lazer_fl = mods & osm_render::modselect::LAZER != 0 && !catch && !taiko;
    let (mut flashlight, mut fl_t) = (
        (mods & osm_render::modselect::FL != 0 && !cinema && !mania).then(|| {
            if lazer_fl {
                osm_render::flashlight::Flashlight::new_lazer((w as f32, h as f32), -100000.0)
            } else {
                osm_render::flashlight::Flashlight::new((w as f32, h as f32))
            }
        }),
        now0,
    );
    let mut fl_song = None::<i32>;
    // the play was in a break last frame
    let mut was_break = false;
    // Easy's recovery in progress (display HP, wall ms of its last step, start of the knob's current 150 ms pulse) and the lives seen used
    let mut recovery: (Option<(f32, f64, f64)>, usize) = (None, 0);
    // stable's Player.Passed: 200 ms past the last object's end, not while Easy's recovery runs; sticky
    // and its wall ms: on completion the HP bar fades out over 100 ms on its own (the rest of the HUD follows the playfield fade)
    let (mut passed, mut passed_at) = (false, f64::INFINITY);
    // the knob's scale in that pulse (1.2 -> 0.8, staying at 0.8 between pulses)
    let knob = |r: &Option<(f32, f64, f64)>, now: f64| {
        r.map(|(_, _, p)| 1.2 - 0.4 * ((now - p) / 150.0).clamp(0.0, 1.0) as f32)
    };
    let mut sched = osm_audio::Scheduler::new(&bm);
    sched.cinema = cinema;
    sched.sample_rate = osm_audio::samples_rate(&bm, mods);
    // OSM_PLAY_AUTO=1: perfect-play inputs instead of the mouse (smoke test / demo); a replay's recorded inputs likewise
    let auto = replay.filter(|r| !r.is_empty()).or_else(|| {
        generated.then(|| {
            if mania {
                osm_beatmap::mania::judge::auto_inputs(session.mania_notes(), start_at)
            } else if catch {
                osm_beatmap::catch::judge::auto_inputs(
                    session.catch_objects(),
                    mods,
                    catcher_width,
                    start_at,
                )
            } else if taiko {
                osm_beatmap::taiko::judge::auto_inputs(session.taiko_objects(), mods, start_at)
            } else {
                osm_beatmap::judge::auto_inputs(&bm, mods, start_at)
            }
        })
    });
    // played back frame by frame like stable's replay playback (the judge takes each frame at its time)
    if let Some(au) = &auto {
        session.replay = true;
        session.generated = generated;
        for &f in au {
            session.push(f)
        }
    }
    // the Lazer mod's Autopilot: the cursor jumps to the nearest frame of lazer's Autoplay, one frame further at most each update (the
    // player's own cursor doesn't count); (frames, current frame)
    let mut lazer_ap = (mods & osm_render::modselect::LAZER != 0
        && mods & osm_render::modselect::AP != 0
        && !(replaying || generated)
        && !mania
        && !catch
        && !taiko)
        .then(|| (osm_beatmap::judge::auto_inputs(&bm, mods, 0), -1i64));
    // the frame in effect at a time, as the game's replay playback walks the list (in its order, on to the next frame once its time has
    // come): the frames before the first one still ahead of `t`, found on the running maximum of their times (replays aren't always in
    // time order: stable's leading placeholder frames at 0 and -1 come before earlier real ones)
    let reach: Vec<i32> = auto
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .scan(i32::MIN, |m, i| {
            *m = (*m).max(i.t);
            Some(*m)
        })
        .collect();
    let frames_by = |t: i32| reach.partition_point(|&m| m <= t);
    let (mut last_in, mut last_loops) = ((f32::NAN, f32::NAN, 0, i32::MIN), Instant::now());
    // the replay and score frames saved with a local score; a mania frame carries the key value of the held columns
    let mut rec = scores::Recorder::default();
    // GameBase's 60 Hz flag, ticked once per update: the live judge's spinner scoring and the recorder's replay frames share it
    let mut sixty_clock = osm_beatmap::judge::SixtyClock::default();
    let mania_stage = mania_opts.as_ref().map(|o| o.stage(&bm, mods));
    let (mut done, mut fail): (bool, Option<Fail>) = (false, None);
    let mut watch_failed = false;
    // combo-burst / combo-break sounds: events scanned, bursts played, next `comboburst-N`
    let mut burst = (0usize, 0usize, 0u32);
    // skin.ini CustomComboBurstSounds and the combo it last checked
    let mut custom_burst = (ctx.sprites().ini.int_list("CustomComboBurstSounds"), -1);
    // the combo-burst sounds decoded now, not at their first burst: `comboburst`, `comboburst-N` up to the first missing one and every custom index
    ctx.bank.preload(&["comboburst"]);
    for from in (0..).step_by(8) {
        let names: Vec<String> = (from..from + 8)
            .map(|i| format!("comboburst-{i}"))
            .collect();
        ctx.bank
            .preload(&names.iter().map(String::as_str).collect::<Vec<_>>());
        if from + 8 >= custom_burst.0.len() && names.iter().any(|n| ctx.bank.named(n).is_none()) {
            break;
        }
    }
    // (catch has no spinner objects: its spinners are banana showers)
    let mut spinner_spans = if catch || taiko {
        vec![]
    } else {
        osm_beatmap::judge::spinner_spans(&bm)
    };
    // mania sounds played so far
    let mut mania_sounds = 0usize;
    // catch results whose sounds were played
    let mut catch_sounds = 0usize;
    // taiko: drum presses and results whose sounds were played; the map is a taiko map (its folder's taiko samples count)
    let (mut taiko_drums, mut taiko_results) = (0usize, 0usize);
    // taiko: the drum keys down and the mouse sides held at the last update (for the instant presses)
    let mut taiko_prev = ([false; 4], 0i32);
    let taiko_native = map_mode == 1;
    // section pass / fail sound: next break to judge, (song time due, pass) of the pending one
    let mut section: (usize, Option<(i32, bool)>) = (0, None);
    // countdown sounds still to play (time, sample, fallback), played within 400 ms of their time like stable's sample events
    // (Target Practice's countdown is silent: it counts every beat from its "3" instead, with the last beat counted so far)
    let mut countdown_sounds: Vec<(i32, &str, Option<&str>)> =
        osm_render::countdown::Countdown::new(&bm)
            .filter(|_| bm.target.is_none())
            .map_or(vec![], |c| c.sounds().to_vec());
    let mut target_count = osm_render::countdown::Countdown::new(&bm)
        .filter(|_| bm.target.is_some())
        .map(|c| (c.go - 3 * c.beat, i32::MIN));
    let countdown_fallback = bank
        .map_file("count3s")
        .or_else(|| ctx.bank.named("count3s"))
        .is_none();
    // Player's pass state, song time storyboard samples were played up to, their decoded files
    let (mut passing, mut sb_last) = (true, i32::MIN);
    let mut sb_played = vec![false; sb.samples.len()];
    let mut sb_samples: std::collections::HashMap<String, Option<Arc<osm_audio::Sample>>> =
        Default::default();
    let mut samples_load = Some({
        let (paths, folder) = (
            sb.samples
                .iter()
                .map(|x| x.path.clone())
                .collect::<Vec<_>>(),
            folder.clone(),
        );
        std::thread::spawn(move || {
            let mut m: std::collections::HashMap<String, Option<Arc<osm_audio::Sample>>> =
                Default::default();
            for p in paths {
                m.entry(p).or_insert_with_key(|p| {
                    osm_render::storyboard::find_ci(&folder, p)
                        .and_then(|p| std::fs::read(p).ok())
                        .and_then(|b| osm_audio::decode(&b))
                        .map(Arc::new)
                });
            }
            m
        })
    });
    // the play was completed and the ranking screen is due (3000 ms after the last object's end)
    let mut to_rank = false;
    // the song time when the play ended, and whether input came in once loaded (stable: a key press, or a click on a circle)
    let (mut exit_song, mut flags, mut flag_keys, mut vis_dirty) = (
        0i32,
        osm_render::play_flags::PlayFlags::default(),
        0i32,
        false,
    );
    let (mut frames, mut iters, mut stat) = (0u32, 0u32, Instant::now());
    let verbose = std::env::var_os("OSM_PLAY_STATS").is_some();
    // the last posted snapshot not presented yet (wall ms); latency sums (snapshot→submit, submit+swap, frames)
    let (mut posted_at, mut lat): (Option<f64>, (f64, f64, u32)) = (None, (0.0, 0.0, 0));
    let quit_at: i32 = std::env::var("OSM_PLAY_QUIT_AT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(i32::MAX); // test hook: leave at this song time
    ctx.fade_in(win);
    let mut outro = ctx.outro.borrow_mut().take();
    // mania's game cursor: (hidden, since (wall ms), alpha then)
    let mut mania_cursor = (false, ctx.t0.elapsed().as_secs_f64() * 1000.0, 1.0f32);
    // catch: wall ms of the last judged update (the catcher moves by real time), the move / dash keys last recorded
    let (mut catch_last, mut catch_important): (Option<f64>, i32) = (None, 0);
    // idle cursor: ms still, last mouse position, last update (wall ms)
    let mut idle = (
        0.0,
        (f32::NAN, f32::NAN),
        ctx.t0.elapsed().as_secs_f64() * 1000.0,
    );
    // add-ons: the play starts; the judgements they were told about
    let mut addon_seen = 0usize;
    let addon_base = {
        let m = |k: &str| bm.metadata.get(k).cloned().unwrap_or_default();
        osm_render::extras::addons::PlayInfo {
            mods,
            mode: mode_n,
            replay: replaying || generated,
            artist: m("Artist"),
            title: m("Title"),
            version: m("Version"),
            creator: m("Creator"),
            ..Default::default()
        }
    };
    let addon_info =
        |t: f64,
         ev: Option<&osm_beatmap::judge::Event>,
         max_combo: i32,
         paused: bool,
         failed: bool| addon_base.at(t, ev, max_combo, paused, failed);
    let mut addon_max_combo = 0;
    osm_render::extras::addons::play_start(addon_info(0.0, None, 0, false, false), addon_hooks);
    // Esc pauses (leaves once failed / finished / auto, or with the quit hook); the play ends once the screen is black
    while win.is_open() && !ctx.faded() {
        // a match joined from elsewhere (an invite, Discord): the play goes at once, on the way to match setup
        if ctx.multi_join.get() && versus.is_none() && test.is_none() && !ctx.fading_out() {
            ctx.fade_out(true)
        }
        if ctx.fading_out() && !(retry || to_rank) && test.is_none() {
            ctx.preload_select()
        }
        ctx.paused.set(paused_at.is_some());
        win.update();
        // closing the window leaves to song select (Play case)
        if win.take_close_request() {
            (retry, to_rank) = (false, false);
            ctx.fade_out(true)
        }
        // a dropped skin leaves for the menu (→ Menu); packages only show a centre box here
        ctx.watch_songs(win, false);
        ctx.poll_import(win, None);
        if let Some(at) = alpha_notice {
            let now = ctx.t0.elapsed().as_secs_f64() * 1000.0;
            if now >= at {
                alpha_notice = None;
                let text = "This game mode is in alpha!\nIt may not play exactly like the original yet.\nPlease report any issues on GitHub.";
                ctx.notice.borrow_mut().show_kind(
                    text,
                    5000.0,
                    now,
                    h as f32,
                    osm_render::notice::Kind::Warning,
                );
            }
        }
        // a leaderboard reply for this map runs the status warning again while the status was unknown / pending, and brings the
        // metadata display when it waited for it
        if ctx
            .poll_leaderboards(h as f32)
            .iter()
            .any(|p| p == map_path)
        {
            let now = ctx.t0.elapsed().as_secs_f64() * 1000.0;
            if status_listen {
                status_listen =
                    matches!(ctx.status_warning(map_path, now, h as f32, !instant), 0 | 2)
            }
            if !std::mem::replace(&mut meta_due, true) {
                meta_shown(ctx, &mut retry_text, now);
                if board.is_none() {
                    board = make_board(ctx, now, h as f32)
                }
            }
        }
        let dropped = win.take_dropped();
        if ctx.open_files(win, &dropped, Screen::Play) == Goto::Menu {
            (retry, to_rank) = (false, false);
            ctx.to_menu.set(true);
            ctx.fade_out(true)
        }
        if ctx.preview_play.borrow().is_some() && !ctx.fading_out() {
            (retry, to_rank) = (false, false);
            ctx.fade_out(true)
        }
        iters += 1;
        let wall = ctx.t0.elapsed().as_secs_f64() * 1000.0;
        let t = paused_at
            .or_else(|| fail.as_ref().map(|f| f.song_at(wall)))
            .unwrap_or_else(|| {
                if started {
                    music_time(&engine).max(floor)
                } else {
                    song_start
                }
            })
            .floor() as i32;
        exit_song = t;
        if loaded_at.is_some() && win.first_xna_pressed().is_some() {
            flags.key_pressed()
        }
        let fail_ticks = fail.as_ref().map_or(0.0, |f| f.anim(wall));
        let (span_from, span_to) = session.active_span();
        // stable's `Player.Playing`, which also holds while watching (the replay cursor follows the frames); `ctx.playing` leaves watching out
        let active_play = started
            && (span_from..=span_to).contains(&t)
            && fail.is_none()
            && (paused_at.is_none() || !pause.menu())
            && !done
            && t <= session.t_end - 300
            && !bm.breaks.iter().any(|b| (b.0..=b.1).contains(&t));
        ctx.playing.set(active_play && !(replaying || generated));
        // the window gaining / losing focus (minimised, alt-tabbed): an active play pauses, checked every frame while away (a break ending,
        // the wait after the last pause running out), and the pause screen's Retry / Back are locked while it is away
        // raised (eased) while the window has focus; losing it puts the screen's own brightness back at once (no bright desktop behind an alt-tab)
        if win.focused() {
            osm_render::extras::brightness::set_lift(lift_to)
        } else {
            osm_render::extras::brightness::restore()
        }
        // (stable doesn't refresh its playing flag while minimised: minimised in a break, the play goes on after it)
        if !win.minimized() {
            focus_playing = ctx.playing.get()
        }
        let focus_changed = win.focused() != was_focused;
        was_focused = win.focused();
        if osm_render::pause::focus_event(
            was_focused,
            focus_changed,
            focus_playing && versus.is_none(),
            pause.menu(),
        ) {
            if !pause.menu() {
                want_pause = true
            }
            pause.window_active(was_focused, wall);
        }
        let unpausing = paused_at.is_some() && pause.active() && !pause.menu();
        ctx.chat_play.set((
            skip_boundary > 0 && t < skip_boundary || outro_skip.0,
            (paused_at.is_some() || recovery.0.is_some()) && !unpausing,
        ));
        // cfg Shaders (the bloom renderer), off while paused
        let bloom = paused_at.is_none() && ctx.opts.borrow().cfg.bool("Shaders", false);
        let (nw, nh) = win.get_size();
        if (nw, nh) != (w, h) {
            (w, h) = (nw, nh);
            size.0.store(w, Relaxed);
            size.1.store(h, Relaxed);
        }
        ctx.screen.set(Screen::Play);
        let taken = ctx.volume(win, volume::Mode::Play, &sfx, &bank);
        // the replay overlay: its buttons (F = the speed button; they take clicks only once drawn, from the load), the comment box
        // (it has the keyboard while focused: no H / F / Esc for the game then)
        let typing = replay_overlay.typing();
        if (replaying || generated) && !taken.keys && !typing && win.is_key_pressed(Key::KeyH) {
            replay_overlay.toggle()
        }
        {
            use osm_render::replay_overlay::{Button, Event};
            let now = ctx.t0.elapsed().as_secs_f64() * 1000.0;
            for r in comment_rx.try_iter() {
                match r {
                    CommentReply::Fetched(body) => replay_overlay.comments_arrived(&osm_render::replay_overlay::parse_comments(&body), h as f32),
                    CommentReply::Sent => {
                        replay_overlay.comment_sent();
                        ctx.notes.borrow_mut().show("Your comment has been submitted!", [255, 165, 0], 3000.0, None, now, h as f32);
                    }
                    CommentReply::Colour(c) => replay_overlay.set_colour(c),
                    // osmium's own: stable always has the Windows colour dialog
                    CommentReply::NoPicker => ctx.notes.borrow_mut().show("No colour picker found. Please install zenity or kdialog to select a comment colour.", [255, 0, 0], 4000.0, None, now, h as f32),
                }
            }
            let input = osm_render::replay_overlay::In {
                mouse: (loaded_at.is_some() && !taken.mouse).then(|| win.get_mouse_pos()),
                buttons: if taken.mouse { 0 } else { win.mouse_buttons() },
                edits: if taken.keys || loaded_at.is_none() {
                    &[]
                } else {
                    win.edits()
                },
                song: t,
                paused: pause.menu(),
                size: (w, h),
                cinema,
            };
            replay_overlay.set_exporting(!ctx.renders.borrow().is_empty());
            let mut events = if loaded_at.is_some() {
                replay_overlay.update(now, &input)
            } else {
                vec![]
            };
            let typing = typing || replay_overlay.typing();
            if (replaying || generated) && !taken.keys && !typing && win.is_key_pressed(Key::KeyF) {
                events.push(Event::Clicked(Button::Speed))
            }
            // osmium's F3 while watching: the Export button (render to a video), unless mania's scroll speed keys own F3
            let f3_speed = mania && {
                let b = &ctx.opts.borrow().binds;
                [b.key(MANIA_FASTER), b.key(MANIA_SLOWER)].contains(&"F3")
            };
            if (replaying || generated)
                && !taken.keys
                && !typing
                && !f3_speed
                && loaded_at.is_some()
                && win.is_key_pressed(Key::F3)
            {
                events.push(Event::Clicked(Button::Export))
            }
            // the music's position before a playback rate change this frame (restarted there at the new rate below)
            let mut retempo = None;
            // while watching, the mod icons are clickable: Flashlight / the speed mods toggle off and on ("bypassed": the icon at half
            // alpha, the light at 0.4 and its slider dimming lighter, the speed undone). A click while the icon still pops in finds it
            // short of full alpha, so it takes the switching-back-on path: the light stays full, a speed mod speeds up once more.
            let mouse_press = [MouseButton::Left, MouseButton::Right]
                .iter()
                .any(|&b| win.is_mouse_pressed(b));
            if let (true, true, false, Some(at)) = (
                replaying || generated,
                mouse_press,
                taken.mouse,
                Some(f64::from_bits(load_time.load(Relaxed))).filter(|t| !t.is_nan()),
            ) {
                let (mx, my) = win.get_mouse_pos();
                let r = h as f32 / 480.0;
                if let Some((bit, popping)) = osm_render::skinned::mod_icon_at(
                    &ctx.sprites.borrow(),
                    mods,
                    now - at,
                    (mx / r, my / r),
                    w as f32 / r,
                ) {
                    osm_render::click::landed();
                    let half = mod_half.load(Relaxed) & bit != 0;
                    let bypass = !popping && !half;
                    use osm_render::modselect::{DT, FL, HT, NC};
                    let speed = match bit {
                        b if b == DT || b == NC => Some(1.5),
                        b if b == HT => Some(0.75),
                        _ => None,
                    };
                    if speed.is_some() || bit == FL {
                        if !popping {
                            mod_half.fetch_xor(bit, Relaxed);
                        }
                        if let Some(k) = speed {
                            if loaded_at.is_some() {
                                retempo = Some(started.then(|| {
                                    paused_at.unwrap_or_else(|| music_time(&engine).max(floor))
                                }))
                            }
                            bypass_rate *= if bypass { 1.0 / k } else { k };
                            ff_rate.set(replay_overlay.speed().factor() * bypass_rate);
                        }
                    }
                }
            }
            for e in events {
                match e {
                    Event::Clicked(Button::End) if !ctx.fading_out() => {
                        (retry, to_rank) = (false, false);
                        ctx.fade_out(true)
                    }
                    Event::Clicked(Button::Export) => {
                        if let Some(osr) = &export_osr
                            .clone()
                            .or_else(|| auto_render.then(|| auto_osr(map_path, mode_n, mods)))
                        {
                            let m = |k: &str| bm.metadata.get(k).map_or("", |s| s.as_str());
                            let title = osm_render::replay_overlay::display_title(
                                m("Artist"),
                                m("Title"),
                                m("Version"),
                                &map_path.file_name().unwrap_or_default().to_string_lossy(),
                            );
                            ctx.start_render(osr, &title, &replay_player, ppy_first, h as f32);
                        }
                    }
                    Event::Clicked(Button::Speed) if loaded_at.is_some() => {
                        retempo =
                            Some(started.then(|| {
                                paused_at.unwrap_or_else(|| music_time(&engine).max(floor))
                            }));
                        ff_rate.set(replay_overlay.next_speed().factor() * bypass_rate);
                    }
                    Event::Clicked(Button::Collections) => {
                        let db = std::fs::read(ctx.inst.join("collection.db"))
                            .ok()
                            .and_then(|b| osm_db::parse_collections(&b).ok());
                        coll.0 = db.as_ref().map_or(osm_assets::game_build(), |c| c.0);
                        let sets = ctx.sets.borrow();
                        if let Some(d) = sets.iter().flatten().find(|d| d.path == map_path) {
                            let set = sets
                                .iter()
                                .flatten()
                                .filter(|x| x.path.parent() == d.path.parent())
                                .map(map_md5)
                                .collect();
                            let library = sets
                                .iter()
                                .flatten()
                                .map(|x| x.md5.clone())
                                .filter(|m| !m.is_empty())
                                .collect();
                            let target = osm_render::collections::Target {
                                md5: map_md5(d),
                                set,
                                title: d.display_title_full(false),
                                set_title: display_name(d),
                            };
                            ctx.collections.borrow_mut().show(
                                now,
                                db.map(|c| c.1).unwrap_or_default(),
                                library,
                                target,
                                ctx.opts.borrow().strings(),
                            );
                        }
                    }
                    Event::Clicked(_) => {}
                    Event::Pause => want_pause = true,
                    Event::Unpause => {
                        if pause.unpause(now) {
                            pause_loop = None;
                            sfx.loops(vec![])
                        }
                    }
                    Event::Fetch => comment_request(
                        vec![
                            ("b", map_ids.0.to_string()),
                            ("s", map_ids.1.to_string()),
                            ("r", watch_online.0.to_string()),
                            ("m", play_mode.to_string()),
                            ("a", "get".into()),
                        ],
                        |body| body.map(CommentReply::Fetched),
                    ),
                    // stable reports the submission on any answer, an error included
                    Event::Post {
                        target,
                        text,
                        colour,
                        time,
                    } => comment_request(
                        [
                            ("s", map_ids.1.to_string()),
                            ("b", map_ids.0.to_string()),
                            ("m", play_mode.to_string()),
                            ("r", watch_online.0.to_string()),
                            ("target", target.name().to_string()),
                        ]
                        .into_iter()
                        .chain(colour.map(|c| ("f", c)))
                        .chain([
                            ("a", "post".to_string()),
                            ("starttime", time.to_string()),
                            ("comment", text),
                        ])
                        .collect(),
                        |_| Some(CommentReply::Sent),
                    ),
                    Event::PickColour => {
                        if ctx.fullscreen.get() {
                            ctx.notes.borrow_mut().show(
                                "Exit fullscreen mode to use the colour pick feature.",
                                [255, 0, 0],
                                2000.0,
                                None,
                                now,
                                h as f32,
                            );
                        } else {
                            let tx = comment_tx.clone();
                            std::thread::spawn(move || match pick_colour() {
                                Ok(Some(c)) => {
                                    let _ = tx.send(CommentReply::Colour(c));
                                }
                                Ok(None) => {}
                                Err(()) => {
                                    let _ = tx.send(CommentReply::NoPicker);
                                }
                            });
                        }
                    }
                    Event::ShowComments(on) => ctx
                        .opts
                        .borrow_mut()
                        .cfg
                        .set("ShowReplayComments", if on { "1" } else { "0" }.into()),
                    Event::Notice(text, ms) => {
                        ctx.notice.borrow_mut().show(&text, ms, now, h as f32)
                    }
                    Event::Sound(n) => play_ui(&[n]),
                }
            }
            if let Some(at) = retempo {
                match fail.as_mut() {
                    // failing: the tempo changes under the fail's frequency drop (with NC the frequency changes, and the next
                    // drop step sets its own again); the fail menu has the music stopped
                    Some(f) => {
                        if paused_at.is_none() && mods & osm_render::modselect::NC == 0 {
                            let at = f.retempo(now, music_speed().0);
                            engine = start_music(music.clone(), at);
                            engine.music_rate(f.freq_ratio());
                        }
                    }
                    // the music restarts where it is at the new speed (paused: and stays paused)
                    None => {
                        if let Some(at) = at {
                            engine = start_music(music.clone(), at);
                            floor = at;
                            if paused_at.is_some() {
                                engine.pause(true)
                            }
                        }
                    }
                }
            }
            if let Some(tip) = replay_overlay.tooltip() {
                ctx.tip.borrow_mut().set(Some(tip), now)
            }
            // the collections dialog opened here: its changes are saved now (song select reads collection.db again when it comes back)
            if let Some(id @ ("coll-delete-yes" | "coll-delete-no")) =
                ctx.dialog_pick.get().filter(|_| coll.1.is_some())
            {
                ctx.dialog_pick.set(None);
                let mut cd = ctx.collections.borrow_mut();
                if let Some(name) = coll.1.take().filter(|_| id == "coll-delete-yes") {
                    cd.remove(&name)
                }
                cd.reopen(now);
            }
            if coll.1.is_some() && !ctx.dialogs.borrow().active() {
                coll.1 = None
            }
            let events = if replaying || generated {
                ctx.collections.borrow_mut().take_events()
            } else {
                vec![]
            };
            for e in events {
                use osm_render::collections::Event;
                match e {
                    Event::Changed => save_collections(
                        ctx,
                        coll.0,
                        &ctx.collections.borrow().collections,
                        h as f32,
                    ),
                    Event::Notice(t) => ctx.notice.borrow_mut().show(&t, 1500.0, now, h as f32),
                    Event::AskDelete(name) => {
                        let o = ctx.opts.borrow();
                        use osm_render::dialog::{Dialog, ORANGE_RED, YELLOW_GREEN};
                        ctx.dialogs.borrow_mut().show(
                            Dialog::new(
                                o.l("CollectionDialog_ConfirmDeleteCollection")
                                    .replace("{0}", &name),
                            )
                            .overlay()
                            .opt(
                                o.l("General_Confirm"),
                                YELLOW_GREEN,
                                Some("coll-delete-yes"),
                            )
                            .opt(
                                o.l("General_Cancel"),
                                ORANGE_RED,
                                Some("coll-delete-no"),
                            ),
                        );
                        coll.1 = Some(name);
                    }
                    Event::Closed => {}
                }
            }
        }
        let typing = typing || replay_overlay.typing();
        ctx.music_level(Some(&engine));
        let now = ctx.t0.elapsed().as_secs_f64() * 1000.0;
        let (mx, my) = win.get_mouse_pos();
        // leaving break mode while playing (not watching) clears the centre message: when the first object starts to approach
        // (so the Loved / Qualified warning goes then) and when a break ends
        let in_break = bm.breaks.iter().any(|b| (b.0..=b.1).contains(&t));
        let break_mode = in_break || !(span_from..=span_to).contains(&t);
        if was_break && !break_mode && loaded_at.is_some() && !(replaying || generated) {
            ctx.notice.borrow_mut().clear(now)
        }
        was_break = break_mode;
        // the game cursor (window px; the replay's while watching / Auto) and the replay frame's keys (None: live input)
        // (mania's frames hold column keys, not positions: its cursor is the mouse)
        // (catch's are the catcher's x: its cursor is the mouse too)
        // (taiko's frames hold the drum keys: its cursor is the mouse too)
        let (cursor, replay_keys) = match auto
            .as_deref()
            .filter(|a| !a.is_empty() && !mania && !catch && !taiko)
        {
            Some(a) => {
                let k = frames_by(t);
                let (x, y) = match (k.checked_sub(1).map(|i| a[i]), a.get(k)) {
                    (Some(p), Some(n)) if n.t > p.t => {
                        let f = (t - p.t) as f32 / (n.t - p.t) as f32;
                        (p.x + (n.x - p.x) * f, p.y + (n.y - p.y) * f)
                    }
                    (Some(p), _) => (p.x, p.y),
                    (None, n) => n.map_or((256.0, 192.0), |n| (n.x, n.y)),
                };
                let r = h as f32 / 480.0;
                (
                    (
                        (w as f32 - 512.0 * r) / 2.0 + x * r,
                        (h as f32 - 384.0 * r) / 4.0 * 3.0 - 16.0 * r + y * r,
                    ),
                    Some(k.checked_sub(1).map_or(0, |i| a[i].keys)),
                )
            }
            None => ((mx, my), None),
        };
        let ap_pos = lazer_ap
            .as_mut()
            .filter(|a| started && !a.0.is_empty())
            .map(|(f, cur)| {
                let k = *cur;
                if k < f.len() as i64 - 1
                    && (k < 0 || (f[k as usize + 1].t - t).abs() <= (f[k as usize].t - t).abs())
                {
                    *cur += 1
                }
                let p = f[(*cur).max(0) as usize];
                (p.x, p.y)
            });
        let cursor = ap_pos.map_or(cursor, |(x, y)| {
            let r = h as f32 / 480.0;
            (
                (w as f32 - 512.0 * r) / 2.0 + x * r,
                (h as f32 - 384.0 * r) / 4.0 * 3.0 - 16.0 * r + y * r,
            )
        });
        // Flashlight follows the game cursor, every frame from the load
        if let Some(fl) = flashlight.as_mut() {
            let combo = session.events().last().map_or(0, |e| e.combo);
            fl.size = (w as f32, h as f32);
            // catch: on the catcher (no easing), sized by its own combo steps
            match session.catcher() {
                Some(c) => {
                    let r = h as f32 / 480.0;
                    fl.step_catch(
                        now - fl_t,
                        (
                            (w as f32 - 512.0 * r) / 2.0 + c.x * r,
                            (h as f32 - 384.0 * r) / 4.0 * 3.0 + osm_beatmap::catch::PLATE_Y * r,
                        ),
                        combo,
                        in_break,
                        paused_at.is_some(),
                    )
                }
                // taiko: fixed at (208, 208) on the playfield (its black cover right of x 640 is the scene's)
                None if taiko => {
                    let r = h as f32 / 480.0;
                    fl.step(
                        now - fl_t,
                        (
                            (w as f32 - 512.0 * r) / 2.0 + 208.0 * r,
                            (h as f32 - 384.0 * r) / 4.0 * 3.0 + 208.0 * r,
                        ),
                        combo,
                        in_break,
                        false,
                        paused_at.is_some(),
                    )
                }
                None if lazer_fl => {
                    // (lazer's runs on song time)
                    let el = fl_song.map_or(0, |p| t - p) as f64;
                    fl.step_lazer(
                        t as f64,
                        el,
                        cursor,
                        combo,
                        osm_render::flashlight::lazer_break(&bm, t, session.t_end - 500),
                        osm_render::flashlight::lazer_sliding(&bm, &session.open_follow(), t),
                    );
                }
                None => fl.step(
                    now - fl_t,
                    cursor,
                    combo,
                    in_break,
                    !session.open_follow().is_empty(),
                    paused_at.is_some(),
                ),
            }
        }
        fl_t = now;
        fl_song = Some(t);
        // idle cursor (Player, ruleset): outside active play the time the mouse moved
        // < 10 px per update adds up; idle after 1000 ms, while not paused, the Visual Settings drawer retracted (or absent) and no dialog open
        // (active play is stable's `Playing`: not in a break either, so a still mouse hides there too)
        let active = ctx.playing.get();
        if !active {
            idle.0 = if (mx - idle.1 .0).hypot(my - idle.1 .1) < 10.0 {
                idle.0 + (now - idle.2)
            } else {
                0.0
            };
            idle.1 = (mx, my);
        }
        idle.2 = now;
        ctx.ripple_play.set((
            !active
                && idle.0 > 1000.0
                && paused_at.is_none()
                && visual.as_ref().is_none_or(|v| v.hidden())
                && !ctx.dialogs.borrow().open(),
            replaying || generated,
        ));
        // The Pause binding or Esc
        let (left, right, smoke, pause_key) = {
            let b = &ctx.opts.borrow().binds;
            (
                b.key(OSM_LEFT),
                b.key(OSM_RIGHT),
                b.key(OSM_SMOKE),
                b.key(PAUSE),
            )
        };
        // the game keys click like the mouse buttons (not while watching: the replay's presses don't click)
        if !(replaying || generated) {
            osm_render::click::game(
                win.is_xna_down(left) || win.is_xna_down(right),
                win.is_xna_pressed(left) || win.is_xna_pressed(right),
            )
        }
        // (not while the chat has the keyboard: there Esc only closes it; F-keys still get through, so an F-key Pause binding works)
        let f_key = pause_key
            .strip_prefix('F')
            .is_some_and(|n| n.parse::<u32>().is_ok());
        let esc = !typing && (!ctx.opts_took.get() && win.is_key_pressed(Key::Escape) || (!ctx.opts_took.get() || f_key) && win.is_xna_pressed(pause_key))
            // middle click: only a pause request, not in replays, with MouseDisableWheel off (and mouse buttons enabled)
            || win.is_mouse_pressed(MouseButton::Middle) && !taken.mouse && started && !done && auto.is_none() && !pause.active()
                && { let c = &ctx.opts.borrow().cfg; !c.bool("MouseDisableWheel", false) && !c.bool("MouseDisableButtons", false) };
        if let Some(v) = visual.as_mut() {
            let vi = osm_render::visual::In {
                mouse: (mx, my),
                left: !taken.mouse && win.mouse_buttons() & 3 != 0,
                size: (w, h),
                started,
                paused: pause.menu(),
                replay: replaying || generated,
                skip_hovered: skip.as_ref().is_some_and(|s| s.hovered()),
                chat: ctx.chat.borrow().visible(),
            };
            let (sounds, changes) = v.update(now, &vi);
            // the slider's sound goes through the UI sound throttle, the checkbox's does not
            for (n, p) in sounds {
                let (n, pan) = ctx.ui_voice(n);
                if let Some(s) = ctx
                    .bank
                    .named(n)
                    .filter(|_| n != "sliderbar" || ctx.ui_sound())
                {
                    ctx.ui_sfx.hits(vec![osm_audio::Hit {
                        rate: 1.0,
                        t: 0.0,
                        s: Arc::new(s.pitched(p)),
                        vol: 1.0,
                        pan,
                    }])
                }
            }
            use osm_render::visual::Change;
            for c in &changes {
                match c {
                    Change::Dim => dim.store(v.s.dim.to_bits(), Relaxed),
                    Change::Storyboard => sb_on.store(!v.s.storyboard_off, Relaxed),
                    // the video shows / hides at once (stable bypasses its sprite), after the start with the restart notice as well
                    Change::Video => {
                        video_on.store(
                            !v.s.video_off && ctx.opts.borrow().cfg.bool("Video", true),
                            Relaxed,
                        );
                        if started {
                            let s = ctx.opts.borrow().l("FunSpoiler_Restart");
                            ctx.notice.borrow_mut().show(&s, 1000.0, now, h as f32)
                        }
                    }
                    // Before the start the map reloads with them (sprites, colours, hitsounds), after it a notice
                    Change::Skin | Change::Hitsounds if started => {
                        let s = ctx.opts.borrow().l("FunSpoiler_Restart");
                        ctx.notice.borrow_mut().show(&s, 1000.0, now, h as f32)
                    }
                    Change::Skin => {
                        skin_on.store(!v.s.skin_off, Relaxed);
                        map_sprites_load = None;
                        if v.s.skin_off {
                            play_sprites = ctx.sprites();
                            let _ = sprites_tx.send(play_sprites.clone());
                        } else if map_has_images {
                            map_sprites_load = Some(load_map_sprites())
                        }
                    }
                    Change::Hitsounds => {
                        bank = osm_audio::Bank::new(
                            map_path.parent().filter(|_| !v.s.hitsounds_off),
                            ctx.sample_dir.borrow().as_deref(),
                            ctx.builtin,
                        );
                        bank.preload_map(&bm)
                    }
                }
            }
            if !changes.is_empty() {
                // the played map now has its own settings; the set's other difficulties take its flags (the video's only with the Video
                // option on) but keep using the options until they're changed there too
                let video = ctx.opts.borrow().cfg.bool("Video", true);
                for d in ctx
                    .sets
                    .borrow_mut()
                    .iter_mut()
                    .flatten()
                    .filter(|d| d.path.parent() == Some(folder.as_path()))
                {
                    let mine = d.path == map_path;
                    d.db_visual = [
                        v.s.hitsounds_off,
                        v.s.skin_off,
                        v.s.storyboard_off,
                        if mine || video {
                            v.s.video_off
                        } else {
                            d.db_visual[3]
                        },
                        mine || d.db_visual[4],
                    ];
                }
                vis_dirty = true;
                if changes.contains(&Change::Dim)
                    && v.s.dim != ctx.opts.borrow().cfg.num("DimLevel", 80.0)
                {
                    ctx.dim_level
                        .borrow_mut()
                        .insert(folder.clone(), v.s.dim as i32);
                }
            }
            *ctx.play_tip.borrow_mut() = v.tooltip();
        }
        if music_load.as_ref().is_some_and(|h| h.is_finished()) {
            music = music_load.take().unwrap().join().ok().flatten();
            if music.is_none() {
                eprintln!("warning: no music decoded (unreadable or missing AudioFilename)")
            }
            if let Some(m) = &music {
                music_hz.store((m.native_hz() as f32).to_bits(), Relaxed)
            }
            // stable's loader ends spinners 50 ms before the track's end; the song has not started, so judging restarts on the clamped map
            let clamped = music.as_ref().is_some_and(|m| match target_src.as_mut() {
                // Target Practice: stable clamps before its circles are made (the last object's end bounds them)
                Some((src, seed, height)) => {
                    src.clamp_spinner_ends(m.len_ms() as i32) && session.events().is_empty() && {
                        bm = osm_beatmap::target::generate(src, mods, *seed, *height);
                        true
                    }
                }
                None => bm.clamp_spinner_ends(m.len_ms() as i32),
            });
            if clamped && session.events().is_empty() {
                session = Session::new(
                    &bm,
                    mods,
                    Opts {
                        version: lazer_version,
                        window_height: h as u32,
                        replay_to_end: ctx.replay_to_end.get(),
                        mania: mania_opts,
                        catch: catch_opts,
                        taiko,
                        ..Opts::default()
                    },
                );
                frames_sent = 0;
                if let Some(a) = lazer_ap.as_mut() {
                    *a = (osm_beatmap::judge::auto_inputs(&bm, mods, 0), -1)
                }
                if let Some(au) = &auto {
                    session.replay = true;
                    session.generated = generated;
                    for &f in au {
                        session.push(f)
                    }
                }
                sched = osm_audio::Scheduler::new(&bm);
                sched.cinema = cinema;
                sched.sample_rate = osm_audio::samples_rate(&bm, mods);
                spinner_spans = osm_beatmap::judge::spinner_spans(&bm);
                let _ = reload_tx.send(bm.clone());
            }
            // without its audio stable's Player leaves for song select ("can't load audio")
            if music.is_none() {
                let (now, h) = (
                    ctx.t0.elapsed().as_secs_f64() * 1000.0,
                    win.get_size().1 as f32,
                );
                ctx.notes.borrow_mut().show_default(
                    &ctx.opts.borrow().l("Player_CantLoadAudio"),
                    now,
                    h,
                );
                (retry, to_rank) = (false, false);
                ctx.fade_out(true);
            }
        }
        if samples_load.as_ref().is_some_and(|h| h.is_finished()) {
            sb_samples = samples_load.take().unwrap().join().unwrap_or_default()
        }
        if skip_load.as_ref().is_some_and(|h| h.is_finished()) {
            if let (Ok(f), Some(sk)) = (skip_load.take().unwrap().join(), skip.as_mut()) {
                sk.set_frames(f, framerate)
            }
        }
        // a resize across the high-resolution threshold reloads the textures, in play too (stable's `TextureManager.Reload`)
        if ctx.hires.get() != ctx.hires_applied.get() {
            ctx.reskin();
            if skin_on.load(Relaxed) && map_has_images {
                map_sprites_load = Some(load_map_sprites())
            } else {
                play_sprites = ctx.sprites();
                let _ = sprites_tx.send(play_sprites.clone());
            }
        }
        if map_sprites_load.as_ref().is_some_and(|h| h.is_finished()) {
            if let Some(sp) = map_sprites_load.take().unwrap().join().ok().flatten() {
                play_sprites = sp.clone();
                let _ = sprites_tx.send(sp);
            }
        }
        let loaded = music_load.is_none()
            && samples_load.is_none()
            && map_sprites_load.is_none()
            && skip_load.is_none()
            && board_ready.load(Relaxed)
            && now >= load_min;
        if loaded {
            load_spinner.load_complete(now)
        }
        if prev_vol > if loaded { 0.0 } else { 0.4 } {
            prev_vol -= 0.02 * (now - prev_t) * 60.0 / 1000.0
        }
        prev_t = now;
        if let Some(e) = &mut preview {
            if prev_vol <= 0.0 {
                e.stop();
                preview = None
            } else {
                e.music_volume(prev_vol as f32)
            }
        }
        // a match play tells the server it loaded, then waits for every player
        let mut versus_fx = vec![];
        if let Some(v) = &versus {
            if loaded && !std::mem::replace(&mut versus_loaded, true) {
                versus_fx.extend(v.loaded())
            }
        }
        let all_loaded = versus
            .as_mut()
            .is_none_or(|v| v.update(&ctx.multi.borrow(), now, &mut versus_fx));
        if let Some(v) = versus.as_mut() {
            // the latest score frame, the bar emptying (the play goes on), the other players' frames on the board
            // (with the type of the object that changed it; none while a tag match's Autoplay stream has the input)
            if rec.ghosts.len() > versus_ghosts {
                versus_ghosts = rec.ghosts.len();
                let mut f = rec.ghosts.last().unwrap().clone();
                // shortcut: stable sends the scoring object's type in every mode; taiko / mania / catch send Normal (1) here, as their events don't index the map's objects 1:1. Only tag matches (osu! only) read it; port the per-mode objects if a server ever does
                f.tag = session
                    .events()
                    .last()
                    .filter(|_| !mania && !catch && !taiko)
                    .and_then(|e| bm.hit_objects.get(e.obj))
                    .map_or(1, osm_render::tag::type_bits);
                if tag_play.as_ref().is_none_or(|tp| !tp.tag.auto) {
                    v.score(f, now, &mut versus_fx)
                }
            }
            let emptied = session.emptied();
            let was_failed = v.failed;
            v.hp(
                emptied.is_some() && std::mem::replace(&mut versus_emptied, emptied) != emptied,
                session.hp(),
                &mut versus_fx,
            );
            // recovered (`Recover`): the "#n" text waits again
            if was_failed && !v.failed {
                if let Some(b) = board.as_mut() {
                    b.vs_reset_text()
                }
            }
            versus_failed_once |= v.failed;
            let events = std::mem::take(&mut ctx.multi.borrow_mut().play_events);
            for e in events {
                use osm_render::multi::Incoming as I;
                let slot_of = |id: i32| versus_ids.iter().find(|r| r.0 as i32 == id).map(|r| r.0);
                match (e, board.as_mut()) {
                    (I::Score(slot, f), Some(b)) => {
                        if f.time < last_end {
                            versus_hp
                                .entry(slot)
                                .or_default()
                                .push((f.time as f32, (f.hp as f32 / 200.0).min(1.0)))
                        }
                        b.vs_frame(slot, &f, now);
                        if let Some(tp) = tag_play.as_mut() {
                            tp.frame(
                                b,
                                slot,
                                &f,
                                &session,
                                t,
                                break_mode || passed || fail.is_some(),
                            )
                        }
                    }
                    (I::PlayerFailed(i), Some(b)) => {
                        if let Some(s) = slot_of(i) {
                            b.vs_failed(s, now)
                        }
                        // a tag match (`HandlePlayerFailed`): in a team mode the play ends on the team results; otherwise the own bar
                        // empties too (a fail, unless No Fail)
                        if let (Some(tp), None, None) =
                            (tag_play.as_mut(), fail.as_ref(), session.failed())
                        {
                            if tp.team_mode {
                                tp.tag_results = false;
                                if !to_rank && !ctx.fading_out() {
                                    to_rank = true;
                                    ctx.fade_out(true)
                                }
                                v.complete(now, &mut versus_fx);
                                versus_fx.push(osm_render::multi::Effect::ClearMassive);
                            } else if mods & osm_render::modselect::NF == 0 {
                                session.force_fail(t)
                            }
                        } else if let (None, Some(s)) = (tag_play.as_ref(), slot_of(i)) {
                            // team VS: a whole team failed (ours: the play fails for real; theirs: it ends to the results)
                            let team = versus_teams.get(&s).copied().unwrap_or(0);
                            if versus_team && b.team_failed(team) && !to_rank {
                                let ours = versus_teams.get(&versus_me) == Some(&team);
                                match v.whole_team_failed(
                                    ours,
                                    mods & osm_render::modselect::NF != 0,
                                    now,
                                    &mut versus_fx,
                                ) {
                                    Some(true) => {
                                        to_rank = true;
                                        ctx.fade_out(true)
                                    }
                                    Some(false) => {
                                        if session.failed().is_none() {
                                            session.force_fail(t)
                                        }
                                    }
                                    None => {}
                                }
                            }
                        }
                    }
                    (I::PlayerSkipped(i), Some(b)) => {
                        if let Some(s) = slot_of(i) {
                            b.vs_skipped(s, now)
                        }
                    }
                    (I::PlayerLeft(i), Some(b)) => b.vs_left(i, now),
                    (I::Abort, _) if !to_rank && !ctx.fading_out() => {
                        to_rank = true;
                        ctx.fade_out(true)
                    }
                    _ => {}
                }
            }
            if let Some(b) = board.as_mut() {
                for &(slot, id) in &versus_ids {
                    b.vs_avatar(slot, ctx.multi_user(id).and_then(|u| u.avatar))
                }
                // the skip marks go once the intro's skip point has passed
                if !versus_skips_cleared && t >= skip_boundary {
                    versus_skips_cleared = true;
                    b.vs_clear_skipped(now)
                }
            }
            // a lost connection goes to the main menu
            if !ctx.online.borrow().connected && !ctx.fading_out() {
                versus_fx.push(osm_render::multi::Effect::Notify(
                    osm_render::multi::Text::Key("Lobby_Bancho_Fail"),
                    None,
                    0.0,
                ));
                versus_fx.push(osm_render::multi::Effect::ToMenu);
                ctx.fade_out(true);
            }
        }
        ctx.multi_apply(versus_fx, h as f32);
        if loaded_at.is_none()
            && loaded
            && all_loaded
            && prev_vol <= 0.0
            && load_spinner.gone(now)
            && !visual.as_ref().is_some_and(|v| v.is_open())
        {
            loaded_at = Some(
                now + if replaying || generated || test.is_some() {
                    0.0
                } else {
                    rng().next_range(0, 600) as f64
                },
            );
            ctx.bg_loading.set(false);
            // a replay with mods: its buttons move down for the mod icons
            if mods != 0 {
                replay_overlay.push_down(now)
            }
            // stable's load completion: the storyboard takes over the background here, before the start jitter
            load_done.store(true, Relaxed);
            osm_beatmap::curve::forget_paths();
            load_time.store(now.to_bits(), Relaxed);
        }
        if !started && loaded_at.is_some_and(|at| now >= at) {
            started = true;
            engine = start_music(music.clone(), song_start);
        }
        let drawer_open = visual.as_ref().is_some_and(|v| v.is_open());
        // stable's break mode (also before the first object's approach and after the last object), and the lead-in before the audio
        let no_pause_wait = break_mode || t < 0 || replaying || generated;
        // the boss key's pause request: the pause toggle without Esc's other uses (dropped before the audio starts, as in stable)
        // (the comment box's focus asks for the same toggle)
        // (asked while waiting for the resume click: back to the pause menu)
        let repause = want_pause && pause.active() && !pause.menu();
        let boss = (ctx.boss_pause.take() || std::mem::take(&mut want_pause))
            && started
            && !done
            && fail.is_none()
            && paused_at.is_none();
        // a match play has no pause: Esc asks to leave (stable's versus `TogglePause`)
        let esc = if let (Some(v), true) = (versus.as_mut(), esc && !ctx.fading_out()) {
            let mut fx = vec![];
            let exit = v.esc(
                &mut ctx.multi.borrow_mut(),
                loaded_at.is_some(),
                now,
                &mut fx,
            );
            ctx.multi_apply(fx, h as f32);
            match exit {
                osm_render::multi::Exit::Stay => {}
                osm_render::multi::Exit::ToSetup => {
                    ctx.multi_goto.set(Some(super::multi::MultiGoto::Setup));
                    ctx.fade_out(true)
                }
                osm_render::multi::Exit::ToLobby => ctx.fade_out(true),
            }
            false
        } else {
            esc
        };
        let boss = boss && versus.is_none();
        if !pause.active() && !ctx.fading_out() {
            // Esc while failing: frequency 300, so the menu opens two ticks later
            if let Some(f) = fail.as_mut().filter(|_| esc) {
                f.freq = 300.0
            }
            // While the Player is still loading Esc goes straight to song select; in the 0..600 ms wait after the load the pause request
            // is dropped (stable consumes it before its audio setup has run)
            // Esc once passed goes to the results (stable's DoPass), not back to song select
            else if esc && passed && fail.is_none() {
                to_rank = !cinema;
                ctx.fade_out(true)
            }
            // Target Practice: a miss without No Fail ends the play as a pass (stable's DoPass)
            else if session.target_ended().is_some() {
                to_rank = !cinema;
                ctx.fade_out(true)
            } else if paused_at.is_none() && music_time(&engine) >= quit_at as f64
                || esc && (done || auto.is_some() || loaded_at.is_none())
            {
                ctx.fade_out(true)
            }
            // and the storyboard ended (its last command time − 500)
            // (Cinema goes back to song select)
            else if done
                && fail.is_none()
                && t >= session.t_end - 500 + 3000
                && t >= sb.end - 500
                && versus.as_mut().is_none_or(|v| {
                    let mut fx = vec![];
                    let go = v.passed(&ctx.multi.borrow(), now, &mut fx);
                    ctx.multi_apply(fx, h as f32);
                    go
                })
            {
                to_rank = !cinema;
                ctx.fade_out(true)
            } else if (esc || boss)
                && !no_pause_wait
                && last_pause.is_some_and(|p| (t as f64) - p < 1000.0)
            {
                // a bottom-right notification (dark red, 100 ms per character)
                let s = ctx.opts.borrow().l("Player_WaitBeforePausing");
                ctx.notes.borrow_mut().show_default(&s, now, h as f32);
            } else if (esc || boss) && started {
                // the music channel pauses (already paused during Easy's recovery), `pause-loop` starts
                paused_at = Some(music_time(&engine).max(floor));
                last_pause = paused_at;
                engine.pause(true);
                pause_loop = Some((0.0, now));
                pause.pause(now, (mx, my), (w, h));
                prev_buttons = win.mouse_buttons();
            }
        } else if pause.active() {
            // DisableMouseButtons only applies while playing (stable's active-play window): not on the pause menu, but again while
            // waiting for the resume click (stable has cleared Paused then), so only the game keys click the resume cursor
            let disabled =
                ctx.playing.get() && ctx.opts.borrow().cfg.bool("MouseDisableButtons", false);
            let buttons = if taken.mouse || disabled {
                0
            } else {
                win.mouse_buttons()
            };
            // the game keys don't click the pause menu under a visible chat (they still click the resume cursor)
            let game_keys = !(pause.menu() && ctx.chat.borrow().visible());
            let click = buttons & !prev_buttons != 0
                || game_keys && (win.is_xna_pressed(left) || win.is_xna_pressed(right));
            prev_buttons = buttons;
            // stable's pause keys per mode: Up / Down / Enter, Space too outside mania, and the mode's own keys (taiko: centres select,
            // rims move; catch: Dash selects, Left / Right move). The Skip key is taken first (a skip, which does nothing while paused),
            // so with Skip on Space (the default) Space doesn't select
            let mut keys = vec![];
            {
                let b = &ctx.opts.borrow().binds;
                let skip_key = b.key(SKIP);
                let mut named: Vec<(&str, char)> =
                    vec![("Up", 'u'), ("Down", 'd'), ("Enter", '\n')];
                if !mania {
                    named.push(("Space", '\n'))
                }
                if taiko {
                    named.extend([
                        (b.key(TAIKO_INNER_LEFT), '\n'),
                        (b.key(TAIKO_INNER_RIGHT), '\n'),
                        (b.key(TAIKO_OUTER_RIGHT), 'd'),
                        (b.key(TAIKO_OUTER_LEFT), 'u'),
                    ])
                }
                if catch {
                    named.extend([
                        (b.key(FRUITS_DASH), '\n'),
                        (b.key(FRUITS_RIGHT), 'd'),
                        (b.key(FRUITS_LEFT), 'u'),
                    ])
                }
                for (k, c) in named {
                    if k != skip_key && win.is_xna_pressed(k) && !keys.contains(&c) {
                        keys.push(c)
                    }
                }
                // the Pause binding acts as Esc there too
                if win.is_key_pressed(Key::Escape) || win.is_xna_pressed(pause_key) {
                    keys.push('\x1b')
                }
            }
            // the comment box's typing
            if typing {
                keys.clear()
            }
            if taken.keys {
                keys.retain(|c| !"ud".contains(*c))
            }
            // the chat (or the options panel) has the keyboard
            if ctx.opts_took.get() {
                keys.clear()
            }
            if repause {
                keys.push('\x1b')
            }
            // the pause menu takes no input under the open drawer
            let instant = no_pause_wait || mods & (128 | 8192) != 0 || mania || catch || taiko;
            let (sounds, act) = pause.update(
                now,
                (mx, my),
                click,
                &keys,
                (w, h),
                !ctx.fading_out() && !drawer_open,
                instant,
            );
            for s in sounds {
                play_ui(s)
            }
            use osm_render::pause::Action;
            match act {
                Action::Continue => {
                    pause_loop = None;
                    sfx.loops(vec![])
                }
                Action::Pause => pause_loop = Some((0.0, now)),
                // the music stays paused while Easy's recovery is still refilling
                Action::Resume => {
                    if let Some(p) = paused_at.take() {
                        if recovery.0.is_none() {
                            engine.pause(false)
                        }
                        floor = p
                    }
                }
                Action::Retry => {
                    retry = true;
                    ctx.fade_out(true)
                }
                Action::Back => ctx.fade_out(true),
                Action::None => {}
            }
            if pause.resume_hovered(now) {
                ctx.tip
                    .borrow_mut()
                    .set(Some(&ctx.opts.borrow().l("Player_ClickToResume")), now)
            }
            // F1 on the fail menu (not when watching): the failed play again as a replay, at once
            if pause.failed_menu()
                && !(replaying || generated)
                && !taken.keys
                && win.is_key_pressed(Key::F1)
            {
                watch_failed = true;
                break;
            }
            // F2 (offered by the fail menu's text): the failed play's replay to Replays/; F3 (osmium's own line): rendered to a video
            let (save, render) = (
                win.is_key_pressed(Key::F2),
                osm_render::extras::enabled() && win.is_key_pressed(Key::F3),
            );
            if pause.failed_menu() && !(replaying || generated) && !taken.keys && (save || render) {
                let j = session.snapshot(&bm, false);
                let mut s = osm_render::ranking::Score::from_judged(
                    &j,
                    if mania {
                        0
                    } else {
                        osm_render::ranking::max_combo(&bm, &j)
                    },
                    mods,
                );
                s.player = ctx
                    .opts
                    .borrow()
                    .cfg
                    .str("Username")
                    .filter(|u| !u.trim().is_empty())
                    .unwrap_or("Guest")
                    .to_string();
                let md5 = std::fs::read(map_path)
                    .map(|b| osm_render::bancho::md5_hex(&b))
                    .unwrap_or_default();
                let m = |k: &str| bm.metadata.get(k).map_or("", |s| s.as_str());
                let title = osm_render::replay_overlay::display_title(
                    m("Artist"),
                    m("Title"),
                    m("Version"),
                    &map_path.file_name().unwrap_or_default().to_string_lossy(),
                );
                let play = local_play(&s, &md5, &j, true, &rec, skip_boundary);
                if save {
                    ctx.export_replay(&play, &title, h as f32)
                }
                if render {
                    ctx.start_render(&play.osr(), &title, &play.player, false, h as f32)
                }
            }
            track_cursor(
                &mut hist,
                Input {
                    t: now as i32,
                    x: mx,
                    y: my,
                    keys: buttons
                        | (win.is_xna_down(left) as i32 * 5)
                        | (win.is_xna_down(right) as i32 * 10),
                },
            );
        }
        // quick retry (also while paused / failed; not with Cinema): `pause-retry-click` and the map restarts
        // (a visible chat has the keyboard: the key reads as released)
        if mods & osm_render::modselect::CINEMA == 0
            && ctx.retry_hold(win, !ctx.chat.borrow().visible(), now, &mut retry_last)
        {
            play_ui(&["pause-retry-click"]);
            retry = true
        }
        if let Some((v, last)) = pause_loop.as_mut() {
            let f = ((now - *last) / (1000.0 / 60.0)) as f32;
            let nv = (*v + (if win.focused() { 0.05 } else { -0.05 }) * f).clamp(0.0, 1.0);
            // (before the paused frames' early `continue`) (re)sent only on a change: the first update of a pause starts the loop
            if nv != *v || f == 0.0 {
                if let Some(s) = bank
                    .map_file("pause-loop")
                    .or_else(|| ctx.bank.named("pause-loop"))
                {
                    sfx.loops(vec![osm_audio::LoopSpec {
                        key: (usize::MAX, 0),
                        s,
                        vol: nv,
                        rate: 1.0,
                        pan: 0.0,
                    }])
                }
            }
            (*v, *last) = (nv, now);
        }
        // (these keys work while paused too, as stable's key handler runs them before its pause-menu keys)
        // ToggleScoreboard flips the leaderboard (once loaded, no transition running; not with Alt, and Shift + it is the interface toggle)
        let (alt, shift) = (
            win.is_key_down(Key::AltLeft) || win.is_key_down(Key::AltRight),
            win.is_key_down(Key::ShiftLeft) || win.is_key_down(Key::ShiftRight),
        );
        let toggle = !taken.keys
            && !alt
            && !shift
            && loaded_at.is_some()
            && ctx.fade.get().1 == Fade::Idle
            && win.is_xna_pressed(ctx.opts.borrow().binds.key(TOGGLE_SCOREBOARD));
        // Shift + it: the interface on / off (saved), "Interface enabled / disabled" for 1000 ms
        if !taken.keys
            && !alt
            && shift
            && loaded_at.is_some()
            && ctx.fade.get().1 == Fade::Idle
            && win.is_xna_pressed(ctx.opts.borrow().binds.key(TOGGLE_SCOREBOARD))
        {
            let mut o = ctx.opts.borrow_mut();
            let on = !o.cfg.bool(iface_key, iface_default);
            o.cfg.set(iface_key, if on { "1" } else { "0" }.into());
            let s = o.l(if on {
                "Player_InterfaceEnabled"
            } else {
                "Player_InterfaceDisabled"
            });
            drop(o);
            ctx.notice.borrow_mut().show(&s, 1000.0, now, h as f32);
        }
        if let Some(b) = board.as_mut().filter(|_| toggle) {
            let (shown, hidden) = {
                let o = ctx.opts.borrow();
                (
                    o.l("Player_ScoreBoardShowStatus2"),
                    o.l("Player_ScoreBoardShowStatus"),
                )
            };
            b.toggle(break_mode, shown, hidden, now);
            if !(replaying || generated) {
                ctx.opts.borrow_mut().cfg.set(
                    "ScoreboardVisible",
                    if b.always_visible { "1" } else { "0" }.into(),
                )
            }
        }
        // mania scroll speed: IncreaseSpeed / DecreaseSpeed (or Ctrl + Plus / Minus; also while paused), until 5 s past the first note (any time when watching)
        if mania
            && !taken.keys
            && loaded_at.is_some()
            && ctx.fade.get().1 == Fade::Idle
            && (t <= first_note + 5000 || replaying || generated)
        {
            let ctrl = win.is_key_down(Key::ControlLeft) || win.is_key_down(Key::ControlRight);
            let (inc, dec) = {
                let b = &ctx.opts.borrow().binds;
                (b.key(MANIA_FASTER), b.key(MANIA_SLOWER))
            };
            let d = if win.is_xna_pressed(inc) || ctrl && win.is_xna_pressed("OemPlus") {
                1
            } else if win.is_xna_pressed(dec) || ctrl && win.is_xna_pressed("OemMinus") {
                -1
            } else {
                0
            };
            if d != 0 {
                // the player's change owns the speed: a watched replay's speeds no longer apply
                speed_owned = true;
                speed = (speed + d).clamp(1, 40);
                relative_speed.store(
                    osm_beatmap::mania::relative_speed(&bm, mods, speed, bpm_scale).to_bits(),
                    Relaxed,
                );
                if !(replaying || generated) {
                    ctx.opts
                        .borrow_mut()
                        .cfg
                        .set("ManiaSpeed", speed.to_string());
                    if per_map {
                        if let Some(d) = ctx
                            .sets
                            .borrow_mut()
                            .iter_mut()
                            .flatten()
                            .find(|d| d.path == map_path)
                        {
                            d.mania_speed = speed as u8
                        }
                    }
                }
                let msg = ctx
                    .opts
                    .borrow()
                    .l("ConfigMania_OsuManiaSpeedSet")
                    .replace("{0}", &mania_speed_text(ctx, speed));
                ctx.notice.borrow_mut().show(&msg, 1750.0, now, h as f32);
            }
        }
        // IncreaseAudioOffset / DecreaseAudioOffset (Alt: 1 ms, else 5), also while watching: the map's local offset, live, within
        // ±1000, only up to 10 s past the first object or in break mode, at most every 150 ms; while paused only a notice
        // (mania: Ctrl + Plus / Minus is the scroll speed's)
        if !taken.keys && !typing && loaded_at.is_some() && ctx.fade.get().1 == Fade::Idle {
            let (inc, dec) = {
                let b = &ctx.opts.borrow().binds;
                (
                    b.key(INCREASE_OFFSET).to_string(),
                    b.key(DECREASE_OFFSET).to_string(),
                )
            };
            let speed_key = |k: &str| {
                mania
                    && (win.is_key_down(Key::ControlLeft) || win.is_key_down(Key::ControlRight))
                    && matches!(k, "OemPlus" | "OemMinus")
            };
            let step = if win.is_key_down(Key::AltLeft) || win.is_key_down(Key::AltRight) {
                1
            } else {
                5
            };
            let d = if win.is_xna_pressed(&inc) && !speed_key(&inc) {
                step
            } else if win.is_xna_pressed(&dec) && !speed_key(&dec) {
                -step
            } else {
                0
            };
            if d != 0 && (paused_at.is_some() || pause.active()) {
                let s = ctx.opts.borrow().l("Player_OffsetChangeUnpause");
                ctx.notice.borrow_mut().show(&s, 1000.0, now, h as f32);
            } else if d != 0
                && (t <= first_note.saturating_add(10000) || break_mode)
                && now - offset_changed >= 150.0
            {
                offset_changed = now;
                local_offset.set((local_offset.get() + d).clamp(-1000, 1000));
                // saved with the map's entry in osu!.db (its online block is written whole, from the values read)
                if let Some(e) = ctx
                    .sets
                    .borrow_mut()
                    .iter_mut()
                    .flatten()
                    .find(|e| e.path == map_path)
                {
                    (e.offsets.0, e.replied) = (local_offset.get(), true)
                }
                let s = ctx
                    .opts
                    .borrow()
                    .l("Player_LocalBeatmapOffsetSet")
                    .replace("{0}", &local_offset.get().to_string());
                ctx.notice.borrow_mut().show(&s, 1000.0, now, h as f32);
            }
        }
        if paused_at.is_some() {
            ctx.player_bloom.set(false);
            if let Some(s) = skip.as_mut() {
                s.pause_dim(t, pause.bg_alpha(now), now)
            }
            if let Some(mut cv) = rx.try_iter().reduce(|mut a, mut b| {
                b.upload.append(&mut a.upload);
                b
            }) {
                // the playfield's cursor stays where it was; the live one goes over the pause screen
                if let Some(c) = cv.cursor.take() {
                    cv.cmds.truncate(c)
                }
                if let Some(e) = &epilepsy {
                    e.draw(&mut cv, now, true)
                }
                sparkles.draw(&mut cv, &play_sprites, now, 1.0 - pause.bg_alpha(now));
                let from = cv.cmds.len();
                pause.draw(&mut cv, now);
                if let Some(v) = visual.as_ref() {
                    osm_render::draw::fade_from(&mut cv, from, v.pause_alpha(now))
                }
                // the skip button is in stable's top layer: over the pause screen, under Visual Settings (Cinema: its layer is at alpha 0)
                if let Some(s) = skip.as_ref().filter(|_| !cinema) {
                    s.draw(&mut cv, now)
                }
                if let Some(v) = visual.as_mut() {
                    v.draw(&mut cv, now)
                }
                if cinema {
                    cv.cursor = Some(cv.cmds.len())
                } else {
                    osm_render::skinned::draw_cursor_inputs(
                        &mut cv,
                        &play_sprites,
                        &hist,
                        now as i32,
                        h as f32 / 480.0,
                        |x, y| (x, y),
                    )
                }
                ctx.present(win, cv);
            }
            let mut sl = slot.lock().unwrap();
            gclock.step(t, now, osm_beatmap::score::rate(mods) * ff_rate.get());
            // Easy's refill stands still while paused (its running knob pulse plays out on the game clock)
            if let Some(r) = recovery.0.as_mut() {
                r.1 = now
            }
            {
                let (sliding, spinning) = if fail.is_some() {
                    (false, false)
                } else {
                    objects.active(t)
                };
                sparkles.tick(now, sliding, spinning, replaying || generated)
            }
            if sl.is_none() && ctx.frame_due(win, now) {
                let mut j = session.snapshot_after(&bm, true, frames_sent);
                frames_sent = session.input_count();
                if let Some((d, ..)) = recovery.0 {
                    j.hold_display(t, d)
                }
                *sl = Some((
                    j,
                    t,
                    fail_ticks,
                    false,
                    layers,
                    (gclock.clone(), now),
                    flashlight,
                    knob(&recovery.0, now),
                    None,
                ));
                renderer.kick()
            }
            drop(sl);
            renderer.flush();
            // stable's 60 Hz clock runs on while paused (the Player's update, smoke included, does not)
            let keep_grid = replaying
                || generated
                || fail.is_none() && {
                    let (sliding, spinning) = objects.active(t);
                    sliding || spinning
                };
            sixty_clock.update(now, keep_grid, win.minimized() || !win.focused());
            layers_t = now; // paused: the fades hold
            ctx.poll_sleep(win);
            continue;
        }
        if ctx.fading_out() {
            let _ = frozen.compare_exchange(i32::MIN, t, Relaxed, Relaxed);
        }
        // (taiko: once its judge has completed the play: under half a bar there fails it instead)
        if !passed
            && fail.is_none()
            && recovery.0.is_none()
            && t > session.t_end - 300
            && (!taiko || session.completed())
        {
            (passed, passed_at) = (true, now);
            // stable's `Ruleset.OnCompletion`: the additive layer (kiai / burst stars, cursor sparks) fades out over 700 ms
            completed.store(t, Relaxed);
            sparkles.completed = Some(now);
        }
        // outro skip: once passed (200 ms after the last object's end) with more than 3 s of storyboard left, the button comes back (only
        // the Skip key without an intro skip button, whose sprite never got a layer)
        if fail.is_none() && !outro_skip.0 && t > session.t_end - 300 && sb.end - t > 3000 {
            outro_skip.0 = true;
            if let Some(s) = skip.as_mut() {
                s.reopen(now)
            }
        }
        let skip_key = !taken.keys && win.is_xna_pressed(ctx.opts.borrow().binds.key(SKIP));
        if let Some(b) = board.as_mut() {
            let ev = session.events();
            for e in &ev[combo_seen.min(ev.len())..] {
                max_combo = max_combo.max(e.combo)
            }
            combo_seen = ev.len();
            // a lazer skin layout's leaderboard box sets the board's rows and width
            // (a match's board keeps its own rows)
            if !versus_on {
                b.fit_layout(
                    play_sprites.layout.as_ref(),
                    ["osu", "taiko", "fruits", "mania"][mode_n.clamp(0, 3) as usize],
                    now,
                    h as f32,
                )
            }
            if versus_on {
                // (the own row follows the server's echo of the own frames, as the others')
                if done && fail.is_none() && !std::mem::replace(&mut versus_completed, true) {
                    b.vs_completed(now)
                }
                if let Some(tp) = tag_play.as_mut() {
                    tp.board(b, &ctx.skin(), now, h as f32)
                }
                b.update_versus(
                    now,
                    t,
                    first_end,
                    break_mode,
                    done,
                    tag_play.as_ref().map(|tp| tp.text.clone()),
                    h as f32,
                );
            } else {
                b.update(
                    now,
                    ev.last().map_or(0, |e| e.score),
                    max_combo,
                    break_mode,
                    done,
                    h as f32,
                );
            }
        }
        // a watched mania replay's scroll speed (its frames' y): a relative speed, or the speed setting for replays from 20141029 to
        // 20151010; not once the player changed the speed (stable's `SpeedMania.SetSpeed`, not owned)
        if let (Some(ver), Some(frames), false) = (replay_speed, auto.as_ref(), speed_owned) {
            if let Some(f) = frames_by(t)
                .checked_sub(1)
                .map(|k| frames[k])
                .filter(|f| f.y > 0.0)
            {
                let bpm_k = osm_beatmap::mania::relative_speed(&bm, mods, 1, bpm_scale);
                let rel = if (20141029..20151010).contains(&ver) {
                    speed = (f.y as f64).round().clamp(1.0, 40.0) as i32;
                    speed as f64 * bpm_k
                } else {
                    speed = (f.y as f64 / bpm_k).round().clamp(1.0, 40.0) as i32;
                    f.y as f64
                };
                relative_speed.store(rel.to_bits(), Relaxed);
            }
        }
        let outro_now = outro_skip.0 && !outro_skip.1;
        let skipped = match skip
            .as_mut()
            .filter(|_| fail.is_none() && !ctx.fading_out() && started)
        {
            Some(s) => {
                // no skip-button clicks under the open drawer
                let buttons = if taken.mouse || drawer_open {
                    0
                } else {
                    win.mouse_buttons()
                };
                let click = buttons & !prev_buttons != 0
                    || win.is_xna_pressed(left)
                    || win.is_xna_pressed(right);
                prev_buttons = buttons;
                // still before the audio start (lead-ins under 10 s) with a skip point past 6 s: the first skip only goes to 0, the button stays
                let double = !outro_now
                    && t < if song_start > -10000.0 {
                        0
                    } else {
                        -(song_start as i32)
                    } - if replaying || generated { 50 } else { 0 }
                    && s.target > 6000;
                s.update(
                    now,
                    t,
                    (mx, my),
                    click,
                    skip_key,
                    (w, h),
                    rng().next_range(0, 300) as f64,
                    double,
                )
                .then_some(double)
            }
            None => (outro_now && skip_key && fail.is_none() && !ctx.fading_out()).then_some(false),
        };
        // a match play asks the server to skip; the skip happens once every player asked
        let skipped = match versus.as_mut() {
            Some(v) if !outro_now && (skipped.is_some() || v.granted(&ctx.multi.borrow())) => {
                let mut fx = vec![];
                let go = v.skip(
                    &ctx.multi.borrow(),
                    t < skip_boundary && started && paused_at.is_none(),
                    &mut fx,
                );
                ctx.multi_apply(fx, h as f32);
                if go {
                    if let Some(b) = board.as_mut() {
                        b.vs_clear_skipped(now)
                    }
                }
                go.then_some(false)
            }
            _ => skipped,
        };
        if let Some(double) = skipped {
            play_ui(&["menuhit"]);
            if outro_now {
                // to the results at once
                outro_skip.1 = true;
                to_rank = !cinema;
                ctx.fade_out(true);
            } else {
                // the screen flashes 80 % dark, the epilepsy warning and queued sample events (the countdown) stop, seek to the
                // skip point + rand(−80, 90) (or 0)
                ctx.flash(80.0);
                countdown_sounds.clear();
                if let Some(e) = epilepsy.as_mut() {
                    e.skip(now)
                }
                let to = if double {
                    0.0
                } else {
                    (skip.as_ref().map_or(0, |s| s.target) + rng().next_range(-80, 90)) as f64
                };
                engine = start_music(music.clone(), to);
                floor = to;
                session.skip(t, to as i32);
            }
        }
        // (catch's playfield isn't raised 16 like osu!'s)
        let (x, y) = ap_pos.unwrap_or_else(|| Scene::screen_to_field(mx, my, w, h));
        let y = if catch { y - 16.0 } else { y };
        mouse_lamps.store(
            replaying || generated || !ctx.opts.borrow().cfg.bool("MouseDisableButtons", false),
            Relaxed,
        );
        // DisableMouseButtons masks the mouse only while playing (stable's active-play window): in the lead-in, breaks and outro mouse
        // presses still count (and expand the cursor)
        let keys = if mania {
            // mania: one bit per column, held when its key (or a special column's alternate) is down
            column_keys.iter().enumerate().fold(0, |b, (c, ks)| {
                b | (ks.iter().any(|k| win.is_xna_down(k)) as i32) << c
            })
        } else {
            let k =
                (if ctx.playing.get() && ctx.opts.borrow().cfg.bool("MouseDisableButtons", false) {
                    0
                } else {
                    win.mouse_buttons()
                }) | ((win.is_xna_down(left) as i32) * 5)
                    | ((win.is_xna_down(right) as i32) * 10)
                    | ((win.is_xna_down(smoke) as i32) * 16); // replay frame bit 16 = Smoke
            if catch {
                // catch: the dash key counts as M1 (like stable's left button); the move keys ride on bits a replay frame never has
                let b = &ctx.opts.borrow().binds;
                k | (win.is_xna_down(b.key(FRUITS_DASH)) as i32)
                    | (win.is_xna_down(b.key(FRUITS_LEFT)) as i32 * osm_beatmap::judge::CATCH_LEFT)
                    | (win.is_xna_down(b.key(FRUITS_RIGHT)) as i32
                        * osm_beatmap::judge::CATCH_RIGHT)
            } else if taiko {
                // taiko: the left mouse button and the centre keys hit the centre (left / right half), the right button and the rim keys
                // the rim; the bits are stable's replay buttons (Left1 / Left2 centre, Right1 / Right2 rim)
                use osm_beatmap::taiko::judge::{DON_L, DON_R, KAT_L, KAT_R, PRESS_SHIFT};
                let b = &ctx.opts.borrow().binds;
                let mouse = if ctx.playing.get()
                    && ctx.opts.borrow().cfg.bool("MouseDisableButtons", false)
                {
                    0
                } else {
                    win.mouse_buttons() & 3
                };
                let bits = [DON_L, DON_R, KAT_L, KAT_R];
                let down = [
                    TAIKO_INNER_LEFT,
                    TAIKO_INNER_RIGHT,
                    TAIKO_OUTER_LEFT,
                    TAIKO_OUTER_RIGHT,
                ]
                .map(|k| win.is_xna_down(b.key(k)));
                let held = mouse
                    | down
                        .iter()
                        .zip(bits)
                        .fold(0, |a, (&d, bit)| a | d as i32 * bit)
                    | (win.is_xna_down(smoke) as i32 * 16);
                // stable's instant presses: a key down that wasn't at the last update, a mouse button down while its side (the button, or a
                // key press on that side) wasn't
                let mut new = (0..4)
                    .filter(|&k| down[k] && !taiko_prev.0[k])
                    .fold(0, |a, k| a | bits[k]);
                if mouse & 1 != 0 && taiko_prev.1 & 1 == 0 {
                    new |= DON_L
                }
                if mouse & 2 != 0 && taiko_prev.1 & 2 == 0 {
                    new |= KAT_L
                }
                taiko_prev = (
                    down,
                    (mouse & 1 != 0 || new & 5 != 0) as i32
                        | ((mouse & 2 != 0 || new & 10 != 0) as i32) << 1,
                );
                held | new << PRESS_SHIFT
            } else {
                k
            }
        };
        // input is recorded from the song's start (the cursor is drawn from it), judging only from `t_start`
        // an input frame whenever the mouse / keys changed, plus a heartbeat so the cursor lerp never runs far ahead of a stale frame.
        // Not before the start: song time stands still there, so the frames would pile up at one time and pop out as one trail when the clock moves.
        // Instead the first frame carries the pre-start trail over (wall-time `hist`, back-dated from now in song time; keys dropped, so no presses)
        if started && last_in.3 == i32::MIN && auto.is_none() {
            for i in &hist {
                let (hx, hy) = Scene::screen_to_field(i.x, i.y, w, h);
                let hy = if catch { hy - 16.0 } else { hy };
                let it = t + osm_beatmap::score::to_rate((i.t as f64 - now).min(0.0), mods) as i32;
                session.push(Input {
                    t: it,
                    x: hx,
                    y: hy,
                    keys: 0,
                });
                last_in = (hx, hy, 0, it);
            }
        }
        // still recorded after a fail or the end (judging stopped there) so the key overlay follows the keys like stable's, which polls the live input
        // a tag match: the turns switch the input between the player and the Autoplay stream
        let streamed = started
            && tag_play.as_mut().is_some_and(|tp| {
                tp.update(
                    &mut session,
                    board.as_mut(),
                    t,
                    now,
                    break_mode,
                    break_mode || passed || fail.is_some() || paused_at.is_some(),
                    passed,
                    Input {
                        t: t.max(last_in.3),
                        x,
                        y,
                        keys,
                    },
                    &mut last_in,
                )
            });
        if started
            && auto.is_none()
            && !streamed
            && ((x, y, keys) != (last_in.0, last_in.1, last_in.2) || t - last_in.3 >= 8)
        {
            session.push(Input {
                t: t.max(last_in.3),
                x,
                y,
                keys,
            });
            last_in = (x, y, keys, t.max(last_in.3));
        }
        if started && paused_at.is_none() {
            while let Some(&(at, name, fallback)) = countdown_sounds.first().filter(|c| c.0 <= t) {
                countdown_sounds.remove(0);
                let name = if countdown_fallback {
                    fallback.unwrap_or(name)
                } else {
                    name
                };
                // stable's song-time sample queue (countdown, section pass / fail, storyboard samples) pauses with the game: the music engine's stream
                if let Some(s) = bank
                    .map_file(name)
                    .or_else(|| ctx.bank.named(name))
                    .filter(|_| t - at < 400)
                {
                    engine.events(vec![osm_audio::Hit {
                        rate: 1.0,
                        t: 0.0,
                        s,
                        vol: 1.0,
                        pan: 0.0,
                    }])
                }
            }
        }
        if let Some((from, last)) = target_count
            .as_mut()
            .filter(|_| started && paused_at.is_none())
        {
            let beat = osm_render::countdown::sync_beat(&bm.timing_points, t);
            if beat != *last && t > *from {
                if let Some(s) = bank.named("count") {
                    engine.hits(vec![osm_audio::Hit {
                        rate: 1.0,
                        t: 0.0,
                        s,
                        vol: 1.0,
                        pan: 0.0,
                    }])
                }
            }
            *last = beat;
        }
        if let Some(nc) = nightcore.as_mut().filter(|_| started) {
            engine.hits(
                nc.update(&bm, t)
                    .iter()
                    .filter_map(|n| bank.named(n))
                    .map(|s| osm_audio::Hit {
                        rate: 1.0,
                        t: 0.0,
                        s,
                        vol: 1.0,
                        pan: 0.0,
                    })
                    .collect(),
            );
        }
        // (stable keeps the 60 Hz grid through a stall while sliding, spinning or watching, and restarts it at every tick while unfocused)
        let keep_grid = replaying
            || generated
            || fail.is_none() && {
                let (sliding, spinning) = objects.active(t);
                sliding || spinning
            };
        let sixty = sixty_clock.update(now, keep_grid, win.minimized() || !win.focused());
        if sixty {
            gclock.sixty_tick(now)
        }
        // (catch: the catcher moves from the song's start, not only once the first object approaches, like stable's ruleset input)
        // (taiko: presses sound the drum from the song's start too, like stable's game-press handler)
        if !done && (t >= session.t_start || ((catch || taiko) && started)) {
            session.sixty_now = Some(sixty);
            // (catch moves the catcher by the update's real time; stable's catcher doesn't move while paused)
            session.elapsed_now = Some(now - catch_last.unwrap_or(now));
            catch_last = Some(now);
            if !(catch && paused_at.is_some()) {
                session.advance_to(t + 1)
            }
            // add-ons see each new judgement, and may fail the play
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
                osm_render::extras::addons::play_update(addon_info(
                    t as f64,
                    ev.last(),
                    addon_max_combo,
                    paused_at.is_some(),
                    session.failed().is_some(),
                ));
                if osm_render::extras::addons::take_fail()
                    && addon_hooks
                    && session.failed().is_none()
                {
                    session.force_fail(t)
                }
            }
            if let Some(play) = session.mania_play() {
                // mania plays a note's sound when its key is pressed (or the column's next note's on an empty press)
                let rate = osm_audio::samples_rate(&bm, mods);
                let cols = play.columns.max(1) as f32;
                let hits: Vec<osm_audio::Hit> = play.sounds[mania_sounds.min(play.sounds.len())..]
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
                engine.hits(hits);
            } else if catch {
                // catch: a catch plays its object's sound (and a banana ending a combo its own); misses are silent
                if session.catch_count() > catch_sounds {
                    let (objs, rate) =
                        (session.catch_objects(), osm_audio::samples_rate(&bm, mods));
                    let hits: Vec<osm_audio::Hit> = session.catches()[catch_sounds..]
                        .iter()
                        .flat_map(|c| {
                            osm_audio::catch_hits(&bm, &bank, &objs[c.obj], c.caught, c.throw, rate)
                        })
                        .collect();
                    catch_sounds = session.catch_count();
                    engine.hits(hits);
                }
            } else if taiko {
                // taiko: every press plays its drum sounds (from its key's side), a big note's hit its finish / whistle, a cleared swell
                // `spinner-osu`
                let rate = osm_audio::samples_rate(&bm, mods);
                let mut hits: Vec<osm_audio::Hit> = session.taiko_drums()[taiko_drums..]
                    .iter()
                    .flat_map(|d| {
                        osm_audio::taiko_drum(&bm, &bank, d.t, d.keys, taiko_native, rate)
                    })
                    .collect();
                taiko_drums = session.taiko_drums().len();
                let (objs, ev) = (session.taiko_objects(), session.events());
                hits.extend(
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
                engine.hits(hits);
            } else {
                engine.hits(sched.poll(&bm, &bank, session.events()))
            }
            // (hit sounds share the music engine; a pause holds the music but lets sounds already playing finish, as stable's own channels do)
            // Easy spent a life: the music pauses, `readys`, and the bar refills 0.08 HP per game ms until 5 short of the HP, then `gos`
            if session.recoveries() > recovery.1 {
                recovery = (
                    Some((
                        session.snapshot(&bm, true).hp_display_at(t) as f32,
                        now,
                        now,
                    )),
                    session.recoveries(),
                );
                engine.pause(true);
                if let Some(s) = bank.map_file("readys").or_else(|| ctx.bank.named("readys")) {
                    sfx.hits(vec![osm_audio::Hit {
                        rate: 1.0,
                        t: 0.0,
                        s,
                        vol: 1.0,
                        pan: 0.0,
                    }])
                }
            }
            // a replay (or Auto) reached its last frame: stable's replay-to-end flag, kept for the session
            if auto
                .as_ref()
                .and_then(|a| a.last())
                .is_some_and(|l| l.t <= t)
            {
                ctx.replay_to_end.set(true)
            }
            // combo-burst sound (Player, skins without CustomComboBurstSounds): `comboburst-N` cycling from 0, else `comboburst`. With the list,
            // every combo-raising hit whose new combo the list's binary search finds plays `comboburst-<index>` instead (ruleset).
            if session.events().len() != burst.0 {
                let ev = session.events();
                for k in burst.0..ev.len() {
                    let (prev, combo) = (if k == 0 { 0 } else { ev[k - 1].combo }, ev[k].combo);
                    if combo <= prev || combo == custom_burst.1 {
                        continue;
                    }
                    custom_burst.1 = combo;
                    if let Some(i) = net_binary_search(&custom_burst.0, combo) {
                        if let Some(s) = bank
                            .map_file(&format!("comboburst-{i}"))
                            .or_else(|| ctx.bank.named(&format!("comboburst-{i}")))
                        {
                            sfx.hits(vec![osm_audio::Hit {
                                rate: 1.0,
                                t: 0.0,
                                s,
                                vol: 1.0,
                                pan: 0.0,
                            }])
                        }
                    }
                }
                // combo break: a result that breaks a combo above 20 plays `combobreak` (volume 100), not with Relax / Autopilot.
                // (each break plays its own; stable's red flash with it is the tournament client's player-name text only, = -spectateclient)
                let ev = session.events();
                let breaks = ev[burst.0.saturating_sub(1)..]
                    .windows(2)
                    .filter(|w| w[0].combo > 20 && w[1].combo == 0)
                    .count();
                if let Some(s) = bank
                    .map_file("combobreak")
                    .or_else(|| ctx.bank.named("combobreak"))
                    .filter(|_| mods & (128 | 8192) == 0)
                {
                    sfx.hits(
                        (0..breaks)
                            .map(|_| osm_audio::Hit {
                                rate: 1.0,
                                t: 0.0,
                                s: s.clone(),
                                vol: 1.0,
                                pan: 0.0,
                            })
                            .collect(),
                    )
                }
                burst.0 = ev.len();
                let rate = osm_beatmap::score::to_rate(1.0, mods);
                let n = if mods & osm_render::modselect::CINEMA != 0 {
                    0
                } else if mania {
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
                    if !custom_burst.0.is_empty() {
                        continue;
                    }
                    let s = bank
                        .map_file(&format!("comboburst-{}", burst.2))
                        .or_else(|| ctx.bank.named(&format!("comboburst-{}", burst.2)))
                        .inspect(|_| burst.2 += 1)
                        .or_else(|| {
                            if burst.2 > 0 {
                                burst.2 = 1;
                                bank.map_file("comboburst-0")
                                    .or_else(|| ctx.bank.named("comboburst-0"))
                            } else {
                                bank.map_file("comboburst")
                                    .or_else(|| ctx.bank.named("comboburst"))
                            }
                        });
                    if let Some(s) = s {
                        sfx.hits(vec![osm_audio::Hit {
                            rate: 1.0,
                            t: 0.0,
                            s,
                            vol: 1.0,
                            pan: 0.0,
                        }])
                    }
                }
                burst.1 = n;
            }
            // section pass / fail: judged as a break starts (past the first object, not failed), the sample at
            // `section_time` + 20 (pass) / + 130 (fail); the visual is `Scene::sections`
            while let Some(&(s, e)) = bm.breaks.get(section.0).filter(|b| {
                t >= b.0 && bm.metadata.get("Title").map(String::as_str) != Some("osu! tutorial")
            }) {
                section.0 += 1;
                if s <= first || session.failed().is_some() {
                    continue;
                }
                let pass =
                    session.snapshot(&bm, true).hp_at(s) >= if mania { 160.0 } else { 100.0 };
                passing = pass;
                // the pass / fail blink and sound only where the ruleset has warning arrows (not mania)
                if let Some(at) = osm_render::skinned::section_time(s, e).filter(|_| !mania) {
                    section.1 = Some((at + osm_render::skinned::section_sound(pass), pass))
                }
            }
            // storyboard samples: each plays once, when the song time is at or up to 400 ms past it while the song advances (stable's
            // sample events); Fail-layer ones only while failing, Pass-layer ones while passing
            if t > sb_last {
                let due: Vec<usize> = (0..sb.samples.len())
                    .filter(|&i| {
                        let x = &sb.samples[i];
                        !sb_played[i]
                            && x.time <= t
                            && x.time > t - 400
                            && match x.layer {
                                osm_beatmap::storyboard::Layer::Fail => !passing,
                                osm_beatmap::storyboard::Layer::Pass => passing,
                                _ => true,
                            }
                    })
                    .collect();
                for &i in &due {
                    sb_played[i] = true
                }
                engine.events(
                    due.iter()
                        .filter_map(|&i| {
                            let x = &sb.samples[i];
                            Some(osm_audio::Hit {
                                rate: osm_audio::samples_rate(&bm, mods),
                                t: 0.0,
                                s: sb_samples.get(&x.path)?.clone()?,
                                vol: x.volume as f32 / 100.0,
                                pan: 0.0,
                            })
                        })
                        .collect(),
                );
            }
            sb_last = t;
            if let Some((at, pass)) = section.1.filter(|d| t >= d.0) {
                section.1 = None;
                if let Some(s) = bank
                    .map_file(if pass { "sectionpass" } else { "sectionfail" })
                    .or_else(|| {
                        ctx.bank
                            .named(if pass { "sectionpass" } else { "sectionfail" })
                    })
                    .filter(|_| t < at + 500)
                {
                    engine.events(vec![osm_audio::Hit {
                        rate: 1.0,
                        t: 0.0,
                        s,
                        vol: 1.0,
                        pan: 0.0,
                    }])
                }
            }
            if last_loops.elapsed() >= Duration::from_millis(8) {
                if let Some(play) = session.mania_play() {
                    // a held converted long note's slider loop: one at a time, until any long note is let go / judged
                    let slide = play
                        .slides
                        .last()
                        .filter(|&&(_, from)| !play.slide_stops.iter().any(|&s| s >= from));
                    engine.loops(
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
                        .map(|(oi, from)| (oi, from, session.ball(oi, t).map_or(256.0, |p| p.0)))
                        .collect();
                    engine.loops(osm_audio::live_loops(
                        &bm,
                        &bank,
                        &follow,
                        session.last_spin(),
                        t,
                    ));
                }
                last_loops = Instant::now();
            }
            // Slider / spinner loops stop, `failsound` (on the sfx stream so the menu's music stop does not cut it)
            // Perfect: a fail restarts the map (the retry click and a normal screen change) instead of the fail animation
            if session.failed().is_some() && mods & osm_render::modselect::PF != 0 && !retry {
                play_ui(&["pause-retry-click"]);
                retry = true;
                engine.loops(vec![]);
                ctx.fade_out(true);
            } else if session.failed().is_some()
                && fail.is_none()
                && mods & osm_render::modselect::PF == 0
            {
                // team VS: the own team failed, the play ends to the results as it fails (`OnFail`)
                if let (Some(v), false) = (versus.as_ref().filter(|v| v.team_out), to_rank) {
                    let mut fx = vec![];
                    v.failed_out(&mut fx);
                    ctx.multi_apply(fx, h as f32);
                    to_rank = true;
                    ctx.fade_out(true);
                }
                let hz = music.as_ref().map_or(44100.0, |m| m.native_hz() as f64);
                let (tempo, freq) = music_speed();
                fail = Some(Fail {
                    freq: hz,
                    initial: hz,
                    tempo,
                    rate: tempo * freq,
                    ticks: 0,
                    last: now,
                    song: music_time(&engine).max(floor),
                    t0: now,
                });
                if let (Some(tp), Some(v)) = (tag_play.as_mut(), versus.as_mut()) {
                    let mut fx = vec![];
                    tp.failed(v, now, &mut fx);
                    ctx.multi_apply(fx, h as f32)
                }
                if !mania && !catch && !(replaying || generated) {
                    rec.fail(t, if taiko { taiko_frame_pos(keys) } else { (x, y) })
                }
                engine.loops(vec![]);
                // stable stops its sample events (storyboard samples, countdown) on a fail
                engine.stop_events();
                if let Some(s) = bank.map_named("failsound") {
                    sfx.hits(vec![osm_audio::Hit {
                        rate: 1.0,
                        t: 0.0,
                        s,
                        vol: 1.0,
                        pan: 0.0,
                    }])
                }
            }
            // (a last end near the int limit wraps, as in stable: passed at once, but the objects still play until the results)
            let wrapped = session.t_end < session.t_start;
            if fail.is_some() || t > session.t_end && (!wrapped || t >= sb.end - 500) {
                done = true
            }
        }
        if started && paused_at.is_none() && !(replaying || generated) {
            // (a catch frame is at the catcher's x; its y is stable's 9999)
            let pos = match (&mania_stage, session.catcher()) {
                (Some(st), _) => (
                    scores::mania_key_value(keys, st.columns, st.special_right()) as f32,
                    f64::from_bits(relative_speed.load(Relaxed)) as f32,
                ),
                (None, Some(c)) => (c.x, 9999.0),
                (None, None) if taiko => taiko_frame_pos(keys),
                (None, None) => (x, y),
            };
            // a catch frame also counts as important when the move / dash keys change (the ruleset's important frames)
            let catch_keys =
                keys & (osm_beatmap::judge::CATCH_LEFT | osm_beatmap::judge::CATCH_RIGHT | 5);
            if taiko {
                rec.instant(
                    t,
                    pos,
                    keys & 31,
                    keys >> osm_beatmap::taiko::judge::PRESS_SHIFT & 15,
                )
            }
            // (the Lazer mod's Relax: its own presses are what the replay keeps, as lazer records them)
            let rec_keys = session
                .lazer_relax_keys()
                .map_or(keys & 31, |k| k | (keys & 16));
            let rec_important = rec.update(
                sixty,
                t,
                pos,
                if mania { 0 } else { rec_keys },
                session.events().last(),
                fail.is_some(),
                session.v2_portions(),
            );
            let moved = catch && std::mem::replace(&mut catch_important, catch_keys) != catch_keys;
            if moved && !rec_important && !sixty {
                rec.force(t, pos, keys & 31)
            }
            let important = rec_important || moved;
            // stable's play flags (osu!): a game click on a hittable object, the touch-device and aim-assist patterns
            if !mania && !catch && !taiko {
                let hovered = session.circle_at(t, (x, y));
                let click = keys & 15 & !flag_keys != 0;
                flag_keys = keys;
                if click && hovered.is_some() {
                    flags.circle_clicked(now)
                }
                let spinning = bm.hit_objects.iter().any(|o| matches!(o.kind, osm_beatmap::Kind::Spinner { end_time } if o.time <= t && t <= end_time));
                flags.update(now, (x, y), hovered, important, break_mode, spinning);
            }
        }
        // once the play is over (failed or finished) the session takes no input, but the cursor still follows the mouse; same before the
        // start (Visual Settings open), where song time stands still and the playfield's trail would never fade
        // (mania's game cursor is always the live mouse: its input frames hold keys, not positions)
        if ((done || !started) || mania || catch || taiko) && paused_at.is_none() {
            track_cursor(
                &mut hist,
                Input {
                    t: now as i32,
                    x: mx,
                    y: my,
                    keys: if taken.mouse { 0 } else { win.mouse_buttons() }
                        | (win.is_xna_down(left) as i32 * 5)
                        | (win.is_xna_down(right) as i32 * 10),
                },
            );
        }
        // mania hides the game cursor while playing (`RulesetMania.AllowMouseHide`; replays too), elsewhere after 1 s without moving; fade out 300 ms,
        // in 100 ms, each from the current alpha
        if mania || catch || taiko {
            // (catch and taiko: replays too, their rulesets' `AllowMouseHide`)
            let hide = (active_play
                || ctx.ripple_play.get().0
                || ((catch || taiko) && (replaying || generated) && started))
                && paused_at.is_none();
            if hide != mania_cursor.0 {
                let a = mania_cursor.2
                    + (if mania_cursor.0 { 0.0 } else { 1.0 } - mania_cursor.2)
                        * ((now - mania_cursor.1) / if mania_cursor.0 { 300.0 } else { 100.0 })
                            .clamp(0.0, 1.0) as f32;
                mania_cursor = (hide, now, a);
            }
        }
        if let Some(f) = fail.as_mut().filter(|_| paused_at.is_none()) {
            let menu = f.advance(now, |r| engine.music_rate(r));
            if let (true, Some(tp)) = (menu, tag_play.as_mut()) {
                // a tag match's fail (`OnFail`): to match setup, or in a team mode the team results
                if !ctx.fading_out() {
                    if tp.team_mode {
                        tp.tag_results = false;
                        to_rank = true;
                        ctx.multi_apply(vec![osm_render::multi::Effect::ClearMassive], h as f32)
                    } else {
                        ctx.multi_goto.set(Some(super::multi::MultiGoto::Setup))
                    }
                    ctx.fade_out(true);
                }
            } else if menu {
                // the fail menu: music paused, `pause-loop`
                paused_at = Some(f.song_at(now));
                engine.stop();
                pause_loop = Some((0.0, now));
                pause.fail(
                    now,
                    &ctx.opts.borrow().l("Player_PressToViewReplay"),
                    ctx.builtin,
                );
                prev_buttons = win.mouse_buttons();
            }
        }
        // cursor sparkles: Relax / Autopilot hits since the last frame burst in their combo colour
        {
            let relax = mods & (osm_render::modselect::RX | osm_render::modselect::AP) != 0;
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
                        objects.colour(e.obj, skin_on.load(Relaxed), &play_sprites),
                        e.part == osm_beatmap::judge::Part::Circle,
                    )
                })
                .collect();
            sparkle_seen = events.len();
            let k = if mania || catch || taiko {
                win.mouse_buttons()
            } else {
                replay_keys.unwrap_or(keys)
            };
            let (sliding, spinning) = if fail.is_some() {
                (false, false)
            } else {
                objects.active(t)
            };
            sparkles.update(&osm_render::sparkles::Frame {
                now,
                cursor,
                cursor_alpha: 1.0,
                ratio: h as f32 / 480.0,
                can_burst: started
                    && loaded_at.is_some()
                    && paused_at.is_none()
                    && !pause.active()
                    && fail.is_none()
                    && !ctx.ripple_play.get().0
                    && !cinema,
                watching: replaying || generated,
                relax,
                kiai: osm_render::menu::kiai(&bm, t as f64),
                in_break: break_mode,
                buttons: (k & 1 != 0, k & 2 != 0),
                sliding,
                spinning,
                hits: &hits,
                my_pc_sucks: ctx.opts.borrow().cfg.bool("MyPcSucks", false),
            });
        }
        // a new frame as soon as the render thread took the last one (uncapped like stable's "Unlimited" limiter; a snapshot + draw list is ~0.2 ms).
        // Also after the end: the screen fade only advances in `present`, so stopping here froze the fade-out to the ranking screen.
        // Player layer fades, real time from the load (Player skips its update until then): the scorebar toward the interface toggle,
        // the playfield toward `playfield_target`; once passed the HUD (score, combo, HP bar) takes the playfield's alpha (× the toggle), so it
        // fades out with it. Held after a fail (the fail animation drives the playfield, `fail_fx`) and while paused.
        if loaded_at.is_some() && fail.is_none() {
            let dt = now - layers_t;
            let field = osm_render::skinned::step_layer(
                layers.0,
                osm_render::skinned::playfield_target(t, first, passed),
                dt,
            );
            let iface = ctx.opts.borrow().cfg.bool(iface_key, iface_default);
            interface_on.store(iface, Relaxed);
            let iface = if iface { 1.0 } else { 0.0 };
            layers = (
                field,
                if passed {
                    field * iface
                } else {
                    osm_render::skinned::step_layer(layers.1, iface, dt)
                },
                1.0 - ((now - passed_at) / 100.0).clamp(0.0, 1.0) as f32,
            );
        }
        layers_t = now;
        {
            let mut sl = slot.lock().unwrap();
            if started {
                gclock.step(t, now, osm_beatmap::score::rate(mods) * ff_rate.get())
            }
            if let Some((d, last, pulse)) = recovery.0 {
                let d = (d as f64 + 0.08 * (now - last)).min(200.0) as f32;
                // a new knob pulse once the last one has finished
                recovery.0 = Some((d, now, if now - pulse >= 150.0 { now } else { pulse }));
                if d as f64 > session.hp() - 5.0 {
                    recovery.0 = None;
                    if let Some(s) = bank.map_file("gos").or_else(|| ctx.bank.named("gos")) {
                        sfx.hits(vec![osm_audio::Hit {
                            rate: 1.0,
                            t: 0.0,
                            s,
                            vol: 1.0,
                            pan: 0.0,
                        }])
                    }
                    engine.pause(false);
                }
            }
            // the Player's bloom update runs once it has loaded and not while the screen fades out; a screen fade's pass set earlier in
            // the same update is then the Player's to keep or cancel
            let (fv, fst, _) = ctx.fade.get();
            ctx.player_bloom
                .set(bloom && loaded_at.is_some() && !matches!(fst, Fade::Out | Fade::Done));
            let fade = (ctx.player_bloom.get() && (fst != Fade::Idle || fv > 0.0))
                .then(|| ((fv.clamp(0.0, 100.0) / 100.0) as f32, fst == Fade::Idle));
            if sl.is_none() && ctx.frame_due(win, now) {
                let mut j = session.snapshot_after(&bm, true, frames_sent);
                frames_sent = session.input_count();
                if let Some((d, ..)) = recovery.0 {
                    j.hold_display(t, d)
                }
                *sl = Some((
                    j,
                    t,
                    fail_ticks,
                    bloom,
                    layers,
                    (gclock.clone(), now),
                    flashlight,
                    knob(&recovery.0, now),
                    fade,
                ));
                renderer.kick();
                posted_at = Some(now);
            }
        }
        // a snapshot just went out: wait for its draw list (up to a poll interval, which this wait replaces) and present it now, not
        // on the next poll
        renderer.flush();
        let wait_for = posted_at.take();
        let waited = wait_for.and_then(|at| {
            rx.recv_timeout(Duration::from_millis(1))
                .ok()
                .map(|cv| (cv, at))
        });
        let drawn_for = waited.as_ref().map(|w| w.1);
        if let Some(mut cv) =
            waited
                .map(|w| w.0)
                .into_iter()
                .chain(rx.try_iter())
                .reduce(|mut a, mut b| {
                    b.upload.append(&mut a.upload);
                    b
                })
        {
            // the retry counter (the interface layer), under the cursor
            if let Some(t) = retry_text.as_mut() {
                let mut layer = osm_render::draw::Canvas::new(cv.w, cv.h, 0);
                t.draw(&mut layer, now);
                let at = cv.cursor.unwrap_or(cv.cmds.len()).min(cv.cmds.len());
                if let Some(c) = cv.cursor.as_mut() {
                    *c += layer.cmds.len()
                }
                cv.cmds.splice(at..at, layer.cmds);
            }
            // the leaderboard, between the ruleset and the HUD
            // where the replay overlay goes: after the scoreboard, under the HUD
            let mut overlay_at = cv.hud.filter(|&i| i <= cv.cmds.len());
            if let (Some(b), Some(at)) = (board.as_ref(), overlay_at) {
                let mut layer = osm_render::draw::Canvas::new(cv.w, cv.h, 0);
                b.draw_laid_out(
                    &mut layer,
                    &play_sprites,
                    now,
                    ["osu", "taiko", "fruits", "mania"][mode_n.clamp(0, 3) as usize],
                    if versus_on {
                        if taiko {
                            265.0
                        } else {
                            150.0
                        }
                    } else if mania {
                        135.0
                    } else if catch {
                        100.0
                    } else if taiko {
                        264.0
                    } else {
                        205.0
                    },
                );
                if let Some(c) = cv.cursor.as_mut().filter(|c| **c >= at) {
                    *c += layer.cmds.len()
                }
                overlay_at = Some(at + layer.cmds.len());
                cv.cmds.splice(at..at, layer.cmds);
            }
            // after the fail / the end the playfield stops taking input, but stable's cursor still follows the mouse: swap in the live one (keeping the bloom pass).
            // Not when watching / Auto: replay mode drives the cursor from the frames the whole time (Auto's start at (256, 500) from −100000)
            if let (Some(c), true) = (cv.cursor, (done || !started) && auto.is_none()) {
                let tail = cv.cmds.split_off(c);
                osm_render::skinned::draw_cursor_inputs(
                    &mut cv,
                    &play_sprites,
                    &hist,
                    now as i32,
                    h as f32 / 480.0,
                    |x, y| (x, y),
                );
                cv.cmds.extend(
                    tail.into_iter()
                        .filter(|c| matches!(c, osm_render::draw::Cmd::Bloom { .. })),
                );
            }
            if mania || catch || taiko {
                let (hidden, since, from) = mania_cursor;
                let a = from
                    + (if hidden { 0.0 } else { 1.0 } - from)
                        * ((now - since) / if hidden { 300.0 } else { 100.0 }).clamp(0.0, 1.0)
                            as f32;
                // the bloom pass stays last
                let bloom: Vec<_> = cv
                    .cmds
                    .iter()
                    .position(|c| matches!(c, osm_render::draw::Cmd::Bloom { .. }))
                    .map(|i| cv.cmds.split_off(i))
                    .unwrap_or_default();
                // the trail spawns only while it shows: not from the movement while it was hidden (from the show, when it came back from 0)
                // and stops once it has faded out (pieces already laid keep fading)
                let trail = if hidden {
                    f64::NEG_INFINITY..since + 300.0 * (from as f64 - 0.001).max(0.0)
                } else if from <= 0.001 {
                    since..f64::INFINITY
                } else {
                    f64::NEG_INFINITY..f64::INFINITY
                };
                osm_render::skinned::draw_cursor_fading(
                    &mut cv,
                    &play_sprites,
                    &hist,
                    now as i32,
                    h as f32 / 480.0,
                    |x, y| (x, y),
                    a,
                    trail,
                );
                cv.cmds.extend(bloom);
            }
            // the Player's own layers (sparkles, skip, warning, loading spinner, Visual Settings) go under the cursor: stable draws the
            // cursor after the whole Player
            let cursor = cv.cursor.map(|c| cv.cmds.split_off(c.min(cv.cmds.len())));
            sparkles.draw(&mut cv, &play_sprites, now, 1.0);
            // osmium: above the HUD and key overlay, so they don't cover the buttons (stable: under them)
            let overlay_at = overlay_at.filter(|_| !osm_render::extras::enabled());
            if loaded_at.is_some() {
                replay_overlay.draw(&mut cv, now, t, layers.1, cinema, overlay_at)
            }
            if let Some(s) = skip.as_ref().filter(|_| !cinema) {
                s.draw(&mut cv, now)
            } // Cinema: its layer is at alpha 0
            if let Some(e) = &epilepsy {
                e.draw(&mut cv, now, loaded_at.is_some())
            }
            if loaded_at.is_none() {
                load_spinner.draw(&mut cv, now)
            }
            if let Some(v) = visual.as_mut() {
                v.draw(&mut cv, now)
            }
            if let Some(c) = cursor {
                cv.cursor = Some(cv.cmds.len());
                cv.cmds.extend(c)
            }
            // song select's outro goes between the background and the playfield (stable draws the old screen before the new one)
            if let Some((o, o_t0)) = outro.as_mut() {
                let now = o_t0.elapsed().as_secs_f64() * 1000.0;
                if o.outro_done(now) {
                    outro = None
                } else {
                    let under = o.draw(now, (cv.w, cv.h), &ctx.sprites()).cmds;
                    if let Some(c) = cv.cursor.as_mut() {
                        *c += under.len()
                    }
                    let at = cv.under;
                    cv.cmds.splice(at..at, under);
                }
            }
            let submit = ctx.t0.elapsed().as_secs_f64() * 1000.0;
            ctx.present(win, cv);
            frames += 1;
            // latency: snapshot posted → submitted, and the GL submit + swap
            if let Some(at) = drawn_for {
                let done = ctx.t0.elapsed().as_secs_f64() * 1000.0;
                lat = (lat.0 + submit - at, lat.1 + done - submit, lat.2 + 1)
            }
        }
        if verbose && stat.elapsed() >= Duration::from_secs(2) {
            let n = lat.2.max(1) as f64;
            eprintln!("song {:>7} ms | {:.1} fps | {:.0} input polls/s | judged to {} | events {} | snapshot→submit {:.2} ms, submit+swap {:.2} ms", t, frames as f32 / stat.elapsed().as_secs_f32(), iters as f32 / stat.elapsed().as_secs_f32(), session.now(), session.events().len(), lat.0 / n, lat.1 / n);
            (frames, iters, stat, lat) = (0, 0, Instant::now(), (0.0, 0.0, 0));
        }
        // (the wait for the frame already slept this iteration)
        if wait_for.is_none() {
            ctx.poll_sleep(win)
        }
    }
    ctx.paused.set(false);
    ctx.player_bloom.set(false);
    // the play is over: the screen's brightness eases back for the ranking (not gameplay)
    osm_render::extras::brightness::set_lift(1.0);
    // the play screen ends (stable's Player disposal): a play counts, and a retry adds to the retries in a row, any other exit ends them
    // (Auto and watched replays are replay mode: neither)
    if !(replaying || generated) {
        ctx.play_count.set(ctx.play_count.get() + 1);
        ctx.retry_count
            .set(if retry { ctx.retry_count.get() + 1 } else { 0 });
    }
    quit.store(true, Relaxed);
    if let Renderer::Thread(r) = renderer {
        let _ = r.join();
    }
    let j = session.snapshot(&bm, false);
    osm_render::extras::addons::play_end(
        (passed || to_rank) && fail.is_none() && session.failed().is_none(),
    );
    if let Some(e) = j.events.last() {
        println!(
            "{} score {} | combo {} | accuracy {:.2}% | 300:{} 100:{} 50:{} miss:{}",
            if fail.is_some() { "FAILED" } else { "finished" },
            e.score,
            e.combo,
            j.accuracy_at(i32::MAX),
            e.n300,
            e.n100,
            e.n50,
            e.miss
        );
    }
    // stable submits the play as the Player closes (`HandleScoreSubmission`): a pass, a fail or a quit / retry
    ctx.submitting.set(false);
    // the play as a replay file, for the Export button when it's watched next
    let mut own_osr = None;
    if !(replaying || generated) && test.is_none() {
        // stable's Pass: set on completion, so leaving after it (Esc, quick retry) still submits a pass
        let passed = (passed || to_rank)
            && fail.is_none()
            && session.failed().is_none()
            && versus.as_ref().is_none_or(|v| !v.failed);
        let failed_at = session.failed();
        let mut s = osm_render::ranking::Score::from_judged(
            &j,
            if mania {
                0
            } else {
                osm_render::ranking::max_combo(&bm, &j)
            },
            mods,
        );
        if mania {
            s.mods = osm_beatmap::mania::canonical_key_mods(&bm, mods)
        }
        s.player = ctx
            .opts
            .borrow()
            .cfg
            .str("Username")
            .unwrap_or("")
            .to_string();
        let md5 = std::fs::read(map_path)
            .map(|b| osm_render::bancho::md5_hex(&b))
            .unwrap_or_default();
        // the visual settings line: the map's own dim (stable's `DimLevel`), its flags (this session's visual-settings choices, else
        // osu!.db's), whether the background image loaded, whether there is an .osb
        let dim = ctx.dim_level.borrow().get(&folder).copied();
        let vflags = ctx
            .sets
            .borrow()
            .iter()
            .flatten()
            .find(|d| d.path == map_path)
            .map_or([false; 3], |d| {
                [d.db_visual[0], d.db_visual[1], d.db_visual[2]]
            });
        let bg_shown = bm
            .background
            .as_ref()
            .is_none_or(|f| osm_render::storyboard::find_ci(&folder, f).is_some());
        let visual = osm_render::submit::visual_line(dim, vflags, bg_shown, !osb_md5.is_empty());
        let wall = (ctx.t0.elapsed().as_secs_f64() * 1000.0 - now0) as i32;
        // more than 10 touch taps: the score gets TouchDevice (shown and kept by its ranking too)
        ctx.touch_device.set(flags.touch_device());
        if flags.touch_device() {
            s.mods |= osm_render::modselect::TD
        }
        let play = local_play(&s, &md5, &j, !passed, &rec, skip_boundary);
        own_osr = Some(play.osr());
        // stable's conditions that change during the play: past 8 s after the skip point and over 10,000 score, or passed, and some input
        let counts =
            (passed || (exit_song - skip_boundary > 8000 && s.score > 10000)) && flags.input_seen;
        if counts {
            // the aim-assist pattern sends −1 as the fail time
            let ft = if flags.aim_assist {
                -1
            } else if passed {
                0
            } else {
                failed_at.unwrap_or(exit_song)
            };
            let sub = play.submission(
                passed,
                !passed && failed_at.is_none(),
                ft,
                wall,
                visual,
                osb_md5.clone(),
            );
            ctx.submitting
                .set(submit_play(ctx, map_path, mania, convert_keys, sub));
        }
    }
    // the Visual Settings drawer closes with the Player: changed settings give the map its slider's dim
    if vis_dirty {
        if let Some(v) = &visual {
            ctx.dim_level
                .borrow_mut()
                .insert(folder.clone(), v.s.dim as i32);
        }
    }
    if watch_failed && win.is_open() {
        *ctx.watch_osr.borrow_mut() = own_osr;
        ctx.replay_to_end.set(true);
        let inputs = j.inputs.clone();
        drop(engine);
        return game(win, ctx, map_path, Some(inputs));
    }
    // stable keeps a Nightcore play's speed on the track, which sends song select back to the preview point
    let nightcore = mods & osm_render::modselect::NC != 0;
    if !nightcore {
        ctx.play_exit.set(Some((engine.song_time(), !to_rank)))
    }
    // a test play goes back to the editor (also from its end)
    if test.is_some() {
        drop_auto(ctx);
        return false;
    }
    if to_rank && win.is_open() {
        // the music plays on under the ranking screen
        use osm_render::ranking::Action;
        // Auto plays as a replay in stable (replay mode on, score by "osu!"), so its result shows as a watched replay's
        let auto = auto_render.then(|| auto_osr(map_path, mode_n, mods));
        // a match: its board and every player's score from their last frame go to the versus results
        let vs = versus_on.then(|| board.take()).flatten().map(|b| {
            let mm = ctx
                .multi
                .borrow()
                .current
                .as_ref()
                .map_or((0, false, false), |m| {
                    (
                        m.mods as i32,
                        m.team_mode(),
                        m.team_type == osm_render::multi::team_type::TAG_TEAM_VS,
                    )
                });
            let date = osm_render::ranking::match_date(
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_secs() as i64),
            );
            let mods_of = |slot: u8| {
                ctx.multi
                    .borrow()
                    .current
                    .as_ref()
                    .map_or(0, |m| m.slot_mods[slot as usize & 15] as i32)
            };
            // (the tag results show the own score as played here, passed: `InitializeLocalScore`)
            let tag_results = tag_play.as_ref().is_some_and(|tp| tp.tag_results);
            let own = rec.ghosts.last().cloned().filter(|_| tag_results);
            let mut scores: std::collections::HashMap<u8, (osm_render::ranking::Score, bool)> = b
                .vs_standings()
                .into_iter()
                .map(|(slot, _, _, _, f)| {
                    (
                        slot,
                        if slot == versus_me && own.is_some() {
                            own.clone()
                        } else {
                            f
                        },
                    )
                })
                .filter_map(|(slot, f)| {
                    let f = f?;
                    let n = |v: u16| v as i32;
                    let sc = osm_render::ranking::Score {
                        n300: n(f.n300),
                        n100: n(f.n100),
                        n50: n(f.n50),
                        geki: n(f.geki),
                        katu: n(f.katu),
                        miss: n(f.miss),
                        max_combo: n(f.max_combo),
                        score: f.score,
                        mods: mods_of(slot),
                        perfect: f.perfect,
                        taiko: mode_n == 1,
                        catch: mode_n == 2,
                        mania: mode_n == 3,
                        hp: versus_hp.remove(&slot).unwrap_or_default(),
                        ..Default::default()
                    };
                    let pass = if slot == versus_me {
                        !versus_failed_once
                    } else {
                        f.pass
                    };
                    Some((slot, (sc, pass)))
                })
                .collect();
            if tag_results {
                if let Some(o) = scores.get_mut(&versus_me) {
                    o.1 = true
                }
            }
            osm_render::ranking::VsResults {
                board: b,
                scores,
                match_mods: mm.0,
                played_at: date,
                team_mode: mm.1,
                tag_team: mm.2,
                tag: tag_results,
            }
        });
        match run_ranking(
            win,
            ctx,
            &bm,
            map_path,
            &j,
            replaying || generated,
            (replaying || generated).then_some(replay_player.as_str()),
            watched.as_ref(),
            auto.as_deref().or(watched_osr.as_deref()),
            &engine,
            &rec,
            skip_boundary,
            vs,
        ) {
            Action::Retry => return true,
            // (the play's own replay keeps the play's speeds)
            Action::Replay => {
                *ctx.watch_osr.borrow_mut() = own_osr;
                let inputs = j.inputs.clone();
                drop(engine);
                ctx.keep_rates.set(true);
                return game(win, ctx, map_path, Some(inputs));
            }
            _ => {
                if !nightcore {
                    ctx.play_exit.set(Some((engine.song_time(), false)))
                }
                drop_auto(ctx);
                return false;
            }
        }
    }
    ctx.retry_from_play.set(retry);
    if !retry {
        drop_auto(ctx)
    }
    retry && win.is_open()
}

/// osmium's Auto render: an .osr of the Auto play's map, mode, mods, speed, add-on mods and seed with no frames (`export` generates
/// Auto's inputs again from them).
fn auto_osr(map_path: &Path, mode: i32, mods: i32) -> Vec<u8> {
    osm_db::write_score(&osm_db::Score {
        mode: mode as u8,
        version: osm_assets::local::game_build(),
        beatmap_md5: std::fs::read(map_path)
            .map(|b| osm_render::bancho::md5_hex(&b))
            .unwrap_or_default(),
        player: "osu!".into(),
        mods: mods | osm_render::modselect::AUTO,
        timestamp_ticks: scores::now_ticks(),
        replay_data: osm_db::compress_replay(&[], PLAY_SEED.load(Relaxed)),
        speed: osm_beatmap::score::custom_rate(mods).then(|| osm_beatmap::score::rate(mods)),
        extra_mods: osm_render::extras::addons::played_mods()
            .iter()
            .map(|m| m.json())
            .collect(),
        ..Default::default()
    })
}

/// A play as a local score: the ranking's counts and grade (F when `failed`), the recorder's replay and score frames.
pub(crate) fn local_play(
    s: &osm_render::ranking::Score,
    map_md5: &str,
    j: &osm_beatmap::judge::Judged,
    failed: bool,
    rec: &scores::Recorder,
    skip_boundary: i32,
) -> scores::Play {
    scores::Play {
        mode: if j.mania.is_some() {
            3
        } else if j.catch.is_some() {
            2
        } else if j.taiko.is_some() {
            1
        } else {
            0
        },
        map_md5: map_md5.to_string(),
        player: s.player.clone(),
        n300: s.n300,
        n100: s.n100,
        n50: s.n50,
        geki: s.geki,
        katu: s.katu,
        miss: s.miss,
        score: s.score,
        max_combo: s.max_combo,
        perfect: s.perfect,
        mods: s.mods,
        grade: if failed { "F" } else { s.grade() },
        ticks: scores::now_ticks(),
        hp: s.hp.clone(),
        frames: rec.replay(skip_boundary),
        ghosts: rec.ghosts.clone(),
        seed: PLAY_SEED.load(Relaxed),
        online_id: 0,
        target: s.target,
        addon_mods: osm_render::extras::addons::played_mods()
            .iter()
            .map(|m| m.json())
            .collect(),
        lazer_score: s.lazer_score.clone(),
        speed: osm_beatmap::score::custom_rate(s.mods).then(|| osm_beatmap::score::rate(s.mods)),
    }
}

/// Stable's rule for mods that can't rank: Auto, Target Practice; in mania Hard Rock, Random and co-op, and converts (`convert_keys`: their
/// columns) outside 4 to 9 columns.
fn unrankable(mods: i32, mania: bool, convert_keys: Option<usize>) -> bool {
    use osm_render::modselect::{AUTO, COOP, HR, RANDOM, TARGET};
    mods & (AUTO | TARGET) != 0
        || (mania && mods & (HR | RANDOM | COOP) != 0)
        || convert_keys.is_some_and(|k| !(4..=9).contains(&k))
}

/// Sends a finished play to the server (stable's `Score.Submit`) when signed in, unless the map is known as not submitted (status 1),
/// or the mods can't rank (`unrankable`).
/// Returns whether it was submitted (stable's `Score.Submit` ran, even without a sign-in: its ranking then waits for results that never come).
pub(crate) fn submit_play(
    ctx: &Ctx,
    map_path: &Path,
    mania: bool,
    convert_keys: Option<usize>,
    sub: osm_render::submit::Submission,
) -> bool {
    let ui = ctx.online.borrow();
    let not_submitted = ctx
        .sets
        .borrow()
        .iter()
        .flatten()
        .find(|d| d.path == map_path)
        .is_some_and(|d| d.status == 1);
    let mods = sub.score.mods;
    // (osmium's custom speed never submits)
    // (nor does a play an add-on changed)
    // (nor does a Lazer mod play: stable's servers rank stable's rules)
    let unranked = unrankable(mods, mania, convert_keys)
        || mods & osm_render::modselect::LAZER != 0
        || osm_beatmap::score::custom_rate(mods)
        || osm_render::extras::addons::altered();
    if not_submitted || unranked {
        return false;
    }
    // a submittable play takes the map off the unplayed list (offline or signed out too): its set's panel turns orange
    if let Some(d) = ctx
        .sets
        .borrow_mut()
        .iter_mut()
        .flatten()
        .find(|d| d.path == map_path)
    {
        d.played = true
    }
    // offline (no server) nothing is submitted, so no "Loading results..." either; signed out, stable still waits for one
    if !ui.net.enabled() {
        return false;
    }
    // only with a sign-in does it go anywhere
    if !ctx.opts.borrow().has_login() {
        return true;
    }
    // a pass beating the online personal best empties the map's leaderboard, so it's asked for again
    let key = (sub.score.map_md5.clone(), sub.score.mode);
    let beaten = sub.score.passed
        && ctx
            .leaderboards
            .borrow()
            .boards
            .get(&key)
            .and_then(|b| b.personal.as_ref())
            .is_some_and(|p| sub.score.score > p.score.score);
    if beaten {
        ctx.leaderboards.borrow_mut().boards.remove(&key);
        ctx.submitted.borrow_mut().push(key)
    }
    // the user panel says so until the submission is through (or new stats arrive)
    let busy = ctx.opts.borrow().l("Score_SubmittingScore");
    osm_render::bancho::update_me(|m| {
        if let Some(m) = m {
            m.info = Some(busy)
        }
    });
    *ctx.submission.borrow_mut() = None;
    ui.net.send(online::Cmd::Submit(Box::new(sub)));
    true
}

/// Applause on the ranking screen: more section results passed than failed. A result per break over 2880 ms that starts after the
/// first object and before the pass (only where the ruleset shows warning arrows, so not in mania, and not on the tutorial), and one at
/// the pass: real HP ≥ 100 (mania: ≥ 160 on its stage bar).
/// `last`: the last result's time; `hp`: real HP at a song time (`i32::MAX`: at the end).
pub(crate) fn applause(
    bm: &osm_beatmap::Beatmap,
    last: i32,
    hp: impl Fn(i32) -> f64,
    mania: bool,
) -> bool {
    let first = bm.hit_objects.first().map_or(0, |o| o.time);
    let pass_hp = if mania { 160.0 } else { 100.0 };
    let tutorial = bm.metadata.get("Title").map(String::as_str) == Some("osu! tutorial");
    let breaks = bm.breaks.iter().filter(|_| !mania && !tutorial);
    let passes: Vec<bool> = breaks
        .filter(|b| b.0 > first && b.0 < last && b.1 - b.0 > 2880)
        .map(|b| hp(b.0) >= pass_hp)
        .chain([hp(i32::MAX) >= pass_hp])
        .collect();
    passes.iter().filter(|&&p| p).count() > passes.iter().filter(|&&p| !p).count()
}

/// Add a frame to a live cursor history (wall ms) and drop those over 700 ms old. A frame equal to the last one adds nothing: loops
/// faster than 1 kHz would otherwise fill the history with copies, which every cursor draw walks.
pub(crate) fn track_cursor(hist: &mut Vec<Input>, i: Input) {
    if hist.last() != Some(&i) {
        hist.push(i)
    }
    hist.drain(..hist.partition_point(|p| p.t < i.t - 700));
}
