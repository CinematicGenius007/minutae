//! macOS "island": the dictation HUD and the call prompt hang from the top centre of
//! the screen, under the camera notch, as one black shape that grows out of it.
//! On a Mac without a notch the same shape hangs from the middle of the menu bar.
//!
//! The geometry is pure and tested here; only `top_area` talks to AppKit. The page
//! learns its mode from `script`, run in the window each time it is placed.

/// The strip at the top of a screen the island grows out of, in points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TopArea {
    /// Width of the camera housing; 0 on a screen without a notch.
    pub notch_width: f64,
    /// Height of the notch, or of the menu bar on a screen without one.
    pub height: f64,
}

impl TopArea {
    pub fn has_notch(&self) -> bool {
        self.notch_width > 0.0
    }
}

/// Room below the island for its shadow, so it is not clipped by the window edge.
const SHADOW_ROOM: f64 = 24.0;
/// The menu bar height used when the screen reports none (a full-screen space).
const FALLBACK_BAR: f64 = 24.0;

/// Window frame (x, y, width, height), in logical points, for an island window whose
/// content is `content` (width, height) on a screen at `origin` with `screen_width`.
/// The window is flush with the top of the screen and centred under the notch; it is
/// at least as wide as the notch so the shape can start from it.
pub fn frame(
    origin: (f64, f64),
    screen_width: f64,
    top: TopArea,
    content: (f64, f64),
) -> (f64, f64, f64, f64) {
    let height = if top.height > 0.0 {
        top.height
    } else {
        FALLBACK_BAR
    };
    let w = content.0.max(top.notch_width + 2.0 * SHADOW_ROOM);
    let h = height + content.1 + SHADOW_ROOM;
    (origin.0 + (screen_width - w) / 2.0, origin.1, w, h)
}

/// The script that tells the page it is an island and how big the notch is.
pub fn script(top: TopArea) -> String {
    let height = if top.height > 0.0 {
        top.height
    } else {
        FALLBACK_BAR
    };
    format!(
        "(()=>{{const r=document.documentElement;r.dataset.island='{}';\
         r.style.setProperty('--notch-w','{}px');r.style.setProperty('--notch-h','{}px');}})()",
        if top.has_notch() { "notch" } else { "bar" },
        top.notch_width.round(),
        height.round(),
    )
}

/// The notch or menu-bar strip of the screen whose left edge and size match the
/// monitor (logical points). Must run on the main thread; `None` off it.
#[cfg(target_os = "macos")]
pub fn top_area(x: f64, width: f64, height: f64) -> Option<TopArea> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSScreen;

    let mtm = MainThreadMarker::new()?;
    let screens = NSScreen::screens(mtm);
    let close = |a: f64, b: f64| (a - b).abs() < 1.0;
    let screen = screens.iter().find(|s| {
        let f = s.frame();
        close(f.origin.x, x) && close(f.size.width, width) && close(f.size.height, height)
    })?;
    let frame = screen.frame();
    let inset = screen.safeAreaInsets().top;
    if inset > 0.0 {
        let left = screen.auxiliaryTopLeftArea().size.width;
        let right = screen.auxiliaryTopRightArea().size.width;
        let notch = frame.size.width - left - right;
        if notch > 0.0 && notch < frame.size.width {
            return Some(TopArea {
                notch_width: notch,
                height: inset,
            });
        }
    }
    let visible = screen.visibleFrame();
    let bar = (frame.origin.y + frame.size.height) - (visible.origin.y + visible.size.height);
    Some(TopArea {
        notch_width: 0.0,
        height: bar.max(0.0),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOTCH: TopArea = TopArea {
        notch_width: 200.0,
        height: 32.0,
    };
    const BAR: TopArea = TopArea {
        notch_width: 0.0,
        height: 24.0,
    };

    #[test]
    fn island_hangs_from_the_top_centre() {
        let (x, y, w, h) = frame((0.0, 0.0), 1512.0, NOTCH, (400.0, 56.0));
        assert_eq!((x, y, w, h), (556.0, 0.0, 400.0, 32.0 + 56.0 + SHADOW_ROOM));
    }

    #[test]
    fn island_follows_a_second_screen() {
        let (x, y, ..) = frame((1512.0, -200.0), 1920.0, BAR, (400.0, 56.0));
        assert_eq!((x, y), (1512.0 + 760.0, -200.0));
    }

    #[test]
    fn island_is_never_narrower_than_the_notch() {
        let wide = TopArea {
            notch_width: 380.0,
            height: 38.0,
        };
        let (_, _, w, _) = frame((0.0, 0.0), 1728.0, wide, (300.0, 56.0));
        assert_eq!(w, 380.0 + 2.0 * SHADOW_ROOM);
    }

    #[test]
    fn a_full_screen_space_still_leaves_room_for_the_bar() {
        let none = TopArea {
            notch_width: 0.0,
            height: 0.0,
        };
        let (_, _, _, h) = frame((0.0, 0.0), 1440.0, none, (400.0, 56.0));
        assert_eq!(h, FALLBACK_BAR + 56.0 + SHADOW_ROOM);
    }

    #[test]
    fn script_names_the_mode_and_sizes() {
        let s = script(NOTCH);
        assert!(s.contains("dataset.island='notch'"), "{s}");
        assert!(s.contains("'--notch-w','200px'"), "{s}");
        assert!(s.contains("'--notch-h','32px'"), "{s}");
        assert!(script(BAR).contains("dataset.island='bar'"));
    }
}
