//! A small set of damage rects, in device pixels (ADR 0055 D2 and D4).
//!
//! The page tells the rasterizer which regions of the frame changed. It is
//! usually one rect, sometimes a few; keeping them inline means the common
//! frame carries no allocation, and a list that would grow past
//! [`RectSet::MAX`] is refused rather than spilled to the heap.

use swiftforge_display::Rect;

/// Up to 32 damage rects. The page merges before it hands the list over, so a
/// longer list means the producer is wrong, not that the raster needs more room.
#[derive(Clone, Debug)]
pub struct RectSet {
    rects: [Rect; RectSet::MAX],
    len: usize,
}

impl RectSet {
    /// The most rects a frame may damage. Past this, the producer must merge.
    pub const MAX: usize = 32;

    pub fn new() -> Self {
        RectSet {
            rects: [Rect {
                x: 0.0,
                y: 0.0,
                width: 0.0,
                height: 0.0,
            }; RectSet::MAX],
            len: 0,
        }
    }

    /// A set holding one rect.
    pub fn one(rect: Rect) -> Self {
        let mut set = RectSet::new();
        set.push(rect);
        set
    }

    /// A set holding `rects`, capped at [`Self::MAX`]. Answers how many were
    /// dropped, so a caller that overflows can say so instead of painting less
    /// than it asked for in silence.
    pub fn from_slice(rects: &[Rect]) -> (Self, usize) {
        let mut set = RectSet::new();
        for rect in rects.iter().take(RectSet::MAX) {
            set.push(*rect);
        }
        let dropped = rects.len().saturating_sub(RectSet::MAX);
        (set, dropped)
    }

    /// Add a rect. Answers `false` when the set is full and the rect was not
    /// added.
    pub fn push(&mut self, rect: Rect) -> bool {
        if self.len >= RectSet::MAX {
            return false;
        }
        self.rects[self.len] = rect;
        self.len += 1;
        true
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn iter(&self) -> std::slice::Iter<'_, Rect> {
        self.rects[..self.len].iter()
    }

    /// Whether the device pixel whose centre is `(x, y)` belongs to the set.
    ///
    /// The caller passes a pixel centre (`x as f32 + 0.5`), so a rect edge at
    /// `40.0` falls between pixel 39 and pixel 40, never through the middle of
    /// one. This is the rule the rasterizer paints by: a pixel is painted when
    /// it is inside **any** rect, never when it only sits inside the union
    /// (ADR 0055 D4).
    #[inline]
    pub fn contains(&self, x: f32, y: f32) -> bool {
        self.rects[..self.len]
            .iter()
            .any(|r| x >= r.x && y >= r.y && x < r.x + r.width && y < r.y + r.height)
    }

    /// The smallest rect containing every rect. Used only for row spans and
    /// iteration windows; painting decides per pixel with [`contains`](Self::contains).
    pub fn bounds(&self) -> Option<Rect> {
        let mut it = self.iter();
        let first = *it.next()?;
        Some(it.fold(first, |u, r| {
            let x = u.x.min(r.x);
            let y = u.y.min(r.y);
            let x1 = (u.x + u.width).max(r.x + r.width);
            let y1 = (u.y + u.height).max(r.y + r.height);
            Rect {
                x,
                y,
                width: x1 - x,
                height: y1 - y,
            }
        }))
    }

    /// The sum of the rects' areas, in device pixels. The parallel raster
    /// switches on this, so it must be the area actually painted, not the
    /// bounds' area.
    pub fn area(&self) -> usize {
        self.iter()
            .map(|r| {
                let w = r.width.max(0.0) as usize;
                let h = r.height.max(0.0) as usize;
                w * h
            })
            .sum()
    }
}

impl Default for RectSet {
    fn default() -> Self {
        RectSet::new()
    }
}

impl From<Rect> for RectSet {
    fn from(rect: Rect) -> Self {
        RectSet::one(rect)
    }
}

impl<'a> IntoIterator for &'a RectSet {
    type Item = &'a Rect;
    type IntoIter = std::slice::Iter<'a, Rect>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}
