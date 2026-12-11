//! The WGSL subset a WebGPU shader must fit in for slice 1, and the info log a
//! page reads back when it does not.
//!
//! The subset is deliberately small and completely specified here: one
//! `@vertex` entry point that reads `@location(k)` `vec2f`/`vec3f` inputs, may
//! read `@builtin(instance_index) i: u32`, and returns
//! `@builtin(position) vec4f`, and one `@fragment` entry point that returns
//! `@location(0) vec4f`. A body is a single `return vec4f(...)`, whose
//! arguments are numbers, the name of a vertex input, or that input plus a
//! per-instance step (`vec4f(p + vec3f(f32(i) * k, 0.0, 0.0), 1.0)`).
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
    Compute,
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

/// One component of a per-instance step: a fixed number, or a number times
/// `f32(instance_index)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    Fixed(f32),
    PerInstance(f32),
}

impl Step {
    /// The value of this component for one instance.
    pub fn at(self, instance: u32) -> f32 {
        match self {
            Step::Fixed(value) => value,
            Step::PerInstance(scale) => scale * instance as f32,
        }
    }
}

/// Where a vertex's clip-space position comes from.
#[derive(Clone, Debug, PartialEq)]
pub enum Position {
    /// `vec4f(p, 1.0)`: the input at this index gives x, y and z, and w is 1.
    FromInput(usize),
    /// Four numbers, in the order a page wrote them.
    Constant([f32; 4]),
    /// `vec4f(p + vec3f(a, b, c), 1.0)`: the input plus a step that depends on
    /// the instance, which is how one draw paints many copies.
    Stepped(usize, [Step; 3]),
}

/// A value that travels from the vertex stage to the fragment stage.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Varying {
    /// `@location(k) uv: vec2f`: the input at this index.
    Input(usize),
    /// `vec2f(a, b)`: a constant coordinate.
    Constant([f32; 2]),
}

/// What an entry point returns.
#[derive(Clone, Debug, PartialEq)]
pub enum Output {
    Position(Position),
    /// The fragment colour, straight rgba in `[0, 1]`.
    Colour([f32; 4]),
    /// `textureSample(t, s, uv)`: the fragment reads the bound texture at the
    /// coordinate the vertex stage handed over.
    Sampled,
    /// What a compute body writes into its storage buffer, in source order.
    Writes(Vec<Write>),
}

/// One write a compute body makes: `data[3] = 0.5;`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Write {
    pub index: Index,
    pub value: f32,
}

/// Where a compute write lands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Index {
    /// `data[3]`: one slot.
    Fixed(usize),
    /// `data[id.x]`: the slot the invocation owns.
    Invocation,
}

/// The module-level declarations the subset reads: the bindings, and the one
/// struct a varying travels in.
#[derive(Clone, Debug, Default)]
pub struct Decls {
    /// The `texture_2d<f32>` names, in source order.
    pub textures: Vec<String>,
    /// The `sampler` names, in source order.
    pub samplers: Vec<String>,
    /// The struct name a vertex returns and a fragment takes, when one is
    /// declared.
    pub varying: Option<String>,
    /// The location of that struct's `vec2f` member.
    pub varying_uv: u32,
    /// The name of that member, which a fragment body reads as `in.uv`.
    pub varying_uv_name: String,
    /// The `array<f32>` a compute body writes.
    pub storage: Option<String>,
}

/// One entry point that parsed.
#[derive(Clone, Debug)]
pub struct Entry {
    pub stage: Stage,
    pub name: String,
    pub inputs: Vec<Input>,
    /// The name of the `@builtin(instance_index)` parameter, when the entry
    /// point reads one.
    pub instance: Option<String>,
    /// The coordinate the vertex stage hands the fragment stage, when the
    /// shader carries one.
    pub varying: Option<Varying>,
    /// The texture a `textureSample` reads.
    pub texture: Option<String>,
    /// The sampler it reads with.
    pub sampler: Option<String>,
    /// The workgroup size a compute entry point declares.
    pub workgroup: u32,
    pub output: Output,
}

