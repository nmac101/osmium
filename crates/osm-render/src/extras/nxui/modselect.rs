//! osmium's NXUI interface in the mod selection: instead of darkening the whole screen, it sits in a panel like the chat's (what's
//! behind it blurred, under a black gradient) that slides up from the bottom, as tall as its contents, over the screen darkened as behind
//! Options; a click above it closes it. In song select it comes from behind the bottom bar. A child of `modselect`.
use super::*;

/// How long the panel takes to slide in / out (OutQuint).
const SLIDE_MS: f64 = 400.0;

/// `pressed`'s index for the "+" (after the two options).
pub(super) const NXUI_MORE: usize = 2;

impl ModSelect {
    /// The add-on mods as one more row like stable's (full size, on the same grid), six a row (they'd run into the speed slider).
    pub(super) const NXUI_ADDON_GRID: (usize, f32, f32, f32) = (6, 1.0, 180.0, 60.0);

    /// The "+" after the add-on mods, leading to Options' Add-ons section: a slot without a key, its icon a half-transparent white "+" in
    /// a dashed square the size of the default skin's mod icons, the same whatever the skin.
    pub(super) fn nxui_more() -> AddonSlot {
        static ICON: std::sync::OnceLock<Arc<Image>> = std::sync::OnceLock::new();
        // (texels of a 2x sprite)
        const SIZE: u32 = 132;
        const SIDE: f32 = 126.0;
        let img = ICON.get_or_init(|| {
            // `v` px inside an edge, smoothed over a pixel
            let cover = |v: f32| (v + 0.5).clamp(0.0, 1.0);
            let rgba = (0..SIZE * SIZE)
                .flat_map(|i| {
                    let [dx, dy] =
                        [i % SIZE, i / SIZE].map(|v| (v as f32 + 0.5 - SIZE as f32 / 2.0).abs());
                    let (near, far) = (dx.min(dy), dx.max(dy));
                    let plus = cover(33.0 - far) * cover(6.5 - near);
                    // an L round each corner and a dash in the middle of each side
                    let inside = SIDE / 2.0 - far;
                    let outline = cover(inside)
                        * cover(8.5 - inside)
                        * cover(0.18 * SIDE - near).max(cover(near - 0.3 * SIDE));
                    [
                        255,
                        255,
                        255,
                        (plus.max(outline) * 0.5 * 255.0).round() as u8,
                    ]
                })
                .collect();
            Arc::new(Image {
                w: SIZE,
                h: SIZE,
                rgba,
            })
        });
        let sp = Some(Sp {
            img: img.clone(),
            scale: 2,
        });
        AddonSlot {
            key: String::new(),
            name: "Opens the Add-ons section in Options.".into(),
            description: String::new(),
            on: false,
            sp,
            scale: Tw::at(1.0),
            rot: Tw::at(0.0),
            light: Tw::at(0.0),
        }
    }

    /// Whether the "+" was clicked since the last call.
    pub fn take_open_addons(&mut self) -> bool {
        std::mem::take(&mut self.nxui_addons)
    }

    /// How far down (virtual units) the contents are drawn: the panel's top on screen, sliding in from below as it opens and back
    /// down as it closes. `None` without NXUI.
    pub(super) fn nxui_dy(&mut self, now: f64, size: (usize, usize)) -> Option<f32> {
        if !crate::extras::nxui::on() {
            return None;
        }
        let (_, y0) = self.rows(size);
        // as tall as its icons, over the bottom bar
        let height = (self.nxui_icons_bottom(y0) + 10.0 + self.nxui_bar).min(480.0);
        Some(480.0 - height * self.nxui_shown(now, SLIDE_MS)?)
    }

    /// How open it is, 0 to 1, over `ms` either way (closing starts from where the opening had got to).
    fn nxui_shown(&self, now: f64, ms: f64) -> Option<f32> {
        let q = |t: f64| crate::extras::nxui::out_quint(t / ms);
        let at = self.open?;
        Some(match self.closed {
            Some((t, _)) => q(t - at) * (1.0 - q(now - t)),
            None => q(now - at),
        })
    }

    /// Closed and off the screen: nothing of it is drawn any more, or the bottom bar would stay lifted over the chat.
    pub(super) fn nxui_gone(&self, now: f64) -> bool {
        crate::extras::nxui::on() && self.nxui_slid_out(now)
    }

    pub(super) fn nxui_slid_out(&self, now: f64) -> bool {
        self.closed.is_some_and(|(t, _)| now - t >= 500.0)
    }

