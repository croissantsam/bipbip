//! The measure: how far apart two pictures are, and what counts as close enough.

use crate::picture::Picture;

/// What a shape is allowed to be off by.
///
/// `tolerance` is in levels of an 8-bit channel — 12 is under 5 % of a channel,
/// the scale of the engine's 1/16 supersample step and of `tiny-skia`'s rounding
/// against the engine's truncation. `over_fraction` is the share of *painted*
/// pixels allowed to exceed it: a handful of arc pixels at the edge of an arc may
/// land on different sides of a quantization boundary, but an edge in the wrong
/// place is a whole line of them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Budget {
    pub tolerance: u8,
    pub over_fraction: f64,
}

impl Budget {
    pub const fn new(tolerance: u8, over_fraction: f64) -> Budget {
        Budget {
            tolerance,
            over_fraction,
        }
    }

    /// Not one painted pixel may be off, not by one level.
    pub const EXACT: Budget = Budget {
        tolerance: 0,
        over_fraction: 0.0,
    };

    /// What the corpus spends: 16 levels — one 1/16 step of the ink's 223 levels
    /// (`13.9`) plus its rounding — and 0.5 % of the painted pixels. Measured on
    /// the ten shapes of 0040, not guessed.
    pub const CORPUS: Budget = Budget {
        tolerance: 16,
        over_fraction: 0.005,
    };

    /// The budget a shape may spend, in pixels.
    pub fn allowance(&self, covered: usize) -> f64 {
        self.over_fraction * covered as f64
    }
}

/// The worst painted pixel.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Worst {
    pub x: usize,
    pub y: usize,
    pub ours: [u8; 3],
    pub reference: [u8; 3],
    /// The largest channel difference at this pixel.
    pub error: u8,
}

/// The distance between two pictures, counted against one [`Budget`].
///
/// Every figure is measured over the *painted* pixels only — those either painter
/// left off the white paper. Counting untouched paper would let a 20×20 shape on a
/// 400×400 canvas dilute any error by 400, which is how a diff stops meaning
/// anything.
#[derive(Debug, Clone)]
pub struct Diff {
    /// The budget `over` was counted against, and the one `passes` reads: a diff
    /// cannot be judged by a tolerance it was not measured at.
    pub budget: Budget,
    /// Pixels either painter touched.
    pub covered: usize,
    /// Pixels in the canvas, painted or not.
    pub total: usize,
    /// Mean, over the painted pixels, of each pixel's largest channel error.
    pub mean: f32,
    /// The largest channel error anywhere.
    pub max: u8,
    /// Painted pixels whose error is above `budget.tolerance`.
    pub over: usize,
    pub worst: Option<Worst>,
}

impl Diff {
    /// Measure `ours` against `reference`. The budget only decides what `over`
    /// counts; `mean` and `max` are unconditional.
    pub fn between(ours: &Picture, reference: &Picture, budget: Budget) -> Diff {
        assert_eq!(
            (ours.width(), ours.height()),
            (reference.width(), reference.height()),
            "the two painters must agree on the canvas before they can agree on anything else"
        );
        let (width, height) = (ours.width(), ours.height());
        let mut covered = 0;
        let mut sum = 0u64;
        let mut max = 0u8;
        let mut over = 0;
        let mut worst = None;
        for y in 0..height {
            for x in 0..width {
                let mine = ours.rgb(x, y);
                let theirs = reference.rgb(x, y);
                if ours.is_background(x, y) && reference.is_background(x, y) {
                    continue;
                }
                covered += 1;
                let error = (0..3)
                    .map(|channel| mine[channel].abs_diff(theirs[channel]))
                    .max()
                    .expect("three channels");
                sum += error as u64;
                if error > max {
                    max = error;
                    worst = Some(Worst {
                        x,
                        y,
                        ours: mine,
                        reference: theirs,
                        error,
                    });
                }
                if error > budget.tolerance {
                    over += 1;
                }
            }
        }
        Diff {
            budget,
            covered,
            total: width * height,
            mean: sum as f32 / covered.max(1) as f32,
            max,
            over,
            worst,
        }
    }

    pub fn passes(&self) -> bool {
        self.over as f64 <= self.budget.allowance(self.covered)
    }

    /// The figures, worst pixel named: one line an ADR can quote, and the one way
    /// a failure is worded.
    pub fn describe(&self) -> String {
        let worst = match self.worst {
            Some(worst) => format!(
                "worst {} at ({}, {}): ours {:?}, reference {:?}",
                worst.error, worst.x, worst.y, worst.ours, worst.reference
            ),
            None if self.covered == 0 => "nothing painted".to_string(),
            None => "every painted pixel identical".to_string(),
        };
        format!(
            "{} of {} painted pixels over {} levels, mean {:.2}, max {}; {worst}",
            self.over, self.covered, self.budget.tolerance, self.mean, self.max
        )
    }

    /// Panic unless the diff fits the budget it was measured at: a failure has to
    /// be actionable without a debugger, so it carries the figures and the pixel.
    pub fn assert_within(&self, shape: &str) {
        assert!(
            self.passes(),
            "{shape}: {} (budget: {:.1} of {} painted pixels at {} levels, canvas {} px)",
            self.describe(),
            self.budget.allowance(self.covered),
            self.covered,
            self.budget.tolerance,
            self.total,
        );
    }
}
