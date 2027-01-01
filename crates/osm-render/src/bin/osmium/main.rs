//! usage: [OSU_PATH=<osu! install>] [OSMIUM_DATA=<data folder>] osmium [map.osu] [w h]      (needs `--features window`; no OSMIUM_DATA = the per-user data folder, see `default_dir`)
//!        osmium --frame|--skinned|--menu|--video|--edit ...   (headless frame / video dumps, see `view.rs`)
//! Without a map: title screen + menu; Play > Solo opens song select (↑↓ difficulty, ←→ set, Enter / click the selected panel plays, Esc back),
//! which comes back after each play. The first menu plays stable's intro ("welcome to osu!"); Exit plays the outro ("see ya", fade to black). With a map: straight into that map.
//! Fullscreen (borderless) when the cfg says `Fullscreen = 1` (default) and no [w h] is given; Alt+Enter (menu / song select) toggles. The window is resizable (frames are re-rendered at the new size). Z / X (the osu! click bindings, or the mouse buttons) hit, Esc leaves. OSM_MODS=<bitmask> sets the starting mods (song select's mod selection changes them),
//! OSM_AUDIO_LATENCY=<ms> the assumed output latency (default 100).
//! Linux: native Wayland when the session has it (pens through the tablet protocol); OSM_X11=1 uses X11 / XWayland.
//! Gameplay: input is polled every ~1 ms and judged live (`judge::Session`); a render thread records the draw list of the latest snapshot, the main thread submits it to the GPU (`osm_render::window`, GLES2); audio goes through `osm_audio::Engine`.
#![windows_subsystem = "windows"]
mod direct_screen;
mod discord;
mod downloads;
mod edit;
mod featured;
mod frame;
mod library;
mod menu_banner;
mod menu_screen;
mod multi;
mod online;
mod online_ui;
mod platform;
mod play;
mod rank;
mod scores;
mod seasonal;
mod select_screen;
#[cfg(all(unix, not(target_os = "android")))]
mod single_instance;
mod view;
mod wizard;

use direct_screen::*;
use edit::*;
use frame::*;
use library::*;
use menu_screen::*;
use online_ui::*;
use platform::*;
use play::*;
use rank::*;
use select_screen::*;
use wizard::*;
mod extras;
use addons::*;
use extras::{
    addons, export, hdr_output, lazer_intro, multi_threaded, object_target, preview_speed,
    user_rates,
};

use osm_assets::{Resources, SkinLookup};
use osm_beatmap::judge::{Input, Opts, Session};
use osm_render::bindings::{
    BOSS_KEY, DECREASE_OFFSET, DISABLE_MOUSE, FRAME_LIMITER, FRUITS_DASH, FRUITS_LEFT,
    FRUITS_RIGHT, INCREASE_OFFSET, MANIA_FASTER, MANIA_SLOWER, OSM_LEFT, OSM_RIGHT, OSM_SMOKE,
    PAUSE, QUICK_RETRY, SCREENSHOT, SKIP, TAIKO_INNER_LEFT, TAIKO_INNER_RIGHT, TAIKO_OUTER_LEFT,
    TAIKO_OUTER_RIGHT, TOGGLE_SCOREBOARD, VOLUME_DOWN, VOLUME_UP,
};
use osm_render::window::{Display, KeyCode as Key, MouseButton, Window};
use osm_render::{
    menu,
    notification::{self, Notifications},
    options::{self, Options},
    volume::{self, Volume},
    Scene,
};
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
        mpsc, Arc, Mutex,
    },
    time::{Duration, Instant},
};

/// stable's `UseHighResolutionSprites`: the `@2x` art for windows at least 800 px high (or cfg HighResolution), never with cfg LowResolution
/// or a GPU limited to 2048 px textures
fn use_hires(height: usize, cfg: &options::Cfg, max_texture: i32) -> bool {
    (height >= 800 || cfg.bool("HighResolution", false))
        && !cfg.bool("LowResolution", false)
        && max_texture > 2048
}

/// `vol`: the volume overlay, on the `t0` clock (shared by every screen so its timers survive screen changes)
/// `skin_dir`: the cfg's `Skin` folder (`None` = Default); `sample_dir`: the same when `SkinSamples` is on; both change with `reskin`
/// A leaderboard download's result: a reply (request token, body; None: failed) or an avatar.
enum LbGot {
    Scores(u64, Option<String>),
    Avatar(i32, Option<osm_assets::Image>),
}