    /// Takes song select's bottom bar, with all that's on it, out of `cv` to draw over the panel, and notes how high its solid part is
    /// (0 on a screen without one).
    pub(super) fn nxui_take_bar(&mut self, cv: &mut Canvas) -> Vec<Cmd> {
        let ranges = std::mem::take(&mut cv.bar);
        self.nxui_bar = match ranges.first().map(|b| &cv.cmds[b.clone()]) {
            Some([Cmd::Sprite { img, h, .. }, ..]) => {
                (h * 480.0 / cv.h as f32 * (1.0 - nxui_margins(img, true).0)).min(90.0)
            }
            // a skin without the bar's sprite: its buttons' height
            Some(_) => 54.0,
            // (closing over another screen, the play a click on the cookie started: as it was)
            None if self.closed.is_some() => self.nxui_bar,
            None => 0.0,
        };
        // (nothing's clipped there, so an unclip does nothing)
        ranges
            .into_iter()
            .flatten()
            .map(|i| std::mem::replace(&mut cv.cmds[i], Cmd::Clip(None)))
            .collect()
    }

    /// How far up the panel is (0 to 1), for song select's cookie.
    pub fn nxui_up(&self, now: f64) -> f32 {
        if crate::extras::nxui::on() {
            self.nxui_shown(now, SLIDE_MS).unwrap_or(0.0)
        } else {
            0.0
        }
    }

    /// The multiplier's colour kept on what it is at the speed the slider has set (it only follows the mods otherwise).
    pub(super) fn nxui_recolour(&mut self, now: f64, mods: i32) {
        if !crate::extras::nxui::on() {
            return;
        }
        let c = self.mult_colour(mods);
        for (t, c) in self.mult.iter_mut().zip(c) {
            if t.to != c / 255.0 {
                t.go(now, c / 255.0, 120.0, false)
            }
        }
    }

    /// One of the bottom bar's buttons was clicked: the panel closes.
    pub fn nxui_dismiss(&mut self, now: f64) {
        if self.active() {
            self.close(now, None)
        }
    }

    /// A press above the panel (`y` from its top) closes it, as beside Options.
    pub(super) fn nxui_click_outside(&mut self, press: i32, y: f32, now: f64) -> bool {
        if press & 3 == 0 || y >= 0.0 {
            return false;
        }
        crate::click::landed();
        self.close(now, None);
        true
    }

    /// The speed slider's line (x, centre y, length) with NXUI: in the middle of the space right of the icons (they end
    /// at 400 at most), level with Double Time's row (its label above it,
    /// its warning below).
    pub(super) fn nxui_speed_bar(y0: f32, vw: f32) -> Option<(f32, f32, f32)> {
        crate::extras::nxui::on().then(|| {
            (
                (400.0 + crate::width_scaled(vw) - extras::SPEED_W) / 2.0,
                y0 + 60.0,
                extras::SPEED_W,
            )
        })
    }

    /// The bottom of the icon rows (virtual units): the Special row's, or the last add-on row's.
    pub(super) fn nxui_icons_bottom(&self, y0: f32) -> f32 {
        let (cols, _, y, row) = Self::NXUI_ADDON_GRID;
        match self.addon.len().div_ceil(cols) {
            0 => y0 + 150.0,
            n => y0 + y + row * (n - 1) as f32 + 30.0,
        }
    }

    /// Reset All Mods and Close as FontAwesome icons (undo, times).
    pub(super) const NXUI_ICONS: [&str; 2] = ["\u{f0e2}", "\u{f00d}"];

