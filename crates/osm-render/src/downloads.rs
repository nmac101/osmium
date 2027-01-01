//! The osu!direct downloads panel at the right edge (stable's OsuDirect component). Field 8 units: x counts from the right edge
//! (a TopLeft sprite at x has its left edge at W − x·ratio), y from the top.
//! - (0,0,0,180) background 120 × (list height + 20) at x 2 (2 units peek in), "osu!direct" 14 bold YellowGreen at (x, 50) and "panel"
//!   12 bold white at (x − 40, 58). Shown ("select-expand"): everything moves +118 (400 ms out) so the panel's left edge is 120 in; hidden: back (400 ms
//!   out once anything was listed, else at once; never within 800 ms of the last show).
//! - It only exists while downloads are listed (or in osu!direct / with a beatmap dialog up): then shown while the mouse is over the
//!   background or past the window's right edge; a new download shows it for 2.8 s. Not drawn while playing.
//! - List (pScrollableArea at (panel left + 1, 70), 120 × 250; osu!direct: H − 70 high), rows 20 apart moving 500 ms (out):
//!   (40,40,40,150) 120 × 18 (hover (60,60,60,180) over 10 ms; click asks to cancel), progress (0,0,0,150) and (0,78,192) bars at (5, 10)
//!   110 × 5 (their hover fade never runs: they take no input), "waiting..." / "initialising" / "45.3%" 9 at
//!   (5, 8) (with progress: at the bar's end, max 88, 2 up), the title 9 at (5, 0).
//! - A finished download fades out (300 ms) in place while the panel is open, else its row flies in from the right edge
//!   (every sprite at x 2 → 120 over 800 ms out, y + 70) fading out over 2500 ms.
//! - The beatmap dialog (`respond`, from a result row): the background flashes grey (500 ms); at the panel's x, from y 74: artist 12 bold
//!   Orchid, title 12 bold, "by <creator>" 12, the large thumbnail (`thumb/<set>l.jpg`, 0.7, centred 60 in at y 160, alpha 0 until it
//!   loads), then 120-wide pButtons 2 apart: Go to map (SkyBlue, maps you have), Download / Cancel DL (Bisque), DL NoVideo (BlueViolet,
//!   with video and not downloading), Cancel (Gray), View Thread (YellowGreen), View Listing (OrangeRed); 25 high (not owned and
//!   downloading or no video), 16.25 (owned, video, not downloading), else 20. Everything fades in over 100 ms; the list hides meanwhile.
//!   The preview (`preview/<set>.mp3`) plays while it is up; the thumbnail then fades to 1 over 400 ms and pops to ×1.2 (600 ms elastic),
//!   without a preview to 0.6 over 5 s and ×1.2 over 20 s.
use crate::dialog::{button_caps, button_tint, draw_button_sized, prog, shadowed};
use crate::direct::OnlineMap;
use crate::draw::{Canvas, Cmd};
use crate::options::{Drag, Scroll};
use crate::select::wrapped_text;
use crate::skinned::ease_out;
use crate::skinned::Sp;
use osm_assets::{Image, Resources, SkinLookup};
use std::{collections::HashMap, sync::Arc};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
    Waiting,
    Starting,
    Downloading,
    Done,
    /// osmium's Import tab: a set being copied in (no bars, "importing...")
    Importing,
}

/// One listed download: `progress` once bytes arrive (0..1).
#[derive(Clone, Debug)]
pub struct Item {
    pub id: u64,
    pub title: String,
    pub status: Status,
    pub progress: Option<f64>,
}

/// One frame's input. `mouse` window px; `in_direct`: the osu!direct screen is up; `responding`: its beatmap dialog is up;
/// `playing`: stable's active play; `quiet`: playing with popups during gameplay off.
pub struct In<'a> {
    pub items: &'a [Item],
    pub mouse: (f32, f32),
    pub pressed: bool,
    pub released: bool,
    pub wheel: f32,
    pub size: (usize, usize),
    pub in_direct: bool,
    pub responding: bool,
    pub playing: bool,
    pub quiet: bool,
}

/// A row: its item, slot y in the list (from, to, move start), hover (on, since, bg colour then)
struct Row {
    item: Item,
    y: (f32, f32, f64),
    hov: (bool, f64, [f32; 4]),
}

/// A finished row's last look: pane y (or screen y for a fly-out), start, fly-out (else fades in place)
struct Gone {
    item: Item,
    y: f32,
    t0: f64,
    fly: bool,
    bg: [f32; 4],
}

const BG: [f32; 4] = [40.0, 40.0, 40.0, 150.0];
/// the Import tab's stacked sets: one per 40 units (three 12-unit lines + 4)
const STACK_STEP: f32 = 40.0;
/// the dialog's text block's y (its artist line) and how long a stacked set takes to move / a replaced dialog to collapse (ms)
const DIALOG_Y: f32 = 74.0;
const STACK_MOVE: f64 = 300.0;
/// With sets stacked under an import dialog its Import ("Import all": every ticked set) is pinned at the top of the list area, out of the
/// scrolling column, which starts this much lower (a 20-high button + 2); it slides there (and back) over `STACK_MOVE` ms, ease out,
/// the buttons under it closing up meanwhile
const PIN_H: f32 = 22.0;
/// where the dialog's buttons start (under its text and image)
const BUTTONS_Y: f32 = 50.0 + 24.0 + 12.0 + 12.0 + 14.0 + 100.0;

#[path = "extras/downloads.rs"]
mod extras;
pub(crate) use extras::marquee_image;
#[cfg(test)]
use extras::marquee_offset;
/// A stacked set's y now: from → to since t0 over `STACK_MOVE` ms, ease out.
fn move_y((from, to, t0): (f32, f32, f64), now: f64) -> f32 {
    from + (to - from) * ease_out(prog(now, t0, STACK_MOVE))
}
/// The width the dialog's text lines get before they scroll: the panel's 120 less a margin, or what is left before the screen edge
/// when the dialog opened while the panel was still sliding in (it keeps that x, as stable's).
fn text_w(dialog_x: f32) -> f32 {
    (dialog_x - 4.0).clamp(0.0, 116.0)
}

/// A gradient-edged view's alpha at screen x (px) for a view [l, r] with `edge` px fading at each side.
fn edge_alpha(x: f32, l: f32, r: f32, edge: f32) -> f32 {
    ((x - l) / edge).clamp(0.0, 1.0) * ((r - x) / edge).clamp(0.0, 1.0)
}
const BG_HOVER: [f32; 4] = [60.0, 60.0, 60.0, 180.0];

/// What the panel asks its host to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// a download's row was clicked: ask to cancel it
    Abort(u64),
    /// the dialog's buttons
    /// (mapset, difficulty or 0)
    GoTo(u32, u32),
    Download(OnlineMap, bool),
    Url(String),
    /// the Import button of an osu!(stable) set (`respond_import`; `server_file` is its folder)
    Import(OnlineMap),
    /// the dialog closed: stop its preview
    Closed,
}

/// A dialog button: label, colour, y, height, what it does
#[derive(Clone)]
enum Do {
    GoTo,
    Download(bool),
    Cancel,
    Url(String),
    Import,
}

/// The beatmap dialog: its map, x and buttons (+ hover / flash / pressed), thumbnail (image, alpha (from, to, start, ms), scale
/// (from, to, start, ms, elastic)), shown at
struct Response {
    /// `pick`: an Import tab set's panel id (its Cancel also asks to untick it)
    pick: Option<u64>,
    map: OnlineMap,
    x: f32,
    /// it came up before the panel was shown: it slides in with it (`show` moves every sprite, the dialog's too)
    slide: bool,
    at: f64,
    buttons: Vec<(String, [u8; 3], f32, f32, Do)>,
    hov: Vec<(bool, f64)>,
    flash: Vec<f64>,
    press: Option<usize>,
    thumb: Option<Arc<Image>>,
    ta: (f32, f32, f64, f64),
    ts: (f32, f32, f64, f64, bool),
    /// an Import tab dialog unfolding (the reverse of a collapse): coming back out of the stack (its newer tick was unticked), or replacing
    /// a collapsing one (at the dialog's place); its text's on-screen y then and since: the text moves up from there while the image and
    /// buttons unfold under it over `STACK_MOVE` ms
    expand: Option<(f32, f64)>,
    /// its Import is pinned at the list's top (`PIN_H`); it already was for the dialog this one replaced (no fade in then)
    pinned: bool,
    pin_kept: bool,
}

pub struct Panel {
    fonts: [Option<fontdue::Font>; 3],
    text: HashMap<(String, u32, u8), Arc<Image>>,
    /// panel x (field 8): from, to, start, duration (ease out)
    x: (f32, f32, f64, f64),
    visible: bool,
    last_show: f64,
    delay_close: bool,
    blank: bool,
    must_hide: bool,
    always: bool,
    list_h: f32,
    /// the list's pScrollableArea: position / speed, drag-scroll, button held, the scrollbar thumb's alpha (shown), last update
    rows: Vec<Row>,
    gone: Vec<Gone>,
    scroll: Scroll,
    drag: Drag,
    held: bool,
    thumb_a: (f32, f32, f64),
    thumb_shown: bool,
    last_t: f64,
    /// the Import tab's earlier ticked sets under its dialog (newest first): (panel id, map)
    stack: Vec<(u64, OnlineMap)>,
    /// each stacked set's unscrolled y (from, to, since; ease out over `STACK_MOVE` ms)
    stack_y: HashMap<u64, (f32, f32, f64)>,
    /// entries that just left the stack (on-screen y, since): the next dialog unfolds from there; the thumbnail (and its alpha, scale)
    /// each stacked set had as a dialog, given back when it unfolds
    left: HashMap<u64, (f32, f64)>,
    thumbs: HashMap<u64, (Arc<Image>, f32, f32)>,
    /// the pinned Import's slide: from, to (0 in the dialog, 1 at the list's top), since
    pin: (f32, f32, f64),
    /// the closed dialog fading out (since); `Some(id)`: an import dialog replaced by a newer tick, which collapses into the list's top
    /// entry instead (its text becomes that entry)
    caps: Option<(Sp, Sp, Sp)>,
    response: Option<Response>,
    gone_response: Option<(Response, f64, Option<u64>)>,
    flash_at: f64,
    events: Vec<Event>,
    sounds: Vec<&'static str>,
}

