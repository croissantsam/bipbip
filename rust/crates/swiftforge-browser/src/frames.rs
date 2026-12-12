//! `Session` — Child frames, their compositing, and the ancestor chain that keeps a frame from
//! embedding itself.
//!
//! Split out of `lib.rs` so that file stays under the size limit
//! (`AGENTS.md` rule 6). The behaviour is the one that lived there: these are
//! inherent methods of the same `Session`, which is why an `impl` block lives in
//! more than one module.

use super::*;

/// How long `pump_children` waits for a frame that is still loading.
const CHILD_FRAME_WAIT: Duration = Duration::from_millis(50);

impl Session {
    /// Give every child frame its slice of time; a child that produced a frame
    /// changes the composited result.
    pub(crate) fn pump_children(&mut self) {
        let mut changed = false;
        let mut errors = Vec::new();
        let mut console = Vec::new();
        for child in self.children.values_mut() {
            // A frame that is still loading owes the tab its first document:
            // waiting for it here is what makes a followed click show the
            // page it asked for, instead of the one the link left. The wait is
            // short and only for a loading frame, so a quiet one costs nothing.
            let wait = match child.session.state() {
                SessionState::Loading => CHILD_FRAME_WAIT,
                _ => Duration::ZERO,
            };
            match child.session.pump(wait) {
                Ok(Some(_)) => changed = true,
                Ok(None) => {}
                Err(err) => errors.push((child.node, err.to_string())),
            }
            // A frame's console is the tab's console: a policy refusal or a
            // script error inside a frame must be visible from the tab. Only
            // the lines the frame logged since the last pump are forwarded.
            let lines = child.session.console();
            for (level, text) in lines.iter().skip(child.forwarded) {
                console.push((level.clone(), text.clone()));
            }
            child.forwarded = lines.len();
        }
        self.console.extend(console);
        for (node, reason) in errors {
            self.console
                .push(("error".into(), format!("frame {node}: {reason}")));
        }
        if changed {
            self.recomposite(true);
        }
    }

    /// Match the child renderers to the boxes the parent renderer reported: a
    /// new URL or size gets a new child, a moved box is just a new offset, and a
    /// box that disappeared takes its process with it.

    /// Match the child renderers to the boxes the parent renderer reported: a
    /// new URL or size gets a new child, a moved box is just a new offset, and a
    /// box that disappeared takes its process with it.
    pub(crate) fn sync_children(&mut self, boxes: &[swiftforge_ipc::FrameBox]) {
        let mut changed = false;
        let mut keep = HashSet::new();
        for frame_box in boxes.iter().take(MAX_FRAME_CHILDREN) {
            keep.insert(frame_box.node);
            let width = frame_box.width.max(1);
            let height = frame_box.height.max(1);
            let needs_new = match self.children.get(&frame_box.node) {
                Some(child) => {
                    child.src != frame_box.url || child.width != width || child.height != height
                }
                None => true,
            };
            if needs_new {
                if let Some(mut old) = self.children.remove(&frame_box.node) {
                    old.session.close();
                }
                if let Some(child) = self.spawn_child(frame_box, width, height) {
                    self.children.insert(frame_box.node, child);
                    changed = true;
                }
                continue;
            }
            if let Some(child) = self.children.get_mut(&frame_box.node) {
                if child.x != frame_box.x || child.y != frame_box.y {
                    child.x = frame_box.x;
                    child.y = frame_box.y;
                    changed = true;
                }
            }
        }
        let stale: Vec<u32> = self
            .children
            .keys()
            .copied()
            .filter(|node| !keep.contains(node))
            .collect();
        for node in stale {
            if let Some(mut child) = self.children.remove(&node) {
                child.session.close();
            }
            changed = true;
        }
        if changed {
            self.recomposite(true);
        }
    }

    /// Start a renderer for one isolated frame and hand it its document.

    /// Start a renderer for one isolated frame and hand it its document.
    pub(crate) fn spawn_child(
        &mut self,
        frame_box: &swiftforge_ipc::FrameBox,
        width: u32,
        height: u32,
    ) -> Option<ChildFrame> {
        let loader = self.frame_loader.clone()?;
        let loaded = (loader.borrow_mut())(&FrameRequest::get(frame_box.url.clone()));
        let (url, reply) = match loaded {
            Ok(loaded) => loaded,
            Err(reason) => {
                self.console.push((
                    "error".into(),
                    format!("frame {}: {reason}", frame_box.url),
                ));
                return None;
            }
        };
        // `frame-ancestors`: a document may refuse to be embedded by this page —
        // or by anything framing the page above it.
        let ancestors = self.ancestor_chain();
        let chain: Vec<&str> = ancestors.iter().map(|url| url.as_str()).collect();
        if let Some(policy) = swiftforge_net::csp::framing_refused(&reply.headers, &chain, &url) {
            self.console.push((
                "error".into(),
                format!("frame {url}: refused to be framed (Content-Security-Policy: {policy})"),
            ));
            return None;
        }
        let command = self.command.clone().with_viewport(width, height);
        let mut session = match Session::spawn(command) {
            Ok(session) => session,
            Err(err) => {
                self.console
                    .push(("error".into(), format!("frame {url}: {err}")));
                return None;
            }
        };
        session.adopt_resource_handler(&self.resource_handler, self.resource_limiter.clone());
        session.adopt_stream_handler(&self.stream_handler);
        session.frame_loader = self.frame_loader.clone();
        session.color_scheme = self.color_scheme;
        session.frame_depth = self.frame_depth + 1;
        session.ancestors = ancestors.clone();
        if let Err(err) = session.load_with_headers(&url, &reply.body, reply.headers.clone()) {
            self.console
                .push(("error".into(), format!("frame {url}: {err}")));
            return None;
        }
        Some(ChildFrame {
            forwarded: 0,
            node: frame_box.node,
            src: frame_box.url.clone(),
            url,
            width,
            height,
            x: frame_box.x,
            y: frame_box.y,
            session,
        })
    }

    /// This document and everything framing it, outermost first.

    /// This document and everything framing it, outermost first.
    pub(crate) fn ancestor_chain(&self) -> Vec<String> {
        let mut chain = self.ancestors.clone();
        if let Some(url) = self.committed_url() {
            chain.push(url.to_string());
        }
        chain
    }

    /// The isolated frame whose box contains a viewport point. The boxes are
    /// the ones the renderer last reported, already adjusted for the parent's
    /// scroll; when two overlap, the later one is on top.

    /// Close every child renderer: its document is gone with this one.
    pub(crate) fn drop_children(&mut self) {
        for (_, mut child) in self.children.drain() {
            child.session.close();
        }
    }

}
