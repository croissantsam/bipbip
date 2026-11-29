//! Test support: run framework-style workloads through the real engine and
//! report per-capability results. Used to build the M6 compatibility matrix
//! without embedding any framework or browser engine in the product.

use swiftforge_page::{InteractivePage, Viewport};

/// One capability check result.
#[derive(Debug, Clone)]
pub struct CompatResult {
    pub capability: String,
    pub passed: bool,
    pub detail: String,
}

/// A minimal DOM query helper on a page's document.
pub struct PageProbe {
    pub page: InteractivePage,
}

impl PageProbe {
    pub fn new(html: &str, width: f32, height: f32) -> Self {
        PageProbe {
            page: InteractivePage::new(html, Viewport { width, height }),
        }
    }

    pub fn run(&mut self, src: &str) -> Result<swiftforge_js::Value, String> {
        self.page.run_script(src)
    }

    pub fn eval_string(&mut self, src: &str) -> String {
        self.page.eval_for_test(src)
    }

    pub fn node_count(&self) -> usize {
        self.page.node_count()
    }
}

/// Run a named capability probe: a script that returns a boolean-ish value.
/// The probe passes if the script evaluates without error and yields truthy.
pub fn check(probe: &mut PageProbe, capability: &str, script: &str) -> CompatResult {
    match probe.run(script) {
        Ok(v) => {
            let passed = v.is_truthy();
            CompatResult {
                capability: capability.to_string(),
                passed,
                detail: format!("=> {}", v.to_string()),
            }
        }
        Err(e) => CompatResult {
            capability: capability.to_string(),
            passed: false,
            detail: format!("error: {e}"),
        },
    }
}