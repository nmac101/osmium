//! osmium's own parts of the Options panel (a child module of `options.rs`): the Add-ons and Special sections, and the Sign In
//! section's accounts (a server and a username on it each, cfg `ServerLogins`).
use super::*;

/// The Accounts dropdown (osmium's own; not a cfg key: its value is `server|username`, "" for none) and its "Add account..." value.
pub(super) const ACCOUNT: &str = "\u{1}account";
pub(super) const ADD_ACCOUNT: &str = "\u{2}";
/// Search term of the notice under the Server box.
pub(super) const SERVER_NOTICE: &str = "account:notice";

/// Whether osmium's Accounts list is on (not in the browser build: nothing signs in there).
pub(super) fn accounts_on() -> bool {
    crate::extras::enabled() && !cfg!(target_os = "wasi")
}

/// The Add-ons section's sidebar icon (a puzzle piece).
pub(super) const ADDONS_ICON: char = '\u{f12e}';

impl Options {
    /// Opened at the Add-ons section (the mod selection's "+").
    pub fn show_addons_section(&mut self, now: f64) {
        self.open(now);
        self.close_view(now);
        self.jump = Some(Jump::Addons)
    }
}

/// osmium's Add-ons section: each installed add-on's on / off switch, the add-ons' mods, the ruleset choice, then each running
/// add-on's own controls (`crate::extras::addons`).
pub(super) fn addons_section(t: &mut Tree) {
    const RED: [u8; 3] = [255, 90, 90];
    t.section("Add-ons", ADDONS_ICON as u32, "puzzle_piece");
    t.sub("Installed", &["addons", "lua", "plugins", "mods"], false);
    let list = crate::extras::addons::listing();
    if list.is_empty() {
        t.label("You don't have any add-ons installed!".into(), WHITE, false)
    }
    let all = crate::extras::addons::options();
    // (add-on row, name, its settings): the settings go into hidden groups the rows' settings buttons open as an overlay
    let mut groups = vec![];
    for a in &list {
        let by = if a.author.is_empty() {
            String::new()
        } else {
            format!(" by {}", a.author)
        };
        let label = format!(
            "{}{}{by}",
            a.name,
            if a.version.is_empty() {
                String::new()
            } else {
                format!(" v{}", a.version)
            }
        );
        let tip = if a.description.is_empty() {
            "Lets this add-on run. Only enable add-ons you trust.".to_string()
        } else {
            a.description.clone()
        };
        t.check_lit(
            &label,
            &tip,
            interned(&format!("Addon.{}", a.id)),
            a.builtin,
        );
        let row = t.items.len() - 1;
        let (cfg, button) = (format!("Addon.{}.", a.id), format!("addon:{}:", a.id));
        let mine: Vec<_> = all
            .iter()
            .filter(|o| o.key.starts_with(&cfg) || o.key.starts_with(&button))
            .cloned()
            .collect();
        // searching for a setting finds its add-on's row
        t.items[row]
            .terms
            .extend(mine.iter().map(|o| o.label.to_lowercase()));
        t.items[row].gear = Some(None);
        if mine
            .iter()
            .any(|o| !matches!(o.kind, crate::extras::addons::OptKind::Label))
        {
            groups.push((row, a.name.clone(), mine))
        }
        if let Some(e) = &a.error {
            t.label(
                e.lines().next().unwrap_or("").chars().take(120).collect(),
                RED,
                false,
            )
        }
    }
    let i = t.push(
        Kind::Button { colour: BLUE },
        "Reload add-ons".into(),
        vec!["addons:reload".into()],
    );
    t.items[i].tip.clear();
    t.push(
        Kind::Button { colour: BLUE },
        "Open Add-ons folder".into(),
        vec!["addons:open".into()],
    );
    let mods = crate::extras::addons::mods();
    if !mods.is_empty() {
        t.sub("Add-on mods", &["mods"], false);
        t.label(
            "Plays with add-on mods will not be submitted or saved.".into(),
            YELLOW,
            false,
        );
        for m in &mods {
            t.check_lit(
                &format!("{} ({}) - {}", m.name, m.acronym, m.addon),
                &m.description,
                interned(&m.key),
                false,
            )
        }
    }
    let rulesets = crate::extras::addons::rulesets();
    if !rulesets.is_empty() {
        t.sub("Add-on game modes", &["ruleset", "game mode"], false);
        let opts = std::iter::once(("osu! (the game's own)".to_string(), String::new()))
            .chain(rulesets.into_iter().map(|(k, n)| (n, k)))
            .collect();
        t.drop("Play beatmaps with:", "AddonRuleset", "", opts);
    }
    for (row, name, opts) in groups {
        let s = t.push(Kind::Sub, name, vec![]);
        t.sub = Some(s);
        t.items[row].gear = Some(Some(s));
        for o in opts {
            addon_option(t, o)
        }
        for it in &mut t.items[s..] {
            it.hidden = true
        }
    }
}