    /// The centre of an icon's bright pixels (its shadow and line spacing left out), in its image's pixels.
    pub(super) fn nxui_ink_centre(t: &Image) -> (f32, f32) {
        let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
        for (i, p) in t.rgba.chunks_exact(4).enumerate() {
            if p[0] > 128 && p[3] > 128 {
                let (x, y) = (i as u32 % t.w, i as u32 / t.w);
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x);
                y1 = y1.max(y)
            }
        }
        if x0 > x1 {
            return (t.w as f32 / 2.0, t.h as f32 / 2.0);
        }
        ((x0 + x1 + 1) as f32 / 2.0, (y0 + y1 + 1) as f32 / 2.0)
    }

    /// Option `k`'s button (x, y, width, height), with NXUI: at the left of the score multiplier's line, 32 high and as wide as makes
    /// its visible part a square (the sprites have clear margins), the first lined up with the mod icons' left edge.
    pub(super) fn nxui_option(&self, k: usize, y0: f32) -> Option<(f32, f32, f32, f32)> {
        if !crate::extras::nxui::on() {
            return None;
        }
        const H: f32 = 32.0;
        let (mut cap, mut left, mut right, mut side) = (0.0, 0.0, 0.0, H);
        if let Some((l, m, r)) = &self.caps {
            cap = l.img.w as f32 / l.img.h as f32 * H;
            (left, right) = (
                nxui_margins(&l.img, false).0 * cap,
                nxui_margins(&r.img, false).1 * cap,
            );
            let (top, bottom) = nxui_margins(&m.img, true);
            side = H * (1.0 - top - bottom);
        }
        // the multiplier is centred at top − 20, top = y0 − 35
        Some((
            20.0 - left + (side + 13.0) * k as f32,
            y0 - 55.0 - H / 2.0,
            (left + side + right).max(2.0 * cap),
            H,
        ))
    }

    /// The panel's background (what's behind it blurred, under black from 0 at its top to 0.75 at the bottom, as Options' column
    /// from its right to its left), from `top` (virtual units) to the screen's bottom, over the screen darkened to half and with a soft
    /// shadow above its edge (both as Options').
    pub(super) fn nxui_panel(&self, cv: &mut Canvas, top: f32, now: f64) {
        static RAMP: std::sync::OnceLock<Arc<Image>> = std::sync::OnceLock::new();
        let (w, h) = (cv.w as f32, cv.h as f32);
        let (y, sh) = (top * h / 480.0, 20.0 * h / 480.0);
        let shown = self.nxui_shown(now, 500.0).unwrap_or(0.0);
        crate::extras::nxui::push_behind(cv, 0.0, 0.5 * shown);
        let img = RAMP.get_or_init(|| {
            Arc::new(Image {
                w: 1,
                h: 64,
                rgba: (0..64)
                    .flat_map(|y| [0, 0, 0, ((y as f32 + 0.5) / 64.0 * 255.0).round() as u8])
                    .collect(),
            })
        });
        // black over (y0, y1), 0 at the top to `alpha` at the bottom
        let ramp = |cv: &mut Canvas, y0: f32, y1: f32, alpha: f32| {
            cv.cmds.push(Cmd::Sprite {
                img: img.clone(),
                cx: w / 2.0,
                cy: (y0 + y1) / 2.0,
                w,
                h: y1 - y0,
                ang: 0.0,
                uv: [0.0, 0.0, 1.0, 1.0],
                tint: [1.0; 3],
                alpha,
                additive: false,
            })
        };
        crate::extras::nxui::blur_behind(cv, [0.0, y, w, h], 1.0);
        ramp(cv, y, h, 0.75);
        ramp(cv, y - sh, y, 0.4 * shown);
    }
}

/// The clear margins (shares of its size) before and after the opaque part of `t` along its middle row (`down`: middle column).
fn nxui_margins(t: &Image, down: bool) -> (f32, f32) {
    let (w, h) = (t.w as usize, t.h as usize);
    let n = if down { h } else { w };
    let solid =
        |i: &usize| t.rgba[(if down { i * w + w / 2 } else { h / 2 * w + i }) * 4 + 3] > 128;
    match ((0..n).find(solid), (0..n).rfind(solid)) {
        (Some(a), Some(b)) => (a as f32 / n as f32, (n - 1 - b) as f32 / n as f32),
        _ => (0.0, 0.0),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn margins_of_a_sprite() {
        // 4 x 2, opaque in columns 1 and 2 of both rows
        let t = super::Image {
            w: 4,
            h: 2,
            rgba: [0, 255, 255, 0]
                .repeat(2)
                .into_iter()
                .flat_map(|a| [255, 255, 255, a])
                .collect(),
        };
        assert_eq!(
            (
                super::nxui_margins(&t, false),
                super::nxui_margins(&t, true)
            ),
            ((0.25, 0.25), (0.0, 0.0))
        );
    }

    /// The "+" closes the dialog and asks for the add-ons once it's released, not while it's held; it's no mod to switch.
    #[test]
    fn more_opens_the_addons_on_release() {
        use super::*;
        let res = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        if b.is_empty() {
            return eprintln!("skip: no assets");
        }
        let mut s = ModSelect::new(
            &SkinLookup {
                beatmap_dir: None,
                skin_dir: None,
                builtin: &b,
                hires: false,
            },
            &b,
        );
        let mut mods = 0;
        s.show(0.0, &mut mods, 0, String::new());
        s.addon = vec![ModSelect::nxui_more()];
        let y0 = s.rows((640, 480)).1;
        let mut step = |s: &mut ModSelect, t: f64, buttons: i32| {
            s.update(
                t,
                &In {
                    mouse: ModSelect::addon_centre(0, y0),
                    buttons,
                    key: None,
                    shift: false,
                },
                (640, 480),
                &Bindings::defaults(),
                &mut mods,
            )
        };
        step(&mut s, 500.0, 1);
        assert!(s.active() && !s.take_open_addons());
        step(&mut s, 520.0, 0);
        assert!(
            !s.active()
                && s.take_open_addons()
                && !s.take_open_addons()
                && s.take_addon_toggles().is_empty()
        );
    }
}
