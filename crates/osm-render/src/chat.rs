//! The chat (F8) and the osu!Bancho user panel (F9), as stable's chat overlay draws and runs them. Virtual units (480 high), x from
//! the left unless noted ("from the right": x counts from the right edge).
//! - Visibility: hidden, chat, chat + users. Showing needs a sign-in (else the sign-in panel opens, not in play) and a connection;
//!   hiding is refused while a dialog or the options panel is up. F8 hides, or brings back the last state; F9 toggles the users.
//! - The bottom part (black (0, 320) full width × 160 α210, a (200,200,200) α50 strip 13.75 high on its top edge, the channel tabs,
//!   the send line, the ticker / auto-hide buttons) fades in over 300 ms and rises from +80 over 400 (ease OutSine) when the chat
//!   shows; it fades out over 300 and sinks 80 over 400 (InSine) when it hides, with "select-expand".
//! - Channel tabs: `selection-tab` (51,71,157) (hover +20/+50/+50 over 80 ms, a new message in another tab ×1.8), the selected one
//!   white with black text, 74 apart from (46, 326), a second row 6 higher (13 while a tab is hovered); `selection-tab-close` at
//!   +(30.6, −5) shows at 0.4 over a hovered tab; `selection-tab-add` (LightGray, hover White) last opens the channel list.
//! - Messages: 12 pt lines in (2, chat top + 14) full width × 131, "HH:mm name:" in the sender's colour, the text from
//!   max(50, name width) on, wrapped; links get a (39,70,120) box (LightBlue hovered), emoji their sprite. The newest stay at the
//!   bottom; the wheel scrolls 36 per notch, PageUp / PageDown 132. At most 500 messages per channel.
//! - Send line: ">" + text, 12 pt at (3, 465), a 1.25 × 11.25 cursor pulsing 1 → 0.4 each second; silenced: the silence notice in red.
//! - Buttons (from the right, y 474, centred): `overlay-show` / `-hide` (30), `overlay-online` (90, white with the users shown, else
//!   grey), `overlay-hidemode(2)` (150) and `overlay-ticker(2)` (210) with the chat. Colours (pSprite.HoverEffect, 100 ms from the
//!   current colour): show / hide white, hovered pink; the others white when on (no hover change), grey off with a pink hover; a
//!   state change fades to the new colour even while hovered; the online button keeps the white → pink effect until the chat first
//!   opens or closes.
//! - Ticker: with the chat hidden and Ticker on, a new message shows "name text" 12 pt at (0, 467) on black, fading out over 8 s.
//! - Users (F9): black (0, 0) full width × 320 α210, "osu!Bancho" 30 pt at (0, 0), "{n} users connected" 16 pt at (4, 26), sort tabs
//!   (Crimson, 74 apart from (50, 52)), "Filter:" + dropdown, "Search:" + box, "Lock panels" checkbox, mode filters; user panels
//!   (stable's extended layout) 205 × 52 apart from (10, 60), round(width / 205) columns.
//!
//! The channel list (the "+" tab, /join) is a dialog of its own: (0,0,0,240) over the screen, the channels as 445 × 30 boxes 33 apart.
use crate::bancho::{self, out, ChatMessage, Incoming, Presence, Stats};
use crate::draw::{Canvas, Cmd};
use crate::links;
use crate::options::{Cfg, Scroll};
use crate::skinned::{ease_out, Sp};
use crate::text_edit::{Edit, Key as TK, TextEdit};
use crate::widgets::{put, Checkbox, Dropdown, Texts};
use osm_assets::{Image, Resources, SkinLookup};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::Arc,
};

pub const WHITE: [u8; 3] = [255, 255, 255];
const LIGHT_CORAL: [u8; 3] = [240, 128, 128];
const YELLOW_GREEN: [u8; 3] = [154, 205, 50];
const RED: [u8; 3] = [255, 0, 0];
const ORANGE_RED: [u8; 3] = [255, 69, 0];
const LIGHT_GRAY: [u8; 3] = [211, 211, 211];
const WHEAT: [u8; 3] = [245, 222, 179];
const YELLOW: [u8; 3] = [255, 255, 0];
const DARK_ORCHID: [u8; 3] = [153, 50, 204];
const CRIMSON: [u8; 3] = [220, 20, 60];
const GRAY: [u8; 3] = [128, 128, 128];
const PINK: [u8; 3] = [255, 192, 203];

/// An on / off button's colour (white on, grey off) and hover effect (on: stays white; off: grey, hovered pink).
fn state_colour(on: bool) -> [u8; 3] {
    if on {
        WHITE
    } else {
        GRAY
    }
}
fn state_effect(on: bool) -> ([u8; 3], [u8; 3]) {
    if on {
        (WHITE, WHITE)
    } else {
        (GRAY, PINK)
    }
}
const LIGHT_BLUE: [u8; 3] = [173, 216, 230];
const TAB: [u8; 3] = [51, 71, 157];
const LINK: [u8; 3] = [39, 70, 120];
/// the chat's height and the message area's top below the chat background's
const HEIGHT: f32 = 160.0;
const LINES: f32 = 11.0;

/// Easings by stable's numbers: 15 InSine, 16 OutSine, 26 OutElasticHalf, 27 OutElasticQuarter.
fn ease(kind: u8, t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let elastic = |k: f32| {
        if t >= 1.0 {
            1.0
        } else {
            2f32.powf(-10.0 * t) * ((k * t - 0.075) * std::f32::consts::TAU / 0.3).sin() + 1.0
        }
    };
    match kind {
        15 => 1.0 - (t * std::f32::consts::FRAC_PI_2).cos(),
        16 => (t * std::f32::consts::FRAC_PI_2).sin(),
        26 => elastic(0.5),
        27 => elastic(0.25),
        _ => t,
    }
}

fn lerp3(a: [u8; 3], b: [u8; 3], k: f32) -> [u8; 3] {
    std::array::from_fn(|i| {
        (a[i] as f32 + (b[i] as f32 - a[i] as f32) * k.clamp(0.0, 1.0)).round() as u8
    })
}
fn plus(c: [u8; 3], d: [u16; 3]) -> [u8; 3] {
    std::array::from_fn(|i| (c[i] as u16 + d[i]).min(255) as u8)
}
/// stable's `ColourHelper.Darken`: each channel / (1 + amount)
fn darken(c: [u8; 3], amount: f32) -> [u8; 3] {
    c.map(|v| (v as f32 / (1.0 + amount).max(1.0)) as u8)
}

/// A colour fading to a target over a time (pSprite.FadeColour), restarting from wherever it is when the target changes.
#[derive(Clone, Copy)]
struct Fader {
    from: [u8; 3],
    to: [u8; 3],
    at: f64,
    ms: f64,
}

impl Fader {
    fn new(c: [u8; 3]) -> Self {
        Self {
            from: c,
            to: c,
            at: f64::MIN,
            ms: 1.0,
        }
    }
    fn get(&self, now: f64) -> [u8; 3] {
        lerp3(self.from, self.to, ((now - self.at) / self.ms) as f32)
    }
    fn set(&mut self, c: [u8; 3], ms: f64, now: f64) {
        if c != self.to {
            *self = Self {
                from: self.get(now),
                to: c,
                at: now,
                ms: ms.max(1.0),
            }
        }
    }
}

/// A position moving to a target (pSprite.MoveTo with an easing).
#[derive(Clone, Copy)]
struct Mover {
    from: (f32, f32),
    to: (f32, f32),
    at: f64,
    ms: f64,
    kind: u8,
}

impl Mover {
    fn new(p: (f32, f32)) -> Self {
        Self {
            from: p,
            to: p,
            at: f64::MIN,
            ms: 1.0,
            kind: 0,
        }
    }
    fn get(&self, now: f64) -> (f32, f32) {
        let k = ease(self.kind, ((now - self.at) / self.ms) as f32);
        (
            self.from.0 + (self.to.0 - self.from.0) * k,
            self.from.1 + (self.to.1 - self.from.1) * k,
        )
    }
    fn set(&mut self, p: (f32, f32), ms: f64, kind: u8, now: f64) {
        if p != self.to {
            *self = Self {
                from: if ms <= 0.0 { p } else { self.get(now) },
                to: p,
                at: now,
                ms: ms.max(1.0),
                kind,
            }
        }
    }
}

/// An alpha fading in / out linearly from where it is.
#[derive(Clone, Copy)]
struct Fade {
    on: bool,
    at: f64,
    from: f32,
    ms: f64,
}

impl Fade {
    fn new(on: bool) -> Self {
        Self {
            on,
            at: f64::MIN,
            from: on as u8 as f32,
            ms: 1.0,
        }
    }
    fn get(&self, now: f64) -> f32 {
        let k = ((now - self.at) / self.ms).clamp(0.0, 1.0) as f32;
        self.from + ((self.on as u8 as f32) - self.from) * k
    }
    fn set(&mut self, on: bool, ms: f64, now: f64) {
        if on != self.on {
            *self = Self {
                on,
                at: now,
                from: self.get(now),
                ms: ms.max(1.0),
            }
        }
    }
}

/// A chat line: "HH:mm name:" (or a notice in `name` alone), the text, the name's colour, who sent it, the text's links.
#[derive(Clone, Debug, PartialEq)]
pub struct Msg {
    pub name: String,
    pub content: String,
    pub colour: [u8; 3],
    pub user: Option<i32>,
    pub links: Vec<links::Link>,
    /// the text as sent (for /savelog)
    pub original: Option<String>,
}

impl Msg {
    fn notice(text: impl Into<String>, colour: [u8; 3]) -> Self {
        Self {
            name: text.into(),
            content: String::new(),
            colour,
            user: None,
            links: vec![],
            original: None,
        }
    }
    fn pair(name: impl Into<String>, content: impl Into<String>, colour: [u8; 3]) -> Self {
        Self {
            name: name.into(),
            content: content.into(),
            colour,
            user: None,
            links: vec![],
            original: None,
        }
    }
}

/// A channel (or a private conversation, named after the other user; or a local one: #highlight, #userlog, #console).
pub struct Channel {
    pub name: String,
    pub topic: String,
    pub users: i16,
    pub joined: bool,
    joining: bool,
    join_time: f64,
    pub closeable: bool,
    removeable: bool,
    virt: bool,
    pub buffer: Vec<Msg>,
    draft: String,
}

impl Channel {
    fn new(name: &str) -> Self {
        Self {
            name: name.into(),
            topic: String::new(),
            users: 0,
            joined: false,
            joining: false,
            join_time: f64::MIN,
            closeable: !matches!(name, "#osu" | "#multiplayer" | "#spectator"),
            removeable: false,
            virt: false,
            buffer: vec![],
            draft: String::new(),
        }
    }
}

/// A user the server told us about (stable's `User` in the online list).
pub struct OnlineUser {
    pub id: i32,
    pub name: String,
    pub pres: Option<Presence>,
    pub stats: Option<Stats>,
    pub is_osu: bool,
    pub friend: bool,
    pub connected: bool,
    /// stable's `User.Rank`: from the presence or the stats, whichever came last
    rank: i32,
    /// what new stats changed, popping up on the panel (`bancho::StatChange`)
    changes: Vec<bancho::StatChange>,
    /// the first presence arrived; the status line ("HH:mm @ place\nAction map") and when it last changed (shown for 4 s, faded over 1)
    loaded: bool,
    status: String,
    status_at: f64,
    /// panel place in the users area (content units), hover (on, since), background colour, avatar
    /// the list index its panel was first built at (every user passing the filter gets one, in view or not): its depth,
    /// 0.92 + index · 0.0001, kept through resorts
    built_at: Option<usize>,
    pos: Mover,
    placed: bool,
    hov: (bool, f64),
    bg: Fader,
    border: Fader,
    avatar: Option<Arc<Image>>,
    avatar_asked: bool,
}

impl Chat {
    /// A user bancho told us about, by name (stable's `GetUserByNameEx`: case-insensitive, then with spaces as underscores): id,
    /// country index (`bancho::COUNTRY_CODES`, from the presence), avatar when loaded.
    pub fn user_named(&self, name: &str) -> Option<(i32, Option<u8>, Option<Arc<Image>>)> {
        let find = |n: &str| {
            self.users
                .values()
                .find(|u| u.id > 0 && u.connected && u.name.eq_ignore_ascii_case(n))
        };
        let u = find(name).or_else(|| find(&name.replace(' ', "_")))?;
        Some((u.id, u.pres.as_ref().map(|p| p.country), u.avatar.clone()))
    }
}

impl OnlineUser {
    fn new(id: i32) -> Self {
        Self {
            id,
            name: String::new(),
            pres: None,
            stats: None,
            rank: 0,
            changes: vec![],
            is_osu: false,
            friend: false,
            connected: true,
            loaded: false,
            status: String::new(),
            status_at: f64::MIN,
            built_at: None,
            pos: Mover::new((0.0, 0.0)),
            placed: false,
            hov: (false, f64::MIN),
            bg: Fader::new([10, 29, 75]),
            border: Fader::new(darken([10, 29, 75], 0.2)),
            avatar: None,
            avatar_asked: false,
        }
    }
    fn rank(&self) -> i32 {
        self.rank
    }
    fn mode(&self) -> u8 {
        self.stats
            .as_ref()
            .map(|s| s.status.mode)
            .or(self.pres.as_ref().map(|p| p.mode))
            .unwrap_or(0)
    }
    fn location(&self) -> &'static str {
        COUNTRIES
            .get(self.pres.as_ref().map_or(0, |p| p.country) as usize)
            .copied()
            .unwrap_or("Unknown")
    }
    fn permissions(&self) -> u8 {
        self.pres.as_ref().map_or(0, |p| p.permissions)
    }
    /// The panel's background for the action (stable's colours per `bStatus`).
    fn status_colour(&self) -> [u8; 3] {
        match self.stats.as_ref().map_or(0, |s| s.status.action) {
            2 | 10 => [140, 160, 160],
            3 => [160, 60, 60],
            4 => [60, 160, 60],
            6 => [60, 60, 160],
            8 => [160, 60, 160],
            5 | 11 => [164, 108, 28],
            12 => [221, 190, 0],
            9 => [139, 238, 180],
            1 => [10, 10, 10],
            _ => [10, 29, 75],
        }
    }
}

/// Country names by presence country code (stable's list).
const COUNTRIES: [&str; 253] = [
    "Unknown",
    "Oceania",
    "Europe",
    "Andorra",
    "UAE",
    "Afghanistan",
    "Antigua",
    "Anguilla",
    "Albania",
    "Armenia",
    "Netherlands Antilles",
    "Angola",
    "Antarctica",
    "Argentina",
    "American Samoa",
    "Austria",
    "Australia",
    "Aruba",
    "Azerbaijan",
    "Bosnia",
    "Barbados",
    "Bangladesh",
    "Belgium",
    "Burkina Faso",
    "Bulgaria",
    "Bahrain",
    "Burundi",
    "Benin",
    "Bermuda",
    "Brunei Darussalam",
    "Bolivia",
    "Brazil",
    "Bahamas",
    "Bhutan",
    "Bouvet Island",
    "Botswana",
    "Belarus",
    "Belize",
    "Canada",
    "Cocos Islands",
    "Congo",
    "Central African Republic",
    "Congo",
    "Switzerland",
    "Cote D'Ivoire",
    "Cook Islands",
    "Chile",
    "Cameroon",
    "China",
    "Colombia",
    "Costa Rica",
    "Cuba",
    "Cabo Verde",
    "Christmas Island",
    "Cyprus",
    "Czechia",
    "Germany",
    "Djibouti",
    "Denmark",
    "Dominica",
    "Dominican Republic",
    "Algeria",
    "Ecuador",
    "Estonia",
    "Egypt",
    "Western Sahara",
    "Eritrea",
    "Spain",
    "Ethiopia",
    "Finland",
    "Fiji",
    "Falkland Islands",
    "Micronesia, Federated States of",
    "Faroe Islands",
    "France",
    "France, Metropolitan",
    "Gabon",
    "United Kingdom",
    "Grenada",
    "Georgia",
    "French Guiana",
    "Ghana",
    "Gibraltar",
    "Greenland",
    "Gambia",
    "Guinea",
    "Guadeloupe",
    "Equatorial Guinea",
    "Greece",
    "South Georgia",
    "Guatemala",
    "Guam",
    "Guinea-Bissau",
    "Guyana",
    "Hong Kong",
    "Heard Island",
    "Honduras",
    "Croatia",
    "Haiti",
    "Hungary",
    "Indonesia",
    "Ireland",
    "Israel",
    "India",
    "British Indian Ocean Territory",
    "Iraq",
    "Iran, Islamic Republic of",
    "Iceland",
    "Italy",
    "Jamaica",
    "Jordan",
    "Japan",
    "Kenya",
    "Kyrgyzstan",
    "Cambodia",
    "Kiribati",
    "Comoros",
    "St. Kitts and Nevis",
    "Korea, Democratic People's Republic of",
    "Korea",
    "Kuwait",
    "Cayman Islands",
    "Kazakhstan",
    "Lao",
    "Lebanon",
    "St. Lucia",
    "Liechtenstein",
    "Sri Lanka",
    "Liberia",
    "Lesotho",
    "Lithuania",
    "Luxembourg",
    "Latvia",
    "Libyan Arab Jamahiriya",
    "Morocco",
    "Monaco",
    "Moldova, Republic of",
    "Madagascar",
    "Marshall Islands",
    "North Macedonia",
    "Mali",
    "Myanmar",
    "Mongolia",
    "Macau",
    "Northern Mariana Islands",
    "Martinique",
    "Mauritania",
    "Montserrat",
    "Malta",
    "Mauritius",
    "Maldives",
    "Malawi",
    "Mexico",
    "Malaysia",
    "Mozambique",
    "Namibia",
    "New Caledonia",
    "Niger",
    "Norfolk Island",
    "Nigeria",
    "Nicaragua",
    "Netherlands",
    "Norway",
    "Nepal",
    "Nauru",
    "Niue",
    "New Zealand",
    "Oman",
    "Panama",
    "Peru",
    "French Polynesia",
    "Papua New Guinea",
    "Philippines",
    "Pakistan",
    "Poland",
    "St. Pierre",
    "Pitcairn",
    "Puerto Rico",
    "Palestinian Territory",
    "Portugal",
    "Palau",
    "Paraguay",
    "Qatar",
    "Reunion",
    "Romania",
    "Russian Federation",
    "Rwanda",
    "Saudi Arabia",
    "Solomon Islands",
    "Seychelles",
    "Sudan",
    "Sweden",
    "Singapore",
    "St. Helena",
    "Slovenia",
    "Svalbard and Jan Mayen",
    "Slovakia",
    "Sierra Leone",
    "San Marino",
    "Senegal",
    "Somalia",
    "Suriname",
    "Sao Tome and Principe",
    "El Salvador",
    "Syrian Arab Republic",
    "Eswatini",
    "Turks and Caicos Islands",
    "Chad",
    "French Southern Territories",
    "Togo",
    "Thailand",
    "Tajikistan",
    "Tokelau",
    "Turkmenistan",
    "Tunisia",
    "Tonga",
    "Timor-Leste",
    "Turkiye",
    "Trinidad and Tobago",
    "Tuvalu",
    "Taiwan",
    "Tanzania",
    "Ukraine",
    "Uganda",
    "US (Island)",
    "United States",
    "Uruguay",
    "Uzbekistan",
    "Holy See",
    "St. Vincent",
    "Venezuela",
    "Virgin Islands, British",
    "Virgin Islands, U.S.",
    "Vietnam",
    "Vanuatu",
    "Wallis and Futuna",
    "Samoa",
    "Yemen",
    "Mayotte",
    "Serbia",
    "South Africa",
    "Zambia",
    "Montenegro",
    "Zimbabwe",
    "Unknown",
    "Satellite Provider",
    "Other",
    "Aland Islands",
    "Guernsey",
    "Isle of Man",
    "Jersey",
    "St. Barthelemy",
    "Saint Martin",
];

#[test]
fn country_codes_line_up_with_names() {
    let at = |n: &str, c: &str| {
        (
            COUNTRIES.iter().position(|x| *x == n),
            crate::bancho::COUNTRY_CODES.iter().position(|x| *x == c),
        )
    };
    for (n, c) in [
        ("Portugal", "PT"),
        ("United States", "US"),
        ("Germany", "DE"),
        ("Japan", "JP"),
        ("Zimbabwe", "ZW"),
        ("Saint Martin", "MF"),
    ] {
        let (a, b) = at(n, c);
        assert!(a.is_some() && a == b, "{n} {c}");
    }
}

/// `bStatus` names, for the status line.
const ACTIONS: [&str; 14] = [
    "Idle",
    "Afk",
    "Playing",
    "Editing",
    "Modding",
    "Multiplayer",
    "Watching",
    "Unknown",
    "Testing",
    "Submitting",
    "Paused",
    "Lobby",
    "Multiplaying",
    "OsuDirect",
];

/// Where the game is, for the buttons' visibility (stable's `GameBase.Mode`, plus what play is doing).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Screen {
    Menu {
        idle: bool,
    },
    Play {
        playing: bool,
        paused: bool,
        skippable: bool,
        watching: bool,
        cinema: bool,
    },
    Rank,
    Direct,
    Import,
    /// the multiplayer lobby / match setup
    Multi,
    Other,
}

/// What the game asks of the chat (multiplayer's channels and visibility).
#[derive(Clone, Debug, PartialEq)]
pub enum Want {
    Open(String),
    Remove(String),
    Show,
    Hide,
}

impl Chat {
    /// A user as multiplayer shows them (None: not known yet; their presence is asked for).
    pub fn user_info(&self, id: i32) -> Option<crate::lobby::UserInfo> {
        let u = self.users.get(&id).filter(|u| !u.name.is_empty())?;
        Some(crate::lobby::UserInfo {
            name: u.name.clone(),
            rank: u.rank(),
            level: u
                .stats
                .as_ref()
                .map_or(1.0, |s| bancho::level(s.total_score)),
            accuracy: u.stats.as_ref().map_or(0.0, |s| s.accuracy * 100.0),
            friend: self.friends.contains(&id),
            country: u.pres.as_ref().map_or(0, |p| p.country),
            location: u.location().to_string(),
            avatar: u.avatar.clone(),
        })
    }

    /// Queue a request for the next update.
    pub fn want(&mut self, w: Want) {
        self.wants.push(w)
    }
}

/// The keys the chat listens to this frame (presses; `repeat`: auto-repeats of PageUp / PageDown / Up / Down).
#[derive(Clone, Copy, Default)]
pub struct Keys {
    pub toggle: bool,
    pub extended: bool,
    pub enter: bool,
    pub escape: bool,
    pub tab: bool,
    pub up: bool,
    pub down: bool,
    pub page_up: bool,
    pub page_down: bool,
    pub left: bool,
    pub right: bool,
    pub w: bool,
    pub n: bool,
    pub p: bool,
    pub digits: [bool; 10],
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub page_repeat: (usize, usize),
}

pub struct In<'a> {
    /// window px
    pub mouse: (f32, f32),
    pub buttons: i32,
    pub wheel: f32,
    pub edits: &'a [Edit],
    pub keys: Keys,
    pub size: (usize, usize),
    /// signed in with a connection (stable's `BanchoClient.Connected`), a sign-in typed (`GameBase.HasLogin`), the user's name
    pub connected: bool,
    pub logged_in: bool,
    pub me: &'a str,
    pub me_id: i32,
    pub screen: Screen,
    pub dialog: bool,
    pub options_open: bool,
    pub active: bool,
    pub idle_ms: f64,
    /// something over the chat took the mouse this frame
    pub mouse_taken: bool,
}

/// A request to the game.
/// `/np`'s line: "/me is <verb> <map>" with the map linked to its set / beatmap page when it has ids (stable's now-playing components).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NowPlaying {
    pub title: String,
    pub extra: String,
    pub verb: &'static str,
    pub set_id: i32,
    pub map_id: i32,
}

impl NowPlaying {
    /// Listening to the map (menu, song select, ranking): its sort title ("Artist - Title", else the title, else the file name).
    pub fn listening(artist: &str, title: &str, file: &str, ids: (i32, i32)) -> Self {
        let title = if !artist.is_empty() {
            format!("{artist} - {title}")
        } else if !title.is_empty() {
            title.to_string()
        } else {
            file.to_string()
        };
        Self {
            title,
            extra: String::new(),
            verb: "listening to",
            set_id: ids.1,
            map_id: ids.0,
        }
    }

    /// Playing (or watching) it: the difficulty in brackets, the mode and the mods after the link. `keys`: mania's key count.
    pub fn playing(
        mut self,
        version: &str,
        mode: u8,
        mods: i32,
        keys: Option<usize>,
        watching: bool,
    ) -> Self {
        self.title = format!("{} [{version}]", self.title);
        let mut e = match mode {
            1 => " <Taiko>",
            2 => " <CatchTheBeat>",
            3 => " <osu!mania>",
            _ => "",
        }
        .to_string();
        let has = |b: i32| mods & b != 0;
        for (bit, s) in [(2, " -Easy"), (1, " -NoFail"), (8, " +Hidden")] {
            if has(bit) {
                e += s
            }
        }
        if has(16384) {
            e += " +Perfect"
        } else if has(32) {
            e += " +SuddenDeath"
        }
        if has(16) {
            e += " +HardRock"
        }
        if has(512) {
            e += " +Nightcore"
        } else if has(64) {
            e += " +DoubleTime"
        }
        for (bit, s) in [
            (256, " -HalfTime"),
            (1024, " +Flashlight"),
            (4096, " -SpunOut"),
        ] {
            if has(bit) {
                e += s
            }
        }
        if has(4194304) {
            e += " |Cinema|"
        } else if has(2048) {
            e += " |Autoplay|"
        }
        for (bit, s) in [
            (8388608, " ~Target~"),
            (128, " ~Relax~"),
            (8192, " ~Autopilot~"),
        ] {
            if has(bit) {
                e += s
            }
        }
        if let Some(k) = keys.filter(|_| mode == 3) {
            e += &format!(" |{k}K|")
        }
        (self.extra, self.verb) = (e, if watching { "watching" } else { "playing" });
        self
    }

