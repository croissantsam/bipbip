//! Script `fetch` answered by the browser process.
//!
//! The renderer has no network (ADR 0010). When page script calls `fetch`, this
//! [`Fetcher`] turns it into `RequestResource` and waits for the browser's
//! answer, so cookies, identity headers and policy stay on the privileged side.

use std::cell::Cell;

use swiftforge_ipc::{Credentials, Message, ResourceKind};
use swiftforge_net::{FetchError, FetchRequest, Fetcher, RedirectPolicy, Response};

use crate::link::Link;

/// A [`Fetcher`] that asks the browser and blocks for the answer.
pub struct BrokeredFetch {
    link: Link,
    /// The document this fetcher serves. One process hosts several tabs, so a
    /// request has to say whose it is: unscoped, it would reach the browser as
    /// the first tab's and a second tab's render would wait for an answer that
    /// never comes.
    target: u64,
    next_request: Cell<u64>,
}

impl BrokeredFetch {
    pub fn new(link: Link, target: u64) -> Self {
        BrokeredFetch {
            link,
            target,
            // The main resource path numbers from 1; stay out of its way.
            next_request: Cell::new(1_000_000),
        }
    }
}

impl Fetcher for BrokeredFetch {
    fn fetch(&self, url: &str, policy: RedirectPolicy) -> Result<Response, FetchError> {
        self.fetch_request(&FetchRequest::get(url).with_policy(policy))
    }

    fn fetch_request(&self, req: &FetchRequest) -> Result<Response, FetchError> {
        let request_id = self.next_request.get();
        self.next_request.set(request_id + 1);
        // Only the referrer travels: the browser's broker derives `Origin`,
        // attaches cookies and applies redirect policy.
        let request = Message::RequestResource {
            request_id,
            url: req.url.clone(),
            kind: ResourceKind::Other,
            credentials: Credentials::Include,
            referrer: req.referer.clone(),
        };
        self.link
            .send(&if self.target == 0 {
                request
            } else {
                // Renderer-to-browser scoping is `FromTarget`; an unscoped
                // request would be answered for the first tab of the process.
                Message::FromTarget {
                    target: self.target,
                    inner: Box::new(request),
                }
            })
            .map_err(|e| FetchError::Transport(e.to_string()))?;
        loop {
            let Some(mut msg) = self
                .link
                .next_raw()
                .map_err(|e| FetchError::Transport(e.to_string()))?
            else {
                return Err(FetchError::Transport(
                    "browser closed the pipe during fetch".into(),
                ));
            };
            // This document's answer is enveloped (`ToTarget`): anything
            // scoped to another tab of the process goes back for the main loop.
            if let Message::ToTarget { target, inner } = msg {
                if target != self.target {
                    self.link.defer(Message::ToTarget { target, inner });
                    continue;
                }
                msg = *inner;
            }
            // The browser offered this process's worker a request it controls.
            // Answering here, inside the wait, is what keeps the two from
            // waiting on each other: this call is already reading the pipe
            // (ADR 0058, D6).
            if let Message::ServiceWorkerFetch { id, url, method } = &msg {
                let outcome = crate::service_worker::fetch_outcome(url, method);
                let answer = Message::ServiceWorkerFetchAnswer {
                    id: *id,
                    outcome,
                };
                let scoped = if self.target == 0 {
                    answer
                } else {
                    Message::ToTarget {
                        target: self.target,
                        inner: Box::new(answer),
                    }
                };
                self.link
                    .send(&scoped)
                    .map_err(|e| FetchError::Transport(e.to_string()))?;
                continue;
            }
            match msg {
                Message::ResourceReady {
                    request_id: id,
                    status,
                    content_type,
                    body,
                } if id == request_id => {
                    let mut headers = Vec::new();
                    if !content_type.is_empty() {
                        headers.push(("content-type".to_string(), content_type));
                    }
                    return Ok(Response {
                        status,
                        url: req.url.clone(),
                        headers,
                        body,
                    });
                }
                Message::ResourceFailed { request_id: id, reason } if id == request_id => {
                    return Err(FetchError::Transport(reason));
                }
                other => self.link.defer(other),
            }
        }
    }
}
