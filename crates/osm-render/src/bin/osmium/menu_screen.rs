use super::*;

/// Title screen + menu. `Some(map)` = the map picked in song select; `None` = exit. `back_to`: the map just played, reopens song select on it.
/// Next menu tip: with ShowMenuTips (default on), `MenuTip_{n+1}` for n = cfg MenuTip mod 30, and MenuTip
/// advances (saved on exit).
pub(crate) fn menu_tip(ctx: &Ctx) -> Option<String> {
    let mut o = ctx.opts.borrow_mut();
    if !o.cfg.bool("ShowMenuTips", true) {
        return None;
    }
    let n = (o.cfg.num("MenuTip", 0.0) as i64).rem_euclid(30);
    o.cfg.set("MenuTip", ((n + 1) % 30).to_string());
    o.loc(&format!("MenuTip_{}", n + 1)).map(str::to_string)
}

/// (sync beat, beat length) of the playing track on stable's audio clock, for the back chevron's heartbeat
pub(crate) fn music_beat(
    track: Option<&menu::Track>,
    engine: Option<&osm_audio::Engine>,
) -> Option<(i64, f64)> {
    let t = track?;
    menu::audio_clock(&t.bm, t.offset, engine?.song_time()).map(|c| (c.sync_beat, c.beat_len))
}

/// stable's audio clock offset outside gameplay (playback rate 100 %): 24 ms for maps older than format v5, + the map's local and
/// online offsets, − the universal offset, truncated
pub(crate) fn clock_offset(format_version: i32, local_online: i32, cfg: &options::Cfg) -> f64 {
    ((if format_version < 5 { 24.0 } else { 0.0 }) + local_online as f64 - cfg.num("Offset", 0.0))
        .trunc()
}

/// Refresh `track.offset` (its local + online offsets looked up in `sets` when the track changes, kept in `cache`).
pub(crate) fn refresh_track_offset(
    track: &mut Option<menu::Track>,
    sets: &[Vec<osm_render::select::Diff>],
    cache: &mut Option<(PathBuf, i32)>,
    cfg: &options::Cfg,
) {
    let Some(t) = track.as_mut() else { return };
    if cache.as_ref().is_none_or(|c| c.0 != t.path) {
        *cache = Some((
            t.path.clone(),
            sets.iter()
                .flatten()
                .find(|d| d.path == t.path)
                .map_or(0, |d| d.offsets.0 + d.offsets.1),
        ));
    }
    t.offset = clock_offset(t.bm.format_version, cache.as_ref().map_or(0, |c| c.1), cfg);
}

/// `intro`: play the startup intro first.
/// Every mode change closes the options panel (when the new mode differs) and the mode-specific dialogs (account creation).
pub(crate) fn close_options(ctx: &Ctx) {
    let now = ctx.t0.elapsed().as_secs_f64() * 1000.0;
    ctx.opts.borrow_mut().set_open(false, now);
    ctx.account.borrow_mut().mode_changed(now);
}