    /// The chat line; `web`: the website's base URL.
    pub fn line(&self, web: &str) -> String {
        let (t, e) = (&self.title, &self.extra);
        let map = if self.map_id > 0 {
            format!(
                "[{web}/beatmapsets/{}#/{} {t}]{e}",
                self.set_id, self.map_id
            )
        } else if self.set_id > 0 {
            format!("[{web}/beatmapsets/{} {t}]{e}", self.set_id)
        } else {
            format!("{t}{e}")
        };
        format!("/me is {} {map}", self.verb)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Out {
    Packet(u16, Vec<u8>),
    Presence(Vec<i32>),
    PresenceAll,
    Avatar(i32),
    /// a notification: text, colour, ms, what a click does (`click` for `Chat::clicked`)
    Notify {
        text: String,
        colour: [u8; 3],
        ms: f64,
        click: Option<String>,
    },
    /// stable's massive centre notice
    Massive(String, f64),
    /// a user's profile dialog; `true` = with the extra options (opened from a name in the chat, not a user panel)
    Url(String),
    Profile(i32, bool),
    ShowLogin,
    CloseOptions,
    /// `web/osu-markasread.php` for this channel
    MarkRead(String),
    /// the window flashes (and "match-start" plays with ChatAudibleHighlight)
    Flash,
    /// stable's `JoinGame(id, password)`: an invite / osu://mp link (the id as written; one that isn't a number is ignored)
    JoinGame(String, String),
}

/// One frame's results.
#[derive(Default)]
/// `wheel_taken`: the wheel scrolled one of its scroll areas (or the channel list has it); elsewhere over the chat it passes on, as in stable.
pub struct Frame {
    pub sounds: Vec<&'static str>,
    pub out: Vec<Out>,
    pub keys_taken: bool,
    pub mouse_taken: bool,
    pub wheel_taken: bool,
    /// the cursor is over the chat's background
    pub in_bounds: bool,
    pub tooltip: Option<String>,
}

struct Tex {
    tab: Option<Sp>,
    tab_close: Option<Sp>,
    tab_add: Option<Sp>,
    show: Option<Sp>,
    hide: Option<Sp>,
    online: Option<Sp>,
    hidemode: [Option<Sp>; 2],
    ticker: [Option<Sp>; 2],
    user_bg: Option<Sp>,
    user_border: Option<Sp>,
    modes: [Option<Sp>; 4],
    boxes: (Option<Sp>, Option<Sp>),
    caps: Option<(Sp, Sp, Sp)>,
}

/// A laid-out message: its name and text lines, the text's x, height, link boxes (x, y, w, url index), emoji (x, y, code).
struct Layout {
    name: Vec<String>,
    text: Vec<String>,
    text_x: f32,
    height: f32,
    links: Vec<(f32, f32, f32, usize)>,
    emoji: Vec<(f32, f32, u32)>,
}

/// A tab: its channel, place, colour, hover and the close button's hover.
struct Tab {
    name: String,
    pos: Mover,
    colour: Fader,
    label: Fader,
    hov: (bool, f64),
    close_hov: bool,
    alert: bool,
}

/// What a press landed on that clicks on its release: a link in a message, a sender's name, a user's panel.
enum Pressed {
    Link(String),
    Name(i32),
    Panel(i32),
}

pub struct Chat {
    tex: Tex,
    texts: Texts,
    skin_emoji: SkinLookup<'static>,
    emoji: HashMap<u32, Option<Sp>>,
    /// 0 hidden, 1 chat, 2 chat + users; the state before; when it last toggled
    vis: u8,
    last_vis: u8,
    /// the host wants an extended chat back at its normal size (the osu!direct panel is under it)
    pub shrink: bool,
    toggled: f64,
    /// the bottom part: shown since; alpha; y offset
    bottom: Fade,
    bottom_y: Mover,
    users_fade: Fade,
    pub channels: Vec<Channel>,
    tabs: Vec<Tab>,
    add_hov: (bool, f64),
    active: usize,
    drag_tab: Option<(usize, f32, f64, Option<usize>, i32)>,
    /// channels to join when offered (cfg ChatChannels); the last channel was re-selected; the channel tabs' row height
    local: Vec<String>,
    restored_last: bool,
    sep: f32,
    /// incoming messages waiting (one is shown per update), with the time each may show
    queue: VecDeque<(f64, Incoming)>,
    /// the active channel's layout cache and its width; scroll (in content units from the clamping start)
    lay: Vec<Option<Layout>>,
    lay_w: f32,
    scroll: Scroll,
    clamp: f32,
    content: f32,
    chat_drag: crate::options::DragPan,
    thumb_hov: (bool, bool),
    thumb_drawn: Option<[f32; 4]>,
    thumb_vis: Fade,
    /// typing: the text box, history, the last private correspondent, now playing
    text: String,
    edit: TextEdit,
    history: Vec<String>,
    hist_at: usize,
    last_private: Option<String>,
    /// the send line's text offset (scrolled for long text), its length, whether the text changed this frame
    send_off: usize,
    send_len: f32,
    send_changed: bool,
    cursor_at: f64,
    /// silenced until this game time
    silenced: f64,
    /// the ticker: text, colour, shown at
    ticker: Option<(String, [u8; 3], f64)>,
    ticker_last: usize,
    /// bottom-right buttons: shown; hover of show / online / hidemode / ticker; which button was hidden by long text
    buttons: Fade,
    btn_hov: [(bool, f64); 4],
    btn_fade: [Fade; 2],
    btn_tint: [Fader; 4],
    /// each button's hover effect (colour back to, colour to; pSprite.HoverEffect: hovering fades from the current colour to the
    /// second, leaving to the first, 100 ms) and the (Ticker, AutoChatHide) settings the effects were made for
    btn_eff: [([u8; 3], [u8; 3]); 4],
    btn_cfg: (bool, bool),
    /// users: by id and in panel order; friends; ignore lists (chat, highlights, private); highlight words
    pub users: HashMap<i32, OnlineUser>,
    order: Vec<i32>,
    friends: HashSet<i32>,
    ignore: [Vec<String>; 3],
    highlights: Vec<String>,
    /// friend alerts: (online, offline) queues and the time each last grew
    alerts: (Vec<String>, Vec<String>, f64, f64),
    /// the users panel: sort mode, filter, search, mode filter, lock, filtered ids, resort time, update mode sent, last full update
    sort: usize,
    filter: Dropdown,
    search: String,
    search_edit: TextEdit,
    search_focus: bool,
    modes: [bool; 4],
    mode_tint: [Fader; 4],
    mode_hov: [bool; 4],
    lock: Checkbox,
    filtered: Vec<i32>,
    resort_at: f64,
    resort_every: f64,
    update_mode: Option<i32>,
    full_update: f64,
    near: f32,
    total: usize,
    users_scroll: Scroll,
    users_drag: crate::options::DragPan,
    users_scrolled: f64,
    /// the user panel's scrollbar thumb: shown, as last drawn, hovered (last frame, this frame), the area's alpha as last drawn
    users_thumb_vis: Fade,
    users_thumb_drawn: Option<[f32; 4]>,
    users_thumb_hov: (bool, bool),
    users_a: f32,
    sort_hov: [(bool, f64); 5],
    sort_colour: [(Fader, Fader); 5],
    /// the channel list dialog
    list: Option<ChannelList>,
    /// mark-as-read: (channel, due)
    mark: Option<(String, f64)>,
    marked: Option<(String, usize)>,
    /// a press inside the chat or users panel waiting for its release
    press: Option<((f32, f32), Pressed)>,
    prev_buttons: i32,
    last: f64,
    me: String,
    /// the hovered message line link or name: (message index, link or usize::MAX for the name)
    hov_line: Option<(usize, usize)>,
    l: HashMap<String, String>,
    inst: std::path::PathBuf,
    /// in a multiplayer match (`/invite` sends then)
    pub in_match: bool,
    /// window height (text sizes), the built-in resources, requests made outside `update`, a channel to remember as the last one
    h: f32,
    res: &'static [&'static Resources],
    pending: Vec<Out>,
    last_channel: Option<String>,
    me_id: i32,
    /// what `/np` reports (the game sets it per screen), and the last title it sent with when (game ms)
    pub np: Option<NowPlaying>,
    np_last: (String, f64),
    /// users whose panel background showed in the users area last frame (stable's `IsVisible`), and this frame's so far
    seen: HashSet<i32>,
    seen_next: HashSet<i32>,
    /// the users button's own fade, the buttons shown, the chat hidden by AutoChatHide, a link's hover start, the send line's text
    online_fade: Fade,
    btn_vis: bool,
    force_hide: bool,
    link_hov: (bool, f64),
    send_shown: String,
    /// cfg HighlightWords / IgnoreList as last loaded (stable reloads them when they change)
    lists_seen: (String, String),
    /// the game's requests (`want`), applied at the next update
    wants: Vec<Want>,
}

/// The channel list: search text, row hover, scroll, opened at.
struct ChannelList {
    at: f64,
    search: String,
    edit: TextEdit,
    hov: Option<String>,
    scroll: Scroll,
    close_hov: (bool, f64),
    closing: Option<f64>,
}

impl Chat {
    /// The skin changed: its button sprites and emoji.
    pub fn reskin(&mut self, skin: &SkinLookup) {
        self.tex.caps = crate::dialog::button_caps(skin);
        (self.skin_emoji.skin_dir, self.skin_emoji.hires) = (skin.skin_dir.clone(), skin.hires);
        self.emoji.clear();
    }
    pub fn new(
        skin: &SkinLookup,
        res: &'static [&'static Resources],
        l: HashMap<String, String>,
        cfg: &Cfg,
        inst: &std::path::Path,
    ) -> Self {
        let get = |n: &str| {
            skin.find_in(n, osm_assets::Source::Builtin).map(|f| Sp {
                img: Arc::new(f.img),
                scale: f.scale,
            })
        };
        let tex = Tex {
            tab: get("selection-tab"),
            tab_close: get("selection-tab-close"),
            tab_add: get("selection-tab-add"),
            show: get("overlay-show"),
            hide: get("overlay-hide"),
            online: get("overlay-online"),
            hidemode: [get("overlay-hidemode"), get("overlay-hidemode2")],
            ticker: [get("overlay-ticker"), get("overlay-ticker2")],
            user_bg: get("user-bg"),
            user_border: get("user-border"),
            modes: [
                "mode-osu-small",
                "mode-taiko-small",
                "mode-fruits-small",
                "mode-mania-small",
            ]
            .map(get),
            boxes: Checkbox::boxes(skin),
            caps: crate::dialog::button_caps(skin),
        };
        let lk = |k: &str| l.get(k).cloned().unwrap_or_else(|| k.to_string());
        let mut filter = Dropdown::new((220.0, 5.0), 98.0);
        filter.opts = vec![
            (lk("User_Filter_All"), 0),
            (lk("User_Filter_Friends"), 1),
            (lk("User_Filter_Near"), 3),
            (lk("User_Filter_Country"), 2),
        ];
        filter.select(match cfg.str("UserFilter").unwrap_or("All") {
            "Friends" | "1" => 1,
            "Country" | "2" => 2,
            "Near" | "3" => 3,
            _ => 0,
        });
        let mut lock = Checkbox::new((330.0, 5.0), lk("ChatEngine_LockPanels"), false);
        lock.scale = 0.8;
        let sort = match cfg.str("ChatSortMode").unwrap_or("Rank") {
            "Name" | "0" => 0,
            "Country" | "2" => 2,
            "WorldMap" | "3" => 3,
            "Timezone" | "4" => 4,
            _ => 1,
        };
        let mut c = Self {
            tex,
            texts: Texts::new(res),
            skin_emoji: SkinLookup {
                beatmap_dir: None,
                skin_dir: skin.skin_dir.clone(),
                builtin: res,
                hires: skin.hires,
            },
            emoji: HashMap::new(),
            vis: 0,
            last_vis: 0,
            shrink: false,
            toggled: f64::MIN,
            bottom: Fade::new(false),
            bottom_y: Mover::new((0.0, 80.0)),
            users_fade: Fade::new(false),
            channels: vec![],
            tabs: vec![],
            add_hov: (false, f64::MIN),
            active: 0,
            drag_tab: None,
            local: vec![],
            restored_last: false,
            sep: 6.0,
            queue: VecDeque::new(),
            lay: vec![],
            lay_w: 0.0,
            scroll: Scroll {
                pos: 0.0,
                vel: 0.0,
                decay: -0.98,
                max: 0.0,
            },
            clamp: 0.0,
            content: 0.0,
            chat_drag: Default::default(),
            thumb_hov: (false, false),
            thumb_drawn: None,
            thumb_vis: Fade::new(false),
            text: String::new(),
            edit: TextEdit::default(),
            history: vec![],
            hist_at: 0,
            last_private: None,
            send_off: 0,
            send_len: 0.0,
            send_changed: false,
            cursor_at: 0.0,
            silenced: f64::MIN,
            ticker: None,
            ticker_last: 0,
            buttons: Fade::new(false),
            btn_hov: [(false, f64::MIN); 4],
            btn_fade: [Fade::new(true); 2],
            // the online users button starts grey (the chat is hidden) but with the toggle button's white → pink effect until the chat
            // first opens or closes (stable's `updateOnlineButtons` only runs then), so hovering it before that leaves it white
            btn_tint: {
                let (tk, hm) = (cfg.bool("Ticker", false), cfg.bool("AutoChatHide", true));
                [
                    Fader::new(WHITE),
                    Fader::new(GRAY),
                    Fader::new(state_colour(hm)),
                    Fader::new(state_colour(tk)),
                ]
            },
            btn_eff: {
                let (tk, hm) = (cfg.bool("Ticker", false), cfg.bool("AutoChatHide", true));
                [
                    (WHITE, PINK),
                    (WHITE, PINK),
                    state_effect(hm),
                    state_effect(tk),
                ]
            },
            btn_cfg: (cfg.bool("Ticker", false), cfg.bool("AutoChatHide", true)),
            users: HashMap::new(),
            order: vec![],
            friends: HashSet::new(),
            ignore: Default::default(),
            highlights: vec![],
            alerts: (vec![], vec![], 0.0, 0.0),
            sort,
            filter,
            search: String::new(),
            search_edit: TextEdit::default(),
            search_focus: false,
            modes: [true; 4],
            mode_tint: [Fader::new(WHITE); 4],
            mode_hov: [false; 4],
            lock,
            filtered: vec![],
            resort_at: 0.0,
            resort_every: 5000.0,
            update_mode: None,
            full_update: 0.0,
            near: 0.01,
            total: 0,
            users_scroll: Scroll {
                pos: 0.0,
                vel: 0.0,
                decay: -0.98,
                max: 0.0,
            },
            users_drag: Default::default(),
            users_scrolled: -1.0,
            users_thumb_vis: Fade::new(false),
            users_thumb_drawn: None,
            users_thumb_hov: (false, false),
            users_a: 0.0,
            sort_hov: [(false, f64::MIN); 5],
            sort_colour: std::array::from_fn(|t| {
                if SORT_TABS[t] == sort {
                    (Fader::new(WHITE), Fader::new([0; 3]))
                } else {
                    (Fader::new(CRIMSON), Fader::new(WHITE))
                }
            }),
            list: None,
            mark: None,
            marked: None,
            press: None,
            prev_buttons: 0,
            last: f64::NAN,
            me: String::new(),
            hov_line: None,
            l,
            inst: inst.to_path_buf(),
            in_match: false,
            h: 480.0,
            res,
            pending: vec![],
            last_channel: None,
            me_id: 0,
            np: None,
            np_last: (String::new(), f64::NEG_INFINITY),
            seen: HashSet::new(),
            seen_next: HashSet::new(),
            online_fade: Fade::new(false),
            btn_vis: false,
            force_hide: false,
            link_hov: (false, f64::MIN),
            send_shown: String::new(),
            lists_seen: Default::default(),
            wants: vec![],
        };
        c.load_settings(cfg);
        let osu = c.add_channel("#osu", true, false, cfg, 0.0);
        c.select(osu.unwrap_or(0), cfg, 0.0);
        c
    }

    fn l(&self, k: &str) -> String {
        self.l.get(k).cloned().unwrap_or_else(|| k.to_string())
    }

    /// stable's `LoadSettings`: highlight words, the channels to join, the ignore lists ("name@flags", c chat, h highlights, p PMs; cp by default).
    pub fn load_settings(&mut self, cfg: &Cfg) {
        self.lists_seen = (
            cfg.str("HighlightWords").unwrap_or("").to_string(),
            cfg.str("IgnoreList").unwrap_or("").to_string(),
        );
        self.highlights = cfg
            .str("HighlightWords")
            .unwrap_or("")
            .split(' ')
            .filter(|w| !w.is_empty())
            .map(str::to_string)
            .collect();
        self.highlights.dedup();
        self.local = cfg
            .str("ChatChannels")
            .unwrap_or("")
            .split(' ')
            .filter(|w| !w.is_empty())
            .map(str::to_string)
            .collect();
        self.ignore = Default::default();
        for e in cfg
            .str("IgnoreList")
            .unwrap_or("")
            .split(' ')
            .filter(|w| !w.is_empty())
        {
            let (name, flags) = e.split_once('@').unwrap_or((e, "cp"));
            for (i, f) in ['c', 'h', 'p'].iter().enumerate() {
                if flags.contains(*f) && !self.ignore[i].contains(&name.to_lowercase()) {
                    self.ignore[i].push(name.to_lowercase())
                }
            }
        }
    }

    pub fn visible(&self) -> bool {
        self.vis != 0
    }
    pub fn extended(&self) -> bool {
        self.vis == 2
    }
    /// The channel list dialog is up (it takes all input, like a dialog).
    pub fn modal(&self) -> bool {
        self.list.as_ref().is_some_and(|l| l.closing.is_none())
    }

    // ---- channels --------------------------------------------------------------------------------------------------------------

    fn find(&self, name: &str) -> Option<usize> {
        self.channels.iter().position(|c| c.name == name)
    }
    fn active_name(&self) -> String {
        self.channels
            .get(self.active)
            .map_or_else(String::new, |c| c.name.clone())
    }

    /// stable's `AddChannel(channel, alreadyJoined, doJoin)`: the channel's index, None when it couldn't be joined.
    fn add_channel(
        &mut self,
        name: &str,
        joined: bool,
        join: bool,
        cfg: &Cfg,
        now: f64,
    ) -> Option<usize> {
        self.add_channel_info(name, "", 0, joined, join, cfg, now)
    }

    #[allow(clippy::too_many_arguments)]
    fn add_channel_info(
        &mut self,
        name: &str,
        topic: &str,
        users: i16,
        joined: bool,
        mut join: bool,
        cfg: &Cfg,
        now: f64,
    ) -> Option<usize> {
        if name == "#spectator" && !cfg.bool("ShowSpectators", true) {
            return None;
        }
        join |= self.local.iter().any(|c| c == name) && !joined;
        let i = match self.find(name) {
            Some(i) => {
                if !topic.is_empty() || users > 0 {
                    (self.channels[i].topic, self.channels[i].users) = (topic.into(), users)
                }
                i
            }
            None => {
                let mut c = Channel::new(name);
                (c.joined, c.topic, c.users) = (joined, topic.into(), users);
                self.channels.push(c);
                self.channels.len() - 1
            }
        };
        let c = &mut self.channels[i];
        if !c.name.starts_with('#') {
            c.removeable = true
        }
        c.closeable = c.name != "#multiplayer";
        if name == "#multiplayer" || name == "#spectator" {
            self.channels[i].removeable = true;
            self.add_tab(name, true, now);
            self.select(i, cfg, now);
        } else if join {
            if !self.join(i, false, now) {
                return None;
            }
            self.add_tab(name, false, now);
        } else if joined {
            self.add_tab(name, false, now);
        }
        if !self.restored_last
            && cfg.str("ChatLastChannel") == Some(name)
            && self.tabs.iter().any(|t| t.name == name)
        {
            self.select(i, cfg, now);
            self.restored_last = true;
        }
        Some(i)
    }

    /// stable's `Channel.Join`: true when joined or asked for; refused while joining or within 10 s of the last try.
    fn join(&mut self, i: usize, quick: bool, now: f64) -> bool {
        let c = &mut self.channels[i];
        let quick = quick || c.name == "#lobby";
        if c.joined {
            return true;
        }
        if c.joining || (!quick && now - c.join_time < 10000.0) {
            return false;
        }
        c.join_time = now;
        let name = c.name.clone();
        self.send(out::CHANNEL_JOIN, bancho::string(&name));
        let c = &mut self.channels[i];
        c.buffer
            .push(Msg::notice("Attempting to join channel...", LIGHT_CORAL));
        c.joining = true;
        true
    }

    fn leave(&mut self, i: usize) {
        if !self.channels[i].joined {
            return;
        }
        let name = self.channels[i].name.clone();
        self.send(out::CHANNEL_PART, bancho::string(&name));
        let c = &mut self.channels[i];
        (c.joined, c.joining, c.draft) = (false, false, String::new());
    }

    /// stable's `RemoveChannel(channel, userRequestedRemoval, forceRemove)`.
    fn remove_channel(&mut self, i: usize, by_user: bool, force: bool, cfg: &mut Cfg, now: f64) {
        let name = self.channels[i].name.clone();
        if name == "#spectator" && !force {
            self.leave(i);
            self.local.retain(|c| *c != name);
            self.remove_tab(&name, cfg, now);
            return;
        }
        self.out_mark(&name);
        self.leave(i);
        self.local.retain(|c| *c != name);
        let c = &self.channels[i];
        let drop_it = c.removeable || (c.joining && !c.joined);
        if by_user {
            let v = cfg
                .str("ChatChannels")
                .unwrap_or("")
                .replace(&name, "")
                .replace("  ", "");
            cfg.set("ChatChannels", v);
        }
        self.remove_tab(&name, cfg, now);
        if drop_it {
            let active = self.active_name();
            self.channels.remove(i);
            self.active = self.find(&active).unwrap_or(0);
            self.lay.clear();
        }
    }

    fn remove_by_name(&mut self, name: &str, cfg: &mut Cfg, now: f64) {
        if let Some(i) = self.find(name) {
            self.remove_channel(i, false, true, cfg, now)
        }
    }

    // ---- tabs ------------------------------------------------------------------------------------------------------------------

    fn tabs_wide(&self, vw: f32) -> usize {
        ((vw / 74.0) as usize).max(1)
    }

    fn tab_place(&self, i: usize, vw: f32) -> (f32, f32) {
        let m = self.tabs_wide(vw);
        (
            46.0 + (i % m) as f32 * 74.0,
            334.0 + 6.0 - 14.0 - self.sep * (i / m) as f32,
        )
    }

    fn add_tab(&mut self, name: &str, insert: bool, now: f64) {
        if self.tabs.iter().any(|t| t.name == name) {
            return;
        }
        let t = Tab {
            name: name.into(),
            pos: Mover::new((46.0 + self.tabs.len() as f32 * 74.0, 326.0)),
            colour: Fader::new(TAB),
            label: Fader::new(WHITE),
            hov: (false, f64::MIN),
            close_hov: false,
            alert: false,
        };
        if insert {
            self.tabs.insert(0, t)
        } else {
            self.tabs.push(t)
        }
        let _ = now;
    }

    fn remove_tab(&mut self, name: &str, cfg: &Cfg, now: f64) {
        let Some(k) = self.tabs.iter().position(|t| t.name == name) else {
            return;
        };
        self.tabs.remove(k);
        if self.active_name() == name && !self.tabs.is_empty() {
            let next = &self.tabs[k.min(self.tabs.len() - 1)].name.clone();
            if let Some(i) = self.find(next) {
                self.select(i, cfg, now)
            }
        }
    }

    /// Cycle the selected tab by `d` (stable's `ChangeTabCyclic`).
    fn cycle(&mut self, d: i32, cfg: &Cfg, now: f64) {
        if self.tabs.is_empty() {
            return;
        }
        let n = self.tabs.len() as i32;
        let cur = self
            .tabs
            .iter()
            .position(|t| t.name == self.active_name())
            .map_or(-1, |k| k as i32);
        let k = ((cur + d + n) % n).max(0) as usize;
        if let Some(i) = self.find(&self.tabs[k].name.clone()) {
            self.select(i, cfg, now)
        }
    }

    /// stable's tab change: the draft is kept, the channel joined, its messages shown from the bottom, ChatLastChannel kept.
    fn select(&mut self, i: usize, cfg: &Cfg, now: f64) {
        if i >= self.channels.len() {
            return;
        }
        if !(self.text.starts_with('!') || self.text.starts_with('/')) {
            if let Some(c) = self.channels.get_mut(self.active) {
                c.draft = self.text.clone()
            }
        }
        self.active = i;
        self.text = self.channels[i].draft.clone();
        self.edit = TextEdit::default();
        self.join(i, false, now);
        let name = self.channels[i].name.clone();
        if let Some(t) = self.tabs.iter_mut().find(|t| t.name == name) {
            t.alert = false
        }
        self.enforce_limit(i);
        self.reset_messages();
        if (self.restored_last
            || now > 20000.0
            || cfg.str("ChatLastChannel").unwrap_or("").is_empty())
            && name.starts_with('#')
        {
            self.last_channel = Some(name)
        }
        self.mark_read(now);
    }

    /// A private chat tab (not a #channel) is flashing with unread messages: exiting asks first.
    pub fn unread_private(&self) -> bool {
        self.tabs
            .iter()
            .any(|t| t.alert && !t.name.starts_with('#'))
    }
    fn set_alert(&mut self, name: &str) {
        let active = self.active_name();
        if let Some(t) = self
            .tabs
            .iter_mut()
            .find(|t| t.name == name && t.name != active)
        {
            t.alert = true
        }
    }

    // ---- messages --------------------------------------------------------------------------------------------------------------

    fn enforce_limit(&mut self, i: usize) {
        let b = &mut self.channels[i].buffer;
        if b.len() > 500 {
            b.drain(..b.len() - 500);
            if i == self.active {
                self.lay.clear()
            }
        }
    }

    fn push(&mut self, i: usize, m: Msg) {
        self.channels[i].buffer.push(m)
    }
    fn push_active(&mut self, m: Msg) {
        let i = self.active;
        if i < self.channels.len() {
            self.push(i, m)
        }
    }

    /// The message area shows the active channel from its newest message (stable's `ResetMessages`).
    fn reset_messages(&mut self) {
        self.lay.clear();
        self.scroll.pos = f32::MAX;
        self.scroll.vel = 0.0;
        self.scroll.decay = -0.98
    }

    fn mark_read(&mut self, now: f64) {
        let Some(c) = self.channels.get(self.active) else {
            return;
        };
        let key = (c.name.clone(), c.buffer.len());
        if self.marked.as_ref() == Some(&key) {
            return;
        }
        let own = c
            .buffer
            .last()
            .is_some_and(|m| !self.me.is_empty() && m.name.contains(&self.me));
        self.marked = Some(key);
        if !own {
            self.mark = Some((c.name.clone(), now + 1500.0))
        }
    }

    fn out_mark(&mut self, name: &str) {
        self.pending.push(Out::MarkRead(name.to_string()))
    }
}

