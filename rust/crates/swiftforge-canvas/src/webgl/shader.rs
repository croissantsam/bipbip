//! The GLSL ES subset a page's shader must fit in: declarations, `void main()`,
//! assignments to `gl_Position` and `gl_FragColor`, and expressions with
//! numbers, declared names, `vec2`/`vec3`/`vec4` and `+ - * /`.
//!
//! A shader outside the subset is a compile error with an info log that names
//! the construct it did not understand — never a silently empty program. That
//! is the honest choice: a page learns at once that its shader cannot run,
//! instead of painting nothing and hiding the failure.

use std::collections::HashMap;

/// Which stage a shader runs in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Stage {
    Vertex,
    Fragment,
}

/// One expression of the subset.
#[derive(Clone, Debug)]
pub(crate) enum Expr {
    Num(f32),
    Var(String),
    Call(String, Vec<Expr>),
    Bin(char, Box<Expr>, Box<Expr>),
    Neg(Box<Expr>),
}

/// A shader that parsed: the names it declares and the assignments it makes.
#[derive(Clone, Debug)]
pub(crate) struct Parsed {
    pub stage: Stage,
    pub uniforms: Vec<String>,
    pub attributes: Vec<String>,
    /// `(destination, expression)`, in source order. The destination is
    /// `gl_Position` or `gl_FragColor`.
    pub statements: Vec<(String, Expr)>,
}

impl Parsed {
    /// The assignment to `name`, if the shader makes one.
    pub(crate) fn assignment<'a>(&'a self, name: &str) -> Option<&'a Expr> {
        self.statements
            .iter()
            .rev()
            .find(|(dest, _)| dest == name)
            .map(|(_, e)| e)
    }
}

/// Remove `//` and `/* */` comments. A shader comment never carries meaning.
fn strip_comments(src: &str) -> String {
    let bytes: Vec<char> = src.chars().collect();
    let mut out = String::with_capacity(src.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == '/' && i + 1 < bytes.len() && bytes[i + 1] == '/' {
            while i < bytes.len() && bytes[i] != '\n' {
                i += 1;
            }
        } else if bytes[i] == '/' && i + 1 < bytes.len() && bytes[i + 1] == '*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == '*' && bytes[i + 1] == '/') {
                i += 1;
            }
            i += 2;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    out
}

/// Parse a shader source. The error is the info log a page reads back.
pub(crate) fn parse(source: &str, stage: Stage) -> Result<Parsed, String> {
    let src = strip_comments(source);
    let (uniforms, attributes) = declarations(&src, stage)?;
    let body = main_body(&src)?;
    let statements = main_statements(&body, stage)?;
    Ok(Parsed {
        stage,
        uniforms,
        attributes,
        statements,
    })
}

/// The `uniform` and `attribute` names a shader declares outside `main`, in
/// source order, after the checks this subset makes on them.
fn declarations(src: &str, stage: Stage) -> Result<(Vec<String>, Vec<String>), String> {
    let mut uniforms = Vec::new();
    let mut attributes = Vec::new();

    // Declarations live outside `main`. `precision` and `const` carry nothing
    // this subset needs, so they are read and dropped.
    for line in src.split(';') {
        let words: Vec<&str> = line.split_whitespace().collect();
        if words.len() < 3 {
            continue;
        }
        let name = words[words.len() - 1].trim();
        let name = name.split('[').next().unwrap_or(name);
        match words[0] {
            "uniform" => uniforms.push(name.to_string()),
            "attribute" => attributes.push(name.to_string()),
            // A varying carries a value the rasterizer interpolates between the
            // vertices. This subset has none, so it refuses the declaration by
            // name rather than painting one vertex's value flat.
            "varying" => {
                return Err(format!(
                    "`varying {name}` is not part of this subset: a fragment colour comes from a uniform"
                ))
            }
            "precision" | "const" => {}
            _ => {}
        }
    }
    if stage == Stage::Fragment && !attributes.is_empty() {
        return Err("a fragment shader cannot declare an attribute".to_string());
    }
    Ok((uniforms, attributes))
}

