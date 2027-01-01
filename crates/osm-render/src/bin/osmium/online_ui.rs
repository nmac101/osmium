use super::*;

impl Ctx<'_> {
    /// stable's `ShowResponseDialog` for an online map: the beatmap dialog, its large thumbnail and its preview (from the start).
    pub(crate) fn respond_online(&self, now: f64, m: osm_render::direct::OnlineMap) {
        let set = m.set_id;
        self.stop_preview();
        self.dl_panel.borrow_mut().respond(
            now,
            m,
            self.have_set(set),
            self.row_dls.borrow().contains(&set),
        );
        let tx = self.pickup.0.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Pickup::BigThumb(
                set,
                http_get(&format!(
                    "{}/thumb/{set}l.jpg",
                    osm_render::bancho::web("b")
                ))
                .and_then(|b| osm_assets::decode_jpeg(&b)),
            ));
        });
        let tx = self.pickup.0.clone();
        std::thread::spawn(move || {
            let path = http_get(&format!(
                "{}/preview/{set}.mp3",
                osm_render::bancho::web("b")
            ))
            .and_then(|b| {
                let p = osm_assets::temp_dir().join(format!("osmium-preview-{set}.mp3"));
                std::fs::write(&p, b).ok().map(|_| p)
            });
            let _ = tx.send(Pickup::Preview(set, path));
        });
    }

    /// stable's `OsuDirect.HandlePickup(checksum)`: a supporter's server is asked for the map (`osu-search-set.php`, "Looking up
    /// beatmap..."), and what it finds opens the beatmap dialog; nothing found, or not a supporter: "ScoreManager_DontHaveBeatmap".
    pub(crate) fn pickup_lookup(&self, md5: &str, now: f64, h: f32) {
        // (an empty checksum is never looked up, and nothing is said)
        if md5.is_empty() && osm_render::bancho::supporter() {
            return;
        }
        self.pickup_query(&format!("c={md5}"), now, h)
    }

    /// The same lookup by beatmap id (match setup's missing map).
    pub(crate) fn pickup_beatmap(&self, id: i32, now: f64, h: f32) {
        self.pickup_query(&format!("b={id}"), now, h)
    }

    /// A clicked link, shown in the beatmap dialog if it is a beatmap's (false: not handled, open it). `chat`: from the chat, where
    /// stable does it for supporters; osmium does it for everyone, wherever the link is (`beatmap_links`).
    /// shortcut: stable's chat also looks up forum topic / post links and, in song select, selects a map you have; port them for LEGACY=1
    pub(crate) fn beatmap_link(
        &self,
        url: &str,
        chat: bool,
        o: &Options,
        now: f64,
        h: f32,
    ) -> bool {
        use osm_render::extras::beatmap_links;
        let all = beatmap_links::on(&o.cfg);
        if !all && !(chat && osm_render::bancho::supporter()) {
            return false;
        }
        let server = osm_render::bancho::server().unwrap_or("ppy.sh");
        let Some((kind, id)) = beatmap_links::parse(url, server, !all) else {
            return false;
        };
        let miss = if all {
            Miss::Open(url.to_string())
        } else {
            Miss::Say("ChatEngine_CouldntFindThisBeatmap")
        };
        self.pickup_send(&format!("{kind}={id}"), miss, o, now, h);
        true
    }

    fn pickup_query(&self, query: &str, now: f64, h: f32) {
        let supporter = osm_render::bancho::supporter();
        if !supporter {
            let s = self.opts.borrow().l("ScoreManager_DontHaveBeatmap");
            self.notes.borrow_mut().show_default(&s, now, h);
            return;
        }
        self.pickup_send(
            query,
            Miss::Say("ScoreManager_DontHaveBeatmap"),
            &self.opts.borrow(),
            now,
            h,
        )
    }

    /// Ask for the map: the mirror (if one is set, as osu!direct's downloads), then the bancho server.
    fn pickup_send(&self, query: &str, miss: Miss, o: &Options, now: f64, h: f32) {
        self.notice
            .borrow_mut()
            .show("Looking up beatmap...", 1000.0, now, h);
        let mirror = osm_render::direct::mirror().map(|m| format!("{}?{query}", m.lookup));
        let own = osm_render::bancho::server().map(|_| {
            format!(
                "{}/web/osu-search-set.php?u={}&h={}&{query}",
                osm_render::bancho::web("osu"),
                osm_render::leaderboard::url_encode(o.cfg.str("Username").unwrap_or("")),
                o.password.clone().unwrap_or_default()
            )
        });
        let beatmap_id = query
            .strip_prefix("b=")
            .and_then(|b| b.parse().ok())
            .unwrap_or(0);
        let tx = self.pickup.0.clone();
        std::thread::spawn(move || {
            let text = |b: Option<Vec<u8>>| b.and_then(|b| String::from_utf8(b).ok());
            let parse = |b: &String| osm_render::direct::OnlineMap::parse(b);
            let mut body = String::new();
            let found = mirror
                .and_then(|u| parse(&text(http_get(&u))?))
                .or_else(|| {
                    body = text(osu_get(&own?)).unwrap_or_default();
                    parse(&body)
                });
            let _ = tx.send(match found {
                Some(m) => Pickup::Found(osm_render::direct::OnlineMap { beatmap_id, ..m }),
                // an answer that doesn't parse throws in stable's callback: neither the dialog nor the notice
                None if !body.is_empty() && matches!(miss, Miss::Say(_)) => return,
                None => Pickup::Missing(miss),
            });
        });
    }

    /// This frame's pickup messages (every screen, from `volume`).
    pub(crate) fn pickups(&self, win: &Window, now: f64) {
        let h = win.get_size().1 as f32;
        for p in self.pickup.1.try_iter().collect::<Vec<_>>() {
            match p {
                Pickup::Found(m) => {
                    // (osmium's: the panel would be under an extended chat)
                    if osm_render::extras::beatmap_links::on(&self.opts.borrow().cfg) {
                        self.chat.borrow_mut().shrink = true
                    }
                    self.respond_online(now, m)
                }
                Pickup::Missing(Miss::Say(key)) => {
                    let s = self.opts.borrow().l(key);
                    self.notes.borrow_mut().show_default(&s, now, h)
                }
                Pickup::Missing(Miss::Open(url)) => open_url(&url),
                Pickup::BigThumb(set, img) => {
                    let pv = self
                        .preview_audio
                        .borrow()
                        .as_ref()
                        .is_some_and(|p| p.0 == set);
                    self.dl_panel.borrow_mut().response_thumb(now, set, img, pv)
                }
                // the preview plays while its dialog is still up
                Pickup::Preview(set, Some(path)) => {
                    if self.dl_panel.borrow().responding() == Some(set) {
                        if let Some(m) = osm_audio::Music::open(&path) {
                            let len = m.len_ms();
                            self.start_preview(set, m, 0.0, len, false);
                            self.dl_panel.borrow_mut().preview_started(now, set)
                        }
                    }
                }
                Pickup::Preview(_, None) => {}
            }
        }
    }

    /// One frame of the chat: its keys (F8 / F9 and typing while it shows), its mouse, and its requests. Returns (keys taken, mouse
    /// taken, wheel taken, cursor over the chat's background, tooltip). `blocked`: a dialog has the input; `to_volume`: the wheel is the volume's.
    pub(crate) fn chat_frame(
        &self,
        win: &Window,
        now: f64,
        mouse: (f32, f32),
        blocked: bool,
        to_volume: bool,
        o: &mut Options,
        pitched: &dyn Fn(&str, f32),
    ) -> (bool, bool, bool, bool, Option<String>) {
        use osm_render::chat::{Keys, Screen as CS};
        // offline there is no chat: F8 / F9 do nothing
        if osm_render::bancho::offline() {
            return (false, false, false, false, None);
        }
        let p = |k: Key| !blocked && win.is_key_pressed(k);
        let held = |a: Key, b: Key| win.is_key_down(a) || win.is_key_down(b);
        let rep = |k: Key| !blocked && (win.is_key_pressed(k) || win.key_repeats(k) > 0);
        let digits = [
            Key::Digit0,
            Key::Digit1,
            Key::Digit2,
            Key::Digit3,
            Key::Digit4,
            Key::Digit5,
            Key::Digit6,
            Key::Digit7,
            Key::Digit8,
            Key::Digit9,
        ]
        .map(p);
        // (`blocked` covers the key bindings and mania layout dialogs too: they're borrowed by the caller)
        let keys = Keys {
            toggle: !blocked && win.is_xna_pressed(o.binds.key(osm_render::bindings::TOGGLE_CHAT)),
            extended: !blocked
                && win.is_xna_pressed(o.binds.key(osm_render::bindings::TOGGLE_EXTENDED_CHAT)),
            enter: p(Key::Enter) || p(Key::NumpadEnter),
            escape: p(Key::Escape),
            tab: p(Key::Tab),
            up: rep(Key::ArrowUp),
            down: rep(Key::ArrowDown),
            page_up: p(Key::PageUp),
            page_down: p(Key::PageDown),
            left: p(Key::ArrowLeft),
            right: p(Key::ArrowRight),
            w: p(Key::KeyW),
            n: p(Key::KeyN),
            p: p(Key::KeyP),
            digits,
            ctrl: held(Key::ControlLeft, Key::ControlRight),
            shift: held(Key::ShiftLeft, Key::ShiftRight),
            alt: held(Key::AltLeft, Key::AltRight),
            page_repeat: if blocked {
                (0, 0)
            } else {
                (win.key_repeats(Key::PageUp), win.key_repeats(Key::PageDown))
            },
        };
        let screen = match self.screen.get() {
            Screen::Menu => CS::Menu {
                idle: self.menu_idle.get(),
            },
            Screen::Play => {
                let (_, watching) = self.ripple_play.get();
                let (skippable, paused) = self.chat_play.get();
                CS::Play {
                    playing: self.playing.get(),
                    paused,
                    skippable,
                    watching,
                    cinema: self.mods.get() & osm_render::modselect::CINEMA != 0,
                }
            }
            Screen::Rank => CS::Rank,
            Screen::Direct => CS::Direct,
            Screen::Import => CS::Import,
            Screen::Multi => CS::Multi,
            _ => CS::Other,
        };
        let (me, me_id) = osm_render::bancho::ME
            .read()
            .unwrap()
            .as_ref()
            .map_or((String::new(), 0), |m| (m.name.clone(), m.id));
        let connected = self.online.borrow().connected;
        if win.mouse_buttons() != 0 || !win.edits().is_empty() || win.first_xna_pressed().is_some()
        {
            self.last_input.set(now)
        }
        let ci = osm_render::chat::In {
            mouse,
            buttons: if blocked { 0 } else { win.mouse_buttons() },
            wheel: if blocked || to_volume {
                0.0
            } else {
                win.wheel()
            },
            edits: if blocked { &[] } else { win.edits() },
            keys,
            size: win.get_size(),
            connected,
            logged_in: o.has_login(),
            me: &me,
            me_id,
            screen,
            dialog: blocked || self.dialogs.borrow().active(),
            options_open: o.is_open(),
            active: win.focused(),
            idle_ms: now - self.last_input.get(),
            mouse_taken: blocked,
        };
        self.chat.borrow_mut().in_match = self.multi.borrow().current.is_some();
        let f = self.chat.borrow_mut().update(now, &ci, &mut o.cfg);
        self.online
            .borrow()
            .net
            .set_chat_open(self.chat.borrow().visible());
        self.online
            .borrow()
            .net
            .set_in_play(self.screen.get() == Screen::Play);
        for n in &f.sounds {
            if *n != "click-short" || self.ui_sound() {
                pitched(n, 1.0)
            }
        }
        self.chat_out(f.out, win, now, o);
        (
            f.keys_taken,
            f.mouse_taken,
            f.wheel_taken,
            f.in_bounds,
            f.tooltip,
        )
    }

    /// The chat's requests.
    pub(crate) fn chat_out(
        &self,
        outs: Vec<osm_render::chat::Out>,
        win: &Window,
        now: f64,
        o: &mut Options,
    ) {
        use osm_render::chat::Out;
        let h = win.get_size().1 as f32;
        for x in outs {
            let ui = self.online.borrow();
            match x {
                Out::Packet(id, p) => ui.net.send(online::Cmd::Packet(id, p)),
                Out::Presence(ids) => ui.net.send(online::Cmd::Presence(ids)),
                Out::PresenceAll => ui.net.send(online::Cmd::PresenceAll),
                Out::Avatar(id) => ui.net.send(online::Cmd::Avatar(id)),
                Out::Notify {
                    text,
                    colour,
                    ms,
                    click,
                } => {
                    let action = click.map(|c| {
                        if c.starts_with("file:") {
                            c
                        } else {
                            format!("chatclick:{c}")
                        }
                    });
                    self.notes
                        .borrow_mut()
                        .show(&text, colour, ms, action, now, h)
                }
                Out::Massive(t, ms) => self.notice.borrow_mut().show(&t, ms, now, h),
                Out::Url(u) => {
                    drop(ui);
                    if !self.beatmap_link(&u, true, o, now, h) {
                        open_url(&u)
                    }
                }
                Out::Profile(id, extras) => {
                    drop(ui);
                    self.profile_for(id, extras, o)
                }
                Out::JoinGame(id, pw) => {
                    drop(ui);
                    self.join_game(&id, &pw, h)
                }
                Out::ShowLogin => o.open_login(now),
                Out::CloseOptions => {
                    if o.is_open() {
                        o.set_open(false, now)
                    }
                }
                Out::MarkRead(c) => {
                    let url = format!(
                        "{}/web/osu-markasread.php?u={}&h={}&channel={}",
                        osm_render::bancho::web("osu"),
                        o.cfg.str("Username").unwrap_or(""),
                        o.password.clone().unwrap_or_default(),
                        c.replace('#', "%23")
                    );
                    std::thread::spawn(move || {
                        let _ = http_get(&url);
                    });
                }
                // shortcut: the window doesn't flash (no taskbar attention request); the sound plays
                Out::Flash => {
                    if o.cfg.bool("ChatAudibleHighlight", true) {
                        if let Some(s) = self.bank.named("match-start") {
                            self.ui_sfx.hits(vec![osm_audio::Hit {
                                rate: 1.0,
                                t: 0.0,
                                s,
                                vol: 1.0,
                                pan: 0.0,
                            }])
                        }
                    }
                }
            }
        }
    }

    /// A user's profile dialog (stable's `UserProfile`): your own is the user panel's; others: View Profile, Start Chat, Add / Cancel
    /// Friend, Ignore / Unignore (`extras`: opened from a name in the chat, not a user panel), Close; the user's panel at the top.
    pub(crate) fn profile_for(&self, id: i32, extras: bool, o: &mut Options) {
        use osm_render::dialog::*;
        let me = osm_render::bancho::ME
            .read()
            .unwrap()
            .as_ref()
            .map_or(0, |m| m.id);
        if id == me {
            return self.user_panel_with(self.screen.get() == Screen::Menu, o);
        }
        let chat = self.chat.borrow();
        let Some(u) = chat.users.get(&id) else { return };
        self.profile_user.set(id);
        // shortcut: no Start / Stop Spectating (spectating isn't ported), no Report User (its dialog isn't)
        let mut d = Dialog::new("")
            .with_panel(id)
            .overlay()
            .opt(
                o.l("UserProfile_ViewProfile"),
                [58, 110, 165],
                Some("uprof-view"),
            )
            .opt(
                o.l("UserProfile_StartChat"),
                [147, 112, 219],
                Some("uprof-chat"),
            );
        // in a match: Invite to Game (yellow)
        if u.is_osu && self.multi.borrow().current.is_some() {
            d = d.opt(
                o.l("UserProfile_Invitetogame"),
                [255, 255, 0],
                Some("uprof-invite"),
            )
        }
        d = d.opt(
            o.l(if u.friend {
                "UserProfile_CancelFriendship"
            } else {
                "UserProfile_AddFriend"
            }),
            [255, 192, 203],
            Some("uprof-friend"),
        );
        if extras && id > 0 {
            d = d.opt(
                o.l(if chat.ignored(&u.name) {
                    "UserProfile_UnignoreUser"
                } else {
                    "UserProfile_IgnoreUser"
                }),
                [128, 128, 128],
                Some("uprof-ignore"),
            )
        }
        d = d.opt(o.l("General_Close"), [169, 169, 169], None);
        drop(chat);
        self.dialogs.borrow_mut().show(d);
    }

    /// Options' "Create an account": with a name in osu!.db, first stable's one-account-per-person warning.
    pub(crate) fn create_account_pressed(&self, now: f64) {
        use osm_render::dialog::{Dialog, ORANGE_RED, YELLOW_GREEN};
        let name = &self.last_username;
        if name.is_empty() {
            return self.account.borrow_mut().show(now);
        }
        let img = self
            .builtin
            .iter()
            .find_map(|r| r.image("dontmulti@2x"))
            .map(|i| (i, 2.0))
            .or_else(|| {
                self.builtin
                    .iter()
                    .find_map(|r| r.image("dontmulti"))
                    .map(|i| (i, 1.0))
            });
        let d = Dialog::new(format!("Are you {name}? osu! has a policy of one account per person!\n\nPlease be aware that creating more than one account per person may result in permanent deactivation of all accounts."));
        let d = match img {
            Some((i, sc)) => d.with_image(Arc::new(i), sc),
            None => d,
        };
        self.dialogs.borrow_mut().show(
            d.buttons_at(260.0)
                .opt(
                    format!("I am not {name}"),
                    ORANGE_RED,
                    Some("account-create"),
                )
                .opt(
                    "I've forgotten my password!",
                    [147, 112, 219],
                    Some("account-reset"),
                )
                .opt("I will use my existing account", YELLOW_GREEN, None),
        );
    }

    /// The account creation dialog's frame: its input while open, its requests (sent on a thread) and their replies. Returns whether it
    /// is open (it takes all input then).
    pub(crate) fn account_frame(
        &self,
        win: &Window,
        now: f64,
        mouse: (f32, f32),
        buttons: i32,
        pitched: &dyn Fn(&str, f32),
        o: &mut Options,
    ) -> bool {
        use osm_render::account::{Event, In, Reply};
        let mut ad = self.account.borrow_mut();
        while let Ok((id, check, [user, email, pass], reply)) = self.account_replies.1.try_recv() {
            ad.finish(id, check, &user, &email, &pass, reply, now)
        }
        ad.tick(now);
        let open = ad.active();
        if open {
            let digit = [Key::Digit1, Key::Digit2]
                .iter()
                .position(|&k| win.is_key_pressed(k))
                .map(|d| d + 1);
            let i = In {
                mouse,
                buttons,
                edits: win.edits(),
                enter: win.is_key_pressed(Key::Enter) || win.is_key_pressed(Key::NumpadEnter),
                escape: win.is_key_pressed(Key::Escape),
                tab: win.is_key_pressed(Key::Tab),
                digit,
            };
            for n in ad.update(now, &i, win.get_size()) {
                if n != "click-short" || self.ui_sound() {
                    pitched(n, 1.0)
                }
            }
        }
        let h = win.get_size().1 as f32;
        for e in ad.take_events() {
            match e {
                Event::Request {
                    id,
                    check,
                    username,
                    email,
                    password,
                } => {
                    let tx = self.account_replies.0.clone();
                    // shortcut: like signing in, nothing goes to the official server; without a custom one the request isn't sent
                    if osm_render::bancho::server().is_none() || cfg!(target_os = "wasi") {
                        if !check {
                            self.notes.borrow_mut().show("No Bancho server is set. Start osmium with --devserver <domain> (or OSMIUM_SERVER=<domain>) to create an account.", [255, 0, 0], 10000.0, None, now, h)
                        }
                        let _ = tx.send((id, check, [username, email, password], Reply::NotSent));
                        continue;
                    }
                    std::thread::spawn(move || {
                        let r = register(&username, &email, &password, check);
                        let _ = tx.send((id, check, [username, email, password], r));
                    });
                }
                Event::Massive(t, ms) => self.notice.borrow_mut().show(&t, ms, now, h),
                Event::ClearMassive => self.notice.borrow_mut().clear(now),
                Event::Notify(t) => self.notes.borrow_mut().show_default(&t, now, h),
                Event::OpenUrl(u) => open_url(&u),
                Event::Login(user, pass) => o.login_with(user, pass),
            }
        }
        open
    }

    /// Sign in (stable's bancho connect): with the saved login at start-up (`typed` None) or the one just typed in the options; the
    /// options show the spinner meanwhile. Without a server: a notification says how to set one, and the password is dropped.
    pub(crate) fn sign_in(&self, typed: Option<(String, String)>, h: f32) {
        let mut o = self.opts.borrow_mut();
        if !o.has_login() {
            return;
        }
        let ui = self.online.borrow();
        if !ui.net.enabled() {
            if typed.is_some() {
                o.password = None;
                let now = self.t0.elapsed().as_secs_f64() * 1000.0;
                self.notes.borrow_mut().show("No Bancho server is set. Start osmium with --devserver <domain> (or OSMIUM_SERVER=<domain>) to sign in.", [255, 0, 0], 10000.0, None, now, h);
            }
            return;
        }
        let (user, pass_md5) = (
            o.cfg.str("Username").unwrap_or("").to_string(),
            o.password.clone().unwrap_or_default(),
        );
        ui.net.send(online::Cmd::Login {
            user,
            pass_md5,
            city: o.cfg.bool("DisplayCityLocation", false),
            block_pms: o.cfg.bool("BlockNonFriendPM", false),
        });
        // stable's OptionSpinner: one of the first four default colours
        const COLOURS: [[u8; 3]; 4] = [[255, 192, 0], [0, 202, 0], [18, 124, 255], [242, 24, 57]];
        o.set_login(options::Login::Connecting(
            COLOURS[rng().next_range(0, 4) as usize],
        ));
    }

    /// Per frame: the connection's events (status box, notifications, the signed-in user), a sign-in typed in the options, input
    /// activity (idle time / AFK) and the user's status for the server.
    pub(crate) fn poll_online(&self, win: &Window, mode: volume::Mode) {
        use osm_render::bancho;
        let (now, h) = (
            self.t0.elapsed().as_secs_f64() * 1000.0,
            win.get_size().1 as f32,
        );
        // an account picked in the options: reconnect to its server, signing in with its saved login (or the one just typed)
        let changed = self.opts.borrow_mut().take_server_change();
        if changed {
            let mut ui = self.online.borrow_mut();
            ui.net.restart(&online::id_dir(self.inst));
            ui.connected = false;
            ui.overlay.set_visible(false, now);
            bancho::update_me(|m| *m = None);
            self.chat
                .borrow_mut()
                .disconnected(&mut self.opts.borrow_mut().cfg, now);
        }
        if let Some(t) = self.opts.borrow_mut().take_notice() {
            self.notes.borrow_mut().show_default(&t, now, h)
        }
        let typed = self.opts.borrow_mut().take_login();
        if typed.is_some() || changed {
            self.sign_in(typed, h)
        }
        let mut ui = self.online.borrow_mut();
        if !ui.net.enabled() {
            return;
        }
        let mouse = win.get_mouse_pos();
        if mouse != ui.mouse
            || win.mouse_buttons() != 0
            || !win.edits().is_empty()
            || win.first_xna_pressed().is_some()
        {
            ui.net.activity()
        }
        ui.mouse = mouse;
        let me_id = bancho::ME.read().unwrap().as_ref().map(|m| m.id);
        let mut multi_fx = vec![];
        for e in ui.net.poll() {
            // avatars go to the users list (where profile dialogs draw them from); yours also to the user panel below
            let e = match e {
                online::Event::Avatar(id, img) if Some(id) != me_id => {
                    self.chat.borrow_mut().avatar(id, img);
                    continue;
                }
                online::Event::Avatar(id, img) => {
                    self.chat.borrow_mut().avatar(
                        id,
                        osm_assets::Image {
                            w: img.w,
                            h: img.h,
                            rgba: img.rgba.clone(),
                        },
                    );
                    online::Event::Avatar(id, img)
                }
                e => e,
            };
            let mut o = self.opts.borrow_mut();
            // the chat sees the users, messages and channels
            {
                let mut chat = self.chat.borrow_mut();
                match &e {
                    online::Event::Chat(p, delay) => chat.incoming(p.clone(), *delay, now),
                    online::Event::Presence(p) => chat.presence(p.clone(), &o.cfg, now),
                    online::Event::Stats(st) => chat.stats(st.clone(), now),
                    online::Event::Connecting => chat.connecting(),
                    online::Event::Disconnected | online::Event::LoginRefused => {
                        ui.connected = false;
                        chat.disconnected(&mut o.cfg, now)
                    }
                    online::Event::LoggedIn(_) => ui.connected = true,
                    _ => {}
                }
            }
            let text = |t: online::Text| match t {
                online::Text::Key(k) => o.l(k),
                online::Text::Lit(s) => s,
            };
            match e {
                online::Event::StatusText(t) => {
                    let t = text(t);
                    ui.overlay.set_text(&t, now)
                }
                online::Event::StatusHidden => ui.overlay.set_visible(false, now),
                online::Event::Failing(f) => ui.overlay.set_failing(f, now),
                online::Event::Notify {
                    text: t,
                    colour,
                    ms,
                    url,
                } => {
                    let t = text(t);
                    self.notes.borrow_mut().show(
                        &t,
                        colour,
                        ms,
                        url.map(|u| format!("url:{u}")),
                        now,
                        h,
                    )
                }
                online::Event::LoggedIn(id) => {
                    let name = o.cfg.str("Username").unwrap_or("").to_string();
                    bancho::update_me(|m| {
                        *m = Some(bancho::Me {
                            id,
                            name: name.clone(),
                            flash: Some(Instant::now()),
                            ..Default::default()
                        })
                    });
                    o.set_login(options::Login::SignedIn(name));
                    o.login_done(now);
                    // the user panel's stats (`User.Refresh`)
                    ui.net.send(online::Cmd::RequestStats);
                }
                online::Event::LoginRefused => {
                    o.password = None;
                    bancho::update_me(|m| *m = None);
                    o.set_login(options::Login::Form);
                    o.focus_password(now);
                }
                online::Event::Disconnected => {
                    self.multi.borrow_mut().disconnected();
                    let l = if o.has_login() {
                        options::Login::Connecting([255, 192, 0])
                    } else {
                        bancho::update_me(|m| *m = None);
                        options::Login::Form
                    };
                    o.set_login(l);
                }
                online::Event::Presence(p) if Some(p.user_id) == me_id => {
                    o.cfg.set("Username", p.name.clone());
                    let new_country = bancho::ME
                        .read()
                        .unwrap()
                        .as_ref()
                        .is_some_and(|m| m.country != Some(p.country));
                    bancho::update_me(|m| {
                        if let Some(m) = m {
                            m.name = p.name;
                            m.country = Some(p.country);
                            m.receive_presence(p.rank)
                        }
                    });
                    // the skin layouts' `PlayerFlag`
                    if new_country {
                        ui.net.send(online::Cmd::Flag(
                            bancho::COUNTRY_CODES
                                .get(p.country as usize)
                                .copied()
                                .unwrap_or("__")
                                .into(),
                        ))
                    }
                }
                online::Event::Privileges(p) => {
                    bancho::update_me(|m| {
                        if let Some(m) = m {
                            m.privileges = p
                        }
                    });
                    bancho::PERMISSION_EVENTS.fetch_add(1, Relaxed);
                }
                online::Event::Stats(s) if Some(s.user_id) == me_id => bancho::update_me(|m| {
                    if let Some(m) = m {
                        m.receive_stats(s)
                    }
                }),
                online::Event::Avatar(id, img) if Some(id) == me_id => bancho::update_me(|m| {
                    if let Some(m) = m {
                        m.avatar = Some(Arc::new(img))
                    }
                }),
                online::Event::Flag(code, img) => bancho::update_me(|m| {
                    if let Some(m) = m.as_mut().filter(|m| {
                        m.country
                            .and_then(|c| bancho::COUNTRY_CODES.get(c as usize))
                            .is_some_and(|c| *c == code)
                    }) {
                        m.flag = Some(Arc::new(img))
                    }
                }),
                online::Event::Submitted(map, reply, complete, passed, body) => {
                    // stable's SubmissionComplete (the ranking's results)
                    if complete {
                        *self.submission.borrow_mut() = Some((map.clone(), body))
                    }
                    // stable's answers to an error word
                    if let Some(osm_render::submit::Reply::Refused(word)) = &reply {
                        use osm_render::submit::ErrorAction as E;
                        match osm_render::submit::error_action(word) {
                            Some(E::Quiet) | None => {}
                            Some(E::Key(k)) => {
                                let t = o.l(k);
                                self.notes.borrow_mut().show_default(&t, now, h)
                            }
                            Some(E::Text(t)) => self.notes.borrow_mut().show_default(t, now, h),
                            Some(E::PasswordReset) => ui.net.send(online::Cmd::SubmitAccount(true)),
                            Some(E::Verify) => ui.net.send(online::Cmd::SubmitAccount(false)),
                            Some(E::Beatmap) => {
                                let n = match self.sets.try_borrow_mut() {
                                    Ok(mut sets) => unsubmit(&mut sets, &map.0),
                                    Err(_) => {
                                        self.unsubmitted.borrow_mut().push(map.0.clone());
                                        0
                                    }
                                };
                                for _ in 0..n {
                                    let t = o.l("Score_ErrorBeatmap");
                                    self.notes.borrow_mut().show_default(&t, now, h)
                                }
                            }
                            // shortcut: stable then checks for game updates; there is no updater
                            Some(E::OldVersion) => {
                                let t = o.l("Score_ErrorVersion");
                                self.notes.borrow_mut().show_default(&t, now, h)
                            }
                        }
                    }
                    // stable's end of submission: the panel says so (unless its text changed since), a play that didn't pass (failed or quit)
                    // refreshes the stats (`User.Refresh` → `PullStats`: the panel flashes crimson for 3 s)
                    if complete {
                        let (busy, done) = (
                            o.l("Score_SubmittingScore"),
                            "Submission complete!".to_string(),
                        );
                        bancho::update_me(|m| {
                            if let Some(m) = m.as_mut().filter(|m| m.info.as_ref() == Some(&busy)) {
                                m.info = Some(done)
                            }
                        });
                        if !passed {
                            bancho::update_me(|m| {
                                if let Some(m) = m {
                                    m.flash = Some(Instant::now())
                                }
                            });
                            ui.net.send(online::Cmd::RequestStats)
                        }
                    }
                }
                online::Event::SubmitRetry(minutes) => {
                    let t = o
                        .l("Score_SubmissionFailed")
                        .replace("{0}", &minutes.to_string());
                    self.notes.borrow_mut().show_default(&t, now, h)
                }
                // match packets (applied once the options are free again)
                online::Event::Multi(p) => multi_fx.extend(self.multi.borrow_mut().incoming(
                    p,
                    self.screen.get() == Screen::Play,
                    me_id.unwrap_or(0),
                )),
                _ => {}
            }
        }
        drop(ui);
        self.multi_apply(multi_fx, h);
        let mut ui = self.online.borrow_mut();
        let st = self.status_now(mode);
        // song select sends every change (a new mode, the mods); elsewhere the server hears only when the action changes
        let select = mode == volume::Mode::Select;
        if ui
            .sent
            .as_ref()
            .is_none_or(|(s, m)| *s != st || *m != select)
        {
            ui.net.send(online::Cmd::Status {
                status: st.clone(),
                force: select,
            });
            ui.sent = Some((st, select));
        }
    }

    /// `/np`'s current map (stable's `BeatmapManager.Current`) while not playing it: "listening to" it. Built only when the map changed.
    pub(crate) fn np_listening(
        &self,
        path: &Path,
        make: impl FnOnce() -> osm_render::chat::NowPlaying,
    ) {
        let mut last = self.np_path.borrow_mut();
        if last
            .as_ref()
            .is_some_and(|(p, playing)| p == path && !playing)
        {
            return;
        }
        *last = Some((path.to_path_buf(), false));
        self.chat.borrow_mut().np = Some(make());
    }

    /// The map's "listening to" line from its file (ids from the library when it isn't lent to song select, else the file's).
    pub(crate) fn np_of(
        &self,
        path: &Path,
        bm: &osm_beatmap::Beatmap,
    ) -> osm_render::chat::NowPlaying {
        let m = |k: &str| bm.metadata.get(k).map_or("", |s| s.trim());
        let db = self.sets.try_borrow().ok().and_then(|s| {
            s.iter()
                .flatten()
                .find(|d| d.path == path)
                .map(|d| (d.ids[0], d.ids[1]))
        });
        let ids = db.unwrap_or_else(|| {
            (
                m("BeatmapID").parse().unwrap_or(0),
                m("BeatmapSetID").parse().unwrap_or(0),
            )
        });
        osm_render::chat::NowPlaying::listening(
            m("Artist"),
            m("Title"),
            &path.file_name().unwrap_or_default().to_string_lossy(),
            ids,
        )
    }

    /// What the user is doing (stable's `UpdateStatus`): the play's map while playing or watching, osu!direct, else idle.
    pub(crate) fn status_now(&self, mode: volume::Mode) -> osm_render::bancho::Status {
        use osm_render::bancho::{action, Status};
        let mods = self.mods.get() as u32;
        match (mode, self.now_playing.borrow().as_ref()) {
            (volume::Mode::Play, Some((title, md5, id, gm, watching))) => Status {
                action: if watching.is_some() {
                    action::WATCHING
                } else if self.multi.borrow().status == osm_render::multi::Status::Playing {
                    action::MULTIPLAYING
                } else {
                    action::PLAYING
                },
                text: watching
                    .as_ref()
                    .map_or(title.clone(), |p| format!("{p} play {title}")),
                checksum: md5.clone(),
                mods,
                mode: *gm,
                beatmap_id: *id,
            },
            _ if self.in_direct.get() => Status {
                action: action::OSU_DIRECT,
                mods,
                mode: last_play_mode(self) as u8,
                ..Status::default()
            },
            // the lobby / match setup statuses carry the current map's title, MD5 and id
            _ if self.screen.get() == Screen::Multi => {
                let (text, checksum, beatmap_id) = self
                    .multi_current_map()
                    .map_or_else(Default::default, |(t, md5, id, _)| (t, md5, id));
                Status {
                    action: if self.multi.borrow().status == osm_render::multi::Status::Lobby {
                        action::LOBBY
                    } else {
                        action::MULTIPLAYER
                    },
                    text,
                    checksum,
                    beatmap_id,
                    mods,
                    mode: last_play_mode(self) as u8,
                }
            }
            _ => Status {
                action: action::IDLE,
                mods,
                mode: last_play_mode(self) as u8,
                ..Status::default()
            },
        }
    }

    /// Per frame: Discord Rich Presence (cfg DiscordRichPresence) shows the user's status, AFK as bancho has it (signed in, 150 s
    /// without input).
    pub(crate) fn poll_discord(&self, mode: volume::Mode) {
        use osm_render::bancho;
        let (on, cfg_name) = {
            let o = self.opts.borrow();
            (
                o.cfg.bool("DiscordRichPresence", true),
                o.cfg.str("Username").unwrap_or("").to_string(),
            )
        };
        let mut d = self.discord.borrow_mut();
        d.set_enabled(on);
        if !on {
            return;
        }
        let mut st = self.status_now(mode);
        let ui = self.online.borrow();
        if ui.connected && ui.net.idle_ms() > 150000.0 {
            st.action = bancho::action::AFK
        }
        let title = self
            .now_playing
            .borrow()
            .as_ref()
            .map_or(String::new(), |n| n.0.clone());
        let me = bancho::ME.read().unwrap();
        let me = me.as_ref().filter(|_| ui.connected);
        // offline: the cfg name, "Guest" without one (stable's user panel)
        let name = me.map_or(
            if cfg_name.is_empty() {
                "Guest"
            } else {
                &cfg_name
            },
            |m| m.name.as_str(),
        );
        let rank = me.and_then(|m| m.stats.as_ref()).map_or(0, |s| s.rank);
        let m = self.multi.borrow().current.clone();
        let party = m.as_ref().map(|m| discord::Party {
            id: m.id,
            name: &m.name,
            beatmap: &m.beatmap_name,
            used: m.used(),
            open: m.open(),
            password: m.password.as_deref().unwrap_or(""),
        });
        d.update(discord::activity(
            &st,
            &title,
            &discord::Player {
                name,
                rank,
                id: me.map(|m| m.id),
            },
            party.as_ref(),
        ));
    }

    /// Per frame: Discord's joins (once Bancho is up, as stable retries them) and join requests (a notification that lets them in).
    pub(crate) fn discord_events(&self, h: f32) {
        let mut d = self.discord.borrow_mut();
        let now = self.t0.elapsed().as_secs_f64() * 1000.0;
        for e in d.events() {
            match e {
                discord::Event::Join(secret) => if let [id, pw, ..] = secret.split('|').collect::<Vec<_>>()[..] { d.pending_join = Some((id.to_string(), pw.to_string(), now + 25000.0)) },
                discord::Event::JoinRequest(user) => self.notes.borrow_mut().show("One of your Discord friends has requested to join your game. Click here to let them in, or check your discord window for more details!",
                    [255, 215, 0], 10000.0, Some(format!("discord-accept:{user}")), now, h),
            }
        }
        if d.pending_join.as_ref().is_some_and(|p| now > p.2) {
            d.pending_join = None
        }
        let joinable =
            self.online.borrow().connected && osm_render::bancho::ME.read().unwrap().is_some();
        if let Some((id, pw, _)) = d.pending_join.take_if(|_| joinable) {
            drop(d);
            self.join_game(&id, &pw, h);
        }
    }

    /// The user panel was clicked (stable's `ShowLocalUserOptions`): signed out, the sign-in panel; signed in, the profile dialog
    /// (View Profile, Sign Out in the main menu, Change Avatar, Close).
    pub(crate) fn user_panel(&self, in_menu: bool) {
        let mut o = self.opts.borrow_mut();
        self.user_panel_with(in_menu, &mut o)
    }

    /// `user_panel` with the options already borrowed.
    pub(crate) fn user_panel_with(&self, in_menu: bool, o: &mut Options) {
        use osm_render::dialog::*;
        let now = self.t0.elapsed().as_secs_f64() * 1000.0;
        if !o.has_login() {
            return o.open_login(now);
        }
        let me = osm_render::bancho::ME
            .read()
            .unwrap()
            .as_ref()
            .map_or(0, |m| m.id);
        let mut d = Dialog::new("").with_panel(me).overlay().opt(
            o.l("UserProfile_ViewProfile"),
            [58, 110, 165],
            Some("profile-view"),
        );
        if in_menu {
            d = d.opt(
                o.l("UserProfile_SignOut"),
                [255, 165, 0],
                Some("profile-signout"),
            )
        }
        d = d
            .opt(
                o.l("UserProfile_ChangeAvatar"),
                [255, 165, 0],
                Some("profile-avatar"),
            )
            .opt(o.l("General_Close"), [169, 169, 169], None);
        self.dialogs.borrow_mut().show(d);
    }

    /// A pick in the profile dialog.
    pub(crate) fn profile_pick(&self, pick: &str) {
        let id = osm_render::bancho::ME
            .read()
            .unwrap()
            .as_ref()
            .map_or(0, |m| m.id);
        match pick {
            "profile-view" => open_url(&format!("{}/users/{id}", osm_render::bancho::web("osu"))),
            "profile-avatar" => open_url(&format!(
                "{}/home/account/edit#avatar",
                osm_render::bancho::web("osu")
            )),
            // stable's PerformLogout, then the sign-in panel
            "profile-signout" => {
                self.online.borrow().net.send(online::Cmd::Logout);
                osm_render::bancho::update_me(|m| *m = None);
                let mut o = self.opts.borrow_mut();
                o.logout();
                o.set_login(options::Login::Form);
                if !o.is_open() {
                    o.open_login(self.t0.elapsed().as_secs_f64() * 1000.0)
                }
            }
            _ => {}
        }
    }

    /// Writes this session's library changes to osu!.db (see `save_db`); the deleted folders are dropped from it once written.
    /// An online leaderboard request goes out: `query` with the user's name and password hash, the reply comes back on `lb_chan`.
    pub(crate) fn send_scores_request(&self, token: u64, query: &str) {
        let (user, pw) = {
            let o = self.opts.borrow();
            (
                o.cfg.str("Username").unwrap_or("").to_string(),
                o.password.clone().unwrap_or_default(),
            )
        };
        let url = format!(
            "{}{query}&us={}&ha={pw}",
            osm_render::bancho::web("osu"),
            osm_render::leaderboard::url_encode(&user)
        );
        let tx = self.lb_chan.0.clone();
        std::thread::spawn(move || {
            let _ = tx.send(LbGot::Scores(
                token,
                http_get(&url).map(|b| String::from_utf8_lossy(&b).into_owned()),
            ));
        });
    }

    /// After a leaderboard reply: "Scores could not be retrieved." (DarkRed, 100 ms a character) for a malformed one; the online-offset
    /// message (centre, 2000 ms).
    pub(crate) fn leaderboard_messages(&self, ok: bool, offset_msg: Option<String>, h: f32) {
        let now = self.t0.elapsed().as_secs_f64() * 1000.0;
        if !ok {
            let s = "Scores could not be retrieved.";
            self.notes
                .borrow_mut()
                .show(s, [139, 0, 0], s.len() as f64 * 100.0, None, now, h)
        }
        if let Some(m) = offset_msg {
            self.notice.borrow_mut().show(&m, 2000.0, now, h)
        }
    }

    /// Outside song select (which takes them itself): the leaderboard request that is due goes out, replies are kept and their maps take
    /// what they say, avatars are kept. Returns the maps a reply came for.
    pub(crate) fn poll_leaderboards(&self, h: f32) -> Vec<PathBuf> {
        let now = self.t0.elapsed().as_secs_f64() * 1000.0;
        let unix_now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        let mut lb = self.leaderboards.borrow_mut();
        if let Some((token, query)) = lb.due(now) {
            self.send_scores_request(token, &query)
        }
        let mut got = vec![];
        for g in self.lb_chan.1.try_iter() {
            match g {
                LbGot::Scores(token, body) => {
                    if let Some((p, ok)) = lb.reply(token, body.as_deref(), unix_now) {
                        let mut msg = None;
                        if let Ok(mut sets) = self.sets.try_borrow_mut() {
                            for d in sets.iter_mut().flatten().filter(|d| d.path == p.path) {
                                msg = osm_render::select::apply_reply(d, &lb.boards[&p.map]).or(msg)
                            }
                        }
                        self.leaderboard_messages(ok, msg, h);
                        got.push(p.path);
                    }
                }
                LbGot::Avatar(id, img) => {
                    if let Some(i) = img {
                        lb.avatars.insert(id, Some(Arc::new(i)));
                    }
                }
            }
        }
        got
    }

    /// stable's Player warning by the map's status (not on a retry): Qualified / Loved say no pp is awarded and the scores may go; an
    /// unknown or pending map that a leaderboard reply flagged as lazer-only says so. Also run when a reply for the map arrives in play.
    /// Returns the status it saw.
    pub(crate) fn status_warning(&self, map_path: &Path, now: f64, h: f32, show: bool) -> u8 {
        let status = self
            .sets
            .borrow()
            .iter()
            .flatten()
            .find(|d| d.path == map_path)
            .map_or(0, |d| d.status);
        let lazer_only = || {
            let md5 = std::fs::read(map_path)
                .map(|b| osm_render::bancho::md5_hex(&b))
                .unwrap_or_default();
            self.leaderboards
                .borrow()
                .boards
                .iter()
                .any(|(k, b)| k.0 == md5 && b.lazer_only)
        };
        let key = match status {
            6 => Some("Player_QualifiedWarning"),
            7 => Some("Player_LovedWarning"),
            0 | 2 if lazer_only() => Some("Player_LazerOnlyWarning"),
            _ => None,
        };
        if let Some(key) = key.filter(|_| show) {
            let s = self.opts.borrow().l(key);
            self.notice.borrow_mut().show_kind(
                &s,
                5000.0,
                now,
                h,
                osm_render::notice::Kind::Warning,
            );
        }
        status
    }
}

