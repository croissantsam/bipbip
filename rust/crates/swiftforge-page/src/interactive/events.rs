//! Input and navigation: hit testing, hover and focus, clicks, forms, the
//! keyboard, and the link the page wants to follow.

use swiftforge_dom::Document;
use swiftforge_dom::NodeId;
use swiftforge_layout::LayoutBox;
use crate::scroll::hit_test;
use super::*;
use super::scripts::resolve_url;

impl InteractivePage {
    /// The tree a hit test reads: the frame the user sees, which is the layout
    /// with every scroll container's offset applied. `painted_layout` is only
    /// built when something is scrolled, so an unscrolled page reads `layout`.
    fn hit_root(&self) -> Option<&LayoutBox> {
        self.painted_layout.as_ref().or(self.layout.as_ref())
    }
    /// The innermost element under a viewport point (CSS px), if any.
    pub(super) fn element_at(&self, x: f32, y: f32) -> Option<NodeId> {
        let root = self.hit_root()?;
        let mut best: Option<(usize, bool, NodeId)> = None;
        hit_test(root, x, y, self.scroll_y, 0, false, None, &mut best);
        best.map(|(_, _, node)| node)
    }
    /// The element under the pointer and its ancestors, innermost first, as
    /// `:hover` should match them.
    pub(super) fn hover_chain(&self) -> Option<Vec<NodeId>> {
        ancestor_chain(&self.dom.borrow(), self.hover_node?)
    }
    /// The chain `:focus` and `:focus-within` match: the element the last click
    /// focused, then its ancestors.
    pub(super) fn focus_chain(&self) -> Option<Vec<NodeId>> {
        ancestor_chain(&self.dom.borrow(), self.focus?)
    }
    /// Move the pointer to a viewport point (CSS px): the element under it and
    /// its ancestors match `:hover`, and a change repaints. Returns whether the
    /// page changed (a repaint is waiting to be picked up).
    pub fn set_hover_at(&mut self, x: f32, y: f32) -> bool {
        if self.hit_root().is_none() {
            return false;
        }
        let node = self.element_at(x, y);
        if node == self.hover_node {
            return false;
        }
        self.hover_node = node;
        self.render();
        true
    }
    /// The link at a viewport point (CSS px), if any, without clicking it: the
    /// resolved URL, the policy it names and its target. Hit-tests the last
    /// layout only, so a hover preview costs no render.
    pub fn link_at(&self, x: f32, y: f32) -> Option<LinkHit> {
        let node = self.element_at(x, y)?;
        let (_, href, no_referrer, target) = self.anchor_for(node)?;
        Some(LinkHit {
            url: self.resolve_href(&href)?,
            no_referrer,
            target,
        })
    }
    /// The link at a viewport point (CSS px), if any. Hit-tests the last
    /// layout, dispatches a `click` on the innermost element there (which
    /// bubbles to JS handlers), and returns the resolved URL of the nearest
    /// ancestor `<a href>` — `None` when the click was not on a link.
    ///
    /// A click inside an `<iframe>` is delivered to the frame's own document at
    /// frame-local coordinates, and a link there navigates **the frame**, never
    /// the top document (so this returns `None` for it).
    pub fn click_at(&mut self, x: f32, y: f32) -> Option<String> {
        // A modal dialog makes the rest of the page inert: a click outside it
        // reaches no element, so it cannot focus, follow a link or submit.
        if let Some(modal) = swiftforge_webapi::modal_dialog(0) {
            let inside = self
                .element_at(x, y)
                .is_some_and(|node| self.in_subtree(node, modal));
            if !inside {
                return None;
            }
        }
        self.popover_click(x, y);
        // Layout coordinates are document coordinates; the point is in the
        // viewport, so `element_at` adds the scroll offset.
        // A click on empty page area hits no box, but it still takes focus away
        // from whatever had it, as in a browser.
        let Some(node) = self.element_at(x, y) else {
            self.focus = None;
            self.focus_from_keyboard = false;
            swiftforge_webapi::set_active_element(0, None);
            return None;
        };
        // The click moves focus the way a browser does: a text control, a
        // button, a link or a `contenteditable` host takes it, anything else
        // clears it. The caret lands where the click did.
        let (tag, editable) = {
            let d = self.dom.borrow();
            (
                d.node(node).tag().map(|t| t.to_string()),
                swiftforge_editing::editable_root(&d, node),
            )
        };
        let focus = editable.or_else(|| {
            matches!(
                tag.as_deref(),
                Some("input") | Some("textarea") | Some("button") | Some("select") | Some("a")
            )
            .then_some(node)
        });
        self.focus = focus;
        self.focus_from_keyboard = false;
        swiftforge_webapi::set_active_element(0, focus);
        if let Some(target) = focus {
            self.place_caret_at(target, x, y);
        }
        if tag.as_deref() == Some("iframe") {
            let frame_rect = self.hit_root().and_then(|root| find_box(root, node)).map(|b| b.rect);
            if let Some(rect) = frame_rect {
                let local_x = x - rect.x;
                let local_y = y + self.scroll_y - rect.y;
                if local_x >= 0.0
                    && local_y >= 0.0
                    && local_x <= rect.width
                    && local_y <= rect.height
                {
                    let followed = self.frames.get_mut(&node).and_then(|frame| {
                        let url = frame.page.click_at(local_x, local_y)?;
                        Some((url, frame.page.take_link_noreferrer()))
                    });
                    if let Some((url, no_referrer)) = followed {
                        self.navigate_frame(node, url, no_referrer);
                    }
                    return None;
                }
            }
        }
        self.dispatch(node.0, "click");
        // A submit control sends its form: the same request `form.submit()`
        // makes, so the browser loads it (a frame in its own process).
        if self.is_submit_control(node) {
            if let Some(form) = self.form_of(node) {
                self.submit_form_from(form, Some(node));
                return None;
            }
        }
        let (_, href, no_referrer, target) = self.anchor_for(node)?;
        // A top-level link is loaded by the embedder, which can read these
        // through `take_link_noreferrer` and `take_link_target`.
        self.link_no_referrer = no_referrer;
        self.link_target = target;
        self.resolve_href(&href)
    }
    /// Submit `form` (a click on its submit button, Enter in a field, or a
    /// script): the request is recorded exactly as `location.assign` records
    /// one, so the embedder loads it. Returns whether it asked for anything.
    pub fn submit_form(&mut self, form: NodeId) -> bool {
        self.submit_form_from(form, None)
    }
    /// Submit `form` with `submitter` as the button that was pressed (a submit
    /// button only sends its own name and value when it is the one pressed).
    fn submit_form_from(&mut self, form: NodeId, submitter: Option<NodeId>) -> bool {
        let before = self.ctx.state.pending_navigation.borrow().clone();
        swiftforge_webapi::forms::submit_from(&self.dom, &self.ctx.state, form, submitter);
        self.ctx.state.pending_navigation.borrow().clone() != before
    }
    /// The `<form>` a control belongs to, if any.
    fn form_of(&self, node: NodeId) -> Option<NodeId> {
        let d = self.dom.borrow();
        let mut cur = d.node(node).parent();
        while let Some(p) = cur {
            let n = d.node(p);
            if n.tag() == Some("form") {
                return Some(p);
            }
            cur = n.parent();
        }
        None
    }
    /// Whether a click on `node` submits its form: a submit button, or a
    /// `<button>` whose type is absent (its default) or `submit`.
    fn is_submit_control(&self, node: NodeId) -> bool {
        let d = self.dom.borrow();
        let n = d.node(node);
        match n.tag() {
            Some("button") => !matches!(n.attributes().get("type"), Some("button") | Some("reset")),
            Some("input") => matches!(n.attributes().get("type"), Some("submit") | Some("image")),
            _ => false,
        }
    }
    /// Deliver one key to the focused element, as a browser does: `keydown`
    /// first, then the edit the focused control makes of it (`beforeinput`, the
    /// DOM change, `input`). `Tab`/`Shift+Tab` move focus instead, and `Enter`
    /// in a one-line field fires `change` and submits its form.
    ///
    /// Returns whether the page took the key, so the shell knows it consumed
    /// it. A named key a text control does not use (a modifier, `Escape`) is
    /// still the control's own.
    pub fn key(&mut self, key: &str) -> bool {
        if key == "Tab" || key == "Shift+Tab" {
            return self.move_focus(key == "Tab");
        }
        // Escape closes the open popover before anything else sees the key, as
        // a browser handles it: a popover must not trap the user.
        if key == "Escape" && self.close_popover() {
            return true;
        }
        // Escape leaves fullscreen before the focused control sees the key, as
        // a browser handles it: the page cannot trap the user there.
        if key == "Escape" && self.exit_fullscreen() {
            return true;
        }
        let Some(node) = self.focus else {
            return false;
        };
        let tag = self.dom.borrow().node(node).tag().map(|t| t.to_string());
        if tag.as_deref().is_none() {
            return false;
        }
        self.dispatch_with(node.0, "keydown", &[("key", key)]);
        // A text control or an editable host applies the edit itself, and fires
        // `beforeinput` before the DOM changes and `input` after it.
        let dom = self.dom.clone();
        let applied = {
            let mut dispatch = |event: &str, fields: &[(&str, &str)]| {
                self.dispatch_with(node.0, event, fields);
            };
            swiftforge_editing::apply_key(&dom, 0, node, key, &mut dispatch)
        };
        if applied {
            return true;
        }
        if tag.as_deref() == Some("input") && key == "Enter" {
            self.dispatch(node.0, "change");
            if let Some(form) = self.form_of(node) {
                self.submit_form(form);
            }
            return true;
        }
        let editable = swiftforge_editing::editable_root(&self.dom.borrow(), node).is_some();
        matches!(tag.as_deref(), Some("input") | Some("textarea")) || editable
    }
    /// The URL the document's script asked to navigate to (`location.assign`,
    /// `replace`, `reload`), resolved against the page's own URL, if any.
    ///
    /// The embedder owns navigation: the renderer reports it, and the browser
    /// loads the new document — a frame in its own process.
    pub fn take_navigation(&mut self) -> Option<swiftforge_webapi::NavigationRequest> {
        let mut nav = self.ctx.state.pending_navigation.borrow_mut().take()?;
        let base = self.ctx.state.page_url.borrow().clone();
        // `location.reload()` names the current URL; loading it again is the
        // whole point, so a same-URL navigation is not filtered out here.
        nav.url = resolve_url(&base, &nav.url);
        Some(nav)
    }
    /// The nearest `<a href>` ancestor of `node` (or `node` itself): its href,
    /// whether it asked for `rel="noreferrer"`, and its `target`.
    fn anchor_for(&self, node: NodeId) -> Option<(NodeId, String, bool, Option<String>)> {
        let d = self.dom.borrow();
        let mut cur = Some(node);
        while let Some(id) = cur {
            let n = d.node(id);
            if n.tag() == Some("a") {
                if let Some(href) = n.attributes().get("href") {
                    if !href.trim().is_empty() {
                        let attrs = n.attributes();
                        let no_referrer = attrs
                            .get("rel")
                            .map(|rel| {
                                rel.split_whitespace()
                                    .any(|token| token.eq_ignore_ascii_case("noreferrer"))
                            })
                            .unwrap_or(false);
                        let target = attrs
                            .get("target")
                            .map(|t| t.trim().to_string())
                            .filter(|t| !t.is_empty());
                        return Some((id, href.to_string(), no_referrer, target));
                    }
                }
            }
            cur = n.parent();
        }
        None
    }
    /// Whether the link the last click followed asked for `rel="noreferrer"`,
    /// cleared by the read so a later click starts from `false`.
    pub fn take_link_noreferrer(&mut self) -> bool {
        std::mem::take(&mut self.link_no_referrer)
    }
    /// The `target` the link the last click followed named, cleared by the read
    /// so a later click starts from `None`.
    pub fn take_link_target(&mut self) -> Option<String> {
        self.link_target.take()
    }
    /// Resolve a link target against the page URL. In-page fragments and
    /// non-navigating schemes yield `None`.
    fn resolve_href(&self, href: &str) -> Option<String> {
        let href = href.trim();
        if href.is_empty() || href.starts_with('#') {
            return None;
        }
        let lower = href.to_ascii_lowercase();
        for scheme in ["javascript:", "mailto:", "tel:", "data:"] {
            if lower.starts_with(scheme) {
                return None;
            }
        }
        let base = self.ctx.state.page_url.borrow().clone();
        if let Ok(base_url) = url::Url::parse(&base) {
            if let Ok(u) = base_url.join(href) {
                return Some(u.to_string());
            }
        }
        Some(href.to_string())
    }
    /// Set the document's absolute URL (for resolving relative fetch/import).
    pub fn set_page_url(&mut self, url: String) {
        self.ctx.set_page_url(url);
    }
}

/// The layout box for `node`, if it is in this tree.
/// A node followed by its ancestors, innermost first: the chain `:hover`,
/// `:focus` and `:focus-within` match.
fn ancestor_chain(dom: &Document, node: NodeId) -> Option<Vec<NodeId>> {
    let mut chain = vec![node];
    let mut current = dom.node(node).parent();
    while let Some(id) = current {
        chain.push(id);
        current = dom.node(id).parent();
    }
    Some(chain)
}

fn find_box<'a>(
    b: &'a swiftforge_layout::LayoutBox,
    node: NodeId,
) -> Option<&'a swiftforge_layout::LayoutBox> {
    if b.node == node {
        return Some(b);
    }
    for child in &b.children {
        if let Some(found) = find_box(child, node) {
            return Some(found);
        }
    }
    None
}
