//! The theme's dithered picture behind a document card: the card's slice
//! of one window-wide scene (so cards side by side line up into a single
//! picture), made off the UI thread and drawn under a cover of the card's
//! own colour, exactly as Orbit draws it behind a terminal pane.

use gpui::{Bounds, Pixels, RenderImage, Window};
use std::{
    cell::Cell,
    rc::Rc,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};
use univrs_ui::backdrop::{self, Look, Slice};

/// What a card's picture needs this frame.
pub enum Want {
    Nothing,
    /// A new picture is wanted but waits to settle: look again shortly.
    Settling,
    /// Make this picture now. The job skips itself if a newer one for the
    /// same card is queued by the time it would start (the ticket).
    Start(Look, Slice, Ticket),
}

/// A card's render job number: dragging queues a job per frame, and only
/// the newest is worth making, as in Orbit.
#[derive(Clone)]
pub struct Ticket(Arc<AtomicU64>, u64);

impl Ticket {
    /// Still the newest job for its card?
    pub fn current(&self) -> bool {
        self.0.load(Ordering::Relaxed) == self.1
    }
}

/// A new look (a theme or scene change, not a new size) waits this long, so
/// stepping through themes doesn't render each one.
const SETTLE: Duration = Duration::from_millis(150);

#[derive(Default)]
pub struct Backdrop {
    image: Option<(Look, Slice, Arc<RenderImage>)>,
    pending: Option<(Look, Slice)>,
    retired: Vec<Arc<RenderImage>>,
    /// Where the card was last painted (layout happens after render).
    pub bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// The window's size when those bounds were painted.
    pub painted_in: Rc<Cell<Option<gpui::Size<Pixels>>>>,
    /// When a new look was first wanted: it waits to settle.
    wanted: Option<(Look, Instant)>,
    /// The newest render job's number.
    jobs: Arc<AtomicU64>,
    /// After a theme change the old picture dims out while the new one is
    /// made, then the new one rises in (as in Orbit).
    fade: Fade,
}

#[derive(Clone, Copy, Default)]
enum Fade {
    #[default]
    Still,
    /// The old picture going (since when).
    Dimming(Instant),
    /// The new one arriving (since when, and how hidden it started).
    Rising(Instant, f32),
}

impl Fade {
    const DIM_MS: f32 = 160.0;
    const RISE_MS: f32 = 360.0;

    /// 0 shows the picture fully, 1 hides it.
    fn level(self) -> f32 {
        match self {
            Fade::Still => 0.0,
            Fade::Dimming(at) => (at.elapsed().as_secs_f32() * 1000.0 / Self::DIM_MS).min(1.0),
            Fade::Rising(at, from) => {
                let t = (at.elapsed().as_secs_f32() * 1000.0 / Self::RISE_MS).min(1.0);
                from * (1.0 - t * t * (3.0 - 2.0 * t))
            }
        }
    }

    fn moving(self) -> bool {
        match self {
            Fade::Still => false,
            Fade::Dimming(at) => at.elapsed().as_secs_f32() * 1000.0 < Self::DIM_MS,
            Fade::Rising(at, _) => at.elapsed().as_secs_f32() * 1000.0 < Self::RISE_MS,
        }
    }
}

/// Pictures shared by every card: tabs over the same theme in the same
/// place show the same slice of the scene, so it's made once. Freed from
/// the GPU atlas only when no card and no cache entry holds it.
#[derive(Default)]
pub struct Pictures {
    list: Vec<(Look, Slice, Arc<RenderImage>)>,
}

/// More pictures than this and the oldest goes. Room for every pane of a
/// large grid, each with its own slice.
const KEEP: usize = 12;

impl Pictures {
    pub fn get(&self, look: Look, slice: Slice) -> Option<Arc<RenderImage>> {
        self.list
            .iter()
            .find(|(l, s, _)| *l == look && *s == slice)
            .map(|(.., i)| i.clone())
    }

    /// Keep a finished picture. Pictures of another look (the theme
    /// changed), pictures made for another window size (the window was
    /// resized: each is about the window's size, and a drag leaves one per
    /// size it passed through), and the oldest past [`KEEP`] are handed back
    /// to free.
    pub fn put(
        &mut self,
        look: Look,
        slice: Slice,
        img: Arc<RenderImage>,
    ) -> Vec<Arc<RenderImage>> {
        let mut out = Vec::new();
        let mut kept = Vec::with_capacity(self.list.len() + 1);
        for (l, s, i) in self.list.drain(..) {
            if l != look || s == slice || s.window != slice.window {
                out.push(i);
            } else {
                kept.push((l, s, i));
            }
        }
        kept.push((look, slice, img));
        while kept.len() > KEEP {
            out.push(kept.remove(0).2);
        }
        self.list = kept;
        out
    }

    /// Everything, for freeing (the backdrop was turned off).
    pub fn take_all(&mut self) -> Vec<Arc<RenderImage>> {
        self.list.drain(..).map(|(.., i)| i).collect()
    }
}

/// Free a picture from the GPU atlas, unless a card or the cache still
/// holds it (it is freed by whichever lets go last).
pub fn release(img: Arc<RenderImage>, window: &mut Window) {
    if Arc::strong_count(&img) == 1 {
        let _ = window.drop_image(img);
    }
}