// The pending outputs live on the struct between frames (messages can be handled outside `update`).
impl Chat {
    fn send(&mut self, id: u16, payload: Vec<u8>) {
        self.pending.push(Out::Packet(id, payload))
    }
}

// ---- the server ------------------------------------------------------------------------------------------------------------------

impl Chat {
    /// A chat packet from the server, shown `delay` ms from `now` (messages wait their turn in the queue).
    pub fn incoming(&mut self, p: Incoming, delay: f64, now: f64) {
        self.queue.push_back((now + delay, p))
    }

    /// A connection attempt starts.
    pub fn connecting(&mut self) {
        if !self.channels.is_empty() {
            let m = Msg::notice(self.l("BanchoClient_Connecting"), ORANGE_RED);
            self.push(0, m)
        }
    }

    /// The connection dropped (stable's `disconnect`): multiplayer / spectator channels go, the others need joining again, the users
    /// list and friends are cleared.
    pub fn disconnected(&mut self, cfg: &mut Cfg, now: f64) {
        for n in ["#multiplayer", "#spectator"] {
            if let Some(i) = self.find(n) {
                self.tabs.retain(|t| t.name != n);
                let a = self.active_name();
                self.channels.remove(i);
                self.active = self.find(&a).unwrap_or(0)
            }
        }
        for c in &mut self.channels {
            if !c.virt {
                (c.joined, c.joining, c.draft) = (false, false, String::new())
            }
        }
        let _ = (cfg, now);
        self.users.clear();
        self.order.clear();
        self.filtered.clear();
        self.friends.clear();
        self.resort_at = 0.0;
        self.update_mode = None;
        self.lay.clear();
    }

    pub fn presence(&mut self, p: Presence, cfg: &Cfg, now: f64) {
        let id = p.user_id;
        let u = self.users.entry(id).or_insert_with(|| OnlineUser::new(id));
        if !u.connected {
            u.connected = true
        }
        if !self.order.contains(&id) {
            self.order.push(id)
        }
        let u = self.users.get_mut(&id).unwrap();
        u.name = p.name.clone();
        if !u.is_osu || p.is_osu {
            u.is_osu = p.is_osu
        }
        u.rank = p.rank;
        u.pres = Some(p);
        if !u.loaded {
            u.loaded = true;
            // stable's `CheckFriend`
            if self.friends.contains(&id) {
                let n = u.name.clone();
                u.friend = true;
                self.friend_online(n, now)
            }
        }
        let _ = cfg;
        self.status_line(id, now);
    }

    pub fn stats(&mut self, s: Stats, now: f64) {
        let id = s.user_id;
        let never = self.l("User_Neverplayed");
        let seen = self.seen.contains(&id);
        if let Some(u) = self.users.get_mut(&id) {
            // stable's change popups: not for the first stats, a play mode change, or a panel not on screen last frame
            u.changes.retain(bancho::StatChange::live);
            if let Some(old) = u
                .stats
                .as_ref()
                .filter(|o| seen && o.status.mode == s.status.mode)
            {
                u.changes.extend(bancho::StatChange::between(
                    old,
                    &s,
                    u.rank,
                    info_ext(old, &never),
                ))
            }
            u.rank = s.rank;
            u.stats = Some(s);
            self.status_line(id, now)
        }
        if id == self.me_id {
            self.modes = [false; 4];
            let m = self.users.get(&id).map_or(0, |u| u.mode()) as usize;
            self.modes[m.min(3)] = true
        }
    }

    /// the user's friends (user ids)
    pub fn friends(&self) -> &HashSet<i32> {
        &self.friends
    }
    pub fn avatar(&mut self, id: i32, img: Image) {
        if let Some(u) = self.users.get_mut(&id) {
            u.avatar = Some(Arc::new(img))
        }
    }

    /// The status line ("HH:mm @ place\nAction map", the user's local time), shown for 4 s when it changes.
    fn status_line(&mut self, id: i32, now: f64) {
        let Some(u) = self.users.get_mut(&id) else {
            return;
        };
        let tz = u.pres.as_ref().map_or(0, |p| p.timezone);
        let utc = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        let local = utc + tz as i64 * 3600;
        let (hh, mm) = (local.rem_euclid(86400) / 3600, local.rem_euclid(3600) / 60);
        let st = u.stats.as_ref().map(|s| &s.status);
        let text = format!(
            "{hh:02}:{mm:02} @ {}\n{} {}",
            u.location(),
            ACTIONS
                .get(st.map_or(0, |s| s.action) as usize)
                .copied()
                .unwrap_or("Unknown"),
            st.map_or("", |s| s.text.as_str())
        );
        if text != u.status {
            u.status = text;
            if u.placed {
                u.status_at = now
            }
        }
    }

    /// One queued packet per update (stable's message queue), while the chat shows, nothing is played, or PopupDuringGameplay is on.
    fn run_queue(&mut self, cfg: &mut Cfg, now: f64, playing: bool, active: bool) {
        if !(self.visible() || !playing || cfg.bool("PopupDuringGameplay", true)) {
            return;
        }
        // the non-message packets don't wait
        while let Some((t, p)) = self.queue.front() {
            if *t > now {
                break;
            }
            let is_msg = matches!(p, Incoming::Message(_));
            let (_, p) = self.queue.pop_front().unwrap();
            self.handle(p, cfg, now, active);
            if is_msg {
                break;
            }
        }
    }

    fn handle(&mut self, p: Incoming, cfg: &mut Cfg, now: f64, active: bool) {
        match p {
            Incoming::Message(m) => self.message(m, false, true, cfg, now, active),
            Incoming::Invite(m) => {
                if self
                    .users
                    .get(&m.sender_id)
                    .is_some_and(|u| cfg.bool("AllowPublicInvites", true) || u.friend)
                {
                    self.message(m, false, true, cfg, now, active)
                }
            }
            Incoming::PmsBlocked(t) => {
                let s = self.l("Bancho_NoFriendPMBlocked").replace("{0}", &t);
                self.push_active(Msg::notice(s, ORANGE_RED))
            }
            Incoming::TargetSilenced(t) => {
                let s = self.l("Bancho_TargetIsSilenced").replace("{0}", &t);
                self.push_active(Msg::notice(s, ORANGE_RED))
            }
            Incoming::ChannelJoined(name) => match self.find(&name) {
                Some(i) => {
                    let c = &mut self.channels[i];
                    if !c.joined {
                        (c.joined, c.joining, c.draft) = (true, false, String::new());
                        c.buffer
                            .push(Msg::notice(format!("Joined {name}!"), YELLOW_GREEN))
                    }
                }
                None => {
                    self.add_channel(&name, true, true, cfg, now);
                }
            },
            Incoming::ChannelAvailable {
                name,
                topic,
                users,
                joined,
            } => {
                if !name.is_empty() {
                    self.add_channel_info(&name, &topic, users, joined, false, cfg, now);
                }
            }
            Incoming::ChannelRevoked(name) => self.remove_by_name(&name, cfg, now),
            Incoming::ChannelInfoEnd => {
                self.channel_order(cfg);
                let me = cfg.str("Username").unwrap_or("").to_string();
                let msgs = [
                    (
                        self.l("BanchoClient_WelcomeUser").replace("{0}", &me),
                        WHITE,
                    ),
                    (self.l("BanchoClient_CommandHelp"), LIGHT_GRAY),
                    (self.l("BanchoClient_Behaviour"), LIGHT_GRAY),
                ];
                for (t, c) in msgs {
                    self.push(0, Msg::notice(t, c))
                }
            }
            Incoming::Friends(ids) => {
                for id in ids {
                    if self.friends.insert(id) {
                        if let Some(u) = self.users.get_mut(&id).filter(|u| u.loaded) {
                            u.friend = true;
                            let n = u.name.clone();
                            self.friend_online(n, now)
                        }
                    }
                }
            }
            Incoming::UserQuit(id, state) => self.user_quit(id, state, now),
            Incoming::UserSilenced(id) => {
                for c in &mut self.channels {
                    c.buffer.retain(|m| m.user != Some(id));
                    self.lay.clear()
                }
            }
            Incoming::PresenceIds(ids) => {
                for id in ids {
                    if let std::collections::hash_map::Entry::Vacant(e) = self.users.entry(id) {
                        e.insert(OnlineUser::new(id));
                        self.order.push(id)
                    }
                    if self.friends.contains(&id) && !self.users[&id].loaded {
                        self.pending.push(Out::Presence(vec![id]))
                    }
                }
            }
            Incoming::SilenceEnd(s) => {
                self.silenced = if s <= 0 {
                    f64::MIN
                } else {
                    now + s as f64 * 1000.0
                }
            }
            Incoming::ToggleBlockPms => {
                let v = !cfg.bool("BlockNonFriendPM", false);
                cfg.set("BlockNonFriendPM", if v { "1" } else { "0" }.into())
            }
            _ => {}
        }
    }

    /// The tabs in the order of cfg ChatChannels, the rest after (stable's `LoadUserChannelOrder`).
    fn channel_order(&mut self, cfg: &Cfg) {
        let want: Vec<String> = cfg
            .str("ChatChannels")
            .unwrap_or("")
            .split(' ')
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect();
        let mut tabs: Vec<Tab> = vec![];
        for w in &want {
            if let Some(k) = self.tabs.iter().position(|t| &t.name == w) {
                tabs.push(self.tabs.remove(k))
            }
        }
        tabs.append(&mut self.tabs);
        self.tabs = tabs;
    }

    fn user_quit(&mut self, id: i32, state: u8, now: f64) {
        let Some(u) = self.users.get_mut(&id) else {
            return;
        };
        match state {
            2 => u.is_osu = false,
            1 => u.is_osu = true,
            _ => {
                if u.friend {
                    let n = u.name.clone();
                    self.alerts.3 = now;
                    self.alerts.0.retain(|x| *x != n);
                    if !self.alerts.1.contains(&n) {
                        self.alerts.1.push(n)
                    }
                }
                let u = self.users.get_mut(&id).unwrap();
                u.connected = false;
                self.users.remove(&id);
                self.order.retain(|&x| x != id);
                self.filtered.retain(|&x| x != id);
            }
        }
    }

    fn friend_online(&mut self, name: String, now: f64) {
        self.alerts.2 = now;
        if self.alerts.1.contains(&name) {
            self.alerts.1.retain(|x| *x != name)
        } else if !self.alerts.0.contains(&name) {
            self.alerts.0.push(name)
        }
    }

    /// stable's `AddUserLog`: a message from BanchoBot in the local #userlog channel (made when needed), never a highlight.
    pub fn user_log(&mut self, text: &str, cfg: &mut Cfg, now: f64) {
        if let Some(i) = self.add_channel("#userlog", true, false, cfg, now) {
            self.channels[i].virt = true
        }
        self.message(
            ChatMessage {
                sender: "BanchoBot".into(),
                text: text.into(),
                target: "#userlog".into(),
                sender_id: 0,
            },
            false,
            false,
            cfg,
            now,
            true,
        );
    }

    /// stable's `HandleMessage`: filters, ignore lists, the channel (a private one opens a tab), /me, links, the name's colour, highlights
    /// (copied to #highlight, a notification while the chat is hidden), notifications for private messages.
    fn message(
        &mut self,
        m: ChatMessage,
        outgoing: bool,
        mut allow_highlight: bool,
        cfg: &mut Cfg,
        now: f64,
        active: bool,
    ) {
        let target = m.target.clone();
        let sender = if outgoing {
            self.me.clone()
        } else {
            m.sender.clone()
        };
        let mut text = m.text.clone();
        if text.is_empty() {
            return;
        }
        if cfg.bool("ChatRemoveForeign", false) {
            let n = text.chars().filter(|&c| c > '~').count();
            text = text
                .chars()
                .map(|c| if c > '~' { ' ' } else { c })
                .collect();
            if n > text.chars().count() / 2 {
                return;
            }
        }
        if target == "#spectator" && !cfg.bool("ShowSpectators", true) {
            return;
        }
        let private = m.private();
        let key = sender.to_lowercase().replace(' ', "_");
        if !outgoing
            && ((!private && self.ignore[0].contains(&key))
                || (private && self.ignore[2].contains(&key)))
        {
            return;
        }
        let ch = if private {
            let name = if outgoing {
                target.clone()
            } else {
                sender.clone()
            };
            match self.find(&name) {
                Some(i) => Some(i),
                None => {
                    let i = self.add_channel(&name, true, false, cfg, now);
                    if let Some(i) = i {
                        self.channels[i].virt = true;
                        self.channels[i].joined = true
                    }
                    i
                }
            }
        } else {
            self.find(&target)
        };
        let Some(ci) = ch else { return };
        let ch_name = self.channels[ci].name.clone();
        self.set_alert(&ch_name);
        if private && sender == "BanchoBot" {
            self.swap_channel(ci, cfg, now)
        }
        let mut name = sender.clone();
        let action = text.starts_with("\u{1}ACTION ") && text.len() >= 8;
        if action {
            text = text[8..].trim_matches('\u{1}').to_string();
            name = format!("*{name}");
        } else {
            if text.contains('\u{1}') || text.starts_with('/') {
                return;
            }
            name.push(':');
        }
        let f = links::format(&text, self.emoji_width());
        let mut f = f;
        let names: Vec<String> = self.channels.iter().map(|c| c.name.clone()).collect();
        f.links.retain(|l| {
            !l.url.starts_with("osu://chan/") || names.iter().any(|n| *n == l.url[11..])
        });
        name = format!("{} {name}", local_hhmm());
        if private && !outgoing {
            if !self.visible() && cfg.bool("ChatMessageNotification", true) {
                let t = self
                    .l("ChatEngine_PrivateMessageReceived")
                    .replace("{0}", &sender);
                self.pending.push(Out::Notify {
                    text: t,
                    colour: DARK_ORCHID,
                    ms: 6000.0,
                    click: Some(format!("chat:{}", m.sender_id)),
                });
            }
            if !active {
                self.pending.push(Out::Flash)
            }
            self.last_private = Some(sender.clone());
        }
        allow_highlight &= cfg.bool("AllowNowPlayingHighlights", false)
            || !action
            || !text.starts_with("is ")
            || !text.contains(" - ");
        let perms = self
            .users
            .get(&m.sender_id)
            .filter(|_| !outgoing)
            .map(|u| u.permissions());
        let known = perms.is_some();
        let me = self.me.clone();
        let colour = if sender == me || sender == me.replace(' ', "_") {
            WHITE
        } else if !allow_highlight
            || target == "#highlight"
            || private
            || outgoing
            || self.ignore[1].contains(&key)
            || !self.highlighted(&text, cfg)
        {
            if sender == "BanchoBot" {
                [250, 129, 198]
            } else if action {
                WHITE
            } else if private {
                [89, 116, 255]
            } else {
                match perms {
                    None => [255, 240, 154],
                    Some(p) if p & 16 != 0 => [116, 208, 255],
                    Some(p) if p & 2 != 0 => ORANGE_RED,
                    Some(p) if p & 8 != 0 => [183, 232, 255],
                    Some(p) if p & 4 == 0 => [255, 240, 154],
                    _ => [255, 223, 46],
                }
            }
        } else {
            if cfg.bool("ChatHighlightName", true) {
                if !self.visible() {
                    let t = self.l("ChatEngine_Mention").replace("{0}", &m.sender);
                    self.pending.push(Out::Notify {
                        text: t,
                        colour: DARK_ORCHID,
                        ms: 6000.0,
                        click: Some(format!("chan:{ch_name}")),
                    });
                }
                if !active {
                    self.pending.push(Out::Flash)
                }
            }
            if let Some(h) = self.add_channel("#highlight", true, false, cfg, now) {
                self.channels[h].virt = true
            }
            self.set_alert("#highlight");
            let copy = ChatMessage {
                sender: m.sender.clone(),
                text: format!("{target} {text}"),
                target: "#highlight".into(),
                sender_id: m.sender_id,
            };
            self.message(copy, false, true, cfg, now, active);
            YELLOW_GREEN
        };
        let uid = if outgoing {
            Some(self.me_id)
        } else if m.sender_id != 0 || known {
            Some(m.sender_id)
        } else {
            None
        };
        let ci = self.find(&ch_name).unwrap_or(ci);
        self.channels[ci].buffer.push(Msg {
            name,
            content: f.text,
            colour,
            user: uid,
            links: f.links,
            original: Some(text.clone()),
        });
        if cfg.bool("LogPrivateMessages", false) && sender != "BanchoBot" && private && !outgoing {
            self.log_line(&sender, &m.text, false)
        }
        if ci == self.active {
            self.enforce_limit(ci)
        }
    }

    /// stable's highlight check: the user's name (spaces also as '_') and the highlight words, as whole words (letters around end it,
    /// except for scripts that use no spaces).
    fn highlighted(&self, s: &str, cfg: &Cfg) -> bool {
        let name = cfg.str("Username").unwrap_or("").to_string();
        let mut needles = vec![name.clone()];
        if name.find(' ').is_some_and(|i| i > 0) {
            needles.push(name.replace(' ', "_"))
        }
        needles.extend(self.highlights.iter().cloned());
        needles.iter().any(|n| highlight_in(n, s))
    }

    fn swap_channel(&mut self, i: usize, cfg: &Cfg, now: f64) {
        let name = self.channels[i].name.clone();
        if !self.local.contains(&name) {
            self.add_channel(&name, false, true, cfg, now);
        }
        self.select(i, cfg, now);
    }

    fn log_line(&self, user: &str, text: &str, outgoing: bool) {
        let dir = self.inst.join("Chat");
        let _ = std::fs::create_dir_all(&dir);
        let safe: String = user
            .chars()
            .map(|c| {
                if "<>:\"/\\|?*".contains(c) || c.is_control() {
                    '_'
                } else {
                    c
                }
            })
            .collect();
        let who = if outgoing { self.me.as_str() } else { user };
        let line = if text.contains(" *") {
            format!("{} {text}\r\n", local_stamp())
        } else {
            format!("{} {who}: {text}\r\n", local_stamp())
        };
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join(format!("{safe}.txt")))
        {
            let _ = f.write_all(line.as_bytes());
        }
    }

    /// Blank characters an emoji takes: enough spaces for 10 units (stable measures its blank character).
    fn emoji_width(&self) -> usize {
        let w = self.texts.advance(" ", 12.0, 0, 480.0).max(1.0);
        (10.0 / w).ceil() as usize
    }
}

/// A word of `hay` equal to `needle`, ignoring case (stable's `checkHighlight(needle, haystack)`).
fn highlight_in(needle: &str, hay: &str) -> bool {
    if needle.is_empty() || hay.is_empty() {
        return false;
    }
    let (n, h): (Vec<char>, Vec<char>) = (
        needle.to_lowercase().chars().collect(),
        hay.to_lowercase().chars().collect(),
    );
    // no-space scripts (CJK and such, above U+0100 except Cyrillic) need no word boundary
    let free = |p: char| {
        !(('\u{0400}'..='\u{04ff}').contains(&p)
            || ('\u{0500}'..='\u{052f}').contains(&p)
            || ('\u{2de0}'..='\u{2dff}').contains(&p)
            || ('\u{a640}'..='\u{a69f}').contains(&p)
            || ('\u{1d2b}'..='\u{1d78}').contains(&p))
            && p > '\u{0100}'
    };
    let mut from = 0;
    while from + n.len() <= h.len() {
        let Some(at) = (from..=h.len() - n.len()).find(|&i| h[i..i + n.len()] == n[..]) else {
            return false;
        };
        let mut ok = true;
        if !free(n[0]) || !free(n[n.len() - 1]) {
            if at > 0 {
                ok &= !h[at - 1].is_alphabetic() || free(h[at - 1])
            }
            if ok && at + n.len() < h.len() {
                ok &= !h[at + n.len()].is_alphabetic() || free(h[at + n.len()])
            }
        }
        if ok {
            return true;
        }
        from = at + n.len();
        if from >= h.len().saturating_sub(1) {
            break;
        }
    }
    false
}

/// The local time as "HH:mm" (`DateTime.Now`).
fn local_hhmm() -> String {
    let (_, h, m) = local_now();
    format!("{h:02}:{m:02}")
}
/// "yyyy-MM-dd HH:mm" local
fn local_stamp() -> String {
    let (days, h, m) = local_now();
    let (y, mo, d) = civil(days);
    format!("{y:04}-{mo:02}-{d:02} {h:02}:{m:02}")
}

/// (days since 1970, hour, minute) of the local time.
fn local_now() -> (i64, i64, i64) {
    let t = osm_assets::local_now();
    (
        days_from_civil(t.year as i64, t.month as i64, t.day as i64),
        t.hour as i64,
        t.minute as i64,
    )
}

pub(crate) fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468
}

fn civil(z: i64) -> (i64, i64, i64) {
    let z = z + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + (m <= 2) as i64, m, d)
}

// ---- sending -----------------------------------------------------------------------------------------------------------------------

impl Chat {
    fn user_by_name(&self, name: &str) -> Option<&OnlineUser> {
        let n = name.to_lowercase();
        let find = |n: &str| {
            self.users
                .values()
                .find(|u| u.connected && u.name.to_lowercase() == n)
        };
        find(&n).or_else(|| find(&n.replace(' ', "_")))
    }

    /// stable's `SendMessage(text, channel, history)`: commands, else the message to the channel (or the user, for a private tab).
    fn send_message(
        &mut self,
        m: &str,
        channel: &str,
        history: bool,
        cfg: &mut Cfg,
        now: f64,
        connected: bool,
    ) {
        if m.is_empty() {
            return;
        }
        let m = m.split('\n').next().unwrap_or("").to_string();
        if m.is_empty() {
            return;
        }
        if history {
            self.history.drain(..self.hist_at.min(self.history.len()));
            self.hist_at = 0;
            self.history.insert(0, m.clone());
        }
        if !connected {
            self.push_active(Msg::notice(self.l("ChatEngine_NotConnected"), RED))
        }
        if let Some(rest) = m.strip_prefix("/bb ") {
            self.send_message("/chat BanchoBot", channel, false, cfg, now, connected);
            let a = self.active_name();
            return self.send_message(rest, &a, false, cfg, now, connected);
        }
        if channel == "#highlight" || channel == "#userlog" {
            return;
        }
        let mut m = m;
        if let Some(cmd) = m.strip_prefix('/') {
            let (word, arg) = match cmd.split_once(' ') {
                Some((w, a)) => (w.to_string(), Some(a.trim().to_string())),
                None => (cmd.to_string(), None),
            };
            let not_online = |s: &mut Self| {
                let t = s.l("ChatEngine_UserNotOnline");
                s.push_active(Msg::notice(t, RED))
            };
            match word.as_str() {
                "ignore" => {
                    if let Some(a) = arg {
                        let (name, flags) = a
                            .split_once('@')
                            .map_or((a.as_str(), "cp"), |(n, f)| (n, f));
                        match self.user_by_name(name).map(|u| u.name.clone()) {
                            Some(n) => self.ignore_user(&n, flags, cfg),
                            None => not_online(self),
                        }
                    }
                }
                "unignore" => {
                    if let Some(a) = arg {
                        match self.user_by_name(&a).map(|u| u.name.clone()) {
                            Some(n) => self.unignore_user(&n, cfg),
                            None => not_online(self),
                        }
                    }
                }
                // the same map again is sent only after 60 s; nothing without a current map
                "np" => {
                    if let Some(n) = self.np.clone() {
                        if self.np_last.0 != n.title || now - self.np_last.1 > 60000.0 {
                            self.np_last = (n.title.clone(), now);
                            return self.send_message(
                                &n.line(&bancho::web("osu")),
                                channel,
                                false,
                                cfg,
                                now,
                                connected,
                            );
                        }
                    }
                }
                "away" => {
                    let msg = ChatMessage {
                        text: arg.unwrap_or_default(),
                        ..Default::default()
                    };
                    let mut p = vec![];
                    msg.write(&mut p);
                    self.send(out::SET_AWAY, p)
                }
                "verify" => {
                    if let Some(a) = arg {
                        self.pending.push(Out::Url(format!(
                            "{}/p/forgot-email?id={a}",
                            bancho::web("osu")
                        )))
                    }
                }
                "watch" => {
                    // shortcut: spectating isn't ported; stable starts spectating the user here
                    match arg.as_deref().and_then(|a| self.user_by_name(a)) {
                        Some(_) => {
                            self.push_active(Msg::notice("Spectating isn't available yet.", RED))
                        }
                        None => {
                            if arg.is_some() {
                                not_online(self)
                            }
                        }
                    }
                }
                "savelog" => self.export_log(channel),
                "addfriend" => {
                    if let Some(a) = arg {
                        let a = a.replace('_', " ");
                        match self.user_by_name(&a).map(|u| (u.id, u.name.clone())) {
                            Some((id, _)) if id == self.me_id => {
                                let t = self.l("ChatEngine_FriendAddSelf");
                                self.push_active(Msg::notice(t, RED))
                            }
                            Some((id, n)) => self.toggle_friend(id, &n, true),
                            None => not_online(self),
                        }
                    }
                }
                "delfriend" => match arg
                    .as_deref()
                    .and_then(|a| self.user_by_name(a))
                    .map(|u| (u.id, u.name.clone()))
                {
                    Some((id, _)) if id == self.me_id => {
                        let t = self.l("ChatEngine_FriendRemoveSelf");
                        self.push_active(Msg::notice(t, RED))
                    }
                    Some((id, n)) => self.toggle_friend(id, &n, false),
                    None => not_online(self),
                },
                // (outside a match nothing happens)
                "invite" => match arg
                    .as_deref()
                    .and_then(|a| self.user_by_name(a))
                    .filter(|u| u.is_osu)
                    .map(|u| (u.id, u.name.clone()))
                {
                    None => not_online(self),
                    Some((id, name)) => {
                        if self.in_match {
                            self.send(crate::multi::out::INVITE, id.to_le_bytes().to_vec());
                            let t = self.l("ChatEngine_UserInvited").replace("{0}", &name);
                            self.push_active(Msg::notice(t, YELLOW_GREEN));
                        }
                    }
                },
                "chat" | "query" | "msg" => {
                    let who = match arg.filter(|a| !a.is_empty()) {
                        Some(a) => a,
                        None => match self.last_private.clone() {
                            Some(p) => p,
                            None => return,
                        },
                    };
                    let name = self
                        .user_by_name(&who)
                        .map_or(who.clone(), |u| u.name.clone());
                    self.start_chat(&name, cfg, now);
                }
                "close" => {
                    if !channel.starts_with('#') {
                        self.remove_by_name(channel, cfg, now)
                    }
                }
                "nopm" => {
                    let v = !cfg.bool("BlockNonFriendPM", false);
                    cfg.set("BlockNonFriendPM", if v { "1" } else { "0" }.into())
                }
                "help" => {
                    let k = |s: &Self, k: &str| s.l(k);
                    let mut v = vec![
                        Msg::notice(k(self, "ChatEngine_Help1"), YELLOW_GREEN),
                        Msg::notice(k(self, "ChatEngine_Help2"), LIGHT_GRAY),
                    ];
                    for (c, key) in [
                        ("/addfriend /delfriend <user>", "ChatEngine_Help3"),
                        ("/away <message>", "ChatEngine_Help4"),
                        ("/bb", "ChatEngine_Help5"),
                        ("/chat <user>", "ChatEngine_Help6"),
                        ("/clear", "ChatEngine_Help7"),
                        ("/help", "ChatEngine_Help8"),
                        ("/ignore <user>[@chp]", "ChatEngine_Help9"),
                    ] {
                        v.push(Msg::pair(c, k(self, key), ORANGE_RED))
                    }
                    v.push(Msg::pair("", "By adding an @ followed by the letters, c, h, and/or p, you may ignore them in chat, highlights, or PMs respectively.", ORANGE_RED));
                    for (c, key) in [
                        ("/unignore <user>", "ChatEngine_Help10"),
                        ("/keys", "ChatEngine_Help11"),
                        ("/me <action>", "ChatEngine_Help12"),
                        ("/np", "ChatEngine_HelpNowPlaying"),
                        ("/reply or /r", "ChatEngine_HelpReply"),
                        ("/savelog", "ChatEngine_HelpSavelog"),
                        ("/watch <user>", "ChatEngine_HelpSpectate"),
                        ("/nopm", "ChatEngine_HelpDisablePrivateMessage"),
                        ("/invite", "ChatEngine_HelpInvite"),
                    ] {
                        v.push(Msg::pair(c, k(self, key), ORANGE_RED))
                    }
                    for m in v {
                        self.push_active(m)
                    }
                }
                "clear" => {
                    let i = self.active;
                    self.channels[i].buffer.clear();
                    self.reset_messages()
                }
                "keys" => {
                    let mut v = vec![Msg::notice(self.l("ChatEngine_HelpKeys"), YELLOW_GREEN)];
                    for (c, key) in [
                        ("PageUp/PageDown", "ChatEngine_HelpPageUpDown"),
                        ("Tab", "ChatEngine_HelpAutocomplete"),
                        ("F8", "ChatEngine_HelpToggleChat"),
                        ("F9", "ChatEngine_HelpToggleOnlineUsers"),
                        ("Ctrl-C/V", "ChatEngine_HelpCopyPaste"),
                        ("Alt+0-9", "ChatEngine_HelpJumpTab"),
                    ] {
                        v.push(Msg::pair(c, self.l(key), ORANGE_RED))
                    }
                    for m in v {
                        self.push_active(m)
                    }
                }
                "r" | "reply" => {
                    let msg = m.split_once(' ').map_or("", |x| x.1).to_string();
                    match self.last_private.clone() {
                        Some(p) if self.user_by_name(&p).is_some() => {
                            let b = ChatMessage {
                                text: msg,
                                target: p,
                                ..Default::default()
                            };
                            let mut v = vec![];
                            b.write(&mut v);
                            self.send(out::SEND_PRIVATE, v);
                            self.message(b, true, true, cfg, now, true);
                        }
                        Some(p) => {
                            let t = self
                                .l("ChatEngine_LastPrivateMessageWentOffline")
                                .replace("{0}", &p);
                            self.push_active(Msg::notice(t, RED))
                        }
                        None => {
                            let t = self.l("ChatEngine_LastPrivateMessageNotExist");
                            self.push_active(Msg::notice(t, RED))
                        }
                    }
                }
                "me" => {
                    if m.trim().chars().count() < 5 {
                        return;
                    }
                    m = format!("\u{1}ACTION {}\u{1}", &m[4..]);
                }
                "j" | "join" => match arg {
                    None => self.open_list(now),
                    Some(a) => {
                        let a = if a.starts_with('#') {
                            a
                        } else {
                            format!("#{a}")
                        };
                        if let Some(i) = self.add_channel(&a, false, true, cfg, now) {
                            self.select(i, cfg, now)
                        }
                    }
                },
                "p" | "part" => {
                    let can = self
                        .find(channel)
                        .is_none_or(|i| self.channels[i].closeable);
                    if can {
                        let a = arg.unwrap_or_else(|| channel.to_string());
                        let a = if a.starts_with('#') {
                            a
                        } else {
                            format!("#{a}")
                        };
                        self.remove_by_name(&a, cfg, now)
                    }
                }
                _ => {}
            }
            if word != "me" {
                return;
            }
        }
        let private = !channel.starts_with('#');
        let b = ChatMessage {
            text: m.clone(),
            target: channel.to_string(),
            ..Default::default()
        };
        let mut v = vec![];
        b.write(&mut v);
        if private && channel != self.me {
            self.send(out::SEND_PRIVATE, v);
            if cfg.bool("LogPrivateMessages", false) && channel != "BanchoBot" {
                self.log_line(channel, &m, true)
            }
        } else if channel != "#announce" {
            self.send(out::SEND_MESSAGE, v)
        }
        let echo = ChatMessage {
            sender: cfg.str("Username").unwrap_or("").to_string(),
            text: m,
            target: channel.to_string(),
            sender_id: self.me_id,
        };
        self.message(echo, true, true, cfg, now, true);
    }