struct Ctx<'a> {
    inst: &'a Path,
    builtin: &'static [&'static Resources],
    sprites: RefCell<Arc<osm_render::skinned::Sprites>>,
    skin_dir: RefCell<Option<PathBuf>>,
    sample_dir: RefCell<Option<PathBuf>>,
    /// ModManager's mods: OSM_MODS at start, then the mod selection's
    mods: std::cell::Cell<i32>,
    vol: RefCell<Volume>,
    t0: Instant,
    /// centre message box (e.g. for the DisableMouseButtons toggle, F10)
    notice: RefCell<osm_render::notice::Notice>,
    /// FPS counter (cfg `FpsCounter`), fed once per presented frame; `mode`: the screen running (set by `volume`, for the counter's target rate)
    fps: RefCell<osm_render::fps::Fps>,
    mode: std::cell::Cell<volume::Mode>,
    /// the frame limiter (pacing every screen's frames to the counter's target rate); `paused`: the play is paused / on the fail menu
    /// (stable then runs at the menu rate)
    limiter: RefCell<Limiter>,
    paused: std::cell::Cell<bool>,
    /// one-shot UI sounds that must outlive the screen playing them (pause menu Retry / Back clicks: the play ends at the fade's end)
    ui_sfx: osm_audio::Engine,
    /// global tooltip, fed from the options panel's hovered row (the only tooltip source ported)
    tip: RefCell<osm_render::tooltip::Tooltip>,
    /// bottom-right notifications; `warned_mouse`: the DisableMouseButtons reminder was shown (once per run, like stable)
    notes: RefCell<Notifications>,
    warned_mouse: std::cell::Cell<bool>,
    /// errors stable soft-handles (`osm_render::notification::soft_error`)
    soft_errors: RefCell<osm_render::notification::SoftErrors>,
    /// the "interface is disabled" reminder was shown (once per run, like stable)
    warned_interface: std::cell::Cell<bool>,
    /// RawInput / MouseSpeed as of the last frame, for stable's change hooks (starts as (off, 1) so the load-time check runs once)
    raw_cfg: std::cell::Cell<(bool, f64)>,
    /// options panel; its `cfg` holds every setting (osu!.cfg + osu!.<user>.cfg)
    opts: RefCell<Options>,
    /// global dialogs (`GameBase.ShowDialog`): any screen queues one with `dialogs.borrow_mut().show(..)` and reads the clicked option's id
    /// from `dialog_pick` after `volume`; `dialog_buttons`: last frame's mouse buttons (click edges)
    dialogs: RefCell<osm_render::dialog::Dialogs>,
    /// osmium's "Select intro track": the Jump To window over the options, its rows' song folders, and the picked row
    intro_pick: RefCell<(osm_render::jump_to::JumpTo, Vec<PathBuf>, Option<usize>)>,
    /// osmium's beatmap source: the custom folder being picked (`extras::beatmap_source`)
    source_pick: RefCell<extras::beatmap_source::FolderPick>,
    /// The intro track's .osu while it's the menu's track: song select picks a random map instead of it (taken there).
    intro_track: RefCell<Option<PathBuf>>,
    /// an intro track picked on the main menu: its .osu (`None`: reset, the Triangles intro's own track) and the song time to start
    /// it at (the menu plays it as its music)
    intro_play: RefCell<Option<(Option<PathBuf>, f64)>>,
    /// Options > Input > Key Bindings (a dialog of its own: takes all input while open); osu!mania layout likewise
    keybinds: RefCell<osm_render::keybinds::KeyBindings>,
    mania_layout: RefCell<osm_render::mania_layout::ManiaLayout>,
    /// beatmap options' collections dialog (song select reads its events)
    collections: RefCell<osm_render::collections::CollectionDialog>,
    /// Options' account creation dialog, the replies to its requests ((dialog id, check only, username, email, password), reply),
    /// and osu!.db's player name at start-up (the account the "one account per person" warning names)
    account: RefCell<osm_render::account::AccountDialog>,
    account_replies: (mpsc::Sender<AccountReply>, mpsc::Receiver<AccountReply>),
    last_username: String,
    /// the skin's files changed on disk (skin.ini saved): reload it at the next `reskin`
    force_reskin: std::cell::Cell<bool>,
    /// counts those changes (`skin_edited`): sprites loaded before one are out of date though the skin's folder is the same
    skin_gen: std::cell::Cell<u32>,
    /// cfg `Skin` as of the last `chosen_skin`
    skin_name: RefCell<String>,
    /// a skin being loaded by `reskin_bg`: its folder, the resolution it is loaded for, where the result arrives
    #[allow(clippy::type_complexity)]
    skin_load: RefCell<
        Option<(
            Option<PathBuf>,
            bool,
            mpsc::Receiver<(
                Option<osm_render::skinned::Sprites>,
                Box<dyn std::any::Any + Send>,
            )>,
        )>,
    >,
    /// the next screens' sprites, loading while the play fades out (`preload_select`)
    preload: RefCell<Option<Preload>>,
    /// song select's mod selection (a dialog of its own, like the key bindings)
    mod_select: RefCell<osm_render::modselect::ModSelect>,
    dialog_pick: std::cell::Cell<Option<&'static str>>,
    dialog_buttons: std::cell::Cell<i32>,
    /// the panel took this frame's input (screens then ignore their keys too)
    opts_took: std::cell::Cell<bool>,
    /// NXUI: the mods panel is all that has the mouse, so song select's bottom bar may still use it
    bar_free: std::cell::Cell<bool>,
    /// cfg `Fullscreen` as last applied to the window (a command-line size stays independent: only a cfg *change* applies); `resizing`: the
    /// transition `present` runs to apply a change is in progress
    fullscreen: std::cell::Cell<bool>,
    resizing: std::cell::Cell<bool>,
    /// `use_hires` for the window's current height; `hires_applied`: the value the loaded sprites use (`reskin` reloads on a change, like
    /// stable's texture reload on a resize); `max_texture`: GL_MAX_TEXTURE_SIZE
    hires: std::cell::Cell<bool>,
    hires_applied: std::cell::Cell<bool>,
    max_texture: i32,
    /// in play: the Player's bloom update runs this frame (loaded, not paused, no fade-out), so it decides over a screen fade's pass
    player_bloom: std::cell::Cell<bool>,
    /// screen transition: black overlay level 0..140 (100 = opaque), state, ms of the last `present`
    fade: std::cell::Cell<(f64, Fade, f64)>,
    /// music level 10..100: dips while fading out, recovers after; the fade-out leaves gameplay
    music_k: std::cell::Cell<f64>,
    leaving_play: std::cell::Cell<bool>,
    /// the Exit transition runs over a screen other than the menu (`start_exit`)
    exiting: std::cell::Cell<bool>,
    /// wall ms the Exit transition started
    exit_at: std::cell::Cell<f64>,
    /// Boss key: the master volume to restore and whether the window has been away since; `boss_pause`: the play should pause
    boss: std::cell::Cell<Option<(i32, bool)>>,
    boss_pause: std::cell::Cell<bool>,
    /// osmium's fade to the inactive window's volume
    inactive_vol: std::cell::Cell<osm_render::extras::inactive_volume::Fade>,
    /// osmium's test crash: when Ctrl + ` went down, and the countdown number last shown (0: none yet)
    crash_hold: std::cell::Cell<Option<(f64, i32)>>,
    /// the level only recovers while below this (100; the ranking screen: 50)
    music_cap: std::cell::Cell<f64>,
    /// last UI sound let through `ui_sound` (ms of `t0`)
    ui_last: std::cell::Cell<f64>,
    /// the window had focus at the last present (stable's `IsActive`)
    active: std::cell::Cell<bool>,
    /// menu / song-select sounds, decoded once (`Bank::preload`)
    bank: osm_audio::Bank<'a>,
    /// song select's beatmap list: scanned on a thread from startup (stable reads osu!.db at boot, not when song select opens), kept across plays
    sets: RefCell<Vec<Vec<osm_render::select::Diff>>>,
    /// song select's preview music when Play was chosen: it keeps playing into the Player, fading out while the map loads
    preview: RefCell<Option<osm_audio::Engine>>,
    /// stable's `Player.Playing`: inside the active play window (first object − preempt to last end + the 50 window), not in a break,
    /// not paused / failed / passed, not watching; set by `game` every frame
    playing: std::cell::Cell<bool>,
    /// song select after Play and its clock's origin, drawn under the player for its 1000 ms outro (`select::SongSelect::start_play`)
    outro: RefCell<Option<(osm_render::select::SongSelect, Instant)>>,
    /// a screen's bloom pass for this frame, drawn by `present` over everything (stable's runs after the whole frame)
    bloom: std::cell::Cell<Option<(f32, f32)>>,
    /// the last play was left by the pause / fail menu's Retry (the drawer then opens without sliding); a tooltip from the play screen
    retry_from_play: std::cell::Cell<bool>,
    /// stable's per-map `DimLevel` (this session; folders): set by the dim slider when it differs from the global dim, and to the
    /// slider's value when a play with visual-settings changes ends
    dim_level: RefCell<std::collections::HashMap<PathBuf, i32>>,
    /// the last play's submitted mods gained TouchDevice (its ranking shows and keeps them); the last play was submitted (stable's
    /// `Score.Submit` ran: its ranking waits for the results); the last complete submission's map and answer
    touch_device: std::cell::Cell<bool>,
    submitting: std::cell::Cell<bool>,
    /// beatmap sets made online favourites this session (stable's `Beatmap.OnlineFavourite`)
    favourite_sets: RefCell<std::collections::HashSet<i32>>,
    submission: RefCell<Option<((String, u8), Option<String>)>>,
    /// stable's play and retry counters: plays this session, retries in a row (counted as a play screen ends, not while watching)
    play_count: std::cell::Cell<i32>,
    retry_count: std::cell::Cell<i32>,
    /// frames presented since the start (stable's TotalFramesRendered)
    frames: std::cell::Cell<u64>,
    /// stable's "replay to end" flag: a watched replay reached its last frame this session (or a failed play is watched from its menu); replays fail before their end only once it is set
    replay_to_end: std::cell::Cell<bool>,
    play_tip: RefCell<Option<String>>,
    scan: std::cell::Cell<Option<std::thread::JoinHandle<Vec<Vec<osm_render::select::Diff>>>>>,
    /// the Songs/ watcher; song select imports before it opens; leave song select to reopen it (F5, a drop)
    watch: osm_assets::import::Watch,
    import_pending: std::cell::Cell<bool>,
    reimport: std::cell::Cell<bool>,
    /// F5's full process; the changed folders to read again; bumped when the library
    /// changed (the menu reloads its track list and count); a dropped skin leaves gameplay / ranking for the menu
    full_import: std::cell::Cell<bool>,
    changed: RefCell<Vec<PathBuf>>,
    /// Songs/ folders whose changes the watcher ignores, until (game ms; stable turns its watcher off while a map updates)
    watch_mute: RefCell<Vec<(PathBuf, f64)>>,
    /// song select's beatmap options picked Edit: the map it returns opens in the editor, not in play
    edit_next: std::cell::Cell<bool>,
    /// song select was opened by the menu's Edit button: picking a map edits it (until song select is left with Back)
    edit_select: std::cell::Cell<bool>,
    /// NXUI: the title screen <-> song select switch without the black fade (`cut`), and what the title screen hands over for it
    seamless: std::cell::Cell<bool>,
    nxui_hand: RefCell<Option<osm_render::extras::nxui::Handoff>>,
    /// NXUI: the playing map's background, loading on the title screen for song select (its path and the load)
    nxui_bg: RefCell<
        Option<(
            std::path::PathBuf,
            std::thread::JoinHandle<Option<std::sync::Arc<osm_assets::Image>>>,
        )>,
    >,
    /// the editor's test play (F5): the song time it starts at (stable's TestMode / TestTime)
    test_time: std::cell::Cell<Option<i32>>,
    /// the last map an import added, selected when song select opens next
    // shortcut: only imports set it; stable also sets it for maps the startup scan finds that the database lacks, do that when the scan reports them
    last_added: RefCell<Option<PathBuf>>,
    library_gen: std::cell::Cell<u32>,
    /// the music player's list (stable's `BeatmapManager.Beatmaps`), kept in memory and made again only when `library_gen` moves
    menu_maps: RefCell<Option<(u32, Vec<osm_render::menu::SongEntry>)>>,
    /// `menu-background-N` index, 0 = not picked yet (stable keeps it for the session)
    menu_bg: std::cell::Cell<u32>,
    seasonal: RefCell<seasonal::Seasonal>,
    to_menu: std::cell::Cell<bool>,
    /// the running import (`start_import`)
    import_job: RefCell<Option<ImportJob>>,
    /// first-run beatmap downloads, decided on the first menu load (`featured::start`)
    featured: std::cell::OnceCell<()>,
    /// the bancho connection and its overlays (`poll_online`); `now_playing`: the play's (display title, MD5, beatmap id, mode) and the
    /// replay's player when watching, for the status sent to the server
    online: RefCell<OnlineUi>,
    /// Discord Rich Presence (`poll_discord`)
    discord: RefCell<discord::Discord>,
    /// the session's online leaderboards (lent to song select), their downloads' results
    leaderboards: RefCell<osm_render::leaderboard::Session>,
    lb_chan: (
        std::sync::mpsc::Sender<LbGot>,
        std::sync::mpsc::Receiver<LbGot>,
    ),
    /// maps (MD5, mode) whose leaderboard a score submission emptied since song select last looked
    submitted: RefCell<Vec<(String, u8)>>,
    /// the chat and the osu!Bancho users panel (F8 / F9); the user a profile dialog is about; the menu is idle
    chat: RefCell<osm_render::chat::Chat>,
    profile_user: std::cell::Cell<i32>,
    menu_idle: std::cell::Cell<bool>,
    /// the main menu's Jump To window is open (a dialog for the volume control)
    menu_dialog: std::cell::Cell<bool>,
    last_input: std::cell::Cell<f64>,
    /// for the chat's bottom buttons in Play: (the intro skip window or the outro skip is on, the music is paused (the pause menu or
    /// Easy's recovery) and no resume click is awaited)
    chat_play: std::cell::Cell<(bool, bool)>,
    /// a leaderboard replay to watch next: its inputs, mods and seed
    /// the next watched replay as an .osr file's bytes (osmium's Export button renders it); video exports running: (process, video, temp .osr,
    /// its latest progress)
    watch_osr: RefCell<Option<Vec<u8>>>,
    renders: RefCell<
        Vec<(
            std::process::Child,
            PathBuf,
            PathBuf,
            Arc<Mutex<Option<(export::Stage, u32)>>>,
        )>,
    >,
    watch_replay: RefCell<Option<(Vec<Input>, i32, i32, String, i32, (i64, bool))>>,
    /// an opened .osr's ranking to show (its map, the
    /// score, the map's local + online offsets): song select opens it before anything else
    open_replay: RefCell<Option<(PathBuf, osm_db::Score, i32)>>,
    /// the watched replay's player (the next play's marquee and status)
    watch_player: RefCell<Option<String>>,
    /// the watched replay's score version (its mania scroll speeds)
    watch_version: std::cell::Cell<Option<i32>>,
    /// the watched replay's online score id and whether it came from the online rankings (its comments' target)
    watch_online: std::cell::Cell<(i64, bool)>,
    /// the watched score's date (.NET ticks)
    watch_date: std::cell::Cell<Option<i64>>,
    /// the game cursor's fade: (shown, since, alpha then)
    game_cursor: std::cell::Cell<(bool, f64, f32)>,
    /// input isn't handled (stable's `InputManager.HandleInput` off: the welcome sequence)
    no_input: std::cell::Cell<bool>,
    /// the background save's state
    bg_save: std::cell::Cell<BgSave>,
    now_playing: RefCell<Option<(String, String, i32, u8, Option<String>)>>,
    /// osu!direct downloads, the right-edge panel listing them, the download a cancel prompt is about; `in_direct`: osu!direct is up
    downloads: RefCell<downloads::Downloads>,
    dl_panel: RefCell<osm_render::downloads::Panel>,
    dl_abort: std::cell::Cell<Option<u64>>,
    in_direct: std::cell::Cell<bool>,
    /// osu!direct row downloads: their sets (for the start / finish messages), started / finished ones for the open screen, the map a
    /// re-download prompt is about, "Go to map" picked, the dialog's preview (set, engine, length)
    row_dls: RefCell<std::collections::HashSet<u32>>,
    dl_events: RefCell<Vec<(u32, Option<bool>)>>,
    /// imports from osu!(stable) / osu!(lazer): the copy threads' messages, finished sets for the open osu!direct, the beatmap dialog's Import picks
    /// the Import tab's rows in the osu!direct panel (ticked / importing sets) and clicks on them (unticks)
    import_rows: RefCell<Vec<osm_render::downloads::Item>>,
    import_unpicks: RefCell<Vec<u64>>,
    import_chan: (mpsc::Sender<CopyMsg>, mpsc::Receiver<CopyMsg>),
    /// skins are being imported (`extras::skin_import`)
    skins_importing: std::cell::Cell<bool>,
    import_events: RefCell<Vec<(osm_render::direct::Source, String, bool)>>,
    import_progress: RefCell<Vec<(osm_render::direct::Source, String, f64)>>,
    import_picks: RefCell<Vec<String>>,
    redownload: RefCell<Option<(osm_render::direct::OnlineMap, bool)>>,
    /// osu!direct's beatmap pickup (an opened replay's missing map) and the beatmap dialog's downloads, on whatever screen is up
    pickup: (mpsc::Sender<Pickup>, mpsc::Receiver<Pickup>),
    /// the set ids of the library song select holds while it runs (`ctx.sets` is lent to it)
    lent_set_ids: RefCell<Option<std::collections::HashSet<u32>>>,
    /// song select left for osu!direct (an empty library, signed in as a supporter)
    direct_next: std::cell::Cell<bool>,
    /// the Player's loader is running (stable's `BackgroundLoading`: the frame rate may run slowly)
    bg_loading: std::cell::Cell<bool>,
    /// the map `/np` was last set for, and whether as played
    np_path: RefCell<Option<(PathBuf, bool)>>,
    goto_set: std::cell::Cell<Option<(u32, u32)>>,
    preview_audio: RefCell<Option<(u32, osm_audio::Engine, f64)>>,
    /// an import preview's song-select fades (`start_preview`): its level and start (`None`: osu!direct's, full volume as stable's), one
    /// fading out (engine, level), the next waiting for that fade (set, music, start, length), the last tick
    preview_fade: std::cell::Cell<Option<(f64, f64)>>,
    preview_out: RefCell<Option<(osm_audio::Engine, f64)>>,
    preview_next: RefCell<Option<(u32, Arc<osm_audio::Music>, f64, f64)>>,
    preview_t: std::cell::Cell<f64>,
    /// the screen's music is paused for that preview (`preview_hold`)
    preview_held: std::cell::Cell<bool>,
    /// cursor ripples (spawn ms of `t0`, window px); the drawn cursor history's clock last frame; set by the play loop each frame:
    /// (the Player's idle-cursor state, watching a replay / Auto)
    ripples: RefCell<Vec<(f64, (f32, f32))>>,
    ripple_clock: std::cell::Cell<Option<i32>>,
    ripple_play: std::cell::Cell<(bool, bool)>,
    /// this frame's balance for the UI sounds stable plays positionally (`ui_voice`)
    ui_pan: std::cell::Cell<f32>,
    /// the screen running (set before each `volume`); `reload`: stable's `ChangeMode(Unknown)`, the screen re-enters itself (menu, song
    /// select); `lib_op`: an Options > Maintenance action waiting for song select, which holds the library while it runs
    screen: std::cell::Cell<Screen>,
    reload: std::cell::Cell<bool>,
    lib_op: std::cell::Cell<Option<LibOp>>,
    /// md5s of maps the server refused as unsubmitted while song select held the library; it marks them
    unsubmitted: RefCell<Vec<String>>,
    /// beatmap folders and .osu files deleted this session, dropped from osu!.db at its next write (`save_db`)
    db_deleted: RefCell<Vec<PathBuf>>,
    /// Songs/' folder + file count osu!.db is to keep (stable's `FolderFileCount`; `None` until the first import pass or save)
    folder_count: std::cell::Cell<Option<i32>>,
    /// Options > Skin > Preview: the map Auto plays next, from the screen running (`Player.StartAutoplay`), and stable's replay start time
    /// (the song ms that play starts at, taken by `game`)
    preview_play: RefCell<Option<PathBuf>>,
    replay_start: std::cell::Cell<i32>,
    /// where the map's music was when the play (true) or its ranking screen (false) closed: song select may continue from there
    play_exit: std::cell::Cell<Option<(f64, bool)>>,
    /// AutomaticCursorSizing's cursor factor for the play running (1 when off / not osu!)
    cursor_auto: std::cell::Cell<f32>,
    /// the screen setup applied to the window; Fullscreen / Letterboxing as last seen (stable's change hooks); the monitor's modes; a
    /// command-line size (then a plain window of it)
    display: std::cell::Cell<Option<Setup>>,
    screen_cfg: std::cell::Cell<(bool, bool)>,
    modes: Vec<(u32, u32)>,
    fixed_size: Option<(usize, usize)>,
    /// fullscreen left for the desktop while unfocused (alt-tab), put back on focus; the options panel was open last frame
    away: std::cell::Cell<bool>,
    opts_shown: std::cell::Cell<Option<bool>>,
    /// CompatibilityContext as last seen (a change restarts the game) and the restart pending
    compat: std::cell::Cell<bool>,
    threaded: std::cell::Cell<bool>,
    hdr: std::cell::Cell<bool>,
    restart: std::cell::Cell<bool>,
    /// the hit object brightness's light factor for the play running (1 outside one; `object_target`)
    object_k: std::cell::Cell<f32>,
    /// the next `game` watches the replay of the play just finished: it keeps that play's DT / HT rates
    keep_rates: std::cell::Cell<bool>,
    /// Options > Audio > Offset wizard was clicked (the menu / song select open it)
    offset_wizard: std::cell::Cell<bool>,
    /// DetectPerformanceIssues' background-app scan: on (shared with its thread) and what it found
    perf_scan: Arc<AtomicBool>,
    perf_found: Mutex<mpsc::Receiver<&'static str>>,
    /// osmium's add-ons: what they asked for before the next frame; an add-on's ruleset is playing
    addons_out: RefCell<Vec<osm_render::extras::addons::Out>>,
    in_ruleset: std::cell::Cell<bool>,
    /// multiplayer: the session (lobby / match state), where its packets send the game, a match asking for its password, users
    /// whose presence and avatar were asked for, the chat was open when the lobby opened (stable's `chatOpenOnStart`), the map the
    /// lobby opened with (stable's `BeatmapManager.Current`)
    multi: RefCell<osm_render::multi::Session>,
    multi_goto: std::cell::Cell<Option<multi::MultiGoto>>,
    /// a match was joined from outside multiplayer (an invite, Discord): the screens make way for match setup
    multi_join: std::cell::Cell<bool>,
    multi_ask: RefCell<Option<osm_render::multi::Match>>,
    multi_asked: RefCell<Vec<i32>>,
    multi_chat_open: std::cell::Cell<bool>,
    multi_map: RefCell<Option<PathBuf>>,
}