/// One of an add-on's own controls.
pub(super) fn addon_option(t: &mut Tree, o: crate::extras::addons::OptionDecl) {
    let key = interned(&o.key);
    match o.kind {
        crate::extras::addons::OptKind::Check { def } => t.check_lit(&o.label, &o.tip, key, def),
        crate::extras::addons::OptKind::Slider { def, min, max, int } => {
            let i = t.push(
                Kind::Slider {
                    key,
                    def,
                    min,
                    max,
                    int,
                    live: true,
                },
                o.label.clone(),
                vec![],
            );
            t.items[i].tip = o.tip.clone()
        }
        crate::extras::addons::OptKind::Drop { def, opts } => {
            t.push(
                Kind::Drop {
                    key,
                    def,
                    opts,
                    reset: true,
                },
                o.label.clone(),
                vec![],
            );
        }
        crate::extras::addons::OptKind::Button => {
            t.push(
                Kind::Button { colour: BLUE },
                o.label.clone(),
                vec![o.key.clone()],
            );
        }
        crate::extras::addons::OptKind::Label => t.label(o.label.clone(), WHITE, false),
    }
}

/// osmium's own section, Special: options neither stable nor osu!(lazer) has, then the defaults of a replay's video export (the replay screen's Export button, `osmium --render`).
pub(super) fn special_section(t: &mut Tree, cfg: &Cfg, skins: &[String]) {
    t.section("Special", 0xf005, "star");
    // (stable's section order: Graphics, Main menu, Gameplay, Skin, Online, Maintenance)
    t.sub("Options_TabGraphics", &[], false);
    // osmium's own: the NXUI interface refresh (`nxui`)
    t.check_lit(
        "NXUI",
        "Enables NXUI, osmium!'s refreshed interface.",
        "Nxui",
        false,
    );
    // osmium's own: HDR output on HDR screens (native Wayland), light past SDR white; the game restarts on a change
    t.check_lit("HDR output", "Lets bright effects (hit lighting, flashes, glows) shine past SDR white on HDR screens.\nosmium! needs to restart in order for this change to take effect.", "HdrOutput", true);
    t.sub("Options_Graphics_Menu", &[], false);
    // osmium's own
    if crate::extras::addons::supported() {
        t.check_lit(
            "Animated cookie",
            "Light plays across the cookie while triangles drift around inside it.",
            "LogoAnimation",
            true,
        )
    }
    // osmium's own: osu!(lazer)'s Welcome or Triangles intro (or osmium's take on the latter) instead of stable's (its files are fetched from osu-resources when chosen)
    t.drop(
        "Intro sequence:",
        "IntroSequence",
        "Circles",
        vec![
            ("Circles".into(), "Circles".into()),
            ("Welcome".into(), "Welcome".into()),
            ("Triangles".into(), "Triangles".into()),
            ("Triangles Reloaded".into(), "Triangles Reloaded".into()),
        ],
    );
    // and a beatmap's song for the Triangles ones instead of their own track
    // (cfg IntroTrack: picked in a Jump To window the game opens over the panel); only with a Triangles intro, the ones that use it
    if matches!(
        cfg.str("IntroSequence"),
        Some("Triangles" | "Triangles Reloaded")
    ) {
        // the button is named after the picked song: its folder without the set's number
        // shortcut: a long name is cut by its letters (34), not by its width; measure it if one still overflows the button
        let song = cfg
            .str("IntroTrack")
            .map(|s| {
                s.trim_start_matches(|c: char| c.is_ascii_digit())
                    .trim_start()
                    .to_string()
            })
            .filter(|s| !s.is_empty());
        let label = song.map_or("Select intro track...".to_string(), |s| {
            if s.chars().count() > 34 {
                format!("{}...", s.chars().take(34).collect::<String>().trim_end())
            } else {
                s
            }
        });
        t.push(
            Kind::Button { colour: BLUE },
            label,
            vec!["intro:song".into()],
        );
    }
    t.sub("Options_TabGameplay", &[], false);
    // osmium's own: hit circles vanish at once when hit
    t.check_lit(
        "Instafade",
        "Hit circles disappear the moment they're hit instead of growing and fading out.",
        "Instafade",
        false,
    );
    // osmium's own: hit circles, sliders, approach circles and the cursor dimmer (OLED glare / burn-in) or brighter (past SDR white with HDR output)
    // (greyed out where no screen brightness can be controlled)
    t.slider(
        "Hit object brightness:",
        "HitObjectLevel",
        0.0,
        0.0,
        100.0,
        true,
        true,
        "%",
    );
    t.sub("Options_TabSkin", &[], false);
    // osmium's own: a skin's osu!(lazer) HUD layout (`hud_layout`), or stable's placement
    t.check_lit("Use lazer skin layouts", "Places the in-game interface where the skin's osu!(lazer) layout (MainHUDComponents.json) puts it.", "LazerSkinLayout", true);
    // osmium's own: every skin of an osu!(stable) install / osu!(lazer) copied into Skins/ (a dialog over the panel; game binary,
    // `skin_import`); not where neither can be reached
    if !cfg!(any(
        target_os = "wasi",
        target_os = "cafe",
        target_os = "android"
    )) {
        t.push(
            Kind::Button { colour: BLUE },
            "Import skins...".into(),
            vec![
                "skins:import".into(),
                "osu!(stable)".into(),
                "osu!(lazer)".into(),
            ],
        );
    }
    // osmium's own: beatmap links shown in the osu!direct panel (`beatmap_links`)
    t.sub("Options_TabOnline", &[], false);
    t.check_lit(
        "Open beatmap links in osu!direct",
        "Shows the beatmap in the osu!direct panel when you click a link to it, instead of opening your browser.",
        "BeatmapLinksInDirect",
        true,
    );
    t.sub("Options_TabMaintenance", &[], false);
    // osmium's own: where song select's beatmaps come from (a dialog over the panel; game binary, `beatmap_source`)
    t.push(
        Kind::Button { colour: BLUE },
        "Change beatmap source...".into(),
        vec![
            "beatmap:source".into(),
            "songs folder".into(),
            "osu!(stable)".into(),
            "osu!(lazer)".into(),
        ],
    );
    t.sub(
        "Video export",
        &["render", "record", "replay", "video"],
        false,
    );
    let res = [
        "1280x720",
        "1600x900",
        "1920x1080",
        "2560x1440",
        "3840x2160",
    ];
    t.drop(
        "Resolution:",
        "RenderResolution",
        "1280x720",
        res.iter().map(|r| (r.to_string(), r.to_string())).collect(),
    );
    t.slider(
        "Frame rate:",
        "RenderFps",
        60.0,
        24.0,
        240.0,
        true,
        false,
        "fps",
    );
    t.slider(
        "Motion blur:",
        "RenderBlend",
        1.0,
        1.0,
        32.0,
        true,
        false,
        "x",
    );
    t.drop(
        "Encoder:",
        "RenderEncoder",
        "auto",
        vec![
            ("Automatic".into(), "auto".into()),
            ("CPU (x264)".into(), "cpu".into()),
        ],
    );
    t.slider(
        "Compress to:",
        "RenderTargetSize",
        20.0,
        0.0,
        500.0,
        true,
        false,
        " MB",
    );
    t.check_lit(
        "Skip intro",
        "Skips the beatmap's intro, like the Skip button does.",
        "RenderSkipIntro",
        false,
    );
    t.slider(
        "Results screen:",
        "RenderResults",
        5.0,
        0.0,
        30.0,
        true,
        false,
        " s",
    );
    let game = || ("Game setting".to_string(), String::new());
    t.drop_late(
        "Skin:",
        "RenderSkin",
        "",
        std::iter::once(game())
            .chain(skins.iter().map(|s| (s.clone(), s.clone())))
            .collect(),
    );
    for (l, k) in [
        ("Lazer skin layout:", "RenderLazerLayout"),
        ("Storyboards:", "RenderStoryboard"),
        ("Background video:", "RenderVideo"),
    ] {
        t.drop(
            l,
            k,
            "",
            vec![
                game(),
                ("On".into(), "1".into()),
                ("Off".into(), "0".into()),
            ],
        );
    }
    t.check_lit("Hide in-game interface", "Leaves the score, combo, health bar and the rest of the in-game interface out of the video.", "RenderHideHud", false);
    // (all the way left, -1, the default: the game's background dim)
    t.slider(
        "Background dim:",
        "RenderDim",
        -1.0,
        -1.0,
        100.0,
        true,
        false,
        "%",
    );
    t.slider(
        "Parallax sensitivity:",
        "RenderParallaxAmount",
        0.0,
        0.0,
        500.0,
        true,
        false,
        "%",
    );
    t.check_lit(
        "Smooth parallax",
        "The background eases after the cursor instead of following it exactly.",
        "RenderSmoothParallax",
        false,
    );
    t.drop(
        "Cursor trail:",
        "RenderCursorTrail",
        "",
        vec![
            ("Game setting".into(), String::new()),
            ("On".into(), "1".into()),
            ("Off".into(), "0".into()),
        ],
    );
    t.check_lit("Smooth cursor path", "The cursor curves through the replay's recorded positions instead of moving in straight lines between them. Smoother, but not exactly where the player's cursor was.", "RenderSmoothCursor", false);
}