impl Panel {
    pub fn new(skin: &SkinLookup, res: &[&Resources]) -> Self {
        let font = |n: &str| {
            res.iter()
                .find_map(|r| r.bytes(n))
                .and_then(|b| fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok())
        };
        Self {
            fonts: [font("Aller"), font("Aller_Bd"), font("Aller_Lt")],
            text: HashMap::new(),
            x: (2.0, 2.0, 0.0, 0.0),
            visible: false,
            last_show: f64::MIN,
            delay_close: false,
            blank: false,
            must_hide: true,
            always: false,
            list_h: 250.0,
            rows: vec![],
            gone: vec![],
            stack: vec![],
            stack_y: HashMap::new(),
            left: HashMap::new(),
            thumbs: HashMap::new(),
            pin: (0.0, 0.0, 0.0),
            scroll: Scroll {
                pos: 0.0,
                vel: 0.0,
                decay: -0.98,
                max: 0.0,
            },
            drag: Drag::default(),
            held: false,
            thumb_a: (0.0, 0.0, f64::MIN),
            thumb_shown: false,
            last_t: f64::NAN,
            caps: button_caps(&SkinLookup {
                beatmap_dir: None,
                skin_dir: None,
                builtin: skin.builtin,
                hires: skin.hires,
            }),
            response: None,
            gone_response: None,
            flash_at: f64::MIN,
            events: vec![],
            sounds: vec![],
        }
    }

