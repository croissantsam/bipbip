//! The document's subresources and scripts: what the renderer asks the browser
//! for, what it does with the answers, and when it runs script.

use swiftforge_ipc::Message;

use crate::resources;
use crate::{Pending, Renderer};

impl Renderer {
    /// A navigation the document asked for (`location.assign`), if any, as the
    /// message the browser handles.
    pub fn take_navigation(&mut self) -> Option<Message> {
        let nav = self.page.as_mut()?.take_navigation()?;
        Some(Message::NavigationRequested {
            url: nav.url,
            // A navigation is a `GET` unless a form submitted a body.
            method: match nav.method {
                swiftforge_net::Method::Post => swiftforge_ipc::NavMethod::Post,
                _ => swiftforge_ipc::NavMethod::Get,
            },
            body: nav.body,
        })
    }

    /// Whether a scroll has already rasterized a frame that is not sent yet.
    pub fn take_scroll_repaint(&mut self) -> bool {
        std::mem::take(&mut self.scroll_repaint)
    }

    /// Requests for the subresources of the current document.
    pub fn request_resources(&mut self) -> Vec<Message> {
        self.pending.clear();
        let Some(html) = self.html.clone() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for resource in resources::collect(&self.url, &html) {
            // CSP: a subresource the document's policy refuses is never
            // requested. The page logs the refusal on its own console; the
            // browser only sees console messages, so the new line is forwarded.
            let logged = self
                .page
                .as_ref()
                .map(|page| page.console_output().len())
                .unwrap_or(0);
            let allowed = match self.page.as_mut() {
                Some(page) => match resource.kind {
                    swiftforge_ipc::ResourceKind::Style => page.allow_stylesheet(&resource.url),
                    swiftforge_ipc::ResourceKind::Image => page.allow_image(&resource.url),
                    _ => page.allow_external_script(&resource.url),
                },
                None => true,
            };
            if !allowed {
                if let Some(page) = self.page.as_ref() {
                    let lines = page.console_output();
                    for line in lines.into_iter().skip(logged) {
                        out.push(Message::Console {
                            level: swiftforge_ipc::ConsoleLevel::Error,
                            text: line,
                        });
                    }
                }
                continue;
            }
            let id = self.next_request;
            self.next_request += 1;
            self.pending.push((
                id,
                match resource.kind {
                    swiftforge_ipc::ResourceKind::Style => Pending::Style,
                    swiftforge_ipc::ResourceKind::Script => Pending::Script {
                        url: resource.url.clone(),
                    },
                    _ => Pending::Image {
                        raw: resource.raw.clone(),
                        url: resource.url.clone(),
                    },
                },
            ));
            out.push(Message::RequestResource {
                request_id: id,
                url: resource.url,
                kind: resource.kind,
                credentials: swiftforge_ipc::Credentials::Include,
                referrer: Some(self.url.clone()),
            });
        }
        out
    }

    /// Apply one answer. Returns an console message when the browser could not
    /// supply the resource.
    pub fn apply_resource(
        &mut self,
        request_id: u64,
        _content_type: &str,
        body: &[u8],
    ) -> Option<Message> {
        let Some(pos) = self.pending.iter().position(|(id, _)| *id == request_id) else {
            return None;
        };
        let (_, pending) = self.pending.remove(pos);
        match pending {
            Pending::Style => {
                if !body.is_empty() {
                    self.css.push_str(&String::from_utf8_lossy(body));
                    self.css.push('\n');
                }
                None
            }
            Pending::Script { url } => {
                if !body.is_empty() {
                    self.script_bodies.insert(url, body.to_vec());
                }
                None
            }
            Pending::Image { raw, url } => {
                let _ = swiftforge_render::cache_image(&url, body);
                let _ = swiftforge_render::cache_image(&raw, body);
                None
            }
        }
    }

    /// Drop a failed request from the pending list.
    pub fn fail_resource(&mut self, request_id: u64, reason: &str) -> Message {
        self.pending.retain(|(id, _)| *id != request_id);
        Message::Console {
            level: swiftforge_ipc::ConsoleLevel::Error,
            text: format!("resource failed: {reason}"),
        }
    }

    pub fn has_pending_resources(&self) -> bool {
        !self.pending.is_empty()
    }

    /// The stylesheets received so far, applied to the page before painting.
    pub fn apply_stylesheets(&mut self) {
        if self.css.is_empty() || self.css_applied {
            return;
        }
        if let Some(page) = self.page.as_mut() {
            page.add_author_css(&self.css);
            self.css_applied = true;
        }
    }

    /// Execute the document's classic scripts in order. Errors become console
    /// messages; a failing script never stops the ones after it.
    pub fn run_scripts(&mut self) -> Vec<Message> {
        let url = self.url.clone();
        let bodies = std::mem::take(&mut self.script_bodies);
        let Some(page) = self.page.as_mut() else {
            return Vec::new();
        };
        let errors = page.run_scripts(&bodies, &url);
        self.script_bodies = bodies;
        errors
            .into_iter()
            .map(|text| Message::Console {
                level: swiftforge_ipc::ConsoleLevel::Error,
                text,
            })
            .collect()
    }

    /// Execute the document's module scripts. Their import graphs are fetched
    /// through the browser, so this can block on the pipe.
    pub fn run_module_scripts(&mut self) -> Vec<Message> {
        let url = self.url.clone();
        let Some(page) = self.page.as_mut() else {
            return Vec::new();
        };
        page.run_module_scripts(&url)
            .into_iter()
            .map(|text| Message::Console {
                level: swiftforge_ipc::ConsoleLevel::Error,
                text,
            })
            .collect()
    }

    /// Fire the document's `DOMContentLoaded` and `load` once its module scripts
    /// have run. A module is deferred, so a page that adds its listeners there
    /// (Speedometer's start button does) starts before these events. The page
    /// fires them only once.
    pub fn fire_load_events(&mut self) {
        if let Some(page) = self.page.as_mut() {
            page.fire_load_events_once();
        }
    }
}
