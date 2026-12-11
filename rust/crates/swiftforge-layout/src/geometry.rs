//! Geometry primitives.

/// An axis-aligned rectangle in CSS pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    pub fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    pub fn right(&self) -> f32 {
        self.x + self.width
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.height
    }
}

/// One corner's radii: horizontal and vertical. Equal values make a circular
/// corner; unequal ones make an ellipse, as `border-radius: 10px / 20px` asks.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Corner {
    pub x: f32,
    pub y: f32,
}

/// The four corner radii of a border box: top-left, top-right, bottom-right,
/// bottom-left, in paint order.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Corners {
    pub tl: Corner,
    pub tr: Corner,
    pub br: Corner,
    pub bl: Corner,
}

impl Corners {
    /// The same radius at every corner, circular.
    pub fn uniform(radius: f32) -> Self {
        let c = Corner {
            x: radius,
            y: radius,
        };
        Corners {
            tl: c,
            tr: c,
            br: c,
            bl: c,
        }
    }

    /// The largest radius on either axis. Clips and the dash pattern still keep
    /// one number, and this is the one that never leaves a corner uncovered.
    pub fn max(&self) -> f32 {
        [self.tl, self.tr, self.br, self.bl]
            .iter()
            .map(|c| c.x.max(c.y))
            .fold(0.0, f32::max)
    }

    pub fn is_zero(&self) -> bool {
        self.max() <= 0.0
    }

    /// Every corner grows by `(dx, dy)` without going below zero: a shadow with
    /// a positive spread widens its arcs by the same amount as its rect.
    pub fn grown(&self, dx: f32, dy: f32) -> Self {
        let grow = |c: Corner| Corner {
            x: (c.x + dx).max(0.0),
            y: (c.y + dy).max(0.0),
        };
        Corners {
            tl: grow(self.tl),
            tr: grow(self.tr),
            br: grow(self.br),
            bl: grow(self.bl),
        }
    }

    /// Every radius multiplied by one factor: a device-pixel scale, or the
    /// factor CSS applies when two radii on a side overrun it.
    pub fn scaled(&self, factor: f32) -> Self {
        let scale = |c: Corner| Corner {
            x: c.x * factor,
            y: c.y * factor,
        };
        Corners {
            tl: scale(self.tl),
            tr: scale(self.tr),
            br: scale(self.br),
            bl: scale(self.bl),
        }
    }

    /// The corner radii of the padding box, given the four border widths: each
    /// corner loses the borders that meet it on its own axes.
    pub fn inset(&self, top: f32, right: f32, bottom: f32, left: f32) -> Self {
        let shrink = |c: Corner, dx: f32, dy: f32| Corner {
            x: (c.x - dx).max(0.0),
            y: (c.y - dy).max(0.0),
        };
        Corners {
            tl: shrink(self.tl, left, top),
            tr: shrink(self.tr, right, top),
            br: shrink(self.br, right, bottom),
            bl: shrink(self.bl, left, bottom),
        }
    }

    /// CSS scales every radius down by one factor when two radii on a side add
    /// up to more than that side, so the corner arcs never cross.
    pub fn fit(&self, width: f32, height: f32) -> Self {
        let ratio = |sum: f32, side: f32| {
            if sum > side && sum > 0.0 {
                (side / sum).max(0.0)
            } else {
                1.0
            }
        };
        let factor = ratio(self.tl.x + self.tr.x, width)
            .min(ratio(self.bl.x + self.br.x, width))
            .min(ratio(self.tl.y + self.bl.y, height))
            .min(ratio(self.tr.y + self.br.y, height))
            .min(1.0);
        if factor >= 1.0 {
            return *self;
        }
        let scale = |c: Corner| Corner {
            x: c.x * factor,
            y: c.y * factor,
        };
        Corners {
            tl: scale(self.tl),
            tr: scale(self.tr),
            br: scale(self.br),
            bl: scale(self.bl),
        }
    }
}

/// One authored radius: a resolved length, or a fraction of the box's own
/// width (horizontal) or height (vertical). A percentage can only be resolved
/// when the box has its final size, so it waits in this form.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RadiusLength {
    Px(f32),
    Percent(f32),
}

/// A `border-radius` as authored: one radius pair per corner, before the box's
/// own size is known.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct RadiusSpec {
    pub tl: (RadiusLength, RadiusLength),
    pub tr: (RadiusLength, RadiusLength),
    pub br: (RadiusLength, RadiusLength),
    pub bl: (RadiusLength, RadiusLength),
}

impl Default for RadiusLength {
    fn default() -> Self {
        RadiusLength::Px(0.0)
    }
}

impl RadiusSpec {
    /// Resolve the spec against the border box's own size and scale it so the
    /// arcs fit, as CSS does.
    pub fn resolve(&self, width: f32, height: f32) -> Corners {
        let axis = |length: RadiusLength, basis: f32| match length {
            RadiusLength::Px(px) => px.max(0.0),
            RadiusLength::Percent(fraction) => fraction.max(0.0) * basis.max(0.0),
        };
        let corner = |(x, y): (RadiusLength, RadiusLength)| Corner {
            x: axis(x, width),
            y: axis(y, height),
        };
        let corners = Corners {
            tl: corner(self.tl),
            tr: corner(self.tr),
            br: corner(self.br),
            bl: corner(self.bl),
        };
        corners.fit(width, height)
    }
}