    fn toggle_friend(&mut self, id: i32, name: &str, on: bool) {
        if self.friends.contains(&id) == on {
            return;
        }
        if on {
            self.friends.insert(id);
        } else {
            self.friends.remove(&id);
        }
        if let Some(u) = self.users.get_mut(&id) {
            u.friend = on
        }
        let t = if on {
            format!("You are now friends with {name}.")
        } else {
            format!("You are no longer friends with {name}.")
        };
        self.pending.push(Out::Massive(t, 2000.0));
        self.send(
            if on {
                out::FRIEND_ADD
            } else {
                out::FRIEND_REMOVE
            },
            id.to_le_bytes().to_vec(),
        );
    }

    fn ignore_user(&mut self, name: &str, flags: &str, cfg: &mut Cfg) {
        let key = name.replace(' ', "_").to_lowercase();
        let mut what = String::new();
        for (i, (f, label)) in [('c', "chat"), ('h', "highlights"), ('p', "PMs")]
            .iter()
            .enumerate()
        {
            if flags.contains(*f) && !self.ignore[i].contains(&name.to_string()) {
                self.ignore[i].push(key.clone());
                what += &format!(", {label}")
            }
        }
        if what.is_empty() {
            let t = self.l("ChatEngine_IgnoreFailed").replace("{0}", name);
            self.push_active(Msg::notice(t, YELLOW))
        } else {
            self.push_active(Msg::pair(
                format!("You will no longer hear {name}."),
                format!(" {{{}}}", &what[2..]),
                YELLOW,
            ))
        }
        self.save_ignores(cfg);
    }

    fn unignore_user(&mut self, name: &str, cfg: &mut Cfg) {
        let key = name.replace(' ', "_").to_lowercase();
        let mut any = false;
        for l in &mut self.ignore {
            let n = l.len();
            l.retain(|x| *x != key);
            any |= l.len() != n
        }
        let k = if any {
            "ChatEngine_Unignore"
        } else {
            "ChatEngine_UnignoreFailed"
        };
        let t = self.l(k).replace("{0}", name);
        self.push_active(Msg::notice(t, YELLOW));
        self.save_ignores(cfg);
    }

    /// The ignore lists back into cfg IgnoreList ("name@flags").
    fn save_ignores(&self, cfg: &mut Cfg) {
        let mut names: Vec<&String> = self.ignore.iter().flatten().collect();
        names.sort();
        names.dedup();
        let v: Vec<String> = names
            .iter()
            .map(|n| {
                let f: String = ['c', 'h', 'p']
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| self.ignore[*i].contains(n))
                    .map(|(_, c)| *c)
                    .collect();
                format!("{n}@{f}")
            })
            .collect();
        cfg.set("IgnoreList", v.join(" "));
    }

    /// The user is on one of the ignore lists.
    pub fn ignored(&self, name: &str) -> bool {
        let k = name.replace(' ', "_").to_lowercase();
        self.ignore.iter().any(|l| l.contains(&k))
    }

    /// A pick in a user's profile dialog: "uprof-chat", "uprof-friend", "uprof-ignore".
    pub fn user_action(&mut self, what: &str, id: i32, cfg: &mut Cfg, now: f64) -> Vec<Out> {
        if let Some((name, friend)) = self.users.get(&id).map(|u| (u.name.clone(), u.friend)) {
            match what {
                "uprof-chat" => self.start_chat(&name, cfg, now),
                "uprof-friend" => self.toggle_friend(id, &name, !friend),
                "uprof-ignore" => {
                    if self.ignored(&name) {
                        self.unignore_user(&name, cfg)
                    } else {
                        self.ignore_user(&name, "cp", cfg)
                    }
                }
                "uprof-invite" => {
                    self.send(crate::multi::out::INVITE, id.to_le_bytes().to_vec());
                    let t = self.l("ChatEngine_UserInvited").replace("{0}", &name);
                    self.pending.push(Out::Massive(t, 5000.0));
                }
                _ => {}
            }
        }
        std::mem::take(&mut self.pending)
    }

    /// stable's `StartChat`: a private tab with the user, selected.
    pub fn start_chat(&mut self, name: &str, cfg: &Cfg, now: f64) {
        if let Some(i) = self.add_channel(name, true, false, cfg, now) {
            self.channels[i].virt = true;
            self.channels[i].joined = true;
            self.select(i, cfg, now);
            let t = self.l("ChatEngine_CloseTab");
            self.push_active(Msg::notice(t, WHEAT));
        }
    }

    /// /savelog: the channel's lines into Chat/<channel>-<date>.txt, and a notification opening it.
    fn export_log(&mut self, channel: &str) {
        let dir = self.inst.join("Chat");
        let _ = std::fs::create_dir_all(&dir);
        let safe: String = channel
            .chars()
            .map(|c| {
                if "<>:\"/\\|?*".contains(c) || c.is_control() {
                    '_'
                } else {
                    c
                }
            })
            .collect();
        let (days, h, m) = local_now();
        let (y, mo, d) = civil(days);
        let path = dir.join(format!(
            "{safe}-{y:04}{mo:02}{d:02}-{:02}{m:02}{:02}.txt",
            if h % 12 == 0 { 12 } else { h % 12 },
            0
        ));
        let mut out = String::new();
        let mut last = String::new();
        for msg in &self.channels[self.active].buffer {
            let Some(o) = &msg.original else { continue };
            let line = format!("{} {o}", msg.name);
            if line != last {
                out += &line;
                out += "\r\n";
                last = line
            }
        }
        if std::fs::write(&path, out).is_ok() {
            let t = self.l("ChatEngine_ExportChat").replace(
                "{0}",
                &format!(
                    "Chat\\{}",
                    path.file_name().unwrap_or_default().to_string_lossy()
                ),
            );
            self.pending.push(Out::Notify {
                text: t,
                colour: YELLOW_GREEN,
                ms: 3000.0,
                click: Some(format!("file:{}", path.display())),
            });
        }
    }

    /// Tab: completes the word before the caret to an online user's name (or their shared start, listing them).
    fn complete_nick(&mut self) {
        let text: Vec<char> = self.text.chars().collect();
        if text.is_empty() {
            return;
        }
        let (caret, _, _) = self.edit.selection(&self.text);
        let mut i = caret;
        while i < text.len() && text[i] != ' ' {
            i += 1
        }
        // stable's word bounds: from the space before (i − 1), to one before the space after it (an inner word loses its last letter)
        let from = i.saturating_sub(1).min(text.len() - 1);
        let s = text[..=from]
            .iter()
            .rposition(|&c| c == ' ')
            .map_or(0, |p| p + 1);
        let e = text[from..]
            .iter()
            .position(|&c| c == ' ')
            .map_or(text.len() as isize, |p| (p + from) as isize - 1)
            .max(s as isize) as usize;
        let word: String = text[s..e]
            .iter()
            .collect::<String>()
            .replace(' ', "_")
            .trim()
            .to_string();
        if word.is_empty() {
            return;
        }
        let mut names: Vec<String> = self
            .users
            .values()
            .filter(|u| {
                u.connected
                    && u.name
                        .replace(' ', "_")
                        .to_lowercase()
                        .starts_with(&word.to_lowercase())
            })
            .map(|u| u.name.replace(' ', "_"))
            .collect();
        names.sort();
        let put = |c: &mut Self, ins: &str| {
            let mut v: Vec<char> = text.clone();
            v.splice(s..e, ins.chars());
            c.text = v.into_iter().collect();
            let at = i + ins.chars().count() - word.chars().count();
            c.edit.set_caret(&c.text, at);
        };
        if names.len() == 1 {
            let ins = format!("{}{}", names[0], if s == 0 { ": " } else { " " });
            put(self, &ins);
        } else if names.len() > 1 {
            let first: Vec<char> = names[0].chars().collect();
            let mut common = String::new();
            for (k, &c) in first.iter().enumerate() {
                if names[1..].iter().all(|n| {
                    n.chars()
                        .nth(k)
                        .is_some_and(|x| x.to_lowercase().eq(c.to_lowercase()))
                }) {
                    common.push(c)
                } else {
                    break;
                }
            }
            put(self, &common.replace(' ', "_"));
            let mut list = String::new();
            for (k, n) in names.iter().enumerate() {
                if k == 20 {
                    list += "...";
                    break;
                }
                list += n;
                list.push(' ')
            }
            let t = self.l("ChatEngine_TabComplete") + &list;
            self.push_active(Msg::pair(t, "", YELLOW_GREEN));
        }
    }

    fn history_prev(&mut self) {
        if self.history.is_empty() {
            return;
        }
        if !self.text.is_empty() {
            if self.hist_at == 0 && self.text != self.history[0] {
                self.history.insert(0, self.text.clone());
                self.hist_at += 1
            } else {
                self.history[self.hist_at] = self.text.clone()
            }
        }
        // (an empty line steps back first, so the newest entry comes up)
        let from = if self.text.is_empty() {
            self.hist_at as isize - 1
        } else {
            self.hist_at as isize
        };
        self.hist_at = ((from + 1).max(0) as usize).min(self.history.len() - 1);
        if self.history[self.hist_at] != self.text {
            self.text = self.history[self.hist_at].clone()
        }
    }

    fn history_next(&mut self) {
        if !self.text.is_empty() {
            if self.hist_at == 0 && (self.history.is_empty() || self.text != self.history[0]) {
                self.history.insert(0, self.text.clone())
            } else if self.hist_at < self.history.len() {
                self.history[self.hist_at] = self.text.clone()
            }
        }
        if self.hist_at == 0 {
            self.text.clear();
            return;
        }
        self.hist_at -= 1;
        if self.history[self.hist_at] != self.text {
            self.text = self.history[self.hist_at].clone()
        }
    }
}

// ---- visibility --------------------------------------------------------------------------------------------------------------------

impl Chat {
    fn allowed(&self, v: u8, i: &In) -> bool {
        // hiding is only refused in the multiplayer lobby and match setup (with no dialog or the options over them)
        if v == 0 {
            return !(i.screen == Screen::Multi && !i.dialog && !i.options_open);
        }
        if self.vis == 0 {
            return i.logged_in && i.connected && !i.dialog;
        }
        true
    }

    /// stable's `Visibility` setter: a refused hide from the users panel falls back to the chat alone; showing without a sign-in opens it.
    fn set_vis(&mut self, mut v: u8, i: &In, now: f64, f: &mut Frame) {
        if v == self.vis {
            return;
        }
        if !self.allowed(v, i) {
            if self.vis == 0 && !i.logged_in && !matches!(i.screen, Screen::Play { .. }) {
                f.out.push(Out::ShowLogin)
            }
            if v != 0 || self.vis != 2 {
                return;
            }
            v = 1;
        }
        self.last_vis = self.vis;
        self.vis = v;
        if self.last_vis == 0 {
            self.mark_read(now)
        }
        // the bottom part with the chat
        if self.last_vis == 0 || self.vis == 0 {
            let show = self.vis != 0;
            if show {
                f.out.push(Out::CloseOptions);
                let a = self.active;
                if a < self.channels.len() {
                    self.enforce_limit(a)
                }
                self.reset_messages();
                self.ticker = None
            }
            self.bottom.set(show, 300.0, now);
            for b in &mut self.btn_fade {
                b.set(show, 300.0, now)
            }
            self.bottom_y.set(
                (0.0, if show { 0.0 } else { 80.0 }),
                400.0,
                if show { 16 } else { 15 },
                now,
            );
            self.toggled = now;
            f.sounds.push("select-expand");
        }
        // stable's `updateOnlineButtons`: the online users button's effect and colour follow the users panel (white open, grey
        // with a pink hover closed); a colour change while hovered stays until the next hover
        let open = self.vis == 2;
        self.btn_eff[1] = state_effect(open);
        self.btn_tint[1].set(state_colour(open), 100.0, now);
        if self.last_vis == 2 || self.vis == 2 {
            self.users_fade.set(self.vis == 2, 300.0, now);
            if self.vis == 2 {
                self.resort_every = 0.0;
                self.users_scrolled = -1.0
            }
        }
    }

    fn hide(&mut self, i: &In, now: f64, f: &mut Frame) {
        if self.visible() {
            self.set_vis(0, i, now, f)
        }
    }
    fn show(&mut self, i: &In, now: f64, f: &mut Frame) {
        if !self.visible() {
            self.set_vis(1, i, now, f)
        }
    }
    /// F8: hide, or back to the last state shown.
    fn toggle(&mut self, i: &In, now: f64, f: &mut Frame) {
        if self.visible() {
            return self.hide(i, now, f);
        }
        if !i.logged_in {
            if !matches!(i.screen, Screen::Play { .. }) {
                f.out.push(Out::ShowLogin)
            }
            return;
        }
        let v = if self.last_vis != 0 { self.last_vis } else { 1 };
        self.set_vis(v, i, now, f);
    }
    fn toggle_extended(&mut self, i: &In, now: f64, f: &mut Frame) {
        let v = if self.vis == 2 { 1 } else { 2 };
        self.set_vis(v, i, now, f)
    }

    /// A notification's click (`Out::Notify::click`).
    pub fn clicked(&mut self, what: &str, cfg: &mut Cfg, i: &In, now: f64) -> Frame {
        let mut f = Frame::default();
        if let Some(id) = what
            .strip_prefix("chat:")
            .and_then(|s| s.parse::<i32>().ok())
        {
            if let Some(n) = self.users.get(&id).map(|u| u.name.clone()) {
                self.start_chat(&n, cfg, now);
                self.show(i, now, &mut f)
            }
        } else if let Some(c) = what.strip_prefix("chan:") {
            if let Some(k) = self.find(c) {
                self.select(k, cfg, now);
                self.show(i, now, &mut f)
            }
        } else if what == "friends" {
            self.set_vis(2, i, now, &mut f);
            self.filter.select(1);
            cfg.set("UserFilter", "Friends".into());
            self.resort_at = 0.0;
        } else if let Some(n) = what.strip_prefix("pm:") {
            self.start_chat(n, cfg, now);
            self.show(i, now, &mut f);
        }
        f.out.append(&mut self.pending);
        f
    }
}

// ---- per frame ---------------------------------------------------------------------------------------------------------------------

/// The cfg's ChatChannels: the open tabs' channels, then the saved ones not among them (stable's config save).
pub fn channels_cfg(chat: &Chat, saved: &str) -> String {
    let mut v: String = chat
        .tabs
        .iter()
        .filter(|t| chat.find(&t.name).is_some())
        .map(|t| t.name.clone() + " ")
        .collect();
    for s in saved.split(' ') {
        if !v.contains(s) {
            v += s;
            v.push(' ')
        }
    }
    v.trim().to_string()
}

impl Chat {
    pub fn update(&mut self, now: f64, i: &In, cfg: &mut Cfg) -> Frame {
        let mut f = Frame::default();
        for w in std::mem::take(&mut self.wants) {
            match w {
                // `SwapChannel(AddChannel(name, false, true))`
                Want::Open(n) => {
                    if let Some(k) = self.add_channel(&n, false, true, cfg, now) {
                        self.swap_channel(k, cfg, now)
                    }
                }
                Want::Remove(n) => {
                    if let Some(k) = self.find(&n) {
                        self.remove_channel(k, false, false, cfg, now)
                    }
                }
                Want::Show => self.show(i, now, &mut f),
                Want::Hide => self.hide(i, now, &mut f),
            }
        }
        let dt = if self.last.is_nan() {
            0.0
        } else {
            (now - self.last).clamp(0.0, 1000.0) as f32
        };
        self.last = now;
        // (a frame without the users area drawn leaves nobody seen)
        self.seen = std::mem::take(&mut self.seen_next);
        (self.me, self.me_id) = (i.me.to_string(), i.me_id);
        // stable's `UpdateButtonStates` (the Ticker / AutoChatHide settings changed): both buttons' effects and colours follow them
        let states = (cfg.bool("Ticker", false), cfg.bool("AutoChatHide", true));
        if states != self.btn_cfg {
            self.btn_cfg = states;
            for (k, on) in [(2, states.1), (3, states.0)] {
                self.btn_eff[k] = state_effect(on);
                self.btn_tint[k].set(state_colour(on), 100.0, now)
            }
        }
        let (w, h) = i.size;
        let r = h as f32 / 480.0;
        let vw = w as f32 / r;
        self.h = h as f32;
        let m = (i.mouse.0 / r, i.mouse.1 / r);
        let press = i.buttons & !self.prev_buttons & 1 != 0;
        let release = self.prev_buttons & !i.buttons & 1 != 0;
        let right_press = i.buttons & !self.prev_buttons & 2 != 0;
        self.prev_buttons = i.buttons;
        let k = i.keys;
        if (
            cfg.str("HighlightWords").unwrap_or(""),
            cfg.str("IgnoreList").unwrap_or(""),
        ) != (self.lists_seen.0.as_str(), self.lists_seen.1.as_str())
        {
            let local = std::mem::take(&mut self.local);
            self.load_settings(cfg);
            self.local = local;
        }

        // the channel list takes everything while it is up
        if self.list.is_some() {
            self.update_list(now, i, m, press, right_press, cfg, &mut f);
            if self.modal() {
                f.keys_taken = true;
                f.mouse_taken = true;
                f.wheel_taken = true
            }
        }
        let modal = self.modal();
        // F8 / F9 (before anything else sees the key)
        if !modal {
            if k.toggle {
                self.toggle(i, now, &mut f);
                f.keys_taken = true
            } else if k.extended {
                self.toggle_extended(i, now, &mut f);
                f.keys_taken = true
            }
        }
        if std::mem::take(&mut self.shrink) && self.vis == 2 {
            self.set_vis(1, i, now, &mut f)
        }
        if !self.allowed(self.vis, i) && self.visible() {
            self.hide(i, now, &mut f)
        }
        if !i.connected && self.visible() {
            self.hide(i, now, &mut f)
        }
        self.run_queue(
            cfg,
            now,
            matches!(i.screen, Screen::Play { playing: true, .. }),
            i.active,
        );
        if let Some((c, due)) = self.mark.clone() {
            if now >= due {
                self.mark = None;
                if i.connected {
                    f.out.push(Out::MarkRead(c))
                }
            }
        }
        self.friend_alerts(now, cfg, &mut f);
        self.ticker_update(now, cfg);
        self.buttons_update(now, i, vw, cfg, &mut f);

        // typing and the chat's keys
        if self.visible() && !modal {
            f.keys_taken = true;
            if !(k.toggle || k.extended) {
                self.keys(now, i, cfg, &mut f)
            }
        }
        // the message area's thumb hover (last frame's, this frame's): stable's clicks and drags see last frame's, as it hover-tests
        // after them, against where the thumb was last drawn; at depth 1.1 it beats the lines (0.97)
        let on_thumb = !modal
            && !i.mouse_taken
            && self.messages_hit(m, vw, now).0
            && crate::options::thumb_hit(self.thumb_drawn, m);
        self.thumb_hov = (self.thumb_hov.1, on_thumb);
        // (the user panel's is set by its mouse handling, when that runs)
        self.users_thumb_hov = (self.users_thumb_hov.1, false);
        // the mouse
        if !modal && !i.mouse_taken {
            self.mouse(now, i, m, vw, press, release, cfg, &mut f)
        }
        // scroll areas
        self.layout(vw);
        let disp = 131.0;
        self.scroll.max = (self.content - disp - self.clamp).max(0.0);
        if self.scroll.pos == f32::MAX {
            self.scroll.pos = self.scroll.max
        }
        let (inside, th) = self.messages_hit(m, vw, now);
        self.chat_drag.update(
            &mut self.scroll,
            m,
            i.buttons & 1 != 0,
            inside,
            self.thumb_hov.0,
            dt,
            (self.content - disp) / (disp - th - 4.0).max(1.0),
        );
        if !self.chat_drag.dragging() {
            self.scroll.step(dt)
        }
        if self.vis == 2 && now - self.toggled > 400.0 {
            self.users_update(now, i, vw, cfg, &mut f)
        } else if self.vis != 2 && self.full_update > 0.0 && now - self.full_update > 40000.0 {
            self.full_update = 0.0;
            self.set_update_mode(0, i.connected);
            self.filtered.clear();
        }
        let (ax, ay, aw, ah) = self.users_rect(vw);
        let contained = m.0 >= ax && m.0 < ax + aw && m.1 >= ay && m.1 < ay + ah;
        let thumb_k = self
            .users_thumb(vw)
            .map_or(1.0, |(content, [_, _, _, th])| {
                (content - ah) / (ah - th - 4.0)
            });
        if self.users_drag.armed() && i.buttons & 1 == 0 {
            self.users_scrolled = now
        }
        self.users_drag.update(
            &mut self.users_scroll,
            m,
            i.buttons & 1 != 0,
            contained,
            self.users_thumb_hov.0,
            dt,
            thumb_k,
        );
        if !self.users_drag.dragging() {
            let before = self.users_scroll.pos;
            self.users_scroll.step(dt);
            if self.users_scroll.pos != before {
                self.users_scrolled = now
            }
        }
        // the thumb shows (fade 50) while the area is (alpha ≥ 0.01 as last drawn) and the mouse is over it or it scrolls
        let show = self.users_a >= 0.01
            && self.users_thumb(vw).is_some()
            && (contained || self.users_scroll.vel.abs() > 0.01 || self.users_drag.dragging());
        self.users_thumb_vis.set(show, 50.0, now);
        self.send_line(vw);
        // the tab rows spread while a tab is hovered or dragged
        let sep = if self.drag_tab.is_some() || self.tabs.iter().any(|t| t.hov.0) || self.add_hov.0
        {
            13.0
        } else {
            6.0
        };
        if sep != self.sep {
            self.sep = sep
        }
        for k in 0..self.tabs.len() {
            let p = self.tab_place(k, vw);
            self.tabs[k].pos.set(p, 300.0, 27, now)
        }
        if self.last_channel.is_some() {
            if let Some(c) = self.last_channel.take() {
                cfg.set("ChatLastChannel", c)
            }
        }
        let joined = channels_cfg(self, cfg.str("ChatChannels").unwrap_or(""));
        if cfg.str("ChatChannels").unwrap_or("") != joined {
            cfg.set("ChatChannels", joined)
        }
        f.out.append(&mut self.pending);
        if self.texts_len() > 3000 {
            self.texts = Texts::new(self.res)
        }
        f
    }

