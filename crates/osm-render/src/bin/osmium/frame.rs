use super::*;

/// The preview slot's id for the intro track window's preview (beatmap set ids are far below it).
const INTRO_PREVIEW: u32 = u32::MAX;

/// A song's folder name (what the IntroTrack setting holds).
fn folder(p: &Path) -> String {
    p.parent()
        .and_then(|d| d.file_name())
        .map_or(String::new(), |f| f.to_string_lossy().into_owned())
}

impl Ctx<'_> {
    /// Feed this frame's input to the open dialog (`InputTargetPriority.Dialog`: it takes everything while open), the options panel
    /// (`InputTargetPriority.Options`), then the volume overlay; plays their sounds on `sfx` and returns what they took. A clicked dialog
    /// option lands in `dialog_pick`.
    pub(crate) fn volume(
        &self,
        win: &Window,
        mode: volume::Mode,
        sfx: &osm_audio::Engine,
        bank: &osm_audio::Bank,
    ) -> volume::Taken {
        let now = self.t0.elapsed().as_secs_f64() * 1000.0;
        self.mode.set(mode);
        osm_render::set_window_active(win.focused());
        if osm_render::extras::enabled() {
            let mut fade = self.inactive_vol.get();
            osm_audio::set_fade(
                fade.update(
                    win.focused(),
                    self.opts
                        .borrow()
                        .cfg
                        .num("VolumeInactive", 25.0)
                        .clamp(0.0, 100.0) as f32
                        / 100.0,
                    now,
                ),
            );
            self.inactive_vol.set(fade);
        }
        self.pickups(win, now);
        // a press held on something clickable keeps every scroll area off the wheel (stable's handled click)
        let mbits = |f: &dyn Fn(MouseButton) -> bool| {
            [MouseButton::Left, MouseButton::Right, MouseButton::Middle]
                .iter()
                .enumerate()
                .fold(0u8, |m, (k, &b)| m | (f(b) as u8) << k)
        };
        osm_render::click::frame(
            mbits(&|b| win.get_mouse_down(b)),
            mbits(&|b| win.is_mouse_pressed(b)),
        );
        // the Exit sequence turns input handling off: nothing is hovered or clicked (the window drops the buttons and keys; the
        // cursor still moves, for the menu's parallax)
        let exiting = !self.exit_at.get().is_nan();
        // notifications: queued while actually playing (`playing`) with PopupDuringGameplay off (the shown ones fade out then), or
        // while input handling is off (the welcome sequence, exiting); set before this frame's online events can show one
        let quiet = mode == volume::Mode::Play
            && self.playing.get()
            && !self.opts.borrow().cfg.bool("PopupDuringGameplay", true);
        let blocked = quiet || self.no_input.get() || exiting;
        self.notes.borrow_mut().set_blocked(blocked);
        if self.soft_errors.borrow_mut().poll(now) {
            use osm_render::notification::{SoftErrors, RED};
            self.notes.borrow_mut().show(
                &osm_render::extras::addons::brand(SoftErrors::MESSAGE),
                RED,
                5000.0,
                None,
                now,
                win.get_size().1 as f32,
            );
        }
        let mouse = if exiting {
            (-1e4, -1e4)
        } else {
            win.get_mouse_pos()
        };
        // stable's notifications sit in a high-pass input layer: over ordinary dialogs (mod select, collections, beatmap options) a box
        // under the mouse takes the hover and the click, while the dialogs that take overlay input (confirmations, profile menus, key
        // bindings, the mania layout, account creation) keep it from them
        // shortcut: the chat's channel list still blocks the notifications (stable's is an ordinary dialog), until the chat's input layering is ported
        let over_high = self.dialogs.borrow().overlay_open()
            || self.keybinds.borrow().active()
            || self.mania_layout.borrow().active()
            || self.account.borrow().active()
            || self.chat.borrow().modal();
        let on_note = !over_high && self.notes.borrow().over(now, mouse, win.get_size());
        let (dmouse, dbuttons) = if on_note {
            ((-1e4, -1e4), 0)
        } else {
            (mouse, win.mouse_buttons())
        };
        {
            let (mx, my) = win.get_mouse_pos();
            let (w, h) = win.get_size();
            // shortcut: in play stable reads the ruleset's mouse position, which may be the replay cursor while watching; this is the real mouse
            let x = if mode == volume::Mode::Play {
                Scene::screen_to_field(mx, my, w, h).0 / 512.0
            } else {
                mx / w.max(1) as f32
            };
            self.ui_pan.set((x - 0.5) * 0.4);
        }
        let pitched = |n: &str, p: f32| {
            let (n, pan) = self.ui_voice(n);
            if let Some(s) = bank.named(n) {
                sfx.hits(vec![osm_audio::Hit {
                    rate: 1.0,
                    t: 0.0,
                    s: Arc::new(s.pitched(p)),
                    vol: 1.0,
                    pan,
                }])
            }
        };
        let mut dlg = self.dialogs.borrow_mut();
        let was_open = dlg.active();
        let buttons = win.mouse_buttons();
        let prev = self.dialog_buttons.replace(buttons);
        let (press, release) = (buttons & !prev & 3 != 0, prev & !buttons & 3 != 0);
        let mut dkeys = vec![];
        for (k, c) in [
            (Key::Enter, '\n'),
            (Key::NumpadEnter, '\n'),
            (Key::Escape, '\x1b'),
            (Key::Digit1, '1'),
            (Key::Digit2, '2'),
            (Key::Digit3, '3'),
            (Key::Digit4, '4'),
            (Key::Digit5, '5'),
            (Key::Digit6, '6'),
            (Key::Digit7, '7'),
            (Key::Digit8, '8'),
            (Key::Digit9, '9'),
        ] {
            if win.is_key_pressed(k) {
                dkeys.push(c)
            }
        }
        // a waiting dialog opens unless actually playing (a pause or a break is not), or over the extended chat
        let (dsounds, pick) = dlg.update(
            now,
            dmouse,
            (press && was_open && !on_note, release),
            if was_open { &dkeys } else { &[] },
            win.get_size(),
            self.playing.get() && !self.chat.borrow().extended(),
        );
        self.dialog_pick.set(pick);
        if pick == Some("dl-abort") {
            self.dialog_pick.set(None);
            if let Some(id) = self.dl_abort.take() {
                self.downloads.borrow_mut().abort(id)
            }
        }
        if let Some(p) = pick.filter(|p| p.starts_with("profile-")) {
            self.dialog_pick.set(None);
            drop(dlg);
            self.profile_pick(p);
            dlg = self.dialogs.borrow_mut()
        }
        if let Some(p) = pick.filter(|p| p.starts_with("uprof-")) {
            self.dialog_pick.set(None);
            let id = self.profile_user.get();
            if p == "uprof-view" {
                open_url(&format!("{}/users/{id}", osm_render::bancho::web("osu")))
            } else {
                let mut o = self.opts.borrow_mut();
                let outs = self.chat.borrow_mut().user_action(p, id, &mut o.cfg, now);
                drop(dlg);
                self.chat_out(outs, win, now, &mut o);
                dlg = self.dialogs.borrow_mut();
            }
        }
        if pick == Some("dl-redownload") {
            self.dialog_pick.set(None);
            if let Some((m, nv)) = self.redownload.borrow_mut().take() {
                self.start_row_download(win, m, nv, true)
            }
        }
        self.poll_downloads(win);
        self.poll_online(win, mode);
        self.poll_discord(mode);
        self.discord_events(win.get_size().1 as f32);
        // hovers go through the UI sound throttle, the confirm click does not
        for n in dsounds {
            if n != "click-short" || self.ui_sound() {
                pitched(n, 1.0)
            }
        }
        drop(dlg);
        if pick == Some("delete-unranked") {
            self.dialog_pick.set(None);
            self.lib(LibOp::DeleteUnranked, win.get_size().1 as f32)
        }
        if pick == Some("account-create") {
            self.dialog_pick.set(None);
            self.account.borrow_mut().show(now)
        }
        if pick == Some("account-reset") {
            self.dialog_pick.set(None);
            open_url(&format!(
                "{}/home/password-reset",
                osm_render::bancho::web("osu")
            ))
        }
        if pick == Some("skin-preview") {
            self.dialog_pick.set(None);
            self.lib(LibOp::SkinPreview, win.get_size().1 as f32)
        }
        // osmium's beatmap source
        if let Some(p) = pick.filter(|p| p.starts_with("source:")) {
            self.dialog_pick.set(None);
            self.beatmap_source_picked(p)
        }
        // osmium's skin import
        if let Some(p) = pick.filter(|p| p.starts_with("skins:")) {
            self.dialog_pick.set(None);
            self.skin_import_picked(p, now, win.get_size().1 as f32)
        }
        self.poll_beatmap_source(now, win.get_size().1 as f32);
        let mut o = self.opts.borrow_mut();
        // stable's Alt + wheel is bound above the options, chat, dialogs and online layers (`AltOverrides`), and the wheel over a volume
        // knob above everything (`Highest`): it's the volume's everywhere
        let to_volume = alt_held(win)
            || self
                .vol
                .borrow()
                .knob_at(
                    now,
                    mouse,
                    win.get_size(),
                    self.playing.get(),
                    self.paused.get(),
                )
                .is_some();
        let wheel = if to_volume { 0.0 } else { win.wheel() };
        let mut kb = self.keybinds.borrow_mut();
        let kb_open = kb.active();
        if kb_open {
            let ki = osm_render::keybinds::In {
                mouse,
                left: buttons & 3 != 0,
                wheel,
                key: win.first_xna_pressed(),
            };
            for n in kb.update(now, &ki, win.get_size(), &mut o) {
                pitched(n, 1.0)
            }
        }
        // osmium's "Select intro track": the Jump To window over the panel; a row picked there is the option's song
        let mut ip = self.intro_pick.borrow_mut();
        let ip_open = ip.0.taking_input();
        if ip.0.active() {
            let key = |k: Key| ip_open && win.is_key_pressed(k);
            let ji = osm_render::jump_to::In {
                mouse: dmouse,
                buttons: dbuttons,
                wheel,
                edits: win.edits(),
                up: key(Key::ArrowUp),
                down: key(Key::ArrowDown),
                enter: key(Key::Enter) || key(Key::NumpadEnter),
                escape: key(Key::Escape),
            };
            let cur = ip.2;
            for n in ip.0.update(now, &ji, cur, win.get_size()) {
                if n != "click-short" || self.ui_sound() {
                    pitched(n, 1.0)
                }
            }
            for e in ip.0.take_events() {
                if e == osm_render::jump_to::Event::Reset {
                    o.cfg.set("IntroTrack", String::new());
                    ip.2 = None;
                    o.rebuild();
                    self.notice.borrow_mut().show(
                        "Intro track reset.",
                        1000.0,
                        now,
                        win.get_size().1 as f32,
                    );
                    // the intro's own track plays, as a picked song would
                    if mode == volume::Mode::Menu {
                        self.stop_preview();
                        *self.intro_play.borrow_mut() = Some((None, 0.0))
                    } else if let Some(t) = super::lazer_intro::triangles_track(self.inst) {
                        self.start_preview(
                            INTRO_PREVIEW,
                            t.music.clone(),
                            0.0,
                            t.music.len_ms(),
                            false,
                        )
                    }
                }
                if let osm_render::jump_to::Event::Select { map, play } = e {
                    if let Some(path) = ip.1.get(map).cloned().filter(|_| play) {
                        o.cfg.set("IntroTrack", folder(&path));
                        ip.2 = Some(map);
                        o.rebuild();
                        // from where the intro starts the song, on past the slam to the song's end
                        // (timed from the same difficulty of the set as the intro)
                        if let Some((song, t)) = path
                            .parent()
                            .and_then(super::lazer_intro::song_in)
                            .and_then(|p| Some((p.clone(), menu::load_track(&p)?)))
                        {
                            let lift = if o.cfg.str("IntroSequence")
                                == Some(super::lazer_intro::RELOADED)
                            {
                                osm_render::extras::intro_triangles::LAND_MS
                            } else {
                                osm_render::extras::intro_triangles::LIFT_MS
                            };
                            let start = menu::intro_drop_ms(&t.bm.timing_points, t.preview_ms)
                                - (lift - 30.0);
                            // on the main menu it becomes the menu's music, as a Jump To pick; elsewhere a preview over the screen's music
                            if mode == volume::Mode::Menu {
                                self.stop_preview();
                                *self.intro_play.borrow_mut() = Some((Some(song), start))
                            } else {
                                self.start_preview(
                                    INTRO_PREVIEW,
                                    t.music.clone(),
                                    start,
                                    t.music.len_ms(),
                                    false,
                                )
                            }
                        }
                    }
                }
            }
        }
        // it plays on after the window closes, until the song ends or a play / the editor starts
        if matches!(mode, volume::Mode::Play | volume::Mode::Edit)
            && self
                .preview_audio
                .borrow()
                .as_ref()
                .is_some_and(|p| p.0 == INTRO_PREVIEW)
        {
            self.stop_preview()
        }
        drop(ip);
        // the osu!mania layout dialog: every key goes to it
        let mut ml = self.mania_layout.borrow_mut();
        let ml_open = ml.active();
        if ml_open {
            let mi = osm_render::mania_layout::In {
                mouse,
                left: buttons & 3 != 0,
                key: win.first_xna_pressed(),
            };
            for n in ml.update(now, &mi, win.get_size(), &mut o) {
                pitched(n, 1.0)
            }
            if std::mem::take(&mut ml.skin_saved) {
                osm_assets::forget_listings();
                self.skin_edited()
            }
        }
        drop(ml);
        // the collections dialog: mouse and keyboard while it's open, typing into its focused box
        let mut cd = self.collections.borrow_mut();
        let cd_open = cd.active();
        if cd_open {
            let digit = [Key::Digit1, Key::Digit2]
                .iter()
                .position(|&k| win.is_key_pressed(k))
                .map(|d| d + 1);
            let ci = osm_render::collections::In {
                mouse: dmouse,
                buttons: dbuttons,
                wheel,
                edits: win.edits(),
                enter: win.is_key_pressed(Key::Enter) || win.is_key_pressed(Key::NumpadEnter),
                escape: win.is_key_pressed(Key::Escape),
                digit,
            };
            for n in cd.update(now, &ci, win.get_size()) {
                if n != "click-short" || self.ui_sound() {
                    pitched(n, 1.0)
                }
            }
        }
        drop(cd);
        let ac_open = self.account_frame(win, now, mouse, buttons, &pitched, &mut o);
        let cd = self.collections.borrow();
        let mut ms = self.mod_select.borrow_mut();
        let ms_open = ms.active();
        if ms_open {
            let shift = win.is_key_down(Key::ShiftLeft) || win.is_key_down(Key::ShiftRight);
            let mi = osm_render::modselect::In {
                mouse: dmouse,
                buttons: dbuttons,
                key: win.first_xna_pressed(),
                shift,
            };
            let mut m = self.mods.get();
            // osmium's speed slider: the RateDoubleTime / RateHalfTime settings, written back when moved
            ms.rates = osm_render::extras::enabled().then(|| user_rates(&o.cfg));
            let before = ms.rates;
            // all of its sounds go through the UI sound throttle except the option click
            for n in ms.update(now, &mi, win.get_size(), &o.binds, &mut m) {
                if (self.ui_voice(n).0 == "click-short-confirm" && self.active.get())
                    || self.ui_sound()
                {
                    pitched(
                        n,
                        if n == "sliderbar" {
                            ms.slider_pitch(m)
                        } else {
                            1.0
                        },
                    )
                }
            }
            self.mods.set(m);
            if ms.take_open_addons() {
                o.show_addons_section(now)
            }
            // osmium's add-on mods switched in the dialog: saved like their Options > Add-ons switches
            for (k, on) in ms.take_addon_toggles() {
                o.cfg.set(&k, if on { "1" } else { "0" }.into());
                osm_render::extras::addons::set_mod_on(&k, on)
            }
            if let Some((dt, ht)) = ms.rates.filter(|_| ms.rates != before) {
                o.cfg.set("RateDoubleTime", format!("{dt:.2}"));
                o.cfg.set("RateHalfTime", format!("{ht:.2}"))
            }
        }
        let mods_only = ms_open
            && osm_render::extras::nxui::on()
            && !(was_open
                || self.dialogs.borrow().active()
                || kb_open
                || ml_open
                || cd_open
                || ac_open
                || ip_open
                || o.is_open());
        let dialog = was_open
            || self.dialogs.borrow().active()
            || kb_open
            || ms_open
            || ml_open
            || cd_open
            || ac_open
            || ip_open;
        // the chat (its own input layer over the screens and the options panel; the channel list takes everything, like a dialog)
        let (chat_keys, chat_mouse, chat_wheel, chat_in_bounds, chat_tip) = self.chat_frame(
            win,
            now,
            mouse,
            dialog || kb_open || ml_open,
            to_volume,
            &mut o,
            &pitched,
        );
        let dialog = dialog || chat_mouse && self.chat.borrow().modal();
        let o_blank = chat_keys || chat_mouse;
        // Ctrl+O opens the panel outside gameplay
        let ctrl = win.is_key_down(Key::ControlLeft) || win.is_key_down(Key::ControlRight);
        let ctrl_o = ctrl
            && win.is_key_pressed(Key::KeyO)
            && mode != volume::Mode::Play
            && mode != volume::Mode::Edit
            && !dialog;
        if ctrl_o {
            o.open(now)
        }
        let hit = |c| !dialog && (win.is_key_pressed(c) || win.key_repeats(c) > 0);
        let oi = if dialog || o_blank {
            options::In {
                mouse: if chat_mouse || dialog {
                    (-1e4, -1e4)
                } else {
                    mouse
                },
                left: !chat_mouse && !dialog && buttons & 3 != 0,
                wheel: 0.0,
                edits: &[],
                escape: false,
                left_key: false,
                right_key: false,
            }
        } else {
            options::In {
                mouse,
                left: buttons & 3 != 0,
                wheel,
                edits: win.edits(),
                escape: win.is_key_pressed(Key::Escape),
                left_key: hit(Key::ArrowLeft),
                right_key: hit(Key::ArrowRight),
            }
        };
        if dialog {
            o.other_input(
                now,
                mouse,
                buttons != 0
                    || win.wheel() != 0.0
                    || !win.edits().is_empty()
                    || win.first_xna_pressed().is_some(),
            )
        }
        let (sounds, took) = o.update(now, &oi, win.get_size());
        // the button shows the dialog over the panel (which stays open under it, like stable's)
        let clicked = o.take_clicked();
        if clicked.as_deref() == Some("options_input_keybindings") {
            kb.show(now)
        }
        if clicked.as_deref() == Some("beatmap:source") {
            self.beatmap_source_dialog(&o)
        }
        if clicked.as_deref() == Some("skins:import") {
            self.skin_import_dialog(&o, now, win.get_size().1 as f32)
        }
        if clicked.as_deref() == Some("intro:song") {
            let maps = self.menu_maps();
            let list = maps
                .iter()
                .map(|e| osm_render::jump_to::Map {
                    sort_title: e.sort_title.clone(),
                    title: e.sort_title.clone(),
                    folder: e.path.parent().map(Path::to_path_buf).unwrap_or_default(),
                    file: e
                        .path
                        .file_name()
                        .map_or(String::new(), |f| f.to_string_lossy().into_owned()),
                    md5: String::new(),
                    last_played: 0,
                })
                .collect();
            let mut ip = self.intro_pick.borrow_mut();
            ip.1 = maps.iter().map(|e| e.path.clone()).collect();
            ip.2 = o
                .cfg
                .str("IntroTrack")
                .filter(|s| !s.is_empty())
                .and_then(|s| ip.1.iter().position(|p| folder(p) == s));
            let mut loc = o.strings().clone();
            loc.insert("JumpToDialog_Title".into(), "Intro track".into());
            let ((w, h), cur) = (win.get_size(), ip.2);
            ip.0.show(now, list, vec![], cur, w as f32 / (h as f32 / 480.0), &loc);
        }
        // the sign-in section: "Logged in as" opens the profile, the spinner signs out (stable's PerformLogout)
        if clicked.as_deref() == Some("options_logout") {
            self.online.borrow().net.send(online::Cmd::Logout);
            osm_render::bancho::update_me(|m| *m = None);
            o.logout();
            o.set_login(options::Login::Form);
        }
        let profile = clicked.as_deref() == Some("options_loggedin");
        if clicked.is_some() && clicked == Some(o.l("Options_CreateAnAccount").to_lowercase()) {
            self.create_account_pressed(now)
        }
        drop(kb);
        // the wheel: the panel's or a dialog's; over the chat only its scroll areas take it
        let wheel_took = took || dialog || chat_wheel;
        let took = took || dialog || chat_mouse;
        // DetectPerformanceIssues: the scan runs while the option is on and no play is running; a find is an orange notification
        self.perf_scan.store(
            o.cfg.bool("DetectPerformanceIssues", true) && !self.playing.get(),
            Relaxed,
        );
        if let Ok(app) = self.perf_found.lock().unwrap().try_recv() {
            self.notes.borrow_mut().show(
                &o.l("GameBase_DetectedBackgroundApp").replace("{0}", app),
                [255, 165, 0],
                10000.0,
                None,
                now,
                win.get_size().1 as f32,
            );
        }
        // CompatibilityContext changed: the game restarts (on the other kind of GL context)
        let compat = o.cfg.bool("CompatibilityContext", false);
        // (the menu runs its own exit sequence for it)
        // (so does the Threading mode: which thread runs what is set up at start)
        let threaded = multi_threaded(&o.cfg);
        // (and HDR output: the window's buffers are chosen when it opens)
        let hdr = hdr_output(&o.cfg);
        if (compat != self.compat.replace(compat))
            | (threaded != self.threaded.replace(threaded))
            | (hdr != self.hdr.replace(hdr))
            && !self.restart.replace(true)
            && self.screen.get() != Screen::Menu
        {
            self.start_exit()
        }
        // "Use lazer skin layouts" changed: the skin reloads with or without its layout
        if osm_render::extras::hud_layout::set_enabled(o.cfg.bool("LazerSkinLayout", true)) {
            self.skin_edited()
        }
        // the hit object brightness (osmium's own; stable's 100 % with LEGACY=1): below 100 % the objects dimmed; past it, as far as gameplay
        // has the screen raised by now (`game`, eased by `brightness`), the frame drawn at 1/that of the light and the objects at full
        // osmium's instafade (off with LEGACY=1)
        osm_render::extras::nxui::set(o.cfg.bool("Nxui", false));
        osm_render::skinned::set_instafade(
            osm_render::extras::enabled() && o.cfg.bool("Instafade", false),
        );
        let lift = osm_render::extras::brightness::lift();
        let k = self.object_k.get();
        osm_render::skinned::set_object_brightness(if k < 1.0 { k } else { lift });
        osm_render::gpu::set_frame_dim(1.0 / lift);
        // the resolution list (Options > Graphics), and a size picked from it (`GameBase.SetScreenSize`, saved for the current mode)
        if o.is_open() {
            let (fs, lb) = (
                o.cfg.bool("Fullscreen", true),
                o.cfg.bool("Letterboxing", o.cfg.bool("Fullscreen", true)),
            );
            let cur = self
                .display
                .get()
                .map_or((9999, 9999), |d| (d.game.0 as u32, d.game.1 as u32));
            let (list, sel) =
                resolution_options(&self.modes, fs, lb, win.desktop_size(), cur, |k| o.l(k));
            o.set_resolutions(list, sel);
            o.gles = win.gles();
            o.set_unavailable(&unavailable_options(win));
            // the device list is read when the panel opens and when compatibility mode switches the audio API (stable: on every device
            // set-up); enumerating every frame costs too much
            let compat = o.cfg.bool("AudioCompatibility", false);
            if self.opts_shown.replace(Some(compat)) != Some(compat) {
                osm_audio::set_output(o.cfg.str("AudioDevice").unwrap_or(""), compat);
                o.set_audio_devices(osm_audio::output_devices())
            }
        } else {
            self.opts_shown.set(None)
        }
        // the audio output follows the options at once (stable re-initialises BASS on the device; the track carries on)
        osm_audio::set_output(
            o.cfg.str("AudioDevice").unwrap_or(""),
            o.cfg.bool("AudioCompatibility", false),
        );
        if let Some((w, h)) = o.take_resolution().and_then(|r| {
            let (a, b) = r.split_once('x')?;
            Some((a.parse::<u32>().ok()?, b.parse::<u32>().ok()?))
        }) {
            let (kw, kh) = if o.cfg.bool("Fullscreen", true) {
                ("WidthFullscreen", "HeightFullscreen")
            } else {
                ("Width", "Height")
            };
            o.cfg.set(kw, w.to_string());
            o.cfg.set(kh, h.to_string());
        }
        // stable targets Windows 8.1+, where only raw input applies a sensitivity: turning RawInput off resets MouseSpeed;
        // a MouseSpeed other than 1 without it (changed, or at load) turns RawInput on
        let (raw, sens) = (o.cfg.bool("RawInput", false), o.cfg.num("MouseSpeed", 1.0));
        let (raw0, sens0) = self.raw_cfg.replace((raw, sens));
        if raw0 && !raw {
            o.cfg.set("MouseSpeed", "1".into());
            self.raw_cfg.set((false, 1.0))
        } else if !raw && sens != 1.0 && sens != sens0 {
            o.cfg.set("RawInput", "1".into());
            self.raw_cfg.set((true, sens));
            self.notes.borrow_mut().show(
                &o.l("Options_Input_RawInputRequired"),
                [255, 69, 0],
                10000.0,
                None,
                now,
                win.get_size().1 as f32,
            );
        }
        self.tip.borrow_mut().set(
            chat_tip
                .or_else(|| o.tooltip())
                .or_else(|| ms.tooltip(o.strings()))
                .or_else(|| cd.tooltip().map(str::to_string))
                .or_else(|| self.play_tip.borrow_mut().take())
                .as_deref(),
            now,
        );
        drop((ms, cd));
        if profile {
            drop(o);
            self.user_panel(mode == volume::Mode::Menu);
            o = self.opts.borrow_mut()
        }
        let (act, on_note) = self.notes.borrow_mut().update(
            now,
            if over_high { (-1e4, -1e4) } else { mouse },
            !over_high && buttons & 3 != 0,
            win.get_size(),
            blocked,
            quiet,
            self.playing.get(),
        );
        // Music / master back to their defaults if 0
        if let Some(u) = act.as_deref().and_then(|a| a.strip_prefix("url:")) {
            if !self.beatmap_link(u, false, &o, now, win.get_size().1 as f32) {
                open_url(u)
            }
        }
        if let Some(u) = act
            .as_deref()
            .and_then(|a| a.strip_prefix("discord-accept:"))
        {
            self.discord.borrow().accept(u.to_string())
        }
        // shortcut: opens the file's folder (stable on Windows also selects the file in Explorer)
        if let Some(f) = act.as_deref().and_then(|a| a.strip_prefix("file:")) {
            if let Some(d) = Path::new(f).parent() {
                open_url(&d.to_string_lossy())
            }
        }
        if let Some(c) = act.as_deref().and_then(|a| a.strip_prefix("chatclick:")) {
            let (me, me_id) = osm_render::bancho::ME
                .read()
                .unwrap()
                .as_ref()
                .map_or((String::new(), 0), |m| (m.name.clone(), m.id));
            let ci = osm_render::chat::In {
                mouse: (-1.0, -1.0),
                buttons: 0,
                wheel: 0.0,
                edits: &[],
                keys: Default::default(),
                size: win.get_size(),
                connected: self.online.borrow().connected,
                logged_in: o.has_login(),
                me: &me,
                me_id,
                screen: osm_render::chat::Screen::Other,
                dialog: false,
                options_open: o.is_open(),
                active: true,
                idle_ms: 0.0,
                mouse_taken: true,
            };
            let mut o2 = o;
            let f = self.chat.borrow_mut().clicked(c, &mut o2.cfg, &ci, now);
            self.chat_out(f.out, win, now, &mut o2);
            o = o2;
        }
        if act.as_deref() == Some("options-song-select") {
            o.show_song_select_section(now)
        }
        // (a downloaded intro's notification: the game restarts, as after an option that needs it)
        if act.as_deref() == Some("restart")
            && !self.restart.replace(true)
            && self.screen.get() != Screen::Menu
        {
            self.start_exit()
        }
        if act.as_deref() == Some("restore-volume") {
            for (i, d) in [(osm_audio::MUSIC, 80), (osm_audio::MASTER, 100)] {
                if osm_audio::VOLUME[i].load(Relaxed) == 0 {
                    osm_audio::VOLUME[i].store(d, Relaxed)
                }
            }
        }
        // (a notification takes the mouse but not the wheel: stable binds no wheel handler for them)
        let took = took || (on_note && mode != volume::Mode::Play);
        // the osu!direct panel (over the screen, under the dialogs): a clicked row asks to cancel its download
        let mut items = self.downloads.borrow().items();
        items.extend(self.import_rows.borrow().iter().cloned());
        let mut panel = self.dl_panel.borrow_mut();
        // (playing unpaused, not watching: the beatmap dialog closes)
        if mode == volume::Mode::Play && !self.paused.get() && !self.ripple_play.get().1 {
            panel.hide_response(now, true)
        }
        let pi = osm_render::downloads::In {
            items: &items,
            mouse,
            pressed: !took && press,
            released: release,
            wheel: if wheel_took { 0.0 } else { wheel },
            size: win.get_size(),
            in_direct: self.in_direct.get(),
            responding: panel.responding().is_some(),
            playing: self.playing.get(),
            quiet: self.playing.get() && !o.cfg.bool("PopupDuringGameplay", true),
        };
        panel.update(now, &pi);
        // (hovers through the UI sound throttle)
        for n in panel.take_sounds() {
            if n != "click-short" || self.ui_sound() {
                pitched(n, 1.0)
            }
        }
        let over_panel = panel.over(now, mouse, win.get_size());
        let (took, wheel_took) = (took || over_panel, wheel_took || over_panel);
        let events = panel.take_events();
        drop(panel);
        drop(o);
        for e in events {
            use osm_render::downloads::Event;
            match e {
                // (an Import tab's ticked set: untick it)
                Event::Abort(id) if id & osm_render::direct::IMPORT_ROW != 0 => {
                    self.import_unpicks.borrow_mut().push(id)
                }
                Event::Abort(id) => self.ask_abort(id),
                // (not while a Player is up: stable's `Player.Instance` check; the dialog still closes)
                Event::GoTo(set, map) => {
                    if self.screen.get() != Screen::Play {
                        self.goto_set.set(Some((set, map)))
                    }
                }
                Event::Download(m, nv) => self.start_row_download(win, m, nv, false),
                Event::Url(u) => open_url(&u),
                Event::Import(m) => self.import_picks.borrow_mut().push(m.server_file),
                Event::Closed => self.stop_preview(),
            }
        }
        // the preview stops at its end
        let ended = self
            .preview_audio
            .borrow()
            .as_ref()
            .is_some_and(|p| p.1.song_time() >= p.2);
        if ended {
            self.stop_preview()
        }
        self.preview_tick();
        let o = self.opts.borrow_mut();
        // Ctrl+O is the panel's: the menu must not also see its O key
        let took = took || ctrl_o;
        self.opts_took.set(took || chat_keys);
        for (n, p) in sounds {
            // all of the panel's sounds go through the UI sound call except the checkbox toggle (played elsewhere, not traced)
            if self.ui_voice(n).0.starts_with("check-") || self.ui_sound() {
                pitched(n, p)
            }
        }
        let mut vol = self.vol.borrow_mut();
        vol.wheel_disabled = o.cfg.bool("MouseDisableWheel", false);
        // the cursor's size: the option, times the automatic sizing while playing
        let auto = if mode == volume::Mode::Play {
            self.cursor_auto.get()
        } else {
            1.0
        };
        osm_render::skinned::set_cursor_size(
            o.cfg.num("CursorSize", 1.0).clamp(0.1, 2.0) as f32 * auto,
        );
        osm_render::skinned::set_cursor_trail(o.cfg.bool("CursorTrail", true));
        osm_render::extras::addons::set_logo_animation(o.cfg.bool("LogoAnimation", true));
        // (the chat's typing keeps Up / Down for its history)
        // input handling off (the welcome sequence, exiting): stable reads no wheel, buttons or keys at all, so the volume can't change
        let off = self.no_input.get() || exiting;
        let k = |c| {
            if took || chat_keys || off {
                (false, 0)
            } else {
                (win.is_key_pressed(c), win.key_repeats(c))
            }
        };
        let kx = |n| {
            if took || chat_keys || off {
                (false, 0)
            } else {
                win.xna_hits(n)
            }
        };
        // (the wheel: not over the chat or with it extended unless Alt is held, stable's `ValidInCurrentMode`)
        let i = volume::In {
            mouse,
            buttons: if took || off { 0 } else { win.mouse_buttons() },
            wheel: if off
                || (!to_volume && (wheel_took || chat_in_bounds || self.chat.borrow().extended()))
            {
                0.0
            } else {
                win.wheel()
            },
            alt: alt_held(win),
            keys: [
                kx(o.binds.key(VOLUME_UP)),
                kx(o.binds.key(VOLUME_DOWN)),
                k(Key::ArrowLeft),
                k(Key::ArrowRight),
            ],
            size: win.get_size(),
            paused: self.paused.get(),
            playing: self.playing.get(),
            arrows_play: self.playing.get()
                && [OSM_LEFT, OSM_RIGHT]
                    .iter()
                    .any(|&b| matches!(o.binds.key(b), "Left" | "Right")),
            dialog: dialog || self.menu_dialog.take(),
        };
        let (ticks, taken) = vol.update(now, mode, &i);
        if let Some(&p) = ticks.last() {
            pitched("sliderbar", p)
        }
        drop((vol, o));
        self.bar_free
            .set(mods_only && !chat_mouse && !taken.mouse && !exiting);
        if let Some(c) = clicked {
            self.options_button(&c, win)
        }
        volume::Taken {
            keys: taken.keys || took || exiting || chat_keys,
            mouse: taken.mouse || took || exiting,
            wheel: taken.wheel || wheel_took || exiting,
        }
    }

    /// (stable's capped update rate, display refresh, "can run slowly"): the play's rate only while playing unpaused
    pub(crate) fn frame_rate(&self, win: &Window) -> (f64, f64, bool) {
        let o = self.opts.borrow();
        let refresh = win.refresh_rate();
        let play = self.mode.get() == volume::Mode::Play && !self.paused.get();
        let rate = osm_render::fps::update_rate(
            o.cfg.str("FrameSync"),
            o.cfg.str("CustomFrameLimit").and_then(|v| v.parse().ok()),
            play,
            refresh,
        );
        // "can run slowly" (minimized, unfocused, or the Player still loading; never while playing or watching): minimized 15,
        // unfocused 30, else the display's refresh rate (VSync is never capped)
        let watching = self.mode.get() == volume::Mode::Play && self.ripple_play.get().1;
        // osmium's own: a video export running while watching caps the rate at Power Saving's, leaving the machine to the export (VSync is
        // paced lower already; the option itself isn't touched, so the rate comes back when the export ends)
        let exporting = watching
            && !self.renders.borrow().is_empty()
            && o.cfg.str("FrameSync") != Some("VSync");
        let rate = if exporting {
            rate.min(osm_render::fps::update_rate(
                Some("PowerSaving"),
                None,
                play,
                refresh,
            ))
        } else {
            rate
        };
        let slow = (win.minimized() || !win.focused() || self.bg_loading.get())
            && !self.playing.get()
            && !watching;
        (
            if slow && o.cfg.str("FrameSync") != Some("VSync") {
                rate.min(if win.minimized() {
                    15.0
                } else if win.focused() {
                    refresh
                } else {
                    30.0
                })
            } else {
                rate
            },
            refresh,
            slow,
        )
    }

    /// ms per frame for the limiter. shortcut: VSync paces at the refresh rate here (the port presents without vsync), upgrade with a swap interval
    pub(crate) fn frame_period(&self, win: &Window) -> f64 {
        let (rate, refresh, _) = self.frame_rate(win);
        1000.0
            / if rate.is_finite() {
                rate
            } else if self.opts.borrow().cfg.str("FrameSync") == Some("VSync") {
                refresh
            } else {
                f64::INFINITY
            }
    }

    /// End of a screen's frame: sleep out the rest of the frame period.
    pub(crate) fn limit(&self, win: &Window) {
        let p = self.frame_period(win);
        self.limiter.borrow_mut().wait(self.t0, p)
    }

    /// The play's 1 ms input loop: whether a new frame is due (frames paced like `limit`, input polled in between).
    pub(crate) fn frame_due(&self, win: &Window, now: f64) -> bool {
        let p = self.frame_period(win);
        self.limiter.borrow_mut().due(now, p)
    }

    /// The play loop's poll sleep: 1 ms, cut short when the next frame is due sooner (a fixed 1 ms sleep capped play at ~800 fps).
    pub(crate) fn poll_sleep(&self, win: &Window) {
        let now = self.t0.elapsed().as_secs_f64() * 1000.0;
        let wait = self
            .limiter
            .borrow()
            .until_due(now, self.frame_period(win))
            .clamp(0.0, 1.0);
        if wait > 0.0 {
            std::thread::sleep(Duration::from_secs_f64(wait / 1000.0))
        }
    }

    /// The setup the cfg asks for now, after stable's change hooks: Fullscreen pulls Letterboxing along; turning Letterboxing off in
    /// fullscreen resets the fullscreen size to the desktop's.
    pub(crate) fn want_setup(&self, win: &Window, now: f64) -> Setup {
        let mut o = self.opts.borrow_mut();
        // Android: always fullscreen (an app has no window to shrink); the resolution and letterboxing options work as on a monitor, its
        // modes emulated (the game drawn at the chosen size and stretched over the screen, `Window::set_display`), which also lets a weak
        // GPU fill fewer pixels
        #[cfg(target_os = "android")]
        if !o.cfg.bool("Fullscreen", true) {
            o.cfg.set("Fullscreen", "1".into())
        }
        let desktop = win.desktop_size();
        let fs = o.cfg.bool("Fullscreen", true);
        let (pfs, plb) = self.screen_cfg.get();
        if fs != pfs && o.cfg.bool("Letterboxing", fs) != fs {
            o.cfg.set("Letterboxing", if fs { "1" } else { "0" }.into())
        }
        let lb = o.cfg.bool("Letterboxing", fs);
        if fs == pfs && lb != plb && fs && !lb {
            o.cfg.set("WidthFullscreen", desktop.0.to_string());
            o.cfg.set("HeightFullscreen", desktop.1.to_string())
        }
        self.screen_cfg.set((fs, lb));
        // the browser build: the game fills the page's canvas, which follows the browser window; Fullscreen only switches the page's fullscreen
        // shortcut: the resolution and letterboxing options do nothing there
        #[cfg(target_os = "wasi")]
        {
            let _ = now;
            return Setup {
                display: if fs {
                    Display::Borderless
                } else {
                    Display::Windowed(0, 0)
                },
                game: (0, 0),
                at: (0, 0),
                letterbox: false,
            };
        }
        #[allow(unreachable_code)]
        let (setup, failed) = screen_setup(&mut o.cfg, desktop, &self.modes, self.fixed_size);
        if failed {
            let s = o.l("GameBase_ResolutionChangeFailed");
            drop(o);
            self.notes
                .borrow_mut()
                .show_default(&s, now, win.get_size().1 as f32)
        }
        setup
    }

    /// Put the window and the game area in `s`.
    pub(crate) fn apply_setup(&self, win: &mut Window, s: Setup) {
        win.set_display(s.display);
        win.set_letterbox(s.letterbox.then_some((s.game, s.at)));
        self.display.set(Some(s));
        self.fullscreen
            .set(self.opts.borrow().cfg.bool("Fullscreen", true) && self.fixed_size.is_none());
    }

    pub(crate) fn present(&self, win: &mut Window, mut cv: osm_render::draw::Canvas) {
        // the browser build: the player fullscreening the browser (F11, or Esc out of the page's fullscreen) changes the Fullscreen option, like Alt+Enter
        #[cfg(target_os = "wasi")]
        if let Some(fs) = win.take_fullscreen_change() {
            self.opts
                .borrow_mut()
                .cfg
                .set("Fullscreen", if fs { "1" } else { "0" }.into())
        }
        self.poll_renders(win.get_size().1 as f32);
        self.addons_frame(win, &mut cv);
        let was_active = self.active.replace(win.focused());
        let now = self.t0.elapsed().as_secs_f64() * 1000.0;
        // fullscreen losing focus (after the first second): exclusive fullscreen is left for the desktop, and with MinimiseOnAltTabFullscreen
        // the window minimises when staying would matter (GLES, a confined cursor, a game area smaller than the desktop); back in focus,
        // exclusive fullscreen comes back
        if let Some(d) = self.display.get().filter(|_| self.fullscreen.get()) {
            if was_active && !win.focused() && now > 1000.0 {
                // (not by going borderless: making a window fullscreen gives it the keyboard focus on X11, which took it back from
                // whatever the user switched to)
                if matches!(d.display, Display::Exclusive(..)) {
                    win.leave_fullscreen();
                    self.away.set(true)
                }
                let c = &self.opts.borrow().cfg;
                let desktop = win.desktop_size();
                let client = if d.letterbox {
                    desktop
                } else {
                    (d.game.0 as u32, d.game.1 as u32)
                };
                let confined = c
                    .str("ConfineMouse")
                    .map_or(c.bool("ConfineMouseToFullscreen", true), |m| m != "Never");
                if c.bool("MinimiseOnAltTabFullscreen", true)
                    && (win.gles() || confined || client.0 < desktop.0 || client.1 < desktop.1)
                {
                    win.minimize()
                }
            }
            if !was_active && win.focused() && self.away.replace(false) {
                win.set_display(d.display)
            }
        }
        win.force_flush = self.opts.borrow().cfg.bool("ForceFrameFlush", false);
        let h = win.get_size().1;
        if h > 0 && !win.minimized() {
            self.hires
                .set(use_hires(h, &self.opts.borrow().cfg, self.max_texture))
        }
        self.frames.set(self.frames.get() + 1);
        // global binding: DisableMouseButtons, F10 by default
        let mut o = self.opts.borrow_mut();
        let c = &o.cfg;
        // ConfineMouse falls back to the legacy ConfineMouseToFullscreen (default on = Fullscreen)
        // the editor: stable shows the OS pointer (no game cursor), its raw handler is off and the cursor isn't confined
        let edit = self.mode.get() == volume::Mode::Edit;
        let confine = !edit
            && match c.str("ConfineMouse") {
                Some("Always") => true,
                Some("Never") => false,
                Some(_) => self.fullscreen.get(),
                None => c.bool("ConfineMouseToFullscreen", true) && self.fullscreen.get(),
            };
        // watching in Play (replay / Auto): the OS pointer shows and raw input is off until the play ends. Exit:
        // input handling stops and the OS pointer shows (`Cursor.Show()`, next mode Exit); the screens fade the game cursor
        let exiting = !self.exit_at.get().is_nan();
        // (off during the welcome sequence too: no panel opens over it)
        win.block_input(exiting || self.no_input.get());
        let play = self.mode.get() == volume::Mode::Play;
        let (idle, watching) = if play {
            self.ripple_play.get()
        } else {
            (false, false)
        };
        // the osu!Bancho users panel (the extended chat, F9): the OS pointer shows and the game cursor fades out (300 ms; back in over
        // 100), except while watching in Play, where stable keeps the game cursor too (`MouseManager.UpdateMouseCursorVisibility`)
        let extended = self.chat.borrow().extended();
        // stable's raw handler is inactive while the OS pointer's window cursor shows (the extended chat too): the OS pointer drives
        let raw = c.bool("RawInput", false) && !watching && !exiting && !extended && !edit;
        win.set_input(osm_render::window::Input {
            raw,
            sens: c.num("MouseSpeed", 1.0) as f32,
            abs_to_window: c.bool("AbsoluteToOsuWindow", raw),
            confine,
            os_cursor: watching || exiting || extended || edit,
            tablet: c.bool("Tablet", false),
            alternate_touch: play && !self.paused.get() && !watching,
            touch_aim: play && !self.paused.get() && !watching && osm_render::extras::enabled(),
        });
        let fade = |(shown, since, from): (bool, f64, f32)| {
            from + (if shown { 1.0 } else { 0.0 } - from)
                * ((now - since) / if shown { 100.0 } else { 300.0 }).clamp(0.0, 1.0) as f32
        };
        let show_game = !extended || watching;
        if show_game != self.game_cursor.get().0 {
            self.game_cursor
                .set((show_game, now, fade(self.game_cursor.get())))
        }
        let ga = fade(self.game_cursor.get());
        if ga < 1.0 {
            let from = cv.cursor.unwrap_or(cv.cmds.len());
            for cmd in &mut cv.cmds[from..] {
                match cmd {
                    osm_render::draw::Cmd::Sprite { alpha, .. }
                    | osm_render::draw::Cmd::Tris { alpha, .. } => *alpha *= ga,
                    _ => {}
                }
            }
        }
        // stable's global keys (before any screen or overlay; not while a screen fades out)
        let global = !self.keybinds.borrow().active()
            && !self.mania_layout.borrow().active()
            && !self.fading_out();
        if global && win.is_xna_pressed(o.binds.key(DISABLE_MOUSE)) {
            let off = !o.cfg.bool("MouseDisableButtons", false);
            o.cfg
                .set("MouseDisableButtons", if off { "1" } else { "0" }.into());
            self.notice.borrow_mut().show(
                &format!(
                    "Mouse buttons are {}.",
                    if off { "disabled" } else { "enabled" }
                ),
                1000.0,
                now,
                cv.h as f32,
            );
        }
        // ToggleFrameLimiter: VSync / Power Saving → Optimal → Unlimited → Power Saving
        if global && win.is_xna_pressed(o.binds.key(FRAME_LIMITER)) {
            let refresh = win.refresh_rate();
            let (to, text) = match o.cfg.str("FrameSync") {
                Some("VSync" | "PowerSaving") => (
                    "Optimal",
                    format!("Optimal ({}fps)", (refresh * 8.0).min(960.0)),
                ),
                Some("Unlimited" | "Custom") => (
                    "PowerSaving",
                    format!("Power Saving ({}fps)", refresh * 2.0),
                ),
                _ => ("Unlimited", o.l("Options_Graphics_FrameLimiter_UnlimGreen")),
            };
            o.cfg.set("FrameSync", to.into());
            let s = format!("{} {text}", o.l("Options_Graphics_FrameLimiter"));
            self.notice.borrow_mut().show(&s, 1000.0, now, cv.h as f32);
        }
        // Screenshot (Shift: upload): taken from this frame once it is drawn
        let shift = win.is_key_down(Key::ShiftLeft) || win.is_key_down(Key::ShiftRight);
        let shot = (global && win.is_xna_pressed(o.binds.key(SCREENSHOT))).then_some(shift);
        if global && win.is_xna_pressed(o.binds.key(BOSS_KEY)) && self.boss.get().is_none() {
            // an unpaused play (not watched) pauses, the master volume goes to 0 until the window is back
            if play && !self.paused.get() && !self.ripple_play.get().1 {
                self.boss_pause.set(true)
            }
            self.boss.set(Some((
                osm_audio::VOLUME[osm_audio::MASTER].load(Relaxed),
                false,
            )));
            osm_audio::VOLUME[osm_audio::MASTER].store(0, Relaxed);
            // shortcut: minimizes instead of hiding to a tray icon (no first-use balloon either); restored by bringing the window back
            win.minimize();
        }
        // osmium-only test crash: Ctrl + the key left of 1 held for 7 s panics (the crash window, as for a real crash); a centre
        // countdown shows from 2 s in, and letting go clears it
        let ctrl = win.is_key_down(Key::ControlLeft) || win.is_key_down(Key::ControlRight);
        match (
            global && ctrl && win.is_key_down(Key::Backquote) && osm_render::extras::enabled(),
            self.crash_hold.get(),
        ) {
            (false, Some((_, shown))) => {
                self.crash_hold.set(None);
                if shown > 0 {
                    self.notice.borrow_mut().clear(now)
                }
            }
            (true, None) => self.crash_hold.set(Some((now, 0))),
            (true, Some((t, shown))) => {
                let held = now - t;
                if held >= 7000.0 {
                    panic!("test crash: Ctrl + ` was held for 7 seconds")
                }
                let left = 7 - (held / 1000.0) as i32;
                if held >= 2000.0 && left != shown {
                    self.notice.borrow_mut().show(
                        &format!("osmium! will crash in {left}..."),
                        1100.0,
                        now,
                        cv.h as f32,
                    );
                    self.crash_hold.set(Some((t, left)));
                }
            }
            _ => {}
        }
        if let Some((v, away)) = self.boss.get() {
            let back = win.focused() && !win.minimized();
            if away && back {
                osm_audio::VOLUME[osm_audio::MASTER].store(v, Relaxed);
                self.boss.set(None)
            } else if !back {
                self.boss.set(Some((v, true)))
            }
        }
        // cursor ripples: one per new press of the drawn cursor since the last frame, on the game clock.
        // Off in Play with Cinema or while the Player's cursor is idle.
        let on = o.cfg.bool("CursorRipple", false)
            && !(play && (idle || self.mods.get() & osm_render::modselect::CINEMA != 0));
        if let Some((t, presses)) = cv.presses.take() {
            // a clock that jumped (another screen, a pause's live cursor, a seek) spawns nothing this frame
            if let Some(p) = self
                .ripple_clock
                .replace(Some(t))
                .filter(|&p| on && (0..=250).contains(&(t - p)))
            {
                self.ripples
                    .borrow_mut()
                    .extend(presses.into_iter().filter(|x| x.0 > p).map(|x| (now, x.1)));
            }
        }
        let mut rs = self.ripples.borrow_mut();
        rs.retain(|r| now - r.0 < 700.0);
        if !rs.is_empty() {
            // GameBase layer: over the screen, under the overlays drawn below, and under the
            // cursor, except while watching in Play, where the cursor layers come first
            let cursor = if play && watching {
                vec![]
            } else {
                cv.cmds.split_off(cv.cursor.unwrap_or(cv.cmds.len()))
            };
            osm_render::skinned::draw_ripples(&mut cv, &self.sprites(), &rs, now);
            cv.cursor = Some(cv.cmds.len());
            cv.cmds.extend(cursor);
        }
        drop(rs);
        // watching in Play (replay / Auto): stable draws the trail and cursor right after the screen, under every overlay below
        if play && watching {
            cv.cursor = None
        }
        // (NXUI: the mods panel closing as its "+" opens Options slides down under it)
        let mods_under =
            osm_render::extras::nxui::on() && o.is_open() && !self.mod_select.borrow().active();
        if mods_under {
            self.mod_select
                .borrow_mut()
                .draw(&mut cv, now, o.strings(), self.mods.get())
        }
        o.draw(&mut cv, now);
        {
            let cursor = cv.cursor.map(|c| cv.cmds.split_off(c));
            self.dl_panel
                .borrow_mut()
                .draw(&mut cv, now, self.playing.get());
            // the chat (stable draws it after osu!direct and the overlay layer, before the dialogs)
            if !osm_render::bancho::offline() {
                self.chat.borrow_mut().draw(&mut cv, now, &o.cfg)
            }
            if let Some(c) = cursor {
                cv.cursor = Some(cv.cmds.len());
                cv.cmds.extend(c)
            }
        }
        {
            let mut ip = self.intro_pick.borrow_mut();
            if ip.0.active() {
                let cursor = cv.cursor.map(|c| cv.cmds.split_off(c));
                ip.0.draw(&mut cv, now);
                if let Some(c) = cursor {
                    cv.cursor = Some(cv.cmds.len());
                    cv.cmds.extend(c)
                }
            }
        }
        self.keybinds.borrow_mut().draw(&mut cv, now, &o);
        self.mania_layout.borrow_mut().draw(&mut cv, now);
        if !mods_under {
            self.mod_select
                .borrow_mut()
                .draw(&mut cv, now, o.strings(), self.mods.get())
        }
        drop(o);
        self.collections.borrow_mut().draw(&mut cv, now);
        self.account.borrow_mut().draw(&mut cv, now);
        self.dialogs
            .borrow_mut()
            .draw(&mut cv, now, &mut |cv, id, a| {
                self.chat.borrow_mut().draw_profile_panel(cv, id, now, a)
            });
        {
            // the channel list is a dialog: over everything, under the cursor
            let cursor = cv.cursor.map(|c| cv.cmds.split_off(c));
            self.chat.borrow_mut().draw_modal(&mut cv, now);
            if let Some(c) = cursor {
                cv.cursor = Some(cv.cmds.len());
                cv.cmds.extend(c)
            }
        }
        // the volume control is under the notifications, the FPS counter and the status box
        self.vol.borrow_mut().draw(&mut cv, now);
        self.notes.borrow_mut().draw(&mut cv, now);
        self.notice.borrow_mut().draw(&mut cv, now);
        // drawn right after the notice overlay
        {
            let (rate, refresh, slow) = self.frame_rate(win);
            let mut fps = self.fps.borrow_mut();
            fps.frame(
                now,
                rate,
                refresh,
                slow,
                self.opts.borrow().cfg.bool("FpsCounter", false),
            );
            // the chat's bottom buttons and its scrollbar push it up / left
            fps.set_offsets(self.chat.borrow().fps_offsets(), now);
            fps.draw(&mut cv, now);
        }
        // the connection status box: its layer fades in only while input is handled and no play runs (the welcome sequence and the
        // exit fade it out), by 0.01 per update
        self.online.borrow_mut().draw(
            &mut cv,
            now,
            play && self.playing.get(),
            self.no_input.get() || exiting,
            self.frame_rate(win).0,
        );
        // the Triangles intro's flash: over all of the above, under the cursor
        super::lazer_intro::draw_flash(&mut cv, now);
        // after the cursor
        self.tip
            .borrow_mut()
            .draw(&mut cv, now, win.get_mouse_pos());
        // transition overlay: per 60 fps frame, out +10 up to 100 (then the screen changes), in −4 down to 0;
        // drawn black at alpha level/100 over everything
        let (mut v, mut st, last) = self.fade.get();
        // a screen setup change (Fullscreen, Letterboxing, the resolution) is deferred: `ChangeMode(current mode)` fades out, the
        // resize runs at the switch, then the screen fades back in. Here the screen is kept instead of re-created. During a screen's own
        // fade-out the resize waits for its end. A letterbox position change alone moves the game at once.
        let want = self.want_setup(win, now);
        if let Some(a) = self
            .display
            .get()
            .filter(|a| a.display == want.display && a.game == want.game && a.at != want.at)
        {
            let _ = a;
            win.set_letterbox(want.letterbox.then_some((want.game, want.at)));
            self.display.set(Some(want));
        }
        let changed = self.display.get() != Some(want);
        if changed && matches!(st, Fade::Idle | Fade::In) {
            st = Fade::Out;
            self.leaving_play.set(false);
            self.resizing.set(true)
        }
        let f = if last.is_nan() {
            0.0
        } else {
            (now - last).clamp(0.0, 100.0) / (1000.0 / 60.0)
        };
        // music level: fading out −5 per *update* down to 10 (leaving gameplay −1 per update while over 50, not scaled by frame
        // time); fading in / idle +2 per 60 fps tick up to 100. Update rate with the default "Optimal"
        // limiter: min(960, 8·refresh) in play, max(that / 4, 2·refresh) elsewhere, i.e.
        // 480 / 120 per second at 60 Hz: the updates in this frame's time at the limiter's rate (unlimited: one per frame)
        let k = self.music_k.get();
        let ups = self.frame_rate(win).0;
        let updates = if ups.is_finite() {
            ups / 60.0 * f
        } else if last.is_nan() {
            0.0
        } else {
            1.0
        };
        self.music_k.set(match st {
            Fade::Out if self.leaving_play.get() => {
                if k > 50.0 {
                    (k - updates).max(50.0)
                } else {
                    k
                }
            }
            Fade::Out => (k - 5.0 * updates).max(10.0),
            Fade::In | Fade::Idle if k < self.music_cap.get() => (k + 2.0 * f).min(100.0),
            Fade::In | Fade::Idle => k,
            Fade::Done => k,
        });
        match st {
            Fade::In => {
                v = (v - 4.0 * f).max(-1.0);
                if v <= 0.0 {
                    st = Fade::Idle
                }
            }
            // Exit: 0.6 with the farewell voice (MenuVoice), 5 without
            Fade::Out => {
                v = (v + if self.exiting.get() {
                    if self.opts.borrow().cfg.bool("MenuVoice", true) {
                        0.6
                    } else {
                        5.0
                    }
                } else {
                    10.0
                } * f)
                    .min(100.0);
                if v >= 100.0 {
                    st = Fade::Done
                }
            }
            _ => {}
        }
        if self.exiting.get() {
            // stable keeps the music fade as a whole number
            self.music_k
                .set((100.0 * (1.0 - v.clamp(0.0, 100.0) / 100.0).powi(3)).floor());
            win.set_opacity((3.0 - 3.0 * v / 100.0).min(1.0));
        }
        // (not while quitting: the window would change just before it closes)
        if st == Fade::Done && changed && !self.exiting.get() {
            self.apply_setup(win, want)
        }
        if st == Fade::Done && self.resizing.replace(false) {
            (v, st) = (140.0, Fade::In)
        }
        self.fade.set((v, st, now));
        if v > 0.0 {
            cv.rect(
                0.0,
                0.0,
                cv.w as f32,
                cv.h as f32,
                [0.0; 3],
                (v.min(100.0) / 100.0) as f32,
                false,
            )
        }
        // with Shaders, a fade in progress also blurs the frame (the bloom renderer at 0.004, alpha = the level, also left in the shared
        // alpha); it takes over the renderer's settings for that frame, unless a running Player decided after it (`player_bloom`)
        let (shaders, softening) = {
            let o = self.opts.borrow();
            (
                o.cfg.bool("Shaders", false),
                o.cfg.bool("BloomSoftening", false),
            )
        };
        // BloomSoftening (with Shaders): every frame goes through the bloom shader at 0.004, alpha 0.15, before the frame's own passes,
        // which read the same unsoftened frame
        let soft = || osm_render::draw::Cmd::Bloom {
            mag: 0.004,
            alpha: 0.15,
            redtint: 0.0,
            additive: false,
        };
        if shaders && softening {
            cv.cmds.push(soft())
        }
        if (st != Fade::Idle || v > 0.0) && shaders && !self.player_bloom.get() {
            cv.cmds
                .retain(|c| !matches!(c, osm_render::draw::Cmd::Bloom { .. }));
            if softening {
                cv.cmds.push(soft())
            }
            self.bloom.take();
            let alpha = (v.clamp(0.0, 100.0) / 100.0) as f32;
            BLOOM_ALPHA.store(alpha.to_bits(), Relaxed);
            cv.cmds.push(osm_render::draw::Cmd::Bloom {
                mag: 0.004,
                alpha,
                redtint: 0.0,
                additive: false,
            });
        }
        if let Some((mag, alpha)) = self.bloom.take() {
            cv.cmds.push(osm_render::draw::Cmd::Bloom {
                mag,
                alpha,
                redtint: 0.0,
                additive: true,
            })
        }
        let pre = self.t0.elapsed().as_secs_f64() * 1000.0;
        // stable swaps without waiting for the display unless FrameSync is VSync, so its frames show at once (and tear)
        #[cfg(not(any(target_os = "wasi", target_os = "cafe")))]
        {
            win.tearing = self.opts.borrow().cfg.str("FrameSync") != Some("VSync");
        }
        let cmds = cv.cmds.len();
        match shot {
            Some(upload) => {
                let rgb = win.present_captured(&cv);
                self.save_screenshot(&rgb, cv.w, cv.h, upload, now)
            }
            None => win.present(cv),
        }
        // OSM_FRAME_STATS=1: on Linux each freeze as it happens (FREEZE lines, see `wayland::report_freeze`), and every 2 s, the average frame time split into the screen's own work (and the limiter's sleep), the overlays
        // added here, the GL submit and the swap. The Wii U has no environment: a `frame-stats.txt` in its app folder turns them on, and
        // they are added to that file.
        static STATS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        let stats_file = || osm_assets::local::app_dir().join("frame-stats.txt");
        let say = |line: String| {
            if cfg!(target_os = "cafe") {
                use std::io::Write;
                if let Ok(mut f) = std::fs::OpenOptions::new().append(true).open(stats_file()) {
                    let _ = writeln!(f, "{line}");
                }
            } else {
                eprintln!("{line}")
            }
        };
        if *STATS.get_or_init(|| {
            std::env::var_os("OSM_FRAME_STATS").is_some()
                || cfg!(target_os = "cafe") && stats_file().is_file()
        }) {
            // frames, window start, last frame's end, then sums: screen, overlays, GL submit, swap, draw commands
            thread_local! { static SUMS: std::cell::Cell<[f64; 8]> = const { std::cell::Cell::new([0.0; 8]) } }
            let end = self.t0.elapsed().as_secs_f64() * 1000.0;
            let mut p = SUMS.get();
            if p[2] > 0.0 {
                p[3] += now - p[2]
            }
            (p[0], p[2], p[4], p[5], p[6], p[7]) = (
                p[0] + 1.0,
                end,
                p[4] + pre - now,
                p[5] + win.prof.0,
                p[6] + win.prof.1,
                p[7] + cmds as f64,
            );
            #[cfg(target_os = "linux")]
            {
                win.track_frames = true;
            }
            if end - p[1] >= 2000.0 {
                let n = p[0];
                // Wayland: the frames that reached the screen, their swap → screen delay, and how they were shown
                #[cfg(target_os = "linux")]
                if let Some(s) = win.presented().filter(|s| s.frames > 0) {
                    let per_s = 1000.0 / (end - p[1]);
                    say(format!("  shown {:.0} of {:.0} frames/s | swap → screen {:.2} ms avg, {:.2} worst | at a vblank {:.0}/s, scanned out directly {:.0}/s", s.frames as f64 * per_s, (s.frames + s.dropped) as f64 * per_s, s.delay / s.frames as f64, s.worst, s.vsync as f64 * per_s, s.direct as f64 * per_s));
                }
                say(format!("{:?} {:.3} ms/frame ({:.0} fps) | screen {:.3} overlays {:.3} gl {:.3} swap {:.3} | {:.0} cmds", self.screen.get(), (end - p[1]) / n, n * 1000.0 / (end - p[1]), p[3] / n, p[4] / n, p[5] / n, p[6] / n, p[7] / n));
                p = [0.0, end, end, 0.0, 0.0, 0.0, 0.0, 0.0];
            }
            SUMS.set(p);
        }
        self.background_save(win, now);
    }

    /// stable's background save (`DataStoreUpdater`, checked every second): after 10 screen changes (2 when the game may run slowly:
    /// minimized or unfocused, not playing) and either 10 minutes since the last save or a minute without input, outside play and the
    /// import, the settings and osu!.db are written (scores and collections are written as they change).
    /// Song select holds the library (`Ctx::sets` is lent to it): the save is left `due` for it to run with its copy (`save_due`).
    pub(crate) fn background_save(&self, win: &Window, now: f64) {
        let mut b = self.bg_save.get();
        if self.screen.get() != b.screen {
            b.changes += 1;
            b.screen = self.screen.get()
        }
        let mouse = win.get_mouse_pos();
        if mouse != b.mouse
            || win.mouse_buttons() != 0
            || win.first_xna_pressed().is_some()
            || !win.edits().is_empty()
        {
            (b.input, b.mouse) = (now, mouse)
        }
        if b.last.is_nan() {
            (b.last, b.check) = (now, now)
        }
        if now - b.check >= 1000.0 {
            b.check = now;
            let slow = (win.minimized() || !win.focused()) && !self.playing.get();
            let busy =
                matches!(self.screen.get(), Screen::Play | Screen::Import) || self.exiting.get();
            if (now - b.last >= 600000.0 || now - b.input >= 60000.0)
                && b.changes >= if slow { 2 } else { 10 }
                && !busy
            {
                match self.sets.try_borrow() {
                    Ok(sets) => {
                        self.save_all(&sets);
                        (b.last, b.changes) = (now, 0)
                    }
                    Err(_) => b.due = true,
                }
            }
        }
        self.bg_save.set(b);
    }

    /// A background save left for song select: run it with song select's library.
    pub(crate) fn save_due(&self, lib: &[Vec<osm_render::select::Diff>]) {
        let mut b = self.bg_save.get();
        if !std::mem::take(&mut b.due) {
            return;
        }
        self.save_all(lib);
        (b.last, b.changes) = (self.t0.elapsed().as_secs_f64() * 1000.0, 0);
        self.bg_save.set(b);
    }

    /// The background save's writes: osu!.db from `lib`, then the settings.
    pub(crate) fn save_all(&self, lib: &[Vec<osm_render::select::Diff>]) {
        self.save_db(lib);
        if let Err(e) = self.opts.borrow_mut().save() {
            eprintln!("saving the cfg: {e}")
        }
    }

    /// The shutter, then `Screenshots/screenshotNNN.<format>`, a notification (clicking it opens the folder) and cfg `ScreenshotId`.
    /// Uploading (Shift) needs a login: it only says so, after writing the .jpg copy a PNG upload sends.
    pub(crate) fn save_screenshot(&self, rgb: &[u8], w: usize, h: usize, upload: bool, now: f64) {
        let (n, pan) = self.ui_voice("!shutter");
        if let Some(s) = self.bank.named(n) {
            self.ui_sfx.hits(vec![osm_audio::Hit {
                rate: 1.0,
                t: 0.0,
                s,
                vol: 1.0,
                pan,
            }])
        }
        let mut o = self.opts.borrow_mut();
        let format = match o
            .cfg
            .str("ScreenshotFormat")
            .map(str::to_lowercase)
            .as_deref()
        {
            Some("png") => "Png",
            Some("bmp") => "Bmp",
            _ => "Jpg",
        };
        let last = o
            .cfg
            .str("ScreenshotId")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        let dir = self.inst.join("Screenshots");
        let saved = (|| {
            let (path, id) = osm_render::screenshot::next_path(&dir, last, format);
            let data = osm_render::screenshot::encode(rgb, w, h, format == "Jpg")?;
            // the browser build downloads it instead (user request; numbered from ScreenshotId all the same, nothing kept in OPFS)
            #[cfg(target_os = "wasi")]
            osm_render::web::download(&path.file_name()?.to_string_lossy(), &data);
            #[cfg(not(target_os = "wasi"))]
            {
                std::fs::create_dir_all(&dir).ok()?;
                std::fs::write(&path, data).ok()?;
                if upload && format != "Jpg" {
                    std::fs::write(
                        path.with_extension("jpg"),
                        osm_render::screenshot::encode(rgb, w, h, true)?,
                    )
                    .ok()?;
                }
            }
            if upload {
                self.notes.borrow_mut().show_default(
                    &o.l("Screenshot_LoginRequired"),
                    now,
                    h as f32,
                )
            }
            Some((path, id))
        })();
        let mut notes = self.notes.borrow_mut();
        match saved {
            Some((path, id)) => {
                o.cfg.set("ScreenshotId", id.to_string());
                // (browser: downloaded, there's no folder to open)
                #[cfg(target_os = "wasi")]
                notes.show(
                    &format!(
                        "Downloaded screenshot {}",
                        path.file_name().unwrap_or_default().to_string_lossy()
                    ),
                    [138, 43, 226],
                    6000.0,
                    None,
                    now,
                    h as f32,
                );
                #[cfg(not(target_os = "wasi"))]
                {
                    let p = path.display().to_string();
                    notes.show(
                        &format!("Saved screenshot to {p}"),
                        [138, 43, 226],
                        6000.0,
                        Some(format!("file:{p}")),
                        now,
                        h as f32,
                    )
                }
            }
            None => notes.show(
                "Screnshot capture failed!",
                [255, 0, 0],
                3000.0,
                None,
                now,
                h as f32,
            ),
        }
    }
}

