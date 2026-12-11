//! Nested `<iframe>` documents: creating, laying out, painting and isolating
//! them.

use std::collections::HashMap;
use std::rc::Rc;
use swiftforge_display::FramePaint;
use swiftforge_dom::NodeId;
use crate::pipeline::Viewport;
use super::*;
use super::scripts::resolve_url;

impl InteractivePage {
    /// Load `url` into the frame at `node` (a link followed inside the frame),
    /// through the page's fetcher, and keep its new document.
    pub(super) fn navigate_frame(&mut self, node: NodeId, url: String, no_referrer: bool) -> bool {
        let Some(fetcher) = self.ctx.state.fetcher.borrow().clone() else {
            return false;
        };
        let viewport = match self.frames.get(&node) {
            Some(frame) => frame.page.viewport(),
            None => return false,
        };
        // The link's `rel="noreferrer"` is a policy for this one navigation;
        // the broker still decides every other identity header.
        let referrer_policy = no_referrer.then_some(swiftforge_origin::ReferrerPolicy::NoReferrer);
        let Ok(response) = fetcher.fetch_with_referrer_policy(
            &url,
            swiftforge_net::RedirectPolicy::default(),
            referrer_policy,
        ) else {
            return false;
        };
        // `frame-ancestors`: the frame's new document may refuse this page — or
        // anything framing it.
        let chain = self.ancestor_chain();
        let ancestors: Vec<&str> = chain.iter().map(|url| url.as_str()).collect();
        if let Some(policy) =
            swiftforge_net::csp::framing_refused(&response.headers, &ancestors, &url)
        {
            self.ctx.state.console.borrow_mut().push(format!(
                "frame {url}: refused to be framed (Content-Security-Policy: {policy})"
            ));
            return false;
        }
        let resource = response.into_resource();
        let html = resource.text();
        let final_url = resource.url;
        let mut page = InteractivePage::new_frame(&html, viewport);
        page.frame_depth = self.frame_depth + 1;
        page.set_prefers_dark(self.prefers_dark);
        page.set_ancestors(chain);
        page.set_page_url(final_url.clone());
        page.set_fetcher(fetcher.clone());
        page.load_linked_stylesheets(&*fetcher, &final_url);
        page.run_frame_scripts(Some(&*fetcher), &final_url);
        if self.step_budget > 0 {
            page.set_step_budget(self.step_budget);
        }
        page.render();
        let signature = page.dom_signature();
        // A new document is a new paint even when it lands on the same node:
        // the version must move on, or the parent's diff keeps the old pixels.
        let version = self.frames.get(&node).map_or(1, |f| f.version + 1);
        self.frames.insert(
            node,
            FrameDoc {
                page,
                url: final_url,
                signature,
                version,
            },
        );
        true
    }
    /// The number of `<iframe>` documents this page has rendered.
    pub fn frame_count(&self) -> usize {
        self.frames.len()
    }
    /// The nested page of an `<iframe>` node, once it has loaded.
    pub fn frame_document(&self, node: NodeId) -> Option<&InteractivePage> {
        self.frames.get(&node).map(|frame| &frame.page)
    }
    /// The URL a rendered frame document came from (the parent's URL for
    /// `srcdoc`).
    pub fn frame_url(&self, node: NodeId) -> Option<&str> {
        self.frames.get(&node).map(|frame| frame.url.as_str())
    }
    /// The first nested frame page, for tests and diagnostics.
    pub fn first_frame(&self) -> Option<&InteractivePage> {
        self.frames.values().next().map(|frame| &frame.page)
    }
    /// The node of the first rendered `<iframe>`, for tests and diagnostics.
    pub fn first_frame_node(&self) -> Option<NodeId> {
        self.frames.keys().next().copied()
    }
    /// Whether frames from another site are rendered in another process. When
    /// on, this page paints nothing in their box and reports them through
    /// [`Self::isolated_frames`]; same-site frames and `srcdoc` stay here.
    pub fn set_isolate_cross_site_frames(&mut self, on: bool) {
        self.isolate_cross_site_frames = on;
    }
    /// Cross-site frames of the last render, in viewport coordinates.
    pub fn isolated_frames(&self) -> &[IsolatedFrame] {
        &self.isolated_frames
    }
    /// The nested page of an `<iframe>` node, for scripted tests and
    /// diagnostics that need to change the frame's document.
    pub fn frame_document_mut(&mut self, node: NodeId) -> Option<&mut InteractivePage> {
        self.frames.get_mut(&node).map(|frame| &mut frame.page)
    }
    /// Fetch and render the document of every `<iframe>` box in `root` that has
    /// none yet.
    ///
    /// A frame is an ordinary page: its own DOM, JS context and viewport, sized
    /// to its box so the content is clipped by construction. It shares the
    /// parent's fetcher — in the renderer process that is the browser, so the
    /// frame document and its subresources are brokered like everything else —
    /// and the parent's script budget. `srcdoc` needs no fetch.
    pub(super) fn sync_frames(&mut self, root: &swiftforge_layout::LayoutBox) {
        self.isolated_frames.clear();
        if self.frame_depth >= MAX_FRAME_DEPTH {
            return;
        }
        let mut boxes: Vec<(NodeId, f32, f32, f32, f32, String)> = Vec::new();
        let mut stack = vec![root];
        while let Some(b) = stack.pop() {
            if b.kind == swiftforge_layout::BoxKind::Frame {
                let r = b.rect;
                boxes.push((b.node, r.x, r.y, r.width, r.height, b.frame_src.clone()));
            }
            for child in &b.children {
                stack.push(child);
            }
        }
        if boxes.is_empty() {
            return;
        }
        let fetcher = self.ctx.state.fetcher.borrow().clone();
        let base = self.ctx.state.page_url.borrow().clone();
        let page_site = swiftforge_origin::Site::from_url_str(&base);
        for (node, box_x, box_y, width, height, src) in boxes {
            let srcdoc = {
                let d = self.dom.borrow();
                d.node(node)
                    .attributes()
                    .get("srcdoc")
                    .map(|s| s.to_string())
            };
            // A frame from another site is not this page's to render: report
            // its box and leave the document to a process of its own.
            if self.isolate_cross_site_frames && srcdoc.is_none() && !src.trim().is_empty() {
                let url = resolve_url(&base, &src);
                if !self.allow_frame(&url) {
                    continue;
                }
                let isolated = match (&page_site, swiftforge_origin::Site::from_url_str(&url)) {
                    (Some(here), Some(there)) => here != &there,
                    // An opaque frame URL is not network content this page can
                    // show; leave it to the browser too.
                    _ => true,
                };
                if isolated {
                    if self.isolated_frames.len() < MAX_FRAMES {
                        self.frames.remove(&node);
                        self.isolated_frames.push(IsolatedFrame {
                            node,
                            url,
                            x: box_x,
                            y: box_y,
                            width,
                            height,
                        });
                    }
                    continue;
                }
            }
            // `frame-src` governs a frame this page renders itself too.
            if srcdoc.is_none() && !src.trim().is_empty() {
                let url = resolve_url(&base, &src);
                if !self.allow_frame(&url) {
                    continue;
                }
            }
            if self.frames.len() >= MAX_FRAMES {
                break;
            }
            let viewport = Viewport {
                width: width.max(1.0),
                height: height.max(1.0),
            };
            // An existing frame is repainted only when its box changed size or
            // its document changed (a handler ran, a timer fired, a link was
            // followed). A static frame costs nothing on a parent repaint.
            if let Some(frame) = self.frames.get_mut(&node) {
                let resized = frame.page.viewport() != viewport;
                if resized {
                    frame.page.set_viewport(viewport);
                }
                // A frame that still has work queued (an animation frame) gets
                // a frame boundary too, or its callbacks would never run.
                if resized || frame.page.dom_signature() != frame.signature || frame.page.has_animations() {
                    frame.page.render();
                    frame.signature = frame.page.dom_signature();
                    frame.version += 1;
                }
                continue;
            }
            let (url, html) = match srcdoc {
                Some(html) => (base.clone(), html),
                None if !src.trim().is_empty() => {
                    // No fetcher means no network: leave the frame blank instead
                    // of rendering a document nobody fetched.
                    let Some(fetcher) = fetcher.clone() else {
                        continue;
                    };
                    let url = resolve_url(&base, &src);
                    match fetcher.fetch(&url, swiftforge_net::RedirectPolicy::default()) {
                        Ok(response) => {
                            // `frame-ancestors`: the frame may refuse this page
                            // or anything framing it.
                            let chain = self.ancestor_chain();
                            let ancestors: Vec<&str> =
                                chain.iter().map(|url| url.as_str()).collect();
                            if let Some(policy) = swiftforge_net::csp::framing_refused(
                                &response.headers,
                                &ancestors,
                                &url,
                            ) {
                                self.ctx.state.console.borrow_mut().push(format!(
                                    "frame {url}: refused to be framed (Content-Security-Policy: {policy})"
                                ));
                                continue;
                            }
                            let resource = response.into_resource();
                            let text = resource.text();
                            (resource.url, text)
                        }
                        Err(_) => continue,
                    }
                }
                _ => continue,
            };
            let mut page = InteractivePage::new_frame(&html, viewport);
            page.frame_depth = self.frame_depth + 1;
            page.set_prefers_dark(self.prefers_dark);
            page.set_ancestors(self.ancestor_chain());
            page.set_page_url(url.clone());
            match fetcher.clone() {
                Some(fetcher) => {
                    page.set_fetcher(fetcher.clone());
                    page.load_linked_stylesheets(&*fetcher, &url);
                    page.run_frame_scripts(Some(&*fetcher), &url);
                }
                // A `srcdoc` frame needs no network, but its inline scripts
                // are still its own and must run.
                None => page.run_frame_scripts(None, &url),
            }
            if self.step_budget > 0 {
                page.set_step_budget(self.step_budget);
            }
            page.render();
            let signature = page.dom_signature();
            // The frame shares this page's thread, so this page's pump drives
            // the frame's timers and animation frames. A reloaded frame replaces
            // its predecessor's loop.
            let child_state = page.ctx.state.clone();
            {
                let mut children = self.ctx.state.child_loops.borrow_mut();
                if let Some(old) = self.frames.get(&node) {
                    let stale = old.page.ctx.state.clone();
                    children.retain(|c| !Rc::ptr_eq(c, &stale));
                }
                children.push(child_state);
            }
            self.frames.insert(
                node,
                FrameDoc {
                    page,
                    url,
                    signature,
                    version: 1,
                },
            );
        }
    }
    /// Apply a frame document's `<link rel=stylesheet>` sheets. Frames do not go
    /// through `navigate`, so nobody else fetches these for them.
    fn load_linked_stylesheets(&mut self, fetcher: &dyn swiftforge_net::Fetcher, base: &str) {
        let hrefs: Vec<String> = {
            let d = self.dom.borrow();
            d.descendants(d.root())
                .into_iter()
                .filter_map(|id| {
                    let n = d.node(id);
                    if n.tag() != Some("link") {
                        return None;
                    }
                    let attrs = n.attributes();
                    let is_sheet = attrs
                        .get("rel")
                        .map(|rel| {
                            rel.split_whitespace()
                                .any(|t| t.eq_ignore_ascii_case("stylesheet"))
                        })
                        .unwrap_or(false);
                    if !is_sheet {
                        return None;
                    }
                    attrs.get("href").map(|href| href.to_string())
                })
                .collect()
        };
        let mut css = String::new();
        for href in hrefs {
            let url = resolve_url(base, &href);
            if !self.allow_stylesheet(&url) {
                continue;
            }
            if let Ok(response) = fetcher.fetch(&url, swiftforge_net::RedirectPolicy::default()) {
                css.push_str(&response.into_resource().text());
                css.push('\n');
            }
        }
        if !css.is_empty() {
            self.add_author_css(&css);
        }
    }
    /// Fetch and run a frame document's scripts. A frame's scripts are found by
    /// walking its own document, not the parent's; errors do not stop the frame
    /// from painting.
    fn run_frame_scripts(&mut self, fetcher: Option<&dyn swiftforge_net::Fetcher>, base: &str) {
        let plan = self.scripts(base);
        let mut bodies = HashMap::new();
        if let Some(fetcher) = fetcher {
            for script in &plan {
                if let Some(url) = &script.src {
                    if let Ok(response) =
                        fetcher.fetch(url, swiftforge_net::RedirectPolicy::default())
                    {
                        bodies.insert(url.clone(), response.into_resource().body);
                    }
                }
            }
        }
        let errors = self.run_scripts(&bodies, base);
        // A frame document is a document like any other: its scripts have run,
        // so it now gets `DOMContentLoaded` (at the document, bubbling) and the
        // window's `load`. Pages bootstrap from these; a frame that never fires
        // them leaves framework apps unstarted.
        self.fire_load_events();
        if std::env::var("SF_DEBUG_FRAMES").is_ok() {
            eprintln!("frame {}: {} scripts, errors={errors:?}", base, plan.len());
        }
    }
    /// Rendered frame pixels, keyed by iframe node, for the display list.
    pub(super) fn frame_paints(&self) -> HashMap<u32, FramePaint> {
        let mut out = HashMap::new();
        for (node, frame) in &self.frames {
            if let Some(canvas) = frame.page.canvas() {
                out.insert(
                    node.0,
                    FramePaint {
                        pixels: canvas.pixels.clone(),
                        width: canvas.width as u32,
                        height: canvas.height as u32,
                    },
                );
            }
        }
        out
    }
}