/// The assignments `body` makes, in source order, each checked against the
/// stage it runs in.
fn main_statements(body: &str, stage: Stage) -> Result<Vec<(String, Expr)>, String> {
    let mut statements = Vec::new();
    for raw in split_statements(body) {
        let stmt = raw.trim();
        if stmt.is_empty() {
            continue;
        }
        let Some(eq) = assignment_at(stmt) else {
            return Err(format!("unsupported statement: {stmt}"));
        };
        let dest = stmt[..eq].trim().to_string();
        // `for (int i = 0; …)` carries an `=` whose left side is not a name.
        // Report the whole statement, not that fragment as a target.
        if !is_assignable_target(&dest) {
            return Err(format!("unsupported statement: {stmt}"));
        }
        let dest = dest
            .strip_prefix("gl_FragData[0]")
            .map(|_| "gl_FragColor")
            .unwrap_or(&dest)
            .to_string();
        match dest.as_str() {
            "gl_Position" if stage == Stage::Vertex => {}
            "gl_FragColor" if stage == Stage::Fragment => {}
            other => {
                return Err(format!(
                    "unsupported assignment target `{other}`: this subset writes only gl_Position and gl_FragColor"
                ))
            }
        }
        let expr = Parser::new(&stmt[eq + 1..]).parse_all()?;
        statements.push((dest, expr));
    }

    if stage == Stage::Vertex && !statements.iter().any(|(d, _)| d == "gl_Position") {
        return Err("the vertex shader never assigns gl_Position".to_string());
    }
    Ok(statements)
}

/// The text between `void main` and its closing brace.
fn main_body(src: &str) -> Result<String, String> {
    let start = src
        .find("void main")
        .ok_or_else(|| "the shader has no `void main()`".to_string())?;
    let open = src[start..]
        .find('{')
        .map(|i| start + i)
        .ok_or_else(|| "`void main` has no body".to_string())?;
    let mut depth = 0usize;
    for (i, c) in src[open..].char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Ok(src[open + 1..open + i].to_string());
                }
            }
            _ => {}
        }
    }
    Err("`void main` is not closed".to_string())
}

/// Split a body on the `;` at brace and paren depth zero.
fn split_statements(body: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut current = String::new();
    for c in body.chars() {
        match c {
            '{' | '(' => {
                depth += 1;
                current.push(c);
            }
            '}' | ')' => {
                depth -= 1;
                current.push(c);
            }
            ';' if depth == 0 => {
                out.push(std::mem::take(&mut current));
            }
            _ => current.push(c),
        }
    }
    if !current.trim().is_empty() {
        out.push(current);
    }
    out
}

/// The byte offset of the single `=` that assigns, skipping `==`, `<=`, `>=`,
/// `!=` and `+=`-style operators (which this subset does not accept).
fn assignment_at(stmt: &str) -> Option<usize> {
    let b = stmt.as_bytes();
    for i in 0..b.len() {
        if b[i] != b'=' {
            continue;
        }
        let prev = i.checked_sub(1).map(|p| b[p]);
        let next = b.get(i + 1).copied();
        if next == Some(b'=') || matches!(prev, Some(b'<' | b'>' | b'!' | b'=')) {
            continue;
        }
        return Some(i);
    }
    None
}

/// Whether the text before an `=` is one writable name: an identifier, with
/// `.` members and `[` indexes. `for (int i` is not, and neither is `a + b`.
fn is_assignable_target(text: &str) -> bool {
    !text.is_empty()
        && !text.contains(['(', ')', ' ', '\t', '+', '-', '*', '/', '='])
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '[' | ']'))
}

