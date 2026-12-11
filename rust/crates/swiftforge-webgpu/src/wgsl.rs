//! The WGSL subset a WebGPU shader must fit in for slice 1, and the info log a
//! page reads back when it does not.
//!
//! The subset is deliberately small and completely specified here: one
//! `@vertex` entry point that reads `@location(k)` `vec2f`/`vec3f` inputs and
//! returns `@builtin(position) vec4f`, and one `@fragment` entry point that
//! returns `@location(0) vec4f`. A body is a single `return vec4f(...)`, whose
//! arguments are numbers or the name of a vertex input.
//!
//! Everything else — `@compute`, `let`, `if`, a `mat4x4f` input, a storage
//! buffer, a helper function — is refused with a message that names the
//! construct. A shader outside the subset never paints nothing quietly: it is a
//! compile error, which is what rule 2 of `AGENTS.md` asks for.

/// Which stage an entry point runs in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Stage {
    Vertex,
    Fragment,
}

/// The component count a vertex input carries.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Float2,
    Float3,
}

impl Kind {
    /// How many floats one vertex of this kind takes.
    pub fn width(self) -> u32 {
        match self {
            Kind::Float2 => 2,
            Kind::Float3 => 3,
        }
    }

    /// The name WGSL spells this type with.
    pub fn wgsl(self) -> &'static str {
        match self {
            Kind::Float2 => "vec2f",
            Kind::Float3 => "vec3f",
        }
    }
}

/// One `@location(k) name: vec2f|vec3f` parameter of the vertex entry point.
#[derive(Clone, Debug)]
pub struct Input {
    pub location: u32,
    pub name: String,
    pub kind: Kind,
}

/// Where a vertex's clip-space position comes from.
#[derive(Clone, Debug, PartialEq)]
pub enum Position {
    /// `vec4f(p, 1.0)`: the input at this index gives x, y and z, and w is 1.
    FromInput(usize),
    /// Four numbers, in the order a page wrote them.
    Constant([f32; 4]),
}

/// What an entry point returns.
#[derive(Clone, Debug, PartialEq)]
pub enum Output {
    Position(Position),
    /// The fragment colour, straight rgba in `[0, 1]`.
    Colour([f32; 4]),
}

/// One entry point that parsed.
#[derive(Clone, Debug)]
pub struct Entry {
    pub stage: Stage,
    pub name: String,
    pub inputs: Vec<Input>,
    pub output: Output,
}

