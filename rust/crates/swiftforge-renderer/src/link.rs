//! The renderer's end of the pipe, shared between the message loop and script
//! `fetch`.
//!
//! A script runs *inside* the message loop, and a brokered `fetch` has to read
//! its answer from the same reader the loop owns. Both sides therefore hold this
//! handle. Messages read during a fetch that it was not waiting for are not
//! dropped: they are deferred and handed back to the loop.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::rc::Rc;

use swiftforge_ipc::{FrameReader, FrameWriter, IpcError, Message};

type Input = Rc<RefCell<FrameReader<Box<dyn Read>>>>;
type Output = Rc<RefCell<FrameWriter<Box<dyn Write>>>>;

/// A shared, cloneable handle to the browser connection.
#[derive(Clone)]
pub struct Link {
    input: Input,
    output: Output,
    deferred: Rc<RefCell<VecDeque<Message>>>,
}

impl Link {
    pub fn new<R: Read + 'static, W: Write + 'static>(reader: R, writer: W) -> Self {
        Link {
            input: Rc::new(RefCell::new(FrameReader::new(Box::new(reader)))),
            output: Rc::new(RefCell::new(FrameWriter::new(Box::new(writer)))),
            deferred: Rc::default(),
        }
    }

    /// Write one message and flush it.
    pub fn send(&self, msg: &Message) -> Result<(), IpcError> {
        let mut out = self.output.borrow_mut();
        out.write_frame(msg)?;
        out.flush()
    }

    /// The next message for the main loop: anything a fetch deferred first.
    pub fn next(&self) -> Result<Option<Message>, IpcError> {
        if let Some(msg) = self.deferred.borrow_mut().pop_front() {
            return Ok(Some(msg));
        }
        self.next_raw()
    }

    /// Read straight from the pipe (a fetch waiting for its own answer).
    pub fn next_raw(&self) -> Result<Option<Message>, IpcError> {
        self.input.borrow_mut().read_frame()
    }

    /// Put a message back for the main loop.
    pub fn defer(&self, msg: Message) {
        self.deferred.borrow_mut().push_back(msg);
    }
}