struct Parser<'a> {
    src: &'a [u8],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn new(src: &'a str) -> Parser<'a> {
        Parser {
            src: src.as_bytes(),
            pos: 0,
        }
    }

    fn skip_space(&mut self) {
        while self.pos < self.src.len() && (self.src[self.pos] as char).is_whitespace() {
            self.pos += 1;
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.skip_space();
        self.src.get(self.pos).copied()
    }

    fn parse_all(&mut self) -> Result<Expr, String> {
        let expr = self.parse_sum()?;
        self.skip_space();
        if self.pos != self.src.len() {
            return Err(format!(
                "unsupported expression `{}`",
                String::from_utf8_lossy(&self.src[self.pos..])
            ));
        }
        Ok(expr)
    }

    fn parse_sum(&mut self) -> Result<Expr, String> {
        let mut left = self.parse_product()?;
        while let Some(op) = self.peek() {
            if op != b'+' && op != b'-' {
                break;
            }
            self.pos += 1;
            let right = self.parse_product()?;
            left = Expr::Bin(op as char, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn parse_product(&mut self) -> Result<Expr, String> {
        let mut left = self.parse_unary()?;
        while let Some(op) = self.peek() {
            if op != b'*' && op != b'/' {
                break;
            }
            self.pos += 1;
            let right = self.parse_unary()?;
            left = Expr::Bin(op as char, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn parse_unary(&mut self) -> Result<Expr, String> {
        if self.peek() == Some(b'-') {
            self.pos += 1;
            return Ok(Expr::Neg(Box::new(self.parse_unary()?)));
        }
        self.parse_primary()
    }

    fn parse_primary(&mut self) -> Result<Expr, String> {
        self.skip_space();
        let Some(c) = self.src.get(self.pos).copied() else {
            return Err("the expression ends early".to_string());
        };
        if c == b'(' {
            self.pos += 1;
            let inner = self.parse_sum()?;
            if self.peek() != Some(b')') {
                return Err("a `(` is not closed".to_string());
            }
            self.pos += 1;
            return Ok(inner);
        }
        if c.is_ascii_digit() || c == b'.' {
            let start = self.pos;
            while let Some(d) = self.src.get(self.pos).copied() {
                if d.is_ascii_digit() || d == b'.' || d == b'e' || d == b'E' {
                    self.pos += 1;
                } else if (d == b'+' || d == b'-')
                    && matches!(self.src.get(self.pos - 1), Some(b'e' | b'E'))
                {
                    self.pos += 1;
                } else {
                    break;
                }
            }
            let text = String::from_utf8_lossy(&self.src[start..self.pos]).to_string();
            let n = text
                .parse::<f32>()
                .map_err(|_| format!("`{text}` is not a number"))?;
            return Ok(Expr::Num(n));
        }
        if c.is_ascii_alphabetic() || c == b'_' {
            let start = self.pos;
            while let Some(d) = self.src.get(self.pos).copied() {
                if d.is_ascii_alphanumeric() || d == b'_' {
                    self.pos += 1;
                } else {
                    break;
                }
            }
            let name = String::from_utf8_lossy(&self.src[start..self.pos]).to_string();
            // `aPos.xy` selects components of a vector. This subset has no
            // swizzle, so the name is reported: reading it as the whole vector
            // would paint a value the page never asked for.
            if self.src.get(self.pos) == Some(&b'.') {
                let mut end = self.pos + 1;
                while let Some(d) = self.src.get(end).copied() {
                    if d.is_ascii_alphanumeric() || d == b'_' {
                        end += 1;
                    } else {
                        break;
                    }
                }
                let member = String::from_utf8_lossy(&self.src[self.pos + 1..end]).to_string();
                return Err(format!(
                    "`{name}.{member}` selects components, which is not part of this subset"
                ));
            }
            if self.peek() == Some(b'(') {
                let args = self.parse_args(&name)?;
                return Ok(Expr::Call(name, args));
            }
            return Ok(Expr::Var(name));
        }
        Err(format!("`{}` is not part of this subset", c as char))
    }

    /// The argument list of a `name(...)` call, past its opening `(`.
    fn parse_args(&mut self, name: &str) -> Result<Vec<Expr>, String> {
        self.pos += 1;
        let mut args = Vec::new();
        if self.peek() != Some(b')') {
            loop {
                args.push(self.parse_sum()?);
                match self.peek() {
                    Some(b',') => {
                        self.pos += 1;
                    }
                    _ => break,
                }
            }
        }
        if self.peek() != Some(b')') {
            return Err(format!("`{name}(` is not closed"));
        }
        self.pos += 1;
        Ok(args)
    }
}

/// Evaluate one expression. A vector of length 1 broadcasts against any other
/// length, which is how GLSL mixes a `float` with a `vec4`.
pub(crate) fn eval(expr: &Expr, env: &HashMap<String, Vec<f32>>) -> Result<Vec<f32>, String> {
    match expr {
        Expr::Num(n) => Ok(vec![*n]),
        Expr::Var(name) => env
            .get(name)
            .cloned()
            .ok_or_else(|| format!("`{name}` is not declared")),
        Expr::Neg(inner) => Ok(eval(inner, env)?.iter().map(|v| -v).collect()),
        Expr::Bin(op, l, r) => {
            let a = eval(l, env)?;
            let b = eval(r, env)?;
            let len = a.len().max(b.len());
            if a.len() != b.len() && a.len() != 1 && b.len() != 1 {
                return Err(format!(
                    "`{op}` mixes a {}-vector and a {}-vector",
                    a.len(),
                    b.len()
                ));
            }
            let mut out = Vec::with_capacity(len);
            for i in 0..len {
                let x = if a.len() == 1 { a[0] } else { a[i] };
                let y = if b.len() == 1 { b[0] } else { b[i] };
                out.push(match op {
                    '+' => x + y,
                    '-' => x - y,
                    '*' => x * y,
                    '/' => x / y,
                    other => return Err(format!("`{other}` is not part of this subset")),
                });
            }
            Ok(out)
        }
        Expr::Call(name, args) => {
            let mut flat = Vec::new();
            for a in args {
                flat.extend(eval(a, env)?);
            }
            match name.as_str() {
                "vec2" | "vec3" | "vec4" => {
                    // `vec4` is four components: the digit after `vec`.
                    let len = name.chars().nth(3).and_then(|c| c.to_digit(10)).unwrap_or(4) as usize;
                    if flat.len() == 1 {
                        return Ok(vec![flat[0]; len]);
                    }
                    if flat.len() < len {
                        return Err(format!("`{name}` needs {len} components, got {}", flat.len()));
                    }
                    Ok(flat[..len].to_vec())
                }
                "float" => Ok(vec![*flat.first().unwrap_or(&0.0)]),
                other => Err(format!("`{other}()` is not part of this subset")),
            }
        }
    }
}

/// The four components a shader's output is padded to: a `vec3` gets `w = 1`,
/// a lone number is broadcast.
pub(crate) fn as_vec4(v: &[f32]) -> [f32; 4] {
    match v.len() {
        0 => [0.0, 0.0, 0.0, 1.0],
        1 => [v[0], v[0], v[0], v[0]],
        2 => [v[0], v[1], 0.0, 1.0],
        3 => [v[0], v[1], v[2], 1.0],
        _ => [v[0], v[1], v[2], v[3]],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VERTEX: &str = "\
attribute vec2 aPos;
uniform vec4 uOffset;
void main() {
  gl_Position = vec4(aPos + uOffset.xy, 0.0, 1.0);
}";

    #[test]
    fn a_shader_outside_the_subset_is_an_error_that_names_it() {
        let err = parse("void main() { for (int i = 0; i < 3; i++) { } }", Stage::Vertex)
            .expect_err("a for loop is not in the subset");
        assert!(err.contains("unsupported statement"), "{err}");
    }

    #[test]
    fn a_vertex_shader_without_gl_position_does_not_compile() {
        let err = parse("uniform float t; void main() { }", Stage::Vertex)
            .expect_err("nothing writes gl_Position");
        assert!(err.contains("gl_Position"), "{err}");
    }

    #[test]
    fn a_swizzle_is_reported_rather_than_ignored() {
        let err = parse(VERTEX, Stage::Vertex).expect_err("a swizzle is not in the subset");
        assert!(err.contains("subset"), "{err}");
    }
}
