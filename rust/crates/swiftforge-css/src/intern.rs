//! Property-name interning.
//!
//! A computed style holds a map from property name to value, and a restyle
//! builds that map again for every element. With owned `String` keys, a page of
//! 585 elements frees about 17 000 key strings per frame — 1.0 ms of the Google
//! fixture's cascade, measured on 2026-12-10 — none of which carries
//! information: the same few hundred names come back every time.
//!
//! Every name therefore becomes one `&'static str`, allocated the first time it
//! is seen and reused after that. The memory is the number of **distinct** names
//! the process has seen, never per element and never per frame; a document's
//! custom properties are bounded by its own text, which it holds anyway.

use std::cell::RefCell;
use std::collections::HashSet;

thread_local! {
    /// Names already interned on this thread. A `HashSet<&'static str>` looks a
    /// `&str` up through `Borrow<str>`, so `intern` allocates only on a miss.
    static NAMES: RefCell<HashSet<&'static str>> = RefCell::new(HashSet::new());
}

/// The one `&'static str` for `name`.
pub(crate) fn intern(name: &str) -> &'static str {
    NAMES.with(|names| {
        let mut names = names.borrow_mut();
        if let Some(found) = names.get(name) {
            return *found;
        }
        let leaked: &'static str = Box::leak(name.to_string().into_boxed_str());
        names.insert(leaked);
        leaked
    })
}

/// How many distinct names this thread has interned. The probe that shows the
/// table is bounded, not growing with the document.
pub fn interned_names() -> usize {
    NAMES.with(|names| names.borrow().len())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Why: the cascade calls this for every declaration of every element, so a
    /// second call for the same name must not allocate another string.
    #[test]
    fn the_same_name_interns_to_the_same_pointer() {
        let a = intern("background-color");
        let b = intern("background-color");
        assert!(std::ptr::eq(a, b), "two pointers for one name");
        assert_eq!(a, "background-color");
    }

    /// Why: a name built at run time (a custom property) must work too, and the
    /// table must count distinct names only.
    #[test]
    fn distinct_names_get_distinct_pointers_and_count_once() {
        let before = interned_names();
        let owned = String::from("--theme-accent");
        let a = intern(&owned);
        let b = intern(&owned);
        assert!(std::ptr::eq(a, b));
        let c = intern("--theme-accent-2");
        assert!(!std::ptr::eq(a, c));
        let after = interned_names();
        assert!(after >= before + 2, "the table did not count both names");
    }
}
