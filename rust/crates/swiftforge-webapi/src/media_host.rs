//! The page host's half of the media element contract (`swiftforge_media::Host`).
//!
//! Media elements live in their own crate (ADR 0051). They need four things
//! from the page that owns a document: the virtual clock, a later task, a
//! fetch, and an event dispatch. This is where `WebState` answers them; no
//! other field of `WebState` crosses the boundary.

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_dom::{Document, NodeId};
use swiftforge_js::{Interpreter, Value};

use crate::context::{resolve_against, WebState};

impl swiftforge_media::Host for WebState {
    fn now_ms(&self) -> f64 {
        self.timers.borrow().now()
    }

    fn schedule_task(&self, delay_ms: f64, callback: Value) {
        // A media event is a page task, so it shares the timer queue with
        // `setTimeout`: the order a page sees is the one it saw before the
        // split.
        self.timers.borrow_mut().schedule(delay_ms, None, callback);
    }

    fn fetch(&self, src: &str) -> Result<Vec<u8>, String> {
        let url = if src.contains("://") || src.starts_with("blob:") {
            src.to_string()
        } else {
            resolve_against(&self.page_url.borrow(), src)
        };
        let fetcher = self.fetcher.borrow().clone();
        let Some(fetcher) = fetcher else {
            return Err(format!("no fetcher is set for {url}"));
        };
        match fetcher.fetch(&url, swiftforge_net::RedirectPolicy::default()) {
            Ok(response) => {
                let resource = response.into_resource();
                if resource.status >= 400 {
                    return Err(format!("{url} answered HTTP {}", resource.status));
                }
                Ok(resource.body)
            }
            Err(e) => Err(format!("{url}: {e}")),
        }
    }

    fn dispatch_event(
        &self,
        interp: &mut dyn swiftforge_js::NativeHost,
        document: &Rc<RefCell<Document>>,
        node: NodeId,
        kind: &str,
    ) {
        crate::event::dispatch_dom_event_with(interp, document, node, kind, &[]);
    }
}
