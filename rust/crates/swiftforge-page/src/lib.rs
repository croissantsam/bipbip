//! The render pipeline: HTML+CSS -> DOM -> styles -> layout -> display list ->
//! pixels. This is the single path used for both fixtures and real navigation;
//! there is no benchmark-specific or fixture-specific shortcut.

pub mod a11y;
pub mod csp;
pub mod devtools;
pub mod find;
mod interactive;
pub mod loaders;
mod navigation;
pub mod permissions;
mod pipeline;
pub mod print;
pub mod reader;
mod scroll;
pub mod zoom;
pub use swiftforge_webapi::sourcemap;
pub use swiftforge_webapi::NavigationRequest;

pub use interactive::{FrameStages, InteractivePage};
pub use navigation::{
    csp_header, load_module_graph, navigate, navigate_with_cache, navigate_with_options,
    referrer_policy_header, NavigateOptions, NavigationReport,
};
pub use pipeline::{load_html, RenderOutput, Viewport};