    /// The set the dialog shows.
    pub fn responding(&self) -> Option<u32> {
        self.response.as_ref().map(|r| r.map.set_id)
    }
    pub fn take_events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.events)
    }
    /// the dialog buttons' sounds: hover "click-short", click "click-short-confirm"
    pub fn take_sounds(&mut self) -> Vec<&'static str> {
        std::mem::take(&mut self.sounds)
    }

    /// `ShowResponseDialog`: `exists` = in the library, `attached` = being downloaded.
    pub fn respond(&mut self, now: f64, map: OnlineMap, exists: bool, attached: bool) {
        self.hide_response(now, false);
        self.flash_at = now;
        // at the background's current x
        let x = self.x_at(now);
        let h = if exists && !attached && map.has_video {
            16.25
        } else if !exists && (attached || !map.has_video) {
            25.0
        } else {
            20.0
        };
        let mut list: Vec<(String, [u8; 3], Do)> = vec![];
        if exists {
            list.push(("Go to map".into(), [135, 206, 235], Do::GoTo))
        }
        list.push((
            if attached { "Cancel DL" } else { "Download" }.into(),
            [255, 228, 196],
            Do::Download(false),
        ));
        if !attached && map.has_video {
            list.push(("DL NoVideo".into(), [138, 43, 226], Do::Download(true)))
        }
        list.push(("Cancel".into(), [128, 128, 128], Do::Cancel));
        let thread = if map.post_id > 0 {
            (
                "View Post",
                format!(
                    "{}/community/forums/posts/{}",
                    crate::bancho::web("osu"),
                    map.post_id
                ),
            )
        } else if map.set_id >= 709149 {
            (
                "View Thread",
                format!(
                    "{}/beatmapsets/{}/discussion/",
                    crate::bancho::web("osu"),
                    map.set_id
                ),
            )
        } else {
            (
                "View Thread",
                format!(
                    "{}/community/forums/topics/{}",
                    crate::bancho::web("osu"),
                    map.thread_id
                ),
            )
        };
        list.push((thread.0.into(), [154, 205, 50], Do::Url(thread.1)));
        list.push((
            "View Listing".into(),
            [255, 69, 0],
            Do::Url(if map.beatmap_id > 0 {
                format!("{}/beatmaps/{}", crate::bancho::web("osu"), map.beatmap_id)
            } else {
                format!("{}/beatmapsets/{}", crate::bancho::web("osu"), map.set_id)
            }),
        ));
        self.open_response(now, x, map, list, h);
    }

    /// The same dialog for a set of the user's osu!(stable) install (the Import tab's rows, osmium's own): Import (Bisque, unless
    /// osmium has it), Cancel, View Listing (submitted sets), 20 high.
    /// `pick`: its panel id (Cancel then also asks to untick it, `Event::Abort`).
    /// A ticked import dialog replaced by another collapses (image and buttons fold up and fade over `STACK_MOVE` ms) while its text slides
    /// down into the list (osmium's own; plain osu!direct dialogs just fade, as stable's).
    /// A stacked set becoming the dialog again (its newer tick was unticked) unfolds out of its entry instead, with the thumbnail it had.
    /// `collapse`: the dialog shown is of a set still ticked (it goes into the list; else it just fades, as a plain click's does).
    pub fn respond_import(
        &mut self,
        now: f64,
        map: OnlineMap,
        exists: bool,
        pick: Option<u64>,
        collapse: bool,
    ) {
        let old = self
            .response
            .as_ref()
            .and_then(|r| r.pick)
            .filter(|_| pick.is_some() && collapse);
        // (an Import still up at the list's top counts as pinned: the list may have emptied a moment before this dialog came)
        let up = self.pin_p(now) > 0.0;
        if let Some(r) = self.response.as_mut() {
            r.pinned |= up
        }
        // (its Import carries on as the new one's: pinned already, or collapsing into the list as the new one's pins)
        let pin_kept = self.response.as_ref().is_some_and(|r| {
            r.pinned || (old.is_some() && r.buttons.iter().any(|b| matches!(b.4, Do::Import)))
        });
        let sy = self.column_scroll(now);
        let expand = pick.and_then(|id| self.left.remove(&id)).map(|v| v.0);
        let saved = pick.and_then(|id| self.thumbs.remove(&id));
        self.hide_response(now, false);
        if let (Some(id), Some(g)) = (old, self.gone_response.as_mut()) {
            g.2 = Some(id);
            self.stack_y.insert(id, (DIALOG_Y, f32::NAN, now));
            if let Some(t) = g.0.thumb.clone() {
                self.thumbs.insert(id, (t, g.0.alpha(now), g.0.scale(now)));
            }
        }
        if expand.is_none() {
            self.flash_at = now
        }
        let x = self.x_at(now);
        let mut list: Vec<(String, [u8; 3], Do)> = vec![];
        if !exists {
            list.push(("Import".into(), [255, 228, 196], Do::Import))
        }
        list.push(("Cancel".into(), [128, 128, 128], Do::Cancel));
        if map.set_id > 0 {
            list.push((
                "View Listing".into(),
                [255, 69, 0],
                Do::Url(format!(
                    "{}/beatmapsets/{}",
                    crate::bancho::web("osu"),
                    map.set_id
                )),
            ))
        }
        self.open_response(now, x, map, list, 20.0);
        if let Some(r) = self.response.as_mut() {
            r.pick = pick;
            // (already on screen: no fade in)
            if let Some(y) = expand {
                (r.expand, r.at) = (Some((y, now)), now - 100.0)
            }
            // replacing a dialog that collapses: its image and buttons unfold under its text meanwhile (fading in as usual)
            else if old.is_some() {
                r.expand = Some((DIALOG_Y - sy, now))
            }
            if let Some((t, a, s)) = saved {
                (r.thumb, r.ta, r.ts) = (Some(t), (a, a, now, 0.0), (s, s, now, 0.0, false))
            }
            r.pin_kept = pin_kept;
        }
        // (a dialog collapsing into the list: the list is coming (the host sends it next frame), the Import pins now)
        self.sync_pin(now, old.is_some());
    }

    /// The Import tab's earlier ticked sets, listed under its dialog newest first (artist / title / "by" lines, the dialog's text
    /// without image or buttons); dialog and list then scroll as one in the list area.
    /// Each entry moves to its slot over `STACK_MOVE` ms (ease out); the replaced dialog's from the dialog's text place. An entry still
    /// shown as the dialog (the list can arrive a frame before the new dialog) waits.
    pub fn set_stack(&mut self, now: f64, stack: Vec<(u64, OnlineMap)>) {
        let showing = self.response.as_ref().and_then(|r| r.pick);
        let stack: Vec<_> = stack.into_iter().filter(|e| Some(e.0) != showing).collect();
        // (where the ones leaving are on screen, for a dialog unfolding out of one this frame)
        let (top, sy) = (self.stack_top(), self.column_scroll(now));
        for (k, (id, _)) in self
            .stack
            .iter()
            .enumerate()
            .filter(|(_, e)| !stack.iter().any(|n| n.0 == e.0))
        {
            let y = self
                .stack_y
                .get(id)
                .filter(|v| !v.1.is_nan())
                .map_or(top.unwrap_or(DIALOG_Y) + STACK_STEP * k as f32, |&v| {
                    move_y(v, now)
                });
            self.left.insert(*id, (y - sy, now));
        }
        self.left.retain(|_, v| now - v.1 < 100.0);
        self.thumbs
            .retain(|id, _| stack.iter().any(|e| e.0 == *id) || self.left.contains_key(id));
        if stack.is_empty() && !self.stack.is_empty() {
            self.scroll.pos = 0.0
        }
        self.stack = stack;
        self.sync_pin(now, false);
        let Some(top) = self.stack_top() else {
            self.stack_y.retain(|_, v| v.1.is_nan());
            return;
        };
        for (k, &(id, _)) in self.stack.iter().enumerate() {
            let to = top + STACK_STEP * k as f32;
            match self.stack_y.get(&id).copied() {
                None => {
                    self.stack_y.insert(id, (to, to, now));
                }
                Some((from, t, t0)) if t.is_nan() => {
                    self.stack_y.insert(id, (from, to, t0));
                }
                Some(v) if v.1 != to => {
                    self.stack_y.insert(id, (move_y(v, now), to, now));
                }
                _ => {}
            }
        }
        let ids: Vec<u64> = self.stack.iter().map(|e| e.0).collect();
        self.stack_y
            .retain(|id, v| ids.contains(id) || v.1.is_nan());
    }

    /// Where the stack starts (unscrolled y: 12 under the dialog's last button) and how far the column is scrolled (0 without a stack).
    fn stack_top(&self) -> Option<f32> {
        let r = self.response.as_ref().filter(|_| !self.stack.is_empty())?;
        Some(
            r.buttons.last().map_or(212.0, |b| b.2 + b.3) + 12.0
                - if r.pinned { PIN_H } else { 0.0 },
        )
    }
    fn column_scroll(&self, now: f64) -> f32 {
        (if self.stack_top().is_some() {
            self.scroll.pos
        } else {
            0.0
        }) - self.pin_h(now)
    }
    /// How far the pinned Import has got to the list's top (0 .. 1).
    fn pin_p(&self, now: f64) -> f32 {
        let (a, b, t0) = self.pin;
        a + (b - a) * ease_out(prog(now, t0, STACK_MOVE))
    }
    /// How much lower the column starts for the pinned Import now (the buttons under it are lifted as much).
    fn pin_h(&self, now: f64) -> f32 {
        PIN_H * self.pin_p(now)
    }
    /// The dialog's Import is pinned while sets are stacked under it ("Import all"); a change slides it.
    fn sync_pin(&mut self, now: f64, coming: bool) {
        let stacked = !self.stack.is_empty() || coming;
        let to = self.response.as_mut().is_some_and(|r| {
            r.pinned = stacked && r.buttons.iter().any(|b| matches!(b.4, Do::Import));
            let label = if r.pinned { "Import all" } else { "Import" };
            for b in r.buttons.iter_mut().filter(|b| matches!(b.4, Do::Import)) {
                b.0 = label.into()
            }
            r.pinned
        }) as u8 as f32;
        if to != self.pin.1 {
            self.pin = (self.pin_p(now), to, now)
        }
    }
    /// The Import's y on screen: from its place in the dialog (`sy` scrolled) up to the list's top as it pins.
    /// (going down, its place unfolds with the dialog: it lands where the dialog's buttons are then)
    fn import_y(
        &self,
        r: &Response,
        b: &(String, [u8; 3], f32, f32, Do),
        sy: f32,
        now: f64,
    ) -> f32 {
        // (going up it leaves from the dialog's button place, as the replaced dialog had it: the new one's unfold doesn't move it)
        let (p, (fold, dy)) = (
            self.pin_p(now),
            if self.pin.1 > 0.0 {
                (1.0, 0.0)
            } else {
                r.unfold(sy, now)
            },
        );
        let y = r.slid(b.2, fold, dy, self.pin_h(now));
        (y - sy) * (1.0 - p) + 70.0 * p
    }

    fn open_response(
        &mut self,
        now: f64,
        x: f32,
        map: OnlineMap,
        list: Vec<(String, [u8; 3], Do)>,
        h: f32,
    ) {
        let mut y = BUTTONS_Y;
        let buttons = list
            .into_iter()
            .map(|(l, c, d)| {
                let b = (l, c, y, h, d);
                y += h + 2.0;
                b
            })
            .collect::<Vec<_>>();
        let n = buttons.len();
        self.scroll.pos = 0.0;
        self.response = Some(Response {
            pick: None,
            map,
            x,
            slide: false,
            at: now,
            buttons,
            hov: vec![(false, f64::MIN); n],
            flash: vec![f64::MIN; n],
            press: None,
            thumb: None,
            ta: (0.0, 0.0, now, 0.0),
            ts: (0.7, 0.7, now, 0.0, false),
            expand: None,
            pinned: false,
            pin_kept: false,
        });
    }

    /// The dialog's thumbnail arrived; `preview`: its preview is playing.
    pub fn response_thumb(&mut self, now: f64, set: u32, img: Option<Image>, preview: bool) {
        let Some(r) = self.response.as_mut().filter(|r| r.map.set_id == set) else {
            return;
        };
        // (one already showing, a stand-in or the one it had: swapped in place, its fades going on)
        let had = r.thumb.is_some();
        if let Some(i) = img {
            r.thumb = Some(Arc::new(i))
        }
        if !had {
            r.fade_thumb(now, preview)
        }
    }
    /// An Import tab dialog's stand-in thumbnail (its row's, 80 × 60, drawn twice as large) until the large one arrives (osmium's: the
    /// large one is often read from the web).
    pub fn response_placeholder(&mut self, now: f64, set: u32, img: Arc<Image>) {
        let Some(r) = self
            .response
            .as_mut()
            .filter(|r| r.map.set_id == set && r.thumb.is_none())
        else {
            return;
        };
        r.thumb = Some(img);
        r.fade_thumb(now, false);
    }
    /// The dialog's preview started playing.
    pub fn preview_started(&mut self, now: f64, set: u32) {
        if let Some(r) = self.response.as_mut().filter(|r| r.map.set_id == set) {
            r.fade_thumb(now, true)
        }
    }

    /// `HideResponseDialog`: its sprites fade out over 100 ms, the preview stops.
    pub fn hide_response(&mut self, now: f64, report: bool) {
        if let Some(r) = self.response.take() {
            self.gone_response = Some((r, now, None));
            if report {
                self.events.push(Event::Closed)
            }
        }
    }

    fn x_at(&self, now: f64) -> f32 {
        let (a, b, t0, d) = self.x;
        a + (b - a) * ease_out(if d <= 0.0 { 1.0 } else { prog(now, t0, d) })
    }

    /// The mouse (window px) is over the open panel: what is under it takes no input.
    pub fn over(&self, now: f64, mouse: (f32, f32), (w, h): (usize, usize)) -> bool {
        let r = h as f32 / 480.0;
        let b = self.bg_rect(now, w as f32 / r);
        !self.must_hide
            && mouse.0 / r >= b[0]
            && mouse.0 / r < b[2]
            && mouse.1 / r >= b[1]
            && mouse.1 / r < b[3]
    }

    fn show(&mut self, now: f64, extended: bool) {
        self.last_show = now + if extended { 2000.0 } else { 0.0 };
        // osmium fix (user request): stable leaves a panel blanked inside the 800 ms hold blank while it stays "visible", so osu!direct
        // reopened within 0.8 s of leaving showed no panel for that visit; here showing it again brings it back
        if crate::extras::enabled() {
            self.blank = false
        }
        if !self.visible {
            self.sounds.push("!select-expand");
            let x = self.x_at(now);
            self.x = (x, x + (120.0 - self.x.1), now, 400.0);
            self.visible = true;
            if let Some(r) = self.response.as_mut() {
                r.slide = true
            }
        }
    }

    fn hide(&mut self, now: f64) {
        if !self.visible {
            return;
        }
        // an instant close (osu!direct left with nothing listed) blanks the panel at once, even inside the 800 ms hold
        if !self.delay_close {
            self.blank = true
        }
        if self.last_show + 800.0 > now {
            return;
        }
        let x = self.x_at(now);
        self.x = (x, 2.0, now, if self.delay_close { 400.0 } else { 0.0 });
        if !self.delay_close {
            self.blank = false
        }
        self.visible = false;
        self.delay_close = true;
    }

    fn thumb_alpha(&self, now: f64) -> f32 {
        let (a, b, t) = self.thumb_a;
        a + (b - a) * prog(now, t, 50.0)
    }

    fn bg_rect(&self, now: f64, vw: f32) -> [f32; 4] {
        let x = vw - self.x_at(now);
        [x, 50.0, x + 120.0, 50.0 + self.list_h + 20.0]
    }

    /// One frame; see `take_events`.
    pub fn update(&mut self, now: f64, i: &In) {
        let r = i.size.1 as f32 / 480.0;
        let vw = i.size.0 as f32 / r;
        let m = (i.mouse.0 / r, i.mouse.1 / r);
        self.list_h = if i.in_direct {
            i.size.1 as f32 / r - 70.0
        } else {
            250.0
        };
        if !i.items.is_empty() || i.responding {
            self.delay_close = true
        } else if i.in_direct {
            self.delay_close = false
        }
        self.always = i.in_direct || i.responding;
        self.must_hide = i.items.is_empty() && !self.always;
        let over = {
            let b = self.bg_rect(now, vw);
            m.0 >= b[0] && m.0 < b[2] && m.1 >= b[1] && m.1 < b[3]
        };
        if !self.must_hide && (self.always || (!i.playing && (over || m.0 > vw))) {
            self.show(now, false)
        } else {
            self.hide(now)
        }
        // rows: finished ones leave (fading in place while the panel is open, else flying in from the edge), the rest take their slots
        let open = self.visible;
        let mut n = 0;
        let mut rows = std::mem::take(&mut self.rows);
        rows.retain_mut(|row| {
            // a finished one arrives once as Done with its final progress (stable's text follows every chunk)
            let found = i.items.iter().find(|it| it.id == row.item.id);
            if let Some(it) = found {
                row.item = it.clone()
            }
            if found.is_none_or(|it| it.status == Status::Done) {
                let fly = !(open || i.quiet);
                // a fly-out keeps its unscrolled list y
                // (rows finishing within the 2.5 s fade of each other fly out at the same place and overlap, like stable's)
                let y = row_y(row, now) + if fly { 70.0 } else { 0.0 };
                self.gone.push(Gone {
                    item: row.item.clone(),
                    y,
                    t0: now,
                    fly,
                    bg: row_bg(row, now),
                });
                return false;
            }
            true
        });
        for it in i.items {
            if it.status != Status::Done && !rows.iter().any(|r| r.item.id == it.id) {
                rows.push(Row {
                    item: it.clone(),
                    y: (f32::NAN, f32::NAN, now),
                    hov: (false, f64::MIN, BG),
                });
                self.show(now, true);
            }
        }
        rows.sort_by_key(|r| i.items.iter().position(|it| it.id == r.item.id));
        for row in &mut rows {
            let slot = n as f32 * 20.0;
            if row.y.1.is_nan() {
                row.y = (slot, slot, now)
            } else if row.y.1 != slot {
                row.y = (row_y(row, now), slot, now)
            }
            n += 1;
        }
        self.rows = rows;
        self.gone
            .retain(|g| now - g.t0 < if g.fly { 2500.0 } else { 300.0 });
        // the list is a pScrollableArea (as osu!direct's results): the wheel (100 per notch from where the scroll is heading), a drag on
        // the content or the scrollbar thumb, the speed carried on after a release
        let (px, top) = (vw - self.x_at(now) + 1.0, 70.0);
        let area = [px, top, px + 120.0, top + self.list_h];
        // (with the Import tab's stack the dialog + stack column scrolls instead of the list)
        let column = self.stack_top();
        let pin = self.pin_h(now);
        let in_pane = self.visible
            && (!i.responding || column.is_some())
            && m.0 >= area[0]
            && m.0 < area[2]
            && m.1 >= area[1] + pin
            && m.1 < area[3];
        self.scroll.max = match column {
            Some(t) => {
                (t + STACK_STEP * self.stack.len() as f32 + 10.0 - top - self.list_h + pin).max(0.0)
            }
            None => (n as f32 * 20.0 + 40.0 - self.list_h).max(0.0),
        };
        let dt = if self.last_t.is_nan() {
            0.0
        } else {
            (now - self.last_t).clamp(0.0, 100.0) as f32
        };
        self.last_t = now;
        if in_pane && i.wheel != 0.0 && !crate::click::held() {
            // (not while a press on a clickable is held, as stable's scroll areas)
            if self.scroll.vel * i.wheel > 0.0 {
                self.scroll.vel = 0.0
            }
            let to = self.scroll.target() - 100.0 * i.wheel;
            self.scroll.go(to, 0.0);
        }
        self.held = (self.held || i.pressed) && !i.released;
        let bar = list_thumb(&self.scroll, area);
        self.drag.update(
            &mut self.scroll,
            self.held as i32,
            i.pressed as i32,
            m,
            in_pane,
            false,
            area,
            bar,
            dt,
        );
        if self.drag.grab.is_none() {
            self.scroll.step(dt)
        }
        // the thumb shows (50 ms fade) while the mouse is over the list or it moves
        let shown =
            bar.is_some() && (in_pane || self.scroll.vel.abs() > 0.01 || self.drag.grab.is_some());
        if shown != self.thumb_shown {
            self.thumb_shown = shown;
            self.thumb_a = (self.thumb_alpha(now), if shown { 1.0 } else { 0.0 }, now)
        }
        for row in &mut self.rows {
            let y = top + row_y(row, now) - self.scroll.pos;
            let on = in_pane && m.0 < px + 120.0 && m.1 >= y && m.1 < y + 18.0;
            if on != row.hov.0 {
                row.hov = (on, now, row_bg(row, now))
            }
            if on && i.pressed {
                self.events.push(Event::Abort(row.item.id))
            }
        }
        // a press on a stacked set asks to untick it (as a press on a download row asks to cancel it)
        if let (Some(t), true) = (column, in_pane && i.pressed) {
            let y = m.1 + self.column_scroll(now) - t;
            let k = (y / STACK_STEP).floor();
            if k >= 0.0 && y - k * STACK_STEP < 38.0 {
                if let Some(&(id, _)) = self.stack.get(k as usize) {
                    self.events.push(Event::Abort(id))
                }
            }
        }
        // the dialog's buttons (hover "click-short" is the host's; click on release over the pressed one: "click-short-confirm" + white flash)
        let (sy, pinning) = (self.column_scroll(now), self.pin_p(now) > 0.0);
        let import_y = self.response.as_ref().and_then(|r| {
            r.buttons
                .iter()
                .find(|b| matches!(b.4, Do::Import))
                .map(|b| self.import_y(r, b, sy, now))
        });
        if let Some(mut r) = self.response.take() {
            if r.slide {
                r.x = self.x_at(now)
            }
            let left = vw - r.x;
            // (scrolled with its stack; the buttons only take the mouse inside the list area then)
            let inside = column.is_none() || in_pane;
            // (the pinned Import: at the list's top; the buttons under it lifted while it is out of the flow)
            let out = r.pinned || pinning;
            let lift = if out { sy + pin } else { sy };
            let over = r.buttons.iter().position(|b| {
                let (y, inside) = match (matches!(b.4, Do::Import), import_y) {
                    (true, Some(y)) if out => (y, self.visible),
                    _ => (b.2 - lift, inside),
                };
                inside && m.0 >= left && m.0 < left + 120.0 && m.1 >= y && m.1 < y + b.3
            });
            for k in 0..r.buttons.len() {
                let on = over == Some(k);
                if on != r.hov[k].0 {
                    r.hov[k] = (on, now);
                    if on {
                        self.sounds.push("click-short")
                    }
                }
            }
            if i.pressed {
                r.press = over;
                if over.is_some() {
                    crate::click::landed()
                }
            }
            let mut close = false;
            if i.released {
                if let (Some(k), true) = (r.press.take(), true) {
                    if over == Some(k) {
                        r.flash[k] = now;
                        self.sounds.push("!click-short-confirm");
                        match r.buttons[k].4.clone() {
                            Do::GoTo => {
                                self.events
                                    .push(Event::GoTo(r.map.set_id, r.map.beatmap_id));
                                close = true
                            }
                            Do::Download(nv) => {
                                self.events.push(Event::Download(r.map.clone(), nv));
                                close = true
                            }
                            Do::Cancel => {
                                if let Some(id) = r.pick {
                                    self.events.push(Event::Abort(id))
                                }
                                close = true
                            }
                            Do::Url(u) => self.events.push(Event::Url(u)),
                            Do::Import => {
                                self.events.push(Event::Import(r.map.clone()));
                                close = true
                            }
                        }
                    }
                }
            }
            self.response = Some(r);
            if close {
                self.hide_response(now, true)
            }
        }
    }

    /// `style`: 0 pText's default face (Aller Light from 20 pt, plain Aller below), 1 bold, 2 a pButton's explicit plain Aller.
    fn text_img(&mut self, s: &str, size: f32, style: u8, h: f32) -> Option<Arc<Image>> {
        let px = size * h / 768.0 * 4.0 / 3.0;
        let key = (s.to_string(), (px * 16.0) as u32, style);
        if let Some(i) = self.text.get(&key) {
            return Some(i.clone());
        }
        let f = match style {
            1 => 1,
            0 if size * h / 768.0 >= 20.0 => 2,
            _ => 0,
        };
        let img = Arc::new(shadowed(
            &wrapped_text(
                self.fonts[f].as_ref().or(self.fonts[0].as_ref())?,
                s,
                px,
                None,
            )?,
            px * 0.75,
        ));
        self.text.insert(key, img.clone());
        Some(img)
    }

    #[allow(clippy::too_many_arguments)]
    fn text(
        &mut self,
        cv: &mut Canvas,
        s: &str,
        size: f32,
        bold: bool,
        (x, y): (f32, f32),
        rgb: [u8; 3],
        alpha: f32,
    ) {
        if s.is_empty() || alpha <= 0.0 {
            return;
        }
        let (h, r) = (cv.h as f32, cv.h as f32 / 480.0);
        let Some(img) = self.text_img(s, size, bold as u8, h) else {
            return;
        };
        let (iw, ih) = (img.w as f32, img.h as f32);
        cv.cmds.push(Cmd::Sprite {
            img,
            cx: (x * r).round() + iw / 2.0,
            cy: (y * r).round() + ih / 2.0,
            w: iw,
            h: ih,
            ang: 0.0,
            uv: [0.0, 0.0, 1.0, 1.0],
            tint: rgb.map(|v| v as f32 / 255.0),
            alpha,
            additive: false,
        });
    }

    /// One row's sprites at virtual (x, y) with an overall fade; a long title scrolls (`marquee`, `clip` in force) unless `flat`
    /// (a fly-out).
    #[allow(clippy::too_many_arguments)]
    fn draw_row(
        &mut self,
        cv: &mut Canvas,
        it: &Item,
        (x, y): (f32, f32),
        bg: [f32; 4],
        a: f32,
        flat: bool,
        now: f64,
        clip: Option<[f32; 4]>,
    ) {
        let r = cv.h as f32 / 480.0;
        let rect = |cv: &mut Canvas, x0: f32, y0: f32, w: f32, h: f32, c: [f32; 4], al: f32| {
            if al > 0.0 && w > 0.0 {
                cv.rect(
                    x0 * r,
                    y0 * r,
                    (x0 + w) * r,
                    (y0 + h) * r,
                    [c[0], c[1], c[2]],
                    c[3] / 255.0 * al,
                    false,
                )
            }
        };
        // (a fly-out puts every sprite at the same x)
        let dx = if flat { 0.0 } else { 5.0 };
        let p = it.progress.unwrap_or(0.0) as f32;
        rect(cv, x, y, 120.0, 18.0, bg, a);
        // (an Import tab's row has no progress to show)
        if it.status != Status::Importing {
            rect(cv, x + dx, y + 10.0, 110.0, 5.0, [0.0, 0.0, 0.0, 150.0], a);
            rect(
                cv,
                x + dx,
                y + 10.0,
                p * 110.0,
                5.0,
                [0.0, 78.0, 192.0, 255.0],
                a,
            );
        }
        let (s, tx) = match (it.status, it.progress) {
            (Status::Importing, _) => ("importing...".to_string(), dx),
            (Status::Waiting, _) => ("waiting...".to_string(), dx),
            (_, None) => ("initialising".to_string(), dx),
            (_, Some(p)) => (
                percent(p),
                dx + if flat {
                    0.0
                } else {
                    (p as f32 * 110.0).min(88.0)
                },
            ),
        };
        // (the progress text is above the title)
        if flat {
            self.text(cv, &it.title.clone(), 9.0, false, (x + dx, y), [255; 3], a)
        } else {
            self.marquee(
                cv,
                &it.title.clone(),
                9.0,
                false,
                (x + dx, y),
                120.0 - dx - 3.0,
                [255; 3],
                a,
                (now, 0.0),
                clip,
            )
        }
        self.text(cv, &s, 9.0, false, (x + tx, y + 8.0), [255; 3], a);
    }

    pub fn draw(&mut self, cv: &mut Canvas, now: f64, playing: bool) {
        let (w, h) = (cv.w as f32, cv.h as f32);
        let r = h / 480.0;
        let vw = w / r;
        // flown-out rows live in the overlay layer: drawn while playing too
        for g in std::mem::take(&mut self.gone) {
            let k = prog(now, g.t0, if g.fly { 2500.0 } else { 300.0 });
            if g.fly {
                let x = 2.0 + 118.0 * ease_out(prog(now, g.t0, 800.0));
                self.draw_row(cv, &g.item, (vw - x, g.y), g.bg, 1.0 - k, true, now, None);
            } else if !playing {
                let y = 70.0 + g.y - self.scroll.pos;
                self.draw_row(
                    cv,
                    &g.item,
                    (vw - self.x_at(now) + 1.0, y),
                    g.bg,
                    1.0 - k,
                    false,
                    now,
                    None,
                );
            }
            self.gone.push(g);
        }
        let x = self.x_at(now);
        if playing || (self.must_hide && x == 2.0) {
            return;
        }
        // FlashColour(Gray, 500): from grey back to black
        let g = if self.flash_at == f64::MIN {
            0.0
        } else {
            128.0 * (1.0 - prog(now, self.flash_at, 500.0))
        };
        if !self.blank {
            let bg = [
                (w - x * r).floor(),
                50.0 * r,
                w - x * r + 120.0 * r,
                (50.0 + self.list_h + 20.0) * r,
            ];
            // (NXUI: a gradient, clear at its left edge to black 0.75 at the right, the grey flash over it)
            if crate::extras::nxui::on() {
                crate::extras::nxui::ramp(cv, bg, 0.75, true);
                cv.rect(
                    bg[0],
                    bg[1],
                    bg[2],
                    bg[3],
                    [128.0; 3],
                    180.0 / 255.0 * g / 128.0,
                    false,
                );
            } else {
                cv.rect(bg[0], bg[1], bg[2], bg[3], [g; 3], 180.0 / 255.0, false)
            }
            self.text(
                cv,
                "osu!direct",
                14.0,
                true,
                (vw - x, 50.0),
                [154, 205, 50],
                1.0,
            );
            self.text(
                cv,
                "panel",
                12.0,
                true,
                (vw - (x - 40.0), 58.0),
                [255; 3],
                1.0,
            );
        }
        // with the Import tab's stack, dialog and stack scroll as one column clipped to the list area
        let (column, sy) = (self.stack_top(), self.column_scroll(now));
        let px = (vw - x + 1.0).ceil();
        let pin = self.pin_h(now);
        let pinning = self.pin_p(now) > 0.0;
        let clip = column.map(|_| {
            [
                px * r,
                (70.0 + pin) * r,
                (px + 120.0) * r,
                (70.0 + self.list_h) * r,
            ]
        });
        if clip.is_some() {
            cv.cmds.push(Cmd::Clip(clip))
        }
        if let Some((g, t0, into)) = self.gone_response.take().filter(|_| !self.blank) {
            // collapsing into the list (when its set is listed): image and buttons fold up; else the 100 ms fade
            // (folding under its name, which is moving down to its list slot: it goes along)
            let collapse = into
                .filter(|id| self.stack.iter().any(|e| e.0 == *id))
                .map(|id| {
                    (
                        ease_out(prog(now, t0, STACK_MOVE)),
                        self.stack_y
                            .get(&id)
                            .filter(|v| !v.1.is_nan())
                            .map_or(0.0, |&v| move_y(v, now) - DIALOG_Y),
                    )
                });
            let a = match collapse {
                Some((k, _)) => 1.0 - k,
                None => 1.0 - prog(now, t0, 100.0),
            };
            let fold = collapse.map_or((1.0, 0.0, true), |(k, dy)| (1.0 - k, dy, false));
            // (a collapsing dialog's Import is the one sliding up to be pinned: not drawn here)
            let sliding =
                into.is_some() && self.response.as_ref().is_some_and(|r| r.pinned || pinning);
            let lift = if g.pinned {
                (pin, true)
            } else {
                (0.0, sliding)
            };
            if a > 0.0 {
                self.draw_response(cv, &g, now, a, sy, clip, fold, lift);
                self.gone_response = Some((g, t0, into))
            }
        }
        // (the list goes under the dialog: a replaced dialog's text moving down passes under the new one's buttons)
        if let (Some(t), Some(rsp)) = (column, self.response.as_ref()) {
            // each: the dialog's artist (12 bold Orchid) / title (12 bold) / "by" (12) lines, STACK_STEP apart, fading in with the dialog
            let (left, a, t0) = (vw - rsp.x, prog(now, rsp.at, 100.0), rsp.at);
            let tw = text_w(if rsp.slide { 120.0 } else { rsp.x });
            // the dialog's image + buttons block on screen: an entry moving down through it (a replaced dialog's text on its way to its
            // slot) passes behind it, hidden there
            let (fold, dy) = rsp.unfold(sy, now);
            let lift = if rsp.pinned || pinning { pin } else { 0.0 };
            let btop = DIALOG_Y + 36.0 + dy - sy;
            let bbot = btop + fold * rsp.block_h(lift);
            let [cx0, cy0, cx1, cy1] = clip.unwrap_or([0.0, 0.0, cv.w as f32, cv.h as f32]);
            for (k, (id, m)) in self.stack.clone().iter().enumerate() {
                let y = self
                    .stack_y
                    .get(id)
                    .filter(|v| !v.1.is_nan())
                    .map_or(t + STACK_STEP * k as f32, |&v| move_y(v, now))
                    - sy;
                // (listed entries are already there: only a list appearing with its dialog fades in)
                let a = if self
                    .stack_y
                    .get(id)
                    .is_some_and(|v| v.2 < t0 || v.0 == DIALOG_Y)
                {
                    1.0
                } else {
                    a
                };
                if y > 70.0 + self.list_h || y + 38.0 < 70.0 + pin {
                    continue;
                }
                let c = if y + 36.0 <= btop {
                    [cx0, cy0, cx1, cy1]
                } else if y < btop {
                    [cx0, cy0, cx1, (btop * r).min(cy1)]
                } else {
                    [cx0, (bbot * r).max(cy0), cx1, cy1]
                };
                let c = Some(c);
                cv.cmds.push(Cmd::Clip(c));
                self.marquee(
                    cv,
                    &m.artist,
                    12.0,
                    true,
                    (left, y),
                    tw,
                    [218, 112, 214],
                    a,
                    (now, t0),
                    c,
                );
                self.marquee(
                    cv,
                    &m.title,
                    12.0,
                    true,
                    (left, y + 12.0),
                    tw,
                    [255; 3],
                    a,
                    (now, t0),
                    c,
                );
                self.marquee(
                    cv,
                    &format!("by {}", m.creator),
                    12.0,
                    false,
                    (left, y + 24.0),
                    tw,
                    [255; 3],
                    a,
                    (now, t0),
                    c,
                );
            }
            cv.cmds.push(Cmd::Clip(clip));
        }
        if let Some(rsp) = self.response.take() {
            // unfolding out of its stack entry: the text from there up to its place, image and buttons opening under it
            let (k, dy) = rsp.unfold(sy, now);
            let fold = (k, dy, true);
            let lift = if rsp.pinned || pinning {
                (pin, true)
            } else {
                (0.0, false)
            };
            self.draw_response(
                cv,
                &rsp,
                now,
                prog(now, rsp.at, 100.0),
                sy,
                clip,
                fold,
                lift,
            );
            self.response = Some(rsp)
        }
        // the column's scrollbar thumb over all of it (the dialogs' images and buttons included)
        let ta = self.thumb_alpha(now);
        if let (Some(_), Some((tx, ty, th)), true) = (
            column,
            list_thumb(
                &self.scroll,
                [px, 70.0 + pin, px + 120.0, 70.0 + self.list_h],
            ),
            ta > 0.0,
        ) {
            cv.cmds.push(crate::extras::nxui::thumb(
                [tx * r, ty * r, (tx + 6.0) * r, (ty + th) * r],
                r,
                [255.0; 3],
                ta,
            ))
        }
        if column.is_some() {
            cv.cmds.push(Cmd::Clip(None))
        }
        // the pinned Import, over the column's top (sliding there / back); no fade in when the replaced dialog's already was
        if let Some(rsp) = self.response.take() {
            if let (Some(k), Some(caps), true) = (
                rsp.buttons.iter().position(|b| matches!(b.4, Do::Import)),
                self.caps.clone(),
                rsp.pinned || pinning,
            ) {
                let (y, h) = (
                    self.import_y(&rsp, &rsp.buttons[k], sy, now),
                    rsp.buttons[k].3,
                );
                let a = if rsp.pin_kept {
                    1.0
                } else {
                    prog(now, rsp.at, 100.0)
                };
                self.draw_button(cv, &caps, &rsp, k, (vw - rsp.x, y, h), a, now);
            }
            self.response = Some(rsp)
        }
        // the list is hidden while the dialog is up
        if self.response.is_some() {
            return;
        }
        cv.cmds.push(Cmd::Clip(Some([
            px * r,
            70.0 * r,
            (px + 120.0) * r,
            (70.0 + self.list_h) * r,
        ])));
        let rows: Vec<_> = self
            .rows
            .iter()
            .map(|row| (row.item.clone(), row_y(row, now), row_bg(row, now)))
            .collect();
        let clip = Some([px * r, 70.0 * r, (px + 120.0) * r, (70.0 + self.list_h) * r]);
        for (it, y, bg) in rows {
            self.draw_row(
                cv,
                &it,
                (px, 70.0 + y - self.scroll.pos),
                bg,
                1.0,
                false,
                now,
                clip,
            )
        }
        // the scrollbar thumb (pScrollableArea's): white, 6 wide
        let ta = self.thumb_alpha(now);
        if let (Some((tx, ty, th)), true) = (
            list_thumb(&self.scroll, [px, 70.0, px + 120.0, 70.0 + self.list_h]),
            ta > 0.0,
        ) {
            cv.cmds.push(crate::extras::nxui::thumb(
                [tx * r, ty * r, (tx + 6.0) * r, (ty + th) * r],
                r,
                [255.0; 3],
                ta,
            ))
        }
        cv.cmds.push(Cmd::Clip(None));
    }
}