impl Backdrop {
    /// Let go of pictures replaced since the last frame.
    pub fn drop_retired(&mut self, window: &mut Window) {
        for old in self.retired.drain(..) {
            release(old, window);
        }
    }

    /// The slice this card needs now, if it has been laid out.
    pub fn slice(&self, window: &Window) -> Option<Slice> {
        let b = self.bounds.get()?;
        let s = window.scale_factor();
        let view = window.viewport_size();
        let dev = |v: Pixels| (f32::from(v) * s).round().max(0.0) as u32;
        let slice = Slice {
            window: (dev(view.width), dev(view.height)),
            origin: (dev(b.origin.x), dev(b.origin.y)),
            size: (dev(b.size.width), dev(b.size.height)),
        };
        (slice.size.0 > 0 && slice.size.1 > 0).then_some(slice)
    }

    /// The window changed size since the card was laid out: its bounds are
    /// last frame's, so a picture made from them would be wrong (and
    /// replaced a frame later). Draw the current one and wait.
    pub fn stale(&self, window: &Window) -> bool {
        self.painted_in
            .get()
            .is_some_and(|v| v != window.viewport_size())
    }

    pub fn matches(&self, look: Look, slice: Slice) -> bool {
        self.image
            .as_ref()
            .is_some_and(|(l, s, _)| *l == look && *s == slice)
    }

    /// The picture on hand, whatever it was made for.
    pub fn current(&self) -> Option<(Slice, Arc<RenderImage>)> {
        self.image.as_ref().map(|(_, s, i)| (*s, i.clone()))
    }

    /// The picture to draw now (possibly last frame's while a new one is
    /// made), and the job to start, if any.
    pub fn want(&mut self, look: Look, slice: Slice) -> (Option<(Slice, Arc<RenderImage>)>, Want) {
        let current = self.image.as_ref().map(|(_, s, i)| (*s, i.clone()));
        let fresh = self.matches(look, slice);
        // A new picture, not just a new size: the old one dims out first.
        if self.image.as_ref().is_some_and(|(l, ..)| *l != look)
            && !matches!(self.fade, Fade::Dimming(_))
        {
            self.fade = Fade::Dimming(Instant::now());
        }
        if fresh || self.pending == Some((look, slice)) {
            return (current, Want::Nothing);
        }
        // A new size starts at once, every frame of a drag, as Orbit does:
        // the queued jobs it replaces skip themselves. Only a new look waits
        // to settle.
        let new_look = self.image.as_ref().is_some_and(|(l, ..)| *l != look);
        if new_look && !univrs_ui::still() {
            let since = match self.wanted {
                Some((l, t)) if l == look => t,
                _ => {
                    let now = Instant::now();
                    self.wanted = Some((look, now));
                    now
                }
            };
            if since.elapsed() < SETTLE {
                return (current, Want::Settling);
            }
        }
        self.pending = Some((look, slice));
        let n = self.jobs.fetch_add(1, Ordering::Relaxed) + 1;
        (
            current,
            Want::Start(look, slice, Ticket(self.jobs.clone(), n)),
        )
    }

    /// How long a settling picture has left.
    pub fn settle_left(&self) -> Duration {
        self.wanted
            .map(|(_, t)| SETTLE.saturating_sub(t.elapsed()))
            .unwrap_or(SETTLE)
            + Duration::from_millis(5)
    }

    /// A picture finished.
    pub fn land(&mut self, look: Look, slice: Slice, img: Option<Arc<RenderImage>>) {
        if self.pending != Some((look, slice)) {
            return;
        }
        self.pending = None;
        if self.image.as_ref().is_some_and(|(l, ..)| *l != look) {
            self.fade = Fade::Rising(Instant::now(), self.fade.level());
        }
        if let Some(img) = img {
            if let Some((.., old)) = self.image.replace((look, slice, img)) {
                self.retired.push(old);
            }
        }
    }

    /// How hidden the picture is this frame (0 shows it fully), and
    /// whether it is still fading.
    pub fn hidden(&mut self) -> (f32, bool) {
        if univrs_ui::still() {
            self.fade = Fade::Still;
            return (0.0, false);
        }
        let level = self.fade.level();
        let moving = self.fade.moving();
        if !moving && matches!(self.fade, Fade::Rising(..)) {
            self.fade = Fade::Still;
        }
        (level, moving)
    }

    /// Every picture this card holds, for freeing when the card goes (a
    /// dropped picture stays in the GPU atlas until it is freed).
    pub fn take_images(&mut self) -> Vec<Arc<RenderImage>> {
        let mut v = std::mem::take(&mut self.retired);
        v.extend(self.image.take().map(|(.., i)| i));
        self.pending = None;
        v
    }

    pub fn clear(&mut self) {
        if let Some((.., old)) = self.image.take() {
            self.retired.push(old);
        }
    }

    /// Make the picture (call off the UI thread).
    pub fn render(look: Look, slice: Slice) -> Option<Arc<RenderImage>> {
        backdrop::image(look, slice)
    }
}
