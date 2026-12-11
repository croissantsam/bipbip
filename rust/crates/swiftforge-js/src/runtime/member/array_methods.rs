//! The implementation of one `Array.prototype` method, applied to a real array.
//!
//! The methods live on `Array.prototype` as *generic* functions: one function
//! object per name, shared by every array (`[].push === Array.prototype.push`),
//! reading the receiver from `this`. This module is the implementation side of
//! that contract — it works on the array it is handed, never on the array a
//! method was read from. `objects::proto_array_method` resolves the receiver
//! (an array is used as it is; an array-like or a string is materialised, with
//! the mutation written back), then calls in here.
//!
//! Extracting a method is observable JS: jQuery does `var push = arr.push` and
//! installs it on `jQuery.fn`, so a method bound to the array it was read from
//! breaks every jQuery object. That is why these are ordinary functions of
//! `this` rather than closures over a receiver.

use super::*;

/// One array method, applied to `arr`. `None` when `name` is not an array
/// method this engine implements.
pub(crate) fn apply(
    it: &mut dyn crate::runtime::native::NativeHost,
    arr: &Rc<RefCell<Object>>,
    name: &str,
    args: &[Value],
) -> Option<Result<Value>> {
    Some(match name {
        "push" => push(arr, args),
        "pop" => pop(arr),
        "shift" => shift(arr),
        "unshift" => unshift(arr, args),
        "join" | "toString" => join(it, arr, args),
        "indexOf" => index_of(arr, args),
        "lastIndexOf" => last_index_of(arr, args),
        "forEach" => for_each(it, arr, args),
        "map" => map(it, arr, args),
        "filter" => filter(it, arr, args),
        "fill" => fill(arr, args),
        "slice" => slice(arr, args),
        "reverse" => reverse(arr),
        "sort" => sort(it, arr, args),
        "toSorted" => to_sorted(it, arr, args),
        "toReversed" => to_reversed(arr),
        "with" => with(arr, args),
        "splice" => splice(arr, args),
        "flat" => flat(arr, args),
        "flatMap" => flat_map(it, arr, args),
        "find" => find(it, arr, args),
        "findIndex" => find_index(it, arr, args),
        "findLast" => find_last(it, arr, args),
        "findLastIndex" => find_last_index(it, arr, args),
        "at" => at(arr, args),
        "some" => some(it, arr, args),
        "every" => every(it, arr, args),
        "reduce" => reduce(it, arr, args),
        "reduceRight" => reduce_right(it, arr, args),
        "concat" => concat(arr, args),
        "includes" => includes(arr, args),
        "keys" => Ok(Value::array((0..len(arr)).map(|i| Value::Number(i as f64)).collect())),
        "values" => Ok(Value::array(elements(arr))),
        "entries" => Ok(Value::array(
            elements(arr)
                .into_iter()
                .enumerate()
                .map(|(i, v)| Value::array(vec![Value::Number(i as f64), v]))
                .collect(),
        )),
        _ => return None,
    })
}

fn len(arr: &Rc<RefCell<Object>>) -> usize {
    arr.borrow().elements.len()
}

fn elements(arr: &Rc<RefCell<Object>>) -> Vec<Value> {
    arr.borrow().elements.clone()
}

fn receiver(arr: &Rc<RefCell<Object>>) -> Value {
    Value::Object(arr.clone())
}

/// The callback argument of the index-based methods.
fn callback(args: &[Value]) -> Value {
    args.first().cloned().unwrap_or(Value::Undefined)
}

fn push(arr: &Rc<RefCell<Object>>, args: &[Value]) -> Result<Value> {
    let mut a = arr.borrow_mut();
    for v in args {
        a.elements.push(v.clone());
    }
    Ok(Value::Number(a.elements.len() as f64))
}

fn pop(arr: &Rc<RefCell<Object>>) -> Result<Value> {
    Ok(arr.borrow_mut().elements.pop().unwrap_or(Value::Undefined))
}

fn shift(arr: &Rc<RefCell<Object>>) -> Result<Value> {
    let mut a = arr.borrow_mut();
    if a.elements.is_empty() {
        Ok(Value::Undefined)
    } else {
        Ok(a.elements.remove(0))
    }
}

