//! The render pipeline: HTML+CSS -> DOM -> styles -> layout -> display list ->
//! pixels. This is the single path used for both fixtures and real navigation;
//! there is no benchmark-specific or fixture-specific shortcut.

pub mod a11y;
pub mod csp;
mod fullscreen;
mod interactive;
pub mod loaders;
pub mod load;
mod navigation;
pub mod permissions;
pub mod service_worker;
mod pipeline;
mod scroll;
pub use swiftforge_webapi::sourcemap;
pub use swiftforge_webapi::NavigationRequest;

pub use interactive::{FrameStages, InteractivePage};
pub use navigation::{
    csp_header, load_module_graph, navigate, navigate_with_cache, navigate_with_options,
    referrer_policy_header, NavigateOptions, NavigationReport,
};
pub use pipeline::{load_html, RenderOutput, Viewport};