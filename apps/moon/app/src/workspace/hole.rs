//! The browser engine is a child window, and GPUI composes its own surface
//! over child windows. So Moon's window is transparent, and everything
//! that paints a background paints around the page's rectangle: a hole
//! the engine shows through.

use gpui::{Bounds, ContentMask, Pixels, Window};
use std::cell::Cell;

thread_local! {
    static HOLE: Cell<Option<Bounds<Pixels>>> = const { Cell::new(None) };
}

/// Where the page is now (None when no page is showing).
pub fn get() -> Option<Bounds<Pixels>> {
    HOLE.with(|h| h.get())
}

/// Set the page's rectangle; true when it changed.
pub fn set(b: Option<Bounds<Pixels>>) -> bool {
    HOLE.with(|h| {
        let changed = h.get() != b;
        h.set(b);
        changed
    })
}

/// Run `paint` over `bounds` except the hole: up to four strips around it.
pub fn paint_around(
    bounds: Bounds<Pixels>,
    window: &mut Window,
    mut paint: impl FnMut(&mut Window),
) {
    let Some(hole) = get().filter(|h| !h.intersect(&bounds).is_empty()) else {
        paint(window);
        return;
    };
    let strips = [
        // above
        Bounds::from_corners(bounds.origin, gpui::point(bounds.right(), hole.top())),
        // below
        Bounds::from_corners(
            gpui::point(bounds.left(), hole.bottom()),
            bounds.bottom_right(),
        ),
        // left
        Bounds::from_corners(
            gpui::point(bounds.left(), hole.top()),
            gpui::point(hole.left(), hole.bottom()),
        ),
        // right
        Bounds::from_corners(
            gpui::point(hole.right(), hole.top()),
            gpui::point(bounds.right(), hole.bottom()),
        ),
    ];
    for s in strips {
        let s = s.intersect(&bounds);
        if s.size.width > gpui::px(0.) && s.size.height > gpui::px(0.) {
            window.with_content_mask(Some(ContentMask { bounds: s }), |w| paint(w));
        }
    }
}

/// Round the page's corners where they meet a card's rounded corners:
/// Moon's surface sits over the engine's window, so painting the card's
/// colour into each corner pocket (a quarter-circle's outside) clips the
/// page to the card's shape. `card` is the card's inside (within its
/// border) and `radius` that inside's corner radius.
pub fn round_corners(card: Bounds<Pixels>, radius: f32, fill: gpui::Hsla, window: &mut Window) {
    let Some(hole) = get() else { return };
    if radius <= 0.0 {
        return;
    }
    let r = gpui::px(radius);
    // Wide enough that the ring covers the square corner (r * (sqrt 2 - 1)).
    let band = gpui::px((radius * 0.5).ceil() + 1.0);
    let near = |a: Pixels, b: Pixels| (f32::from(a) - f32::from(b)).abs() < 1.5;
    let corners = [
        (
            hole.origin,
            card.origin,
            gpui::point(gpui::px(0.), gpui::px(0.)),
        ),
        (
            hole.top_right(),
            card.top_right(),
            gpui::point(-r, gpui::px(0.)),
        ),
        (
            hole.bottom_left(),
            card.bottom_left(),
            gpui::point(gpui::px(0.), -r),
        ),
        (
            hole.bottom_right(),
            card.bottom_right(),
            gpui::point(-r, -r),
        ),
    ];
    let ring = gpui::quad(
        Bounds::from_corners(
            gpui::point(hole.left() - band, hole.top() - band),
            gpui::point(hole.right() + band, hole.bottom() + band),
        ),
        r + band,
        gpui::transparent_black(),
        band,
        fill,
        gpui::BorderStyle::Solid,
    );
    for (h, c, shift) in corners {
        if !(near(h.x, c.x) && near(h.y, c.y)) {
            continue;
        }
        let pocket = Bounds::new(h + shift, gpui::size(r, r));
        window.with_content_mask(Some(ContentMask { bounds: pocket }), |w| {
            w.paint_quad(ring.clone())
        });
    }
}
