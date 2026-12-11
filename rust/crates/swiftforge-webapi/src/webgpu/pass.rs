//! The two pass encoders a page records into: one render pass and one compute
//! pass. Each is a plain JS object whose methods call the device.

use swiftforge_js::{Function, Interpreter, Result, Value};

use super::{guard, id_of, invalid, method, wrapper, Shared};

/// One open compute pass: the pipeline, the storage buffer, the dispatch.
pub(super) fn compute_pass(shared: &Shared, id: u32) -> Value {
    let o = wrapper("GPUComputePassEncoder", id);
    {
        let mut b = o.as_object().borrow_mut();
        let pipeline_state = shared.clone();
        b.set(
            "setPipeline",
            method(move |_it, args| {
                let pipeline = args
                    .first()
                    .and_then(id_of)
                    .ok_or_else(|| invalid("`setPipeline` needs a pipeline"))?;
                let set = pipeline_state
                    .borrow_mut()
                    .device
                    .set_compute_pipeline(id, pipeline);
                guard(&pipeline_state, set)
            }),
        );
        let group_state = shared.clone();
        b.set(
            "setBindGroup",
            method(move |_it, args| {
                let group = args
                    .get(1)
                    .and_then(id_of)
                    .ok_or_else(|| invalid("`setBindGroup` needs a bind group"))?;
                let set = group_state
                    .borrow_mut()
                    .device
                    .set_compute_bind_group(id, group);
                guard(&group_state, set)
            }),
        );
        let dispatch_state = shared.clone();
        b.set(
            "dispatchWorkgroups",
            method(move |_it, args| {
                let workgroups = args.first().map(|v| v.to_number() as u32).unwrap_or(0);
                let ran = dispatch_state
                    .borrow_mut()
                    .device
                    .dispatch_workgroups(id, workgroups);
                guard(&dispatch_state, ran)
            }),
        );
        let end_state = shared.clone();
        b.set(
            "end",
            method(move |_it, _args| {
                let closed = end_state.borrow_mut().device.end_compute_pass(id);
                guard(&end_state, closed)
            }),
        );
    }
    o
}

/// One open render pass: set the pipeline and the buffer, draw, end.
pub(super) fn pass_object(shared: &Shared, id: u32) -> Value {
    let o = wrapper("GPURenderPassEncoder", id);
    {
        let mut b = o.as_object().borrow_mut();
        let pipeline_state = shared.clone();
        b.set(
            "setPipeline",
            method(move |_it, args| {
                let pipeline = args
                    .first()
                    .and_then(id_of)
                    .ok_or_else(|| invalid("`setPipeline` needs a pipeline"))?;
                pipeline_state
                    .borrow_mut()
                    .device
                    .set_pipeline(id, pipeline)
                    .map_err(invalid)?;
                Ok(Value::Undefined)
            }),
        );
        let buffer_state = shared.clone();
        b.set(
            "setVertexBuffer",
            method(move |_it, args| {
                let buffer = args
                    .get(1)
                    .and_then(id_of)
                    .ok_or_else(|| invalid("`setVertexBuffer` needs a buffer"))?;
                buffer_state
                    .borrow_mut()
                    .device
                    .set_vertex_buffer(id, buffer)
                    .map_err(invalid)?;
                Ok(Value::Undefined)
            }),
        );
        let draw_state = shared.clone();
        b.set(
            "draw",
            method(move |_it, args| {
                let count = args.first().map(|v| v.to_number() as u32).unwrap_or(0);
                let instances = args.get(1).map(|v| v.to_number() as u32).unwrap_or(1);
                let first = args.get(2).map(|v| v.to_number() as u32).unwrap_or(0);
                draw_state
                    .borrow_mut()
                    .device
                    .draw(id, first, count, instances)
                    .map_err(invalid)?;
                Ok(Value::Undefined)
            }),
        );
        let group_state = shared.clone();
        b.set(
            "setBindGroup",
            method(move |_it, args| {
                let group = args
                    .get(1)
                    .and_then(id_of)
                    .ok_or_else(|| invalid("`setBindGroup` needs a bind group"))?;
                let set = group_state
                    .borrow_mut()
                    .device
                    .set_bind_group(id, group);
                guard(&group_state, set)
            }),
        );
        let index_state = shared.clone();
        b.set(
            "setIndexBuffer",
            method(move |_it, args| {
                // `setIndexBuffer(buffer, format)`: the format names how the
                // indices are stored, and this subset reads them as floats.
                let buffer = args
                    .first()
                    .and_then(id_of)
                    .ok_or_else(|| invalid("`setIndexBuffer` needs a buffer"))?;
                index_state
                    .borrow_mut()
                    .device
                    .set_index_buffer(id, buffer)
                    .map_err(invalid)?;
                Ok(Value::Undefined)
            }),
        );
        let indexed_state = shared.clone();
        b.set(
            "drawIndexed",
            method(move |_it, args| {
                let count = args.first().map(|v| v.to_number() as u32).unwrap_or(0);
                let first_index = args.get(1).map(|v| v.to_number() as u32).unwrap_or(0);
                indexed_state
                    .borrow_mut()
                    .device
                    .draw_indexed(id, first_index, count)
                    .map_err(invalid)?;
                Ok(Value::Undefined)
            }),
        );
        let end_state = shared.clone();
        b.set(
            "end",
            method(move |_it, _args| {
                end_state.borrow_mut().device.end_pass(id).map_err(invalid)?;
                Ok(Value::Undefined)
            }),
        );
    }
    o
}