impl Response {
    /// The image + buttons block's height (from under the text to the last button's bottom; the buttons `lift`ed).
    fn block_h(&self, lift: f32) -> f32 {
        self.buttons.last().map_or(BUTTONS_Y, |b| b.2 + b.3 - lift) - (DIALOG_Y + 36.0)
    }
    /// Where an image / button at `y` (unscrolled) is while the dialog folds or unfolds (`fold`: 1 open) with its text `dy` lower: the
    /// block slides up under the text, keeping its size (clipped to below the text by the drawing).
    fn slid(&self, y: f32, fold: f32, dy: f32, lift: f32) -> f32 {
        y + dy - (1.0 - fold) * self.block_h(lift)
    }
    /// How far it has unfolded (1: not unfolding) and how far below its place its text is (`expand`), `sy` scrolled.
    fn unfold(&self, sy: f32, now: f64) -> (f32, f32) {
        self.expand.map_or((1.0, 0.0), |(y, t0)| {
            let k = ease_out(prog(now, t0, STACK_MOVE));
            (k, (y + sy - DIALOG_Y) * (1.0 - k))
        })
    }
    /// `fadeInThumbnail` (only with the thumbnail loaded)
    fn fade_thumb(&mut self, now: f64, preview: bool) {
        if self.thumb.is_none() {
            return;
        }
        let (a, s) = (self.alpha(now), self.scale(now));
        // unfolding out of the stack (osmium's): no pop, the unfold brings it in
        let (a, s) = if self.expand.is_some() {
            (a.max(if preview { 1.0 } else { 0.6 }), 1.2)
        } else {
            (a, s)
        };
        if preview {
            (self.ta, self.ts) = ((a, 1.0, now, 400.0), (s, 1.2, now, 600.0, true))
        } else {
            (self.ta, self.ts) = ((a, 0.6, now, 5000.0), (s, 1.2, now, 20000.0, false))
        }
    }
    fn alpha(&self, now: f64) -> f32 {
        let (a, b, t, d) = self.ta;
        a + (b - a) * ease_out(if d <= 0.0 { 1.0 } else { prog(now, t, d) })
    }
    fn scale(&self, now: f64) -> f32 {
        let (a, b, t, d, el) = self.ts;
        let k = if d <= 0.0 { 1.0 } else { prog(now, t, d) };
        a + (b - a)
            * if el {
                crate::back::out_elastic(k)
            } else {
                ease_out(k)
            }
    }
}