/// The screen setup (stable's `GameBase.SetScreenSize` / `ResizeGL` / `OsuGlControl.ResetViewport`): how the window shows the game, the game's
/// size, and its top-left in the window (letterboxing).
#[derive(Clone, Copy, PartialEq, Debug)]
struct Setup {
    display: Display,
    game: (usize, usize),
    at: (i32, i32),
    letterbox: bool,
}

/// The largest video mode (`ResolutionHelper.FindNativeResolution`, from 640x480).
fn native_mode(modes: &[(u32, u32)]) -> (u32, u32) {
    modes.iter().fold((640, 480), |r, &m| {
        if m.0 > r.0 || (m.0 == r.0 && m.1 > r.1) {
            m
        } else {
            r
        }
    })
}

/// The setup the cfg asks for. Writes stable's corrections into the cfg: an unset size (9999) becomes the native resolution (fullscreen)
/// or the desktop's (windowed); letterboxing a game larger than the desktop turns letterboxing off; a fullscreen size the monitor has
/// no mode for falls back to the desktop's (true returned: stable's "resolution change failed" message). `fixed`: the command line's size.
fn screen_setup(
    cfg: &mut options::Cfg,
    desktop: (u32, u32),
    modes: &[(u32, u32)],
    fixed: Option<(usize, usize)>,
) -> (Setup, bool) {
    if let Some((w, h)) = fixed {
        return (
            Setup {
                display: Display::Windowed(w as u32, h as u32),
                game: (w, h),
                at: (0, 0),
                letterbox: false,
            },
            false,
        );
    }
    let fs = cfg.bool("Fullscreen", true);
    let lb = cfg.bool("Letterboxing", fs);
    let (kw, kh) = if fs {
        ("WidthFullscreen", "HeightFullscreen")
    } else {
        ("Width", "Height")
    };
    let num = |cfg: &options::Cfg, k: &str| {
        cfg.str(k)
            .and_then(|v| v.trim().parse::<u32>().ok())
            .unwrap_or(9999)
    };
    let (mut w, mut h) = (num(cfg, kw), num(cfg, kh));
    if w == 9999 || h == 9999 {
        (w, h) = if fs { native_mode(modes) } else { desktop };
        cfg.set(kw, w.to_string());
        cfg.set(kh, h.to_string());
    }
    if lb && (w > desktop.0 || h > desktop.1) {
        cfg.set("Letterboxing", "0".into());
        return screen_setup(cfg, desktop, modes, fixed);
    }
    let mut failed = false;
    if fs && !lb && !modes.is_empty() && !modes.contains(&(w, h)) {
        (w, h) = desktop;
        cfg.set(kw, w.to_string());
        cfg.set(kh, h.to_string());
        failed = true;
    }
    // no taller than 0.8 of the width
    let h = h.min((w as f32 * 0.8) as u32);
    let client = if lb { desktop } else { (w, h) };
    // a window covering the desktop is borderless at its corner
    let display = if fs && !lb {
        Display::Exclusive(w, h)
    } else if client.0 >= desktop.0 && client.1 >= desktop.1 {
        Display::Borderless
    } else {
        Display::Windowed(client.0, client.1)
    };
    let at = if lb {
        let (px, py) = (
            cfg.num("LetterboxPositionX", 0.0)
                .clamp(-100.0, 100.0)
                .trunc() as f32,
            cfg.num("LetterboxPositionY", 0.0)
                .clamp(-100.0, 100.0)
                .trunc() as f32,
        );
        (
            ((desktop.0 as f32 - w as f32) / 2.0 * (100.0 + px) / 100.0) as i32,
            ((desktop.1 as f32 - h as f32) / 2.0 * (100.0 - py) / 100.0) as i32,
        )
    } else {
        (0, 0)
    };
    (
        Setup {
            display,
            game: (w as usize, h as usize),
            at,
            letterbox: lb,
        },
        failed,
    )
}

/// The settings this device can't use, greyed out in the options panel: HDR output where the window can't show it, the hit object
/// brightness without a screen brightness to control, and on Android,
/// the browser, the Wii U and macOS what their windows, input and audio can't do (one GL kind, no raw mouse, no confining the pointer,
/// always fullscreen, no device list).
fn unavailable_options(win: &Window) -> Vec<&'static str> {
    #[cfg(not(any(target_os = "wasi", target_os = "cafe")))]
    let hdr = win.hdr_possible();
    #[cfg(any(target_os = "wasi", target_os = "cafe"))]
    let hdr = {
        let _ = win;
        false
    };
    let mut off = vec![];
    if !hdr {
        off.push("HdrOutput")
    }
    if !osm_render::extras::brightness::supported() {
        off.push("HitObjectLevel")
    }
    if cfg!(any(
        target_os = "android",
        target_os = "wasi",
        target_os = "cafe"
    )) {
        off.extend([
            "CompatibilityContext",
            "RawInput",
            "AbsoluteToOsuWindow",
            "AudioDevice",
        ])
    }
    if cfg!(any(
        target_os = "android",
        target_os = "cafe",
        target_os = "macos"
    )) {
        off.push("ConfineMouse")
    }
    if cfg!(any(target_os = "android", target_os = "cafe")) {
        off.extend(["Fullscreen", "MinimiseOnAltTabFullscreen", "Tablet"])
    }
    off
}

/// Options > Graphics > resolution list (`Options.UpdateResolutions`): the monitor's modes, sorted, deduplicated, under 800x600 dropped
/// (stable's loop never checks the last one), plus a standard set when windowed or letterboxed; 4:3-or-narrower ones under a "standard"
/// header, wider under "widescreen". Fullscreen lists sizes up to the native height ("(native)" on it), windowed sizes up to the desktop
/// ("(borderless)" on the desktop's). The current size is picked; one not in the list is added as custom (an unset 9999: the last one).
fn resolution_options(
    modes: &[(u32, u32)],
    fs: bool,
    lb: bool,
    desktop: (u32, u32),
    current: (u32, u32),
    l: impl Fn(&str) -> String,
) -> (Vec<(String, String)>, String) {
    let tidy = |v: &mut Vec<(u32, u32)>| {
        v.sort();
        let mut i = 0;
        while i + 1 < v.len() {
            if v[i].0 < 800 || v[i].1 < 600 || v[i] == v[i + 1] {
                v.remove(i);
            } else {
                i += 1
            }
        }
    };
    let mut res = modes.to_vec();
    if res.is_empty() {
        return (vec![], String::new());
    }
    tidy(&mut res);
    let native = *res.last().unwrap();
    if !fs || lb {
        res.extend([
            (800, 600),
            (1024, 768),
            (1280, 960),
            (1600, 1200),
            (1920, 1440),
            (2560, 1920),
            (1024, 600),
            (1280, 800),
            (1366, 768),
            (1440, 900),
            (1680, 1050),
            (1920, 1080),
            (1920, 1200),
            (2560, 1440),
            (2560, 1600),
        ]);
        tidy(&mut res);
    }
    let name = |r: (u32, u32)| format!("{}x{}", r.0, r.1);
    let mut out = vec![];
    for (wide, header) in [
        (false, "Options_Graphics_ResolutionStandard"),
        (true, "Options_Graphics_ResolutionWidescreen"),
    ] {
        let group: Vec<_> = res
            .iter()
            .copied()
            .filter(|r| (r.0 as f32 * 3.0 / (r.1 as f32 * 4.0) > 1.0) == wide)
            .collect();
        if group.is_empty() {
            continue;
        }
        out.push((l(header), options::DROP_HEADER.to_string()));
        for r in group {
            if fs {
                if r.1 <= native.1 {
                    out.push((
                        format!(
                            "{}{}",
                            name(r),
                            if r == native {
                                format!(" {}", l("Options_Graphics_ResolutionNative"))
                            } else {
                                String::new()
                            }
                        ),
                        name(r),
                    ))
                }
            } else if r.0 <= desktop.0 && r.1 <= desktop.1 {
                out.push((
                    format!(
                        "{}{}",
                        name(r),
                        if r == desktop {
                            format!(" {}", l("Options_Graphics_ResolutionBorderless"))
                        } else {
                            String::new()
                        }
                    ),
                    name(r),
                ));
            }
        }
    }
    let cur = name(current);
    if !out.iter().any(|o| o.1 == cur) {
        if current.0 == 9999 {
            return (out, name(*res.last().unwrap()));
        }
        out.push((
            format!("{cur} ({})", l("Options_Graphics_CustomResolution")),
            cur.clone(),
        ));
    }
    (out, cur)
}

/// Track switches off the game thread. Stable opens the audio as a BASS stream (`BASS_StreamCreateFileUser`, decode on
/// demand), a few ms on the game thread; `menu::load_track` opens the song and reads its header, so it runs here. The newest
/// request wins (older results are dropped, like stable's background loads).
struct Loader {
    tx: mpsc::Sender<(u64, Option<menu::Track>)>,
    rx: mpsc::Receiver<(u64, Option<menu::Track>)>,
    gen: u64,
    /// the track being loaded, and whether it starts at its preview point (song select) or from 0 (title screen)
    want: Option<PathBuf>,
    preview: bool,
    /// back from a play: the music's position then, and whether straight from the Player (`Ctx::play_exit`)
    resume: Option<(f64, bool)>,
}

impl Loader {
    fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            tx,
            rx,
            gen: 0,
            want: None,
            preview: false,
            resume: None,
        }
    }
    fn request(&mut self, p: &Path, preview: bool) {
        self.gen += 1;
        (self.want, self.preview, self.resume) = (Some(p.to_path_buf()), preview, None);
        let (tx, g, p) = (self.tx.clone(), self.gen, p.to_path_buf());
        std::thread::spawn(move || {
            let _ = tx.send((g, menu::load_track(&p)));
        });
    }
    /// The requested track once loaded (`None` inside: it failed), with the song time to start it at and whether that continues
    /// the play's music.
    fn poll(&mut self) -> Option<(Option<menu::Track>, f64, bool)> {
        let mut got = None;
        while let Ok((g, t)) = self.rx.try_recv() {
            if g == self.gen {
                got = Some(t)
            }
        }
        let t = got?;
        self.want = None;
        // stable's song select after a play: straight from the Player only between 10 s in and 10 s before the end, and (either
        // way) before 98 % of the track; otherwise the preview point
        let len = t.as_ref().map_or(0.0, |t| t.music.len_ms());
        let resume = self
            .resume
            .take()
            .filter(|&(at, from_play)| {
                (!from_play || at > 10000.0 && at < len - 10000.0) && at / len < 0.98
            })
            .map(|r| r.0);
        let at = resume.unwrap_or(if self.preview {
            t.as_ref().map_or(0.0, |t| t.preview_ms)
        } else {
            0.0
        });
        Some((t, at, resume.is_some()))
    }
}

/// What a screen's sprites were loaded for: the skin's folder, the resolution and `Ctx::skin_gen`.
type SkinKey = (Option<PathBuf>, bool, u32);

/// What `Ctx::preload_select` is loading, and the skin it is for.
struct Preload {
    skin: SkinKey,
    menu: Option<std::thread::JoinHandle<Option<menu::MenuSprites>>>,
    select: Option<std::thread::JoinHandle<Option<osm_render::select::Loaded>>>,
}