fn unshift(arr: &Rc<RefCell<Object>>, args: &[Value]) -> Result<Value> {
    let mut a = arr.borrow_mut();
    let mut new = args.to_vec();
    new.extend(a.elements.iter().cloned());
    a.elements = new;
    Ok(Value::Number(a.elements.len() as f64))
}

fn join(it: &mut dyn crate::runtime::native::NativeHost, arr: &Rc<RefCell<Object>>, args: &[Value]) -> Result<Value> {
    let sep = args.first().cloned().unwrap_or(Value::string(","));
    it.array_join(arr, &sep)
}

fn index_of(arr: &Rc<RefCell<Object>>, args: &[Value]) -> Result<Value> {
    let needle = args.first().cloned().unwrap_or(Value::Undefined);
    let a = arr.borrow();
    let from = args.get(1).map(|v| v.to_number() as i64).unwrap_or(0);
    let start = if from < 0 {
        (a.elements.len() as i64 + from).max(0) as usize
    } else {
        from.min(a.elements.len() as i64) as usize
    };
    let idx = a.elements[start.min(a.elements.len())..]
        .iter()
        .position(|v| v.strict_eq(&needle))
        .map(|i| i + start);
    Ok(Value::Number(idx.map(|i| i as f64).unwrap_or(-1.0)))
}

fn last_index_of(arr: &Rc<RefCell<Object>>, args: &[Value]) -> Result<Value> {
    let needle = args.first().cloned().unwrap_or(Value::Undefined);
    let a = arr.borrow();
    if a.elements.is_empty() {
        return Ok(Value::Number(-1.0));
    }
    let from = args
        .get(1)
        .map(|v| v.to_number() as i64)
        .unwrap_or(a.elements.len() as i64 - 1);
    let start = if from < 0 {
        a.elements.len() as i64 + from
    } else {
        from.min(a.elements.len() as i64 - 1)
    };
    if start < 0 {
        return Ok(Value::Number(-1.0));
    }
    let idx = a.elements[..=start as usize]
        .iter()
        .rposition(|v| v.strict_eq(&needle));
    Ok(Value::Number(idx.map(|i| i as f64).unwrap_or(-1.0)))
}

fn for_each(it: &mut dyn crate::runtime::native::NativeHost, arr: &Rc<RefCell<Object>>, args: &[Value]) -> Result<Value> {
    let cb = callback(args);
    for (i, v) in elements(arr).into_iter().enumerate() {
        it.invoke(Value::Undefined, cb.clone(), vec![v, Value::Number(i as f64), receiver(arr)])?;
    }
    Ok(Value::Undefined)
}

fn map(it: &mut dyn crate::runtime::native::NativeHost, arr: &Rc<RefCell<Object>>, args: &[Value]) -> Result<Value> {
    let cb = callback(args);
    let mut out = Vec::new();
    for (i, v) in elements(arr).into_iter().enumerate() {
        out.push(it.invoke(Value::Undefined, cb.clone(), vec![v, Value::Number(i as f64), receiver(arr)])?);
    }
    Ok(Value::array(out))
}

fn filter(it: &mut dyn crate::runtime::native::NativeHost, arr: &Rc<RefCell<Object>>, args: &[Value]) -> Result<Value> {
    let cb = callback(args);
    let mut out = Vec::new();
    for (i, v) in elements(arr).into_iter().enumerate() {
        let keep = it.invoke(Value::Undefined, cb.clone(), vec![v.clone(), Value::Number(i as f64), receiver(arr)])?;
        if keep.is_truthy() {
            out.push(v);
        }
    }
    Ok(Value::array(out))
}

fn fill(arr: &Rc<RefCell<Object>>, args: &[Value]) -> Result<Value> {
    let mut a = arr.borrow_mut();
    let v = args.first().cloned().unwrap_or(Value::Undefined);
    let len = a.elements.len() as i64;
    let mut start = args.get(1).map(|v| v.to_number() as i64).unwrap_or(0);
    if start < 0 { start = (len + start).max(0); } else { start = start.min(len); }
    let mut end = args.get(2).map(|v| v.to_number() as i64).unwrap_or(len);
    if end < 0 { end = (len + end).max(0); } else { end = end.min(len); }
    for i in start..end {
        if let Some(el) = a.elements.get_mut(i as usize) {
            *el = v.clone();
        }
    }
    Ok(receiver(arr))
}