impl Panel {
    /// The dialog, `sy` scrolled up (the Import tab's stack).
    /// (its long artist / title / creator lines scroll: `marquee`, from when it opened; `clip` in force). `(fold, dy, text)`: the image and
    /// buttons opened by `fold` (0..1) under the bottom of its text block, which is `dy` below the dialog's; the text only with `text` (a
    /// collapsing dialog's is a list entry by then, moving down to its slot: they go with it).
    #[allow(clippy::too_many_arguments)]
    /// `(lift, pinned)`: the Import is out of the flow (drawn on its own, or gone with a replaced dialog) and the buttons under it are
    /// lifted that much.
    fn draw_response(
        &mut self,
        cv: &mut Canvas,
        rsp: &Response,
        now: f64,
        a: f32,
        sy: f32,
        clip: Option<[f32; 4]>,
        (fold, dy, text): (f32, f32, bool),
        (lift, pinned): (f32, bool),
    ) {
        let r = cv.h as f32 / 480.0;
        let left = cv.w as f32 / r - rsp.x;
        let (m, tw) = (
            rsp.map.clone(),
            text_w(if rsp.slide { 120.0 } else { rsp.x }),
        );
        if text {
            self.marquee(
                cv,
                &m.artist,
                12.0,
                true,
                (left, 74.0 + dy - sy),
                tw,
                [218, 112, 214],
                a,
                (now, rsp.at),
                clip,
            );
            self.marquee(
                cv,
                &m.title,
                12.0,
                true,
                (left, 86.0 + dy - sy),
                tw,
                [255; 3],
                a,
                (now, rsp.at),
                clip,
            );
            self.marquee(
                cv,
                &format!("by {}", m.creator),
                12.0,
                false,
                (left, 98.0 + dy - sy),
                tw,
                [255; 3],
                a,
                (now, rsp.at),
                clip,
            );
        }
        // folding / unfolding (osmium's): image and buttons slide up under the text, shown only below it
        if fold <= 0.0 {
            return;
        }
        let sliding = fold < 1.0;
        if sliding {
            let top = DIALOG_Y + 36.0 + dy - sy;
            let [x0, y0, x1, y1] = clip.unwrap_or([0.0, 0.0, cv.w as f32, cv.h as f32]);
            cv.cmds.push(Cmd::Clip(Some([
                x0,
                (top * r).max(y0),
                x1,
                ((top + fold * rsp.block_h(lift)) * r).min(y1),
            ])));
        }
        if let Some(img) = &rsp.thumb {
            // (a row thumbnail standing in for the large one: drawn at its size)
            let s = rsp.scale(now) * 0.625 * if img.w <= 80 { 2.0 } else { 1.0 };
            let (tw, th) = (img.w as f32 * s, img.h as f32 * s);
            cv.cmds.push(Cmd::Sprite {
                img: img.clone(),
                cx: (left + 60.0) * r,
                cy: (rsp.slid(160.0, fold, dy, lift) - sy) * r,
                w: tw * r,
                h: th * r,
                ang: 0.0,
                uv: [0.0, 0.0, 1.0, 1.0],
                tint: [1.0; 3],
                alpha: rsp.alpha(now) * a,
                additive: false,
            });
        }
        if let Some(caps) = self.caps.clone() {
            for k in 0..rsp.buttons.len() {
                // (a pinned Import is drawn on its own (`draw`); a replaced dialog's goes, the new one's takes its place)
                if pinned && matches!(rsp.buttons[k].4, Do::Import) {
                    continue;
                }
                let (y, h) = (
                    rsp.slid(rsp.buttons[k].2 - lift, fold, dy, lift) - sy,
                    rsp.buttons[k].3,
                );
                self.draw_button(cv, &caps, rsp, k, (left, y, h), a, now);
            }
        }
        if sliding {
            cv.cmds.push(Cmd::Clip(clip))
        }
    }

