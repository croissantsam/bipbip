//! The dispatch entry point: `call_impl` builds one `Call` and hands it to the
//! family tables in `calls`, where the method bodies live.

use super::*;

impl DOMHandle {
    /// Internal call implementation shared by call and call_static.
    pub(crate) fn call_impl(
        d: std::cell::RefMut<'_, Document>,
        docs: &DocRegistry,
        canvases: &SharedCanvases,
        doc_key: usize,
        node: NodeId,
        method: &str,
        args: Vec<Value>,
        dom: SharedDom,
    ) -> swiftforge_js::Result<Value> {
        super::calls::dispatch(
            super::calls::Call {
                d,
                docs,
                canvases,
                doc_key,
                node,
                args,
                dom,
            },
            method,
        )
    }
}
