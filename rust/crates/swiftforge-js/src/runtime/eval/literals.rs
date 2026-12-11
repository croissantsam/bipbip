//! Array, object and template literals.
//!
//! `Interpreter` methods split out of `runtime/eval.rs` for size (see
//! `docs/engineering/rust-guidelines.md`). The dispatch arm in `eval` calls
//! them; the bodies, their order and their results are unchanged.

use crate::ast::*;
use crate::error::*;
use crate::value::*;
use crate::runtime::*;
use crate::runtime::objects::mark_regexp_literal;

impl<'a> Interpreter<'a> {

    /// `[…]`: a hole is `undefined`, and `…x` splices an iterable.
    pub(crate) fn eval_array_literal(&mut self, elems: &[Option<Expr>], env: &Env) -> Result<Value> {
        let mut out = Vec::new();
        for e in elems {
            match e {
                Some(Expr::Spread(inner)) => {
                    let v = self.eval(inner, env)?;
                    out.extend(crate::runtime::objects::spread_values(&v));
                }
                Some(e) => out.push(self.eval(e, env)?),
                None => out.push(Value::Undefined),
            }
        }
        Ok(Value::array(out))
    }

    /// `{…}`: named properties, `…spread`, computed keys, `__proto__` and the
    /// getter/setter sentinels the parser emits.
    pub(crate) fn eval_object_literal(&mut self, props: &[(String, Expr)], env: &Env) -> Result<Value> {
        let obj = Value::object();
        for (k, v) in props {
            let val = self.eval(v, env)?;
            if k == "\u{0}spread" {
                // Object spread: merge source properties.
                if let Value::Object(src) = &val {
                    let src = src.borrow();
                    let mut dst = obj.as_object().borrow_mut();
                    for (sk, sv) in src.ordered() {
                        dst.set(&sk, sv);
                    }
                    if src.is_array {
                        for (i, el) in src.elements.iter().enumerate() {
                            dst.set(&i.to_string(), el.clone());
                        }
                    }
                }
            } else if k == "\u{0}computed" {
                if let Value::Object(pair) = &val {
                    let elems = pair.borrow().elements.clone();
                    if elems.len() == 2 {
                        let key = self.property_key(&elems[0])?;
                        obj.as_object().borrow_mut().set(&key, elems[1].clone());
                    }
                }
            } else if k == "__proto__" {
                obj.as_object().borrow_mut().proto = if matches!(val, Value::Null | Value::Undefined) { None } else { Some(val) };
            } else if k == "\u{0}getter" || k == "\u{0}setter" {
                // Accessor sentinel: val is [key, fn].
                if let Value::Object(pair) = &val {
                    let elems = pair.borrow().elements.clone();
                    if elems.len() == 2 {
                        let key = self.property_key(&elems[0])?;
                        let mut o = obj.as_object().borrow_mut();
                        if k == "\u{0}getter" {
                            o.set_accessor(&key, elems[1].clone());
                        } else {
                            o.set_setter(&key, elems[1].clone());
                        }
                    }
                }
            } else {
                obj.as_object().borrow_mut().set(k, val);
            }
        }
        mark_regexp_literal(&obj);
        Ok(obj)
    }

    /// A template literal: literal text plus `ToPrimitive`-ed substitutions.
    pub(crate) fn eval_template(&mut self, parts: &[TemplatePart], env: &Env) -> Result<Value> {
        let mut s = String::new();
        for part in parts {
            match part {
                TemplatePart::Literal(t) => s.push_str(t),
                TemplatePart::Expr(e) => {
                    let v = self.eval(e, env)?;
                    s.push_str(&self.to_primitive(&v, true)?.to_string());
                }
            }
        }
        Ok(Value::string(s))
    }
}
