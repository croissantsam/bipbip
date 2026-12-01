//! The render pipeline: HTML+CSS -> DOM -> styles -> layout -> display list ->
//! pixels. This is the single path used for both fixtures and real navigation;
//! there is no benchmark-specific or fixture-specific shortcut.

mod interactive;
mod navigation;
mod pipeline;
pub use swiftforge_webapi::sourcemap;

pub use interactive::InteractivePage;
pub use navigation::{navigate, load_module_graph, NavigationReport};
pub use pipeline::{load_html, RenderOutput, Viewport};