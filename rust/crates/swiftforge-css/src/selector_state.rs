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

/// The element `:popover-open` matches: the one open popover of the document
/// being cascaded. One at a time, like the browser's "auto" popovers, so this
/// is a single node and not a chain.
pub(crate) mod popover_open {
    use super::*;

    thread_local! {
        static NODE: RefCell<Option<NodeId>> = const { RefCell::new(None) };
    }

    /// Set the open popover; `None` closes it.
    pub fn set(node: Option<NodeId>) {
        NODE.with(|c| *c.borrow_mut() = node);
    }

    /// Is `id` the open popover?
    pub fn is(id: NodeId) -> bool {
        NODE.with(|c| *c.borrow() == Some(id))
    }
}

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

/// The session history `:visited` reads, with the URL of the document being
/// styled: a relative `href` resolves against it, exactly as the link paints.
///
/// The page hands the same list every frame, so the resolved set is built once
/// per history and kept until a different list (or document URL) arrives. A
/// link then costs one join and two set lookups, not a walk over the history.
pub(crate) mod visited {
    use super::*;
    use std::collections::HashSet;
    use std::rc::Rc;

    struct State {
        /// The document URL, as the page handed it; compared to spot a change.
        base: String,
        /// The parsed document URL, so a link needs no parse of its own.
        base_url: Option<url::Url>,
        /// The list the page last handed in, compared by identity.
        history: Rc<Vec<String>>,
        /// Every visited page, resolved and stripped of its fragment.
        pages: HashSet<String>,
    }

    thread_local! {
        static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
    }

    /// Replace the history; the page sets this before every cascade. An
    /// unchanged list rebuilds nothing.
    pub fn set(base: String, urls: Rc<Vec<String>>) {
        STATE.with(|state| {
            let mut state = state.borrow_mut();
            if let Some(current) = state.as_ref() {
                if current.base == base && Rc::ptr_eq(&current.history, &urls) {
                    return;
                }
            }
            let base_url = url::Url::parse(&base).ok();
            let pages = match &base_url {
                Some(base_url) => urls.iter().map(|url| page_of(base_url, url)).collect(),
                None => urls.iter().map(|url| without_fragment(url).to_string()).collect(),
            };
            *state = Some(State {
                base,
                base_url,
                history: urls,
                pages,
            });
        });
    }

    /// Forget the history: no link matches `:visited`.
    pub fn clear() {
        STATE.with(|c| *c.borrow_mut() = None);
    }

    /// Whether `href`, resolved against the document's URL, names a page the
    /// session visited. A fragment names a place inside a page the history
    /// already holds, so it does not make the link unvisited.
    pub fn matches(href: &str) -> bool {
        STATE.with(|state| {
            let state = state.borrow();
            let Some(state) = state.as_ref() else {
                return false;
            };
            let Some(base) = &state.base_url else {
                return false;
            };
            if state.pages.is_empty() {
                return false;
            }
            let Ok(target) = base.join(href.trim()) else {
                return false;
            };
            let target = target.to_string();
            state.pages.contains(&target) || state.pages.contains(without_fragment(&target))
        })
    }

    /// One visited entry as the page it names: resolved against the document
    /// URL when that works, and never carrying a fragment.
    fn page_of(base: &url::Url, entry: &str) -> String {
        match base.join(entry.trim()) {
            Ok(resolved) => without_fragment(resolved.as_str()).to_string(),
            Err(_) => without_fragment(entry).to_string(),
        }
    }

    fn without_fragment(url: &str) -> &str {
        url.split('#').next().unwrap_or(url)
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