impl Ctx<'_> {
    fn skin_key(&self) -> SkinKey {
        (
            self.skin_dir.borrow().clone(),
            self.hires_applied.get(),
            self.skin_gen.get(),
        )
    }
    /// The skin's files or the images replacing the built-in ones changed under the same skin: everything loaded from them reloads.
    fn skin_edited(&self) {
        self.force_reskin.set(true);
        self.skin_gen.set(self.skin_gen.get().wrapping_add(1))
    }
    /// Fading out to song select: what it and the menu under it load starts now, on other threads, instead of once the screen is black.
    /// Called every frame of the fade, only the first one starts it. Not when leaving for the menu or a skin preview (the skin is about to
    /// change), nor on the Wii U, where the play's sprites and these may not fit in memory together.
    fn preload_select(&self) {
        if self
            .preload
            .borrow()
            .as_ref()
            .is_some_and(|p| p.menu.is_some())
            || self.to_menu.get()
            || self.preview_play.borrow().is_some()
            || cfg!(target_os = "cafe")
        {
            return;
        }
        let (dir, hires, b, bg) = (
            self.skin_dir.borrow().clone(),
            self.hires_applied.get(),
            self.builtin,
            self.menu_bg.get(),
        );
        let skin = || SkinLookup {
            beatmap_dir: None,
            skin_dir: dir.clone(),
            builtin: b,
            hires,
        };
        let (s1, s2) = (skin(), skin());
        *self.preload.borrow_mut() = Some(Preload {
            menu: Some(std::thread::spawn(move || {
                menu::MenuSprites::load(&s1, b, bg)
            })),
            select: Some(std::thread::spawn(move || {
                osm_render::select::SongSelect::load(&s2, b)
            })),
            skin: self.skin_key(),
        });
    }
    /// NXUI: song select opens at once from the title screen (no black fade to load it under), so what it loads is loaded on another
    /// thread while the title screen is up. Called every frame there; starts it again after a skin change.
    fn preload_select_now(&self) {
        let skin = self.skin_key();
        if self
            .preload
            .borrow()
            .as_ref()
            .is_some_and(|p| p.select.is_some() && p.skin == skin)
            || cfg!(target_os = "cafe")
        {
            return;
        }
        let (b, s) = (
            self.builtin,
            SkinLookup {
                beatmap_dir: None,
                skin_dir: skin.0.clone(),
                builtin: self.builtin,
                hires: skin.1,
            },
        );
        *self.preload.borrow_mut() = Some(Preload {
            menu: None,
            select: Some(std::thread::spawn(move || {
                osm_render::select::SongSelect::preload(&s, b)
            })),
            skin,
        });
    }
    /// A part of the preload (waits for it to finish); None without one, or when the skin has changed since.
    fn preloaded<T>(
        &self,
        part: impl FnOnce(&mut Preload) -> Option<std::thread::JoinHandle<Option<T>>>,
    ) -> Option<T> {
        let mut p = self.preload.borrow_mut();
        let p = p.as_mut().filter(|p| p.skin == self.skin_key())?;
        part(p)?.join().ok()?
    }

    /// stable's UI sound call drops a sample within 50 ms of the previous one (one timestamp shared by all
    /// of them), so hovering rows while scrolling does not burst. Callers pass only samples stable sends through it.
    /// A screen's sound name and its balance: stable plays most UI sounds positionally (balance (cursor x / width − 0.5) · 0.4, in play
    /// the playfield cursor's x / 512); a leading '!' marks one it plays centred (buttons' clicks, checkboxes, the carousel, ...).
    fn ui_voice<'a>(&self, n: &'a str) -> (&'a str, f32) {
        match n.strip_prefix('!') {
            Some(b) => (b, 0.0),
            None => (n, self.ui_pan.get()),
        }
    }

    fn ui_sound(&self) -> bool {
        // nothing while the window is inactive (and the throttle clock isn't touched)
        if !self.active.get() {
            return false;
        }
        let now = self.t0.elapsed().as_secs_f64() * 1000.0;
        if now - self.ui_last.get() <= 50.0 {
            return false;
        }
        self.ui_last.set(now);
        true
    }
    /// A new screen starts (from every screen's init): after a fade-out the overlay restarts at 140, so the screen stays black
    /// for 40 levels before fading in.
    fn fade_in(&self, win: &mut Window) {
        win.drop_taps();
        let (v, st, t) = self.fade.get();
        // (after a `cut`: the new screen animates in itself)
        if self.seamless.take() {
            return self.fade.set((0.0, Fade::Idle, t));
        }
        self.fade
            .set((if st != Fade::Idle { 140.0 } else { v }, Fade::In, t));
    }
    /// NXUI: leave the screen at once, without the black fade (the screens animate the switch themselves); the next `fade_in` too.
    fn cut(&self) {
        let (_, _, t) = self.fade.get();
        self.fade.set((0.0, Fade::Done, t));
        self.seamless.set(true);
        self.leaving_play.set(false);
        self.notice
            .borrow_mut()
            .clear(self.t0.elapsed().as_secs_f64() * 1000.0);
    }
    /// Leaving the screen: the overlay rises from where it is; the caller keeps running the old screen until `faded`.
    /// Also stable's screen change: the centre message is cleared.
    fn fade_out(&self, from_play: bool) {
        let (v, _, t) = self.fade.get();
        self.fade.set((v, Fade::Out, t));
        self.leaving_play.set(from_play);
        self.notice
            .borrow_mut()
            .clear(self.t0.elapsed().as_secs_f64() * 1000.0);
    }
    /// A frame of the quick retry hold (`last`: the ms of the one before, NaN at first): holding QuickRetry (or Ctrl+R) raises the
    /// transition overlay +10 per 60 fps frame, releasing (or not `listen`) lowers it -3; true at 100, the screen then being `faded`.
    /// Not while a screen transition runs.
    fn retry_hold(&self, win: &Window, listen: bool, now: f64, last: &mut f64) -> bool {
        let f = if last.is_nan() {
            0.0
        } else {
            (now - *last).clamp(0.0, 100.0) / (1000.0 / 60.0)
        };
        *last = now;
        let (v, st, t) = self.fade.get();
        if st != Fade::Idle {
            return false;
        }
        let ctrl = win.is_key_down(Key::ControlLeft) || win.is_key_down(Key::ControlRight);
        if listen
            && (win.is_xna_down(self.opts.borrow().binds.key(QUICK_RETRY))
                || ctrl && win.is_key_down(Key::KeyR))
        {
            let v = (v.max(0.0) + 10.0 * f).min(100.0);
            let done = v >= 100.0;
            self.fade.set((v, if done { Fade::Done } else { st }, t));
            return done;
        }
        if v > 0.0 {
            self.fade.set(((v - 3.0 * f).max(0.0), st, t))
        }
        false
    }
    /// The screen darkens to `level` (percent) at once and fades back in (the intro skip's flash).
    fn flash(&self, level: f64) {
        let (_, _, t) = self.fade.get();
        self.fade.set((level, Fade::In, t))
    }
    /// The Exit transition over the current screen: the overlay rises 0.6 per 60 fps frame, music volume
    /// (1 − v)³, window opacity min(1, 3 − 3v) (in `present`); the caller plays "seeya" and quits once `faded`.
    /// A screen-setup fade in progress is dropped: its fade back in would cancel the Exit.
    fn start_exit(&self) {
        self.exiting.set(true);
        self.resizing.set(false);
        self.mark_exit();
        self.fade_out(false)
    }
    /// The Exit sequence began (also the menu's own outro): `present` shows the OS pointer and drops raw input from here on.
    fn mark_exit(&self) {
        if self.exit_at.get().is_nan() {
            self.exit_at.set(self.t0.elapsed().as_secs_f64() * 1000.0)
        }
    }
    /// The exit prompt (cfg ConfirmExit, or downloads running); "exit" comes back through `dialog_pick`. The text is hard-coded English in stable.
    fn exit_prompt(&self) {
        use osm_render::dialog::*;
        let o = self.opts.borrow();
        let text = if self.downloading() {
            "Exiting will cancel all active downloads!\nAre you sure you want to exit osu!?"
        } else if self.chat.borrow().unread_private() {
            "You have unread chat messages.\nAre you sure you want to exit osu!?"
        } else {
            "Are you sure you want to exit osu!?"
        };
        self.dialogs.borrow_mut().show(
            Dialog::new(osm_render::extras::addons::brand(text))
                .overlay()
                .opt(o.l("General_Confirm"), YELLOW_GREEN, Some("exit"))
                .opt(o.l("General_Cancel"), ORANGE_RED, None),
        );
    }
    /// Exiting asks first: `force` (Esc / Q, the Exit button with the chat open), ConfirmExit, osu!direct downloads queued or running,
    /// or unread private messages.
    fn exit_needs_confirm(&self, force: bool) -> bool {
        force
            || self.opts.borrow().cfg.bool("ConfirmExit", false)
            || self.downloading()
            || self.chat.borrow().unread_private()
    }
    /// osu!direct downloads queued or running: exiting asks first, whatever ConfirmExit says
    fn downloading(&self) -> bool {
        self.downloads.borrow().active()
    }
    /// The music engine's volume for the transition level (call every frame; the level only moves in `present`).
    fn music_level(&self, e: Option<&osm_audio::Engine>) {
        if let Some(e) = e {
            e.music_volume(
                (self.music_k.get() / 100.0
                    * extras::ruleset_sounds::duck(self.t0.elapsed().as_secs_f64() * 1000.0))
                    as f32,
            )
        }
    }
    /// While the beatmap dialog's preview plays the screen's music is paused (every frame, so a newly started track is too); it goes on
    /// when the preview ends or its dialog closes. Menu and song select (osu!direct has its music paused already).
    fn preview_hold(&self, e: Option<&osm_audio::Engine>) {
        let previewing = self.preview_audio.borrow().is_some()
            || self.preview_out.borrow().is_some()
            || self.preview_next.borrow().is_some();
        if let Some(e) = e {
            if previewing {
                e.pause(true)
            } else if self.preview_held.get() {
                e.pause(false)
            }
        }
        self.preview_held.set(previewing);
    }
    /// Stop the beatmap dialog's preview: an import preview fades out like song select's (`SongSelection.UpdateMusic`: the level −8 per
    /// update, 0.96 / ms, to 10, then it stops); osu!direct's stops at once (stable's `ResetAudioPreview`).
    /// Whether a set is in the library (song select's copy while it holds the library).
    fn have_set(&self, set: u32) -> bool {
        match self.sets.try_borrow() {
            Ok(s) => s.iter().flatten().any(|d| d.ids[1] as u32 == set),
            Err(_) => self
                .lent_set_ids
                .borrow()
                .as_ref()
                .is_some_and(|l| l.contains(&set)),
        }
    }

    fn stop_preview(&self) {
        let Some((_, mut e, _)) = self.preview_audio.borrow_mut().take() else {
            return;
        };
        match self.preview_fade.take() {
            Some((k, _)) => {
                if let Some((mut o, _)) = self.preview_out.borrow_mut().replace((e, k)) {
                    o.stop()
                }
            }
            None => e.stop(),
        }
    }

    /// Start a dialog preview of `m` at `start` ms. `fade` (an import's: the map's own audio, like song select's preview): after a
    /// preview still fading out, from silence, held at 0 until the audio reaches `start`, then +2 per 60 fps tick (0.12 / ms) to 100;
    /// osu!direct's play at once at full volume (stable's).
    fn start_preview(&self, set: u32, m: Arc<osm_audio::Music>, start: f64, len: f64, fade: bool) {
        self.stop_preview();
        *self.preview_next.borrow_mut() = None;
        if fade && self.preview_out.borrow().is_some() {
            *self.preview_next.borrow_mut() = Some((set, m, start, len));
            return;
        }
        let e = osm_audio::Engine::start(Some(m), start);
        if fade {
            e.music_volume(0.0)
        }
        *self.preview_audio.borrow_mut() = Some((set, e, len));
        self.preview_fade.set(fade.then_some((0.0, start)));
    }

    /// Every frame: the import previews' fades.
    fn preview_tick(&self) {
        let now = self.t0.elapsed().as_secs_f64() * 1000.0;
        let dt = if self.preview_t.get().is_nan() {
            0.0
        } else {
            (now - self.preview_t.get()).clamp(0.0, 100.0)
        };
        self.preview_t.set(now);
        if let (Some((k, start)), Some(p)) = (
            self.preview_fade.get(),
            self.preview_audio.borrow().as_ref(),
        ) {
            let k = if p.1.song_time() < start {
                0.0
            } else {
                (k + 0.12 * dt).min(100.0)
            };
            p.1.music_volume((k / 100.0) as f32);
            self.preview_fade.set(Some((k, start)));
        }
        let faded = self
            .preview_out
            .borrow_mut()
            .as_mut()
            .is_some_and(|(e, k)| {
                *k -= 0.96 * dt;
                e.music_volume((k.max(0.0) / 100.0) as f32);
                *k <= 10.0
            });
        if faded {
            if let Some((mut e, _)) = self.preview_out.borrow_mut().take() {
                e.stop()
            }
            // (taken out first: `start_preview` borrows `preview_next` again)
            let next = self.preview_next.borrow_mut().take();
            if let Some((set, m, start, len)) = next {
                self.start_preview(set, m, start, len, true)
            }
        }
    }

    /// Alt+Enter (Menu / SelectPlay only) toggles cfg `Fullscreen`; `present` applies it. True: the Enter was taken.
    fn alt_enter(&self, win: &Window) -> bool {
        let alt = win.is_key_down(Key::AltLeft) || win.is_key_down(Key::AltRight);
        if !alt || !(win.is_key_pressed(Key::Enter) || win.is_key_pressed(Key::NumpadEnter)) {
            return false;
        }
        let mut o = self.opts.borrow_mut();
        let fs = !o.cfg.bool("Fullscreen", true);
        o.cfg.set("Fullscreen", if fs { "1" } else { "0" }.into());
        true
    }
    fn faded(&self) -> bool {
        self.fade.get().1 == Fade::Done
    }
    fn fading_out(&self) -> bool {
        matches!(self.fade.get().1, Fade::Out | Fade::Done)
    }

    fn skin(&self) -> SkinLookup<'_> {
        SkinLookup {
            beatmap_dir: None,
            skin_dir: self.skin_dir.borrow().clone(),
            builtin: self.builtin,
            hires: self.hires_applied.get(),
        }
    }
    fn sprites(&self) -> Arc<osm_render::skinned::Sprites> {
        self.sprites.borrow().clone()
    }

    /// The cfg's skin folder and `SkinSamples`. A newly chosen skin is looked up on disk afresh, like stable's skin load: folders and
    /// files added or changed while the game runs are seen.
    fn chosen_skin(&self) -> (Option<PathBuf>, bool) {
        let o = self.opts.borrow();
        let name = o.cfg.str("Skin").unwrap_or_default();
        if *self.skin_name.borrow() != name {
            osm_assets::forget_listings();
            *self.skin_name.borrow_mut() = name.to_owned()
        }
        (skin_dir(self.inst, &o.cfg), o.cfg.bool("SkinSamples", true))
    }

    /// Options > Skin / "Use skin's sound samples" changed (reloads the skin in place): reload the gameplay sprites, the
    /// cursor and the UI sounds. True when the skin itself changed, so the screen reloads its own sprites too.
    /// `reskin` without the stall: the skin's sprites, and the screen's own through `screen`, load on another thread; the answer comes
    /// some frames later (Some: the skin changed, with what `screen` made). The game keeps drawing the old skin meanwhile.
    fn reskin_bg<T: Send + 'static>(
        &self,
        screen: impl FnOnce(&SkinLookup) -> T + Send + 'static,
    ) -> Option<T> {
        let (dir, samples) = self.chosen_skin();
        let sample_dir = dir.clone().filter(|_| samples);
        if *self.sample_dir.borrow() != sample_dir {
            self.bank.set_skin_dir(sample_dir.as_deref());
            self.bank.preload(UI_SOUNDS);
            *self.sample_dir.borrow_mut() = sample_dir
        }
        let hires = self.hires.get();
        let mut slot = self.skin_load.borrow_mut();
        if let Some((d, h, rx)) = slot.as_ref() {
            if (d, *h) == (&dir, hires) {
                let Ok((sprites, made)) = rx.try_recv() else {
                    return None;
                };
                *slot = None;
                *self.skin_dir.borrow_mut() = dir;
                self.hires_applied.set(hires);
                if let Some(sp) = sprites {
                    *self.sprites.borrow_mut() = Arc::new(sp)
                }
                self.reskin_overlays();
                // made for another screen (it changed meanwhile): this screen's, now
                return Some(match made.downcast::<T>() {
                    Ok(t) => *t,
                    Err(_) => screen(&self.skin()),
                });
            }
            // the choice changed again: that load is dropped
            *slot = None;
        }
        if *self.skin_dir.borrow() == dir
            && self.hires_applied.get() == hires
            && !self.force_reskin.replace(false)
        {
            return None;
        }
        let (tx, rx) = mpsc::channel();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: dir.clone(),
            builtin: self.builtin,
            hires,
        };
        std::thread::spawn(move || {
            let made: Box<dyn std::any::Any + Send> = Box::new(screen(&skin));
            let _ = tx.send((osm_render::skinned::Sprites::load(&skin), made));
        });
        *slot = Some((dir, hires, rx));
        None
    }

    /// The session-long overlays take the new skin's sprites too, keeping their state. (Key bindings, mania layout, downloads, FPS
    /// and the online overlay only use built-in art.)
    fn reskin_overlays(&self) {
        let skin = self.skin();
        self.opts.borrow_mut().reskin(&skin);
        self.vol.borrow_mut().reskin(&skin);
        self.notes.borrow_mut().reskin(&skin);
        self.dialogs.borrow_mut().reskin(&skin);
        self.collections.borrow_mut().reskin(&skin);
        self.intro_pick.borrow_mut().0.reskin(&skin);
        self.account.borrow_mut().reskin(&skin);
        self.mod_select.borrow_mut().reskin(&skin);
        self.chat.borrow_mut().reskin(&skin);
    }

    fn reskin(&self) -> bool {
        let (dir, samples) = self.chosen_skin();
        let sample_dir = dir.clone().filter(|_| samples);
        if *self.sample_dir.borrow() != sample_dir {
            self.bank.set_skin_dir(sample_dir.as_deref());
            self.bank.preload(UI_SOUNDS);
            *self.sample_dir.borrow_mut() = sample_dir
        }
        if *self.skin_dir.borrow() == dir
            && self.hires_applied.get() == self.hires.get()
            && !self.force_reskin.replace(false)
        {
            return false;
        }
        *self.skin_dir.borrow_mut() = dir;
        self.hires_applied.set(self.hires.get());
        if let Some(sp) = osm_render::skinned::Sprites::load(&self.skin()) {
            *self.sprites.borrow_mut() = Arc::new(sp)
        }
        self.reskin_overlays();
        true
    }

    /// Player load: audio failure, the DisableMouseButtons reminder (once), music or master volume at 0.
    fn play_warnings(&self, win: &Window) {
        let (now, h) = (
            self.t0.elapsed().as_secs_f64() * 1000.0,
            win.get_size().1 as f32,
        );
        let o = self.opts.borrow();
        let mut n = self.notes.borrow_mut();
        if o.cfg.bool("MouseDisableButtons", false) && !self.warned_mouse.replace(true) {
            // the bound key's name (Keys.None when unbound)
            let key = Some(o.binds.key(DISABLE_MOUSE))
                .filter(|k| !k.is_empty())
                .unwrap_or("None");
            n.show(
                &o.l("InputManager_MouseButtonsDisabledWarning")
                    .replace("{0}", key),
                notification::BEIGE,
                10000.0,
                None,
                now,
                h,
            );
        }
        if osm_audio::VOLUME[osm_audio::MUSIC].load(Relaxed) == 0
            || osm_audio::VOLUME[osm_audio::MASTER].load(Relaxed) == 0
        {
            n.show(
                &o.l("Player_MusicVolumeWarning"),
                notification::RED,
                5000.0,
                Some("restore-volume".into()),
                now,
                h,
            );
        }
    }

    /// An options panel button (by its lowercased label key); Key Bindings is handled in `volume`.
    fn options_button(&self, key: &str, win: &Window) {
        use osm_render::dialog::YELLOW_GREEN;
        let (now, h) = (
            self.t0.elapsed().as_secs_f64() * 1000.0,
            win.get_size().1 as f32,
        );
        match key {
            "options_openosufolder" => open_folder(self.inst),
            "options_openskinfolder" => {
                self.create_user_skin();
                if let Some(d) = skin_dir(self.inst, &self.opts.borrow().cfg) {
                    open_folder(&d)
                }
            }
            "optionsskin_exportasosk" => self.export_skin(now, h),
            // stable re-runs itself elevated to grant every user full control of the folder and clear read-only flags
            // (and re-register the file associations), then reloads the screen
            "options_forcefolderpermissions" => {
                allow_user_writes(self.inst);
                let s = self
                    .opts
                    .borrow()
                    .l("Options_ForceFolderPermissions_Successful");
                self.notes
                    .borrow_mut()
                    .show(&s, YELLOW_GREEN, 4000.0, None, now, h);
                self.reload.set(true);
            }
            "options_markmapsplayed" => self.lib(LibOp::MarkPlayed, h),
            // shortcut: opened from the menu and song select only (stable: from any mode, returning there)
            "options_audio_offsetwizard" => self
                .offset_wizard
                .set(matches!(self.screen.get(), Screen::Menu | Screen::Select)),
            // the dialog works on the user's skin: the default one becomes "User" first; the panel stays open under it
            "options_osumanialayout" => {
                self.create_user_skin();
                let mut o = self.opts.borrow_mut();
                let dir = skin_dir(self.inst, &o.cfg);
                self.mania_layout
                    .borrow_mut()
                    .show(now, &mut o, dir, win.get_size());
            }
            // (no multiplayer match can be running here)
            "options_skinpreview" => {
                use osm_render::dialog::{Dialog, ORANGE_RED};
                let o = self.opts.borrow();
                self.dialogs.borrow_mut().show(
                    Dialog::new("Preview your current skin in gameplay?")
                        .overlay()
                        .opt(o.l("General_Confirm"), YELLOW_GREEN, Some("skin-preview"))
                        .opt(o.l("General_Cancel"), ORANGE_RED, None),
                );
            }
            "options_deleteallunrankedmaps" => self.lib(LibOp::AskDeleteUnranked, h),
            k if k.starts_with("addon") => self.addon_button(k, h),
            _ => {}
        }
    }

    /// A feature this port doesn't have yet (editor, multiplayer, sign-in, ...).
    /// port-only: a centre message for features the port lacks (1000 ms, stable's most common centre-message time)
    fn not_implemented(&self, h: f32) {
        self.notice.borrow_mut().show(
            "Not implemented",
            1000.0,
            self.t0.elapsed().as_secs_f64() * 1000.0,
            h,
        )
    }
}

