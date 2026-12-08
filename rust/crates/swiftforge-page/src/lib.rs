//! The render pipeline: HTML+CSS -> DOM -> styles -> layout -> display list ->
//! pixels. This is the single path used for both fixtures and real navigation;
//! there is no benchmark-specific or fixture-specific shortcut.

pub mod csp;
mod interactive;
mod navigation;
mod pipeline;
pub use swiftforge_webapi::sourcemap;
pub use swiftforge_webapi::NavigationRequest;

pub use interactive::{FrameStages, InteractivePage};
pub use navigation::{
    csp_header, load_module_graph, navigate, referrer_policy_header, NavigationReport,
};
pub use pipeline::{load_html, RenderOutput, Viewport};