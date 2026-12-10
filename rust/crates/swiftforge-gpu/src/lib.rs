//! A GPU backend for the display list — feasibility study, not production.
//!
//! The engine paints with a software rasterizer (`swiftforge-render`), which is
//! the reference: deterministic, testable, and the backend every pixel test
//! compares against. This crate answers one question only: can a Metal backend
//! take the same display list and produce the same pixels on this machine?
//!
//! **What it covers today.** Solid rectangles (`Paint::FillRect`) with no
//! rounded corner, no opacity and no clip, drawn over a white canvas. Every
//! other paint op is refused with [`Error::Unsupported`] instead of being drawn
//! wrongly: a backend that silently drops a shadow is worse than one that says
//! it cannot draw it.
//!
//! **What it is not.** It is not wired into the shell, it is not faster, and no
//! speed claim is made. `swiftforge-render`'s own numbers put a mutation frame's
//! raster at 0.01 to 0.11 ms, so nothing here is on the critical path yet
//! (`docs/performance/frame-stages.md`).
//!
//! **Why a trait and not a swap.** A backend is useful only if it can be
//! compared with the reference on the same input. [`Backend`] is that seam: the
//! software renderer already satisfies it, so a test can run both and compare.
//!
//! The Metal implementation lives behind the `metal` feature, because the crate
//! must build and test on a machine — or in CI — with no GPU at all.

use swiftforge_display::DisplayList;

/// A backend's refusal or failure. Nothing here is recoverable silently.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// No Metal device on this machine. A caller may fall back to software;
    /// this is not a failure of the input.
    Unavailable,
    /// The display list holds something this backend does not draw yet. The
    /// string names the op, so a report can say what is missing.
    Unsupported(String),
    /// The GPU or its driver failed. The string is the driver's message.
    Gpu(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Unavailable => write!(f, "no Metal device"),
            Error::Unsupported(op) => write!(f, "unsupported paint op: {op}"),
            Error::Gpu(message) => write!(f, "gpu error: {message}"),
        }
    }
}

impl std::error::Error for Error {}

/// What a backend has to do: one display list in, `width * height * 4` RGBA
/// bytes out, top-left origin, straight (not premultiplied) alpha.
///
/// The contract is exact: two backends that answer the same list must answer
/// the same bytes, or a test must say which op they disagree on. That is why
/// the covered op set is small and stated.
pub trait Backend {
    /// A short name for reports and test output.
    fn name(&self) -> &'static str;

    /// Paint `list` into a fresh `width` x `height` canvas.
    fn render(&mut self, list: &DisplayList, width: u32, height: u32)
        -> Result<Vec<u8>, Error>;
}

/// Whether a Metal device exists here.
///
/// False without the `metal` feature, which is the default. A caller that gets
/// false renders with `swiftforge-render`; it must not treat it as an error.
pub fn metal_available() -> bool {
    #[cfg(feature = "metal")]
    {
        metal::device().is_some()
    }
    #[cfg(not(feature = "metal"))]
    {
        false
    }
}

/// A Metal-backed backend. Only present with the `metal` feature.
#[cfg(feature = "metal")]
pub use metal::MetalBackend;

#[cfg(feature = "metal")]
mod metal;

#[cfg(test)]
mod tests {
    use super::*;

    /// Why: a machine with no GPU must be told so, not given an empty frame.
    /// Without the feature the answer is a plain false, whatever the hardware.
    #[test]
    #[cfg(not(feature = "metal"))]
    fn without_the_feature_there_is_no_gpu_backend() {
        assert!(!metal_available());
    }

    /// Why: the probe must report the machine, not a constant. This test says
    /// which answer this machine gives instead of asserting one, so it is true
    /// on a Mac with a GPU and on a runner without one.
    #[test]
    #[cfg(feature = "metal")]
    fn the_probe_reports_what_the_machine_has() {
        println!("metal device present: {}", metal_available());
    }
}
