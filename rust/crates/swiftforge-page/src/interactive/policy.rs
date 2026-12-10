//! Script, frame, image and style policy: CSP, referrer policy, mixed
//! content and cross-origin isolation, as the page applies them.

use swiftforge_dom::NodeId;
use super::*;

impl InteractivePage {
    /// Classic scripts in document order. Module scripts and non-JS types are
    /// skipped: they need the module graph, not a classic body.
    /// Adopt the document's CSP for scripts, from a header or a `<meta>`.
    /// Returns whether the policy says anything about scripts at all.
    pub fn set_csp(&mut self, policy: &str) -> bool {
        self.csp_from_header = true;
        self.script_policy = crate::csp::ScriptPolicy::parse(policy);
        self.frame_policy = crate::csp::FramePolicy::parse(policy);
        self.img_policy = crate::csp::SubresourcePolicy::images(policy);
        self.style_policy = crate::csp::SubresourcePolicy::styles(policy);
        *self.ctx.state.connect_policy.borrow_mut() =
            swiftforge_net::csp::ConnectPolicy::parse(policy);
        self.script_policy.is_some()
            || self.frame_policy.is_some()
            || self.ctx.state.connect_policy.borrow().is_some()
    }
    /// Adopt the document's cross-origin isolation, which the navigation reads
    /// from `Cross-Origin-Opener-Policy` and `Cross-Origin-Embedder-Policy`.
    ///
    /// `crossOriginIsolated` and the presence of `SharedArrayBuffer` both follow
    /// it. The navigation calls this before the document's scripts run, so a
    /// script never sees one value and then another.
    pub fn set_cross_origin_isolated(&mut self, isolated: bool) {
        self.ctx
            .set_cross_origin_isolated(&mut self.interp, isolated);
    }
    /// Whether this document is cross-origin isolated.
    pub fn is_cross_origin_isolated(&self) -> bool {
        self.ctx.cross_origin_isolated()
    }
    /// Adopt the document's `Referrer-Policy` for the requests its script
    /// makes (`fetch`). Subresource loads are the broker's job and get the same
    /// policy where the document is loaded.
    pub fn set_referrer_policy(&mut self, policy: swiftforge_origin::ReferrerPolicy) {
        self.referrer_policy_from_header = true;
        self.ctx.set_referrer_policy(policy);
    }
    /// A `<meta name="referrer">` sets the policy only when no response header
    /// carried one. Several such elements are read in tree order, the last one
    /// the engine understands winning, and an unknown `content` leaves the
    /// engine default in place rather than guessing.
    pub fn apply_meta_referrer_policy(&mut self) {
        if self.referrer_policy_from_header {
            return;
        }
        let policy = {
            let d = self.dom.borrow();
            d.descendants(d.root())
                .into_iter()
                .filter_map(|id| {
                    let n = d.node(id);
                    if n.tag() != Some("meta") {
                        return None;
                    }
                    let name = n.attributes().get("name")?;
                    if !name.eq_ignore_ascii_case("referrer") {
                        return None;
                    }
                    let content = n.attributes().get("content")?;
                    swiftforge_origin::ReferrerPolicy::from_header(content)
                })
                .last()
        };
        if let Some(policy) = policy {
            // Straight to the context: a `<meta>` must not make a later header
            // look like it was overridden.
            self.ctx.set_referrer_policy(policy);
        }
    }
    /// The document's current referrer policy, if it named one (tests and
    /// diagnostics; the engine derives the default when this is `None`).
    pub fn referrer_policy(&self) -> Option<swiftforge_origin::ReferrerPolicy> {
        *self.ctx.state.referrer_policy.borrow()
    }
    /// Whether a frame may load `url` under this document's `frame-src`; a
    /// refusal is reported once, on the console.
    pub fn allow_frame(&mut self, url: &str) -> bool {
        if self.is_mixed_content(url) {
            return false;
        }
        let Some(policy) = self.frame_policy.clone() else {
            return true;
        };
        let page_url = self.ctx.state.page_url.borrow().clone();
        if policy.allows_url(url, &page_url) {
            return true;
        }
        self.ctx
            .state
            .console
            .borrow_mut()
            .push(format!("CSP: frame blocked by frame-src ({url})"));
        false
    }
    /// The documents that embed this one, outermost first, plus this document
    /// itself: everything `frame-ancestors` of a frame must allow.
    pub(super) fn ancestor_chain(&self) -> Vec<String> {
        let mut chain = self.ancestors.clone();
        chain.push(self.ctx.state.page_url.borrow().clone());
        chain
    }
    /// The documents embedding this page (a frame knows its own lineage).
    pub fn set_ancestors(&mut self, ancestors: Vec<String>) {
        self.ancestors = ancestors;
    }
    /// Whether `url` is mixed content for this document: an `https` document
    /// may not load `http` subresources. Reported once per load attempt, and
    /// checked before the policy, because no policy can re-enable it.
    fn is_mixed_content(&mut self, url: &str) -> bool {
        let page_url = self.ctx.state.page_url.borrow().clone();
        if !swiftforge_origin::is_mixed_content(&page_url, url) {
            return false;
        }
        self.ctx.state.console.borrow_mut().push(format!(
            "Mixed content: blocked {url} (loaded by an https document)"
        ));
        true
    }
    /// Whether the document's policy allows inline styles at all: a `<style>`
    /// element or a `style` attribute needs `style-src 'unsafe-inline'`.
    pub fn inline_styles_allowed(&self) -> bool {
        self.style_policy
            .as_ref()
            .map(|policy| policy.allows_inline())
            .unwrap_or(true)
    }
    /// Whether an image may load from `url`; a refusal is reported once.
    pub fn allow_image(&mut self, url: &str) -> bool {
        if self.is_mixed_content(url) {
            return false;
        }
        let page_url = self.ctx.state.page_url.borrow().clone();
        let Some(policy) = self.img_policy.clone() else {
            return true;
        };
        if policy.allows_url(url, &page_url) {
            return true;
        }
        self.ctx.state.console.borrow_mut().push(format!(
            "CSP: image blocked by {} ({url})",
            policy.directive()
        ));
        false
    }
    /// Whether a stylesheet may load from `url`; a refusal is reported once.
    pub fn allow_stylesheet(&mut self, url: &str) -> bool {
        if self.is_mixed_content(url) {
            return false;
        }
        let page_url = self.ctx.state.page_url.borrow().clone();
        let Some(policy) = self.style_policy.clone() else {
            return true;
        };
        if policy.allows_url(url, &page_url) {
            return true;
        }
        self.ctx.state.console.borrow_mut().push(format!(
            "CSP: stylesheet blocked by {} ({url})",
            policy.directive()
        ));
        false
    }
    /// A `<meta http-equiv="Content-Security-Policy">` adds a policy only when no
    /// header carried one.
    pub fn apply_meta_csp(&mut self) {
        if self.csp_from_header {
            return;
        }
        let content = {
            let d = self.dom.borrow();
            d.descendants(d.root()).into_iter().find_map(|id| {
                let n = d.node(id);
                if n.tag() != Some("meta") {
                    return None;
                }
                let equiv = n.attributes().get("http-equiv")?;
                if !equiv.eq_ignore_ascii_case("content-security-policy") {
                    return None;
                }
                n.attributes().get("content").map(|c| c.to_string())
            })
        };
        if let Some(content) = content {
            self.set_csp(&content);
        }
    }
    /// Whether an external script may load under the document's policy (the
    /// embedder's own script fetching asks here, so a blocked script is never
    /// fetched).
    pub fn allow_external_script(&mut self, url: &str) -> bool {
        if self.is_mixed_content(url) {
            return false;
        }
        self.allow_script(NodeId(0), Some(url))
    }
    /// The same for an inline script.
    pub fn allow_inline_script(&mut self) -> bool {
        self.allow_script(NodeId(0), None)
    }
    /// Whether the policy allows an inline script, without reporting anything
    /// (used where a count is taken, so a block is reported once).
    pub fn policy_allows_inline(&self) -> bool {
        self.script_policy
            .as_ref()
            .map(|policy| policy.allows_inline())
            .unwrap_or(true)
    }
    /// Whether a script may run under the document's policy. A blocked script is
    /// reported on the console and never executed.
    pub(super) fn allow_script(&self, _node: NodeId, external: Option<&str>) -> bool {
        let Some(policy) = &self.script_policy else {
            return true;
        };
        let page_url = self.ctx.state.page_url.borrow().clone();
        let allowed = match external {
            Some(url) => policy.allows_url(url, &page_url),
            None => policy.allows_inline(),
        };
        if !allowed {
            self.ctx.state.console.borrow_mut().push(format!(
                "CSP: script blocked by script-src ({})",
                external.unwrap_or("inline")
            ));
        }
        allowed
    }
}