impl Entry {
    /// The bindings a `textureSample` reads, as the pair of variable names.
    pub fn samples(&self) -> Option<(&str, &str)> {
        match (&self.output, self.texture.as_deref(), self.sampler.as_deref()) {
            (Output::Sampled, Some(texture), Some(sampler)) => Some((texture, sampler)),
            _ => None,
        }
    }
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

mod decls;

use decls::take_decls;

/// Parse a shader source into its entry points, or say why it is outside the
/// subset. The message is the info log a page would read.
pub fn parse(code: &str) -> Result<Vec<Entry>, String> {
    let cleaned = strip_comments(code);
    let (decls, cleaned) = take_decls(&cleaned)?;
    let mut entries: Vec<Entry> = Vec::new();
    let mut rest = cleaned.as_str();
    while let Some((at, word)) = entry_point_at(rest) {
        // Anything before the first marker is source this subset does not
        // read: a helper function, a `const`, a struct.
        let before = &rest[..at];
        if !before.trim().is_empty() {
            return Err(stray(before));
        }
        let after = &rest[at + word.len()..];
        let stage = match word {
            "@vertex" => Stage::Vertex,
            "@fragment" => Stage::Fragment,
            _ => Stage::Compute,
        };
        let (entry, next) = parse_entry(after, stage, &decls)?;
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
        return Err(stray(rest));
    }
    if entries.is_empty() {
        return Err("a shader needs at least one entry point".to_string());
    }
    Ok(entries)
}

/// The next `@vertex` or `@fragment` marker: where it starts, and which one.
fn entry_point_at(src: &str) -> Option<(usize, &'static str)> {
    let markers = ["@vertex", "@fragment", "@compute"];
    markers
        .iter()
        .filter_map(|marker| src.find(marker).map(|at| (at, *marker)))
        .min_by_key(|(at, _)| *at)
}

/// The first words of a piece of source, for an error message.
fn first_words(text: &str) -> String {
    let line = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("");
    line.chars().take(40).collect()
}

/// The message for source the subset does not read: a helper function, a
/// `const`, a struct, a `@compute` entry point.
fn stray(text: &str) -> String {
    let first = first_words(text);
    format!(
        "this subset carries one `@vertex` and one `@fragment` entry point and nothing else; `{first}` is refused"
    )
}

/// Read `fn name(params) -> type { body }` after a stage marker.
fn parse_entry<'a>(after: &'a str, stage: Stage, decls: &Decls) -> Result<(Entry, &'a str), String> {
    let text = after.trim_start();
    // `@compute` is followed by `@workgroup_size(n)`.
    let (text, workgroup) = match text.strip_prefix("@workgroup_size(") {
        Some(rest) => {
            let Some(close) = rest.find(')') else {
                return Err("`@workgroup_size(` is never closed".to_string());
            };
            let size: u32 = rest[..close]
                .trim()
                .parse()
                .map_err(|_| format!("`{}` is not a workgroup size", &rest[..close]))?;
            if size == 0 {
                return Err("a workgroup size is at least 1".to_string());
            }
            (rest[close + 1..].trim_start(), size)
        }
        None => (text, 1),
    };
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
    if stage == Stage::Compute && !returned.is_empty() {
        return Err(format!(
            "a `@compute` entry point returns nothing; `->{returned}` is refused"
        ));
    }
    let expected = match stage {
        Stage::Vertex => "@builtin(position)vec4f",
        Stage::Fragment => "@location(0)vec4f",
        Stage::Compute => "",
    };
    let struct_name = decls.varying.as_deref();
    // A vertex may return the varying struct instead of the bare position.
    let returns_struct = stage == Stage::Vertex && struct_name == Some(returned.as_str());
    if stage != Stage::Compute && returned != expected && !returns_struct {
        let or_struct = match (stage, struct_name) {
            (Stage::Vertex, Some(name)) => format!(" or `{name}`"),
            _ => String::new(),
        };
        return Err(format!(
            "this subset returns `{expected}`{or_struct} from a {} entry point, not `{returned}`",
            stage_name(stage)
        ));
    }
    let (body, consumed) = balanced(rest, '{', '}')
        .ok_or_else(|| format!("the body of `{name}` is never closed"))?;
    let mut instance = None;
    let mut invocation = None;
    let inputs = match stage {
        Stage::Vertex => parse_inputs(&params, &name, &mut instance)?,
        // The fragment's one parameter is the varying struct, read below.
        _ => Vec::new(),
    };
    let parameter = match stage {
        Stage::Fragment => fragment_parameter(&params, struct_name)?,
        Stage::Compute => {
            invocation = Some(compute_parameter(&params)?);
            None
        }
        Stage::Vertex => None,
    };
    let body = parse_body(
        &body,
        stage,
        &inputs,
        &name,
        instance.as_deref(),
        invocation.as_deref(),
        returns_struct,
        decls,
        parameter.as_deref(),
    )?;
    Ok((
        Entry {
            stage,
            name,
            inputs,
            instance,
            varying: body.varying,
            texture: body.texture,
            sampler: body.sampler,
            workgroup,
            output: body.output,
        },
        &rest[consumed..],
    ))
}