/// The bancho connection as the game shows it: its thread, the status box and connection icon, the status last sent (and whether
/// song select sent it), the mouse last frame (activity).
pub(crate) struct OnlineUi {
    pub(crate) net: online::Online,
    pub(crate) overlay: osm_render::online_overlay::OnlineOverlay,
    pub(crate) sent: Option<(osm_render::bancho::Status, bool)>,
    pub(crate) mouse: (f32, f32),
    /// signed in with a connection (stable's `BanchoClient.Connected`)
    pub(crate) connected: bool,
}

impl OnlineUi {
    pub(crate) fn draw(
        &mut self,
        cv: &mut osm_render::draw::Canvas,
        now: f64,
        playing: bool,
        no_input: bool,
        ups: f64,
    ) {
        self.overlay.draw(cv, now, playing, no_input, ups)
    }
}

/// What a lookup that finds nothing does: a notification (its string's key), or the link opens in the browser.
pub(crate) enum Miss {
    Say(&'static str),
    Open(String),
}

/// `Ctx::pickup` messages: the lookup's answer, the dialog's large thumbnail and preview file.
pub(crate) enum Pickup {
    Found(osm_render::direct::OnlineMap),
    Missing(Miss),
    BigThumb(u32, Option<osm_assets::Image>),
    Preview(u32, Option<PathBuf>),
}

/// An account creation request's reply, for the dialog: (dialog id, check only, [username, email, password], reply).
pub(crate) type AccountReply = (u64, bool, [String; 3], osm_render::account::Reply);

/// The comment server's replies (and the colour picker's), for the play.
pub(crate) enum CommentReply {
    Fetched(String),
    Sent,
    Colour([u8; 3]),
    /// no colour picker program on this system (Linux without zenity / kdialog, the browser)
    NoPicker,
}

/// A stable-style web form POST (multipart, its boundary, "osu!" agent); the body of a success. A failure with no body is tried twice
/// more (not after 403 / 404 / 405), like stable's web requests.
#[cfg(not(target_os = "wasi"))]
pub(crate) fn post_form(url: &str, fields: &[(&str, String)]) -> Option<String> {
    let t = Some(Duration::from_millis(16384));
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_connect(t)
        .timeout_recv_response(t)
        .timeout_recv_body(t)
        .timeout_send_body(t)
        .build()
        .into();
    let mut body = String::new();
    for (name, value) in fields {
        body += &format!(
            "--{}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n",
            osm_render::submit::BOUNDARY
        )
    }
    body += &format!("--{}--\r\n", osm_render::submit::BOUNDARY);
    for _ in 0..3 {
        let Ok(mut r) = agent
            .post(url)
            .header("User-Agent", "osu!")
            .header(
                "Content-Type",
                &format!(
                    "multipart/form-data; boundary={}",
                    osm_render::submit::BOUNDARY
                ),
            )
            .send(body.as_bytes())
        else {
            continue;
        };
        let status = r.status().as_u16();
        let text = r.body_mut().read_to_string().unwrap_or_default();
        if r.status().is_success() {
            return Some(text);
        }
        if !text.is_empty() || matches!(status, 403..=405) {
            break;
        }
    }
    None
}

#[cfg(target_os = "wasi")]
pub(crate) fn post_form(_: &str, _: &[(&str, String)]) -> Option<String> {
    None
}

/// stable's registration request: POST `osu.<server>/users` (multipart, JSON accepted). A refusal's body says why; a failure with no
/// body is tried twice more (not after 403 / 404 / 405), like stable's web requests.
#[cfg(not(target_os = "wasi"))]
pub(crate) fn register(
    username: &str,
    email: &str,
    password: &str,
    check: bool,
) -> osm_render::account::Reply {
    use osm_render::account::{form, parse_refusal, Reply};
    let t = Some(Duration::from_millis(16384));
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_connect(t)
        .timeout_recv_response(t)
        .timeout_recv_body(t)
        .timeout_send_body(t)
        .build()
        .into();
    let url = format!("{}/users", osm_render::bancho::web("osu"));
    let body = form(username, email, password, check);
    for _ in 0..3 {
        let res = agent
            .post(&url)
            .header("User-Agent", "osu!")
            .header("Accept", "application/json")
            .header(
                "Content-Type",
                &format!(
                    "multipart/form-data; boundary={}",
                    osm_render::submit::BOUNDARY
                ),
            )
            .send(&body[..]);
        let Ok(mut r) = res else { continue };
        let status = r.status().as_u16();
        let text = r.body_mut().read_to_string().unwrap_or_default();
        if r.status().is_success() {
            return Reply::Done(None);
        }
        if !text.is_empty() {
            return parse_refusal(&text).map_or(Reply::Failed, Reply::Done);
        }
        if matches!(status, 403..=405) {
            break;
        }
    }
    Reply::Failed
}

#[cfg(target_os = "wasi")]
pub(crate) fn register(_: &str, _: &str, _: &str, _: bool) -> osm_render::account::Reply {
    osm_render::account::Reply::NotSent
}

/// A GET's body (`None`: any failure), up to 64 MB.
#[cfg(not(target_os = "wasi"))]
pub(crate) fn http_get(url: &str) -> Option<Vec<u8>> {
    ureq::get(url)
        .header("User-Agent", osm_render::direct::USER_AGENT)
        .call()
        .ok()?
        .body_mut()
        .with_config()
        .limit(64 << 20)
        .read_to_vec()
        .ok()
}

#[cfg(target_os = "wasi")]
pub(crate) fn http_get(url: &str) -> Option<Vec<u8>> {
    osm_render::web::get_body(url, 64 << 20)
}

/// A GET as stable's web requests make it (User-Agent "osu!"), for the game's own server.
#[cfg(not(target_os = "wasi"))]
pub(crate) fn osu_get(url: &str) -> Option<Vec<u8>> {
    ureq::get(url)
        .header("User-Agent", "osu!")
        .call()
        .ok()?
        .body_mut()
        .with_config()
        .limit(64 << 20)
        .read_to_vec()
        .ok()
}

#[cfg(target_os = "wasi")]
pub(crate) fn osu_get(url: &str) -> Option<Vec<u8>> {
    http_get(url)
}

#[path = "extras/online_ui.rs"]
mod extras;
pub(crate) use extras::{player_images, player_profile};
/// A player name as a URL path / query part.
fn url_name(name: &str) -> String {
    name.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

/// The player `who` (`@<name>` or a user id) on osu.ppy.sh, from their public profile page in `mode`: (id, country, statistics).
/// Blocks on the network.
fn ppy_profile(
    who: &str,
    mode: u8,
) -> Option<(i32, Option<String>, Option<osm_render::bancho::Stats>)> {
    let m = ["osu", "taiko", "fruits", "mania"][mode.min(3) as usize];
    http_get(&format!("https://osu.ppy.sh/users/{who}/{m}"))
        .and_then(|b| osm_render::bancho::parse_ppy_profile(&String::from_utf8_lossy(&b)))
}

/// Where a player's profile was found: the host (the bancho server or osu.ppy.sh) and their user id there. Everything shown of one
/// player (avatar, country and team flags, statistics) comes from that one profile, never mixed with another source's same-named user.
pub(crate) type Source = (&'static str, i32);

/// osu.ppy.sh's domain (a replay's player is looked up there when the bancho server doesn't know them).
const PPY: &str = "ppy.sh";

/// The avatar of user `id` on `host` (the bancho server or osu.ppy.sh): stable's avatar cache file when it decodes (one that doesn't
/// is deleted), else `a.<host>/<id>` downloaded into it. Stable keeps `Data/a/<id>`; here it's `Data/a/<host>/<id>`, as osmium signs
/// in to several servers and their ids differ.
pub(crate) fn cached_avatar(inst: &Path, host: &str, id: i32) -> Option<Arc<osm_assets::Image>> {
    let file = inst.join("Data").join("a").join(host).join(id.to_string());
    if let Some(img) = std::fs::read(&file)
        .ok()
        .and_then(|b| osm_assets::decode_any(&b))
    {
        return Some(Arc::new(img));
    }
    let _ = std::fs::remove_file(&file);
    let bytes = osu_get(&format!("https://a.{host}/{id}"))?;
    let img = osm_assets::decode_any(&bytes)?;
    if std::fs::create_dir_all(file.parent()?).is_ok() {
        let _ = std::fs::write(&file, &bytes);
    }
    Some(Arc::new(img))
}

/// A country index (`bancho::COUNTRY_CODES`) as an ISO code (None: unknown).
fn country_code(c: u8) -> Option<String> {
    osm_render::bancho::COUNTRY_CODES
        .get(c as usize)
        .filter(|c| c.len() == 2 && **c != "--")
        .map(|c| c.to_string())
}

/// What the game already knows about the player `name`, before asking the server (stable only uses ids it has): the signed-in player,
/// a user bancho told us about, an online leaderboard row (its user id). (user id, country code, avatar and flag when already loaded).
pub(crate) type KnownPlayer = (
    (i32, Option<String>),
    (
        Option<Arc<osm_assets::Image>>,
        Option<Arc<osm_assets::Image>>,
    ),
);
impl Ctx<'_> {
    pub(crate) fn known_player(&self, name: &str) -> Option<KnownPlayer> {
        if let Some(m) = osm_render::bancho::ME.read().ok().and_then(|m| {
            m.as_ref()
                .filter(|m| m.name.eq_ignore_ascii_case(name))
                .cloned()
        }) {
            return Some((
                (m.id, m.country.and_then(country_code)),
                (m.avatar.clone(), m.flag.clone()),
            ));
        }
        if let Some((id, country, avatar)) = self.chat.borrow().user_named(name) {
            return Some(((id, country.and_then(country_code)), (avatar, None)));
        }
        let lb = self.leaderboards.borrow();
        let id = lb
            .boards
            .values()
            .flat_map(|b| b.scores.iter().chain(&b.personal))
            .find(|e| e.user_id > 0 && e.score.player.eq_ignore_ascii_case(name))
            .map(|e| e.user_id)?;
        Some(((id, None), (lb.avatars.get(&id).cloned().flatten(), None)))
    }
}