fn alt_held(win: &Window) -> bool {
    win.is_key_down(Key::AltLeft) || win.is_key_down(Key::AltRight)
}

/// Startup volumes from the install's cfg files, as stable loads them. (saved back on exit with the rest of the cfg)
fn load_volumes(cfg: &options::Cfg) {
    for (k, i) in [
        ("VolumeUniversal", osm_audio::MASTER),
        ("VolumeEffect", osm_audio::EFFECT),
        ("VolumeMusic", osm_audio::MUSIC),
    ] {
        if let Some(v) = cfg.str(k).and_then(|v| v.parse::<i32>().ok()) {
            osm_audio::VOLUME[i].store(v.clamp(0, 100), Relaxed)
        }
    }
}

/// The browser build fell back to WebGL and hasn't said so yet (shown after the menu's welcome sequence).
#[cfg(target_os = "wasi")]
static WEBGL_NOTICE: AtomicBool = AtomicBool::new(false);

pub fn main() {
    // the Wii U: https through rustls's pure-Rust crypto, and the game on a big stack (the main thread's is small)
    #[cfg(target_os = "cafe")]
    {
        osm_render::cafe::init_tls();
        osm_render::cafe::with_stack(32 << 20, game_main);
        osm_render::cafe::exit(0)
    }
    #[allow(unreachable_code)]
    game_main()
}

