//! Page and frame lifecycle state machine.

/// Stable identifier for a page within a browser.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PageId(pub u64);

/// The page lifecycle: the page exists, a load starts, the page closes.
///
/// The engine enters exactly these three states today. A finer split
/// (receiving a response, parsing, DOM ready, styles and layout, load complete)
/// belongs here when the code that enters each state exists, with its trace
/// event and its test in the same change (ADR 0049). A variant nothing sets
/// reads as capability the engine does not have.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageState {
    /// The page exists and holds no document.
    Created,
    /// A load started. `navigate` leaves this state before it returns, so a
    /// caller of `sf_page_state` reads it only from the trace log.
    Navigating,
    /// The page closed. `navigate` ends here until navigation is implemented.
    Closed,
}

impl PageState {
    /// Stable string label used in logs and diagnostics.
    pub fn as_str(self) -> &'static str {
        match self {
            PageState::Created => "created",
            PageState::Navigating => "navigating",
            PageState::Closed => "closed",
        }
    }
}

/// A single page. Initially a single frame; designed for future nested frames.
pub struct Page {
    id: PageId,
    state: PageState,
    url: Option<String>,
    viewport: Viewport,
    /// Session history: list of visited URLs and the current index.
    history: Vec<String>,
    history_pos: usize,
}

/// Viewport geometry in CSS pixels plus device scale factor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Viewport {
    pub width: u32,
    pub height: u32,
    pub device_scale_factor: f32,
}

impl Default for Viewport {
    fn default() -> Self {
        Viewport {
            width: 1280,
            height: 800,
            device_scale_factor: 1.0,
        }
    }
}

impl Page {
    pub(crate) fn new(id: PageId) -> Self {
        Page {
            id,
            state: PageState::Created,
            url: None,
            viewport: Viewport::default(),
            history: Vec::new(),
            history_pos: 0,
        }
    }

    pub fn id(&self) -> PageId {
        self.id
    }

    pub fn state(&self) -> PageState {
        self.state
    }

    pub fn url(&self) -> Option<&str> {
        self.url.as_deref()
    }

    pub fn viewport(&self) -> Viewport {
        self.viewport
    }

    /// Transition to a new state, emitting a trace event.
    pub(crate) fn transition(&mut self, to: PageState) {
        if self.state != to {
            tracing::info!(page_id = ?self.id, from = self.state.as_str(), to = to.as_str(), "page state");
            self.state = to;
        }
    }

    /// Begin navigation to `url`. URL parsing/loading lands in later milestones.
    pub fn navigate(&mut self, url: &str) -> crate::Result<()> {
        self.transition(PageState::Navigating);
        self.url = Some(url.to_string());
        // M0: stop here. Parsing/layout/load arrive in M1+.
        self.transition(PageState::Closed);
        Err(crate::Error::Unimplemented("navigation"))
    }

    /// Update the viewport (e.g. on resize).
    pub fn set_viewport(&mut self, width: u32, height: u32, dsf: f32) {
        self.viewport = Viewport {
            width,
            height,
            device_scale_factor: dsf,
        };
        tracing::debug!(page_id = ?self.id, width, height, dsf, "viewport updated");
    }

    /// Record a committed navigation in session history (truncating forward).
    pub fn commit_history(&mut self, url: &str) {
        self.history.truncate(self.history_pos + 1);
        self.history.push(url.to_string());
        self.history_pos = self.history.len() - 1;
        self.url = Some(url.to_string());
    }

    pub fn can_go_back(&self) -> bool {
        self.history_pos > 0
    }

    pub fn can_go_forward(&self) -> bool {
        self.history_pos + 1 < self.history.len()
    }

    /// Move back in history. Returns the URL to load, if any.
    pub fn go_back(&mut self) -> Option<String> {
        if self.history_pos == 0 {
            return None;
        }
        self.history_pos -= 1;
        let u = self.history[self.history_pos].clone();
        self.url = Some(u.clone());
        Some(u)
    }

    /// Move forward in history. Returns the URL to load, if any.
    pub fn go_forward(&mut self) -> Option<String> {
        if self.history_pos + 1 >= self.history.len() {
            return None;
        }
        self.history_pos += 1;
        let u = self.history[self.history_pos].clone();
        self.url = Some(u.clone());
        Some(u)
    }

    pub fn history_len(&self) -> usize {
        self.history.len()
    }

    pub fn history_pos(&self) -> usize {
        self.history_pos
    }
}