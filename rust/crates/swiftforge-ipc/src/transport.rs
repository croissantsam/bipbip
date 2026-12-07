//! Transports carry messages between the two ends.
//!
//! Phase 2 provides the in-process [`pair`]: two endpoints over shared queues,
//! so the browser and renderer can be wired together on one thread with the
//! same protocol that OS pipes will carry in phase 3.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

use crate::codec::IpcError;
use crate::message::{Direction, Message};

/// A message channel between the browser process and a renderer.
///
/// `send` is non-blocking and validated: the receiver of a message must be the
/// side that accepts its [`Direction`].
///
/// `try_recv` services the pipe — it carries out any write the pipe had no room
/// for last time — and then answers. `Ok(None)` means "nothing yet"; a failure
/// is reported only once the messages already received have been handed over.
pub trait Transport {
    fn send(&mut self, msg: Message) -> Result<(), IpcError>;
    fn try_recv(&mut self) -> Result<Option<Message>, IpcError>;
    fn close(&mut self);

    /// Whether a message `send` accepted is still waiting for room on the pipe.
    ///
    /// A caller that measures the peer's liveness must count only traffic that
    /// actually went out: a frame waiting for room says nothing about a peer
    /// that is not reading, and counting it would hold a stuck renderer's clock
    /// open forever.
    fn has_backlog(&self) -> bool {
        false
    }

    /// How many bytes are waiting behind the frame currently being written.
    ///
    /// The transport never refuses a `send` and has no `Busy` variant: a peer
    /// that is not reading cannot be the one asking for anything, so a refusal
    /// would have nobody to inform. What is queued is bounded by the engine that
    /// owns the process, which reads this and treats a backlog past its budget as
    /// a reader that has stopped — the crash path, not a wait.
    fn pending_bytes(&self) -> usize {
        0
    }
}

/// One endpoint of an in-process pair.
pub struct Loopback {
    outgoing: Rc<RefCell<VecDeque<Message>>>,
    incoming: Rc<RefCell<VecDeque<Message>>>,
    side: Direction,
    closed: Rc<Cell<bool>>,
}

/// Create a connected browser end and renderer end.
pub fn pair() -> (Loopback, Loopback) {
    let to_renderer = Rc::new(RefCell::new(VecDeque::new()));
    let to_browser = Rc::new(RefCell::new(VecDeque::new()));
    let closed = Rc::new(Cell::new(false));
    let browser = Loopback {
        outgoing: to_renderer.clone(),
        incoming: to_browser.clone(),
        side: Direction::BrowserToRenderer,
        closed: closed.clone(),
    };
    let renderer = Loopback {
        outgoing: to_browser,
        incoming: to_renderer,
        side: Direction::RendererToBrowser,
        closed,
    };
    (browser, renderer)
}

impl Transport for Loopback {
    fn send(&mut self, msg: Message) -> Result<(), IpcError> {
        if self.closed.get() {
            return Err(IpcError::Disconnected);
        }
        if msg.direction() != self.side {
            return Err(IpcError::WrongDirection {
                expected: self.side,
                got: msg.direction(),
            });
        }
        self.outgoing.borrow_mut().push_back(msg);
        Ok(())
    }

    fn try_recv(&mut self) -> Result<Option<Message>, IpcError> {
        if let Some(msg) = self.incoming.borrow_mut().pop_front() {
            return Ok(Some(msg));
        }
        if self.closed.get() {
            return Err(IpcError::Disconnected);
        }
        Ok(None)
    }

    fn close(&mut self) {
        self.closed.set(true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::message::Message;

    fn load(id: u64) -> Message {
        Message::LoadDocument {
            request_id: id,
            url: "https://a.example/".into(),
            body: b"<p>x</p>".to_vec(),
            content_type: "text/html".into(),
            headers: Vec::new(),
        }
    }

    fn request(id: u64) -> Message {
        Message::RequestResource {
            request_id: id,
            url: "https://a.example/a.js".into(),
            kind: crate::message::ResourceKind::Script,
            credentials: crate::message::Credentials::Include,
            referrer: None,
        }
    }

    #[test]
    fn messages_travel_in_both_directions() {
        let (mut browser, mut renderer) = pair();
        assert_eq!(browser.try_recv().unwrap(), None);

        browser.send(load(1)).unwrap();
        browser.send(load(2)).unwrap();
        assert_eq!(renderer.try_recv().unwrap(), Some(load(1)));
        assert_eq!(renderer.try_recv().unwrap(), Some(load(2)));
        assert_eq!(renderer.try_recv().unwrap(), None);

        renderer.send(request(3)).unwrap();
        assert_eq!(browser.try_recv().unwrap(), Some(request(3)));
    }

    #[test]
    fn a_side_cannot_send_the_other_sides_messages() {
        let (mut browser, mut renderer) = pair();
        assert!(matches!(
            renderer.send(load(1)),
            Err(IpcError::WrongDirection {
                expected: Direction::RendererToBrowser,
                got: Direction::BrowserToRenderer,
            })
        ));
        assert!(matches!(
            browser.send(request(1)),
            Err(IpcError::WrongDirection { .. })
        ));
        // Nothing was queued by the rejected sends.
        assert_eq!(renderer.try_recv().unwrap(), None);
    }

    #[test]
    fn closing_drains_then_reports_disconnected() {
        let (mut browser, mut renderer) = pair();
        browser.send(load(1)).unwrap();
        renderer.close();

        // Messages already sent are still delivered.
        assert_eq!(renderer.try_recv().unwrap(), Some(load(1)));
        assert!(matches!(renderer.try_recv(), Err(IpcError::Disconnected)));
        assert!(matches!(browser.send(load(2)), Err(IpcError::Disconnected)));
    }
}