fn game_main() {
    // a GUI program on Windows (no console window when double-clicked); run from CMD, it writes to that console
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn AttachConsole(pid: u32) -> i32;
        }
        // ATTACH_PARENT_PROCESS
        unsafe { AttachConsole(u32::MAX) };
    }
    let mut a: Vec<String> = std::env::args().skip(1).collect();
    // Android has no command line: OSMIUM_ARGS stands in (tab-separated)
    #[cfg(target_os = "android")]
    if let Some(v) = osm_assets::env_var("OSMIUM_ARGS") {
        a = v.split('\t').map(String::from).collect()
    }
    if a.first().is_some_and(|f| f == "--crash") {
        crash_window(Path::new(a.get(1).map_or("", String::as_str)))
    }
    crash_window_on_panic();
    let raw = a.clone();
    let mut flag = |f: &str| {
        let had = a.iter().any(|x| x == f);
        a.retain(|x| x != f);
        had
    };
    let (no_copy, regen) = (flag("--no-copy"), flag("--regen"));
    // the bancho server: stable's `-devserver <domain>` (either dash count), else OSMIUM_SERVER; never the official one
    let server = match a
        .iter()
        .position(|x| x == "-devserver" || x == "--devserver")
    {
        Some(i) => {
            let v = a.get(i + 1).cloned();
            a.drain(i..(i + 2).min(a.len()));
            Some(v.unwrap_or_default())
        }
        None => osm_assets::env_var("OSMIUM_SERVER"),
    };
    if let Some(raw) = server {
        match osm_render::bancho::parse_server(&raw) {
            Ok(d) => osm_render::bancho::set_server(Some(d)),
            Err(e) => fatal(&e),
        }
    }
    // the beatmap mirror osu!direct uses instead of the bancho server: `--mirror <url>`, else OSMIUM_MIRROR
    let mirror = match a.iter().position(|x| x == "--mirror" || x == "-mirror") {
        Some(i) => {
            let v = a.get(i + 1).cloned();
            a.drain(i..(i + 2).min(a.len()));
            Some(v.unwrap_or_default())
        }
        None => osm_assets::env_var("OSMIUM_MIRROR"),
    };
    if let Some(raw) = mirror {
        match osm_render::direct::parse_mirror(&raw) {
            Ok(m) => osm_render::direct::set_mirror(m),
            Err(e) => fatal(&e),
        }
    }
    if regen {
        osm_assets::local::regenerate()
    }
    if a.first().is_some_and(|f| {
        ["--frame", "--skinned", "--menu", "--video", "--edit"].contains(&f.as_str())
    }) {
        return view::run(&a);
    }
    // (the Wii U runs from its app folder on the SD card; with OSMIUM_DATA it runs in place too)
    let own_data = osm_assets::env_var("OSMIUM_DATA").is_none();
    if !no_copy && own_data && !cfg!(target_os = "cafe") {
        match copy_to_default() {
            Ok(Some(copy)) => relaunch(&copy, &raw),
            Ok(None) => {}
            Err(e) => eprintln!(
                "osmium: couldn't copy itself to the default folder ({e}); running from here"
            ),
        }
    }
    // no game files anywhere: osmium offers to download them, then starts again (before a running game is looked for: that claim
    // doesn't outlive this process)
    #[cfg(not(any(target_os = "wasi", target_os = "android", target_os = "cafe")))]
    if osm_render::extras::enabled() && extras::install_download::offer() {
        relaunch(&std::env::current_exe().unwrap_or_default(), &raw)
    }
    // (Android's app can't start itself again: the game goes on in the same window)
    #[cfg(target_os = "android")]
    if osm_render::extras::enabled() {
        extras::install_download::offer();
    }
    // a game already running gets the start-up file and this launch ends (not for a video export, which runs beside it)
    #[cfg(all(unix, not(target_os = "android")))]
    let instance = if a.first().is_some_and(|f| f == "--render") {
        None
    } else {
        single_instance::claim(
            a.first()
                .filter(|s| s.parse::<usize>().is_err())
                .map(String::as_str),
        )
    };
    // the data folder (Songs, Skins, cfg, dbs): `OSMIUM_DATA` when set (e.g. a stable install), else osmium's own. The osu! install the
    // game files come from is separate (`OSU_PATH`, `osm_assets::local`).
    let inst = match osm_assets::env_var("OSMIUM_DATA").map(PathBuf::from).map_or_else(default_dir, Ok).and_then(data_folder) {
        Ok(d) => d,
        Err(e) => fatal(&format!("can't create the data folder: {e}\nusage: [OSU_PATH=<osu! install>] [OSMIUM_DATA=<data folder>] [OSMIUM_SERVER=<domain>] osmium [--no-copy] [--regen] [--devserver <domain>] [map.osu | file] [w h]")),
    };
    let inst = inst.as_path();
    if let Err(e) = osm_assets::local::prepare() {
        fatal(e)
    }
    // the built-in FFmpeg written out now (once per osmium build), not when the first video or export needs it
    std::thread::spawn(osm_assets::ffmpeg::ready);
    // the Songs folder (stable's BeatmapDirectory; osmium's beatmap source), for this run
    let mut cfg = options::Cfg::load(inst);
    osm_assets::set_songs_dir(extras::beatmap_source::songs_dir(inst, &mut cfg));
    if a.first().is_some_and(|f| f == "--render") {
        return export::run(&a[1..], inst);
    }
    osm_render::skinned::use_game_clock();
    let map = a.first().filter(|s| s.ends_with(".osu")).cloned();
    // any other file goes through the open-file handler, as a drop on the menu (stable: on the start-up argument, its mode replaces the intro)
    let open = a
        .first()
        .filter(|s| !s.ends_with(".osu") && s.parse::<usize>().is_err())
        .map(PathBuf::from);
    let nums: Vec<usize> = a.iter().filter_map(|s| s.parse().ok()).collect();
    // packed skins in Skins/, before the cfg's skin is looked up (beatmaps: stable's import flag starts set, so the first song select imports)
    let mut import_failures = Vec::new();
    // (osmium's own: stable only imports a .osk that is opened / dropped)
    if osm_render::extras::enabled() {
        osm_assets::import::skins(&inst.join("Skins"), &mut import_failures);
    }
    // the built-in resources live as long as the program (threads, e.g. the gameplay sprite loader, look things up in them)
    let res: &'static [Resources] = Box::leak(osm_assets::builtin().into_boxed_slice());
    let builtin: &'static [&'static Resources] =
        Box::leak(res.iter().collect::<Vec<_>>().into_boxed_slice());
    let mods: i32 = std::env::var("OSM_MODS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    // osmium's add-ons, before anything reads the game's assets (they can replace them)
    let addons_out =
        osm_render::extras::addons::load(&addons_dir(inst), &|k| cfg.str(k).map(str::to_string));
    // a screen brightness a killed game left raised goes back (osmium's hit object brightness)
    osm_render::extras::brightness::init(inst.join("Data").join("brightness-restore"));
    let skin_dir = skin_dir(inst, &cfg);
    let sample_dir = skin_dir.clone().filter(|_| cfg.bool("SkinSamples", true));
    // the screen setup comes from the cfg (`screen_setup`, applied once the window is up) unless a size is given on the command line;
    // the window opens borderless over the monitor when the game will fill it (fullscreen or letterboxed), else at the cfg's size
    let fixed_size = (nums.len() >= 2).then(|| (nums[0], nums[1]));
    let cfg_size = |k: &str| {
        cfg.str(k)
            .and_then(|v| v.parse::<usize>().ok())
            .filter(|&v| v < 9999)
    };
    let fullscreen = fixed_size.is_none()
        && (cfg.bool("Fullscreen", true) || cfg.bool("Letterboxing", cfg.bool("Fullscreen", true)));
    let (w, h) = fixed_size.unwrap_or((
        cfg_size("Width").unwrap_or(1280),
        cfg_size("Height").unwrap_or(720),
    ));
    // the window first: the sprite resolution depends on its height. CompatibilityContext asks for GLES (stable's ANGLE)
    #[cfg_attr(any(target_os = "wasi", target_os = "cafe"), allow(unused_mut))]
    let mut win = match Window::new(
        "osu!",
        w,
        h,
        fullscreen,
        cfg.bool("CompatibilityContext", false),
        hdr_output(&cfg),
        builtin,
    ) {
        Ok(w) => w,
        Err(e) => fatal(&format!("can't open the game window: {e}")),
    };
    #[cfg(all(unix, not(target_os = "android")))]
    if let Some(l) = instance {
        single_instance::serve(l, win.opener())
    }
    if hdr_output(&cfg) {
        eprintln!(
            "osmium: HDR output {}",
            if win.hdr() {
                "on (scRGB)"
            } else {
                "unavailable here (SDR)"
            }
        )
    }
    // Threading mode (as in lazer). Multi-threaded: this thread keeps the window's events (input), the game runs on the update
    // thread and GL on the draw thread. Single-threaded: all of it here.
    #[cfg(not(target_os = "wasi"))]
    let threaded = multi_threaded(&cfg);
    // the game, from its start-up to its exit
    let run = move |mut win: Window| {
        let modes = win.video_modes();
        let max_texture = win.max_texture_size();
        let hires = use_hires(
            if fullscreen {
                win.monitor_height().unwrap_or(h)
            } else {
                h
            },
            &cfg,
            max_texture,
        );
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: skin_dir.clone(),
            builtin,
            hires,
        };
        let vol = Volume::new(&skin, builtin);
        let opts = Options::new(inst, &skin, builtin);
        // the browser build: Fullscreen is whether the browser is fullscreen (the game never goes fullscreen by itself at start)
        #[cfg(target_os = "wasi")]
        let opts = {
            let mut o = opts;
            o.cfg.set(
                "Fullscreen",
                if win.page_fullscreen() { "1" } else { "0" }.into(),
            );
            o
        };
        let (cfg_fs, cfg_compat) = (
            opts.cfg.bool("Fullscreen", true),
            opts.cfg.bool("CompatibilityContext", false),
        );
        let cfg_lb = opts.cfg.bool("Letterboxing", cfg_fs);
        let (cfg_threaded, cfg_hdr) = (multi_threaded(&opts.cfg), hdr_output(&opts.cfg));
        osm_render::extras::hud_layout::set_enabled(opts.cfg.bool("LazerSkinLayout", true));
        let (perf_scan, perf_rx) = start_perf_scan(opts.cfg.bool("DetectPerformanceIssues", true));
        // the audio output (AudioDevice, AudioCompatibility) before the first engine starts
        osm_audio::set_output(
            opts.cfg.str("AudioDevice").unwrap_or(""),
            opts.cfg.bool("AudioCompatibility", false),
        );
        let opts_sort = opts.cfg.str("TreeSortMode2").unwrap_or("Title").to_string();
        load_volumes(&opts.cfg);
        let chat =
            osm_render::chat::Chat::new(&skin, builtin, opts.strings().clone(), &opts.cfg, inst);
        let ctx = Ctx {
            inst,
            builtin,
            skin_name: RefCell::new(opts.cfg.str("Skin").unwrap_or_default().to_owned()),
            sprites: RefCell::new(Arc::new(
                osm_render::skinned::Sprites::load(&skin).expect("default sprites"),
            )),
            skin_dir: RefCell::new(skin_dir),
            bank: osm_audio::Bank::new(None, sample_dir.as_deref(), builtin),
            sample_dir: RefCell::new(sample_dir),
            mods: std::cell::Cell::new(mods),
            vol: RefCell::new(vol),
            t0: Instant::now(),
            notice: RefCell::new(osm_render::notice::Notice::new(builtin)),
            fps: RefCell::new(osm_render::fps::Fps::new(&skin)),
            mode: std::cell::Cell::new(volume::Mode::Menu),
            limiter: Default::default(),
            paused: Default::default(),
            ui_sfx: osm_audio::Engine::start(None, 0.0),
            tip: RefCell::new(osm_render::tooltip::Tooltip::new(builtin)),
            notes: RefCell::new(Notifications::new(&skin, builtin)),
            soft_errors: Default::default(),
            warned_mouse: Default::default(),
            warned_interface: Default::default(),
            raw_cfg: std::cell::Cell::new((false, 1.0)),
            opts_took: Default::default(),
            bar_free: Default::default(),
            fullscreen: std::cell::Cell::new(opts.cfg.bool("Fullscreen", true)),
            resizing: Default::default(),
            hires: std::cell::Cell::new(hires),
            hires_applied: std::cell::Cell::new(hires),
            max_texture,
            player_bloom: Default::default(),
            opts: RefCell::new(opts),
            dialogs: RefCell::new(osm_render::dialog::Dialogs::new(&skin, builtin)),
            keybinds: RefCell::new(osm_render::keybinds::KeyBindings::new(&skin, builtin)),
            intro_pick: RefCell::new((
                {
                    let mut j = osm_render::jump_to::JumpTo::new(builtin);
                    j.picker = true;
                    j.reset_label = "Reset".into();
                    j.reskin(&skin);
                    j
                },
                vec![],
                None,
            )),
            intro_track: Default::default(),
            intro_play: Default::default(),
            source_pick: Default::default(),
            collections: RefCell::new(osm_render::collections::CollectionDialog::new(
                &skin, builtin,
            )),
            account: RefCell::new(osm_render::account::AccountDialog::new(&skin, builtin)),
            account_replies: mpsc::channel(),
            last_username: osu_db_player(inst),
            mania_layout: RefCell::new(osm_render::mania_layout::ManiaLayout::new(&skin, builtin)),
            force_reskin: Default::default(),
            skin_gen: Default::default(),
            skin_load: Default::default(),
            preload: Default::default(),
            mod_select: RefCell::new(osm_render::modselect::ModSelect::new(&skin, builtin)),
            dialog_pick: Default::default(),
            dialog_buttons: Default::default(),
            fade: std::cell::Cell::new((0.0, Fade::Idle, f64::NAN)),
            music_k: std::cell::Cell::new(100.0),
            leaving_play: Default::default(),
            exiting: Default::default(),
            exit_at: std::cell::Cell::new(f64::NAN),
            boss: Default::default(),
            inactive_vol: Default::default(),
            boss_pause: Default::default(),
            crash_hold: Default::default(),
            music_cap: std::cell::Cell::new(100.0),
            ui_last: std::cell::Cell::new(f64::MIN),
            active: std::cell::Cell::new(true),
            sets: Default::default(),
            preview: Default::default(),
            playing: Default::default(),
            outro: Default::default(),
            bloom: Default::default(),
            retry_from_play: Default::default(),
            dim_level: Default::default(),
            touch_device: Default::default(),
            submitting: Default::default(),
            submission: Default::default(),
            favourite_sets: Default::default(),
            play_count: Default::default(),
            retry_count: Default::default(),
            frames: Default::default(),
            replay_to_end: Default::default(),
            play_tip: Default::default(),
            ripples: Default::default(),
            ripple_clock: Default::default(),
            ripple_play: Default::default(),
            ui_pan: Default::default(),
            screen: std::cell::Cell::new(Screen::Menu),
            reload: Default::default(),
            lib_op: Default::default(),
            unsubmitted: Default::default(),
            db_deleted: Default::default(),
            preview_play: Default::default(),
            replay_start: Default::default(),
            play_exit: Default::default(),
            cursor_auto: std::cell::Cell::new(1.0),
            display: Default::default(),
            screen_cfg: std::cell::Cell::new((cfg_fs, cfg_lb)),
            modes,
            fixed_size,
            away: Default::default(),
            opts_shown: Default::default(),
            compat: std::cell::Cell::new(cfg_compat),
            threaded: std::cell::Cell::new(cfg_threaded),
            hdr: std::cell::Cell::new(cfg_hdr),
            keep_rates: Default::default(),
            object_k: std::cell::Cell::new(1.0),
            restart: Default::default(),
            offset_wizard: Default::default(),
            perf_scan: perf_scan.clone(),
            perf_found: Mutex::new(perf_rx),
            addons_out: RefCell::new(addons_out),
            in_ruleset: Default::default(),
            multi: Default::default(),
            multi_goto: Default::default(),
            multi_join: Default::default(),
            multi_ask: Default::default(),
            multi_asked: Default::default(),
            multi_chat_open: Default::default(),
            multi_map: Default::default(),
            watch: osm_assets::import::Watch::start(osm_assets::songs_dir(&inst)),
            import_pending: std::cell::Cell::new(true),
            reimport: Default::default(),
            full_import: Default::default(),
            changed: Default::default(),
            watch_mute: Default::default(),
            edit_next: Default::default(),
            edit_select: Default::default(),
            seamless: Default::default(),
            nxui_hand: Default::default(),
            nxui_bg: Default::default(),
            test_time: Default::default(),
            last_added: Default::default(),
            library_gen: Default::default(),
            menu_maps: Default::default(),
            menu_bg: Default::default(),
            seasonal: Default::default(),
            to_menu: Default::default(),
            import_job: Default::default(),
            featured: Default::default(),
            leaderboards: Default::default(),
            lb_chan: std::sync::mpsc::channel(),
            submitted: Default::default(),
            discord: Default::default(),
            online: RefCell::new(OnlineUi {
                net: online::Online::start(&online::id_dir(inst)),
                overlay: osm_render::online_overlay::OnlineOverlay::new(&skin, builtin),
                sent: None,
                mouse: (f32::NAN, 0.0),
                connected: false,
            }),
            chat: RefCell::new(chat),
            chat_play: Default::default(),
            profile_user: Default::default(),
            menu_idle: Default::default(),
            menu_dialog: Default::default(),
            last_input: Default::default(),
            now_playing: Default::default(),
            watch_osr: Default::default(),
            renders: Default::default(),
            watch_replay: Default::default(),
            open_replay: Default::default(),
            watch_player: Default::default(),
            watch_version: Default::default(),
            watch_online: Default::default(),
            watch_date: Default::default(),
            game_cursor: std::cell::Cell::new((true, f64::MIN, 1.0)),
            no_input: Default::default(),
            bg_save: std::cell::Cell::new(BgSave {
                last: f64::NAN,
                check: 0.0,
                input: 0.0,
                mouse: (0.0, 0.0),
                changes: 0,
                screen: Screen::Menu,
                due: false,
            }),
            downloads: Default::default(),
            dl_panel: RefCell::new(osm_render::downloads::Panel::new(&skin, builtin)),
            dl_abort: Default::default(),
            in_direct: Default::default(),
            row_dls: Default::default(),
            direct_next: Default::default(),
            bg_loading: Default::default(),
            np_path: Default::default(),
            folder_count: Default::default(),
            dl_events: Default::default(),
            import_rows: Default::default(),
            import_unpicks: Default::default(),
            import_chan: mpsc::channel(),
            skins_importing: Default::default(),
            import_events: Default::default(),
            import_progress: Default::default(),
            import_picks: Default::default(),
            redownload: Default::default(),
            pickup: mpsc::channel(),
            lent_set_ids: Default::default(),
            goto_set: Default::default(),
            preview_audio: Default::default(),
            preview_fade: Default::default(),
            preview_out: Default::default(),
            preview_next: Default::default(),
            preview_t: std::cell::Cell::new(f64::NAN),
            preview_held: Default::default(),
            scan: std::cell::Cell::new(Some({
                let (i, sort) = (inst.to_path_buf(), opts_sort);
                std::thread::spawn(move || osm_render::select::scan(&i, &sort))
            })),
        };
        // osu!direct shows offline only with something to import
        {
            let (s, l) = import_installs(ctx.inst);
            osm_render::direct::set_importable(s.is_some() || l.is_some())
        }
        // decode before the menu runs: a sample decoded on first use stalls the frame ~50 ms (the 100 ms exit collapse was skipped entirely)
        // the cfg's screen setup, at once (no transition at start-up)
        let first = ctx.want_setup(&win, 0.0);
        ctx.apply_setup(&mut win, first);
        ctx.bank.preload(UI_SOUNDS);
        // the welcome sequence will play (the menu first, no start-up file): input is off from the start, so what is shown before the menu's
        // first frame (start-up notices, an early sign-in reply) waits for the cover to lift too
        if map.is_none() && open.is_none() {
            ctx.no_input.set(true);
            ctx.notes.borrow_mut().set_blocked(true)
        }
        ctx.import_notices(&win, import_failures);
        // a saved sign-in connects at once (stable's bancho thread starts with the game)
        ctx.sign_in(None, win.get_size().1 as f32);
        // the browser build fell back to WebGL: a notice to switch browsers, once the menu's welcome sequence is over (`run_menu`)
        #[cfg(target_os = "wasi")]
        WEBGL_NOTICE.store(win.webgl_fallback(), Relaxed);
        if let Some(p) = &open {
            win.push_dropped(p.clone())
        }
        // the end of stable's start-up: the import runs in the background, so song select normally opens directly
        ctx.start_import();
        if let Some(m) = map {
            while game(&mut win, &ctx, Path::new(&m), None) {}
        } else {
            let (mut last, mut intro) = (None, open.is_none());
            while let Some(mut m) =
                run_menu(&mut win, &ctx, last.take(), std::mem::take(&mut intro))
            {
                // a skin preview started from the play or its ranking screen goes straight to its own play
                loop {
                    // a leaderboard replay plays with its own mods and seed, the selected mods come back after it
                    if let Some((inputs, mods, seed, player, version, online)) =
                        ctx.watch_replay.take()
                    {
                        let keep = ctx.mods.replace(mods);
                        *ctx.watch_player.borrow_mut() = Some(player);
                        ctx.watch_version.set(Some(version));
                        ctx.watch_online.set(online);
                        PLAY_SEED.store(seed, Relaxed);
                        game(&mut win, &ctx, &m, Some(inputs));
                        ctx.mods.set(keep);
                    } else if ctx.edit_next.take() {
                        run_editor(&mut win, &ctx, &m)
                    }
                    // (osmium's add-on rulesets)
                    else if let Some(r) = ctx.addon_ruleset() {
                        run_ruleset(&mut win, &ctx, &m, &r)
                    } else {
                        while game(&mut win, &ctx, &m, None) {}
                    }
                    match ctx.preview_play.take() {
                        Some(p) if win.is_open() => m = p,
                        _ => break,
                    }
                }
                // the Exit sequence (or a restart, e.g. CompatibilityContext switched in the options) ran during the play / its ranking
                if ctx.exiting.get() {
                    break;
                }
                last = if ctx.to_menu.take() { None } else { Some(m) };
                while win.is_open() && win.is_key_down(Key::Escape) {
                    win.update();
                    std::thread::sleep(Duration::from_millis(5))
                }
            }
        }
        ctx.finish_import();
        // a screen raised for gameplay back at once
        osm_render::extras::brightness::restore();
        ctx.online.borrow_mut().net.exit();
        ctx.save_db(&ctx.sets.borrow());
        // stable's exit: without seasonal backgrounds (Never, or the list failed this session) their cache folder is deleted
        if !ctx.seasonal.borrow().enabled(
            ctx.opts
                .borrow()
                .cfg
                .str("SeasonalBackgrounds")
                .unwrap_or("Sometimes"),
        ) {
            let _ = std::fs::remove_dir_all(ctx.inst.join("Data").join("bg"));
        }
        let saved = ctx.opts.borrow_mut().save();
        if let Err(e) = saved {
            eprintln!("saving the cfg: {e}")
        }
        // stable's restart: the game starts again once this one is gone
        if ctx.restart.get() {
            drop(ctx);
            drop(win);
            if let Ok(exe) = std::env::current_exe() {
                let mut c = std::process::Command::new(exe);
                c.args(&raw).arg("--no-copy");
                #[cfg(unix)]
                {
                    let e = std::os::unix::process::CommandExt::exec(&mut c);
                    eprintln!("osmium: couldn't restart ({e})")
                }
                #[cfg(not(unix))]
                if let Err(e) = c.spawn() {
                    eprintln!("osmium: couldn't restart ({e})")
                }
            }
        }
    };
    #[cfg(not(target_os = "wasi"))]
    if threaded {
        win.start_draw_thread();
        // (the stack: the game's screens nest deeply, and were written for the main thread's)
        return std::thread::scope(|s| {
            let game = std::thread::Builder::new()
                .name("update".into())
                .stack_size(32 << 20)
                .spawn_scoped(s, move || {
                    // the Wii U: the game on core 2, GX2 and ProcUI on the main thread's core 1, gameplay's draw lists on core 0
                    #[cfg(target_os = "cafe")]
                    osm_render::cafe::pin_to_core(2);
                    run(win)
                })
                .expect("starting the update thread");
            osm_render::window::pump_until(|| game.is_finished());
        });
    }
    run(win)
}