    fn texts_len(&self) -> usize {
        self.texts.len()
    }

    /// stable's chat keys (`GameBase_OnKeyRepeat` while the chat shows) and typing.
    fn keys(&mut self, now: f64, i: &In, cfg: &mut Cfg, f: &mut Frame) {
        let k = i.keys;
        if k.alt && !k.shift && !k.ctrl {
            if let Some(d) = k.digits.iter().position(|&x| x) {
                // Alt+1..9 pick that tab, Alt+0 the tenth
                let idx = if d == 0 { 9 } else { d - 1 };
                if let Some(n) = self.tabs.get(idx).map(|t| t.name.clone()) {
                    if let Some(c) = self.find(&n) {
                        self.select(c, cfg, now)
                    }
                }
                return;
            }
        }
        if k.ctrl {
            if k.tab {
                self.cycle(if k.shift { -1 } else { 1 }, cfg, now)
            }
            if k.w {
                let a = self.active;
                if self.channels.get(a).is_some_and(|c| c.closeable) {
                    let n = self.active_name();
                    self.close_tab(&n, cfg, now)
                }
            }
            if k.n {
                self.cycle(1, cfg, now)
            }
            if k.p {
                self.cycle(-1, cfg, now)
            }
        }
        if k.alt {
            if k.right {
                self.cycle(1, cfg, now)
            }
            if k.left {
                self.cycle(-1, cfg, now)
            }
            return;
        }
        if k.tab && !k.ctrl {
            self.complete_nick();
            return;
        }
        if k.enter {
            if self.text.is_empty() || now < self.silenced {
                return;
            }
            if !self.tabs.is_empty() {
                let (t, a) = (self.text.clone(), self.active_name());
                self.send_message(&t, &a, true, cfg, now, i.connected);
            }
            self.text.clear();
            self.edit = TextEdit::default();
            f.sounds.push("key-confirm");
            return;
        }
        if k.escape {
            if self.search_focus {
                self.search_focus = false
            } else {
                self.hide(i, now, f)
            }
            return;
        }
        if k.page_up || k.page_repeat.0 > 0 {
            self.scroll_by(-12.0 * LINES)
        }
        if k.page_down || k.page_repeat.1 > 0 {
            self.scroll_by(12.0 * LINES)
        }
        if k.down {
            return self.history_next();
        }
        if k.up {
            return self.history_prev();
        }
        if now < self.silenced {
            return;
        }
        // typing (the users search box when it has the focus)
        let edits: Vec<Edit> = i
            .edits
            .iter()
            .filter(|e| !matches!(e.key, TK::Enter | TK::Escape | TK::Up | TK::Down | TK::Tab))
            .cloned()
            .collect();
        if self.search_focus && self.vis == 2 {
            let before = self.search.clone();
            f.sounds
                .extend(self.search_edit.apply(&mut self.search, &edits, true, 14));
            if self.search != before {
                self.resort_every = 0.0
            }
        } else {
            f.sounds
                .extend(self.edit.apply(&mut self.text, &edits, true, 0));
        }
    }

    fn scroll_by(&mut self, d: f32) {
        let t = self.scroll.target();
        self.scroll.go(t + d, 0.0)
    }

    fn close_tab(&mut self, name: &str, cfg: &mut Cfg, now: f64) {
        if let Some(i) = self.find(name) {
            if !self.channels[i].closeable {
                return;
            }
            self.remove_channel(i, true, false, cfg, now);
            if self.tabs.is_empty() {
                let a = self.active;
                if a < self.channels.len() {
                    self.channels[a].buffer.clear()
                }
                self.reset_messages()
            }
        }
    }
}

// ---- the mouse ---------------------------------------------------------------------------------------------------------------------

/// Bottom-right buttons: (from the right, texture choice) for show / online / hide mode / ticker.
const BTN_X: [f32; 4] = [30.0, 90.0, 150.0, 210.0];

impl Chat {
    fn dy(&self, now: f64) -> f32 {
        self.bottom_y.get(now).1
    }
    fn area_y(&self, now: f64) -> f32 {
        320.0 + self.dy(now) + 14.0
    }

    fn btn_sp(&self, k: usize, cfg_ticker: bool, cfg_hide: bool) -> Option<&Sp> {
        match k {
            0 => {
                if self.visible() {
                    self.tex.hide.as_ref()
                } else {
                    self.tex.show.as_ref()
                }
            }
            1 => self.tex.online.as_ref(),
            2 => self.tex.hidemode[cfg_hide as usize].as_ref(),
            _ => self.tex.ticker[cfg_ticker as usize].as_ref(),
        }
    }

    /// Button `k`'s centre (virtual) and half size.
    fn btn_rect(&self, k: usize, vw: f32, now: f64, cfg: &Cfg) -> Option<((f32, f32), (f32, f32))> {
        let sp = self.btn_sp(k, cfg.bool("Ticker", false), cfg.bool("AutoChatHide", true))?;
        let y = 474.0 + if k >= 2 { self.dy(now) } else { 0.0 };
        let s = 0.625 / sp.scale as f32;
        Some((
            (vw - BTN_X[k], y),
            (sp.img.w as f32 * s / 2.0, sp.img.h as f32 * s / 2.0),
        ))
    }

    /// A button's hover starts / ends: its colour fades from where it is to the effect's hover / back colour over 100 ms.
    fn btn_hover(&mut self, k: usize, hov: bool, now: f64) {
        self.btn_hov[k] = (hov, now);
        let (back, to) = self.btn_eff[k];
        self.btn_tint[k].set(if hov { to } else { back }, 100.0, now);
    }

    fn btn_alpha(&self, k: usize, now: f64) -> f32 {
        match k {
            0 => self.buttons.get(now),
            1 => self.online_fade.get(now),
            _ => self.btn_fade[k - 2].get(now),
        }
    }

    /// How far the FPS counter moves out of the way (virtual units, left and up; stable's `FpsDisplay.AdjustHorizontalOffset` /
    /// `AdjustVerticalOffset` calls): 10 left while the message area's scrollbar shows, 12 up while the bottom buttons show.
    pub fn fps_offsets(&self) -> (f32, f32) {
        let dragger = self.visible() && self.content > 131.0 && self.thumb_vis.on;
        (
            if dragger { 10.0 } else { 0.0 },
            if self.btn_vis { 12.0 } else { 0.0 },
        )
    }