pub(crate) fn run_menu(
    win: &mut Window,
    ctx: &Ctx,
    back_to: Option<PathBuf>,
    intro: bool,
) -> Option<PathBuf> {
    close_options(ctx);
    win.set_title("osu!");
    let mut maps = ctx.menu_maps();
    let had_maps = !maps.is_empty();
    let skin = ctx.skin();
    if ctx.menu_bg.get() == 0 {
        ctx.menu_bg.set(rng().next_range(1, 8) as u32)
    }
    // a track change (after 5 s of game time), entering the menu again (the mode-change hook) or the
    // seasonal option changing re-picks the background: a seasonal one once the list is in, else the skin's
    // `menu-background.jpg`, else the next built-in `menu-background-N` (1..=7 in turn)
    let bg_dir = ctx.inst.join("Data").join("bg");
    let seasonal_mode = || {
        ctx.opts
            .borrow()
            .cfg
            .str("SeasonalBackgrounds")
            .unwrap_or("Sometimes")
            .to_string()
    };
    let next_bg = |m: &mut menu::Menu, now: f64| {
        let mut s = ctx.seasonal.borrow_mut();
        if s.enabled(&seasonal_mode()) && s.ready() {
            let (handled, img) = s.show(&bg_dir, m.online_bg_pending(now));
            if let Some(i) = img {
                m.set_bg(Arc::new(i), true, now)
            }
            if handled {
                return;
            }
        }
        match m.skin_bg() {
            Some(b) => m.set_bg(b, false, now),
            None => {
                ctx.menu_bg.set(((ctx.menu_bg.get() + 1) % 8).max(1));
                if let Some(img) = menu::MenuSprites::builtin_bg(ctx.builtin, ctx.menu_bg.get()) {
                    m.set_bg(Arc::new(img), false, now)
                }
            }
        }
    };
    // the first menu starts the list request (the startup mode change); the background shows once it is in
    if ctx.seasonal.borrow().enabled(&seasonal_mode()) {
        ctx.seasonal.borrow_mut().ready();
    }
    let mut last_seasonal = seasonal_mode();
    let sprites = ctx
        .preloaded(|p| p.menu.take())
        .or_else(|| menu::MenuSprites::load(&skin, ctx.builtin, ctx.menu_bg.get()))
        .expect("menu sprites");
    // not going on to song select: its part isn't kept (the skin can change before it opens)
    if back_to.is_none() {
        ctx.preload.take();
    }
    // the skin the menu's sprites are from (another screen opened from here can change it)
    let mut menu_skin = ctx.skin_key();
    // the skin changed while another screen was up
    let reskin_stale = |m: &mut menu::Menu, had: &mut SkinKey| {
        let key = ctx.skin_key();
        if *had != key {
            *had = key;
            if let Some(sp) = menu::MenuSprites::load(&ctx.skin(), ctx.builtin, ctx.menu_bg.get()) {
                m.reskin(sp)
            }
        }
    };
    let bank = &ctx.bank;
    let t0 = Instant::now();
    let mut m = menu::Menu::new(sprites, 0.0);
    // on to song select: faded to black (stable), or (NXUI) at once, song select animating in from what the menu shows now
    let to_select = |m: &menu::Menu, now: f64, size: (usize, usize)| {
        if osm_render::extras::nxui::on() {
            *ctx.nxui_hand.borrow_mut() = Some(m.handoff(now, size, &ctx.sprites()));
            ctx.cut();
        } else {
            ctx.fade_out(false)
        }
    };
    m.my_pc_sucks = ctx.opts.borrow().cfg.bool("MyPcSucks", false);
    m.play_mode = last_play_mode(ctx);
    // stable's game clock on the menu's: the background parallax and the intro visualiser run on it
    m.game_start = -(t0.duration_since(ctx.t0).as_secs_f64() * 1000.0);
    m.set_tip(menu_tip(ctx), 0.0);
    // the online images at the bottom (`Data/a` like stable's avatar cache)
    let mut banners = super::menu_banner::Banners::default();
    let banner_dir = ctx.inst.join("Data").join("a");
    // stable counts difficulties; online text whenever a username is configured, signed in or not
    let count_maps = || {
        std::fs::read_dir(osm_assets::songs_dir(ctx.inst))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|d| std::fs::read_dir(d.path()).ok())
            .map(|f| {
                f.flatten()
                    .filter(|e| e.path().extension().is_some_and(|x| x == "osu"))
                    .count()
            })
            .sum::<usize>()
    };
    // the library as of this count / track list (a new menu reads both again in stable; here: after song select imported)
    let (n_maps, mut lib_gen) = (std::cell::Cell::new(count_maps()), ctx.library_gen.get());
    let set_info = |m: &mut menu::Menu| {
        let o = ctx.opts.borrow();
        // offline nothing can be signed in to: the clock text
        let online =
            osm_render::bancho::offline() || o.cfg.str("Username").is_some_and(|u| !u.is_empty());
        let fmt = o.l(if online {
            "Menu_GeneralInformation"
        } else {
            "Menu_GeneralInformation_Offline"
        });
        m.set_info(
            fmt,
            online.then(|| o.l("Menu_RunningSeconds")),
            n_maps.get(),
            -(ctx.t0.elapsed().as_secs_f64() * 1000.0),
        );
    };
    set_info(&mut m);
    let mut lang_gen = ctx.opts.borrow().lang_gen;
    // menu sounds go through their own stream so they play while the music is paused / stopped
    let sfx = osm_audio::Engine::start(None, 0.0);
    // the menu / song-select clicks go through the UI sound call; the carousel's select-expand etc. do not
    // the welcome / farewell voices: only with MenuVoice; the skin's first for supporters (stable's source 3), else built-in (`extras::supporter_skin`)
    let voice = |s: &str| matches!(s, "welcome" | "seeya");
    // (lazer's intros: their own voices, the skin's first for supporters; the Welcome intro's piano)
    let lazer_voice = |s: &str| {
        (if osm_render::extras::supporter_skin() {
            bank.skin_only(s)
        } else {
            None
        })
        .or_else(|| super::lazer_intro::voice(ctx.inst, s))
    };
    let play = |s: &[&str]| {
        sfx.hits(
            s.iter()
                .map(|s| ctx.ui_voice(s))
                .filter(|(s, _)| !s.starts_with("click-short") || ctx.ui_sound())
                .filter(|(s, _)| !voice(s) || ctx.opts.borrow().cfg.bool("MenuVoice", true))
                // the cookie's hover heartbeat: only with window focus, at the music level (stable's volumeMusicFade)
                .filter(|(s, _)| *s != "heartbeat" || ctx.active.get())
                .filter_map(|(s, pan)| {
                    Some((
                        if s == "welcome_piano" {
                            return Some((super::lazer_intro::voice(ctx.inst, s)?, pan, 1.0));
                        } else if voice(s) {
                            lazer_voice(s)
                        } else {
                            None
                        }
                        .or_else(|| {
                            if voice(s) && !osm_render::extras::supporter_skin() {
                                bank.builtin(s)
                            } else {
                                bank.named(s)
                            }
                        })?,
                        pan,
                        if s == "heartbeat" {
                            (ctx.music_k.get() / 100.0) as f32
                        } else {
                            1.0
                        },
                    ))
                })
                .map(|(s, pan, vol)| osm_audio::Hit {
                    rate: 1.0,
                    t: 0.0,
                    s,
                    vol,
                    pan,
                })
                .collect(),
        )
    };
    // random track; the title screen plays songs from their start (only song select uses the preview point)
    let mut idx = random_song(maps.len(), |r| !maps[r].audio);
    let mut loader = Loader::new();
    // the Jump To window (music controls' list button, J, F6) and its picks waiting for this frame's track handling
    let mut jump = osm_render::jump_to::JumpTo::new(ctx.builtin);
    let mut jump_events = vec![];
    // the intro plays circles! from its start; the menu moves on to Songs/ when it ends
    // (MenuMusic off: no circles!, and no music at all until the cover lifts, when a random song starts)
    let menu_music = ctx.opts.borrow().cfg.bool("MenuMusic", true);
    // (osmium's "Intro sequence" on Triangles: lazer's intro and its track, once its files are in)
    // lazer plays its track with MenuMusic off too when there is no beatmap to play instead
    let themed_wanted = menu_music || maps.is_empty();
    // (osmium's "Intro track": a beatmap's song instead of Triangles' own track; no welcome voice with it)
    let custom = if intro && back_to.is_none() && themed_wanted {
        super::lazer_intro::song(ctx).and_then(|p| menu::load_track(&p))
    } else {
        None
    };
    let mut lazer = if intro && back_to.is_none() {
        super::lazer_intro::load(ctx, &mut m, !themed_wanted, win.get_size())
    } else {
        None
    };
    // where in the song the intro's music starts (before 0: silence first)
    let mut intro_from = 0.0;
    // (the same with an intro track, kept to measure how late the song is really heard)
    let mut intro_track_from = None::<f64>;
    let mut intro_heard = 30.0;
    // (when the intro track's short fade-in started)
    let mut song_fade = None::<f64>;
    let circles = if !(intro && back_to.is_none()) {
        None
    } else {
        let custom = custom.filter(|_| lazer.is_some());
        // its kiai start comes as the menu appears (30 ms before, for the sound to come out)
        if let Some(t) = &custom {
            intro_from =
                menu::intro_drop_ms(&t.bm.timing_points, t.preview_ms) - (m.lift_ms() - 30.0);
            idx = maps.iter().position(|e| e.path == t.path).unwrap_or(idx);
            // (beats are heard the track's clock offset after their time)
            // (the objects of the set's easiest difficulty, whose few objects mark the main beats)
            if let Some(tr) = m.triangles.as_mut() {
                tr.sync_to_beats(
                    &t.bm.timing_points,
                    intro_from - t.offset,
                    &lazer_intro::set_objects(ctx, &t.path),
                )
            }
            intro_track_from = Some(intro_from);
            *ctx.intro_track.borrow_mut() = Some(t.path.clone());
        }
        let themed = custom.or_else(|| {
            lazer
                .as_ref()
                .filter(|_| themed_wanted)
                .and_then(|(_, d)| menu::lazer_track(d))
        });
        if themed_wanted && themed.is_none() {
            (lazer, m.triangles, m.welcome_intro) = (None, None, None)
        }
        themed.or_else(|| {
            if menu_music {
                menu::intro_track(ctx.builtin)
            } else {
                None
            }
        })
    };
    let lazer = lazer.map(|l| l.0);
    if let Some(k) = lazer {
        super::lazer_intro::set_active(k)
    }
    // the Welcome intro's theme starts as the menu appears, and loops until another track is picked
    let welcome_theme = lazer == Some(super::lazer_intro::Kind::Welcome) && circles.is_some();
    let mut theme_at = None::<f64>;
    // A lazer intro without its track: lazer starts a random set's first beatmap (never the last set; Triangles 600 ms in), 2600 ms before its
    // preview point, fading in over those 2600 ms (`lazer_fade`: the track is due that way, then the fade's start)
    let mut lazer_fade = (lazer.is_some() && circles.is_none()).then_some(f64::INFINITY);
    if lazer_fade.is_some() {
        let mut dirs: Vec<Option<&Path>> = maps.iter().map(|e| e.path.parent()).collect();
        dirs.dedup();
        let pick = dirs[rng().next_range(0, (dirs.len() as i32 - 1).max(0)) as usize];
        idx = maps
            .iter()
            .position(|e| e.path.parent() == pick)
            .unwrap_or(idx);
    }
    let intro_start = circles.is_some();
    // circles! is still the track (stable's `welcomeMap` check: only the intro's menu, until another track loads)
    let mut welcome = intro_start;
    let mut track = circles;
    let mut first_track_at =
        (intro && back_to.is_none() && track.is_none()).then_some(f64::INFINITY);
    let play_exit = ctx.play_exit.take();
    if track.is_none() && first_track_at.is_none() {
        match &back_to {
            Some(p) => {
                loader.request(p, true);
                loader.resume = play_exit
            }
            None => {
                if let Some(e) = maps.get(idx) {
                    loader.request(&e.path, false)
                }
            }
        }
    }
    let mut open_select = back_to.is_some();
    // osu!direct chosen: opens instead of song select once the menu faded out
    let (mut direct_next, mut open_direct) = (false, false);
    let mut multi_next = false;
    // reopened after a play: song select stays on the map just played; opened from the menu: a random map
    let mut after_play = back_to.is_some();
    let mut straight_to_select = back_to.is_some();
    // the intro's music starts with its transition (below)
    let mut engine = if intro {
        None
    } else {
        track
            .as_ref()
            .map(|t| osm_audio::Engine::start(Some(t.music.clone()), 0.0))
    };
    // stable's transition waits until 5 frames have been rendered (checked at once, then every 50 ms); until then the black cover shows
    let mut intro_check = intro.then(|| t0.elapsed().as_secs_f64() * 1000.0);
    if intro {
        m.hold_intro();
        ctx.no_input.set(true)
    }
    let (mut paused, mut resume_at) = (false, 0.0f64);
    // The user stopped / paused the music, so its end does not start another track; track history: back / forward
    let mut user_stopped = false;
    let (mut back, mut fwd): (Vec<usize>, Vec<usize>) = (vec![], vec![]);
    m.set_permanent_info(ctx.opts.borrow().cfg.bool("PermanentSongInfo", false));
    // SortTitleAuto: "ArtistUnicode - TitleUnicode" with ShowUnicode when the map has both, else "Artist - Title" ("Title" without an artist,
    // the file name without either)
    let np = |t: &menu::Track| {
        let g = |k: &str| t.bm.metadata.get(k).cloned().unwrap_or_default();
        let (au, tu) = (g("ArtistUnicode"), g("TitleUnicode"));
        if show_unicode(&ctx.opts.borrow().cfg) && !au.is_empty() && !tu.is_empty() {
            format!("{au} - {tu}")
        } else if !g("Artist").is_empty() {
            format!("{} - {}", g("Artist"), g("Title"))
        } else if !g("Title").is_empty() {
            g("Title")
        } else {
            t.path
                .file_name()
                .map_or(String::new(), |f| f.to_string_lossy().into_owned())
        }
    };
    // the intro runs on wall time from the transition's start, like stable's scheduler; circles! is only started on the next update
    // (`music_due`), so a slow frame here makes the cover lift that much before the drop, as on stable
    let mut music_due = false;
    let start_transition = |m: &mut menu::Menu,
                            track: &Option<menu::Track>,
                            first_track_at: &mut Option<f64>,
                            now: f64| {
        let start = now;
        m.start_intro(start);
        if let Some(at) = first_track_at.as_mut() {
            *at = start
                + match lazer {
                    Some(super::lazer_intro::Kind::Triangles) => 600.0,
                    Some(super::lazer_intro::Kind::Welcome) => 0.0,
                    None => m.lift_ms(),
                }
        }
        if let Some(t) = track {
            m.now_playing(np(t), now)
        }
    };
    if let (false, Some(t)) = (intro, &track) {
        m.now_playing(np(t), t0.elapsed().as_secs_f64() * 1000.0)
    }
    let (mut close, mut close_pending, mut reload_menu, mut wizard_next) =
        (false, None::<f64>, false, false);
    // the current track's local + online offsets (looked up when the track changes)
    let mut track_offsets: Option<(PathBuf, i32)> = None;
    loop {
        win.update();
        super::lazer_intro::fetch_if_wanted(ctx);
        super::extras::ruleset_sounds::fetch_if_wanted(ctx);
        // closing the window starts the Exit sequence (outro + window fade) instead, unless it already runs or the welcome sequence
        // does: then it closes at once (osmium's own). Stable (extras off) defers the Exit until the welcome sequence ends.
        // (a mode change asked for before the intro's end runs 170 ms after it)
        let t = t0.elapsed().as_secs_f64() * 1000.0;
        // (song select about to open, e.g. back from a play: the close is its own, the Exit runs over it as in stable. Taken here, the
        // menu's Exit started, "seeya" played, and song select still opened the same frame)
        if !open_select
            && m.exit_progress(t).is_none()
            && (m.welcome_done(t) || !osm_render::extras::enabled())
            && win.take_close_request()
        {
            close_pending = Some(t)
        }
        if close_pending
            .and_then(|at| m.exit_due(at))
            .is_some_and(|due| t >= due)
        {
            (close, close_pending) = (true, None)
        }
        if !win.is_open() {
            return None;
        }
        let now = t0.elapsed().as_secs_f64() * 1000.0;
        if theme_at.is_some_and(|at| now >= at) {
            (theme_at, music_due) = (None, true)
        }
        if std::mem::take(&mut music_due) {
            // an intro track: started ahead by how late it will really be heard (this late start + the output's delay, measured on the
            // menu's own sound stream; 30 ms was assumed), so the drop and every cut land on what is heard
            if let Some(from) = intro_track_from.as_mut() {
                let lag = sfx.output_lag();
                intro_heard = m.intro_t(now).unwrap_or(0.0) + if lag.is_nan() { 40.0 } else { lag };
                *from += intro_heard - 30.0;
                intro_from = *from;
            }
            engine = track.as_ref().map(|t| {
                osm_audio::Engine::start(Some(t.music.clone()), std::mem::take(&mut intro_from))
            });
            // (an intro track comes in mid-song, so it fades in quickly instead of starting with a click)
            if intro_track_from.is_some() && engine.is_some() {
                song_fade = Some(now)
            }
        }
        if let Some(at) = intro_check.filter(|&at| now >= at) {
            if ctx.frames.get() >= 5 {
                intro_check = None;
                if welcome_theme {
                    theme_at = Some(now + osm_render::extras::intro_welcome::LIFT_MS)
                } else {
                    music_due = true
                }
                start_transition(&mut m, &track, &mut first_track_at, now)
            } else {
                intro_check = Some(at + 50.0)
            }
        }
        let (w, h) = win.get_size();
        if w == 0 || h == 0 {
            std::thread::sleep(Duration::from_millis(16));
            continue;
        }
        if let Some(p) = m.cursor_warp(now, (w, h)) {
            win.set_mouse_pos(p)
        }
        ctx.watch_songs(win, false);
        // the background import finished: its new maps can play here (stable's menu picks from the live list)
        if ctx.poll_import(win, None) {
            maps = ctx.menu_maps()
        }
        // back from a play: straight on to song select (stable's Player changes to SelectPlay itself), the menu doesn't run
        if !std::mem::take(&mut straight_to_select) {
            let dropped = win.take_dropped();
            // NXUI: song select loads now, so opening it doesn't hitch
            if osm_render::extras::nxui::on() {
                ctx.preload_select_now();
                // (and the playing map's background, so the switch slides straight into it)
                if let Some((t, b)) = track
                    .as_ref()
                    .and_then(|t| Some((t, t.bm.background.as_ref()?)))
                {
                    let dir = t.path.parent().map(|d| d.to_path_buf()).unwrap_or_default();
                    let want = dir.join(b);
                    if ctx.nxui_bg.borrow().as_ref().is_none_or(|l| l.0 != want) {
                        let p = want.clone();
                        *ctx.nxui_bg.borrow_mut() = Some((
                            want,
                            std::thread::spawn(move || {
                                osm_render::select::load_background(Some(&dir), &p)
                            }),
                        ));
                    }
                }
            }
            let goto = ctx.open_files(win, &dropped, Screen::Menu);
            if goto == Goto::Select && !ctx.fading_out() {
                to_select(&m, now, (w, h))
            }
            // first-run downloads, decided once: only when the menu is the session's first mode; a start-up file
            // whose mode replaces it (song select here; it arrives as a drop on the first frame) means no downloads
            ctx.featured.get_or_init(|| {
                if goto != Goto::Select && osm_render::direct::available() {
                    for (id, name, title) in featured::start(ctx.inst, had_maps) {
                        ctx.downloads.borrow_mut().add(id, &name, &title, false, 0);
                    }
                }
            });
            let mouse = win.get_mouse_pos();
            ctx.opts.borrow_mut().beat = music_beat(track.as_ref(), engine.as_ref());
            ctx.screen.set(Screen::Menu);
            ctx.menu_idle.set(m.idle());
            ctx.menu_dialog.set(jump.taking_input());
            let taken = ctx.volume(win, volume::Mode::Menu, &sfx, bank);
            // a reload (stable's re-entry of the mode): out and back in, like coming back from song select
            if ctx.reload.take() && !ctx.fading_out() {
                reload_menu = true;
                ctx.fade_out(false)
            }
            // a skin preview's play (stable's mode change to Play)
            if ctx.preview_play.borrow().is_some() && !ctx.fading_out() {
                ctx.fade_out(false)
            }
            // the offset wizard (a mode of its own), with the menu's track
            if ctx.offset_wizard.take()
                && !ctx.fading_out()
                && wizard_ready(ctx, track.as_ref(), win.get_size().1 as f32)
            {
                wizard_next = true;
                ctx.fade_out(false)
            }
            if ctx.faded() {
                if let Some(p) = ctx.preview_play.take() {
                    return Some(p);
                }
            }
            // the language changed (stable reloads the menu): its texts, and the online image starts over (a new tip under the old image
            // would overlap it; the reloaded image fades the tip out again)
            if std::mem::replace(&mut lang_gen, ctx.opts.borrow().lang_gen) != lang_gen {
                set_info(&mut m);
                m.set_tip(menu_tip(ctx), now);
                m.clear_banners();
                banners.reset(now)
            }
            let down = win.mouse_buttons();
            let mut keys = vec![];
            for (k, c) in [
                (Key::KeyP, 'p'),
                (Key::KeyE, 'e'),
                (Key::KeyO, 'o'),
                (Key::KeyQ, 'q'),
                (Key::Escape, '\x1b'),
                (Key::KeyZ, 'z'),
                (Key::KeyX, 'x'),
                (Key::KeyC, 'c'),
                (Key::KeyV, 'v'),
                (Key::KeyR, 'r'),
                (Key::KeyJ, 'j'),
                (Key::KeyD, 'd'),
                (Key::ArrowLeft, '\u{2190}'),
                (Key::ArrowRight, '\u{2192}'),
                (Key::F1, '\u{F001}'),
                (Key::F2, '\u{F002}'),
                (Key::F3, '\u{F003}'),
                (Key::F4, '\u{F004}'),
                (Key::F5, '\u{F005}'),
                (Key::F6, '\u{F006}'),
                (Key::KeyF, 'f'),
                (Key::KeyM, 'm'),
                (Key::KeyB, 'b'),
            ] {
                if win.is_key_pressed(k) {
                    keys.push(c)
                }
            }
            keys.extend(std::iter::repeat_n(menu::ANY_KEY, win.xna_keys().1.len()));
            ctx.alt_enter(win);
            // arrows the volume overlay used are not track changes
            if taken.keys {
                keys.retain(|c| !"\u{2190}\u{2192}".contains(*c))
            }
            if ctx.opts_took.get() {
                keys.clear()
            }
            let song_ms = engine.as_ref().map_or(resume_at, |e| e.song_time());
            // stable's audio clock offset for the menu track (the universal offset can change in the options at any time)
            refresh_track_offset(
                &mut track,
                &ctx.sets.borrow(),
                &mut track_offsets,
                &ctx.opts.borrow().cfg,
            );
            let len_ms = track.as_ref().map_or(0.0, |t| t.music.len_ms());
            let audio = menu::Audio {
                track: track.as_ref(),
                song_ms,
                playing: engine.is_some() && !paused,
                level: (ctx.music_k.get() / 100.0) as f32,
            };
            // while fading out to song select the menu runs on without input
            if ctx.fading_out() {
                keys.clear()
            }
            // the Jump To window takes the input; stable passes its keys to the music controls first (the menu's music keys)
            if ctx.fading_out() {
                jump.close(now)
            }
            if jump.active() {
                let free = |k: Key| !taken.keys && !ctx.opts_took.get() && win.is_key_pressed(k);
                let ji = osm_render::jump_to::In {
                    mouse: if taken.mouse { (-1e4, -1e4) } else { mouse },
                    buttons: if taken.mouse { 0 } else { down },
                    wheel: if taken.wheel { 0.0 } else { win.wheel() },
                    edits: if taken.keys || ctx.opts_took.get() {
                        &[]
                    } else {
                        win.edits()
                    },
                    up: free(Key::ArrowUp),
                    down: free(Key::ArrowDown),
                    enter: free(Key::Enter) || free(Key::NumpadEnter),
                    escape: free(Key::Escape),
                };
                let cur = (!maps.is_empty()).then_some(idx);
                play(&jump.update(now, &ji, cur, (w, h)));
                jump_events.extend(jump.take_events());
                keys.retain(|c| {
                    "zxcvrj\u{2190}\u{2192}\u{F001}\u{F002}\u{F003}\u{F004}\u{F005}\u{F006}"
                        .contains(*c)
                });
            }
            m.music_over_dialog = jump.taking_input();
            // (the Exit button forces the prompt while the chat is open)
            m.confirm_exit = ctx.exit_needs_confirm(ctx.chat.borrow().visible());
            m.connected = ctx.online.borrow().connected;
            m.snow_on = ctx.opts.borrow().cfg.bool("MenuSnow", false);
            m.parallax_on = ctx.opts.borrow().cfg.bool("MenuParallax", true);
            let (sounds, mut action) = m.update(
                now,
                mouse,
                down,
                &keys,
                (w, h),
                &audio,
                taken.mouse || ctx.fading_out() || jump.taking_input() || !win.mouse_inside(),
            );
            play(&sounds);
            if std::mem::take(&mut close) {
                if ctx.exit_needs_confirm(false) {
                    action = menu::Action::ConfirmExit
                } else {
                    play(&m.exit(now))
                }
            }
            if ctx.dialog_pick.take() == Some("exit") {
                play(&m.exit(now))
            }
            // a restart (CompatibilityContext) exits first
            if ctx.restart.get() && m.exit_progress(now).is_none() {
                play(&m.exit(now))
            }
            if m.exit_progress(now).is_some() {
                ctx.mark_exit()
            }
            let cnow = ctx.t0.elapsed().as_secs_f64() * 1000.0;
            if let Some(t) = m.tooltip() {
                ctx.tip.borrow_mut().set(Some(t), cnow)
            }
            if let Some(k) = m.perm_tooltip() {
                let text = ctx.opts.borrow().l(k);
                ctx.tip.borrow_mut().set(Some(&text), cnow)
            }
            let notice = |s: &str| ctx.notice.borrow_mut().show(s, 1000.0, cnow, h as f32);
            // random track: not the playing song's title, with its audio file (up to 100 re-rolls)
            let cur_title = track.as_ref().map(|t| {
                let m = |k: &str| t.bm.metadata.get(k).cloned().unwrap_or_default();
                menu::sort_title(
                    &m("Artist"),
                    &m("Title"),
                    &t.path
                        .file_name()
                        .map_or(String::new(), |f| f.to_string_lossy().into_owned()),
                )
            });
            // while the Jump To window is open, random picks come from its rows (stable's play pool)
            let pool = jump.pool();
            let random = |_cur: usize| {
                if pool.is_empty() {
                    random_song(maps.len(), |r| {
                        cur_title.as_ref() == Some(&maps[r].sort_title) || !maps[r].audio
                    })
                } else {
                    pool[random_in_pool(pool.len(), |k| {
                        cur_title.as_ref() == Some(&maps[pool[k]].sort_title)
                            || !maps[pool[k]].audio
                    })]
                }
            };
            let mut next_track = None;
            for e in std::mem::take(&mut jump_events) {
                use osm_render::jump_to::Event;
                match e {
                    // the pick becomes the current map; stable then asks for a random song from the pool without forcing it (the draws
                    // happen, the current map stays) and loads its music, continuing it when it's already playing, then pushes it on the history
                    Event::Select { map, play } => {
                        if play {
                            let title = maps.get(map).map(|e| e.sort_title.clone());
                            random_in_pool(pool.len(), |k| {
                                title.as_ref() == Some(&maps[pool[k]].sort_title)
                                    || !maps[pool[k]].audio
                            });
                            let same = maps
                                .get(map)
                                .zip(track.as_ref())
                                .is_some_and(|(e, t)| e.path.parent() == t.path.parent());
                            if same {
                                idx = map
                            } else {
                                next_track = Some(map)
                            }
                            back.push(map);
                        } else {
                            idx = map
                        }
                    }
                    Event::Closed { selected } => {
                        if selected {
                            user_stopped = false
                        }
                    }
                    Event::Reset => {}
                }
            }
            use osm_render::music::Music;
            match action {
                // Solo: song select once the screen faded to black
                // (NXUI: at once, song select animating in over the menu instead)
                menu::Action::Solo => to_select(&m, now, win.get_size()),
                // stable's SelectEdit: song select whose pick opens the editor
                menu::Action::Edit => {
                    ctx.edit_select.set(true);
                    ctx.fade_out(false)
                }
                menu::Action::ToggleFps => {
                    let mut o = ctx.opts.borrow_mut();
                    let on = o.cfg.bool("FpsCounter", false);
                    o.cfg.set("FpsCounter", if on { "0" } else { "1" }.into())
                }
                // (NXUI: it slides in over this screen, without the fade)
                menu::Action::Direct => {
                    if !ctx.fading_out() {
                        direct_next = true;
                        if osm_render::extras::nxui::on() {
                            ctx.cut()
                        } else {
                            ctx.fade_out(false)
                        }
                    }
                }
                // stable's `multiplayer_OnClick`: the lobby when connected, else a centre message
                menu::Action::Multiplayer => {
                    if !ctx.online.borrow().connected {
                        let t = ctx.opts.borrow().l("Lobby_Bancho_Fail");
                        ctx.notice.borrow_mut().show(
                            &t,
                            3000.0,
                            ctx.t0.elapsed().as_secs_f64() * 1000.0,
                            h as f32,
                        );
                    } else if !ctx.fading_out() {
                        multi_next = true;
                        ctx.multi_chat_open.set(ctx.chat.borrow().visible());
                        *ctx.multi_map.borrow_mut() = track.as_ref().map(|t| t.path.clone());
                        ctx.fade_out(false)
                    }
                }
                menu::Action::Exit => {}
                menu::Action::NotImplemented => ctx.not_implemented(h as f32),
                menu::Action::User => ctx.user_panel(true),
                // stable opens the server's website
                menu::Action::Banner => {
                    if !ctx.chat.borrow().visible() {
                        if let Some(u) = m.banner_clicked(now) {
                            if !ctx.beatmap_link(&u, false, &ctx.opts.borrow(), now, h as f32) {
                                open_url(&u)
                            }
                        }
                    }
                }
                menu::Action::Copyright => {
                    if !ctx.chat.borrow().visible() {
                        open_url(&if osm_render::extras::enabled() {
                            "https://github.com/nmac101/osmium".to_string()
                        } else {
                            format!("{}/", osm_render::bancho::web("osu"))
                        })
                    }
                }
                // One prompt at a time; the text is hard-coded English in stable
                menu::Action::ConfirmExit => {
                    if !ctx.dialogs.borrow().active() && m.exit_progress(now).is_none() {
                        ctx.exit_prompt()
                    }
                }
                // the Options action only opens; the panel runs on the ctx clock, not the menu's
                menu::Action::Options => ctx
                    .opts
                    .borrow_mut()
                    .open(ctx.t0.elapsed().as_secs_f64() * 1000.0),
                // the music control handlers
                menu::Action::Music(Music::Next) => {
                    notice(">> Next");
                    back.push(idx);
                    next_track = Some(fwd.pop().unwrap_or_else(|| random(idx)));
                }
                menu::Action::Music(Music::Random) => {
                    back.push(idx);
                    next_track = Some(random(idx))
                }
                menu::Action::Music(Music::Prev) => {
                    notice("<< Prev");
                    next_track = Some(match back.pop() {
                        Some(b) => {
                            fwd.push(idx);
                            b
                        }
                        None => idx,
                    });
                }
                // Play: unpause, else restart the track
                menu::Action::Music(Music::Play) => {
                    notice("Play");
                    if let Some(mut e) = engine.take() {
                        e.stop()
                    }
                    let from = if paused && !user_stopped {
                        resume_at
                    } else {
                        0.0
                    };
                    engine = track
                        .as_ref()
                        .map(|t| osm_audio::Engine::start(Some(t.music.clone()), from));
                    (paused, user_stopped) = (false, false);
                }
                menu::Action::Music(Music::Pause) => {
                    notice(if paused { "Unpause" } else { "Pause" });
                    if let Some(mut e) = engine.take() {
                        resume_at = song_ms;
                        e.stop();
                        paused = true
                    } else if let Some(t) = &track {
                        engine = Some(osm_audio::Engine::start(Some(t.music.clone()), resume_at));
                        paused = false
                    }
                    user_stopped = paused;
                }
                menu::Action::Music(Music::Stop) => {
                    notice("Stop Playing");
                    if let Some(mut e) = engine.take() {
                        e.stop()
                    }
                    (resume_at, paused, user_stopped) = (0.0, true, true);
                }
                menu::Action::Music(Music::Seek(f)) => {
                    let to = f as f64 * len_ms;
                    if let Some(mut e) = engine.take() {
                        e.stop();
                        engine = track
                            .as_ref()
                            .map(|t| osm_audio::Engine::start(Some(t.music.clone()), to))
                    } else {
                        resume_at = to
                    }
                }
                menu::Action::Music(Music::Info { permanent }) => {
                    notice(&format!(
                        "Song Info will be {}",
                        if permanent {
                            "permanently displayed."
                        } else {
                            "temporarily displayed."
                        }
                    ));
                    ctx.opts.borrow_mut().cfg.set(
                        "PermanentSongInfo",
                        if permanent { "1".into() } else { "0".into() },
                    );
                    if let Some(t) = &track {
                        m.now_playing(np(t), now)
                    }
                }
                menu::Action::Music(Music::Jump) => {
                    if jump.taking_input() {
                        jump.close(now)
                    } else if !maps.is_empty() {
                        play(&["click-short-confirm"]);
                        close_options(ctx);
                        let unicode = show_unicode(&ctx.opts.borrow().cfg);
                        let sets = ctx.sets.borrow();
                        let by_path: std::collections::HashMap<&Path, &osm_render::select::Diff> =
                            sets.iter()
                                .flatten()
                                .map(|d| (d.path.as_path(), d))
                                .collect();
                        let list = maps
                            .iter()
                            .map(|e| {
                                let d = by_path.get(e.path.as_path());
                                let title = d
                                    .filter(|d| {
                                        unicode
                                            && !d.artist_unicode.is_empty()
                                            && !d.title_unicode.is_empty()
                                    })
                                    .map_or_else(
                                        || e.sort_title.clone(),
                                        |d| format!("{} - {}", d.artist_unicode, d.title_unicode),
                                    );
                                osm_render::jump_to::Map {
                                    sort_title: e.sort_title.clone(),
                                    title,
                                    folder: e
                                        .path
                                        .parent()
                                        .map(Path::to_path_buf)
                                        .unwrap_or_default(),
                                    file: e.path.file_name().map_or(String::new(), |f| {
                                        f.to_string_lossy().into_owned()
                                    }),
                                    md5: d.map_or(String::new(), |d| d.md5.clone()),
                                    last_played: d.map_or(0, |d| d.last_played),
                                }
                            })
                            .collect();
                        let collections = std::fs::read(ctx.inst.join("collection.db"))
                            .ok()
                            .and_then(|b| osm_db::parse_collections(&b).ok())
                            .map(|c| c.1)
                            .unwrap_or_default();
                        jump.show(
                            now,
                            list,
                            collections,
                            Some(idx),
                            w as f32 / (h as f32 / 480.0),
                            ctx.opts.borrow().strings(),
                        );
                    }
                }
                menu::Action::Music(Music::None) => {}
                menu::Action::None => {}
            }
            // the track ended (not after a user stop): a random one
            // (the Welcome intro's theme loops)
            if welcome_theme
                && welcome
                && engine.is_some()
                && !user_stopped
                && len_ms > 0.0
                && song_ms >= len_ms
            {
                if let Some(mut e) = engine.take() {
                    e.stop()
                }
                engine = track
                    .as_ref()
                    .map(|t| osm_audio::Engine::start(Some(t.music.clone()), 0.0));
            } else if !(welcome_theme && welcome)
                && engine.is_some()
                && !user_stopped
                && len_ms > 0.0
                && song_ms > len_ms - 200.0
            {
                back.push(idx);
                next_track = Some(random(idx))
            }
            if first_track_at.is_some_and(|at| now >= at) {
                first_track_at = None;
                next_track = Some(idx)
            }
            // 800 ms after the intro's cover lifted, still in the menu, signed out and the options closed: the sign-in panel (not offline)
            // (a file dropped on the welcome sequence leaves the menu: the next screen takes input)
            ctx.no_input.set(!m.handles_input(now) && !ctx.fading_out());
            if m.take_login_due(now)
                && !osm_render::bancho::offline()
                && !ctx.opts.borrow().is_open()
                && !ctx.opts.borrow().has_login()
                && !ctx.fading_out()
            {
                ctx.opts
                    .borrow_mut()
                    .open_login(ctx.t0.elapsed().as_secs_f64() * 1000.0)
            }
            #[cfg(target_os = "wasi")]
            if m.welcome_done(now) && WEBGL_NOTICE.swap(false, Relaxed) {
                let (now, h) = (
                    ctx.t0.elapsed().as_secs_f64() * 1000.0,
                    win.get_size().1 as f32,
                );
                ctx.notes.borrow_mut().show("osmium! seems to be running under WebGL. Consider switching to a WebGPU-compatible browser for the best experience.", [255, 165, 0], 10000.0, None, now, h);
            }
            if let Some(n) = next_track {
                idx = n % maps.len().max(1);
                if let Some(mut e) = engine.take() {
                    e.stop()
                }
                if let Some(e) = maps.get(idx) {
                    loader.request(&e.path, false)
                }
                (paused, user_stopped) = (false, false);
            }
            // an intro track picked in the options: played as a Jump To pick, from where the intro starts it
            let intro_pick = ctx.intro_play.take();
            match intro_pick {
                Some((Some(song), at)) => {
                    back.push(idx);
                    idx = maps.iter().position(|e| e.path == song).unwrap_or(idx);
                    if let Some(mut e) = engine.take() {
                        e.stop()
                    }
                    loader.request(&song, false);
                    loader.resume = Some((at.max(0.0), false));
                    (paused, user_stopped) = (false, false);
                }
                // reset: the Triangles intro's own track from its start (it isn't in the library, so the current map stays)
                Some((None, _)) => {
                    if let Some(t) = lazer_intro::triangles_track(ctx.inst) {
                        if let Some(mut e) = engine.take() {
                            e.stop()
                        }
                        engine = Some(osm_audio::Engine::start(Some(t.music.clone()), 0.0));
                        m.now_playing(np(&t), now);
                        (track, welcome, lazer_fade, paused, user_stopped) =
                            (Some(t), false, None, false, false);
                    }
                }
                None => {}
            }
            // (not on the way to song select: a play's track loaded that fast is song select's to start, with its level drop / fade-in)
            if let Some((t, at, _)) = if open_select { None } else { loader.poll() } {
                if let Some(mut e) = engine.take() {
                    e.stop()
                }
                track = t;
                welcome = false;
                // (lazer's intro start: the preview point, or 40 % in without one, less 2600 ms)
                let at = match (&track, lazer_fade) {
                    (Some(t), Some(f)) if f.is_infinite() => {
                        lazer_fade = Some(now);
                        let len = t.music.len_ms();
                        (if (0.0..=len).contains(&t.preview_ms) {
                            t.preview_ms
                        } else {
                            0.4 * len
                        } - 2600.0)
                            .clamp(0.0, len)
                    }
                    _ => {
                        lazer_fade = None;
                        at
                    }
                };
                engine = track
                    .as_ref()
                    .map(|t| osm_audio::Engine::start(Some(t.music.clone()), at));
                (paused, user_stopped) = (false, false);
                if let Some(t) = &track {
                    m.now_playing(np(t), now)
                }
                if ctx.t0.elapsed().as_secs_f64() > 5.0 {
                    next_bg(&mut m, now)
                }
            }
            // list in: shows the first seasonal background; a downloaded image fades in, an unusable one re-picks
            let ev = ctx.seasonal.borrow_mut().poll();
            match ev {
                seasonal::Event::ListIn => {
                    let (_, img) = ctx
                        .seasonal
                        .borrow_mut()
                        .show(&bg_dir, m.online_bg_pending(now));
                    if let Some(i) = img {
                        m.set_bg(Arc::new(i), true, now)
                    }
                }
                seasonal::Event::Loaded(Some(i)) => m.set_bg(Arc::new(i), true, now),
                seasonal::Event::Loaded(None) => next_bg(&mut m, now),
                seasonal::Event::None => {}
            }
            banners.update(&mut m, now, &banner_dir, ctx.hires.get());
            // the options dropdown re-picks
            if seasonal_mode() != last_seasonal {
                last_seasonal = seasonal_mode();
                next_bg(&mut m, now)
            }
            // the beatmap dialog's "Go to map" (the dialog outlives osu!direct): song select with that map
            if ctx.goto_set.get().is_some() && !ctx.fading_out() && !direct_next {
                ctx.fade_out(false)
            }
            // a match joined from outside multiplayer (an invite, Discord): its setup
            if ctx.multi_join.get() && !ctx.fading_out() && !multi_next {
                multi_next = true;
                ctx.multi_chat_open.set(ctx.chat.borrow().visible());
                *ctx.multi_map.borrow_mut() = track.as_ref().map(|t| t.path.clone());
                ctx.fade_out(false);
            }
        }
        let mut reenter = false;
        if ctx.faded() && std::mem::take(&mut wizard_next) {
            if let Some(t) = &track {
                run_offset_wizard(
                    win,
                    ctx,
                    t,
                    &mut engine,
                    false,
                    track_offsets.as_ref().map_or(0, |c| c.1),
                    Some(m.bg()),
                )
            }
            if !win.is_open() {
                return None;
            }
            reenter = true;
        } else if ctx.faded() && std::mem::take(&mut multi_next) {
            super::multi::run_multi(win, ctx, &play, &sfx, bank, m.bg(), &mut track, &mut engine);
            if !win.is_open() {
                return None;
            }
            reenter = true;
        } else if ctx.faded() {
            if std::mem::take(&mut reload_menu) {
                reenter = true
            } else if std::mem::take(&mut direct_next) {
                open_direct = true
            } else {
                open_select = true
            }
        }
        let back_here = if std::mem::take(&mut open_direct) {
            // the music pauses while osu!direct is open and resumes on the way back
            let resume = engine.take().map(|mut e| {
                let t = e.song_time();
                e.stop();
                t
            });
            // NXUI: osu!direct is a panel over this screen, which runs on behind it (without input)
            let (bg, level) = (m.bg(), (ctx.music_k.get() / 100.0) as f32);
            let mut behind = |size: (usize, usize), mouse: (f32, f32)| {
                let now = t0.elapsed().as_secs_f64() * 1000.0;
                m.update(
                    now,
                    mouse,
                    0,
                    &[],
                    size,
                    &menu::Audio {
                        track: track.as_ref(),
                        song_ms: resume.unwrap_or(0.0),
                        playing: false,
                        level,
                    },
                    true,
                );
                // (the panel carries the osu!direct tab on its edge)
                m.nxui_no_tab = true;
                let mut cv = m.draw(now, size, &ctx.sprites());
                m.nxui_no_tab = false;
                if let Some(c) = cv.cursor {
                    cv.cmds.truncate(c)
                }
                cv.cmds
            };
            run_direct(win, ctx, &play, &sfx, bank, bg, &mut behind);
            if let (Some(t), Some(tr)) = (resume, &track) {
                engine = Some(osm_audio::Engine::start(Some(tr.music.clone()), t))
            }
            // "Go to map" left osu!direct: on to song select
            if ctx.goto_set.get().is_some() && win.is_open() {
                open_select = true;
                continue;
            }
            true
        } else if std::mem::take(&mut open_select) {
            loop {
                // the beatmap dialog's "Go to map": song select (again) on that set
                if let Some((set, map)) = ctx.goto_set.take() {
                    let path = ctx
                        .sets
                        .borrow()
                        .iter()
                        .flatten()
                        .find(|d| {
                            if map > 0 {
                                d.ids[0] as u32 == map
                            } else {
                                d.ids[1] as u32 == set
                            }
                        })
                        .map(|d| d.path.clone());
                    if let Some(p) = path {
                        loader.request(&p, true);
                        after_play = true
                    }
                }
                // an opened replay: its map's music (kept when it is the same audio, else from the start, as stable's preview load),
                // then its ranking; Replay watches it, back goes to song select on that map
                if let Some((p, sc, offs)) = ctx.open_replay.take() {
                    let same = |t: &menu::Track| {
                        t.path.parent() == p.parent()
                            && osm_beatmap::parse(&osm_beatmap::decode(
                                &std::fs::read(&p).unwrap_or_default(),
                            ))
                            .general
                            .get("AudioFilename")
                                == t.bm.general.get("AudioFilename")
                    };
                    if !track.as_ref().is_some_and(same) {
                        if let Some(t) = menu::load_track(&p) {
                            if let Some(mut e) = engine.take() {
                                e.stop()
                            }
                            engine = Some(osm_audio::Engine::start(Some(t.music.clone()), 0.0));
                            track = Some(t)
                        }
                    } else if let Some(t) = track.as_mut() {
                        if let Ok(b) = std::fs::read(&p) {
                            t.set_map(&p, osm_beatmap::parse(&osm_beatmap::decode(&b)))
                        }
                    }
                    if let Some(w) = saved_ranking(win, ctx, &sc, None, &p, engine.as_ref(), offs) {
                        *ctx.watch_replay.borrow_mut() = Some(w);
                        *ctx.preview.borrow_mut() = engine.take();
                        return Some(p);
                    }
                    if ctx.exiting.get() || !win.is_open() {
                        return None;
                    }
                    // (a "Go to map" from its beatmap dialog applies first)
                    continue;
                }
                // An empty library also goes through the import (it picks up finished downloads)
                if ctx.import_pending.get()
                    || ctx.import_job.borrow().is_some()
                    || ctx.sets.borrow().iter().all(Vec::is_empty)
                {
                    run_import(win, ctx, &sfx);
                    if !win.is_open() {
                        return None;
                    }
                }
                // NXUI: song select opened without the switch (after a play, a ranking, ...): it still goes back to this screen, which may
                // not have run a frame yet
                if osm_render::extras::nxui::on()
                    && !ctx.edit_select.get()
                    && ctx.nxui_hand.borrow().is_none()
                {
                    {
                        let o = ctx.opts.borrow();
                        (m.parallax_on, m.snow_on) = (
                            o.cfg.bool("MenuParallax", true),
                            o.cfg.bool("MenuSnow", false),
                        )
                    }
                    m.connected = ctx.online.borrow().connected;
                    *ctx.nxui_hand.borrow_mut() = Some(m.handoff(
                        t0.elapsed().as_secs_f64() * 1000.0,
                        win.get_size(),
                        &ctx.sprites(),
                    ));
                }
                // NXUI: going back, song select shows this screen's cookie extras live: the menu runs on (as it will be when back, without
                // input) and hands them over each frame
                let mut back_started = false;
                let mut live =
                    |now: f64, size: (usize, usize), mouse: (f32, f32), audio: &menu::Audio| {
                        if !std::mem::replace(&mut back_started, true) {
                            reskin_stale(&mut m, &mut menu_skin);
                            m.reenter(now, true);
                            // (its background picked now, for the switch to end on)
                            next_bg(&mut m, now);
                            // (its "Now Playing" as the switch starts, not once it's over)
                            if let Some(t) = audio.track {
                                m.now_playing(np(t), now)
                            }
                            // (and its new tip and online image: the old ones would show through the switch and be cut off at its end)
                            m.set_tip(menu_tip(ctx), now);
                            m.clear_banners();
                            banners.reset(now);
                        }
                        m.update(now, mouse, 0, &[], size, audio, true);
                        let mut h = m.handoff(now, size, &ctx.sprites());
                        let cv = m.draw(now, size, &ctx.sprites());
                        h.items = cv.cmds[cv.ui.clone()].to_vec();
                        Some(h)
                    };
                if let Some(p) = run_select(
                    win,
                    ctx,
                    &mut ctx.sets.borrow_mut(),
                    &play,
                    &sfx,
                    bank,
                    t0,
                    &mut track,
                    &mut engine,
                    &mut paused,
                    &mut loader,
                    !std::mem::take(&mut after_play),
                    &mut live,
                ) {
                    *ctx.preview.borrow_mut() = engine.take();
                    return Some(p);
                }
                if !ctx.reimport.take() || ctx.exiting.get() || !win.is_open() {
                    break;
                }
            }
            true
        } else {
            reenter
        };
        // song select went on to osu!direct
        if ctx.direct_next.take() && win.is_open() && !ctx.exiting.get() {
            direct_next = true;
            continue;
        }
        if back_here {
            if ctx.exiting.get() || !win.is_open() {
                return None;
            }
            close_options(ctx);
            if lib_gen != ctx.library_gen.get() {
                lib_gen = ctx.library_gen.get();
                maps = ctx.menu_maps();
                n_maps.set(count_maps());
                set_info(&mut m)
            }
            reskin_stale(&mut m, &mut menu_skin);
            let seamless = ctx.seamless.get();
            // (NXUI's switch back already did, and has run it since)
            if seamless {
                m.nxui_resume()
            } else {
                m.reenter(t0.elapsed().as_secs_f64() * 1000.0, false)
            }
            // (NXUI: the tip and online image too, or the screen never left: osu!direct's panel was over it)
            if !seamless {
                banners.reset(t0.elapsed().as_secs_f64() * 1000.0);
                next_bg(&mut m, t0.elapsed().as_secs_f64() * 1000.0)
            }
            ctx.fade_in(win);
            if !seamless {
                m.set_tip(menu_tip(ctx), t0.elapsed().as_secs_f64() * 1000.0)
            }
            // (NXUI's switch back already started it)
            if let (Some(t), false) = (&track, seamless) {
                m.now_playing(np(t), t0.elapsed().as_secs_f64() * 1000.0)
            }
            // Back: the menu continues with whatever the song select left playing
            if let Some(t) = &track {
                idx = maps.iter().position(|e| e.path == t.path).unwrap_or(idx)
            }
        }
        if let Some(t) = &track {
            ctx.np_listening(&t.path, || ctx.np_of(&t.path, &t.bm))
        }
        ctx.music_level(engine.as_ref());
        // the intro track's scene changes follow the song as heard (its start delay and the output's), smoothed
        if let (Some(e), Some(from), Some(it)) = (&engine, intro_track_from, m.intro_t(now)) {
            let lift = m.lift_ms();
            if let Some(tr) = m
                .triangles
                .as_mut()
                .filter(|_| it < lift && !e.output_lag().is_nan())
            {
                tr.late += ((it - (e.song_time() - from) - (intro_heard - 30.0))
                    .clamp(-100.0, 250.0)
                    - tr.late)
                    * 0.2
            }
        }
        // (the Triangles intro's random track fading in: volume 0 -> 1 over 2600 ms, cubic in)
        if let (Some(e), Some(f)) = (&engine, lazer_fade.filter(|f| f.is_finite())) {
            let k = ((now - f) / 2600.0).clamp(0.0, 1.0);
            e.music_volume((ctx.music_k.get() / 100.0 * k.powi(3)) as f32);
            if k >= 1.0 {
                lazer_fade = None
            }
        }
        if let (Some(e), Some(f)) = (&engine, song_fade) {
            let k = ((now - f) / 100.0).clamp(0.0, 1.0);
            e.music_volume((ctx.music_k.get() / 100.0 * k) as f32);
            if k >= 1.0 {
                song_fade = None
            }
        }
        // (song select's and match setup's speed mod preview ends here)
        if let Some(e) = engine.as_mut() {
            e.set_speed(1.0, 1.0)
        }
        ctx.preview_hold(engine.as_ref());
        // outro: music volume follows (1 - p)^3, window opacity min(1, 3 - 3p)
        if let Some(p) = m.exit_progress(now) {
            if let Some(e) = &engine {
                e.music_volume((1.0 - p).powi(3))
            }
            win.set_opacity((3.0 - 3.0 * p as f64).min(1.0));
            if p >= 1.0 {
                return None;
            }
        }
        {
            let (b, bg) = (ctx.builtin, ctx.menu_bg.get());
            if let Some(Some(sp)) = ctx.reskin_bg(move |s| menu::MenuSprites::load(s, b, bg)) {
                m.reskin(sp);
                menu_skin = ctx.skin_key()
            }
        }
        if let Some(t) = m.reveal_since(now) {
            super::lazer_intro::set_flash(ctx.t0.elapsed().as_secs_f64() * 1000.0 - t)
        }
        let mut cv = m.draw(now, (w, h), &ctx.sprites());
        // the Jump To window draws the music controls again over itself
        if jump.active() {
            jump.draw(&mut cv, now);
            if jump.taking_input() {
                m.draw_music_over(&mut cv, now)
            }
        }
        ctx.present(win, cv);
        // unfocused while circles! plays: the music level drops 5 per update while above 40, after the usual +2 recovery (so it hovers
        // around 38-40); it may go under the usual floor of 10. Focus back: the recovery brings it up to 100
        if welcome && !win.focused() && ctx.music_k.get() > 40.0 {
            ctx.music_k.set((ctx.music_k.get() - 5.0).max(0.0))
        }
        ctx.limit(win);
    }
}