/// A start-up error: printed, and also shown in the system's message window (a double-clicked osmium has no console to read it in;
/// Linux without kdialog / zenity: printed only).
fn fatal(msg: &str) -> ! {
    eprintln!("osmium: {msg}");
    // stderr has nowhere to go when double-clicked
    #[cfg(windows)]
    {
        #[link(name = "user32")]
        extern "system" {
            fn MessageBoxW(
                hwnd: *mut std::ffi::c_void,
                text: *const u16,
                caption: *const u16,
                kind: u32,
            ) -> i32;
        }
        let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
        // MB_ICONERROR
        unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                wide(msg).as_ptr(),
                wide("osmium!").as_ptr(),
                0x10,
            )
        };
    }
    #[cfg(target_os = "macos")]
    {
        let script = format!("display dialog \"{}\" with title \"osmium!\" buttons {{\"OK\"}} default button 1 with icon stop", msg.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n"));
        let _ = std::process::Command::new("osascript")
            .args(["-e", &script])
            .output();
    }
    #[cfg(not(any(
        windows,
        target_os = "macos",
        target_os = "wasi",
        target_os = "cafe",
        target_os = "android"
    )))]
    {
        use std::process::{Command, Stdio};
        let (kdialog, zenity) = (
            ["--title", "osmium!", "--error", msg],
            [
                "--error",
                "--no-markup",
                "--title",
                "osmium!",
                "--text",
                msg,
            ],
        );
        // the desktop's own first, the other one only when that isn't installed
        let tools = if platform::portal_is_kde() {
            [("kdialog", &kdialog[..]), ("zenity", &zenity[..])]
        } else {
            [("zenity", &zenity[..]), ("kdialog", &kdialog[..])]
        };
        let _ = tools.iter().find_map(|(cmd, args)| {
            Command::new(cmd)
                .args(*args)
                .stderr(Stdio::null())
                .status()
                .ok()
        });
    }
    #[cfg(target_os = "cafe")]
    osm_render::cafe::exit(1);
    #[allow(unreachable_code)]
    std::process::exit(1)
}

/// UI / gameplay-effect sounds kept decoded in `Ctx::bank` (decoded again after a skin switch)
const UI_SOUNDS: &[&str] = &[
    "welcome",
    "seeya",
    "menuhit",
    "menuclick",
    "menuback",
    "heartbeat",
    "menu-play-click|menuhit",
    "menu-edit-click|menuhit",
    "menu-freeplay-click|menuhit",
    "menu-options-click|menuhit",
    "menu-exit-click|menuhit",
    "menu-back-click|menuback",
    "back-button-hover|menuclick",
    "back-button-click|menuback",
    "menu-multiplayer-click|menuhit",
    "menu-play-hover|menuclick",
    "menu-edit-hover|menuclick",
    "menu-options-hover|menuclick",
    "menu-exit-hover|menuclick",
    "menu-freeplay-hover|menuclick",
    "menu-multiplayer-hover|menuclick",
    "menu-back-hover|menuclick",
    "menu-direct-click|menuhit",
    "menu-direct-hover|menuclick",
    "menu-osu|menuhit",
    "pause-continue-hover",
    "pause-retry-hover",
    "pause-back-hover",
    "click-short-confirm",
    "click-short",
    "check-on",
    "check-off",
    "select-expand",
    "select-difficulty",
    "sliderbar",
    "pause-loop",
    "pause-hover",
    "metronomelow",
    "pause-continue-click",
    "pause-retry-click",
    "pause-back-click",
    "applause",
    "combobreak",
    "sectionpass",
    "sectionfail",
    "readys",
    "count3s",
    "count2s",
    "count1s",
    "gos",
    "count",
    "match-confirm",
    "shutter",
    "key-confirm",
    "key-delete",
    "key-movement",
    "key-press-1",
    "key-press-2",
    "key-press-3",
    "key-press-4",
    "key-smash-1",
    "key-smash-2",
    "key-smash-3",
    "key-smash-4",
];

/// The cfg's `Skin` folder under `Skins/`; "Default" or a missing folder = the built-in skin.
/// No OSMIUM_DATA: the per-user data folder (Linux `$XDG_DATA_HOME/osmium` or `~/.local/share/osmium`, Windows `%LOCALAPPDATA%\osmium` (stable: `%LOCALAPPDATA%\osu!`),
/// macOS `~/Library/Application Support/osmium`) with the folders stable makes at start-up (`Data`, `Data/r`, `Data/a`) and the ones its install ships.
fn default_dir() -> std::io::Result<PathBuf> {
    // the Wii U: the app's folder on the SD card
    if cfg!(target_os = "cafe") {
        return Ok(osm_assets::local::app_dir());
    }
    let env = |k| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    let home = || {
        env("HOME").map(|h| {
            h.join(if cfg!(target_os = "macos") {
                "Library/Application Support"
            } else {
                ".local/share"
            })
        })
    };
    let base = if cfg!(windows) {
        env("LOCALAPPDATA")
    } else if cfg!(target_os = "macos") {
        home()
    } else {
        env("XDG_DATA_HOME").or_else(home)
    };
    Ok(base
        .ok_or_else(|| std::io::Error::other("no home folder"))?
        .join("osmium"))
}

/// `dir` as the data folder, with the folders stable makes at start-up and the ones its install ships.
fn data_folder(dir: PathBuf) -> std::io::Result<PathBuf> {
    for d in ["Songs", "Skins", "Data/r", "Data/a", "Downloads", "Logs"] {
        std::fs::create_dir_all(dir.join(d))?
    }
    Ok(dir)
}

/// Put this binary into the default folder (unless it already runs from there; replaced when it differs), so its assets folder lands
/// there too. The copy's path when it should be run instead.
fn copy_to_default() -> std::io::Result<Option<PathBuf>> {
    let exe = std::env::current_exe()?.canonicalize()?;
    let dir = default_dir()?;
    std::fs::create_dir_all(&dir)?;
    if exe.parent() == Some(dir.canonicalize()?.as_path()) {
        return Ok(None);
    }
    let copy = dir.join(format!("osmium{}", std::env::consts::EXE_SUFFIX));
    if std::fs::read(&copy).ok() != Some(std::fs::read(&exe)?) {
        eprintln!("osmium: copying itself to {}", copy.display());
        // beside it, then renamed over it (fs::copy keeps the permissions)
        let tmp = copy.with_extension("new");
        std::fs::copy(&exe, &tmp)?;
        std::fs::rename(&tmp, &copy)?;
    }
    Ok(Some(copy))
}

fn relaunch(copy: &Path, args: &[String]) {
    let mut c = std::process::Command::new(copy);
    c.args(args);
    #[cfg(unix)]
    let e = std::os::unix::process::CommandExt::exec(&mut c);
    #[cfg(not(unix))]
    let e = match c.status() {
        Ok(s) => std::process::exit(s.code().unwrap_or(1)),
        Err(e) => e,
    };
    eprintln!(
        "osmium: couldn't start {} ({e}); running from here",
        copy.display()
    );
}

