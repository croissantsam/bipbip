//! The interaction state the selector engine asks about.
//!
//! The page sets these before every cascade, the same way it advances the
//! animation clock, so a rule never matches a pointer or a focus ring the
//! document no longer has. Each chain is the target node followed by its
//! ancestors, which is what `:hover` and `:focus-within` need.

use std::cell::RefCell;

use swiftforge_dom::NodeId;

macro_rules! chain_state {
    ($name:ident) => {
        pub(crate) mod $name {
            use super::*;

            thread_local! {
                static CHAIN: RefCell<Option<Vec<NodeId>>> = const { RefCell::new(None) };
            }

            /// Replace the chain; `None` clears it.
            pub fn set(nodes: Option<Vec<NodeId>>) {
                CHAIN.with(|c| *c.borrow_mut() = nodes);
            }

            /// Does this chain contain `id`?
            pub fn contains(id: NodeId) -> bool {
                CHAIN.with(|c| {
                    c.borrow()
                        .as_ref()
                        .map(|nodes| nodes.contains(&id))
                        .unwrap_or(false)
                })
            }
        }
    };
}

chain_state!(hover_chain);
chain_state!(focus_chain);
chain_state!(active_chain);

pub(crate) mod scope_id {
    use super::*;

    thread_local! {
        static SCOPE: RefCell<Option<NodeId>> = const { RefCell::new(None) };
    }

    /// Set the element `:scope` matches. The caller is whoever knows the scoping
    /// root: `querySelectorAll` on an element, or a test that wants one. `None`
    /// means the document's root element, the spec's default.
    pub fn set(node: Option<NodeId>) {
        SCOPE.with(|c| *c.borrow_mut() = node);
    }

    /// The current scope root, if one was named.
    pub fn get() -> Option<NodeId> {
        SCOPE.with(|c| *c.borrow())
    }
}

pub(crate) mod target_id {
    use super::*;

    thread_local! {
        static TARGET: RefCell<Option<NodeId>> = const { RefCell::new(None) };
    }

    /// Set the element the URL fragment points at (`:target`).
    pub fn set(node: Option<NodeId>) {
        TARGET.with(|c| *c.borrow_mut() = node);
    }

    /// The current target element, if any.
    pub fn get() -> Option<NodeId> {
        TARGET.with(|c| *c.borrow())
    }
}
