//! Browser: the top-level engine object. Owns pages and the task scheduler.

use crate::page::Page;
use crate::Result;

/// Configuration for a [`Browser`]. Stable, serializable, no engine internals.
#[derive(Debug, Clone)]
pub struct BrowserConfig {
    /// User agent string reported to the network stack.
    pub user_agent: String,
    /// Whether diagnostic tracing is enabled.
    pub diagnostics: bool,
}

impl Default for BrowserConfig {
    fn default() -> Self {
        BrowserConfig {
            user_agent: "SwiftForge/0.1 (Macintosh; Apple Silicon)".to_string(),
            diagnostics: true,
        }
    }
}

/// The browser engine instance. Thread-confined: all methods must be called
/// from the thread that created it unless documented otherwise.
pub struct Browser {
    config: BrowserConfig,
    next_page_id: u64,
    pages: Vec<Page>,
}

impl Browser {
    /// Create a new browser with the given configuration.
    pub fn new(config: BrowserConfig) -> Self {
        tracing::info!(?config, "browser created");
        Browser {
            config,
            next_page_id: 1,
            pages: Vec::new(),
        }
    }

    /// Immutable access to the configuration.
    pub fn config(&self) -> &BrowserConfig {
        &self.config
    }

    /// Create a new page and return its id.
    pub fn create_page(&mut self) -> crate::page::PageId {
        let id = crate::page::PageId(self.next_page_id);
        self.next_page_id += 1;
        let page = Page::new(id);
        tracing::info!(page_id = ?id, "page created");
        self.pages.push(page);
        id
    }

    /// Look up a page mutably by id.
    pub fn page_mut(&mut self, id: crate::page::PageId) -> Result<&mut Page> {
        self.pages
            .iter_mut()
            .find(|p| p.id() == id)
            .ok_or(crate::Error::InvalidHandle("page"))
    }

    /// Look up a page immutably by id.
    pub fn page(&self, id: crate::page::PageId) -> Result<&Page> {
        self.pages
            .iter()
            .find(|p| p.id() == id)
            .ok_or(crate::Error::InvalidHandle("page"))
    }

    /// Destroy a page by id.
    pub fn destroy_page(&mut self, id: crate::page::PageId) -> Result<()> {
        let before = self.pages.len();
        self.pages.retain(|p| p.id() != id);
        if self.pages.len() == before {
            return Err(crate::Error::InvalidHandle("page"));
        }
        tracing::info!(page_id = ?id, "page destroyed");
        Ok(())
    }

    /// Number of live pages.
    pub fn page_count(&self) -> usize {
        self.pages.len()
    }
}