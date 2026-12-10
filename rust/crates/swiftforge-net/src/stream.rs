//! Server-sent events: a `text/event-stream` body read as the events arrive.
//!
//! The reader is fed a live response body (see
//! [`crate::UreqFetcher::open`]), so an event reaches the page when the server
//! writes it, not when the response ends — which for an event stream is never.
//!
//! Framing follows the `text/event-stream` format: fields are `event`, `data`,
//! `id` and `retry`; a line starting with `:` is a comment and keeps a proxy
//! from timing the connection out; a blank line dispatches the event; several
//! `data` lines join with `\n`. A stream that ends mid-event drops the partial
//! event, as a browser does.

use std::io::{BufRead, Read};

/// One dispatched event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    /// The `event` field; `message` when the server named none.
    pub event: String,
    pub data: String,
    pub id: Option<String>,
    /// The reconnection delay the server asked for, in milliseconds.
    pub retry: Option<u64>,
}

/// Reads events from an event-stream body.
pub struct EventStream<R: BufRead> {
    reader: R,
}

impl<R: BufRead> EventStream<R> {
    pub fn new(reader: R) -> Self {
        EventStream { reader }
    }

    /// The next event, `None` at the end of the stream.
    pub fn next_event(&mut self) -> std::io::Result<Option<Event>> {
        let mut event = String::from("message");
        let mut data: Vec<String> = Vec::new();
        let mut id = None;
        let mut retry = None;
        let mut saw_field = false;
        let mut line = String::new();
        loop {
            line.clear();
            if self.reader.read_line(&mut line)? == 0 {
                // End of stream: a half-written event is not dispatched.
                return Ok(None);
            }
            let line = line.trim_end_matches(['\r', '\n']);
            if line.is_empty() {
                if !saw_field {
                    continue;
                }
                return Ok(Some(Event {
                    event,
                    data: data.join("\n"),
                    id,
                    retry,
                }));
            }
            if line.starts_with(':') {
                continue;
            }
            let (field, value) = match line.split_once(':') {
                Some((field, value)) => (field, value.strip_prefix(' ').unwrap_or(value)),
                None => (line, ""),
            };
            match field {
                "event" => {
                    event = value.to_string();
                    saw_field = true;
                }
                "data" => {
                    data.push(value.to_string());
                    saw_field = true;
                }
                "id" => {
                    id = Some(value.to_string());
                    saw_field = true;
                }
                "retry" => {
                    retry = value.parse().ok();
                    saw_field = true;
                }
                _ => {}
            }
        }
    }

    /// The remaining events, as an iterator.
    pub fn into_events(self) -> Events<R> {
        Events { stream: self }
    }
}

/// The iterator [`EventStream::into_events`] returns.
pub struct Events<R: BufRead> {
    stream: EventStream<R>,
}

impl<R: BufRead> Iterator for Events<R> {
    type Item = std::io::Result<Event>;

    fn next(&mut self) -> Option<Self::Item> {
        match self.stream.next_event() {
            Ok(Some(event)) => Some(Ok(event)),
            Ok(None) => None,
            Err(error) => Some(Err(error)),
        }
    }
}

/// Read an event stream from a whole (already complete) body.
pub fn read_all(body: impl Read) -> std::io::Result<Vec<Event>> {
    let reader = std::io::BufReader::new(body);
    EventStream::new(reader).into_events().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blank_line_dispatches_and_data_lines_join() {
        let body = "event: tick\ndata: one\ndata: two\n\n: keepalive\n\ndata: three\n\n";
        let events = read_all(body.as_bytes()).expect("parse");
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].event, "tick");
        assert_eq!(events[0].data, "one\ntwo");
        assert_eq!(events[1].event, "message");
        assert_eq!(events[1].data, "three");
    }
}