/// Drop `//` and `/* */` comments: a shader comment carries no meaning.
fn strip_comments(src: &str) -> String {
    let chars: Vec<char> = src.chars().collect();
    let mut out = String::with_capacity(src.len());
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '/' && i + 1 < chars.len() && chars[i + 1] == '/' {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
        } else if chars[i] == '/' && i + 1 < chars.len() && chars[i + 1] == '*' {
            i += 2;
            while i + 1 < chars.len() && !(chars[i] == '*' && chars[i + 1] == '/') {
                i += 1;
            }
            i = (i + 2).min(chars.len());
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}

/// The text between `open` and its matching `close`, and the index just past
/// `close`. A `None` means the pair is never closed.
fn balanced(src: &str, open: char, close: char) -> Option<(String, usize)> {
    let mut depth = 0usize;
    let mut start = None;
    for (at, c) in src.char_indices() {
        if c == open {
            if depth == 0 {
                start = Some(at + c.len_utf8());
            }
            depth += 1;
        } else if c == close {
            depth = depth.checked_sub(1)?;
            if depth == 0 {
                return Some((src[start?..at].to_string(), at + c.len_utf8()));
            }
        }
    }
    None
}

/// Without any whitespace, which is how a type is compared.
fn tight(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

/// Parse a shader source into its entry points, or say why it is outside the
/// subset. The message is the info log a page would read.
pub fn parse(code: &str) -> Result<Vec<Entry>, String> {
    let src = strip_comments(code);
    if src.contains("@compute") {
        return Err(
            "this subset carries `@vertex` and `@fragment` only; a `@compute` entry point is refused"
                .to_string(),
        );
    }
    let mut entries: Vec<Entry> = Vec::new();
    let mut rest = src.as_str();
    while let Some((at, word)) = entry_point_at(rest) {
        // Anything before the first marker is source this subset does not
        // read: a helper function, a `const`, a struct.
        let before = &rest[..at];
        if !before.trim().is_empty() {
            return Err(format!(
                "this subset carries one `@vertex` and one `@fragment` entry point and nothing else; `{}` is refused",
                first_words(before.trim())
            ));
        }
        let after = &rest[at + word.len()..];
        let stage = match word {
            "@vertex" => Stage::Vertex,
            _ => Stage::Fragment,
        };
        let (entry, next) = parse_entry(after, stage)?;
        if entries
            .iter()
            .any(|other| other.stage == entry.stage && other.name == entry.name)
        {
            return Err(format!(
                "the entry point `{}` is declared twice",
                entry.name
            ));
        }
        entries.push(entry);
        rest = next;
    }
    if !rest.trim().is_empty() {
        return Err(format!(
            "this subset carries one `@vertex` and one `@fragment` entry point and nothing else; `{}` is refused",
            first_words(rest.trim())
        ));
    }
    if entries.is_empty() {
        return Err("a shader needs a `@vertex` entry point".to_string());
    }
    Ok(entries)
}

/// The next `@vertex` or `@fragment` marker: where it starts, and which one.
fn entry_point_at(src: &str) -> Option<(usize, &'static str)> {
    let vertex = src.find("@vertex").map(|at| (at, "@vertex"));
    let fragment = src.find("@fragment").map(|at| (at, "@fragment"));
    match (vertex, fragment) {
        (Some(a), Some(b)) => Some(if a.0 <= b.0 { a } else { b }),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    }
}

/// The first few words of a stray piece of source, for an error message.
fn first_words(text: &str) -> String {
    let line: String = text.lines().next().unwrap_or(text).trim().chars().take(40).collect();
    line
}

/// Read `fn name(params) -> type { body }` after a stage marker.
fn parse_entry(after: &str, stage: Stage) -> Result<(Entry, &str), String> {
    let text = after.trim_start();
    let Some(rest) = text.strip_prefix("fn") else {
        return Err(format!(
            "an entry point must read `fn name(...)`, not `{}`",
            first_words(text)
        ));
    };
    let rest = rest.trim_start();
    let name_end = rest
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .ok_or_else(|| "the entry point has no name".to_string())?;
    let name = rest[..name_end].to_string();
    let rest = rest[name_end..].trim_start();
    if !rest.starts_with('(') {
        return Err(format!("the entry point `{name}` has no parameter list"));
    }
    let (params, consumed) = balanced(rest, '(', ')')
        .ok_or_else(|| format!("the parameter list of `{name}` is never closed"))?;
    let rest = &rest[consumed..];
    let (returned, rest) = match rest.find('{') {
        Some(open) => (&rest[..open], &rest[open..]),
        None => return Err(format!("the entry point `{name}` has no body")),
    };
    let returned = tight(returned);
    // The arrow is not part of the type; a page writes `-> @builtin(position) vec4f`.
    let returned = returned.strip_prefix("->").unwrap_or(&returned).to_string();
    let expected = match stage {
        Stage::Vertex => "@builtin(position)vec4f",
        Stage::Fragment => "@location(0)vec4f",
    };
    if returned != expected {
        return Err(format!(
            "this subset returns `{expected}` from a {} entry point, not `{returned}`",
            stage_name(stage)
        ));
    }
    let (body, consumed) = balanced(rest, '{', '}')
        .ok_or_else(|| format!("the body of `{name}` is never closed"))?;
    let inputs = match stage {
        Stage::Vertex => parse_inputs(&params, &name)?,
        Stage::Fragment => {
            if !params.trim().is_empty() {
                return Err(
                    "this subset takes no parameter in a fragment entry point; a value travels in a uniform buffer, which slice 1 does not carry yet"
                        .to_string(),
                );
            }
            Vec::new()
        }
    };
    let output = parse_body(&body, stage, &inputs, &name)?;
    Ok((
        Entry {
            stage,
            name,
            inputs,
            output,
        },
        &rest[consumed..],
    ))
}

fn stage_name(stage: Stage) -> &'static str {
    match stage {
        Stage::Vertex => "vertex",
        Stage::Fragment => "fragment",
    }
}

/// `@location(0) p: vec3f` parameters, in source order.
fn parse_inputs(params: &str, entry: &str) -> Result<Vec<Input>, String> {
    let mut inputs: Vec<Input> = Vec::new();
    for raw in params.split(',') {
        let param = raw.trim();
        if param.is_empty() {
            continue;
        }
        let Some(after) = param.strip_prefix("@location(") else {
            return Err(format!(
                "this subset reads vertex inputs with `@location(n) name: vec2f|vec3f`; `{param}` is refused"
            ));
        };
        let Some(close) = after.find(')') else {
            return Err(format!("`{param}` has no closing `)`"));
        };
        let location: u32 = after[..close]
            .trim()
            .parse()
            .map_err(|_| format!("`{}` is not a location", &after[..close]))?;
        let tail = after[close + 1..].trim();
        let Some((name, kind)) = tail.split_once(':') else {
            return Err(format!("the input `{param}` has no type"));
        };
        let kind = match tight(kind).as_str() {
            "vec2f" => Kind::Float2,
            "vec3f" => Kind::Float3,
            other => {
                return Err(format!(
                    "this subset reads `vec2f` and `vec3f` inputs; `{other}` is refused"
                ))
            }
        };
        if inputs.iter().any(|other| other.location == location) {
            return Err(format!(
                "the entry point `{entry}` reads `@location({location})` twice"
            ));
        }
        inputs.push(Input {
            location,
            name: name.trim().to_string(),
            kind,
        });
    }
    Ok(inputs)
}

/// The single `return vec4f(...)` a body carries.
fn parse_body(
    body: &str,
    stage: Stage,
    inputs: &[Input],
    entry: &str,
) -> Result<Output, String> {
    let body = body.trim();
    let Some(rest) = body.strip_prefix("return") else {
        return Err(format!(
            "this subset carries one `return` per entry point; `{}` is refused",
            first_words(body)
        ));
    };
    let rest = rest.trim();
    let Some(call) = rest.strip_prefix("vec4f") else {
        return Err(format!(
            "this subset returns `vec4f(...)`; `{}` is refused",
            first_words(rest)
        ));
    };
    let (args, consumed) = balanced(call, '(', ')')
        .ok_or_else(|| format!("the `vec4f` of `{entry}` is never closed"))?;
    if !call[consumed..].trim().trim_start_matches(';').trim().is_empty() {
        return Err(format!(
            "this subset carries one `return vec4f(...)` per entry point; `{}` follows it",
            first_words(call[consumed..].trim())
        ));
    }
    let mut numbers: Vec<f32> = Vec::new();
    let mut names: Vec<String> = Vec::new();
    for raw in args.split(',') {
        let arg = raw.trim();
        if arg.is_empty() {
            continue;
        }
        match arg.parse::<f32>() {
            Ok(n) => numbers.push(n),
            Err(_) => names.push(arg.to_string()),
        }
    }
    if !names.is_empty() {
        // The one form this subset reads from an input is `vec4f(p, 1.0)`.
        if let (Stage::Vertex, [name]) = (stage, names.as_slice()) {
            let Some(index) = inputs.iter().position(|input| &input.name == name) else {
                return Err(format!("`{name}` is not an input of the entry point"));
            };
            if inputs[index].kind != Kind::Float3 {
                return Err(format!(
                    "`vec4f({name}, …)` needs a `vec3f` input; `{name}` is a `{}`",
                    inputs[index].kind.wgsl()
                ));
            }
            if numbers.len() != 1 || numbers[0] != 1.0 {
                return Err(format!(
                    "this subset reads `vec4f({name}, 1.0)`: the fourth component must be the number 1.0"
                ));
            }
            return Ok(Output::Position(Position::FromInput(index)));
        }
        return Err(format!(
            "this subset reads `vec4f(p, 1.0)` from one `vec3f` input, or four numbers; `vec4f({})` is refused",
            args.trim()
        ));
    }
    if numbers.len() != 4 {
        return Err(format!(
            "`vec4f` takes four numbers in this subset; {} given",
            numbers.len()
        ));
    }
    let value = [numbers[0], numbers[1], numbers[2], numbers[3]];
    Ok(match stage {
        Stage::Vertex => Output::Position(Position::Constant(value)),
        Stage::Fragment => Output::Colour(value),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_vertex_input_and_a_constant_colour_parse() {
        let code = r#"
            @vertex
            fn vs(@location(0) p: vec3f) -> @builtin(position) vec4f {
                return vec4f(p, 1.0);
            }
            @fragment
            fn fs() -> @location(0) vec4f {
                return vec4f(0.25, 0.5, 0.75, 1.0);
            }
        "#;
        let entries = parse(code).expect("parses");
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].inputs.len(), 1);
        assert_eq!(entries[0].inputs[0].kind, Kind::Float3);
        assert_eq!(entries[0].output, Output::Position(Position::FromInput(0)));
        assert_eq!(entries[1].output, Output::Colour([0.25, 0.5, 0.75, 1.0]));
    }
}