    /// stable's `UpdateBottomButtonVisibility`.
    fn buttons_update(&mut self, now: f64, i: &In, vw: f32, cfg: &Cfg, f: &mut Frame) {
        let hidden = if !i.connected {
            true
        } else {
            match i.screen {
                Screen::Play {
                    playing,
                    paused,
                    skippable,
                    watching,
                    cinema,
                } if !watching || cinema => {
                    if cfg.bool("AutoChatHide", true) {
                        if playing && self.visible() {
                            if !self.force_hide {
                                self.force_hide = true;
                                self.hide(i, now, f)
                            }
                        } else if !playing && !self.visible() && self.force_hide {
                            self.force_hide = false;
                            let v = if self.last_vis != 0 { self.last_vis } else { 1 };
                            self.set_vis(v, i, now, f)
                        }
                    }
                    !self.visible() && !paused && (playing || skippable || cinema)
                }
                s => {
                    i.dialog
                        || (!self.visible()
                            && !matches!(s, Screen::Menu { idle: false })
                            && !matches!(
                                s,
                                Screen::Rank
                                    | Screen::Play { .. }
                                    | Screen::Direct
                                    | Screen::Import
                            ))
                }
            }
        };
        // a long text hides the buttons it would run under
        let long = |x: f32| self.send_len > crate::width_scaled(vw) - (x + 30.0);
        for (j, x) in [(0usize, BTN_X[3]), (1, BTN_X[2])] {
            let b = 1 - j;
            if long(x) {
                self.btn_fade[b].set(false, 100.0, now)
            } else if self.send_changed && self.visible() {
                self.btn_fade[b].set(true, 100.0, now)
            }
        }
        let online_long = long(BTN_X[1]);
        if online_long {
            self.online_fade.set(false, 100.0, now)
        } else if self.send_changed {
            self.online_fade.set(true, 100.0, now)
        }
        if (hidden || !online_long) && hidden == !self.btn_vis {
            return;
        }
        self.btn_vis = !hidden;
        if hidden {
            self.buttons.set(false, 50.0, now);
            self.online_fade.set(false, 50.0, now)
        } else {
            self.buttons.set(true, 50.0, now);
            if !self.visible() || !online_long {
                self.online_fade.set(true, 50.0, now)
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn mouse(
        &mut self,
        now: f64,
        i: &In,
        m: (f32, f32),
        vw: f32,
        press: bool,
        release: bool,
        cfg: &mut Cfg,
        f: &mut Frame,
    ) {
        // a link, name or panel clicks on the release, if that is within 10 units of the press (dragged or not)
        if i.buttons & 1 == 0 {
            if let Some((_, on)) = self
                .press
                .take()
                .filter(|(p, _)| release && (p.0 - m.0).hypot(p.1 - m.1) < 10.0)
            {
                match on {
                    Pressed::Link(url) => self.handle_link(&url, cfg, now, f),
                    Pressed::Name(id) => self.open_profile(id, true, f),
                    Pressed::Panel(id) => {
                        f.sounds.push("click-short-confirm");
                        self.open_profile(id, false, f)
                    }
                }
            }
        }
        // buttons (over everything of the chat)
        let mut on_button = false;
        for k in 0..4 {
            let a = self.btn_alpha(k, now);
            let hov = a > 0.05
                && self
                    .btn_rect(k, vw, now, cfg)
                    .is_some_and(|((x, y), (hw, hh))| {
                        (m.0 - x).abs() <= hw && (m.1 - y).abs() <= hh
                    });
            if hov != self.btn_hov[k].0 {
                self.btn_hover(k, hov, now);
                if hov {
                    f.sounds.push("click-short")
                }
            }
            if hov {
                on_button = true;
                f.tooltip = Some(self.l([
                    "ChatEngine_ToggleChat_Tooltip",
                    "ChatEngine_ToggleOnlineUsers_Tooltip",
                    "ChatEngine_AutoHide_Tooltip",
                    "ChatEngine_Ticker_Tooltip",
                ][k]));
                if press {
                    f.sounds.push("click-short-confirm");
                    match k {
                        0 => self.toggle_plain(i, now, f),
                        1 => self.toggle_extended(i, now, f),
                        2 => {
                            let v = !cfg.bool("AutoChatHide", true);
                            cfg.set("AutoChatHide", if v { "1" } else { "0" }.into())
                        }
                        _ => {
                            let v = !cfg.bool("Ticker", false);
                            cfg.set("Ticker", if v { "1" } else { "0" }.into())
                        }
                    }
                }
            }
        }
        // stable's CursorWithinChatBounds: the chat's background, not its toggle buttons outside it
        f.in_bounds = self.visible() && m.1 >= 320.0 + self.dy(now);
        if on_button {
            if press {
                crate::click::landed()
            }
            f.mouse_taken = true;
            return;
        }
        if !self.visible() {
            return;
        }
        let dy = self.dy(now);
        let in_chat = m.1 >= 320.0 + dy;
        let in_users = self.vis == 2 && m.1 < 320.0;
        if in_chat || in_users {
            f.mouse_taken = true
        }
        // (the chat's background takes clicks: a press on it is a handled click)
        if press {
            crate::click::landed();
            if !(in_users && self.search_hit(m)) {
                self.search_focus = false
            }
        }
        // tabs: the add tab, then the channel tabs (selected one on top, then the first)
        self.tabs_mouse(now, m, press, release, vw, cfg, f);
        // messages
        let ay = self.area_y(now);
        let inside = m.0 >= 2.0 && m.0 < vw && m.1 >= ay && m.1 < ay + 132.0;
        self.thumb_vis.set(
            inside || self.scroll.vel.abs() > 0.01 || self.chat_drag.dragging(),
            50.0,
            now,
        );
        if inside && i.wheel != 0.0 && !crate::click::held() {
            f.wheel_taken = true;
            let d = -i.wheel.signum();
            if self.scroll.vel * d < 0.0 {
                self.scroll.vel = 0.0
            }
            for _ in 0..(i.wheel.abs().round().max(1.0) as i32) {
                self.scroll_by(d * 100.0 * 0.36)
            }
        }
        let hov = if inside && !self.thumb_hov.1 {
            self.line_at(m, ay)
        } else {
            None
        };
        if hov != self.hov_line {
            if let Some((_, l)) = hov {
                if l != usize::MAX {
                    self.link_hov = (true, now)
                }
            }
            self.hov_line = hov
        }
        if let Some((mi, l)) = hov {
            let msg = &self.channels[self.active].buffer[mi];
            if l != usize::MAX {
                f.tooltip = Some(format!("link: {}", msg.links[l].url))
            }
            if press {
                self.press = if l == usize::MAX {
                    msg.user.map(Pressed::Name)
                } else {
                    Some(Pressed::Link(msg.links[l].url.clone()))
                }
                .map(|on| (m, on))
            }
        }
        // a press anywhere inside may become a drag, on a link or a name too
        if press {
            self.chat_drag.arm(m, inside)
        }
        if self.vis == 2 && in_users {
            self.users_mouse(now, i, m, vw, press, cfg, f)
        }
    }

    /// The message area at `m`: inside it, and its scrollbar thumb's height.
    fn messages_hit(&self, m: (f32, f32), vw: f32, now: f64) -> (bool, f32) {
        let (ay, disp) = (self.area_y(now), 131.0);
        (
            m.0 >= 2.0 && m.0 < vw && m.1 >= ay && m.1 < ay + 132.0,
            (disp / self.content.max(1.0) * disp - 4.0).max(14.0),
        )
    }

    /// The show / hide button: shows (or hides) the chat alone.
    fn toggle_plain(&mut self, i: &In, now: f64, f: &mut Frame) {
        if self.visible() {
            self.hide(i, now, f)
        } else {
            self.show(i, now, f)
        }
    }

    fn tabs_mouse(
        &mut self,
        now: f64,
        m: (f32, f32),
        press: bool,
        release: bool,
        vw: f32,
        cfg: &mut Cfg,
        f: &mut Frame,
    ) {
        let Some(t) = self.tex.tab.clone() else {
            return;
        };
        let s = 0.625 / t.scale as f32;
        let (tw, th) = (t.img.w as f32 * s, t.img.h as f32 * s);
        let hit = |p: (f32, f32)| {
            m.0 >= p.0 - 70.0 * 0.625
                && m.0 < p.0 - 70.0 * 0.625 + tw
                && m.1 >= p.1 - 12.0 * 0.625
                && m.1 < p.1 - 12.0 * 0.625 + th
        };
        let active = self.active_name();
        // the frontmost tab under the mouse: the selected one, then by index
        let mut order: Vec<usize> = (0..self.tabs.len()).collect();
        order.sort_by_key(|&k| (self.tabs[k].name != active, k));
        let add_pos = self.tab_place(self.tabs.len(), vw);
        let under = order.into_iter().find(|&k| hit(self.tabs[k].pos.get(now)));
        let add = under.is_none() && hit(add_pos);
        if add != self.add_hov.0 {
            self.add_hov = (add, now)
        }
        let mut close_hit = None;
        for k in 0..self.tabs.len() {
            let on = under == Some(k);
            if on != self.tabs[k].hov.0 {
                self.tabs[k].hov = (on, now);
                if on {
                    f.sounds.push("click-short")
                }
            }
            let p = self.tabs[k].pos.get(now);
            let closeable = self
                .find(&self.tabs[k].name.clone())
                .is_some_and(|c| self.channels[c].closeable);
            let ch = closeable
                && self.tex.tab_close.as_ref().is_some_and(|c| {
                    let cs = 0.625 / c.scale as f32;
                    let (x, y) = (p.0 + 49.0 * 0.625, p.1 - 8.0 * 0.625);
                    m.0 >= x
                        && m.0 < x + c.img.w as f32 * cs
                        && m.1 >= y
                        && m.1 < y + c.img.h as f32 * cs
                });
            self.tabs[k].close_hov = ch;
            if ch {
                close_hit = Some(k)
            }
        }
        if press {
            if let Some(k) = close_hit {
                f.sounds.push("click-close");
                let n = self.tabs[k].name.clone();
                self.close_tab(&n, cfg, now);
                return;
            }
            if let Some(k) = under {
                f.sounds.push("click-short-confirm");
                let n = self.tabs[k].name.clone();
                if let Some(c) = self.find(&n) {
                    self.select(c, cfg, now)
                }
                self.drag_tab = Some((k, m.0, now, None, 0));
            } else if add {
                f.sounds.push("click-short-confirm");
                self.open_list(now)
            }
        }
        // dragging a tab over another moves it there (stable's rearrangeable tabs)
        if let Some((k, last_x, last_t, last_tab, dir)) = self.drag_tab {
            if !release && self.prev_buttons & 1 != 0 {
                if let Some(o) = under.filter(|&o| o != k) {
                    let new_dir = if m.0 > last_x { 1 } else { -1 };
                    let moved = (m.0 - last_x).abs() > 20.0 || now - last_t > 500.0;
                    let same = last_tab == Some(o) && dir == new_dir && now - last_t < 500.0;
                    if moved && now - last_t > 100.0 && !same {
                        let t = self.tabs.remove(k);
                        self.tabs.insert(o, t);
                        self.drag_tab = Some((o, m.0, now, Some(o), new_dir));
                    }
                }
            } else {
                self.drag_tab = None
            }
        }
    }

    /// The message and link (usize::MAX: the name) under virtual `m` in the message area at `ay`.
    fn line_at(&self, m: (f32, f32), ay: f32) -> Option<(usize, usize)> {
        let top = self.clamp + self.scroll.pos;
        let mut y = 0.0;
        for (k, l) in self.lay.iter().enumerate() {
            let Some(l) = l else { continue };
            let sy = ay + y - top;
            if m.1 >= sy && m.1 < sy + l.height {
                for &(lx, ly, lw, li) in &l.links {
                    if m.0 >= 2.0 + lx
                        && m.0 < 2.0 + lx + lw
                        && m.1 >= sy + ly
                        && m.1 < sy + ly + 12.0
                    {
                        return Some((k, li));
                    }
                }
                let msg = &self.channels[self.active].buffer[k];
                let nw = if msg.content.is_empty() {
                    0.0
                } else {
                    l.text_x
                };
                if msg.user.is_some() && m.0 >= 2.0 && m.0 < 2.0 + nw.max(30.0) && m.1 < sy + 12.0 {
                    return Some((k, usize::MAX));
                }
                return None;
            }
            y += l.height;
        }
        None
    }

    /// stable's `HandleLink`, for what the port has: channels join, web links go to the host (`Out::Url`), which
    /// shows a beatmap's in osu!direct.
    fn handle_link(&mut self, url: &str, cfg: &mut Cfg, now: f64, f: &mut Frame) {
        if let Some(rest) = url.strip_prefix("osu://") {
            let parts: Vec<&str> = rest.split('/').collect();
            match parts[0] {
                "chan" => {
                    if let Some(c) = parts.get(1) {
                        if let Some(i) = self.add_channel(c, false, true, cfg, now) {
                            self.swap_channel(i, cfg, now)
                        }
                    }
                }
                "edit" => f
                    .out
                    .push(Out::Massive(self.l("ChatEngine_MustBeEditMode"), 2000.0)),
                "mp" => {
                    if let Some(id) = parts.get(1) {
                        f.out.push(Out::JoinGame(
                            id.to_string(),
                            parts.get(2).map_or(String::new(), |p| p.to_string()),
                        ))
                    }
                }
                // shortcut: osu://spectate does nothing, until spectating is ported
                "b" | "s" | "dl" => {
                    if let Some(id) = parts.get(1) {
                        f.out.push(Out::Url(format!(
                            "{}/{}/{id}",
                            bancho::web("osu"),
                            if parts[0] == "b" { "b" } else { "s" }
                        )))
                    }
                }
                _ => {}
            }
            return;
        }
        // an invite's link ("osump://<id>/<password>")
        if let Some((id, pw)) = url.strip_prefix("osump://").and_then(|r| r.split_once('/')) {
            if id.bytes().all(|b| b.is_ascii_digit()) {
                return f.out.push(Out::JoinGame(id.to_string(), pw.to_string()));
            }
        }
        let link = if url.starts_with("http://") || url.starts_with("https://") {
            url.to_string()
        } else {
            format!("http://{url}")
        };
        f.out.push(Out::Url(link));
    }
}

// ---- ticker, alerts, layout, send line ---------------------------------------------------------------------------------------------

impl Chat {
    /// stable's friend alerts: a second after the last change, "{names} online" (YellowGreen, 8 s; a click opens the chat with them, or
    /// the friends list) and "{names} offline" (OrangeRed).
    fn friend_alerts(&mut self, now: f64, cfg: &Cfg, f: &mut Frame) {
        if !cfg.bool("NotifyFriends", true) {
            return;
        }
        if self.alerts.2 > 0.0 && now - self.alerts.2 > 1000.0 && !self.alerts.0.is_empty() {
            self.alerts.2 = 0.0;
            let names = std::mem::take(&mut self.alerts.0);
            // the one friend is looked up now: a name not in the user list opens the friends list instead
            let one = if names.len() == 1 {
                self.user_by_name(&names[0]).map(|u| u.name.clone())
            } else {
                None
            };
            let click = one.map_or_else(|| "friends".into(), |n| format!("pm:{n}"));
            f.out.push(Out::Notify {
                text: self
                    .l("ChatEngine_FriendsOnline")
                    .replace("{0}", &names.join(", ")),
                colour: YELLOW_GREEN,
                ms: 8000.0,
                click: Some(click),
            });
        }
        if self.alerts.3 > 0.0 && now - self.alerts.3 > 1000.0 && !self.alerts.1.is_empty() {
            self.alerts.3 = 0.0;
            let names = std::mem::take(&mut self.alerts.1);
            f.out.push(Out::Notify {
                text: self
                    .l("ChatEngine_FriendsOffline")
                    .replace("{0}", &names.join(", ")),
                colour: ORANGE_RED,
                ms: 8000.0,
                click: None,
            });
        }
    }

    /// The ticker: the active channel's newest message, shown for 8 s while the chat is hidden (Ticker on).
    fn ticker_update(&mut self, now: f64, cfg: &Cfg) {
        if !cfg.bool("Ticker", false) {
            return;
        }
        let Some(c) = self.channels.get(self.active) else {
            return;
        };
        let n = c.buffer.len();
        if n == 0 || n == self.ticker_last {
            return;
        }
        self.ticker_last = n;
        let m = &c.buffer[n - 1];
        if !m.content.is_empty() && !self.visible() {
            self.ticker = Some((format!("{} {}", m.name, m.content), m.colour, now))
        }
    }

    /// The active channel's messages laid out at the window's width (cached; the newest kept at the bottom when new ones arrive).
    fn layout(&mut self, vw: f32) {
        let Some(c) = self.channels.get(self.active) else {
            return;
        };
        let n = c.buffer.len();
        if self.lay.len() > n || (self.lay_w - vw).abs() > 0.5 {
            self.lay.clear();
            self.lay_w = vw;
            if self.scroll.pos != f32::MAX {
                self.scroll.pos = f32::MAX
            }
        }
        let before = self.content;
        let old_target = self.clamp + self.scroll.target();
        let old_max = before - 131.0;
        let mut added_last = 0.0;
        while self.lay.len() < n {
            let k = self.lay.len();
            let l = self.lay_one(&self.channels[self.active].buffer[k], vw);
            added_last = l.height;
            self.lay.push(Some(l));
        }
        self.content = self.lay.iter().flatten().map(|l| l.height).sum();
        // stable's `UpdateClampingStart`: the top of the scroll range (the empty space above too few lines) follows the newest line
        // only while scrolling up or once the view got there, so a new line's scroll down to it runs inside the range (moving the
        // range at once put the view outside it, and its pull back added to the scroll: an overshoot)
        let clamp = (self.content - 131.0).min(0.0);
        if self.scroll.pos == f32::MAX {
            self.clamp = clamp
        } else if clamp != self.clamp
            && (self.scroll.vel < 0.0 || self.clamp + self.scroll.pos >= clamp)
        {
            self.scroll.pos -= clamp - self.clamp;
            self.clamp = clamp
        }
        // new lines while at (or near) the bottom: follow them
        if self.content > before && before > 0.0 && self.scroll.pos != f32::MAX {
            let new_max = (self.content - 131.0).max(clamp);
            if old_max - old_target < added_last && self.clamp + self.scroll.pos < new_max {
                self.scroll.max = (self.content - 131.0 - self.clamp).max(0.0);
                self.scroll.go(new_max - self.clamp, 0.0);
            }
        }
    }

    fn lay_one(&self, m: &Msg, vw: f32) -> Layout {
        let h = self.h.max(1.0);
        let width = vw - 10.0;
        let name = self.texts.lines(&m.name, 12.0, 0, h, width);
        let name_w = if m.name.is_empty() {
            0.0
        } else {
            name.iter()
                .map(|l| self.texts.advance(l, 12.0, 0, h))
                .fold(0.0, f32::max)
                + 2.0 * Texts::pad(12.0)
                + 1.0
        };
        let text_x = name_w.max(50.0);
        let text = if m.content.is_empty() {
            vec![]
        } else {
            self.texts.lines(&m.content, 12.0, 0, h, width - text_x)
        };
        let rows = name.len().max(text.len()).max(1);
        // each line's first character in the text
        let chars: Vec<char> = m.content.chars().collect();
        let mut starts = vec![];
        let mut at = 0usize;
        for l in &text {
            let lc: Vec<char> = l.chars().collect();
            while at < chars.len() && chars[at] == ' ' && lc.first() != Some(&' ') {
                at += 1
            }
            starts.push(at);
            at += lc.len();
        }
        let x_of = |row: usize, col: usize| -> f32 {
            let line: String = text[row]
                .chars()
                .take(col.saturating_sub(starts[row]))
                .collect();
            text_x + Texts::pad(12.0) + self.texts.advance(&line, 12.0, 0, h)
        };
        let row_of = |idx: usize| starts.iter().rposition(|&s| s <= idx).unwrap_or(0);
        let (mut links, mut emoji) = (vec![], vec![]);
        for (li, l) in m.links.iter().enumerate() {
            if text.is_empty() {
                break;
            }
            let url_chars: Vec<char> = l.url.chars().collect();
            if url_chars.len() == 1 && links::is_emoji(url_chars[0]) {
                let r = row_of(l.index);
                emoji.push((
                    x_of(r, l.index) - if l.index != 0 { 1.0 } else { 4.0 },
                    12.0 * r as f32,
                    links::emoji_code(url_chars[0]),
                ));
                continue;
            }
            let (mut idx, end) = (l.index, l.index + l.len);
            while idx < end {
                let r = row_of(idx);
                let row_end = (starts[r] + text[r].chars().count()).min(end);
                if row_end <= idx {
                    break;
                }
                let (x0, x1) = (x_of(r, idx) - 1.0, x_of(r, row_end));
                links.push((x0, 12.0 * r as f32 + 1.0, x1 - x0 + 1.0, li));
                idx = if r + 1 < starts.len() {
                    starts[r + 1].max(row_end)
                } else {
                    end
                };
            }
        }
        Layout {
            name,
            text,
            text_x,
            height: 12.0 * rows as f32,
            links,
            emoji,
        }
    }

    /// The send line: ">" + text, scrolled left in steps of 4 characters to fit; the silence notice instead while silenced.
    fn send_line(&mut self, vw: f32) {
        self.send_changed = false;
        if !self.visible() {
            return;
        }
        let shown = format!(">{}", self.text);
        if shown != self.send_shown {
            self.send_shown = shown.clone();
            self.send_changed = true;
            self.send_off = 0;
            let h = self.h.max(1.0);
            let chars: Vec<char> = shown.chars().collect();
            let w = |s: &[char]| {
                self.texts
                    .advance(&s.iter().collect::<String>(), 12.0, 0, h)
                    + 2.0 * Texts::pad(12.0)
            };
            self.send_len = w(&chars);
            while self.send_len > crate::width_scaled(vw) - 60.0 && self.send_off < chars.len() {
                self.send_off += 4;
                self.send_len = w(&chars[self.send_off.min(chars.len())..])
            }
            self.cursor_at = self.last;
        }
    }
}

// ---- the users panel ---------------------------------------------------------------------------------------------------------------

const SORT_KEYS: [&str; 5] = [
    "ChatEngine_SortName",
    "ChatEngine_SortRank",
    "ChatEngine_SortLocation",
    "ChatEngine_SortTimeZone",
    "ChatEngine_SortWorldMap",
];
/// the sort mode each tab picks (Name, Rank, Location, Time Zone, World Map)
const SORT_TABS: [usize; 5] = [0, 1, 2, 4, 3];
const SORT_NAMES: [&str; 5] = ["Name", "Rank", "Country", "WorldMap", "Timezone"];
const MODE_X: [f32; 4] = [340.0, 370.0, 400.0, 430.0];

impl Chat {
    fn columns(vw: f32) -> usize {
        ((crate::width_scaled(vw) / 205.0).round() as usize).max(1)
    }
    /// The panels' scale: the columns fill the width (1 with three columns).
    fn panel_scale(vw: f32) -> f32 {
        let c = Self::columns(vw);
        if c == 3 {
            1.0
        } else {
            crate::width_scaled(vw) / (25.0 + c as f32 * 205.0)
        }
    }
    fn excess(&self, vw: f32) -> f32 {
        (self.tabs.len() / self.tabs_wide(vw)) as f32 * self.sep
    }
    fn users_rect(&self, vw: f32) -> (f32, f32, f32, f32) {
        (
            10.0,
            60.0,
            crate::width_scaled(vw) - 15.0,
            259.0 - self.excess(vw),
        )
    }
    fn search_hit(&self, m: (f32, f32)) -> bool {
        m.0 >= 220.0 && m.0 < 320.0 && m.1 >= 25.0 && m.1 < 25.0 + 12.0 * 1.25
    }

    fn set_update_mode(&mut self, mode: i32, connected: bool) {
        if !connected {
            self.update_mode = None;
            return;
        }
        if self.update_mode != Some(mode) {
            self.send(out::RECEIVE_UPDATES, mode.to_le_bytes().to_vec());
            self.update_mode = Some(mode)
        }
    }

    fn sort_users(&mut self) {
        let users = &self.users;
        let name = |id: &i32| users.get(id).map_or(String::new(), |u| u.name.clone());
        let cmp_name = |a: &i32, b: &i32| crate::select::cmp_text(&name(a), &name(b));
        match self.sort {
            0 | 3 => self.order.sort_by(cmp_name),
            2 => self.order.sort_by(|a, b| {
                users[a]
                    .location()
                    .cmp(users[b].location())
                    .then_with(|| cmp_name(a, b))
            }),
            4 => self.order.sort_by(|a, b| {
                users[a]
                    .pres
                    .as_ref()
                    .map_or(0, |p| p.timezone)
                    .cmp(&users[b].pres.as_ref().map_or(0, |p| p.timezone))
                    .then_with(|| cmp_name(a, b))
            }),
            _ => self.order.sort_by(|a, b| {
                let (ua, ub) = (&users[a], &users[b]);
                match (ua.is_osu, ub.is_osu) {
                    (false, false) => cmp_name(a, b),
                    (false, true) => std::cmp::Ordering::Greater,
                    (true, false) => std::cmp::Ordering::Less,
                    _ => match (ua.rank(), ub.rank()) {
                        (0, 0) => cmp_name(a, b),
                        (0, _) => std::cmp::Ordering::Greater,
                        (_, 0) => std::cmp::Ordering::Less,
                        (x, y) => x.cmp(&y).then_with(|| cmp_name(a, b)),
                    },
                }
            }),
        }
    }

    /// stable's `UpdateUserPanels`: every 5 s (20 when idle or in the background; not while scrolling or locked) the list is sorted and
    /// filtered; the panels in view ask for their presence and stats.
    fn users_update(&mut self, now: f64, i: &In, vw: f32, cfg: &Cfg, f: &mut Frame) {
        let friends_only = self.filter.selected == Some(1);
        self.set_update_mode(if friends_only { 2 } else { 1 }, i.connected);
        self.full_update = now;
        let cols = Self::columns(vw);
        let scrolling = self.users_scrolled > 0.0 && now - self.users_scrolled <= 10000.0;
        let idle = !i.active || i.idle_ms > 60000.0;
        if now - self.resort_at > self.resort_every * if idle { 4.0 } else { 1.0 }
            || self.resort_at == 0.0
        {
            self.resort_at = now;
            self.resort_every = 5000.0;
            if !scrolling && !self.lock.on {
                self.sort_users()
            }
            let me = self.users.get(&i.me_id).and_then(|u| u.pres.clone());
            loop {
                let search = self.search.to_lowercase();
                let searching = !search.is_empty();
                let filter = self.filter.selected.unwrap_or(0);
                let modes_off = filter == 1 || searching;
                let (mut total, mut loaded) = (0, 0);
                self.filtered.clear();
                for id in &self.order {
                    let u = &self.users[id];
                    if u.id < 1 || !u.connected {
                        continue;
                    }
                    if u.loaded {
                        loaded += 1
                    }
                    total += 1;
                    let ok = (!searching || (u.loaded && u.name.to_lowercase().contains(&search)))
                        && (searching || filter != 1 || u.friend)
                        && (searching
                            || filter != 3
                            || me.as_ref().zip(u.pres.as_ref()).is_some_and(|(a, b)| {
                                (b.lat - a.lat).abs() < self.near
                                    && (b.lon - a.lon).abs() < self.near
                            }))
                        && (searching
                            || filter != 2
                            || me
                                .as_ref()
                                .zip(u.pres.as_ref())
                                .is_some_and(|(a, b)| a.country == b.country))
                        && (modes_off || self.modes[u.mode().min(3) as usize]);
                    // (a panel is built as its user passes, at its filtered index then, even in a pass a wider "Near" radius redoes)
                    if ok {
                        let n = self.filtered.len();
                        if let Some(u) = self.users.get_mut(id) {
                            u.built_at.get_or_insert(n);
                        }
                        self.filtered.push(*id)
                    }
                }
                self.total = total;
                if filter != 3 || loaded <= 1000 || self.filtered.len() >= 5 || self.near >= 5.0 {
                    if total - loaded > 500 {
                        f.out.push(Out::PresenceAll)
                    }
                    break;
                }
                self.near += 0.01;
            }
            // the panels in view ask for their stats (32 per request) and presence
            let first = (((self.users_scroll.pos - 200.0) / 52.0) * cols as f32).max(0.0) as usize;
            let last = ((((self.users_scroll.pos + 400.0) / 52.0) * cols as f32) as usize)
                .min(self.filtered.len());
            let visible: Vec<i32> = self.filtered[first.min(last)..last].to_vec();
            let need: Vec<i32> = visible
                .iter()
                .copied()
                .filter(|id| !self.users[id].loaded)
                .collect();
            if !need.is_empty() {
                f.out.push(Out::Presence(need))
            }
            for c in visible.chunks(32) {
                f.out
                    .push(Out::Packet(out::USER_STATS_REQUEST, bancho::int_list(c)))
            }
        }
        let rows = self.filtered.len() / cols;
        // (stable's range is the content less the view's unscaled height, though the panels are drawn scaled)
        self.users_scroll.max = ((rows as f32 * 52.0 + 52.0) - self.users_rect(vw).3).max(0.0);
        // panel places: moving there over 500 ms (OutElasticHalf) once placed
        let first = (((self.users_scroll.pos - 200.0) / 52.0) * cols as f32).max(0.0) as usize;
        let last = ((((self.users_scroll.pos + 400.0) / 52.0) * cols as f32) as usize)
            .min(self.filtered.len());
        for (n, id) in self.filtered.clone().iter().enumerate() {
            // + 4: stable re-places a new panel right after building it, measuring from its background (built at -4, -4), so every
            // panel sits 4 right of and 4 below its slot
            let p = (
                (n % cols) as f32 * 205.0 + 4.0,
                (n / cols) as f32 * 52.0 + 4.0,
            );
            let Some(u) = self.users.get_mut(id) else {
                continue;
            };
            if !u.placed {
                u.pos = Mover::new(p);
                u.placed = true
            } else {
                u.pos
                    .set(p, if n >= first && n < last { 500.0 } else { 0.0 }, 26, now)
            }
            let bg = u.status_colour();
            let hov = u.hov.0;
            u.bg.set(
                if hov { plus(bg, [40; 3]) } else { bg },
                if hov { 200.0 } else { 300.0 },
                now,
            );
            u.border.set(
                if hov { WHITE } else { darken(bg, 0.2) },
                if hov { 200.0 } else { 300.0 },
                now,
            );
            if n >= first && n < last && !u.avatar_asked && u.id > 0 {
                u.avatar_asked = true;
                f.out.push(Out::Avatar(u.id))
            }
        }
        let _ = cfg;
    }

    #[allow(clippy::too_many_arguments)]
    fn users_mouse(
        &mut self,
        now: f64,
        i: &In,
        m: (f32, f32),
        vw: f32,
        press: bool,
        cfg: &mut Cfg,
        f: &mut Frame,
    ) {
        // the filter dropdown is above everything there
        let mut sounds = vec![];
        let (picked, took) = self.filter.update(now, m, press, &mut sounds);
        f.sounds.extend(sounds);
        if let Some(v) = picked {
            cfg.set(
                "UserFilter",
                ["All", "Friends", "Country", "Near"][v as usize].into(),
            );
            self.resort_at = 0.0;
            self.resort_every = 0.0
        }
        if took {
            return;
        }
        // sort tabs
        // the tabs overlap: the mouse is over the front one (the current tab, else the leftmost)
        let over = |t: usize| {
            let x = 50.0 + 74.0 * t as f32;
            m.0 >= x - 43.75 && m.0 < x + 45.6 && m.1 >= 52.0 - 7.5 && m.1 < 52.0 + 7.5
        };
        let front = (0..5)
            .find(|&t| SORT_TABS[t] == self.sort && over(t))
            .or_else(|| (0..5).find(|&t| over(t)));
        for t in 0..5 {
            let on = front == Some(t);
            if on != self.sort_hov[t].0 {
                self.sort_hov[t] = (on, now);
                if on && SORT_TABS[t] != self.sort {
                    f.sounds.push("click-short")
                }
            }
            if on && press && SORT_TABS[t] != self.sort {
                f.sounds.push("click-short-confirm");
                self.sort = SORT_TABS[t];
                cfg.set("ChatSortMode", SORT_NAMES[self.sort].into());
                self.resort_at = 0.0;
                self.users_scroll.pos = 0.0;
                self.users_scroll.vel = 0.0;
                self.users_scrolled = -1.0;
                self.resort_every = 0.0;
            }
        }
        // lock panels
        let lw = self
            .texts
            .width(&self.lock.label.clone(), 15.0 * 0.8, 0, self.h);
        if press && self.lock.hit(m, lw) {
            self.lock.click(now, &mut f.sounds)
        }
        if self.lock.hit(m, lw) {
            f.tooltip = Some(self.l("ChatEngine_LockPanels_Tooltip"))
        }
        // search box
        if press && self.search_hit(m) {
            self.search_focus = true
        }
        // mode filters (hidden with the friends filter or a search)
        let modes_off = self.filter.selected == Some(1) || !self.search.is_empty();
        for k in 0..4 {
            let on = !modes_off && (m.0 - MODE_X[k]).abs() < 10.0 && (m.1 - 32.0).abs() < 10.0;
            if on && !self.mode_hov[k] {
                f.sounds.push("click-short")
            }
            self.mode_hov[k] = on;
            if on && press {
                f.sounds.push("click-short-confirm");
                self.modes[k] = !self.modes[k];
                self.resort_at = 0.0
            }
            self.mode_tint[k].set(if self.modes[k] { WHITE } else { GRAY }, 100.0, now);
        }
        // the panels
        let (ax, ay, aw, ah) = self.users_rect(vw);
        let k = Self::panel_scale(vw);
        let inside = m.0 >= ax && m.0 < ax + aw && m.1 >= ay && m.1 < ay + ah;
        if inside && i.wheel != 0.0 && !crate::click::held() {
            f.wheel_taken = true;
            let d = -i.wheel.signum();
            if self.users_scroll.vel * d < 0.0 {
                self.users_scroll.vel = 0.0
            }
            let t = self.users_scroll.target();
            self.users_scroll.go(t + d * 100.0, 0.0);
            self.users_scrolled = now;
        }
        if press {
            self.users_drag.arm(m, inside)
        }
        let dragging = self.users_drag.dragging();
        let mut hovered = None;
        if inside && !dragging {
            for (n, id) in self.filtered.iter().enumerate() {
                let u = &self.users[id];
                let p = u.pos.get(now);
                let (x, y) = (
                    ax + (p.0 - 4.0) * k,
                    ay + (p.1 - 4.0 - self.users_scroll.pos) * k,
                );
                if m.0 >= x && m.0 < x + 210.0 * k && m.1 >= y && m.1 < y + 50.0 * k {
                    hovered = Some((*id, u.built_at.unwrap_or(n)));
                    break;
                }
            }
        }
        // the thumb (as last drawn, the area shown) shares the panels' manager at depth 1.1: it takes the hover from a panel under it,
        // unless that panel is deeper (built at index > 1800: 0.92 + index · 0.0001 > 1.1)
        let mut on_thumb =
            self.users_a >= 0.01 && inside && crate::options::thumb_hit(self.users_thumb_drawn, m);
        if on_thumb {
            if hovered.is_some_and(|(_, b)| 0.92f32 + b as f32 * 0.0001 > 1.1) {
                on_thumb = false
            } else {
                hovered = None
            }
        }
        self.users_thumb_hov.1 = on_thumb;
        let hovered = hovered.map(|(id, _)| id);
        for (id, u) in self.users.iter_mut() {
            let on = hovered == Some(*id);
            if on != u.hov.0 {
                u.hov = (on, now);
                if on {
                    f.sounds.push("click-short")
                }
            }
        }
        if let (Some(id), true) = (hovered, press) {
            self.press = Some((m, Pressed::Panel(id)))
        }
    }
}

// ---- the channel list --------------------------------------------------------------------------------------------------------------

const SKIN_MAIN: [u8; 3] = [236, 117, 140];
const SKIN_SECONDARY: [u8; 3] = [34, 153, 187];

impl Chat {
    fn open_list(&mut self, now: f64) {
        if self.modal() {
            return;
        }
        self.list = Some(ChannelList {
            at: now,
            search: String::new(),
            edit: TextEdit::default(),
            hov: None,
            scroll: Scroll {
                pos: 0.0,
                vel: 0.0,
                decay: -0.98,
                max: 0.0,
            },
            close_hov: (false, f64::MIN),
            closing: None,
        });
    }

    /// The listed channels: "#" ones, #osu first, then by name; filtered by the search (case-sensitive, like stable's).
    fn list_rows(&self) -> Vec<usize> {
        let search = self.list.as_ref().map_or("", |l| l.search.as_str());
        let mut v: Vec<usize> = (0..self.channels.len())
            .filter(|&i| {
                self.channels[i].name.starts_with('#')
                    && (search.is_empty() || self.channels[i].name.contains(search))
            })
            .collect();
        v.sort_by(|&a, &b| {
            let (x, y) = (&self.channels[a].name, &self.channels[b].name);
            (y == "#osu")
                .cmp(&(x == "#osu"))
                .then_with(|| crate::select::cmp_text(x, y))
        });
        v
    }

    #[allow(clippy::too_many_arguments)]
    fn update_list(
        &mut self,
        now: f64,
        i: &In,
        m: (f32, f32),
        press: bool,
        right: bool,
        cfg: &mut Cfg,
        f: &mut Frame,
    ) {
        let (w, h) = i.size;
        let vw = w as f32 / (h as f32 / 480.0);
        if let Some(t) = self.list.as_ref().and_then(|l| l.closing) {
            if now - t > 300.0 {
                self.list = None
            }
            return;
        }
        let ox = (vw - 640.0) / 2.0;
        let rows = self.list_rows();
        let l = self.list.as_mut().unwrap();
        l.scroll.max = (rows.len() as f32 * 33.0 - 321.0).max(0.0);
        let before = l.search.clone();
        f.sounds
            .extend(l.edit.apply(&mut l.search, i.edits, true, 0));
        if l.search != before {
            l.scroll.pos = 0.0
        }
        if m.0 >= ox
            && m.0 < ox + 550.0
            && m.1 >= 60.0
            && m.1 < 381.0
            && i.wheel != 0.0
            && !crate::click::held()
        {
            if l.scroll.vel * i.wheel > 0.0 {
                l.scroll.vel = 0.0
            }
            let t = l.scroll.target();
            l.scroll.go(t - i.wheel.signum() * 100.0, 0.0)
        }
        l.scroll.step(16.0);
        let row = if m.0 >= ox + 95.0 && m.0 < ox + 540.0 && m.1 >= 60.0 && m.1 < 381.0 {
            let k = ((m.1 - 60.0 + l.scroll.pos) / 33.0) as usize;
            rows.get(k)
                .filter(|_| (m.1 - 60.0 + l.scroll.pos) % 33.0 < 30.0)
                .copied()
        } else {
            None
        };
        let name = row.map(|r| self.channels[r].name.clone());
        let l = self.list.as_mut().unwrap();
        if name != l.hov {
            l.hov = name.clone()
        }
        let bx = crate::half_width_scaled(vw) - 230.0;
        let on_close = m.0 >= bx && m.0 < bx + 460.0 && m.1 >= 400.0 && m.1 < 440.0;
        if on_close != l.close_hov.0 {
            l.close_hov = (on_close, now);
            if on_close {
                f.sounds.push("click-short")
            }
        }
        if press && (on_close || row.is_some()) {
            crate::click::landed()
        }
        let close = (press && on_close) || i.keys.escape || i.keys.enter;
        if close {
            if press {
                f.sounds.push("click-short-confirm")
            }
            l.closing = Some(now);
            return;
        }
        let Some(r) = row.filter(|_| press || right) else {
            return;
        };
        let c = &self.channels[r];
        let n = c.name.clone();
        if right {
            if c.joined && c.closeable {
                self.remove_channel(r, false, false, cfg, now);
                f.out.push(Out::Massive(
                    self.l("ChannelListDialog_Left").replace("{0}", &n),
                    1500.0,
                ))
            }
        } else if !c.joined {
            match self.add_channel(&n, false, true, cfg, now) {
                Some(k) => {
                    self.select(k, cfg, now);
                    f.out.push(Out::Massive(
                        self.l("ChannelListDialog_Joined").replace("{0}", &n),
                        1500.0,
                    ))
                }
                None => f.out.push(Out::Massive(
                    self.l("ChannelListDialog_JoiningTooFast")
                        .replace("{0}", &n),
                    1500.0,
                )),
            }
        } else {
            f.out.push(Out::Massive(
                self.l("ChannelListDialog_AlreadyJoined"),
                1500.0,
            ))
        }
    }
}

// ---- drawing -----------------------------------------------------------------------------------------------------------------------

/// A sprite with its top-left at virtual (x, y), `scale` × 0.625 per texel, tinted.
fn sprite_tl(cv: &mut Canvas, sp: &Sp, (x, y): (f32, f32), scale: f32, tint: [u8; 3], alpha: f32) {
    if alpha <= 0.0 {
        return;
    }
    let r = cv.h as f32 / 480.0;
    let k = 0.625 * scale / sp.scale as f32 * r;
    let (w, h) = (sp.img.w as f32 * k, sp.img.h as f32 * k);
    cv.cmds.push(Cmd::Sprite {
        img: sp.img.clone(),
        cx: x * r + w / 2.0,
        cy: y * r + h / 2.0,
        w,
        h,
        ang: 0.0,
        uv: [0.0, 0.0, 1.0, 1.0],
        tint: tint.map(|v| v as f32 / 255.0),
        alpha,
        additive: false,
    });
}

fn rect(cv: &mut Canvas, (x, y, w, h): (f32, f32, f32, f32), c: [u8; 3], a: f32) {
    if a <= 0.0 {
        return;
    }
    let r = cv.h as f32 / 480.0;
    cv.rect(
        x * r,
        y * r,
        (x + w) * r,
        (y + h) * r,
        c.map(f32::from),
        a,
        false,
    );
}

/// The extended panel's info lines ("Play Count: n (Lvl)" last).
pub(crate) fn info_ext(s: &Stats, never: &str) -> String {
    let compact = bancho::info_text(s, never);
    match compact.rsplit_once('\n') {
        Some((head, _)) if s.pp > 0 || s.ranked_score > 0 => format!(
            "{head}\nPlay Count: {} (Lv{})",
            bancho::grouped(s.play_count as i64),
            bancho::level(s.total_score) as i32
        ),
        _ => compact,
    }
}

impl Chat {
    /// Text at virtual (x, y), anchored at (ax, ay) of its box, wrapped at `max` when given.
    #[allow(clippy::too_many_arguments)]
    fn text(
        &mut self,
        cv: &mut Canvas,
        s: &str,
        size: f32,
        style: u8,
        shadow: bool,
        pos: (f32, f32),
        anchor: (f32, f32),
        tint: [u8; 3],
        alpha: f32,
        max: Option<f32>,
    ) {
        if s.is_empty() || alpha <= 0.0 {
            return;
        }
        let h = cv.h as f32;
        if let Some(img) = self.texts.img_wrapped(s, size, style, shadow, h, max) {
            put(cv, &img, pos, anchor, tint, alpha)
        }
    }

    pub fn draw(&mut self, cv: &mut Canvas, now: f64, cfg: &Cfg) {
        let r = cv.h as f32 / 480.0;
        let vw = cv.w as f32 / r;
        let ua = self.users_fade.get(now);
        let ba = self.bottom.get(now);
        let dy = self.dy(now);
        // the users panel's background and header
        if ua > 0.0 {
            crate::extras::nxui::blur_behind(
                cv,
                [0.0, 0.0, crate::width_scaled(vw) * r, 320.0 * r],
                ua,
            );
            rect(
                cv,
                (0.0, 0.0, crate::width_scaled(vw), 320.0),
                [0; 3],
                210.0 / 255.0 * ua,
            );
            self.text(
                cv,
                "osu!Bancho",
                30.0,
                0,
                true,
                (0.0, 0.0),
                (0.0, 0.0),
                WHITE,
                ua,
                None,
            );
            let head = if self.total > 0 || self.resort_at > 0.0 {
                self.l("ChatEngine_UsersConnected")
                    .replace("{0}", &bancho::grouped(self.total as i64))
            } else {
                self.l("BanchoClient_Connecting")
            };
            self.text(
                cv,
                &head,
                16.0,
                0,
                true,
                (4.0, 26.0),
                (0.0, 0.0),
                WHITE,
                ua,
                None,
            );
        }
        // the chat's background, tab strip, tabs, send line
        if ba > 0.0 {
            crate::extras::nxui::blur_behind(
                cv,
                [
                    0.0,
                    (320.0 + dy) * r,
                    crate::width_scaled(vw) * r,
                    (320.0 + dy + HEIGHT) * r,
                ],
                ba,
            );
            rect(
                cv,
                (0.0, 320.0 + dy, crate::width_scaled(vw), HEIGHT),
                [0; 3],
                210.0 / 255.0 * ba,
            );
            rect(
                cv,
                (0.0, 320.0 + dy, crate::width_scaled(vw), 22.0 * 0.625),
                [200; 3],
                50.0 / 255.0 * ba,
            );
            self.draw_tabs(cv, now, vw, ba, dy);
            self.draw_send(cv, now, ba, dy);
        }
        // the ticker
        if let Some((t, c, at)) = self.ticker.clone() {
            let a = 1.0 - ((now - at) / 8000.0).clamp(0.0, 1.0) as f32;
            if a > 0.0 && !self.visible() {
                let y = 467.0;
                rect(cv, (0.0, y, vw, 13.5), [0; 3], a);
                self.text(cv, &t, 12.0, 0, true, (0.0, y), (0.0, 0.0), c, a, Some(vw));
            }
        }
        // the users panel's controls
        if ua > 0.0 {
            self.draw_users_controls(cv, now, ua)
        }
        // the buttons
        let (tk, hm) = (cfg.bool("Ticker", false), cfg.bool("AutoChatHide", true));
        for k in 0..4 {
            let a = self.btn_alpha(k, now);
            let Some(((x, y), (hw, hh))) = self.btn_rect(k, vw, now, cfg) else {
                continue;
            };
            let c = self.btn_tint[k].get(now);
            if let Some(sp) = self.btn_sp(k, tk, hm).cloned() {
                sprite_tl(cv, &sp, (x - hw, y - hh), 1.0, c, a)
            }
        }
        // the messages, clipped to their area
        if ba > 0.0 {
            self.draw_messages(cv, now, vw, ba)
        }
        if ua <= 0.0 {
            (self.users_a, self.users_thumb_drawn) = (0.0, None)
        }
        if ua > 0.0 {
            self.draw_panels(cv, now, vw, ua);
            let mut texts = std::mem::replace(&mut self.texts, Texts::empty());
            self.filter.draw(cv, now, &mut texts, ua);
            self.texts = texts;
        }
    }

    fn draw_tabs(&mut self, cv: &mut Canvas, now: f64, vw: f32, a: f32, dy: f32) {
        let Some(t) = self.tex.tab.clone() else {
            return;
        };
        let active = self.active_name();
        // back to front: the '+' tab, then the tabs from the last, the selected one last
        if let Some(add) = self.tex.tab_add.clone() {
            let p = self.tab_place(self.tabs.len(), vw);
            let k = ((now - self.add_hov.1) / 200.0).clamp(0.0, 1.0) as f32;
            let c = if self.add_hov.0 {
                lerp3(LIGHT_GRAY, WHITE, k)
            } else {
                lerp3(WHITE, LIGHT_GRAY, k)
            };
            sprite_tl(
                cv,
                &add,
                (p.0 - 70.0 * 0.625, p.1 - 12.0 * 0.625 + dy),
                1.0,
                c,
                a,
            );
        }
        let mut order: Vec<usize> = (0..self.tabs.len()).rev().collect();
        order.sort_by_key(|&k| self.tabs[k].name == active);
        for k in order {
            let sel = self.tabs[k].name == active;
            let base = if self.tabs[k].alert {
                [91, 127, 255]
            } else {
                TAB
            };
            let target = if sel {
                WHITE
            } else if self.tabs[k].hov.0 {
                plus(base, [20, 50, 50])
            } else {
                base
            };
            let ms = if sel {
                100.0
            } else if self.tabs[k].colour.to == WHITE {
                20.0
            } else {
                80.0
            };
            self.tabs[k].colour.set(target, ms, now);
            self.tabs[k]
                .label
                .set(if sel { [0; 3] } else { WHITE }, 20.0, now);
            let (c, label_c) = (self.tabs[k].colour.get(now), self.tabs[k].label.get(now));
            let p = self.tabs[k].pos.get(now);
            let (x, y) = (p.0, p.1 + dy);
            sprite_tl(cv, &t, (x - 70.0 * 0.625, y - 12.0 * 0.625), 1.0, c, a);
            let mut name = self.tabs[k].name.clone();
            if name.chars().count() > 13 {
                name = name.chars().take(13).collect::<String>() + ".."
            }
            self.text(
                cv,
                &name,
                12.0,
                1,
                !sel,
                (x, y),
                (0.5, 0.5),
                label_c,
                a,
                None,
            );
            let closeable = self
                .find(&self.tabs[k].name.clone())
                .is_some_and(|c| self.channels[c].closeable);
            if let (true, Some(cl)) = (closeable, self.tex.tab_close.clone()) {
                let ca = if self.tabs[k].close_hov {
                    1.0
                } else if self.tabs[k].hov.0 {
                    0.4
                } else {
                    0.0
                };
                sprite_tl(
                    cv,
                    &cl,
                    (x + 49.0 * 0.625, y - 8.0 * 0.625),
                    1.0,
                    WHITE,
                    ca * a,
                );
            }
        }
    }

    fn draw_send(&mut self, cv: &mut Canvas, now: f64, a: f32, dy: f32) {
        let silenced = self.last < self.silenced;
        let (x, y) = (3.0, 465.0 + dy);
        if silenced {
            let mins = ((self.silenced - self.last) / 60000.0).ceil() as i64;
            let t = self
                .l("ChatEngine_SilenceNotification")
                .replace("{0}", &mins.to_string());
            self.text(cv, &t, 12.0, 0, true, (x, y), (0.0, 0.0), RED, a, None);
            return;
        }
        let shown: String = if self.send_off == 0 {
            format!(">{}", self.text)
        } else {
            self.text.chars().skip(self.send_off).collect()
        };
        self.text(
            cv,
            &shown,
            12.0,
            0,
            true,
            (x, y),
            (0.0, 0.0),
            WHITE,
            a,
            None,
        );
        // emoji in the send line
        let f = links::format(&shown, self.emoji_width());
        let h = cv.h as f32;
        for l in f.links.iter().filter(|l| {
            l.url.chars().count() == 1 && links::is_emoji(l.url.chars().next().unwrap())
        }) {
            let pre: String = f.text.chars().take(l.index + 1).collect();
            let ex = x + Texts::pad(12.0) + self.texts.advance(&pre, 12.0, 0, h) - 2.0;
            if let Some(sp) = self.emoji_sprite(links::emoji_code(l.url.chars().next().unwrap())) {
                sprite_tl(cv, &sp, (ex, y), 1.0, WHITE, a)
            }
        }
        let (caret, sel_start, sel_len) = self.edit.selection(&self.text);
        let start = if self.send_off == 0 {
            sel_start + 1
        } else {
            sel_start.saturating_sub(self.send_off)
        };
        let chars: Vec<char> = shown.chars().collect();
        let n = sel_len.min(chars.len().saturating_sub(start));
        let w = |s: &[char], t: &Self| {
            t.texts.advance(&s.iter().collect::<String>(), 12.0, 0, h) + Texts::pad(12.0)
        };
        if n > 0 {
            let x0 = x + w(&chars[..start.min(chars.len())], self) - 2.0;
            let sw = w(
                &chars[start.min(chars.len())..(start + n).min(chars.len())],
                self,
            ) - 4.0;
            rect(
                cv,
                (x0, 320.0 + dy, sw.max(0.0), 32.0),
                WHITE,
                100.0 / 255.0 * a,
            );
        } else {
            let at = if self.send_off == 0 {
                caret + 1
            } else {
                caret.saturating_sub(self.send_off)
            };
            let cx = if at != chars.len() { 1.0 } else { 2.0 }
                + x
                + w(&chars[..at.min(chars.len())], self)
                - 3.5;
            let pulse =
                1.0 - 0.6 * ease_out((((now - self.cursor_at).max(0.0) % 1000.0) / 1000.0) as f32);
            rect(cv, (cx, 466.0 + dy, 1.25, 11.25), WHITE, pulse * a);
        }
    }

    fn emoji_sprite(&mut self, code: u32) -> Option<Sp> {
        let skin = &self.skin_emoji;
        self.emoji
            .entry(code)
            .or_insert_with(|| {
                skin.find(&format!("emoji-{code}")).map(|f| Sp {
                    img: Arc::new(f.img),
                    scale: f.scale,
                })
            })
            .clone()
    }

    fn draw_messages(&mut self, cv: &mut Canvas, now: f64, vw: f32, a: f32) {
        let r = cv.h as f32 / 480.0;
        let ay = self.area_y(now);
        let top = self.clamp + self.scroll.pos;
        let from = cv.cmds.len();
        let mut y = 0.0;
        let n = self.lay.len();
        for k in 0..n {
            let Some(l) = self.lay[k].take() else {
                continue;
            };
            let sy = ay + y - top;
            if sy + l.height >= ay - 12.0 && sy <= ay + 132.0 {
                let msg = self.channels[self.active].buffer[k].clone();
                for &(lx, ly, lw, li) in &l.links {
                    let hov = self.hov_line == Some((k, li));
                    let p = ((now - self.link_hov.1) / 100.0).clamp(0.0, 1.0) as f32;
                    let c = if hov {
                        lerp3(LINK, LIGHT_BLUE, p)
                    } else {
                        LINK
                    };
                    rect(cv, (2.0 + lx, sy + ly, lw, 12.0), c, a);
                }
                let name_c = if self.hov_line == Some((k, usize::MAX)) {
                    [104, 137, 255]
                } else {
                    msg.colour
                };
                if !msg.name.is_empty() {
                    self.text(
                        cv,
                        &l.name.join("\n"),
                        12.0,
                        0,
                        true,
                        (2.0, sy),
                        (0.0, 0.0),
                        name_c,
                        a,
                        None,
                    )
                }
                if !l.text.is_empty() {
                    self.text(
                        cv,
                        &l.text.join("\n"),
                        12.0,
                        0,
                        true,
                        (2.0 + l.text_x, sy),
                        (0.0, 0.0),
                        WHITE,
                        a,
                        None,
                    )
                }
                for &(ex, ey, code) in &l.emoji {
                    if let Some(sp) = self.emoji_sprite(code) {
                        sprite_tl(cv, &sp, (2.0 + ex, sy + ey), 1.0, WHITE, a)
                    }
                }
            }
            y += l.height;
            self.lay[k] = Some(l);
        }
        crate::keybinds::clip_y(&mut cv.cmds[from..], ay * r, (ay + 132.0) * r);
        // the scrollbar: shown while the mouse is over the messages or they move
        let disp = 131.0;
        self.thumb_drawn = None;
        if self.content > disp {
            let ta = self.thumb_vis.get(now) * a;
            let th = (disp / self.content * disp - 4.0).max(14.0);
            let ty = ay + 2.0 + top / (self.content - disp) * (disp - th - 4.0);
            // (YellowGreen while hovered, as every scroll area's thumb)
            {
                let r = cv.h as f32 / 480.0;
                cv.cmds.push(crate::extras::nxui::thumb(
                    [(vw - 8.0) * r, ty * r, (vw - 2.0) * r, (ty + th) * r],
                    r,
                    (if self.thumb_hov.1 {
                        YELLOW_GREEN
                    } else {
                        WHITE
                    })
                    .map(f32::from),
                    ta,
                ))
            }
            if ta > 0.001 {
                self.thumb_drawn = Some([vw - 8.0, ty, 6.0, th])
            }
        }
    }

    fn draw_users_controls(&mut self, cv: &mut Canvas, now: f64, a: f32) {
        // sort tabs (Crimson; the current one white)
        if let Some(t) = self.tex.tab.clone() {
            // back to front: the last tab first, the current one on top
            let mut order: Vec<usize> = (0..5).rev().collect();
            order.sort_by_key(|&i| SORT_TABS[i] == self.sort);
            for i in order {
                let (x, y) = (50.0 + 74.0 * i as f32, 52.0);
                let cur = SORT_TABS[i] == self.sort;
                // selecting fades to white over 100 ms, deselecting back over 20, hovering (unselected) over 80; the label to black / white over 20
                let (bg, fg) = &mut self.sort_colour[i];
                let ms = if cur {
                    100.0
                } else if bg.to == WHITE {
                    20.0
                } else {
                    80.0
                };
                bg.set(
                    if cur {
                        WHITE
                    } else if self.sort_hov[i].0 {
                        plus(CRIMSON, [20, 50, 50])
                    } else {
                        CRIMSON
                    },
                    ms,
                    now,
                );
                fg.set(if cur { [0; 3] } else { WHITE }, 20.0, now);
                let (c, label_c) = (bg.get(now), fg.get(now));
                sprite_tl(cv, &t, (x - 70.0 * 0.625, y - 12.0 * 0.625), 1.0, c, a);
                let label = self.l(SORT_KEYS[i]);
                self.text(
                    cv,
                    &label,
                    12.0,
                    1,
                    !cur,
                    (x, y),
                    (0.5, 0.5),
                    label_c,
                    a,
                    None,
                );
            }
        }
        let filter = self.l("ChatEngine_Filter");
        self.text(
            cv,
            &filter,
            12.0,
            0,
            true,
            (220.0, 5.0),
            (1.0, 0.0),
            WHITE,
            a,
            None,
        );
        let search = self.l("SongSelection_Search");
        self.text(
            cv,
            &search,
            12.0,
            0,
            true,
            (220.0, 25.0),
            (1.0, 0.0),
            WHITE,
            a,
            None,
        );
        // the search box (pTextBox 12, 100 wide)
        let focus = self.search_focus;
        crate::collections::boxed(
            cv,
            [220.0, 25.0, 100.0, 12.0 * 1.25],
            [50; 3],
            if focus { 200.0 / 255.0 } else { 80.0 / 255.0 },
            if focus { WHITE } else { [180; 3] },
            2.0,
            a,
            cv.h as f32 / 480.0,
        );
        let s = self.search.clone();
        self.text(
            cv,
            &s,
            12.0,
            1,
            false,
            (220.0, 25.0),
            (0.0, 0.0),
            WHITE,
            a,
            None,
        );
        if focus {
            let tw = if s.is_empty() {
                0.0
            } else {
                self.texts.width(&s, 12.0, 1, cv.h as f32)
            };
            let blink = 1.0 - 0.6 * ease_out((((now % 1000.0) / 1000.0) as f32).max(0.0));
            rect(
                cv,
                (220.0 + (tw - 3.0).max(0.0), 27.0, 1.25, 11.25),
                WHITE,
                blink * a,
            );
        }
        let mut texts = std::mem::replace(&mut self.texts, Texts::empty());
        self.lock.draw(
            cv,
            now,
            (&self.tex.boxes.0, &self.tex.boxes.1),
            &mut texts,
            a,
        );
        self.texts = texts;
        if self.filter.selected != Some(1) && self.search.is_empty() {
            for k in 0..4 {
                let c = self.mode_tint[k].get(now);
                if let Some(sp) = self.tex.modes[k].clone() {
                    let s = 0.625 / sp.scale as f32;
                    sprite_tl(
                        cv,
                        &sp,
                        (
                            MODE_X[k] - sp.img.w as f32 * s / 2.0,
                            32.0 - sp.img.h as f32 * s / 2.0,
                        ),
                        1.0,
                        c,
                        a,
                    )
                }
            }
        }
    }

    /// A user's profile dialog: stats asked for again and the avatar fetched, like stable's `UserProfile.Display`.
    fn open_profile(&mut self, id: i32, extras: bool, f: &mut Frame) {
        f.out.push(Out::Packet(
            out::USER_STATS_REQUEST,
            bancho::int_list(&[id]),
        ));
        if let Some(u) = self.users.get_mut(&id) {
            if !u.avatar_asked && id > 0 {
                u.avatar_asked = true;
                f.out.push(Out::Avatar(id))
            }
        }
        f.out.push(Out::Profile(id, extras));
    }

    /// A user's panel in a profile dialog (stable draws a copy of it at (5, 5)): built once and never re-placed, so no hover, no
    /// status line, and the dialog's fade-in takes the background and the mode icon to their colours' alpha (255 and 70).
    pub fn draw_profile_panel(&mut self, cv: &mut Canvas, id: i32, now: f64, a: f32) {
        self.draw_user(cv, id, (5.0, 5.0), 1.0, now, a, true)
    }

    /// One user panel (`User.DrawAt` extended) at virtual `(px, py)`, scaled by `k`.
    #[allow(clippy::too_many_arguments)]
    fn draw_user(
        &mut self,
        cv: &mut Canvas,
        id: i32,
        (px, py): (f32, f32),
        k: f32,
        now: f64,
        a: f32,
        dialog: bool,
    ) {
        let r = cv.h as f32 / 480.0;
        let never = self.l("User_Neverplayed");
        let Some(u) = self.users.get(&id) else { return };
        let name = if u.loaded {
            u.name.clone()
        } else {
            self.l("General_Loading")
        };
        let (bg, border) = if dialog {
            let c = u.status_colour();
            (c, darken(c, 0.2))
        } else {
            (u.bg.get(now), u.border.get(now))
        };
        // your own avatar may have arrived before your entry in the list did: the user panel's copy
        let av = u.avatar.clone().or_else(|| {
            bancho::ME
                .read()
                .ok()?
                .as_ref()
                .filter(|m| m.id == id)?
                .avatar
                .clone()
        });
        let info = u
            .stats
            .as_ref()
            .map_or(String::new(), |s| info_ext(s, &never));
        let status = u.status.clone();
        let st_a = if u.hov.0 {
            ((now - u.hov.1) / 100.0).clamp(0.0, 1.0) as f32
        } else if now - u.status_at < 4000.0 {
            1.0
        } else {
            (1.0 - (now - u.status_at - 4000.0) / 1000.0).clamp(0.0, 1.0) as f32
        };
        let st_a = if dialog {
            0.0
        } else if !u.hov.0 && u.hov.1 > u.status_at && now - u.hov.1 < 100.0 {
            1.0 - ((now - u.hov.1) / 100.0) as f32
        } else {
            st_a
        };
        let rank = u.rank();
        let mode = (u
            .stats
            .as_ref()
            .is_some_and(|s| s.ranked_score > 0 || matches!(s.status.action, 2 | 12 | 8)))
        .then(|| u.mode().min(3) as usize);
        // in the list, the background is built at alpha 200 but the re-placing after it is built makes it opaque, and the mode icon's
        // alpha 70 counts twice (its colour's and its own); a dialog's fade-in takes its own alpha to 1
        let mode_a = if dialog {
            70.0 / 255.0
        } else {
            (70.0f32 / 255.0).powi(2)
        };
        if let Some(b) = self.tex.user_bg.clone() {
            sprite_tl(cv, &b, (px - 4.0 * k, py - 4.0 * k), k, bg, a)
        }
        if let Some(b) = self.tex.user_border.clone() {
            sprite_tl(cv, &b, (px - 4.0 * k, py - 4.0 * k), k, border, a)
        }
        if let Some(av) = av {
            let s = 74.0 / av.w.max(av.h).max(1) as f32 * 0.625 * k;
            let (w, h) = (av.w as f32 * s, av.h as f32 * s);
            cv.cmds.push(Cmd::Sprite {
                img: av,
                cx: (px + 23.0 * k) * r,
                cy: (py + 23.0 * k) * r,
                w: w * r,
                h: h * r,
                ang: 0.0,
                uv: [0.0, 0.0, 1.0, 1.0],
                tint: [1.0; 3],
                alpha: a,
                additive: false,
            });
        }
        if let Some(m) = mode.and_then(|m| self.tex.modes[m].clone()) {
            sprite_tl(cv, &m, (px + 176.0 * k, py), k, WHITE, mode_a * a)
        }
        // ("#rank" only once stats arrived: stable's rank text is empty until then)
        if rank != 0 && u.stats.is_some() {
            let (c, ra) = bancho::rank_colour(rank);
            self.text(
                cv,
                &format!("#{rank}"),
                36.0 * k,
                0,
                false,
                (px + 204.0 * k, py + 14.0 * k),
                (1.0, 0.0),
                c,
                ra as f32 / 255.0 * a,
                None,
            );
        }
        self.text(
            cv,
            &name,
            14.0 * k,
            0,
            true,
            (px + 48.0 * k, py - 2.0 * k),
            (0.0, 0.0),
            WHITE,
            a,
            None,
        );
        self.text(
            cv,
            &info,
            10.0 * k,
            0,
            true,
            (px + 48.0 * k, py + 12.0 * k),
            (0.0, 0.0),
            WHITE,
            a * (1.0 - st_a),
            Some(150.0 * k),
        );
        self.text(
            cv,
            &status,
            10.0 * k,
            0,
            true,
            (px + 48.0 * k, py + 12.0 * k),
            (0.0, 0.0),
            WHITE,
            a * st_a,
            Some(150.0 * k),
        );
        // stat change popups (the dialog's copy has none): ranked score (YellowGreen) and accuracy (YellowGreen up, OrangeRed down, a line
        // lower) from the middle of the info text then to 2 past its end over 1000 ms (Out), fading out over 6000 ms; the rank change,
        // 30 pt white, rising 19 off the rank over 1000 ms (Out), fading out over 4000 ms
        // shortcut: every popup follows the panel (stable moves only the newest along when the list re-places the panel)
        if dialog {
            return;
        }
        let changes = self.users.get(&id).map_or(vec![], |u| u.changes.clone());
        let h = cv.h as f32;
        for c in changes {
            let ms = c.at.elapsed().as_secs_f64() * 1000.0;
            let p = (ms / 1000.0).min(1.0) as f32;
            let out = p * (2.0 - p);
            if ms < 6000.0 {
                let w = self
                    .texts
                    .img_wrapped(&c.info_before, 10.0 * k, 0, true, h, Some(150.0 * k))
                    .map_or(0.0, |i| i.w as f32 * 480.0 / h);
                let x = px + 48.0 * k + w / 2.0 + (w / 2.0 + 2.0 * k) * out;
                let fa = a * (1.0 - ms as f32 / 6000.0);
                if let Some(t) = &c.score {
                    self.text(
                        cv,
                        t,
                        10.0 * k,
                        0,
                        true,
                        (x, py + 12.0 * k),
                        (0.0, 0.0),
                        [154, 205, 50],
                        fa,
                        None,
                    )
                }
                if let Some((t, up)) = &c.acc {
                    self.text(
                        cv,
                        &format!("\n{t}%"),
                        10.0 * k,
                        0,
                        true,
                        (x, py + 12.0 * k),
                        (0.0, 0.0),
                        if *up { [154, 205, 50] } else { [255, 69, 0] },
                        fa,
                        None,
                    )
                }
            }
            if let Some(t) = c.rank.as_ref().filter(|_| ms < 4000.0) {
                self.text(
                    cv,
                    t,
                    30.0 * k,
                    0,
                    false,
                    (px + 204.0 * k, py + (14.0 - 19.0 * out) * k),
                    (1.0, 0.0),
                    WHITE,
                    a * (1.0 - ms as f32 / 4000.0),
                    None,
                );
            }
        }
    }

    fn draw_panels(&mut self, cv: &mut Canvas, now: f64, vw: f32, a: f32) {
        let r = cv.h as f32 / 480.0;
        let (ax, ay, _, ah) = self.users_rect(vw);
        let k = Self::panel_scale(vw);
        let cols = Self::columns(vw);
        let from = cv.cmds.len();
        let first = (((self.users_scroll.pos - 200.0) / 52.0) * cols as f32).max(0.0) as usize;
        let last = ((((self.users_scroll.pos + 400.0) / 52.0) * cols as f32) as usize)
            .min(self.filtered.len());
        #[allow(clippy::unnecessary_to_owned)] // `draw_user` borrows `self` mutably
        for id in self.filtered[first.min(last)..last].to_vec() {
            let Some(p) = self.users.get(&id).map(|u| u.pos.get(now)) else {
                continue;
            };
            let (x, y) = (ax + p.0 * k, ay + (p.1 - self.users_scroll.pos) * k);
            self.draw_user(cv, id, (x, y), k, now, a, false);
            // the background inside the area's view, the area not faded out: seen
            let bh = self
                .tex
                .user_bg
                .as_ref()
                .map_or(0.0, |b| b.img.h as f32 / b.scale as f32 * 0.625 * k);
            if a >= 0.01 && y - 4.0 * k < ay + ah && y - 4.0 * k + bh > ay {
                self.seen_next.insert(id);
            }
        }
        crate::keybinds::clip_y(&mut cv.cmds[from..], ay * r, (ay + ah) * r);
        // the scrollbar thumb: fades with the area, YellowGreen while hovered
        self.users_a = a;
        self.users_thumb_drawn = None;
        if let Some((_, [x, y, w, th])) = self.users_thumb(vw) {
            let ta = self.users_thumb_vis.get(now) * a;
            {
                let r = cv.h as f32 / 480.0;
                cv.cmds.push(crate::extras::nxui::thumb(
                    [x * r, y * r, (x + w) * r, (y + th) * r],
                    r,
                    (if self.users_thumb_hov.1 {
                        YELLOW_GREEN
                    } else {
                        WHITE
                    })
                    .map(f32::from),
                    ta,
                ))
            }
            if ta > 0.001 {
                self.users_thumb_drawn = Some([x, y, w, th])
            }
        }
    }

    /// The user panel's scrollbar thumb, while the panels are taller than the view: (content height, virtual x, y, w, h). It isn't
    /// scaled with the panels (stable's thumb is immune to its manager's scale): (view w − 8, 2 + pos / range · (view − h − 4)) in
    /// the area, 6 × max(14, view / content · view − 4).
    fn users_thumb(&self, vw: f32) -> Option<(f32, [f32; 4])> {
        let (ax, ay, aw, ah) = self.users_rect(vw);
        let content = (self.filtered.len() / Self::columns(vw)) as f32 * 52.0 + 52.0;
        if content <= ah {
            return None;
        }
        let th = (ah / content * ah - 4.0).max(14.0);
        Some((
            content,
            [
                ax + aw - 8.0,
                ay + 2.0 + self.users_scroll.pos / (content - ah) * (ah - th - 4.0),
                6.0,
                th,
            ],
        ))
    }

    /// The channel list dialog (drawn with the dialogs, over everything else).
    pub fn draw_modal(&mut self, cv: &mut Canvas, now: f64) {
        let Some(l) = &self.list else { return };
        let r = cv.h as f32 / 480.0;
        let vw = cv.w as f32 / r;
        let a = match l.closing {
            Some(t) => 1.0 - ((now - t) / 120.0).clamp(0.0, 1.0) as f32,
            None => ((now - l.at) / 300.0).clamp(0.0, 1.0) as f32,
        };
        if a <= 0.0 {
            return;
        }
        let (scroll, search, hov, close_hov) =
            (l.scroll.pos, l.search.clone(), l.hov.clone(), l.close_hov);
        rect(cv, (0.0, 0.0, vw, 480.0), [0; 3], 240.0 / 255.0 * a);
        let title = self.l("ChannelListDialog_SelectAnyChannelYouWishToJoin");
        self.text(
            cv,
            &title,
            24.0,
            0,
            true,
            (2.0, 2.0),
            (0.0, 0.0),
            WHITE,
            a,
            Some(crate::width_scaled(vw) - 2.0),
        );
        let ox = (vw - 640.0) / 2.0;
        let label = self.l("Lobby_Search");
        self.text(
            cv,
            &label,
            15.0,
            0,
            true,
            (ox + 95.0, 35.0),
            (0.0, 0.0),
            WHITE,
            a,
            None,
        );
        let lx = ox + 95.0 + self.texts.width(&label, 15.0, 0, cv.h as f32) + 2.5;
        crate::collections::boxed(
            cv,
            [lx, 35.0, 100.0, 15.0 * 1.25],
            [50; 3],
            200.0 / 255.0,
            WHITE,
            2.0,
            a,
            r,
        );
        self.text(
            cv,
            &search,
            15.0,
            1,
            false,
            (lx, 35.0),
            (0.0, 0.0),
            WHITE,
            a,
            None,
        );
        let from = cv.cmds.len();
        for (n, i) in self.list_rows().into_iter().enumerate() {
            let y = 60.0 + n as f32 * 33.0 - scroll;
            if y + 30.0 < 60.0 || y > 381.0 {
                continue;
            }
            let c = &self.channels[i];
            let (name, joined) = (c.name.clone(), c.joined);
            let topic = self
                .l("ChannelListDialog_TopicAndUserCount")
                .replace(
                    "{0}",
                    &if c.topic.is_empty() {
                        self.l("ChannelListDialog_NoDescriptionAvailable")
                    } else {
                        c.topic.clone()
                    },
                )
                .replace("{1}", &c.users.to_string());
            let on = hov.as_deref() == Some(name.as_str());
            let col = if joined { SKIN_MAIN } else { SKIN_SECONDARY };
            crate::collections::boxed(
                cv,
                [ox + 95.0, y, 445.0, 30.0],
                if on { darken(WHITE, 4.0) } else { [0; 3] },
                a,
                WHITE,
                2.0,
                a,
                r,
            );
            self.text(
                cv,
                &name,
                12.0,
                on as u8,
                true,
                (ox + 105.0, y + 8.0),
                (0.0, 0.0),
                col,
                a,
                None,
            );
            self.text(
                cv,
                &topic,
                12.0,
                0,
                true,
                (ox + 195.0, y + 8.0),
                (0.0, 0.0),
                WHITE,
                a,
                Some(345.0),
            );
        }
        crate::keybinds::clip_y(&mut cv.cmds[from..], 60.0 * r, 381.0 * r);
        if let Some(caps) = self.tex.caps.clone() {
            let bx = crate::half_width_scaled(vw) - 230.0;
            let tint = crate::dialog::button_tint(SKIN_MAIN, close_hov, f64::MIN, now);
            crate::dialog::draw_button(cv, &caps, bx, 400.0, tint, a, r);
            let t = format!("1. {}", self.l("General_Close"));
            self.text(
                cv,
                &t,
                14.0 * 40.0 / 18.0,
                3,
                true,
                (vw / 2.0, 420.0),
                (0.5, 0.5),
                WHITE,
                a,
                None,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn now_playing_lines() {
        let l = NowPlaying::listening("Ar", "Ti", "f.osu", (0, 0));
        assert_eq!(l.line("https://w"), "/me is listening to Ar - Ti");
        let p = NowPlaying::listening("", "Ti", "f.osu", (7, 3)).playing(
            "Hard",
            3,
            64 | 512 | 8 | 32 | 16384,
            Some(7),
            true,
        );
        assert_eq!(p.line("https://w"), "/me is watching [https://w/beatmapsets/3#/7 Ti [Hard]] <osu!mania> +Hidden +Perfect +Nightcore |7K|");
        assert_eq!(
            NowPlaying::listening("", "", "f.osu", (0, 5)).line("w"),
            "/me is listening to [w/beatmapsets/5 f.osu]"
        );
    }

    use super::*;

    #[test]
    fn users_found_by_name_like_stable() {
        let (mut c, _) = chat();
        c.presence(
            Presence {
                user_id: 7,
                name: "Some_Player".into(),
                country: 3,
                is_osu: true,
                ..Default::default()
            },
            &Cfg::default(),
            0.0,
        );
        assert_eq!(
            c.user_named("some_player").map(|u| (u.0, u.1)),
            Some((7, Some(3)))
        );
        // a replay's name with spaces finds the underscored user
        assert_eq!(c.user_named("Some Player").map(|u| u.0), Some(7));
        assert!(c.user_named("nobody").is_none());
    }

    #[test]
    fn stat_popups_only_for_panels_seen_last_frame() {
        let (mut c, mut cfg) = chat();
        let cfgp = Cfg::default();
        c.presence(
            Presence {
                user_id: 5,
                name: "a".into(),
                is_osu: true,
                rank: 9,
                ..Default::default()
            },
            &cfgp,
            0.0,
        );
        let st = |rank: i32, score: i64, mode: u8| Stats {
            user_id: 5,
            rank,
            ranked_score: score,
            status: bancho::Status {
                mode,
                ..Default::default()
            },
            ..Default::default()
        };
        let seen = |c: &mut Chat, cfg: &mut Cfg| {
            c.seen_next.insert(5);
            c.update(0.0, &input(Keys::default()), cfg);
        };
        // the first stats: none, even on screen
        seen(&mut c, &mut cfg);
        c.stats(st(9, 100, 0), 0.0);
        assert!(c.users[&5].changes.is_empty());
        // not on screen last frame: none
        c.update(0.0, &input(Keys::default()), &mut cfg);
        c.stats(st(8, 200, 0), 0.0);
        assert!(c.users[&5].changes.is_empty());
        // on screen: rank counted from the last rank (stats 8 then presence 6), score diff
        c.presence(
            Presence {
                user_id: 5,
                name: "a".into(),
                is_osu: true,
                rank: 6,
                ..Default::default()
            },
            &cfgp,
            0.0,
        );
        seen(&mut c, &mut cfg);
        c.stats(st(7, 250, 0), 0.0);
        let ch = &c.users[&5].changes[0];
        assert_eq!(
            (ch.rank.as_deref(), ch.score.as_deref()),
            (Some("-1"), Some("+50"))
        );
        // a play mode change: none
        seen(&mut c, &mut cfg);
        c.stats(st(3, 900, 1), 0.0);
        assert_eq!(c.users[&5].changes.len(), 1);
    }

    fn chat() -> (Chat, Cfg) {
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &[],
            hires: false,
        };
        let mut cfg = Cfg::default();
        cfg.set("Username", "me".into());
        (
            Chat::new(&skin, &[], HashMap::new(), &cfg, &std::env::temp_dir()),
            cfg,
        )
    }

    /// stable's user log: BanchoBot's line in a local #userlog channel.
    #[test]
    fn user_log_goes_to_userlog() {
        let (mut c, mut cfg) = chat();
        c.user_log(
            "You've played 50 times since osu! has been started.",
            &mut cfg,
            0.0,
        );
        let k = c.find("#userlog").unwrap();
        assert!(c.channels[k].virt);
        assert_eq!(
            c.channels[k].buffer.last().map(|m| m.content.as_str()),
            Some("You've played 50 times since osu! has been started.")
        );
    }

    /// Your profile dialog shows your avatar even when it reached the user panel before your entry was in the list.
    #[test]
    fn own_profile_panel_shows_the_avatar() {
        let (mut c, _) = chat();
        let id = 424_242;
        c.users.insert(id, OnlineUser::new(id));
        let img = Arc::new(Image {
            w: 2,
            h: 2,
            rgba: vec![255; 16],
        });
        bancho::update_me(|m| {
            *m = Some(bancho::Me {
                id,
                avatar: Some(img.clone()),
                ..Default::default()
            })
        });
        let mut cv = Canvas::new(1280, 720, 0);
        c.draw_profile_panel(&mut cv, id, 0.0, 1.0);
        bancho::update_me(|m| *m = None);
        assert!(cv
            .cmds
            .iter()
            .any(|x| matches!(x, Cmd::Sprite { img: i, .. } if Arc::ptr_eq(i, &img))));
    }

    fn input(keys: Keys) -> In<'static> {
        In {
            mouse: (-1.0, -1.0),
            buttons: 0,
            wheel: 0.0,
            edits: &[],
            keys,
            size: (1280, 720),
            connected: true,
            logged_in: true,
            me: "me",
            me_id: 1,
            screen: Screen::Menu { idle: false },
            dialog: false,
            options_open: false,
            active: true,
            idle_ms: 0.0,
            mouse_taken: false,
        }
    }

    /// AutoChatHide: an open chat hides when play starts, comes back in a break and hides again after it; with the option off it stays.
    #[test]
    fn auto_chat_hide_follows_breaks() {
        for on in [true, false] {
            let (mut c, mut cfg) = chat();
            cfg.set("AutoChatHide", if on { "1" } else { "0" }.into());
            let mut t = 0.0;
            let mut step = |c: &mut Chat, cfg: &mut Cfg, playing: bool, toggle: bool| {
                let mut i = input(Keys {
                    toggle,
                    ..Keys::default()
                });
                i.screen = Screen::Play {
                    playing,
                    paused: false,
                    skippable: false,
                    watching: false,
                    cinema: false,
                };
                t += 16.0;
                c.update(t, &i, cfg);
            };
            step(&mut c, &mut cfg, false, true);
            for playing in [true, false, true, false, true] {
                for _ in 0..30 {
                    step(&mut c, &mut cfg, playing, false)
                }
                assert_eq!(
                    c.visible(),
                    !on || !playing,
                    "auto hide {on}, playing {playing}"
                );
            }
        }
    }

    fn msg(sender: &str, text: &str, target: &str, id: i32) -> Incoming {
        Incoming::Message(ChatMessage {
            sender: sender.into(),
            text: text.into(),
            target: target.into(),
            sender_id: id,
        })
    }

    /// A sent line scrolls the view down to it and no further, also with fewer lines than fill the area (the range's top follows
    /// only once the view got there).
    #[test]
    fn a_new_line_scrolls_to_it_without_overshooting() {
        for n in [3, 10, 30] {
            let (mut c, mut cfg) = chat();
            for k in 0..n {
                c.incoming(msg("peppy", &format!("line {k}"), "#osu", 2), 0.0, 0.0);
            }
            let i = input(Keys::default());
            let mut t = 0.0;
            for _ in 0..400 {
                t += 16.0;
                c.update(t, &i, &mut cfg);
            }
            let a = c.active_name();
            c.send_message("hello", &a, true, &mut cfg, t, true);
            let mut peak = f32::MIN;
            for _ in 0..200 {
                t += 16.0;
                c.update(t, &i, &mut cfg);
                peak = peak.max(c.clamp + c.scroll.pos)
            }
            let bottom = c.content - 131.0;
            assert!(
                peak <= bottom + 0.01 && c.clamp + c.scroll.pos > bottom - 0.01,
                "{n} lines: peak {peak}, bottom {bottom}"
            );
        }
    }

    /// The bottom buttons' colours follow stable's hover effects.
    #[test]
    fn button_colours_like_stable() {
        let (mut c, mut cfg) = chat();
        let i = input(Keys::default());
        let tint = |c: &Chat, k: usize, t: f64| c.btn_tint[k].get(t);
        // the online users button before the chat first opened: grey, hovered pink, left white
        assert_eq!(tint(&c, 1, 0.0), GRAY);
        c.btn_hover(1, true, 0.0);
        assert_eq!(tint(&c, 1, 100.0), PINK);
        c.btn_hover(1, false, 100.0);
        assert_eq!(tint(&c, 1, 200.0), WHITE);
        // the chat opens: grey again; the users panel open: white, and hovering keeps it white
        c.set_vis(1, &i, 300.0, &mut Frame::default());
        assert_eq!(tint(&c, 1, 400.0), GRAY);
        c.btn_hover(1, true, 400.0);
        c.set_vis(2, &i, 450.0, &mut Frame::default());
        assert_eq!(tint(&c, 1, 600.0), WHITE);
        // closing it while hovered: grey, not pink, until the next hover
        c.set_vis(1, &i, 600.0, &mut Frame::default());
        assert_eq!(tint(&c, 1, 700.0), GRAY);
        // the ticker turned on while hovered: white (its effect stays white)
        c.btn_hover(3, true, 700.0);
        assert_eq!(tint(&c, 3, 800.0), PINK);
        cfg.set("Ticker", "1".into());
        c.update(800.0, &i, &mut cfg);
        assert_eq!(tint(&c, 3, 900.0), WHITE);
    }

    #[test]
    fn channels_join_and_messages_arrive() {
        let (mut c, mut cfg) = chat();
        assert_eq!(
            c.tabs.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(),
            ["#osu"]
        );
        c.incoming(
            Incoming::ChannelAvailable {
                name: "#lobby".into(),
                topic: "Multiplayer".into(),
                users: 3,
                joined: true,
            },
            0.0,
            0.0,
        );
        c.incoming(
            msg("peppy", "hello [https://osu.ppy.sh/b/1 a map]", "#osu", 2),
            0.0,
            0.0,
        );
        c.incoming(msg("peppy", "second", "#osu", 2), 0.0, 0.0);
        let i = input(Keys::default());
        c.update(10.0, &i, &mut cfg);
        // one message per update: the channel and the first message are in, the second waits
        assert_eq!(c.tabs.len(), 2);
        let osu = &c.channels[c.find("#osu").unwrap()];
        assert_eq!(osu.buffer.len(), 1);
        let m = &osu.buffer[0];
        assert!(
            m.name.ends_with(" peppy:") && m.content == "hello a map",
            "{m:?}"
        );
        assert_eq!(
            (m.colour, m.links[0].url.as_str()),
            ([255, 240, 154], "https://osu.ppy.sh/b/1")
        );
        c.update(20.0, &i, &mut cfg);
        assert_eq!(c.channels[c.find("#osu").unwrap()].buffer.len(), 2);
        // a private message opens a tab and, with the chat hidden, a notification
        c.incoming(msg("friend", "hi me", "me", 3), 0.0, 20.0);
        let f = c.update(30.0, &i, &mut cfg);
        assert!(c.tabs.iter().any(|t| t.name == "friend"));
        assert!(f
            .out
            .iter()
            .any(|o| matches!(o, Out::Notify { click: Some(k), .. } if k == "chat:3")));
        // the user's name highlights a channel message: copied to #highlight
        c.incoming(msg("x", "hey me!", "#osu", 4), 0.0, 30.0);
        c.update(40.0, &i, &mut cfg);
        c.update(50.0, &i, &mut cfg);
        let hl = c.find("#highlight").map(|k| c.channels[k].buffer.len());
        assert_eq!(hl, Some(1));
        assert_eq!(
            c.channels[c.find("#osu").unwrap()]
                .buffer
                .last()
                .unwrap()
                .colour,
            YELLOW_GREEN
        );
    }

    #[test]
    fn typing_sends_and_commands_run() {
        let (mut c, mut cfg) = chat();
        // F8 shows the chat (signed in, connected)
        let f = c.update(
            0.0,
            &input(Keys {
                toggle: true,
                ..Default::default()
            }),
            &mut cfg,
        );
        assert!(c.visible() && f.sounds.contains(&"select-expand") && f.keys_taken);
        c.text = "hello".into();
        let f = c.update(
            16.0,
            &input(Keys {
                enter: true,
                ..Default::default()
            }),
            &mut cfg,
        );
        assert!(c.text.is_empty() && f.sounds.contains(&"key-confirm"));
        assert!(f
            .out
            .iter()
            .any(|o| matches!(o, Out::Packet(id, _) if *id == out::SEND_MESSAGE)));
        assert!(c.channels[0]
            .buffer
            .iter()
            .any(|m| m.content == "hello" && m.colour == WHITE));
        c.text = "/join #taiko".into();
        let f = c.update(
            32.0,
            &input(Keys {
                enter: true,
                ..Default::default()
            }),
            &mut cfg,
        );
        assert!(f.out.iter().any(|o| matches!(o, Out::Packet(id, p) if *id == out::CHANNEL_JOIN && p.windows(6).any(|w| w == b"#taiko"))));
        assert_eq!(c.active_name(), "#taiko");
        c.text = "/help".into();
        c.update(
            48.0,
            &input(Keys {
                enter: true,
                ..Default::default()
            }),
            &mut cfg,
        );
        assert!(c.channels[c.active].buffer.len() > 15);
        // history: Up brings the last line back
        c.update(
            64.0,
            &input(Keys {
                up: true,
                ..Default::default()
            }),
            &mut cfg,
        );
        assert_eq!(c.text, "/help");
        // Esc hides; F8 brings the last state back
        c.update(
            80.0,
            &input(Keys {
                escape: true,
                ..Default::default()
            }),
            &mut cfg,
        );
        assert!(!c.visible());
        // without a sign-in the chat asks for one
        let mut i = input(Keys {
            toggle: true,
            ..Default::default()
        });
        i.logged_in = false;
        let f = c.update(96.0, &i, &mut cfg);
        assert!(!c.visible() && f.out.contains(&Out::ShowLogin));
    }

    #[test]
    fn invites_and_match_links() {
        let (mut c, mut cfg) = chat();
        c.incoming(Incoming::PresenceIds(vec![5]), 0.0, 0.0);
        c.update(
            0.0,
            &input(Keys {
                toggle: true,
                ..Default::default()
            }),
            &mut cfg,
        );
        c.presence(
            Presence {
                user_id: 5,
                name: "five".into(),
                is_osu: true,
                ..Default::default()
            },
            &cfg,
            0.0,
        );
        let send = |c: &mut Chat, cfg: &mut Cfg, t: &str| {
            c.text = t.into();
            c.update(
                16.0,
                &input(Keys {
                    enter: true,
                    ..Default::default()
                }),
                cfg,
            )
        };
        // outside a match nothing goes; in one, 87 with the user id and a yellow-green line
        assert!(!send(&mut c, &mut cfg, "/invite five")
            .out
            .iter()
            .any(|o| matches!(o, Out::Packet(id, _) if *id == crate::multi::out::INVITE)));
        c.in_match = true;
        let f = send(&mut c, &mut cfg, "/invite five");
        assert!(f.out.contains(&Out::Packet(
            crate::multi::out::INVITE,
            5i32.to_le_bytes().to_vec()
        )));
        assert!(c.channels[c.active]
            .buffer
            .iter()
            .any(|m| m.colour == YELLOW_GREEN));
        // osu://mp/<id>/<password> and an invite's osump://<id>/<password> join
        let mut f = Frame::default();
        c.handle_link("osu://mp/12/pw", &mut cfg, 0.0, &mut f);
        c.handle_link("osump://13/", &mut cfg, 0.0, &mut f);
        assert_eq!(
            f.out,
            vec![
                Out::JoinGame("12".into(), "pw".into()),
                Out::JoinGame("13".into(), String::new())
            ]
        );
    }

    #[test]
    fn users_come_and_go() {
        let (mut c, mut cfg) = chat();
        let p = |id: i32, name: &str| Presence {
            user_id: id,
            name: name.into(),
            is_osu: true,
            rank: id,
            ..Default::default()
        };
        c.incoming(Incoming::Friends(vec![7]), 0.0, 0.0);
        c.incoming(Incoming::PresenceIds(vec![5, 7]), 0.0, 0.0);
        c.update(0.0, &input(Keys::default()), &mut cfg);
        c.presence(p(5, "five"), &cfg, 100.0);
        c.presence(p(7, "seven"), &cfg, 100.0);
        assert_eq!(c.users.len(), 2);
        // a friend coming online is announced a second later
        let f = c.update(1500.0, &input(Keys::default()), &mut cfg);
        assert!(f
            .out
            .iter()
            .any(|o| matches!(o, Out::Notify { click: Some(k), .. } if k == "pm:seven")));
        // a lone name not in the user list (here: dropped before the alert) opens the friends list
        c.alerts.0.push("ghost".into());
        c.alerts.2 = 1500.0;
        let f2 = c.update(2600.0, &input(Keys::default()), &mut cfg);
        assert!(f2
            .out
            .iter()
            .any(|o| matches!(o, Out::Notify { click: Some(k), .. } if k == "friends")));
        // F9: the panel sorts by rank and asks for stats of the panels in view
        let f = c.update(
            1600.0,
            &input(Keys {
                extended: true,
                ..Default::default()
            }),
            &mut cfg,
        );
        assert!(c.extended());
        let _ = f;
        let f = c.update(2100.0, &input(Keys::default()), &mut cfg);
        assert_eq!(c.filtered, vec![5, 7]);
        assert!(f
            .out
            .iter()
            .any(|o| matches!(o, Out::Packet(id, _) if *id == out::USER_STATS_REQUEST)));
        assert!(f.out.iter().any(|o| matches!(o, Out::Packet(id, p) if *id == out::RECEIVE_UPDATES && p == &1i32.to_le_bytes())));
        c.incoming(Incoming::UserQuit(7, 0), 0.0, 2100.0);
        c.update(2200.0, &input(Keys::default()), &mut cfg);
        assert!(!c.users.contains_key(&7));
    }

    /// The user panel's scrollbar thumb: hovered as last drawn, over the panel under it (depth 1.1 against 0.92 + index · 0.0001)
    /// unless that panel was built past index 1800; a press on it drags the thumb.
    #[test]
    fn users_panel_thumb_hover_and_drag() {
        let (mut c, mut cfg) = chat();
        let ids: Vec<i32> = (2..60).collect();
        c.incoming(Incoming::PresenceIds(ids.clone()), 0.0, 0.0);
        c.update(0.0, &input(Keys::default()), &mut cfg);
        for &id in &ids {
            c.presence(
                Presence {
                    user_id: id,
                    name: format!("u{id}"),
                    is_osu: true,
                    rank: id,
                    ..Default::default()
                },
                &cfg,
                100.0,
            )
        }
        c.update(
            1600.0,
            &input(Keys {
                extended: true,
                ..Default::default()
            }),
            &mut cfg,
        );
        let vw = 1280.0 / 1.5;
        let mut t = 2100.0;
        let mut frame = |c: &mut Chat, cfg: &mut Cfg, m: (f32, f32), buttons: i32| {
            c.update(
                t,
                &In {
                    mouse: (m.0 * 1.5, m.1 * 1.5),
                    buttons,
                    ..input(Keys::default())
                },
                cfg,
            );
            c.draw(&mut Canvas::new(1280, 720, 0), t, cfg);
            t += 16.0;
        };
        frame(&mut c, &mut cfg, (-1.0, -1.0), 0);
        // every user passing the filter has a panel built at its filtered index, on screen or not
        assert!(
            c.filtered.len() > 40
                && c.filtered
                    .iter()
                    .enumerate()
                    .all(|(n, id)| c.users[id].built_at == Some(n))
        );
        // the thumb fades in with the mouse over the area, then is hovered where it was drawn: the panel under it isn't
        let (_, [x, y, _, th]) = c.users_thumb(vw).expect("the panels overflow the view");
        let m = (x + 1.0, y + th / 2.0);
        for _ in 0..10 {
            frame(&mut c, &mut cfg, m, 0)
        }
        assert!(c.users_thumb_hov.1, "thumb not hovered");
        assert!(
            c.users.values().all(|u| !u.hov.0),
            "a panel kept the hover under the thumb"
        );
        // a panel built past index 1800 is deeper than the thumb: it takes the hover
        for u in c.users.values_mut() {
            u.built_at = Some(2000)
        }
        frame(&mut c, &mut cfg, m, 0);
        assert!(
            !c.users_thumb_hov.1 && c.users.values().any(|u| u.hov.0),
            "the deep panel lost the hover"
        );
        for u in c.users.values_mut() {
            u.built_at = Some(0)
        }
        frame(&mut c, &mut cfg, m, 0);
        frame(&mut c, &mut cfg, m, 0);
        // a press on it drags the thumb: the content moves by range / track per unit
        let (content, ah) = (c.users_thumb(vw).unwrap().0, c.users_rect(vw).3);
        let p0 = c.users_scroll.pos;
        frame(&mut c, &mut cfg, m, 1);
        frame(&mut c, &mut cfg, (m.0, m.1 + 1.0), 1);
        frame(&mut c, &mut cfg, (m.0, m.1 + 21.0), 1);
        let want = (p0 + 20.0 * (content - ah) / (ah - th - 4.0)).min(c.users_scroll.max);
        assert!(
            (c.users_scroll.pos - want).abs() < 1e-2,
            "thumb drag: {} -> {}, want {want}",
            p0,
            c.users_scroll.pos
        );
    }

    /// A press on a link drags the messages; the link opens only if the release is within 10 units of the press.
    #[test]
    fn dragging_on_a_link_scrolls() {
        let (mut c, mut cfg) = chat();
        c.incoming(Incoming::ChannelJoined("#osu".into()), 0.0, 0.0);
        c.update(0.0, &input(Keys::default()), &mut cfg);
        for _ in 0..40 {
            c.incoming(
                msg("bob", "see https://osu.ppy.sh/ now", "#osu", 5),
                0.0,
                100.0,
            )
        }
        c.update(
            1600.0,
            &input(Keys {
                toggle: true,
                ..Default::default()
            }),
            &mut cfg,
        );
        let mut t = 3000.0;
        let mut frame = |c: &mut Chat, cfg: &mut Cfg, m: (f32, f32), buttons: i32| {
            t += 16.0;
            c.update(
                t,
                &In {
                    mouse: (m.0 * 1.5, m.1 * 1.5),
                    buttons,
                    ..input(Keys::default())
                },
                cfg,
            )
        };
        for _ in 0..60 {
            frame(&mut c, &mut cfg, (-1.0, -1.0), 0);
        }
        assert!(c.scroll.max > 100.0, "nothing to scroll: {}", c.scroll.max);
        let ay = c.area_y(4000.0);
        let m = (0..600)
            .map(|x| (x as f32, ay + 40.0))
            .find(|&m| c.line_at(m, ay).is_some_and(|(_, l)| l != usize::MAX))
            .expect("a link on screen");
        let opened = |f: &Frame| !f.out.is_empty();
        let p0 = c.scroll.pos;
        for (dy, b) in [(0.0, 0), (0.0, 1), (1.0, 1), (31.0, 1)] {
            assert!(!opened(&frame(&mut c, &mut cfg, (m.0, m.1 + dy), b)))
        }
        assert!(
            (c.scroll.pos - (p0 - 30.0)).abs() < 1e-2,
            "{p0} -> {}",
            c.scroll.pos
        );
        assert!(
            !opened(&frame(&mut c, &mut cfg, (m.0, m.1 + 31.0), 0)),
            "a drag opened the link"
        );
        for _ in 0..200 {
            frame(&mut c, &mut cfg, (-1.0, -1.0), 0);
        }
        let m = (0..60)
            .map(|y| (m.0, ay + 30.0 + y as f32))
            .find(|&m| c.line_at(m, ay).is_some_and(|(_, l)| l != usize::MAX))
            .expect("a link on screen");
        frame(&mut c, &mut cfg, m, 1);
        assert!(
            opened(&frame(&mut c, &mut cfg, (m.0, m.1 + 6.0), 0)),
            "a click didn't open the link"
        );
    }

    #[test]
    fn highlights_match_whole_words() {
        assert!(highlight_in("me", "hey me!"));
        assert!(!highlight_in("me", "meme"));
        assert!(highlight_in("Peppy", "hi peppy"));
        assert!(!highlight_in("", "x"));
    }
}
