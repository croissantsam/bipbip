//! The call-stack helpers. The percent and base64 codecs they shared this file
//! with live in `swiftforge-js-intl` (ADR 0072).

use super::*;

pub(crate) use swiftforge_js_intl::{b64_decode, b64_encode, uri_decode, uri_encode};

impl<'a> Interpreter<'a> {
    /// Call frames, innermost first, formatted for diagnostics.
    pub(crate) fn stack_frames(&self, n: usize) -> Vec<String> {
        self.call_stack
            .iter()
            .rev()
            .take(n)
            .map(|(name, module)| {
                format!(
                    "{}@{}",
                    name.as_deref().unwrap_or("<anon>"),
                    module.as_deref().unwrap_or("")
                )
            })
            .collect()
    }

    /// The call stack rendered for an error message.
    pub(crate) fn stack_trace(&self, n: usize) -> String {
        self.stack_frames(n).join(" <- ")
    }

    /// Set the current module URL (shared copy kept for cheap call frames).
    pub(crate) fn set_module_url(&mut self, url: Option<String>) {
        self.current_module_rc = url.as_deref().map(std::rc::Rc::from);
        self.current_module = url;
    }
}
