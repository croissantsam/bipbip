//! Unary operators.
//!
//! `Interpreter` method split out of `runtime/eval.rs` for size (see
//! `docs/engineering/rust-guidelines.md`). The dispatch arm in `eval` calls
//! it; the body is unchanged.

use crate::ast::*;
use crate::error::*;
use crate::value::*;
use crate::runtime::*;
use crate::runtime::objects::unboxed;

impl<'a> Interpreter<'a> {

    /// `!`, `-`, `+`, `~`, `typeof`, `void` and `delete`.
    pub(crate) fn eval_unary(&mut self, op: UnaryOp, expr: &Expr, env: &Env) -> Result<Value> {
        // typeof must not throw on undefined identifiers.
        if op == UnaryOp::Typeof {
            let v = match expr {
                Expr::Ident(name) | Expr::IdentAt(name, _) => env
                    .borrow()
                    .get(name)
                    .or_else(|| self.ctx.get_global(name))
                    .unwrap_or(Value::Undefined),
                other => self.eval(other, env)?,
            };
            return Ok(Value::string(v.type_of()));
        }
        // `delete obj.prop` / `delete obj[key]` must actually remove
        // the property; deleting anything else is a no-op returning true.
        if op == UnaryOp::Delete {
            if let Expr::Member { object, property, computed } = expr {
                let o = self.eval(object, env)?;
                let key = self.member_key(property, *computed, env)?;
                self.delete_property(&o, &key)?;
                return Ok(Value::Bool(true));
            }
            return Ok(Value::Bool(true));
        }
        let v = self.eval(expr, env)?;
        // `-new Number(2)` is `-2`: numeric unary operators unbox a
        // wrapper, while `!`/`typeof` must still see the object.
        if matches!(op, UnaryOp::Neg | UnaryOp::Plus | UnaryOp::BitNot) {
            let v = unboxed(&v);
            // Numeric unary operators run ToPrimitive with the number
            // hint first: `+new Date(...)` is its time value, not NaN.
            let v = match &v {
                Value::Object(_) | Value::Function(_) | Value::Promise(_) => {
                    self.to_number_primitive(&v)?
                }
                _ => v,
            };
            apply_unary(op, &v)
        } else {
            apply_unary(op, &v)
        }
    }
}