/// The fragment's one parameter: the varying struct, when the shader carries
/// one. Its name is how the body spells the coordinate (`in.uv`).
fn fragment_parameter(
    params: &str,
    struct_name: Option<&str>,
) -> Result<Option<String>, String> {
    let param = params.trim();
    if param.is_empty() {
        return Ok(None);
    }
    let Some((name, kind)) = param.split_once(':') else {
        return Err(format!("the parameter `{param}` has no type"));
    };
    match struct_name {
        Some(declared) if tight(kind) == declared => Ok(Some(name.trim().to_string())),
        Some(declared) => Err(format!(
            "a fragment entry point takes the varying struct `{declared}`; `{param}` is refused"
        )),
        None => Err(
            "this subset takes no parameter in a fragment entry point until a varying struct is declared"
                .to_string(),
        ),
    }
}

fn stage_name(stage: Stage) -> &'static str {
    match stage {
        Stage::Vertex => "vertex",
        Stage::Fragment => "fragment",
        Stage::Compute => "compute",
    }
}

/// `@location(0) p: vec3f` parameters, in source order.
fn parse_inputs(
    params: &str,
    entry: &str,
    instance: &mut Option<String>,
) -> Result<Vec<Input>, String> {
    let mut inputs: Vec<Input> = Vec::new();
    for raw in params.split(',') {
        let param = raw.trim();
        if param.is_empty() {
            continue;
        }
        // `@builtin(instance_index) i: u32`: the only builtin input this
        // subset reads besides the returned position.
        if let Some(after) = param.strip_prefix("@builtin(instance_index)") {
            let Some((name, kind)) = after.trim().split_once(':') else {
                return Err(format!("the input `{param}` has no type"));
            };
            if tight(kind) != "u32" {
                return Err(format!(
                    "`@builtin(instance_index)` is a `u32`; `{name}` is a `{}`",
                    kind.trim()
                ));
            }
            if instance.is_some() {
                return Err(format!(
                    "the entry point `{entry}` reads `@builtin(instance_index)` twice"
                ));
            }
            *instance = Some(name.trim().to_string());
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

/// Split a call's arguments on the commas that are not nested in brackets.
fn split_args(args: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut current = String::new();
    for c in args.chars() {
        match c {
            '(' | '[' | '<' => depth += 1,
            ')' | ']' | '>' => depth -= 1,
            ',' if depth == 0 => {
                out.push(std::mem::take(&mut current));
                continue;
            }
            _ => {}
        }
        current.push(c);
    }
    if !current.trim().is_empty() {
        out.push(current);
    }
    out
}

/// Read `p + vec3f(a, b, c), 1.0` into a stepped position. `None` means the
/// arguments are not that form, and the caller reports the usual message.
fn parse_step(
    args: &str,
    inputs: &[Input],
    instance: &str,
) -> Option<Result<Position, String>> {
    let parts = split_args(args);
    if parts.len() != 2 {
        return None;
    }
    let (head, tail) = (parts[0].trim(), parts[1].trim());
    if !head.contains('+') || tail != "1.0" {
        return None;
    }
    let (name, rest) = head.split_once('+')?;
    let name = name.trim();
    let index = inputs.iter().position(|input| input.name == name)?;
    if inputs[index].kind != Kind::Float3 {
        return Some(Err(format!(
            "`vec4f({name} + …)` needs a `vec3f` input; `{name}` is a `{}`",
            inputs[index].kind.wgsl()
        )));
    }
    let rest = rest.trim();
    let Some(call) = rest.strip_prefix("vec3f") else {
        return Some(Err(format!(
            "this subset steps a position with `vec3f(a, b, c)`; `{rest}` is refused"
        )));
    };
    let Some((inner, _)) = balanced(call, '(', ')') else {
        return Some(Err("the `vec3f` of the stepped position is never closed".to_string()));
    };
    let components = split_args(&inner);
    if components.len() != 3 {
        return Some(Err(format!(
            "`vec3f` takes three components; {} given",
            components.len()
        )));
    }
    let mut steps = [Step::Fixed(0.0); 3];
    for (slot, text) in steps.iter_mut().zip(components.iter()) {
        match step_of(text.trim(), instance) {
            Ok(step) => *slot = step,
            Err(message) => return Some(Err(message)),
        }
    }
    Some(Ok(Position::Stepped(index, steps)))
}

/// One stepped component: a number, `f32(i)`, or `f32(i) * k` (either order).
fn step_of(text: &str, instance: &str) -> Result<Step, String> {
    if let Ok(value) = text.parse::<f32>() {
        return Ok(Step::Fixed(value));
    }
    let read_instance = |text: &str| -> Option<f32> {
        // `f32(i)` reads one; anything else is not a step this subset reads.
        let inner = text.trim().strip_prefix("f32(")?.strip_suffix(')')?;
        if inner.trim() == instance {
            Some(1.0)
        } else {
            None
        }
    };
    if let Some(scale) = read_instance(text) {
        return Ok(Step::PerInstance(scale));
    }
    if let Some((left, right)) = text.split_once('*') {
        if let Some(scale) = read_instance(left) {
            return right
                .trim()
                .parse::<f32>()
                .map(Step::PerInstance)
                .map_err(|_| step_message(text));
        }
        if let Some(scale) = read_instance(right) {
            return left
                .trim()
                .parse::<f32>()
                .map(Step::PerInstance)
                .map_err(|_| step_message(text));
        }
    }
    Err(step_message(text))
}

fn step_message(text: &str) -> String {
    format!(
        "this subset steps a position with a number, `f32(instance_index)` or `f32(instance_index) * k`; `{text}` is refused"
    )
}

/// What one entry point's body says, in the terms the renderer works with.
struct Body {
    output: Output,
    varying: Option<Varying>,
    texture: Option<String>,
    sampler: Option<String>,
}

/// `vec4f(p, 1.0)`: the position an input supplies.
fn position_of(text: &str, inputs: &[Input]) -> Result<Position, String> {
    let text = text.trim();
    let Some(call) = text.strip_prefix("vec4f") else {
        return Err(format!(
            "this subset returns `vec4f(...)`; `{}` is refused",
            first_words(text)
        ));
    };
    let Some((args, _)) = balanced(call, '(', ')') else {
        return Err("the `vec4f` of the position is never closed".to_string());
    };
    let parts = split_args(&args);
    let Some(name) = parts.first().map(|part| part.trim()) else {
        return Err("`vec4f` needs a value".to_string());
    };
    let Some(index) = inputs.iter().position(|input| input.name == name) else {
        return Err(format!("`{name}` is not an input of the entry point"));
    };
    if inputs[index].kind != Kind::Float3 {
        return Err(format!(
            "`vec4f({name}, …)` needs a `vec3f` input; `{name}` is a `{}`",
            inputs[index].kind.wgsl()
        ));
    }
    if parts.len() != 2 || parts[1].trim() != "1.0" {
        return Err(format!(
            "this subset reads `vec4f({name}, 1.0)`: the fourth component must be the number 1.0"
        ));
    }
    Ok(Position::FromInput(index))
}

/// The coordinate the vertex hands over: an input, or `vec2f(a, b)`.
fn varying_of(text: &str, inputs: &[Input]) -> Result<Varying, String> {
    let text = text.trim();
    if let Some(call) = text.strip_prefix("vec2f") {
        let Some((args, _)) = balanced(call, '(', ')') else {
            return Err("the `vec2f` of the coordinate is never closed".to_string());
        };
        let parts = split_args(&args);
        if parts.len() != 2 {
            return Err(format!(
                "`vec2f` takes two coordinates; {} given",
                parts.len()
            ));
        }
        let mut value = [0.0f32; 2];
        for (slot, part) in value.iter_mut().zip(parts.iter()) {
            *slot = part
                .trim()
                .parse::<f32>()
                .map_err(|_| format!("`{}` is not a number", part.trim()))?;
        }
        return Ok(Varying::Constant(value));
    }
    let Some(index) = inputs.iter().position(|input| input.name == text) else {
        return Err(format!(
            "the coordinate `{text}` is not an input of the vertex entry point"
        ));
    };
    if inputs[index].kind != Kind::Float2 {
        return Err(format!(
            "the coordinate needs a `vec2f` input; `{text}` is a `{}`",
            inputs[index].kind.wgsl()
        ));
    }
    Ok(Varying::Input(index))
}

/// The compute entry point's one parameter, `@builtin(global_invocation_id)
/// id: vec3u`, whose name a body writes through (`data[id.x] = …`).
fn compute_parameter(params: &str) -> Result<String, String> {
    let param = params.trim();
    let Some(after) = param.strip_prefix("@builtin(global_invocation_id)") else {
        return Err(format!(
            "this subset reads `@builtin(global_invocation_id) id: vec3u` in a compute entry point; `{param}` is refused"
        ));
    };
    let Some((name, kind)) = after.trim().split_once(':') else {
        return Err(format!("the input `{param}` has no type"));
    };
    let kind = tight(kind);
    if kind != "vec3u" && kind != "vec3<u32>" {
        return Err(format!(
            "`@builtin(global_invocation_id)` is a `vec3u`; `{kind}` is refused"
        ));
    }
    Ok(name.trim().to_string())
}

/// The writes a compute body makes: `data[3] = 0.5;` and `data[id.x] = 1.0;`.
fn compute_body(
    body: &str,
    storage: &str,
    invocation: Option<&str>,
    entry: &str,
) -> Result<Vec<Write>, String> {
    let mut writes = Vec::new();
    for statement in body.split(';') {
        let text = statement.trim();
        if text.is_empty() {
            continue;
        }
        let Some((target, value)) = text.split_once('=') else {
            return Err(format!(
                "this subset writes `{storage}[i] = value;`; `{}` is refused",
                first_words(text)
            ));
        };
        let target = target.trim();
        let slot = target
            .strip_prefix(storage)
            .map(str::trim)
            .and_then(|rest| rest.strip_prefix('['))
            .and_then(|rest| rest.strip_suffix(']'))
            .ok_or_else(|| {
                format!("this subset writes `{storage}[i]`; `{target}` is refused")
            })?;
        let slot = slot.trim();
        let index = match invocation {
            Some(name) if slot == format!("{name}.x") => Index::Invocation,
            _ => Index::Fixed(
                slot.parse::<usize>()
                    .map_err(|_| format!("`{slot}` is not an element of `{storage}`"))?,
            ),
        };
        let value: f32 = value
            .trim()
            .parse()
            .map_err(|_| format!("`{}` is not a number in `{entry}`", value.trim()))?;
        writes.push(Write { index, value });
    }
    if writes.is_empty() {
        return Err(format!(
            "the compute body of `{entry}` writes nothing, so its dispatch would do nothing"
        ));
    }
    Ok(writes)
}

/// The single `return` a body carries.
fn parse_body(
    body: &str,
    stage: Stage,
    inputs: &[Input],
    entry: &str,
    instance: Option<&str>,
    invocation: Option<&str>,
    returns_struct: bool,
    decls: &Decls,
    parameter: Option<&str>,
) -> Result<Body, String> {
    let body = body.trim();
    if stage == Stage::Compute {
        let Some(storage) = decls.storage.clone() else {
            return Err(
                "a compute body needs a `var<storage, read_write> data: array<f32>` binding"
                    .to_string(),
            );
        };
        return Ok(Body {
            output: Output::Writes(compute_body(body, &storage, invocation, entry)?),
            varying: None,
            texture: None,
            sampler: None,
        });
    }
    let Some(rest) = body.strip_prefix("return") else {
        return Err(format!(
            "this subset carries one `return` per entry point; `{}` is refused",
            first_words(body)
        ));
    };
    let rest = rest.trim();
    let plain = Body {
        output: Output::Colour([0.0; 4]),
        varying: None,
        texture: None,
        sampler: None,
    };

    // `return V(vec4f(p, 1.0), uv);`: the struct a varying travels in.
    if returns_struct {
        let name = decls.varying.as_deref().unwrap_or("");
        let Some(call) = rest.strip_prefix(name) else {
            return Err(format!(
                "this subset returns `{name}(vec4f(…), …)`, and `{}` is refused",
                first_words(rest)
            ));
        };
        let Some((args, _)) = balanced(call, '(', ')') else {
            return Err(format!("the `{name}` of `{entry}` is never closed"));
        };
        let parts = split_args(&args);
        if parts.len() != 2 {
            return Err(format!(
                "`{name}` takes the position and the coordinate; {} given",
                parts.len()
            ));
        }
        return Ok(Body {
            output: Output::Position(position_of(&parts[0], inputs)?),
            varying: Some(varying_of(&parts[1], inputs)?),
            ..plain
        });
    }

    // `return textureSample(t, s, in.uv);`
    if stage == Stage::Fragment {
        if let Some(call) = rest.strip_prefix("textureSample") {
            let Some((args, _)) = balanced(call, '(', ')') else {
                return Err("the `textureSample` of the fragment is never closed".to_string());
            };
            let pieces = split_args(&args);
            if pieces.len() != 3 {
                return Err(format!(
                    "`textureSample` takes a texture, a sampler and a coordinate; {} given",
                    pieces.len()
                ));
            }
            let texture = pieces[0].trim().to_string();
            let sampler = pieces[1].trim().to_string();
            if !decls.textures.contains(&texture) {
                return Err(format!(
                    "`{texture}` is not a `texture_2d<f32>` this shader binds"
                ));
            }
            if !decls.samplers.contains(&sampler) {
                return Err(format!("`{sampler}` is not a `sampler` this shader binds"));
            }
            let Some(param) = parameter else {
                return Err(
                    "`textureSample` needs the coordinate, which arrives in the varying struct"
                        .to_string(),
                );
            };
            let wanted = format!("{param}.{}", decls.varying_uv_name);
            let coordinate = pieces[2].trim();
            if coordinate != wanted {
                return Err(format!(
                    "this subset samples at `{wanted}`; `{coordinate}` is refused"
                ));
            }
            return Ok(Body {
                output: Output::Sampled,
                texture: Some(texture),
                sampler: Some(sampler),
                ..plain
            });
        }
    }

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
    let stepped = match (stage, instance) {
        (Stage::Vertex, Some(instance)) => parse_step(&args, inputs, instance),
        _ => None,
    };
    if let Some(position) = stepped {
        return Ok(Body {
            output: Output::Position(position?),
            ..plain
        });
    }
    let mut numbers: Vec<f32> = Vec::new();
    let mut names: Vec<String> = Vec::new();
    for raw in split_args(&args) {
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
        if let (Stage::Vertex, [_name]) = (stage, names.as_slice()) {
            // The real arguments, so a fourth component that is not 1.0 is
            // still refused.
            let text = format!("vec4f({})", args.trim());
            return Ok(Body {
                output: Output::Position(position_of(&text, inputs)?),
                ..plain
            });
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
    Ok(Body {
        output: match stage {
            Stage::Vertex => Output::Position(Position::Constant(value)),
            Stage::Fragment => Output::Colour(value),
            Stage::Compute => {
                return Err(
                    "a compute body writes its storage buffer and returns nothing".to_string(),
                )
            }
        },
        ..plain
    })
}

#[cfg(test)]
mod tests;
