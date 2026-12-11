//! The GLSL ES subset a page's shader must fit in: declarations, `void main()`,
//! assignments to `gl_Position`, `gl_FragColor` and the varyings, and
//! expressions with numbers, declared names, `vec2`/`vec3`/`vec4` swizzles,
//! `texture2D`, a few built-ins and `+ - * /`.
//!
//! Both spellings of the language are accepted: GLSL ES 1.00, which WebGL 1
//! pages write (`attribute`, `varying`, `texture2D`, `gl_FragColor`), and GLSL
//! ES 3.00, which WebGL 2 pages write (`#version 300 es`, `in`, `out`,
//! `texture()`, and a fragment output the shader declares itself). The two
//! parse to the same shape: a vertex shader's `in` is an attribute and its
//! `out` a varying, and a fragment shader's single `out` becomes the colour
//! `gl_FragColor` names in 1.00, so the rasterizer stays one path.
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
    Swizzle(Box<Expr>, String),
    Call(String, Vec<Expr>),
    Bin(char, Box<Expr>, Box<Expr>),
    Neg(Box<Expr>),
}

/// A shader that parsed: the names it declares and the assignments it makes.
#[derive(Clone, Debug)]
pub(crate) struct Parsed {
    pub stage: Stage,
    pub uniforms: Vec<String>,
    /// The uniforms declared `sampler2D`, which `texture2D` reads.
    pub samplers: Vec<String>,
    pub attributes: Vec<String>,
    /// The varyings the shader declares, in source order. The vertex stage
    /// writes them; the fragment stage reads them.
    pub varyings: Vec<String>,
    /// The fragment shader's own colour output, from GLSL ES 3.00's `out`. A
    /// 1.00 shader has none and writes `gl_FragColor` instead.
    pub output: Option<String>,
    /// The `uniform Name { … }` blocks this shader declares.
    pub blocks: Vec<Block>,
    /// `(destination, expression)`, in source order. The destination is
    /// `gl_Position`, `gl_FragColor` or a varying; a 3.00 out variable is
    /// stored under `gl_FragColor`, which is what every later stage reads.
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

/// What an expression can read: `lookup` answers a declared name (a uniform, or
/// the varying values a pixel carries), and `sample` reads a sampler uniform's
/// texture. An unbound sampler answers the black a GPU supplies for an
/// incomplete texture.
pub(crate) type Lookup<'a> = &'a dyn Fn(&str) -> Option<Vec<f32>>;
pub(crate) type Sample<'a> = &'a dyn Fn(&str, f32, f32) -> [f32; 4];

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

/// One `uniform Name { … } [instance];` block. This subset carries blocks
/// whose members are all `vec4`: std140 gives each member a 16-byte slot, so a
/// buffer's floats line up with the members and nothing has to guess an offset.
/// A block member is flattened to a plain uniform of the member's own name, and
/// `instance.member` reads that name.
#[derive(Clone, Debug)]
pub(crate) struct Block {
    pub name: String,
    pub members: Vec<String>,
}

/// Take every `uniform Name { … } [instance];` out of `src`, and return the
/// source with each member declared as a plain uniform in place of its block.
fn extract_blocks(src: &str) -> Result<(String, Vec<Block>), String> {
    const WORD: &str = "uniform";
    let mut out = String::with_capacity(src.len());
    let mut blocks: Vec<Block> = Vec::new();
    let mut rest = src;
    while let Some(at) = rest.find(WORD) {
        let before = &rest[..at];
        let after = &rest[at + WORD.len()..];
        let starts_word = !before.ends_with(|c: char| c.is_alphanumeric() || c == '_');
        let open = after.find('{');
        let (Some(open), true) = (open, starts_word) else {
            out.push_str(&rest[..at + WORD.len()]);
            rest = after;
            continue;
        };
        let head = after[..open].trim().to_string();
        if head.is_empty() || head.contains(';') || head.contains('=') || head.contains('(') {
            out.push_str(&rest[..at + WORD.len()]);
            rest = after;
            continue;
        }
        let Some(close) = after[open..].find('}') else {
            return Err(format!("the `uniform {head}` block is never closed"));
        };
        let close = open + close;
        let Some(end) = after[close..].find(';') else {
            return Err(format!("the `uniform {head}` block has no `;`"));
        };
        let end = close + end;
        let body = &after[open + 1..close];
        let mut members: Vec<String> = Vec::new();
        for decl in body.split(';') {
            let decl = decl.trim();
            if decl.is_empty() {
                continue;
            }
            let words: Vec<&str> = decl.split_whitespace().collect();
            if words.len() != 2 || words[0] != "vec4" {
                return Err(format!(
                    "this subset carries uniform blocks of `vec4` members only; `{decl}` is refused"
                ));
            }
            out.push_str(&format!("uniform vec4 {};", words[1]));
            members.push(words[1].to_string());
        }
        if members.is_empty() {
            return Err(format!("the `uniform {head}` block has no member"));
        }
        blocks.push(Block {
            name: head,
            members,
        });
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    Ok((out, blocks))
}

/// What a shader declares outside `main`.
#[derive(Default)]
struct Declarations {
    uniforms: Vec<String>,
    samplers: Vec<String>,
    attributes: Vec<String>,
    varyings: Vec<String>,
    /// The fragment stage's own colour output, from GLSL ES 3.00's `out`.
    output: Option<String>,
}

/// Drop the preprocessor lines, `#version` included: the dialect is decided by
/// the source, and this subset has no macros.
fn strip_directives(src: &str) -> String {
    src.lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Drop a leading `layout(...)` qualifier: `location` only numbers a name, and
/// this subset reads attributes by declaration order.
fn strip_layout(line: &str) -> &str {
    let trimmed = line.trim();
    if !trimmed.starts_with("layout") {
        return trimmed;
    }
    match trimmed.find(')') {
        Some(end) => trimmed[end + 1..].trim(),
        None => trimmed,
    }
}

/// Parse a shader source. The error is the info log a page reads back.
pub(crate) fn parse(source: &str, stage: Stage) -> Result<Parsed, String> {
    let src = strip_directives(&strip_comments(source));
    let (src, blocks) = extract_blocks(&src)?;
    let declared = declarations(&src, stage)?;
    let body = main_body(&src)?;
    let statements = main_statements(&body, stage, &declared.varyings, declared.output.as_deref())?;
    Ok(Parsed {
        stage,
        uniforms: declared.uniforms,
        samplers: declared.samplers,
        attributes: declared.attributes,
        varyings: declared.varyings,
        output: declared.output,
        blocks,
        statements,
    })
}

/// The `uniform`, `attribute`, `in`, `out` and `varying` names a shader
/// declares outside `main`, in source order, after the checks this subset makes
/// on them.
fn declarations(src: &str, stage: Stage) -> Result<Declarations, String> {
    let mut d = Declarations::default();

    // Declarations live outside `main`. `precision` and `const` carry nothing
    // this subset needs, so they are read and dropped.
    for line in src.split(';') {
        let line = strip_layout(line);
        let words: Vec<&str> = line.split_whitespace().collect();
        if words.len() < 3 {
            continue;
        }
        let name = words[words.len() - 1].trim();
        let name = name.split('[').next().unwrap_or(name);
        match words[0] {
            "uniform" => {
                d.uniforms.push(name.to_string());
                if words[1] == "sampler2D" {
                    d.samplers.push(name.to_string());
                }
            }
            "attribute" => d.attributes.push(name.to_string()),
            "varying" => {
                if !d.varyings.iter().any(|n| n == name) {
                    d.varyings.push(name.to_string());
                }
            }
            // GLSL ES 3.00's spelling: a vertex shader reads attributes with
            // `in` and writes varyings with `out`; a fragment shader reads
            // varyings with `in` and writes its colour with `out`.
            "in" => match stage {
                Stage::Vertex => d.attributes.push(name.to_string()),
                Stage::Fragment => {
                    if !d.varyings.iter().any(|n| n == name) {
                        d.varyings.push(name.to_string());
                    }
                }
            },
            "out" => match stage {
                Stage::Vertex => {
                    if !d.varyings.iter().any(|n| n == name) {
                        d.varyings.push(name.to_string());
                    }
                }
                Stage::Fragment => {
                    if d.output.is_some() {
                        return Err(
                            "this subset carries one fragment output; a second `out` is refused"
                                .to_string(),
                        );
                    }
                    d.output = Some(name.to_string());
                }
            },
            "precision" | "const" => {}
            _ => {}
        }
    }
    if stage == Stage::Fragment && !d.attributes.is_empty() {
        return Err("a fragment shader cannot declare an attribute".to_string());
    }
    Ok(d)
}

/// The assignments `body` makes, in source order, each checked against the
/// stage it runs in.
fn main_statements(
    body: &str,
    stage: Stage,
    varyings: &[String],
    output: Option<&str>,
) -> Result<Vec<(String, Expr)>, String> {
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
        // A GLSL ES 3.00 fragment shader writes the variable it declared as
        // `out`; it is stored under `gl_FragColor`, the name every later stage
        // and the rasterizer already read.
        let is_output = stage == Stage::Fragment && output == Some(dest.as_str());
        let dest = if is_output {
            "gl_FragColor".to_string()
        } else {
            dest
        };
        let writes_varying = varyings.iter().any(|name| *name == dest);
        match dest.as_str() {
            "gl_Position" if stage == Stage::Vertex => {}
            "gl_FragColor" if stage == Stage::Fragment => {
                if output.is_some() && !is_output {
                    return Err(
                        "a GLSL ES 3.00 fragment shader writes its `out` variable, not gl_FragColor"
                            .to_string(),
                    );
                }
            }
            _ if writes_varying && stage == Stage::Vertex => {}
            _ if writes_varying => {
                return Err(format!(
                    "`{dest}` is a varying, and a fragment shader reads a varying but cannot write it"
                ))
            }
            other => {
                return Err(format!(
                    "unsupported assignment target `{other}`: this subset writes gl_Position and the varyings in the vertex stage, and gl_FragColor in the fragment stage"
                ))
            }
        }
        let expr = Parser::new(&stmt[eq + 1..]).parse_all()?;
        statements.push((dest, expr));
    }

    if stage == Stage::Vertex && !statements.iter().any(|(d, _)| d == "gl_Position") {
        return Err("the vertex shader never assigns gl_Position".to_string());
    }
    if stage == Stage::Vertex {
        for name in varyings {
            if !statements.iter().any(|(d, _)| d == name) {
                return Err(format!(
                    "the vertex shader declares `varying {name}` and never writes it"
                ));
            }
        }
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

/// The component index of one swizzle letter.
fn component(letter: char) -> Option<usize> {
    match letter {
        'x' | 'r' | 's' => Some(0),
        'y' | 'g' | 't' => Some(1),
        'z' | 'b' | 'p' => Some(2),
        'w' | 'a' | 'q' => Some(3),
        _ => None,
    }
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
        self.parse_postfix()
    }

    /// A primary expression, then any `.xyzw` swizzle applied to it.
    fn parse_postfix(&mut self) -> Result<Expr, String> {
        let mut expr = self.parse_primary()?;
        while self.peek() == Some(b'.') {
            self.pos += 1;
            let start = self.pos;
            while let Some(d) = self.src.get(self.pos).copied() {
                if d.is_ascii_alphanumeric() {
                    self.pos += 1;
                } else {
                    break;
                }
            }
            let letters = String::from_utf8_lossy(&self.src[start..self.pos]).to_string();
            if letters.is_empty() {
                return Err("a `.` names nothing".to_string());
            }
            if letters.chars().all(|c| component(c).is_some()) {
                expr = Expr::Swizzle(Box::new(expr), letters);
            } else {
                // A name that is not a swizzle is a member of a uniform block.
                // The block's members are flattened to plain uniforms, so the
                // member's own name is the key its value lives under.
                expr = Expr::Var(letters);
            }
        }
        Ok(expr)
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
pub(crate) fn eval(
    expr: &Expr,
    lookup: Lookup,
    sample: Sample,
) -> Result<Vec<f32>, String> {
    match expr {
        Expr::Num(n) => Ok(vec![*n]),
        Expr::Var(name) => {
            lookup(name).ok_or_else(|| format!("`{name}` is not declared"))
        }
        Expr::Neg(inner) => Ok(eval(inner, lookup, sample)?.iter().map(|v| -v).collect()),
        Expr::Swizzle(inner, letters) => {
            let value = eval(inner, lookup, sample)?;
            let mut out = Vec::with_capacity(letters.len());
            for c in letters.chars() {
                let index = component(c).ok_or_else(|| format!("`{c}` is not a swizzle"))?;
                let v = value
                    .get(index)
                    .ok_or_else(|| format!("`{c}` reads a component the value does not have"))?;
                out.push(*v);
            }
            Ok(out)
        }
        Expr::Bin(op, l, r) => {
            let a = eval(l, lookup, sample)?;
            let b = eval(r, lookup, sample)?;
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
        Expr::Call(name, args) => call(name, args, lookup, sample),
    }
}

/// A built-in call: the constructors, `texture2D`, and the functions a page's
/// shader uses most. An unknown name is reported, not ignored.
fn call(name: &str, args: &[Expr], lookup: Lookup, sample: Sample) -> Result<Vec<f32>, String> {
    if name == "texture2D" || name == "texture" {
        let [sampler, uv] = args else {
            return Err(format!("`{name}` takes a sampler and a coordinate"));
        };
        let Expr::Var(sampler) = sampler else {
            return Err("`texture2D` needs a sampler uniform as its first argument".to_string());
        };
        let uv = eval(uv, lookup, sample)?;
        let u = uv.first().copied().unwrap_or(0.0);
        let v = uv.get(1).copied().unwrap_or(0.0);
        return Ok(sample(sampler, u, v).to_vec());
    }

    let mut flat = Vec::new();
    for a in args {
        flat.extend(eval(a, lookup, sample)?);
    }
    let arity = |n: usize| -> Result<(), String> {
        if flat.len() < n {
            Err(format!("`{name}` needs {n} components, got {}", flat.len()))
        } else {
            Ok(())
        }
    };
    match name {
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
        "mix" => {
            arity(3)?;
            let (a, b, t) = (flat[0], flat[1], flat[2]);
            Ok(vec![a * (1.0 - t) + b * t])
        }
        "clamp" => {
            arity(3)?;
            let (x, lo, hi) = (flat[0], flat[1], flat[2]);
            Ok(vec![x.max(lo).min(hi)])
        }
        "min" => {
            arity(2)?;
            Ok(vec![flat[0].min(flat[1])])
        }
        "max" => {
            arity(2)?;
            Ok(vec![flat[0].max(flat[1])])
        }
        "step" => {
            arity(2)?;
            Ok(vec![if flat[1] < flat[0] { 0.0 } else { 1.0 }])
        }
        "pow" => {
            arity(2)?;
            Ok(vec![flat[0].powf(flat[1])])
        }
        "abs" => Ok(flat.iter().map(|v| v.abs()).collect()),
        "floor" => Ok(flat.iter().map(|v| v.floor()).collect()),
        "fract" => Ok(flat.iter().map(|v| v - v.floor()).collect()),
        "sin" => Ok(flat.iter().map(|v| v.sin()).collect()),
        "cos" => Ok(flat.iter().map(|v| v.cos()).collect()),
        "sqrt" => Ok(flat.iter().map(|v| v.max(0.0).sqrt()).collect()),
        "length" => Ok(vec![flat.iter().map(|v| v * v).sum::<f32>().sqrt()]),
        "dot" => {
            // `dot` needs two vectors of the same length; the flat list is the
            // two of them back to back.
            if flat.len() % 2 != 0 {
                return Err("`dot` needs two vectors of the same length".to_string());
            }
            let half = flat.len() / 2;
            let sum: f32 = (0..half).map(|i| flat[i] * flat[i + half]).sum();
            Ok(vec![sum])
        }
        "normalize" => {
            let len = flat.iter().map(|v| v * v).sum::<f32>().sqrt();
            if len == 0.0 {
                Ok(vec![0.0; flat.len()])
            } else {
                Ok(flat.iter().map(|v| v / len).collect())
            }
        }
        other => Err(format!("`{other}()` is not part of this subset")),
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
uniform vec2 uShift;
varying vec2 vUv;
void main() {
  vUv = aPos + uShift;
  gl_Position = vec4(aPos, 0.0, 1.0);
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
    fn a_varying_is_interpolated_from_the_vertex_stage() {
        let parsed = parse(VERTEX, Stage::Vertex).expect("the varying parses");
        assert_eq!(parsed.varyings, vec!["vUv".to_string()]);
        assert!(parsed.assignment("vUv").is_some());
    }

    #[test]
    fn a_fragment_shader_cannot_write_a_varying() {
        let err = parse(
            "varying vec2 vUv; void main() { vUv = vec2(1.0); gl_FragColor = vec4(1.0); }",
            Stage::Fragment,
        )
        .expect_err("a varying is read-only in the fragment stage");
        assert!(err.contains("reads a varying"), "{err}");
    }

    #[test]
    fn a_swizzle_reads_the_components_it_names() {
        let Parsed { statements, .. } = parse(VERTEX, Stage::Vertex).expect("parses");
        let mut map = HashMap::new();
        map.insert("aPos".to_string(), vec![0.25, 0.5]);
        map.insert("uShift".to_string(), vec![0.0, 0.0]);
        let (_, expr) = statements
            .iter()
            .find(|(d, _)| d == "vUv")
            .expect("the varying is assigned");
        let lookup = |name: &str| map.get(name).cloned();
        let sample = |_: &str, _: f32, _: f32| [0.0, 0.0, 0.0, 1.0];
        let value = eval(
            &Expr::Swizzle(Box::new(expr.clone()), "xy".to_string()),
            &lookup,
            &sample,
        )
        .expect("evaluates");
        assert_eq!(value, vec![0.25, 0.5]);
    }

    #[test]
    fn a_texture_sample_reads_through_the_sampler() {
        let sample = |_name: &str, u: f32, v: f32| [u, v, 0.0, 1.0];
        let lookup = |_name: &str| None;
        let expr = Parser::new("texture2D(uTex, vec2(0.5, 0.25))")
            .parse_all()
            .expect("parses");
        let value = eval(&expr, &lookup, &sample).expect("evaluates");
        assert_eq!(value, vec![0.5, 0.25, 0.0, 1.0]);
    }
}
