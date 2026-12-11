//! The module-level declarations the subset reads: the bindings, and the one
//! struct a varying travels in. They are read before the entry points and
//! dropped from the source, so the entry parser sees entry points only.

use super::{balanced, first_words, tight, Decls};

/// Read the module-level declarations and drop them from the source, which
/// leaves the entry points.
pub(super) fn take_decls(src: &str) -> Result<(Decls, String), String> {
    let mut decls = Decls::default();
    let mut out = String::new();
    let mut rest = src;
    loop {
        let next = [rest.find("@group("), rest.find("struct ")]
            .into_iter()
            .flatten()
            .min();
        let Some(at) = next else { break };
        let before = &rest[..at];
        if !before.trim().is_empty() {
            // Source this subset does not read: the entry parser refuses it and
            // names it, which is better than a silent skip.
            break;
        }
        let decl = &rest[at..];
        if decl.starts_with("@group(") {
            let end = decl
                .find(';')
                .ok_or_else(|| "a `@group` binding ends with `;`".to_string())?;
            bind(&decl[..end], &mut decls)?;
            rest = &decl[end + 1..];
        } else {
            let (inner, end) = balanced(decl, '{', '}')
                .ok_or_else(|| "a `struct` declaration is never closed".to_string())?;
            let name = decl["struct ".len()..]
                .split_whitespace()
                .next()
                .unwrap_or("")
                .to_string();
            varyings(&name, &inner, &mut decls)?;
            rest = &decl[end..];
        }
    }
    out.push_str(rest);
    Ok((decls, out))
}

/// `@group(0) @binding(0) var t: texture_2d<f32>`: binding 0 is the texture,
/// binding 1 the sampler.
fn bind(text: &str, decls: &mut Decls) -> Result<(), String> {
    let binding: u32 = text
        .split("@binding(")
        .nth(1)
        .and_then(|rest| rest.split(')').next())
        .and_then(|number| number.trim().parse().ok())
        .ok_or_else(|| format!("`{}` has no `@binding(n)`", first_words(text)))?;
    // `var name: type` or `var<storage, read_write> name: type`: the access
    // mode sits between `var` and the name.
    let after = text
        .split("var")
        .nth(1)
        .ok_or_else(|| format!("`{}` declares no variable", first_words(text)))?;
    let after = after.trim_start();
    let after = match after.strip_prefix('<') {
        Some(rest) => match rest.split_once('>') {
            Some((_, tail)) => tail.trim_start(),
            None => return Err("the access mode of a `var` is never closed".to_string()),
        },
        None => after,
    };
    let (name, kind) = after
        .split_once(':')
        .ok_or_else(|| format!("the binding `{name}` has no type", name = after.trim()))?;
    let name = name.trim().to_string();
    let kind = tight(kind);
    match kind.as_str() {
        "texture_2d<f32>" => {
            if binding != 0 {
                return Err(format!(
                    "this subset binds the texture at `@binding(0)`; `{name}` is at `@binding({binding})`"
                ));
            }
            decls.textures.push(name);
        }
        // `var<storage, read_write> data: array<f32>`: the buffer a compute
        // body writes and a render pass can read.
        "array<f32>" => {
            if binding != 0 {
                return Err(format!(
                    "this subset binds the storage buffer at `@binding(0)`; `{name}` is at `@binding({binding})`"
                ));
            }
            decls.storage = Some(name);
        }
        "sampler" => {
            if binding != 1 {
                return Err(format!(
                    "this subset binds the sampler at `@binding(1)`; `{name}` is at `@binding({binding})`"
                ));
            }
            decls.samplers.push(name);
        }
        other => {
            return Err(format!(
                "this subset binds `texture_2d<f32>`, `sampler` and `array<f32>`; `{other}` is refused"
            ))
        }
    }
    Ok(())
}

/// The struct a varying travels in: one `@builtin(position) vec4f` and one
/// `@location(n) vec2f`.
fn varyings(name: &str, inner: &str, decls: &mut Decls) -> Result<(), String> {
    let mut uv = None;
    for member in inner.split(',') {
        let member = member.trim();
        if member.is_empty() || member.starts_with("}") || member == ")" {
            continue;
        }
        let Some((head, kind)) = member.split_once(':') else {
            return Err(format!("the member `{member}` has no type"));
        };
        let kind = tight(kind);
        if head.contains("@builtin(position)") {
            if kind != "vec4f" {
                return Err(format!(
                    "`@builtin(position)` is a `vec4f`; this struct makes it a `{kind}`"
                ));
            }
            continue;
        }
        let Some(location) = head
            .split("@location(")
            .nth(1)
            .and_then(|rest| rest.split(')').next())
            .and_then(|number| number.trim().parse::<u32>().ok())
        else {
            return Err(format!(
                "this subset carries one `@location(n) vec2f` in a varying struct; `{member}` is refused"
            ));
        };
        if kind != "vec2f" {
            return Err(format!(
                "this subset carries a `vec2f` varying; `{kind}` is refused"
            ));
        }
        // `@location(0) uv`: the name follows the closing parenthesis.
        let field = head
            .split(')')
            .nth(1)
            .unwrap_or("")
            .trim()
            .to_string();
        uv = Some((location, field));
    }
    let Some((location, field)) = uv else {
        return Err(format!(
            "the struct `{name}` carries no `@location(n) vec2f`, so nothing travels between the stages"
        ));
    };
    if decls.varying.is_some() {
        return Err("this subset carries one varying struct".to_string());
    }
    decls.varying = Some(name.to_string());
    decls.varying_uv = location;
    decls.varying_uv_name = field;
    Ok(())
}