    /// Dialog button `k` at (x, y) (virtual), `h` high, alpha `a`.
    #[allow(clippy::too_many_arguments)]
    fn draw_button(
        &mut self,
        cv: &mut Canvas,
        caps: &(Sp, Sp, Sp),
        rsp: &Response,
        k: usize,
        (left, y, h): (f32, f32, f32),
        a: f32,
        now: f64,
    ) {
        let r = cv.h as f32 / 480.0;
        let (label, col) = (&rsp.buttons[k].0, rsp.buttons[k].1);
        draw_button_sized(
            cv,
            caps,
            left,
            y,
            120.0,
            h,
            button_tint(col, rsp.hov[k], rsp.flash[k], now),
            a,
            r,
        );
        // the label keeps its size; a folding button (`h` under its own) squishes it with it
        let full = rsp.buttons[k].3;
        let size = 14.0 * full / 18.0;
        let (hh, label) = (cv.h as f32, label.clone());
        let Some(img) = self.text_img(&label, size, 2, hh) else {
            return;
        };
        let (iw, ih) = (img.w as f32, img.h as f32 * (h / full).min(1.0));
        cv.cmds.push(Cmd::Sprite {
            img,
            cx: ((left + 60.0) * r - iw / 2.0).round() + iw / 2.0,
            cy: ((y + h / 2.0) * r - ih / 2.0).round() + ih / 2.0,
            w: iw,
            h: ih,
            ang: 0.0,
            uv: [0.0, 0.0, 1.0, 1.0],
            tint: [1.0; 3],
            alpha: a,
            additive: false,
        });
    }
}

/// A pScrollableArea's scrollbar thumb (x, y, height) for `area` (x0, y0, x1, y1) while its content is taller: 6 wide, 8 from the right,
/// height area²/content − 4 (at least 14), moving over the area minus its height and 4 (as osu!direct's results).
fn list_thumb(sc: &Scroll, [_, y0, x1, y1]: [f32; 4]) -> Option<(f32, f32, f32)> {
    if sc.max <= 0.0 {
        return None;
    }
    let h = y1 - y0;
    let th = (h / (sc.max + h) * h - 4.0).max(14.0);
    Some((
        x1 - 8.0,
        y0 + 2.0 + sc.pos.clamp(0.0, sc.max) / sc.max * (h - th - 4.0),
        th,
    ))
}

fn row_y(row: &Row, now: f64) -> f32 {
    let (a, b, t0) = row.y;
    a + (b - a) * ease_out(prog(now, t0, 500.0))
}

fn row_bg(row: &Row, now: f64) -> [f32; 4] {
    let (on, t, from) = row.hov;
    if t == f64::MIN {
        return BG;
    }
    let to = if on { BG_HOVER } else { BG };
    let k = prog(now, t, 10.0);
    std::array::from_fn(|i| from[i] + (to[i] - from[i]) * k)
}