fn slice(arr: &Rc<RefCell<Object>>, args: &[Value]) -> Result<Value> {
    let a = arr.borrow();
    let len = a.elements.len() as i64;
    // Negative indices count from the end: a state machine pops its stack with
    // `stack.slice(0, -n)`.
    let mut start = args.first().map(|v| v.to_number() as i64).unwrap_or(0);
    if start < 0 { start = (len + start).max(0); } else { start = start.min(len); }
    let mut end = args.get(1).map(|v| v.to_number() as i64).unwrap_or(len);
    if end < 0 { end = (len + end).max(0); } else { end = end.min(len); }
    if end < start { end = start; }
    Ok(Value::array(a.elements[start as usize..end as usize].to_vec()))
}

fn reverse(arr: &Rc<RefCell<Object>>) -> Result<Value> {
    arr.borrow_mut().elements.reverse();
    Ok(receiver(arr))
}

/// The default comparator is `ToString` on both elements, as in JS; a
/// comparator function is called with `(a, b)` and a positive result means
/// `a` sorts after `b`.
fn sort_items(it: &mut dyn crate::runtime::native::NativeHost, items: &mut [Value], cmp: &Value) -> Result<()> {
    // A native stable sort. The comparator is a JS call, so an error cannot
    // leave the slice half-sorted through `sort_by`: it is recorded and the
    // comparison answers `Equal` from then on, then the error is returned.
    if matches!(cmp, Value::Undefined) {
        let mut keyed: Vec<(String, Value)> = Vec::with_capacity(items.len());
        for v in items.iter() {
            keyed.push((it.to_primitive(v, true)?.to_string(), v.clone()));
        }
        keyed.sort_by(|a, b| a.0.cmp(&b.0));
        for (slot, (_, v)) in items.iter_mut().zip(keyed) {
            *slot = v;
        }
        return Ok(());
    }
    let mut err: Option<Error> = None;
    items.sort_by(|a, b| {
        if err.is_some() {
            return std::cmp::Ordering::Equal;
        }
        match it.invoke(Value::Undefined, cmp.clone(), vec![a.clone(), b.clone()]) {
            Ok(r) => {
                let n = r.to_number();
                if n > 0.0 {
                    std::cmp::Ordering::Greater
                } else if n < 0.0 {
                    std::cmp::Ordering::Less
                } else {
                    std::cmp::Ordering::Equal
                }
            }
            Err(e) => {
                err = Some(e);
                std::cmp::Ordering::Equal
            }
        }
    });
    match err {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

fn sort(it: &mut dyn crate::runtime::native::NativeHost, arr: &Rc<RefCell<Object>>, args: &[Value]) -> Result<Value> {
    let cmp = args.first().cloned().unwrap_or(Value::Undefined);
    let mut items = elements(arr);
    sort_items(it, &mut items, &cmp)?;
    arr.borrow_mut().elements = items;
    Ok(receiver(arr))
}

fn to_sorted(it: &mut dyn crate::runtime::native::NativeHost, arr: &Rc<RefCell<Object>>, args: &[Value]) -> Result<Value> {
    let cmp = args.first().cloned().unwrap_or(Value::Undefined);
    let mut items = elements(arr);
    sort_items(it, &mut items, &cmp)?;
    Ok(Value::array(items))
}

fn to_reversed(arr: &Rc<RefCell<Object>>) -> Result<Value> {
    let mut out = elements(arr);
    out.reverse();
    Ok(Value::array(out))
}

fn with(arr: &Rc<RefCell<Object>>, args: &[Value]) -> Result<Value> {
    let idx = args.first().map(|v| v.to_number() as i64).unwrap_or(0);
    let value = args.get(1).cloned().unwrap_or(Value::Undefined);
    let mut out = elements(arr);
    let len = out.len() as i64;
    let i = if idx < 0 { len + idx } else { idx };
    if i < 0 || i >= len {
        return Err(Error::new("RangeError: invalid index"));
    }
    out[i as usize] = value;
    Ok(Value::array(out))
}

fn splice(arr: &Rc<RefCell<Object>>, args: &[Value]) -> Result<Value> {
    let mut a = arr.borrow_mut();
    let len = a.elements.len() as i64;
    let mut start = args.first().map(|v| v.to_number() as i64).unwrap_or(0);
    if start < 0 { start = (len + start).max(0); } else { start = start.min(len); }
    let del = args.get(1).map(|v| v.to_number() as i64).unwrap_or(len - start).max(0);
    let end = (start + del).min(len) as usize;
    let removed: Vec<Value> = a.elements[start as usize..end].to_vec();
    let insert = if args.len() > 2 { args[2..].to_vec() } else { Vec::new() };
    a.elements.splice(start as usize..end, insert);
    Ok(Value::array(removed))
}

fn flat(arr: &Rc<RefCell<Object>>, args: &[Value]) -> Result<Value> {
    let depth = args.first().map(|v| v.to_number() as usize).unwrap_or(1);
    let mut out = Vec::new();
    flat_helper(&elements(arr), depth, &mut out);
    Ok(Value::array(out))
}

fn flat_map(it: &mut dyn crate::runtime::native::NativeHost, arr: &Rc<RefCell<Object>>, args: &[Value]) -> Result<Value> {
    let cb = callback(args);
    let mut out = Vec::new();
    for (i, v) in elements(arr).into_iter().enumerate() {
        let r = it.invoke(Value::Undefined, cb.clone(), vec![v, Value::Number(i as f64), receiver(arr)])?;
        if let Value::Object(o) = &r {
            if o.borrow().is_array {
                out.extend(o.borrow().elements.clone());
                continue;
            }
        }
        out.push(r);
    }
    Ok(Value::array(out))
}

fn find(it: &mut dyn crate::runtime::native::NativeHost, arr: &Rc<RefCell<Object>>, args: &[Value]) -> Result<Value> {
    let cb = callback(args);
    for (i, v) in elements(arr).into_iter().enumerate() {
        if it.invoke(Value::Undefined, cb.clone(), vec![v.clone(), Value::Number(i as f64), receiver(arr)])?.is_truthy() {
            return Ok(v);
        }
    }
    Ok(Value::Undefined)
}

fn find_index(it: &mut dyn crate::runtime::native::NativeHost, arr: &Rc<RefCell<Object>>, args: &[Value]) -> Result<Value> {
    let cb = callback(args);
    for (i, v) in elements(arr).into_iter().enumerate() {
        if it.invoke(Value::Undefined, cb.clone(), vec![v, Value::Number(i as f64), receiver(arr)])?.is_truthy() {
            return Ok(Value::Number(i as f64));
        }
    }
    Ok(Value::Number(-1.0))
}

fn find_last(it: &mut dyn crate::runtime::native::NativeHost, arr: &Rc<RefCell<Object>>, args: &[Value]) -> Result<Value> {
    let cb = callback(args);
    for (i, v) in elements(arr).into_iter().enumerate().rev() {
        if it.invoke(Value::Undefined, cb.clone(), vec![v.clone(), Value::Number(i as f64), receiver(arr)])?.is_truthy() {
            return Ok(v);
        }
    }
    Ok(Value::Undefined)
}

fn find_last_index(it: &mut dyn crate::runtime::native::NativeHost, arr: &Rc<RefCell<Object>>, args: &[Value]) -> Result<Value> {
    let cb = callback(args);
    for (i, v) in elements(arr).into_iter().enumerate().rev() {
        if it.invoke(Value::Undefined, cb.clone(), vec![v, Value::Number(i as f64), receiver(arr)])?.is_truthy() {
            return Ok(Value::Number(i as f64));
        }
    }
    Ok(Value::Number(-1.0))
}

fn at(arr: &Rc<RefCell<Object>>, args: &[Value]) -> Result<Value> {
    let idx = args.first().map(|v| v.to_number() as i64).unwrap_or(0);
    let items = elements(arr);
    let len = items.len() as i64;
    let i = if idx < 0 { len + idx } else { idx };
    if i < 0 || i >= len {
        return Ok(Value::Undefined);
    }
    Ok(items[i as usize].clone())
}

fn some(it: &mut dyn crate::runtime::native::NativeHost, arr: &Rc<RefCell<Object>>, args: &[Value]) -> Result<Value> {
    let cb = callback(args);
    for (i, v) in elements(arr).into_iter().enumerate() {
        if it.invoke(Value::Undefined, cb.clone(), vec![v, Value::Number(i as f64), receiver(arr)])?.is_truthy() {
            return Ok(Value::Bool(true));
        }
    }
    Ok(Value::Bool(false))
}

fn every(it: &mut dyn crate::runtime::native::NativeHost, arr: &Rc<RefCell<Object>>, args: &[Value]) -> Result<Value> {
    let cb = callback(args);
    for (i, v) in elements(arr).into_iter().enumerate() {
        if !it.invoke(Value::Undefined, cb.clone(), vec![v, Value::Number(i as f64), receiver(arr)])?.is_truthy() {
            return Ok(Value::Bool(false));
        }
    }
    Ok(Value::Bool(true))
}

fn reduce(it: &mut dyn crate::runtime::native::NativeHost, arr: &Rc<RefCell<Object>>, args: &[Value]) -> Result<Value> {
    let cb = callback(args);
    let items = elements(arr);
    let mut acc = args.get(1).cloned().unwrap_or(Value::Undefined);
    let mut start = 0;
    if args.get(1).is_none() && !items.is_empty() {
        acc = items[0].clone();
        start = 1;
    }
    for (i, v) in items.into_iter().enumerate().skip(start) {
        acc = it.invoke(Value::Undefined, cb.clone(), vec![acc, v, Value::Number(i as f64), receiver(arr)])?;
    }
    Ok(acc)
}

fn reduce_right(it: &mut dyn crate::runtime::native::NativeHost, arr: &Rc<RefCell<Object>>, args: &[Value]) -> Result<Value> {
    let cb = callback(args);
    let items = elements(arr);
    let mut acc;
    let mut end;
    if args.get(1).is_some() {
        acc = args[1].clone();
        end = items.len();
    } else {
        if items.is_empty() {
            return Err(Error::new("TypeError: Reduce of empty array with no initial value"));
        }
        acc = items[items.len() - 1].clone();
        end = items.len() - 1;
    }
    while end > 0 {
        end -= 1;
        acc = it.invoke(Value::Undefined, cb.clone(), vec![acc, items[end].clone(), Value::Number(end as f64), receiver(arr)])?;
    }
    Ok(acc)
}

fn concat(arr: &Rc<RefCell<Object>>, args: &[Value]) -> Result<Value> {
    let mut out = elements(arr);
    for a in args {
        if let Value::Object(o) = a {
            if o.borrow().is_array {
                out.extend(o.borrow().elements.clone());
                continue;
            }
        }
        out.push(a.clone());
    }
    Ok(Value::array(out))
}

fn includes(arr: &Rc<RefCell<Object>>, args: &[Value]) -> Result<Value> {
    // `includes(needle, fromIndex)` starts at `fromIndex` (negative counts from
    // the end) and compares with SameValueZero, so `[NaN].includes(NaN)` is
    // true. Vue's job queue asks `queue.includes(job, flushIndex + 1)`.
    let needle = args.first().cloned().unwrap_or(Value::Undefined);
    let a = arr.borrow();
    let len = a.elements.len() as i64;
    let from = args.get(1).map(|v| v.to_number() as i64).unwrap_or(0);
    let start = if from < 0 {
        (len + from).max(0)
    } else {
        from.min(len)
    } as usize;
    let same = |v: &Value| -> bool {
        if let (Value::Number(x), Value::Number(y)) = (v, &needle) {
            if x.is_nan() && y.is_nan() {
                return true;
            }
        }
        v.strict_eq(&needle)
    };
    Ok(Value::Bool(
        a.elements[start.min(a.elements.len())..].iter().any(same),
    ))
}
