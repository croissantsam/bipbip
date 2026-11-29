//! Arena-based DOM.
//!
//! Nodes are stored in a slab and referenced by stable [`NodeId`] handles that
//! survive reallocation. Links are index-based (parent + child ranges) to keep
//! traversal cache-friendly and avoid pointer invalidation.

mod attributes;
mod document;
mod node;

pub use attributes::Attributes;
pub use document::{Document, NodeId};
pub use node::{Node, NodeKind};