impl Options {
    /// The Accounts dropdown (osmium's own, none with it off or in the browser build): None, each account signed in on
    /// ("server [username]"; an account is a server and a username on it), Add account...; its value: `server|username` ("" none),
    /// `ADD_ACCOUNT` while adding.
    pub(super) fn accounts(&self) -> Option<(Vec<(String, String)>, String)> {
        if !accounts_on() {
            return None;
        }
        let (server, user) = (
            crate::bancho::server().unwrap_or(""),
            self.cfg.str("Username").unwrap_or(""),
        );
        let mut list: Vec<(String, String)> = self
            .server_logins()
            .into_iter()
            .filter(|l| !l.0.is_empty())
            .map(|l| (l.0, l.1))
            .collect();
        let current = |l: &(String, String)| l.0 == server && l.1.eq_ignore_ascii_case(user);
        // the one in use, before its sign-in is saved
        if !self.adding && !server.is_empty() && !list.iter().any(current) {
            list.push((server.into(), user.into()))
        }
        let cur = if self.adding {
            ADD_ACCOUNT.into()
        } else {
            list.iter()
                .find(|l| current(l))
                .map(|(s, u)| format!("{s}|{u}"))
                .unwrap_or_default()
        };
        let rows = list.into_iter().map(|(s, u)| {
            (
                if u.is_empty() {
                    s.clone()
                } else {
                    format!("{s} [{u}]")
                },
                format!("{s}|{u}"),
            )
        });
        let opts = std::iter::once(("None".to_string(), String::new()))
            .chain(rows)
            .chain([("Add account...".to_string(), ADD_ACCOUNT.to_string())])
            .collect();
        Some((opts, cur))
    }

