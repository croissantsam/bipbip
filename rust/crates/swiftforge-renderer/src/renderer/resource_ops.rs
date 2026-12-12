//! The document's subresources and scripts: what the renderer asks the browser
//! for, what it does with the answers, and when it runs script.

use swiftforge_ipc::Message;

use crate::resources;
use crate::{Link, Pending, Renderer};

/// Ids of module requests stay above the document's own subresource ids, which
/// start at 1 and only climb with the document.
static MODULE_REQUEST: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(1 << 40);

/// Ask the browser for every URL of one import level, then read until each has
/// an answer.
///
/// The message loop is the pipe's only reader, so the level goes out whole and
/// is read afterwards: one round trip per level, not one per module. A message
/// that is not an answer of this batch is deferred for the loop.
fn fetch_module_level(
    link: &Link,
    router: &std::sync::Arc<crate::brokered::FetchRouter>,
    target: u64,
    referrer: &str,
    urls: &[String],
) -> Vec<Result<swiftforge_net::Response, swiftforge_net::FetchError>> {
    type Answer = Result<swiftforge_net::Response, swiftforge_net::FetchError>;
    use std::sync::atomic::Ordering;
    let mut wanted: std::collections::HashMap<u64, usize> = std::collections::HashMap::new();
    let mut answers: Vec<Option<Answer>> = (0..urls.len()).map(|_| None).collect();
    for (index, url) in urls.iter().enumerate() {
        let request_id = MODULE_REQUEST.fetch_add(1, Ordering::SeqCst);
        let request = Message::RequestResource {
            request_id,
            url: url.clone(),
            kind: swiftforge_ipc::ResourceKind::Module,
            credentials: swiftforge_ipc::Credentials::Include,
            referrer: Some(referrer.to_string()),
        };
        match link.send(&request) {
            Ok(()) => {
                wanted.insert(request_id, index);
            }
            Err(error) => {
                answers[index] = Some(Err(swiftforge_net::FetchError::Transport(error.to_string())))
            }
        }
    }
    let mut left = wanted.len();
    // A peer that never answers must not hold the document for ever.
    let mut budget = 4096usize;
    while left > 0 && budget > 0 {
        budget -= 1;
        let next = match link.next_raw() {
            Ok(Some(message)) => message,
            Ok(None) => break,
            Err(error) => {
                let text = error.to_string();
                for (_, index) in wanted.drain() {
                    answers[index] = Some(Err(swiftforge_net::FetchError::Transport(text.clone())));
                }
                break;
            }
        };
        // A page fetch worker's answer is not ours; the router takes it.
        if router.route(&next) {
            continue;
        }
        match next {
            Message::ResourceReady {
                request_id,
                status,
                content_type,
                body,
            } if wanted.contains_key(&request_id) => {
                if let Some(index) = wanted.remove(&request_id) {
                    answers[index] = Some(Ok(swiftforge_net::Response {
                        status,
                        url: urls[index].clone(),
                        headers: vec![("content-type".to_string(), content_type)],
                        body,
                    }));
                    left -= 1;
                }
            }
            Message::ResourceFailed { request_id, reason }
                if wanted.contains_key(&request_id) =>
            {
                if let Some(index) = wanted.remove(&request_id) {
                    answers[index] = Some(Err(swiftforge_net::FetchError::Transport(reason)));
                    left -= 1;
                }
            }
            Message::Shutdown => {
                link.defer(Message::Shutdown);
                break;
            }
            Message::ToTarget {
                target: other,
                inner,
            } => match *inner {
                // This process's worker asks for a request only the loop can
                // serve (ADR 0058, D6), and the loop is already reading.
                Message::ServiceWorkerFetch { id, url, method } if other == target => {
                    let answer = crate::service_worker::answer_fetch(id, &url, &method);
                    let _ = link.send(&answer);
                }
                inner => link.defer(Message::ToTarget {
                    target: other,
                    inner: Box::new(inner),
                }),
            },
            other => link.defer(other),
        }
    }
    // Whatever the browser never answered is a failure, not a hang.
    for (_, index) in wanted {
        answers[index] = Some(Err(swiftforge_net::FetchError::Transport(
            "the browser did not answer the module".into(),
        )));
    }
    answers
        .into_iter()
        .map(|answer| {
            answer.unwrap_or_else(|| {
                Err(swiftforge_net::FetchError::Transport(
                    "the browser did not answer the module".into(),
                ))
            })
        })
        .collect()
}

impl Renderer {
    /// A navigation the document asked for (`location.assign`), if any, as the
    /// message the browser handles.
    /// The media elements whose page read a picture since the last call.
    ///
    /// The demand goes out at once, not with the next painted frame: a page
    /// whose script waits for its first captured picture would otherwise wait
    /// for a repaint it does not cause (ADR 0077).
    pub fn take_picture_demands(&mut self) -> Vec<Message> {
        let Some(page) = self.page.as_mut() else {
            return Vec::new();
        };
        page.take_picture_demands()
            .into_iter()
            .map(|node| Message::MediaPictureWanted { node })
            .collect()
    }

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
    /// through the browser, one level at a time: the loop sends a whole level,
    /// then reads until every answer is in (ADR 0056, D4).
    pub fn run_module_scripts(&mut self) -> Vec<Message> {
        let url = self.url.clone();
        let link = self.link.clone();
        let router = self.fetch_router.clone();
        let target = self.target;
        let Some(page) = self.page.as_mut() else {
            return Vec::new();
        };
        let errors = match link {
            Some(link) => {
                let referrer = url.clone();
                page.run_module_scripts_batched(&url, &move |urls: &[String]| {
                    fetch_module_level(&link, &router, target, &referrer, urls)
                })
            }
            // No pipe (a unit test): nothing to batch through.
            None => page.run_module_scripts(&url),
        };
        errors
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