/// The background save: last save, last check, last input (ms on `Ctx::t0`), the mouse then, screen changes since the save, the screen.
#[derive(Clone, Copy)]
pub(crate) struct BgSave {
    pub(crate) last: f64,
    pub(crate) check: f64,
    pub(crate) input: f64,
    pub(crate) mouse: (f32, f32),
    pub(crate) changes: u32,
    pub(crate) screen: Screen,
    /// left for song select to run
    pub(crate) due: bool,
}

/// stable's frame limiter: each frame sleeps whole ms up to the frame period, carrying the sub-ms remainder and the
/// oversleep into the next frame's sleep; a late frame starts the next period from its overshoot.
#[derive(Default)]
pub(crate) struct Limiter {
    last: f64,
    err: f64,
}

impl Limiter {
    pub(crate) fn wait(&mut self, t0: Instant, period: f64) {
        let ms = || t0.elapsed().as_secs_f64() * 1000.0;
        let mut now = ms();
        if period > 0.0 && period.is_finite() {
            if now - self.last < period {
                let rest = period - (now - self.last);
                let mut sleep = rest.floor();
                self.err += rest - sleep;
                let carry = self.err.round().max(-sleep);
                self.err -= carry;
                sleep += carry;
                if sleep > 0.0 {
                    std::thread::sleep(Duration::from_millis(sleep as u64))
                }
                let after = ms();
                self.err += sleep - (after - now);
                now = after;
            } else {
                self.err = -(now - self.last - period)
            }
        }
        self.last = now;
    }

