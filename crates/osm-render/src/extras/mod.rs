//! osmium's own features, the ones osu!(stable) doesn't have. All osmium!-only code lives in this folder (the game binary's in its own
//! `extras/`), so the files outside it read as stable's behaviour and reach osmium's through `extras::`:
//! - a whole feature is a module here (`addons`, `nxui`, `hud_layout`, `cookie`, `brightness`, the lazer intros, `intro_card`);
//! - what a feature adds inside a stable screen is that screen's child module, named after its file (`options.rs`, `menu.rs`, `ranking.rs`,
//!   `modselect.rs`, `downloads.rs`, `direct/`, NXUI's in `nxui/`), mounted there with `#[path]` so it can reach the screen's private parts;
//! - a value picked by one `enabled()` check stays inline where stable's code is.
//!
//! Every one of them checks `enabled()`; launching with
//! `LEGACY=1` turns them all off and the game behaves as stable does there:
//! - local pp on the ranking screen (rosu-pp; `ranking.rs`, `performance` callers in the game binary)
//! - HDR output and its option (half-float frame shown as scRGB, additive light past SDR white): 8-bit SDR output (`window`, `gpu`, `hdr_output`)
//! - custom Double Time / Nightcore / Half Time speeds and their options (such plays unsubmitted, unsaved), the map info's star rating at that speed: stable's 1.5x / 0.75x (`user_rates`, `score::rate`, `speed_stars`)
//! - the unranked sprite in a custom speed or Lazer mod play, fading out after 5 s (`ReplayOverlay::unranked_briefly`): no such plays, and stable's
//!   own unrankable mods keep it up for the whole play
//! - the hit object brightness option (below 100 %: objects dimmed; past it the screen's brightness raised during gameplay and the frame drawn darker
//!   by as much, so only the hit objects and the cursor get brighter): stable's colours, the screen untouched (`skinned`, `gpu::set_frame_dim`, `brightness`)
//! - instafade (hit circles / slider heads / ends vanish when hit) and its option: stable's 240 ms hit animation (`skinned::set_instafade`)
//! - snaking out sliders and its option (cfg SnakingOutSliders, off by default): the whole body stays until the slider fades (`Scene::snaking_out`, `body_path`); a body of over 10,000 points (`LongBody::stays`) always stays whole
//! - the "Threading mode" option (multi-threaded game / draw): hidden, always single-threaded (`options.rs`, `multi_threaded`)
//! - per-server sign-ins (cfg `ServerLogins`): stable's one sign-in, dropped when the server changes (`options.rs`)
//! - the Accounts dropdown in the Sign In section (None / "server [username]" / Add account..., the Server box with its ppy.sh notice) and
//!   starting on the server last picked there: one server for the run, from `--devserver` / OSMIUM_SERVER only (`options.rs`)
//! - the crash sound and the test crash key (Ctrl + ` held 7 s) (`show_crash`, `Ctx` update in the game binary)
//! - the crash window's "osmium!" texts and its link to osmium's issue tracker: stable's "osu!" texts and bug forum (`crash.rs`)
//! - the options panel's "osmium! / based on <build>" block: stable's build line (`options.rs`, `Kind::Version`)
//! - the star before each osmium!-only option's label outside the Special, Add-ons and sign-in sections (`Item::special`): only on options that are themselves extras, so none show with it off (`options.rs`)
//! - F2 in song select picking a map at once: it rolls, like the Random button (`select.rs`)
//! - osu!(lazer) skin layouts (`MainHUDComponents.json`) placing the HUD items (the pp counter's "pp" fetched from ppy's osu-resources into
//!   `Data/lazer-ui` for skins without one; game binary, `score_pp`), and their "Use lazer skin layouts" option: stable's placement (`hud_layout`)
//! - closing the window during the welcome sequence quitting at once: the Exit waits for the intro (`run_menu`)
//! - importing every `.osk` in Skins/ at start-up: only opened / dropped skins import (game binary, `osm_assets::import::skins`)
//! - storing Songs/' real folder + file count after an import pass that imported or re-read folders: stable's stored count stays, so the next launch shows
//!   "A change was detected in your beatmaps folder..." (game binary, `start_import`)
//! - osu!direct's Import tab (sets from an osu!(stable) install / osu!(lazer), `direct/import.rs`): no tabs (`run_direct`)
//! - the main menu's osu!direct tab without a bancho server or mirror (shown when there is something to import): hidden (`direct::shown`)
//! - osu!direct (menu tab, D key) for everyone: only for a signed-in supporter, the tab fading in / out as that changes (`direct::shown`, `menu`)
//! - long names scrolling in the downloads panel's beatmap dialog: they run off the edge (`downloads::Panel::marquee`)
//! - the osu!catch / osu!taiko alpha warning before a play (`game`)
//! - osu!direct searches asked for while one runs (a Display / mode pick, a preset, the checkbox) running once it answers: ignored (`Direct::search`)
//! - the downloads panel coming back when osu!direct is reopened within 0.8 s: stays blank for that visit (`downloads::Panel::show`)
//! - the fail animation drawn between its 60 Hz ticks: whole ticks (`Fail::anim`)
//! - spinners turning smoothly between their 60 Hz updates: the angle steps (`skinned`, spinner drawing)
//! - taiko's flying hit notes and drumroll reddening drawn between their 60 Hz updates: they step (`taiko`)
//! - the supporter-only skin parts for everyone: only for a signed-in supporter (`supporter_skin`)
//! - the ppy logo opening osmium's project page: the server's website (`run_menu`)
//! - the "Cursor trail" option (cfg CursorTrail) turning the cursor's trail off: always drawn, as the skin has it (`skinned::set_cursor_trail`)
//! - downloading the game files from osu!'s update server when no osu!(stable) install is found (asked first, each file checked against the
//!   server's hash, kept in `osu!(stable)` beside the binary, stable's updater window showing the progress, `crash::updater`): the launch ends with the "no install found" error (game binary, `install_download`; Android downloads without asking)
//! - video export (`osmium --render <replay.osr> <out>`: a replay and its results rendered to a video file), and F3 on the ranking screen
//!   rendering the play shown there (Auto's too, also by the replay overlay's Export button and F3 while watching, mania's F3 speed key excepted), and on the fail menu (with its "Press F3 to render replay" line) rendering the failed play: refused /
//!   ignored, the line not shown (game binary, `export`, `rank`, `play`, `pause`); so is the Power Saving frame rate cap while an
//!   export runs during a watched replay (`Ctx::frame_rate`)
//! - holding Quick Retry (or Ctrl+R) on the ranking screen restarting the map, as in play: only its Retry button does (game binary, `rank`)
//! - touch aiming while playing (the first finger moves the cursor, the others press): stable's touch handler, where the first two
//!   fingers press and the newest one moves the cursor (`window_touch.rs`, `Input::touch_aim`)
//! - the replay overlay (buttons, marquee, comments) drawn above the HUD and key overlay: under them, as in stable (game binary, `play`)
//! - touchpad scrolling passed on in whole notches (50 px each): any movement in a frame is a wheel step, as in stable (`window.rs`)
//! - the editor's menu bar as the platform's own (Windows: the window's menu bar; macOS: the menu bar at the top of the screen): stable's
//!   WinForms menu strip, drawn in the window's top 24 px (Linux and the other builds always draw it) (`menubar`, `window::native_menu`)
//! - add-ons (Lua scripts in the data folder's `Add-ons`, their Options section, mods, rulesets, replaced assets / strings and drawing):
//!   none load, no section (`addons::supported`); so the built-in "osmium! branding" add-on (osmium's logo for `menu-osu`, "osu!" -> "osmium!" and
//!   Windows-only wording -> any system's in the text) is off too
//! - the "Animated cookie" option (cfg LogoAnimation, on by default; light over the facets of osmium's logo, osu!(lazer)'s triangles inside the cookie, on
//!   the title screen and in song select, `cookie`): hidden, the still cookie (`addons::set_logo_animation`)
//! - Discord Rich Presence showing "osmium!(dev)" ("osmium!(alpha)" in post.sh builds, `OSMIUM_CHANNEL=alpha` at compile time) as the game name and osmium!'s logo as the large image: the application's own "osu!" and osu! logo (`discord::activity`)
//! - the Options skin preview showing a skin's first animation frame (`hit50-0`) when it has one: the static image only (`options::Preview::load`)
//! - the "Intro sequence" option (cfg IntroSequence, Circles by default) playing osu!(lazer)'s Welcome or Triangles intro, or Triangles Reloaded (`intro_welcome`,
//!   `intro_triangles`, files fetched from ppy's osu-resources into `Data/lazer`): hidden, stable's intro (game binary, `lazer_intro`)
//! - the "Select intro track..." button, named after the song once one is picked (cfg IntroTrack, none by default; picked in a Jump To window over the options, whose "Reset" button beside the collection dropdown clears it): a beatmap's song as the Triangles intros' track, its kiai start nearest the preview
//!   point on the moment the menu appears (`menu::intro_drop_ms`): hidden with the option above
//! - the "Change beatmap source..." button (Special > Maintenance, a dialog over the panel; cfg BeatmapSource) listing the beatmaps of the
//!   osu!(stable) install's Songs folder or of osu!(lazer)'s library (linked into `Data/lazer-songs`, `direct::mirror_lazer`): no button,
//!   the cfg's BeatmapDirectory only, as stable reads it (the button's "Custom folder..." sets that one) (game binary, `beatmap_source`)
//! - the "Import skins..." button (Special > Skin, a dialog over the panel) copying the skins of the osu!(stable) install or osu!(lazer) into
//!   Skins/: no button (`direct::import_skins`, game binary, `skin_import`)
//! - with a stable / lazer beatmap source, star ratings read from that game's database and no background difficulty calculation (a mod
//!   combination it lacks shows the nomod rating, a convert it never rated the map's own osu! rating): song select's calculation (`source_ratings`, `select.rs`)
//! - with a stable / lazer beatmap source, panel thumbnails from stable's `Data/bt` cache or made from the lazer map's background: downloaded
//!   (`source_thumbs`, game binary's song select)
//! - the Lazer mod (osu!(lazer)'s gameplay rules for osu! plays, `osm_beatmap::judge::lazer`): no mod slot, the bit dropped from the mods
//!   (`modselect::normalize_in`, `set_mode`)
//! - the "Master (window inactive)" volume (cfg VolumeInactive, 25 % by default) everything fades to while the window is inactive: hidden, full volume (`inactive_volume`)
//! - the "Preview speed mods" option (cfg PreviewSpeedMods, on by default; as osu!(lazer), song select and match setup play the song at the speed of
//!   the selected DT / NC / HT): hidden, the song at its own speed (game binary, `preview_speed`)
//! - the "Open beatmap links in osu!direct" option (cfg BeatmapLinksInDirect, on by default; a beatmap link clicked in the chat, a notification or the
//!   main menu's banner shows the beatmap in the osu!direct panel, the browser opening only if it isn't found; an extended chat goes back to its normal size for it): hidden,
//!   only a supporter's chat does it, with the server's own links (`beatmap_links`, game binary's `online_ui`)
//! - NXUI, osmium's interface refresh, and its option (cfg Nxui, off by default; the chat blurring what's behind it and Options' column see-through (only its sidebar keeps a background), a reset button at the right of each slider / dropdown in Options, the panel sliding in and out as it fades, its sidebar by its own width, the settings and their background (blur, gradient, shadow) together by the whole panel's (instead of being revealed; the first open too, without stable's scroll in from above), over the screen pushed a little to the right and darkened to half, which takes the mouse and closes the panel on a click, no back button in Options (ESC or a click beside the panel closes it), the search header blurring what scrolls under it, the main menu's top / bottom bars as gradients fading inward, the buttons appearing one after another, turning in from behind the cookie in 3D on OutElastic over 800 ms (its bounce at 0.35, without its last one) in strong perspective with no fade-in, the cookie leaning away from where it slides out when clicked (by its speed), its slide out overshooting a little and settling back (as long as the buttons' turn, 360 ms), its slide back and the buttons' hover-lost (their slide back and their hovered texture fading out together) on a smoother OutQuint): stable's interface (`nxui`, `options.rs`); title screen to song select without a fade: the cookie flies to its corner in a curve, the bars slide in and lazer's background move (with stable's parallax; both screens' backgrounds enlarged a little, as lazer's), all reversed on Back, with the title screen's own interface (bars, music controls, user panel, tip) fading in under song select's as it goes; the mod selection as a panel sliding up from the bottom (in song select, from behind its bottom bar) over the darkened screen (no row labels, "Mods" instead of its description, the multiplier's label above it and its colour changing faster, Double Time's / Half Time's multiplier following the speed set (in play too), Reset All Mods / Close as icons beside the multiplier, the speed slider at its right, a "+" after the add-on mods opening Options at the Add-ons section, a click above it closes it; song select's bottom bar buttons stay in use and close it, the cookie half under the edge meanwhile and the Mods button lit as if hovered; osu!direct opened from the title screen is a panel sliding in from the right over it, the title screen running on behind, blurred and darkened, in place of osu!direct's own background; it covers what Options' panel leaves free (at least 510 units, its search box narrower to fit), a click beside it goes back, and it carries the title screen's osu!direct tab out and back on its left edge, with a soft shadow off that edge as Options' has (not behind the tab); the osu!direct downloads panel's background a gradient (clear at its left edge to black 0.75 at the right); song select's mode menu a fan of tilted discs out of the Mode button, like a stack in the Mac's Dock, the picked one turning upright on its way into the Mode button's icon (bouncing from the pick on; the button's icons are a reel of the modes in order, springing past the new one and back, fading at the button's sides, with Ctrl+1-4 too), a copy of its icon zooming out of its place as it fades and the big background icon cross-fading to it, osu!(lazer)'s sound for each mode in place of the click with the music ducked under it (files fetched from ppy's osu-resources into `Data/lazer-ui`; game binary, `ruleset_sounds`), closing as the switch back starts, song select's bars and what's on them fading as they slide in the switch with the title screen (a skin's bar art can be taller than the slide); every list's scrollbar thumb a pill (song select, the chat and its user list, osu!direct and its downloads panel, collections, Jump To, the ranking screen); a title too long for an osu!direct result / Import row scrolling in the room before the creator's name instead of running under it)
//!
//! Not covered (they replace things the port can't do as stable does, or are platform glue): the "Not implemented" notice, the
//! beatmap mirror, the colour picker notice, and the browser / Wii U builds.

pub mod addons;
pub mod beatmap_links;
pub mod brightness;
pub mod cookie;
pub mod hud_layout;
pub mod inactive_volume;
#[cfg(feature = "window")]
pub mod intro_card;
pub mod intro_triangles;
pub mod intro_welcome;
pub mod nxui;
pub mod source_ratings;
pub mod source_thumbs;
pub mod speed_stars;

/// Stable's supporter-only skin parts (the skin's `menu-background.jpg`, `welcome_text`, "welcome" / "seeya" voices, menu visualiser
/// `MenuGlow`): osmium gives them to everyone; with `extras` off only a signed-in supporter gets them, as in stable (permission 4).
pub fn supporter_skin() -> bool {
    enabled() || crate::bancho::supporter()
}

/// Whether osmium's own features are on (unless `LEGACY` is set to anything but "" / "0"). Read once.
pub fn enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("LEGACY").map_or(true, |v| v.is_empty() || v == "0"))
}
