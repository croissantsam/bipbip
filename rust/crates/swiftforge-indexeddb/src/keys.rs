//! IndexedDB keys: how a JS key becomes the string the store sorts and matches.
//!
//! A record map keyed by `value.to_string()` would sort `10` before `9` and mix
//! a number with the string of the same digits, so a cursor and `getAll` would
//! walk in an order no browser uses. The encoding below is byte-order-sortable:
//! comparing two encoded keys as strings compares the JS keys the way IndexedDB
//! does — numbers first, then strings, each in its own order.
//!
//! Numbers use the IEEE-754 trick: flip the sign bit of a positive value and
//! invert every bit of a negative one. The result, read as an unsigned integer,
//! grows with the number, so `-2 < -1 < 0 < 1 < 0.5` holds as bytes.
//!
//! Limit, stated: a string is compared by its UTF-8 bytes rather than by UTF-16
//! code units, so two strings that differ only outside the Basic Multilingual
//! Plane can order differently from the spec. ASCII and Latin text — what a
//! store of application data uses — order exactly.

use swiftforge_js::Value;

/// Encode a JS key. Answers the message a page should see for a key the store
/// cannot hold.
pub fn encode(key: &Value) -> Result<String, String> {
    match key {
        Value::Number(n) => {
            if !n.is_finite() {
                return Err("DataError: a key must be a finite number".to_string());
            }
            let bits = n.to_bits();
            let sortable = if bits & (1 << 63) != 0 {
                !bits
            } else {
                bits | (1 << 63)
            };
            Ok(format!("N{sortable:016x}"))
        }
        Value::String(s) => Ok(format!("S{s}")),
        // Spec-valid but not carried here: a date, an array and a binary key.
        // Refusing is honest; storing them under a different type would make
        // two distinct keys collide.
        _ => Err("DataError: only a number or a string is a key here".to_string()),
    }
}

/// The JS key an encoded key came from.
pub fn decode(encoded: &str) -> Value {
    match encoded.split_at(1) {
        ("N", rest) => match u64::from_str_radix(rest, 16) {
            Ok(sortable) => {
                let bits = if sortable & (1 << 63) != 0 {
                    sortable & !(1 << 63)
                } else {
                    !sortable
                };
                Value::Number(f64::from_bits(bits))
            }
            Err(_) => Value::Null,
        },
        (_, rest) => Value::string(rest),
    }
}

/// The value a key path names: the value itself for `""`, else the property
/// walk `a.b.c`.
pub fn value_at_key_path(value: &Value, key_path: &str) -> Option<Value> {
    if key_path.is_empty() {
        return Some(value.clone());
    }
    let mut current = value.clone();
    for part in key_path.split('.') {
        let next = match &current {
            Value::Object(object) => object.borrow().get(part).cloned(),
            _ => None,
        };
        current = next?;
    }
    Some(current)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_sort_the_way_indexeddb_orders_them() {
        let mut numbers: Vec<String> = [-2.0, -1.0, 0.0, 0.5, 1.0, 9.0, 10.0]
            .iter()
            .map(|n| encode(&Value::Number(*n)).unwrap())
            .collect();
        numbers.sort();
        let ordered: Vec<f64> = numbers
            .iter()
            .map(|k| match decode(k) {
                Value::Number(n) => n,
                _ => f64::NAN,
            })
            .collect();
        assert_eq!(ordered, vec![-2.0, -1.0, 0.0, 0.5, 1.0, 9.0, 10.0]);
        // Every number sorts before every string.
        let nine = encode(&Value::Number(9.0)).unwrap();
        let text = encode(&Value::string("a")).unwrap();
        assert!(nine < text);
    }

    #[test]
    fn a_key_round_trips() {
        for key in [Value::Number(3.5), Value::string("notes")] {
            // `Value` has no `PartialEq`: the text form is what a page prints
            // and what the map keyed on.
            assert_eq!(decode(&encode(&key).unwrap()).to_string(), key.to_string());
        }
        assert!(encode(&Value::Bool(true)).is_err());
        assert!(encode(&Value::Undefined).is_err());
    }

    #[test]
    fn a_key_path_reads_the_named_property() {
        let object = Value::object();
        object.as_object().borrow_mut().set("id", Value::Number(7.0));
        assert_eq!(
            value_at_key_path(&object, "id").map(|v| v.to_number()),
            Some(7.0)
        );
        assert!(value_at_key_path(&object, "notes.id").is_none());
    }
}
