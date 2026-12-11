//! The renderer's end of the pipe, shared between the message loop and script
//! `fetch`.
//!
//! A script runs *inside* the message loop, and a brokered `fetch` has to read
//! its answer from the same reader the loop owns. Both sides therefore hold this
//! handle. Messages read during a fetch that it was not waiting for are not
//! dropped: they are deferred and handed back to the loop.
//!
//! The writing end is shareable with a fetch worker ([`LinkWriter`]): a fetch
//! that does not hold the interpreter must be able to send its request from
//! another thread. The reading end stays on the loop's thread, so exactly one
//! reader owns the pipe.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use swiftforge_ipc::{FrameReader, FrameWriter, IpcError, Message};

type Input = Rc<RefCell<FrameReader<Box<dyn Read>>>>;
type Output = Arc<Mutex<FrameWriter<Box<dyn Write + Send>>>>;

/// A shared, cloneable handle to the browser connection.
#[derive(Clone)]
pub struct Link {
    input: Input,
    output: Output,
    deferred: Rc<RefCell<VecDeque<Message>>>,
}

impl Link {
    pub fn new<R: Read + 'static, W: Write + Send + 'static>(reader: R, writer: W) -> Self {
        Link {
            input: Rc::new(RefCell::new(FrameReader::new(Box::new(reader)))),
            output: Arc::new(Mutex::new(FrameWriter::new(Box::new(writer)))),
            deferred: Rc::default(),
        }
    }

    /// Write one message and flush it.
    pub fn send(&self, msg: &Message) -> Result<(), IpcError> {
        self.writer().send(msg)
    }

    /// The writing end alone, for a thread that must send without reading:
    /// page script's `fetch` runs on a worker and only the loop may read.
    pub fn writer(&self) -> LinkWriter {
        LinkWriter {
            output: self.output.clone(),
        }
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

/// The writing end of a [`Link`], safe to move to a worker thread.
///
/// Frames are written whole under one lock, so two fetches answering at once
/// never interleave their bytes.
#[derive(Clone)]
pub struct LinkWriter {
    output: Output,
}

impl LinkWriter {
    /// Write one message and flush it.
    pub fn send(&self, msg: &Message) -> Result<(), IpcError> {
        let mut out = self
            .output
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        out.write_frame(msg)?;
        out.flush()
    }
}