/// The chosen skin's folder (matched case-insensitively, as on Windows). Asked every frame (`reskin`), so it comes from the remembered
/// listing of `Skins`: a stat is an SD card round trip on the Wii U.
fn skin_dir(inst: &Path, cfg: &options::Cfg) -> Option<PathBuf> {
    osm_assets::find_ci_name(
        &inst.join("Skins"),
        cfg.str("Skin")
            .filter(|n| *n != "Default" && !n.is_empty())?,
    )
}

/// Where a screen goes after `Ctx::open_files` (stable's returned `OsuModes`): nowhere, song select (re-entered when open), the menu.
#[derive(PartialEq)]
enum Goto {
    Stay,
    Select,
    Menu,
}

/// The screen `Ctx::open_files` runs in
#[derive(PartialEq, Clone, Copy, Debug)]
enum Screen {
    Menu,
    Select,
    Play,
    Rank,
    Import,
    Direct,
    Wizard,
    /// the multiplayer lobby / match setup
    Multi,
}

/// 2 idle, 1 fading in, 0 fading out, 3 faded out (screen change due)
#[derive(Clone, Copy, PartialEq)]
enum Fade {
    Idle,
    In,
    Out,
    Done,
}

/// stable's shared random generator
fn rng() -> std::sync::MutexGuard<'static, osm_beatmap::random::Random> {
    osm_beatmap::random::shared()
}

/// stable's random song pick (`MusicControl.ChooseRandomSong`, no play pool): `Next(0, count − 1)`, so the last map never comes up;
/// up to 100 re-rolls while `reject` holds.
fn random_song(count: usize, reject: impl Fn(usize) -> bool) -> usize {
    // no maps (a fresh data folder): nothing to ask `reject` about
    if count == 0 {
        return 0;
    }
    let top = (count as i32 - 1).max(0);
    let mut r = rng().next_range(0, top) as usize;
    for _ in 0..100 {
        if !reject(r) {
            break;
        }
        r = rng().next_range(0, top) as usize
    }
    r
}

/// `ChooseRandomSong` with a play pool: `Next(0, count)` (the whole pool), up to 100 re-rolls while `reject`.
fn random_in_pool(count: usize, reject: impl Fn(usize) -> bool) -> usize {
    if count == 0 {
        return 0;
    }
    let mut r = rng().next_range(0, count as i32) as usize;
    for _ in 0..100 {
        if !reject(r) {
            break;
        }
        r = rng().next_range(0, count as i32) as usize
    }
    r
}

#[cfg(test)]
mod tests {
    #[test]
    fn applause_counts_breaks_only_outside_mania() {
        let bm = osm_beatmap::parse("osu file format v14\n[Events]\n2,2000,6000\n2,8000,12000\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n256,192,1000,1,0\n256,192,7000,1,0\n256,192,13000,1,0\n");
        // healthy at both breaks, low at the end
        let hp = |t: i32| if t == i32::MAX { 120.0 } else { 200.0 };
        assert!(super::applause(&bm, 13000, hp, false));
        // mania: only the end (120 < 160) decides
        assert!(!super::applause(&bm, 13000, hp, true));
    }

    /// Ratings calculated in a session survive a restart: with no osu!.db one is made holding them, and the next scan reads them back.
    #[test]
    fn star_ratings_are_saved_to_a_new_osu_db() {
        let inst = std::env::temp_dir().join(format!("osmium-db-test-{}", std::process::id()));
        let set = inst.join("Songs").join("1 A - T");
        std::fs::create_dir_all(&set).unwrap();
        std::fs::write(set.join("A - T (m) [Hard].osu"), "osu file format v14\n[General]\nAudioFilename: a.mp3\nMode: 0\n[Metadata]\nTitle:T\nArtist:A\nCreator:m\nVersion:Hard\n[Difficulty]\nOverallDifficulty:7\n[TimingPoints]\n0,500,4,1,0,100,1,0\n100,-50,4,1,0,100,0,0\n[HitObjects]\n256,192,1000,1,0\n100,100,2000,1,0\n").unwrap();
        let mut sets = osm_render::select::scan(&inst, "Title");
        assert!(sets[0][0].stars_by[0].is_none());
        sets[0][0].mod_stars_by[0] = vec![(0, 1.25), (64, 1.5)];
        sets[0][0].grades = [3, 9, 9, 9];
        super::save_db(&inst, &sets, &[], "me", None).unwrap();
        let db = osm_db::parse_osu_db(&std::fs::read(inst.join("osu!.db")).unwrap()).unwrap();
        let e = &db.beatmaps[0];
        assert_eq!(
            (
                db.player.as_str(),
                db.folder_count,
                e.folder.as_str(),
                e.audio_file.as_str(),
                e.timing_points.len(),
                e.circles,
                e.od,
                e.ar
            ),
            ("me", 1, "1 A - T", "a.mp3", 1, 2, 7.0, 7.0)
        );
        let again = osm_render::select::scan(&inst, "Title");
        assert_eq!(
            (
                again[0][0].stars_by[0],
                again[0][0].grades[0],
                again[0][0].md5.len()
            ),
            (Some(1.25), 3, 32)
        );
        // a map played since has its date saved into the entry it already has
        let mut again = again;
        again[0][0].last_played = 638_000_000_000_000_000;
        super::save_db(&inst, &again, &[], "me", None).unwrap();
        // (read straight from the file: a rewrite this quick can keep its modified time, which `scan` goes by)
        let db = osm_db::parse_osu_db(&std::fs::read(inst.join("osu!.db")).unwrap()).unwrap();
        assert_eq!(db.beatmaps[0].last_played, 638_000_000_000_000_000);
        // nothing changed: the file stays as it is
        let before = std::fs::read(inst.join("osu!.db")).unwrap();
        super::save_db(&inst, &again, &[], "me", None).unwrap();
        assert_eq!(std::fs::read(inst.join("osu!.db")).unwrap(), before);
        std::fs::remove_dir_all(&inst).unwrap();
    }

    #[test]
    fn portal_backends() {
        let portal = |name: &str, ifaces: &str, use_in: &str| {
            (
                name.to_string(),
                format!("[portal]\nDBusName=x\nInterfaces={ifaces}\nUseIn={use_in}\n"),
            )
        };
        let fc = "org.freedesktop.impl.portal.FileChooser;org.freedesktop.impl.portal.Settings;";
        let installed = [
            portal("gtk", fc, "gnome"),
            portal("kde", fc, "KDE"),
            portal(
                "hyprland",
                "org.freedesktop.impl.portal.Screenshot;",
                "wlroots;Hyprland;",
            ),
            portal("xapp", "org.freedesktop.impl.portal.Settings;", "XFCE"),
        ];
        let pick = |conf: Option<&str>, desktop: &str| {
            super::chooser_backend(conf, &installed, &[desktop.to_string()])
        };
        // KDE's, XFCE's and Hyprland's shipped configs
        assert_eq!(
            pick(
                Some("[preferred]\ndefault=kde\norg.freedesktop.impl.portal.Settings=kde;gtk;\n"),
                "KDE"
            )
            .as_deref(),
            Some("kde")
        );
        assert_eq!(
            pick(
                Some("[preferred]\ndefault=gtk;\norg.freedesktop.impl.portal.Settings=xapp;gtk;\n"),
                "XFCE"
            )
            .as_deref(),
            Some("gtk")
        );
        assert_eq!(
            pick(Some("[preferred]\ndefault=hyprland;gtk"), "Hyprland").as_deref(),
            Some("gtk")
        );
        // the Hyprland backend has no file chooser: the next one decides
        assert_eq!(
            pick(Some("[preferred]\ndefault=hyprland;kde\n"), "Hyprland").as_deref(),
            Some("kde")
        );
        assert_eq!(
            pick(
                Some("[preferred]\ndefault=kde\norg.freedesktop.impl.portal.FileChooser=gtk\n"),
                "KDE"
            )
            .as_deref(),
            Some("gtk")
        );
        assert_eq!(pick(Some("[preferred]\ndefault=none\n"), "KDE"), None);
        assert_eq!(
            pick(Some("[preferred]\ndefault=*\n"), "KDE").as_deref(),
            Some("kde")
        );
        // no config: by UseIn
        assert_eq!(pick(None, "KDE").as_deref(), Some("kde"));
        assert_eq!(pick(None, "Hyprland"), None);
    }

    #[test]
    fn picked_colours_parse() {
        assert_eq!(super::parse_picked_colour("rgb(1,2,3)"), Some([1, 2, 3]));
        assert_eq!(
            super::parse_picked_colour("rgba(10,20,30,0.5)"),
            Some([10, 20, 30])
        );
        assert_eq!(super::parse_picked_colour("#ff8000"), Some([255, 128, 0]));
        assert_eq!(
            super::parse_picked_colour("#ffff80800000"),
            Some([255, 128, 0])
        );
        assert_eq!(super::parse_picked_colour("nope"), None);
    }

    #[test]
    fn display_name_is_the_set() {
        let mut d = osm_render::select::Diff {
            artist: "A".into(),
            title: "T".into(),
            version: "Hard".into(),
            path: "x/y [Hard].osu".into(),
            ..Default::default()
        };
        assert_eq!(super::display_name(&d), "A - T");
        d.artist.clear();
        assert_eq!(super::display_name(&d), "T");
        d.title.clear();
        assert_eq!(super::display_name(&d), "y [Hard].osu");
    }
    fn cfg(kv: &[(&str, &str)]) -> super::options::Cfg {
        let mut c = super::options::Cfg::default();
        for (k, v) in kv {
            c.set(k, v.to_string())
        }
        c
    }

    #[test]
    fn screen_setups_like_stable() {
        use super::{screen_setup, Display};
        let (desk, modes) = (
            (2560, 1440),
            [(800, 600), (1920, 1080), (2560, 1440), (1280, 720)],
        );
        // defaults: fullscreen, letterboxed at the native size = borderless over the desktop
        let mut c = cfg(&[]);
        let (s, failed) = screen_setup(&mut c, desk, &modes, None);
        assert_eq!(
            (s.display, s.game, s.at, failed),
            (Display::Borderless, (2560, 1440), (0, 0), false)
        );
        assert_eq!(c.str("WidthFullscreen"), Some("2560"));
        // letterboxed 1280x720 at the bottom-right corner
        let mut c = cfg(&[
            ("WidthFullscreen", "1280"),
            ("HeightFullscreen", "720"),
            ("LetterboxPositionX", "100"),
            ("LetterboxPositionY", "-100"),
        ]);
        assert_eq!(screen_setup(&mut c, desk, &modes, None).0.at, (1280, 720));
        // fullscreen without letterboxing: exclusive; a size without a mode falls back to the desktop's
        let mut c = cfg(&[
            ("Letterboxing", "0"),
            ("WidthFullscreen", "1920"),
            ("HeightFullscreen", "1080"),
        ]);
        assert_eq!(
            screen_setup(&mut c, desk, &modes, None).0.display,
            Display::Exclusive(1920, 1080)
        );
        let mut c = cfg(&[
            ("Letterboxing", "0"),
            ("WidthFullscreen", "1600"),
            ("HeightFullscreen", "900"),
        ]);
        assert_eq!(
            screen_setup(&mut c, desk, &modes, None),
            (
                super::Setup {
                    display: Display::Exclusive(2560, 1440),
                    game: (2560, 1440),
                    at: (0, 0),
                    letterbox: false
                },
                true
            )
        );
        // windowed: the cfg size (no taller than 0.8 of the width); unset = the desktop's, which is borderless
        let mut c = cfg(&[("Fullscreen", "0"), ("Width", "1000"), ("Height", "1000")]);
        assert_eq!(
            screen_setup(&mut c, desk, &modes, None).0.display,
            Display::Windowed(1000, 800)
        );
        let mut c = cfg(&[("Fullscreen", "0")]);
        assert_eq!(
            screen_setup(&mut c, desk, &modes, None).0.display,
            Display::Borderless
        );
        // letterboxing larger than the desktop turns it off
        let mut c = cfg(&[
            ("Fullscreen", "0"),
            ("Letterboxing", "1"),
            ("Width", "3000"),
            ("Height", "1500"),
        ]);
        let _ = screen_setup(&mut c, desk, &modes, None);
        assert_eq!(c.str("Letterboxing"), Some("0"));
    }

    #[test]
    fn resolution_list_like_stable() {
        let modes = [
            (640, 480),
            (800, 600),
            (1920, 1080),
            (1920, 1080),
            (2560, 1440),
        ];
        let l = |k: &str| {
            k.trim_start_matches("Options_Graphics_Resolution")
                .to_string()
        };
        // fullscreen, not letterboxed: the monitor's modes only, the largest marked native
        let (list, sel) =
            super::resolution_options(&modes, true, false, (2560, 1440), (1920, 1080), l);
        let rows: Vec<&str> = list.iter().map(|r| r.0.as_str()).collect();
        assert_eq!(
            rows,
            [
                "Standard",
                "800x600",
                "Widescreen",
                "1920x1080",
                "2560x1440 Native"
            ]
        );
        assert_eq!(sel, "1920x1080");
        // windowed: the standard sizes too, up to the desktop, the desktop's marked borderless; an odd size is custom
        let (list, sel) =
            super::resolution_options(&modes, false, false, (1920, 1080), (1000, 700), l);
        assert!(
            list.iter().any(|r| r.0 == "1920x1080 Borderless")
                && !list.iter().any(|r| r.1 == "2560x1440")
        );
        assert_eq!(
            (list.last().unwrap().0.as_str(), sel.as_str()),
            ("1000x700 (Options_Graphics_CustomResolution)", "1000x700")
        );
    }
}