    /// An Accounts entry picked: None (no server), an account (its server, signing in with its saved password) or "Add account..."
    /// (no server until the form's Server box is signed in on).
    pub(super) fn pick_account(&mut self, v: &str, now: f64) {
        if v == ADD_ACCOUNT {
            if self.adding {
                return;
            }
            self.start_adding("");
            return self.focus_field(Some(4), now, &mut vec![]);
        }
        let (server, user) = v.split_once('|').unwrap_or(("", ""));
        if !std::mem::take(&mut self.adding) && self.is_account(server, user) {
            return;
        }
        self.switch_account(server, user);
        self.rebuild();
    }

    /// The account in use is `user` on `server` ("": no server, whatever the name).
    pub(super) fn is_account(&self, server: &str, user: &str) -> bool {
        server == crate::bancho::server().unwrap_or("")
            && (server.is_empty()
                || user.eq_ignore_ascii_case(self.cfg.str("Username").unwrap_or("")))
    }

    /// The form for a new account: no server, empty boxes, the Server box holding `server`.
    pub(super) fn start_adding(&mut self, server: &str) {
        self.switch_account("", "");
        self.adding = true;
        self.fields[4] = server.into();
        self.fields[..2].iter_mut().for_each(String::clear);
        self.rebuild();
    }

    /// Adding an account: the Server box's server becomes the bancho server (the other boxes keep their texts). False, with a
    /// notification, when it isn't a server's address; false for the official server (the form is greyed out then).
    pub(super) fn use_typed_server(&mut self) -> bool {
        if crate::bancho::is_official(&self.fields[4]) {
            return false;
        }
        let Ok(s) = crate::bancho::parse_server(&self.fields[4]) else {
            self.notice =
                Some("Couldn't connect to Bancho! Please check the server address.".into());
            return false;
        };
        if crate::bancho::server() != Some(s.as_str()) {
            let typed = [
                std::mem::take(&mut self.fields[0]),
                std::mem::take(&mut self.fields[1]),
            ];
            self.switch_account(&s, "");
            [self.fields[0], self.fields[1]] = typed;
        }
        true
    }