/// .NET's "0.0%" of a progress: cut to 15 significant digits, then rounded half away from zero.
fn percent(p: f64) -> String {
    let e = format!("{:.14e}", p.max(0.0));
    let (m, x) = e.split_once('e').unwrap();
    let digits: u64 = m.replace('.', "").parse().unwrap();
    // digits · 10^(x − 14) · 100, in tenths of a percent
    let k = 14 - x.parse::<i32>().unwrap() - 3;
    let tenths = if k <= 0 {
        digits * 10u64.pow((-k) as u32)
    } else if k > 18 {
        0
    } else {
        (digits + 5 * 10u64.pow(k as u32 - 1)) / 10u64.pow(k as u32)
    };
    format!("{}.{}%", tenths / 10, tenths % 10)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(items: &[Item], mouse: (f32, f32)) -> In<'_> {
        In {
            items,
            mouse,
            pressed: false,
            released: false,
            wheel: 0.0,
            size: (640, 480),
            in_direct: false,
            responding: false,
            playing: false,
            quiet: false,
        }
    }

    #[test]
    fn shows_for_new_downloads_then_hides_and_flies_finished_rows_out() {
        let mut p = Panel::new(
            &SkinLookup {
                beatmap_dir: None,
                skin_dir: None,
                builtin: &[],
                hires: true,
            },
            &[],
        );
        p.update(0.0, &frame(&[], (0.0, 0.0)));
        assert!(p.take_events().is_empty() && !p.visible);
        let it = Item {
            id: 1,
            title: "- new beginnings".into(),
            status: Status::Waiting,
            progress: None,
        };
        p.update(100.0, &frame(std::slice::from_ref(&it), (0.0, 0.0)));
        assert!(p.visible && p.x.1 == 120.0);
        // held 2.8 s after the add, then slides back (400 ms)
        p.update(2800.0, &frame(std::slice::from_ref(&it), (0.0, 0.0)));
        assert!(p.visible);
        p.update(2950.0, &frame(std::slice::from_ref(&it), (0.0, 0.0)));
        assert!(!p.visible && p.x.1 == 2.0 && p.x.3 == 400.0);
        // finished while hidden: the row flies out showing its final progress
        let done = Item {
            status: Status::Done,
            progress: Some(1.0),
            ..it.clone()
        };
        p.update(4000.0, &frame(std::slice::from_ref(&done), (0.0, 0.0)));
        assert!(
            p.rows.is_empty()
                && p.gone.len() == 1
                && p.gone[0].fly
                && p.gone[0].item.progress == Some(1.0)
        );
        // the mouse at the right edge shows it only while something is listed
        p.update(4100.0, &frame(&[], (639.5, 100.0)));
        assert!(!p.visible);
        p.update(4200.0, &frame(std::slice::from_ref(&it), (639.5, 100.0)));
        assert!(p.visible);
    }

    #[test]
    fn rows_flying_out_together_overlap() {
        let mut p = Panel::new(
            &SkinLookup {
                beatmap_dir: None,
                skin_dir: None,
                builtin: &[],
                hires: true,
            },
            &[],
        );
        let it = |id, status| Item {
            id,
            title: String::new(),
            status,
            progress: None,
        };
        p.update(
            0.0,
            &frame(
                &[it(1, Status::Downloading), it(2, Status::Downloading)],
                (0.0, 0.0),
            ),
        );
        // the panel closes, then both finish one after the other (the second has moved up into the first's slot)
        p.update(
            5000.0,
            &frame(
                &[it(1, Status::Done), it(2, Status::Downloading)],
                (0.0, 0.0),
            ),
        );
        p.update(6000.0, &frame(&[it(2, Status::Done)], (0.0, 0.0)));
        let ys: Vec<f32> = p.gone.iter().filter(|g| g.fly).map(|g| g.y).collect();
        assert_eq!(ys, vec![70.0, 70.0]);
    }

    #[test]
    fn leaving_direct_with_nothing_listed_blanks_the_panel_at_once() {
        let mut p = Panel::new(
            &SkinLookup {
                beatmap_dir: None,
                skin_dir: None,
                builtin: &[],
                hires: true,
            },
            &[],
        );
        let mut i = frame(&[], (0.0, 0.0));
        i.in_direct = true;
        p.update(0.0, &i);
        p.update(1000.0, &i);
        assert!(p.visible && !p.blank);
        // the next frame out of osu!direct: blank at once, moved back and unblanked once the 800 ms hold is over
        p.update(1016.0, &frame(&[], (0.0, 0.0)));
        assert!(p.visible && p.blank);
        p.update(1900.0, &frame(&[], (0.0, 0.0)));
        assert!(!p.visible && !p.blank && p.x_at(1900.0) == 2.0);
        // back in osu!direct inside the hold: the panel shows again (stable kept it blank for the whole visit)
        p.update(3000.0, &i);
        p.update(3016.0, &frame(&[], (0.0, 0.0)));
        assert!(p.visible && p.blank);
        p.update(3300.0, &i);
        assert!(p.visible && !p.blank);
    }

    #[test]
    fn percent_rounds_like_dotnet() {
        assert_eq!(
            [0.0, 0.4535, 0.45349, 0.999999, 1.0, 0.0005].map(percent),
            ["0.0%", "45.4%", "45.3%", "100.0%", "100.0%", "0.1%"]
        );
    }

    #[test]
    fn dialog_buttons_and_clicks() {
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &[],
            hires: true,
        };
        let mut p = Panel::new(&skin, &[]);
        let map = OnlineMap::parse("1 x.osz|a|t|c|1|9|2024-05-01 13:04:05|1011011|5|1|0|1000|800")
            .unwrap();
        let mut i = frame(&[], (0.0, 0.0));
        (i.in_direct, i.responding) = (true, false);
        p.update(0.0, &i);
        p.update(500.0, &i);
        // owned, with video, not downloading: Go to map first, 16.25 high
        p.respond(500.0, map.clone(), true, false);
        let r = p.response.as_ref().unwrap();
        assert_eq!(
            r.buttons.iter().map(|b| b.0.as_str()).collect::<Vec<_>>(),
            [
                "Go to map",
                "Download",
                "DL NoVideo",
                "Cancel",
                "View Thread",
                "View Listing"
            ]
        );
        assert_eq!((r.buttons[0].2, r.buttons[0].3), (212.0, 16.25));
        // press + release on Download (y 212 + 18.25) asks for it and closes the dialog
        let (x, y) = (640.0 - 120.0 + 10.0, 212.0 + 18.25 + 5.0);
        let at = |p: &mut Panel, t: f64, pressed: bool, released: bool| {
            let mut i = frame(&[], (x, y));
            (i.in_direct, i.responding, i.pressed, i.released) = (true, true, pressed, released);
            p.update(t, &i)
        };
        at(&mut p, 516.0, true, false);
        at(&mut p, 532.0, false, true);
        assert_eq!(
            p.take_events(),
            [Event::Download(map, false), Event::Closed]
        );
        assert!(p.responding().is_none() && p.take_sounds().contains(&"!click-short-confirm"));
    }

    #[test]
    fn a_dialog_slides_in_with_a_hidden_panel() {
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &[],
            hires: true,
        };
        let mut p = Panel::new(&skin, &[]);
        let mut map =
            OnlineMap::parse("1 x.osz|a|t|c|1|9|2024-05-01 13:04:05|1011011|5|0|0|0|").unwrap();
        map.beatmap_id = 75;
        let mut i = frame(&[], (0.0, 0.0));
        p.update(0.0, &i);
        // looked up from a link, outside osu!direct: the panel opens for it
        p.respond(1000.0, map, true, false);
        i.responding = true;
        p.update(1000.0, &i);
        assert!(p.visible && p.response.as_ref().unwrap().x == 2.0);
        p.update(1400.0, &i);
        let r = p.response.as_ref().unwrap();
        assert_eq!(r.x, 120.0);
        // (a looked up difficulty: its own listing)
        assert!(matches!(&r.buttons.last().unwrap().4, Do::Url(u) if u.ends_with("/beatmaps/75")));
    }

    #[test]
    fn the_list_scrolls_like_a_scrollable_area() {
        let mut p = Panel::new(
            &SkinLookup {
                beatmap_dir: None,
                skin_dir: None,
                builtin: &[],
                hires: true,
            },
            &[],
        );
        let items: Vec<Item> = (0..40)
            .map(|k| Item {
                id: k,
                title: format!("set {k}"),
                status: Status::Importing,
                progress: None,
            })
            .collect();
        let at = |m: (f32, f32), wheel: f32, pressed: bool, released: bool| In {
            items: &items,
            mouse: m,
            pressed,
            released,
            wheel,
            size: (640, 480),
            in_direct: true,
            responding: false,
            playing: false,
            quiet: false,
        };
        // osu!direct: the list is H − 70 = 410 high; 40 rows = 840: 430 to scroll, a thumb at the right
        let mut t = 0.0;
        for _ in 0..40 {
            t += 16.0;
            p.update(t, &at((600.0, 200.0), 0.0, false, false));
        }
        assert_eq!(p.scroll.max, 430.0);
        assert!(list_thumb(&p.scroll, [521.0, 70.0, 641.0, 480.0]).is_some() && p.thumb_shown);
        // a wheel notch heads 100 down, eased
        p.update(t + 16.0, &at((600.0, 200.0), -1.0, false, false));
        for k in 0..60 {
            p.update(
                t + 32.0 + 16.0 * k as f64,
                &at((600.0, 200.0), 0.0, false, false),
            );
        }
        assert!((p.scroll.pos - 100.0).abs() < 1.0, "{}", p.scroll.pos);
        // a drag scrolls with the mouse from its first move (290 → 250: 40 more); the press acts on the row it hit (stable: on press)
        t += 2000.0;
        p.update(t, &at((600.0, 300.0), 0.0, true, false));
        assert!(matches!(p.take_events()[..], [Event::Abort(_)]));
        p.update(t + 16.0, &at((600.0, 290.0), 0.0, false, false));
        p.update(t + 32.0, &at((600.0, 250.0), 0.0, false, false));
        assert!((p.scroll.pos - 140.0).abs() < 1.0, "{}", p.scroll.pos);
        p.update(t + 48.0, &at((600.0, 250.0), 0.0, false, true));
        assert!(!p.held && p.drag.grab.is_none());
    }

    #[test]
    fn import_stack_under_the_dialog_scrolls_and_unticks() {
        let mut p = Panel::new(
            &SkinLookup {
                beatmap_dir: None,
                skin_dir: None,
                builtin: &[],
                hires: true,
            },
            &[],
        );
        let map = |k: u32| {
            OnlineMap::parse(&format!("x|Artist {k}|Title {k}|mapper|1|0|d|{k}|1|0|0|0")).unwrap()
        };
        let at = |m: (f32, f32), wheel: f32, pressed: bool, released: bool| In {
            items: &[],
            mouse: m,
            pressed,
            released,
            wheel,
            size: (640, 480),
            in_direct: true,
            responding: true,
            playing: false,
            quiet: false,
        };
        let mut t = 0.0;
        for _ in 0..30 {
            t += 16.0;
            p.update(t, &at((300.0, 200.0), 0.0, false, false));
        }
        p.respond_import(t, map(1), false, Some(101), false);
        p.set_stack(t, (2..=12).map(|k| (100 + k as u64, map(k))).collect());
        // Import is pinned at the list's top (70), the column 22 lower; the stack starts 12 under the dialog's last button (Cancel / View
        // Listing, 20 + 2 each from 212): 212 + 44 − 2 + 12, on screen 22 lower
        assert_eq!((p.stack_top(), p.pin_h(t + 300.0)), (Some(266.0), PIN_H));
        // (once it has slid there)
        t += 300.0;
        p.update(t + 16.0, &at((600.0, 200.0), 0.0, false, false));
        // 11 entries 40 apart: the column is 288 + 440 + 10 − 70 high in a 410 list: 258 to scroll
        assert_eq!(p.scroll.max, 258.0);
        // a press on the second stacked entry asks to untick it
        p.update(
            t + 32.0,
            &at((600.0, 288.0 + 40.0 + 10.0), 0.0, true, false),
        );
        assert_eq!(p.take_events(), [Event::Abort(103)]);
        p.update(t + 48.0, &at((600.0, 338.0), 0.0, false, true));
        // the dialog's Cancel (first in the column now, at 212 + 22 on screen) also asks to untick the dialog's set, and closes it
        let (cx, cy) = (640.0 - p.x_at(t) + 60.0, 240.0);
        p.update(t + 64.0, &at((cx, cy), 0.0, true, false));
        p.update(t + 80.0, &at((cx, cy), 0.0, false, true));
        assert_eq!(p.take_events(), [Event::Abort(101), Event::Closed]);
    }

    #[test]
    fn long_names_tick_left_with_faded_edges() {
        // a 176-unit name + the 24 gap: 30 units left a second, round after 200 units (its copy is then where it started)
        assert_eq!(
            [0.0, 1000.0, 2000.0, 6000.0, 20000.0 / 3.0]
                .map(|t| (marquee_offset(200.0, t) * 10.0).round() / 10.0),
            [0.0, 30.0, 60.0, 180.0, 0.0]
        );
        // a view from 100 to 300 px fading over 10 px each side
        assert_eq!(
            [100.0, 105.0, 110.0, 200.0, 295.0, 300.0].map(|x| edge_alpha(x, 100.0, 300.0, 10.0)),
            [0.0, 0.5, 1.0, 1.0, 0.5, 0.0]
        );
    }

    #[test]
    fn a_replaced_import_dialog_collapses_into_the_list() {
        let mut p = Panel::new(
            &SkinLookup {
                beatmap_dir: None,
                skin_dir: None,
                builtin: &[],
                hires: true,
            },
            &[],
        );
        let map = |k: u32| {
            OnlineMap::parse(&format!("x|Artist {k}|Title {k}|mapper|1|0|d|{k}|1|0|0|0")).unwrap()
        };
        // ticked: 1 (the dialog), with 9 listed under it
        p.respond_import(0.0, map(1), false, Some(1), false);
        p.set_stack(0.0, vec![(9, map(9))]);
        let top = p.stack_top().unwrap();
        assert_eq!(move_y(p.stack_y[&9], 0.0), top);
        // 2 ticked: the list arrives first (1 is still the dialog: held back), then 2's dialog
        p.set_stack(1000.0, vec![(1, map(1)), (9, map(9))]);
        assert_eq!(p.stack.iter().map(|e| e.0).collect::<Vec<_>>(), [9]);
        p.respond_import(1000.0, map(2), false, Some(2), true);
        assert_eq!(p.gone_response.as_ref().map(|g| g.2), Some(Some(1)));
        p.set_stack(1016.0, vec![(1, map(1)), (9, map(9))]);
        // 1 slides from the dialog's text down to the top slot, 9 one slot down, both over 300 ms (ease out)
        assert_eq!(p.stack_y[&1], (DIALOG_Y, top, 1000.0));
        assert_eq!((p.stack_y[&9].0, p.stack_y[&9].1), (top, top + STACK_STEP));
        let mid = move_y(p.stack_y[&1], 1150.0);
        assert!(mid > DIALOG_Y && mid < top);
        assert_eq!(
            (move_y(p.stack_y[&1], 1300.0), move_y(p.stack_y[&9], 1316.0)),
            (top, top + STACK_STEP)
        );
    }

    #[test]
    fn a_row_thumbnail_stands_in_until_the_large_one_arrives() {
        let mut p = Panel::new(
            &SkinLookup {
                beatmap_dir: None,
                skin_dir: None,
                builtin: &[],
                hires: true,
            },
            &[],
        );
        let map = OnlineMap::parse("x|A|T|mapper|1|0|d|7|1|0|0|0").unwrap();
        p.respond_import(0.0, map, false, Some(7), false);
        p.response_placeholder(
            0.0,
            7,
            Arc::new(Image {
                w: 80,
                h: 60,
                rgba: vec![255; 80 * 60 * 4],
            }),
        );
        p.preview_started(10.0, 7);
        let r = p.response.as_ref().unwrap();
        let (ta, ts) = (r.ta, r.ts);
        assert_eq!(r.thumb.as_ref().unwrap().w, 80);
        // the large one swaps in without restarting the fades
        p.response_thumb(
            300.0,
            7,
            Some(Image {
                w: 160,
                h: 120,
                rgba: vec![255; 160 * 120 * 4],
            }),
            true,
        );
        let r = p.response.as_ref().unwrap();
        assert_eq!((r.thumb.as_ref().unwrap().w, r.ta, r.ts), (160, ta, ts));
    }

    #[test]
    fn unticking_the_dialog_unfolds_the_previous_tick_with_its_thumbnail() {
        let mut p = Panel::new(
            &SkinLookup {
                beatmap_dir: None,
                skin_dir: None,
                builtin: &[],
                hires: true,
            },
            &[],
        );
        let map = |k: u32| {
            OnlineMap::parse(&format!("x|Artist {k}|Title {k}|mapper|1|0|d|{k}|1|0|0|0")).unwrap()
        };
        // 1 is the dialog with its thumbnail (preview playing: alpha 1, scale 1.2 once settled), then 2 is ticked: 1 collapses
        p.respond_import(0.0, map(1), false, Some(1), false);
        p.response_thumb(
            0.0,
            1,
            Some(Image {
                w: 1,
                h: 1,
                rgba: vec![255; 4],
            }),
            true,
        );
        p.respond_import(1000.0, map(2), false, Some(2), true);
        p.set_stack(1016.0, vec![(1, map(1))]);
        let top = p.stack_top().unwrap();
        // 2 unticked: the list empties, then 1 is the dialog again, unfolding from its entry with the thumbnail as it was (no pop)
        p.set_stack(2000.0, vec![]);
        p.respond_import(2000.0, map(1), false, Some(1), false);
        let r = p.response.as_ref().unwrap();
        // (on screen: the column is under the pinned Import)
        assert_eq!(
            (
                r.expand,
                r.thumb.is_some(),
                r.alpha(2000.0),
                r.scale(2000.0)
            ),
            (Some((top + PIN_H, 2000.0)), true, 1.0, 1.2)
        );
        // its thumbnail loading again (and the preview restarting) keeps it as it is
        p.response_thumb(
            2016.0,
            1,
            Some(Image {
                w: 1,
                h: 1,
                rgba: vec![255; 4],
            }),
            true,
        );
        let r = p.response.as_ref().unwrap();
        assert_eq!((r.alpha(2100.0), r.scale(2100.0)), (1.0, 1.2));
        // a new tick replacing it unfolds in place (its text at the dialog's) while 1 collapses; the first dialog just opens
        p.respond_import(3000.0, map(3), false, Some(3), true);
        assert_eq!(
            p.response.as_ref().unwrap().expand,
            Some((DIALOG_Y, 3000.0))
        );
        // a plain click's dialog (nothing ticked) replacing it just opens: no unfold, no collapse
        p.respond_import(4000.0, map(4), false, Some(4), false);
        assert!(
            p.response.as_ref().unwrap().expand.is_none()
                && p.gone_response.as_ref().unwrap().2.is_none()
        );
        let mut q = Panel::new(
            &SkinLookup {
                beatmap_dir: None,
                skin_dir: None,
                builtin: &[],
                hires: true,
            },
            &[],
        );
        q.respond_import(0.0, map(1), false, Some(1), false);
        assert!(q.response.as_ref().unwrap().expand.is_none());
    }

    #[test]
    fn the_column_scrollbar_is_drawn_over_the_dialogs() {
        let mut p = Panel::new(
            &SkinLookup {
                beatmap_dir: None,
                skin_dir: None,
                builtin: &[],
                hires: true,
            },
            &[],
        );
        let map = |k: u32| {
            OnlineMap::parse(&format!("x|Artist {k}|Title {k}|mapper|1|0|d|{k}|1|0|0|0")).unwrap()
        };
        let at = |m: (f32, f32)| In {
            items: &[],
            mouse: m,
            pressed: false,
            released: false,
            wheel: 0.0,
            size: (640, 480),
            in_direct: true,
            responding: true,
            playing: false,
            quiet: false,
        };
        let mut t = 0.0;
        for _ in 0..30 {
            t += 16.0;
            p.update(t, &at((300.0, 200.0)));
        }
        p.respond_import(t, map(1), false, Some(1), false);
        p.response_thumb(
            t,
            1,
            Some(osm_assets::Image {
                w: 4,
                h: 4,
                rgba: vec![255; 64],
            }),
            false,
        );
        p.set_stack(t, (2..=12).map(|k| (k as u64, map(k))).collect());
        // the mouse over the list shows the thumb (50 ms)
        for _ in 0..10 {
            t += 16.0;
            p.update(t, &at((600.0, 200.0)));
        }
        let mut cv = Canvas::new(640, 480, 0);
        p.draw(&mut cv, t, false);
        // the column's clip ends right after the thumb: a white 6-wide rect, after the dialog's image
        let end = cv
            .cmds
            .iter()
            .rposition(|c| matches!(c, Cmd::Clip(None)))
            .unwrap();
        assert!(
            matches!(&cv.cmds[end - 1], Cmd::Tris { rgb, pts, .. } if *rgb == [255.0; 3] && ((pts[1].0 - pts[0].0) - 6.0).abs() < 0.01)
        );
        let image = cv
            .cmds
            .iter()
            .position(|c| matches!(c, Cmd::Sprite { img, .. } if img.w == 4))
            .unwrap();
        assert!(image < end - 1);
    }
}