    /// ms until `due` turns true (≤ 0: due now; 0 when unlimited).
    pub(crate) fn until_due(&self, now: f64, period: f64) -> f64 {
        if period > 0.0 && period.is_finite() {
            self.last + period - self.err - now
        } else {
            0.0
        }
    }

    /// `wait` for a loop that can't sleep a whole frame: due once the period (less the carried error) has passed since the last frame.
    pub(crate) fn due(&mut self, now: f64, period: f64) -> bool {
        if !(period > 0.0 && period.is_finite()) {
            self.last = now;
            return true;
        }
        let late = now - self.last - (period - self.err);
        if late < 0.0 {
            return false;
        }
        // the overshoot shortens the next period, but never by more than one
        self.err = late.min(period);
        self.last = now;
        true
    }
}

#[cfg(test)]
mod limiter_tests {
    use super::Limiter;

    #[test]
    fn due_paces_at_the_period_on_a_1ms_loop() {
        let mut l = Limiter::default();
        let frames = (0..10_000)
            .filter(|&t| l.due(t as f64, 1000.0 / 480.0))
            .count();
        // 10 s at 480 frames/s
        assert!((4790..=4810).contains(&frames), "{frames}");
        let mut l = Limiter::default();
        assert!((119..=120).contains(
            &(0..=1000)
                .filter(|&t| l.due(t as f64, 1000.0 / 120.0))
                .count()
        ));
    }
}