    /// Change the account (`user` on the bancho server `server`, "" for none): the one in use is kept in the per-server list, the
    /// new one's sign-in is taken from it, the game reconnects (`take_server_change`).
    pub(super) fn switch_account(&mut self, server: &str, user: &str) {
        if self.is_account(server, user) {
            return;
        }
        self.remember_current();
        crate::bancho::set_server((!server.is_empty()).then(|| server.to_string()));
        let saved = self
            .server_logins()
            .into_iter()
            .find(|l| l.0 == server && (server.is_empty() || l.1.eq_ignore_ascii_case(user)));
        self.password = saved.as_ref().and_then(|l| saved_md5(&l.2));
        self.cfg
            .set("Username", saved.map(|l| l.1).unwrap_or_default());
        self.cfg.set("CredentialEndpoint", server.into());
        (self.offline, self.login, self.server_changed) =
            (crate::bancho::offline(), Login::Form, true);
        self.fields[1].clear();
        self.load_fields();
        self.sync_offline_name();
    }

    /// The sign-in in use goes into the per-server list: an account once it is signed in, the offline name always.
    pub(super) fn remember_current(&mut self) {
        let server = crate::bancho::server().unwrap_or("");
        if !server.is_empty() && !matches!(self.login, Login::SignedIn(_)) {
            return;
        }
        let pw = self
            .password
            .clone()
            .filter(|_| self.cfg.bool("SavePassword", false))
            .unwrap_or_default();
        self.remember_login(server, &pw);
    }

    /// The server changed since the last call (an account picked or added): the game reconnects to it.
    pub fn take_server_change(&mut self) -> bool {
        std::mem::take(&mut self.server_changed)
    }

    /// This sign-in replaces its entry in the per-server list (an account: the same username on the server; no server: the one
    /// offline name, dropped when empty), so switching back restores it.
    pub(super) fn remember_login(&mut self, server: &str, pw: &str) {
        if !crate::extras::enabled() {
            return;
        }
        let user = self.cfg.str("Username").unwrap_or("").to_string();
        let mut logins = self.server_logins();
        logins
            .retain(|l| l.0 != server || (!server.is_empty() && !l.1.eq_ignore_ascii_case(&user)));
        if !user.is_empty() {
            logins.push((server.to_string(), user, pw.to_string()))
        }
        self.set_server_logins(logins);
    }

    pub(super) fn set_server_logins(&mut self, logins: Vec<(String, String, String)>) {
        self.cfg.set(
            "ServerLogins",
            logins
                .iter()
                .map(|(s, u, p)| format!("{s}|{u}|{p}"))
                .collect::<Vec<_>>()
                .join(";"),
        );
    }

    /// osmium's per-server sign-ins (cfg ServerLogins, `server|username|password md5;...`; usernames can't hold `|` or `;`).
    pub(super) fn server_logins(&self) -> Vec<(String, String, String)> {
        self.cfg
            .str("ServerLogins")
            .unwrap_or("")
            .split(';')
            .filter_map(|e| {
                let mut f = e.splitn(3, '|');
                Some((
                    f.next()?.to_string(),
                    f.next()?.to_string(),
                    f.next()?.to_string(),
                ))
            })
            .collect()
    }

    /// Adding an account: a ppy.sh server greys out the rest of the form and shows the notice under the Server box.
    pub(super) fn account_form(&mut self) {
        let Some(a) = self
            .items
            .iter()
            .position(|it| matches!(it.kind, Kind::Drop { key: ACCOUNT, .. }))
        else {
            return;
        };
        let ppy = self.adding && crate::bancho::is_official(&self.fields[4]);
        let parent = self.items[a].parent;
        for it in self.items[a + 1..]
            .iter_mut()
            .take_while(|it| it.parent == parent)
        {
            match it.kind {
                Kind::Label { .. } if it.terms.first().is_some_and(|t| t == SERVER_NOTICE) => {
                    it.hidden = !ppy
                }
                Kind::Field { which: 4 } => {}
                _ => it.off = ppy,
            }
        }
    }
}
