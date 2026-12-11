//! The accessibility tree, bound to the page.
//!
//! The tree itself lives in `swiftforge-a11y`: it takes a document, a viewport
//! size and the CSP inline-style flag through `PageSource`, and builds the roles,
//! names, states and frames from them. This module is the only tie: it implements
//! `PageSource` for the page, and re-exports the tree so a caller keeps reading
//! `swiftforge_page::a11y::…`.

pub use swiftforge_a11y::{
    A11yNode, AccessibilityTree, Announcement, Live, PageSource, Role, States,
};

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_dom::Document;

use crate::InteractivePage;

impl PageSource for InteractivePage {
    fn document(&self) -> Rc<RefCell<Document>> {
        self.dom()
    }

    fn viewport_size(&self) -> (f32, f32) {
        let viewport = self.viewport();
        (viewport.width, viewport.height)
    }

    fn inline_styles_allowed(&self) -> bool {
        InteractivePage::inline_styles_allowed(self)
    }
}
