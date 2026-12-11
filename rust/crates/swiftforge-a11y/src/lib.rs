//! The accessibility tree: the roles, names, states and frames a screen reader
//! reads.
//!
//! The tree is rebuilt from the page's own document, at the page's viewport, so
//! it follows a script change without a second copy of the page state. Geometry
//! comes from the same layout the frame is painted from: a box layout dropped
//! (`display: none`) is not exposed, and an exposed frame is a laid-out frame in
//! document coordinates (the host offsets it by the scroll position).
//!
//! The tree is a family of its own, so it lives in its own crate (ADR 0044):
//! the page keeps the pipeline and this keeps the tree. The page joins the two
//! through [`PageSource`], which it implements; nothing here names the page.
//!
//! Two limits are deliberate, and `docs/standards/accessibility.md` names them:
//!
//! - An inline element folded into a paragraph (`<a>` inside `<p>`) has no box
//!   of its own, so it exposes its nearest laid-out ancestor's frame with
//!   [`A11yNode::exact_frame`] `false`.
//! - A `role` or tag this engine does not know is exposed as
//!   [`Role::Generic`]; it is never guessed from a class name.

use std::collections::HashMap;
use std::fmt::Write as _;

use swiftforge_css::{cascade_with_media, parse_stylesheet, ComputedStyle, MediaContext};
use swiftforge_dom::{Document, NodeId, NodeKind};
use swiftforge_layout::{layout_document_in_viewport, LayoutBox, Rect};

/// What the tree needs from the page that owns the document.
///
/// The page implements it and this crate never names the page type, so the
/// dependency runs one way: the page depends on this crate, not the reverse.
pub trait PageSource {
    /// The live document, the one the page's own frame lays out.
    fn document(&self) -> std::rc::Rc<std::cell::RefCell<Document>>;
    /// The viewport the tree lays out at, in CSS pixels.
    fn viewport_size(&self) -> (f32, f32);
    /// Whether `style=` attributes take part (the page's CSP decides).
    fn inline_styles_allowed(&self) -> bool;
}

/// A boxed page is still a page: the FFI hands the tree a `Box<InteractivePage>`.
impl<T: PageSource + ?Sized> PageSource for Box<T> {
    fn document(&self) -> std::rc::Rc<std::cell::RefCell<Document>> {
        (**self).document()
    }

    fn viewport_size(&self) -> (f32, f32) {
        (**self).viewport_size()
    }

    fn inline_styles_allowed(&self) -> bool {
        (**self).inline_styles_allowed()
    }
}

/// What a node is, as a screen reader announces it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Document,
    Generic,
    Group,
    Paragraph,
    Heading,
    Button,
    Link,
    TextField,
    CheckBox,
    RadioButton,
    ComboBox,
    Image,
    List,
    ListItem,
    Navigation,
    Main,
    Banner,
    ContentInfo,
    Form,
    Table,
    Row,
    Cell,
    Dialog,
    ProgressBar,
    Slider,
    Separator,
    Status,
    Alert,
}

impl Role {
    /// The role's name, as `NSAccessibility` and VoiceOver spell it.
    pub fn name(self) -> &'static str {
        match self {
            Role::Document => "document",
            Role::Generic => "generic",
            Role::Group => "group",
            Role::Paragraph => "paragraph",
            Role::Heading => "heading",
            Role::Button => "button",
            Role::Link => "link",
            Role::TextField => "text field",
            Role::CheckBox => "checkbox",
            Role::RadioButton => "radio button",
            Role::ComboBox => "combo box",
            Role::Image => "image",
            Role::List => "list",
            Role::ListItem => "list item",
            Role::Navigation => "navigation",
            Role::Main => "main",
            Role::Banner => "banner",
            Role::ContentInfo => "content info",
            Role::Form => "form",
            Role::Table => "table",
            Role::Row => "row",
            Role::Cell => "cell",
            Role::Dialog => "dialog",
            Role::ProgressBar => "progress bar",
            Role::Slider => "slider",
            Role::Separator => "separator",
            Role::Status => "status",
            Role::Alert => "alert",
        }
    }

    /// Whether this role is a live region a screen reader speaks on change.
    fn implicit_live(self) -> Live {
        match self {
            Role::Status => Live::Polite,
            Role::Alert => Live::Assertive,
            _ => Live::Off,
        }
    }
}

/// How a live region's change is spoken.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Live {
    /// Not a live region: nothing is spoken on change.
    #[default]
    Off,
    /// Spoken when the user is idle.
    Polite,
    /// Spoken at once, interrupting.
    Assertive,
}

/// The states an accessible node can carry. A `None` means the node does not
/// expose that state at all, which is different from `false`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct States {
    pub disabled: bool,
    pub required: bool,
    pub invalid: bool,
    pub checked: Option<bool>,
    pub expanded: Option<bool>,
    pub pressed: Option<bool>,
    pub selected: Option<bool>,
}

/// One node of the accessibility tree.
#[derive(Debug, Clone, PartialEq)]
pub struct A11yNode {
    /// The DOM element this node stands for. Handles are stable across a
    /// mutation, so a host can keep its selection across a rebuild.
    pub node: NodeId,
    pub role: Role,
    /// A heading's level (`<h2>` is 2), otherwise `None`.
    pub level: Option<u8>,
    /// The computed accessible name: `aria-labelledby`, then `aria-label`, then
    /// the element's own text (or `alt`, `placeholder`, a `<label>`).
    pub name: String,
    /// The edited value of a form control, when it has one.
    pub value: Option<String>,
    /// The node's own text, whitespace-collapsed. For a live region this is
    /// what is spoken.
    pub text: String,
    /// Border-box frame in document coordinates, CSS pixels.
    pub frame: Rect,
    /// `false` when the element has no layout box of its own and inherits the
    /// frame of its nearest laid-out ancestor (an inline folded into a
    /// paragraph, or a `<button>`-less control inside a folded run).
    pub exact_frame: bool,
    pub states: States,
    pub live: Live,
    pub children: Vec<A11yNode>,
}

/// What a screen reader is told changed.
#[derive(Debug, Clone, PartialEq)]
pub struct Announcement {
    pub node: NodeId,
    pub politeness: Live,
    /// The live region's new text.
    pub text: String,
}

/// A page's accessibility tree.
#[derive(Debug, Clone, PartialEq)]
pub struct AccessibilityTree {
    pub root: A11yNode,
}

impl AccessibilityTree {
    /// Build the tree for `page` from its live document and its layout.
    ///
    /// Style and layout are recomputed here rather than read back from the last
    /// frame: the document a script changed after that frame must still be what
    /// a screen reader reads. The cost is one layout pass, paid on request.
    pub fn of(page: &impl PageSource) -> Self {
        let dom = page.document();
        let doc = dom.borrow();
        let (width, height) = page.viewport_size();
        // The page decides whether `style=` attributes take part (CSP), and the
        // cascade reads that decision from a thread-local.
        swiftforge_css::set_inline_styles(page.inline_styles_allowed());

        let mut css = String::new();
        for id in doc.descendants(doc.root()) {
            if doc.node(id).tag() == Some("style") {
                css.push_str(&doc.text_content(id));
                css.push('\n');
            }
        }
        let sheet = parse_stylesheet(&css);
        let styles = cascade_with_media(
            &doc,
            &sheet,
            &MediaContext::screen(width, height),
        );
        let layout = layout_document_in_viewport(&doc, &styles, width, height);

        let mut frames: HashMap<NodeId, Rect> = HashMap::new();
        collect_frames(&layout, &mut frames);

        let builder = Builder {
            doc: &doc,
            styles: &styles,
            frames: &frames,
        };
        let root_id = doc.root();
        let root = A11yNode {
            node: root_id,
            role: Role::Document,
            level: None,
            name: doc.title(),
            value: None,
            text: String::new(),
            frame: Rect::new(0.0, 0.0, width, height),
            exact_frame: true,
            states: States::default(),
            live: Live::Off,
            children: builder.children(root_id, Rect::new(0.0, 0.0, width, height)),
        };
        AccessibilityTree { root }
    }

    /// Every node, in tree order.
    pub fn all(&self) -> Vec<&A11yNode> {
        let mut out = Vec::new();
        push_all(&self.root, &mut out);
        out
    }

    /// The node for a DOM element, if the tree exposes it.
    pub fn find(&self, node: NodeId) -> Option<&A11yNode> {
        self.all().into_iter().find(|n| n.node == node)
    }

    /// Every live region the tree exposes, in tree order.
    pub fn live_regions(&self) -> Vec<&A11yNode> {
        self.all()
            .into_iter()
            .filter(|n| n.live != Live::Off)
            .collect()
    }

    /// The tree as JSON, in the shape the shell reads to build its
    /// `NSAccessibility` elements: role, name, value, frame, states, live
    /// politeness and children, one object per exposed node.
    ///
    /// The tree is serialized here rather than in the FFI so the shape has one
    /// implementation and one test; the C `sf_*` call only passes this string
    /// across.
    pub fn to_json(&self) -> String {
        let mut out = String::with_capacity(1024);
        push_node(&mut out, &self.root);
        out
    }

    /// The live regions whose text differs from `previous`, in tree order.
    /// An empty answer means nothing is to be spoken.
    pub fn announcements_since(&self, previous: &AccessibilityTree) -> Vec<Announcement> {
        let before: HashMap<NodeId, &str> = previous
            .live_regions()
            .into_iter()
            .map(|n| (n.node, n.text.as_str()))
            .collect();
        self.live_regions()
            .into_iter()
            .filter(|n| before.get(&n.node) != Some(&n.text.as_str()))
            .map(|n| Announcement {
                node: n.node,
                politeness: n.live,
                text: n.text.clone(),
            })
            .collect()
    }
}

fn push_node(out: &mut String, node: &A11yNode) {
    out.push('{');
    let _ = write!(out, "\"node\":{},", node.node.0);
    out.push_str("\"role\":");
    push_string(out, node.role.name());
    out.push_str(",\"level\":");
    match node.level {
        Some(level) => {
            let _ = write!(out, "{level}");
        }
        None => out.push_str("null"),
    }
    out.push_str(",\"name\":");
    push_string(out, &node.name);
    out.push_str(",\"value\":");
    match &node.value {
        Some(value) => push_string(out, value),
        None => out.push_str("null"),
    }
    out.push_str(",\"text\":");
    push_string(out, &node.text);
    let _ = write!(
        out,
        ",\"frame\":{{\"x\":{},\"y\":{},\"width\":{},\"height\":{}}}",
        node.frame.x, node.frame.y, node.frame.width, node.frame.height
    );
    let _ = write!(out, ",\"exactFrame\":{}", node.exact_frame);
    out.push_str(",\"live\":");
    push_string(
        out,
        match node.live {
            Live::Off => "off",
            Live::Polite => "polite",
            Live::Assertive => "assertive",
        },
    );
    let states = &node.states;
    out.push_str(",\"states\":{");
    let _ = write!(
        out,
        "\"disabled\":{},\"required\":{},\"invalid\":{}",
        states.disabled, states.required, states.invalid
    );
    for (name, value) in [
        ("checked", states.checked),
        ("expanded", states.expanded),
        ("pressed", states.pressed),
        ("selected", states.selected),
    ] {
        let _ = write!(out, ",\"{name}\":");
        match value {
            Some(value) => {
                let _ = write!(out, "{value}");
            }
            None => out.push_str("null"),
        }
    }
    out.push_str("},\"children\":[");
    for (i, child) in node.children.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        push_node(out, child);
    }
    out.push_str("]}");
}

/// One JSON string. A name can carry a quote, a backslash or a control
/// character (an `aria-label` is arbitrary text), so every one is escaped.
fn push_string(out: &mut String, value: &str) {
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ch if (ch as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", ch as u32);
            }
            ch => out.push(ch),
        }
    }
    out.push('"');
}

fn push_all<'a>(node: &'a A11yNode, out: &mut Vec<&'a A11yNode>) {
    out.push(node);
    for child in &node.children {
        push_all(child, out);
    }
}

/// Every laid-out element's border box, by DOM node.
fn collect_frames(box_: &LayoutBox, out: &mut HashMap<NodeId, Rect>) {
    if !box_.rect.width.is_nan() {
        out.entry(box_.node).or_insert_with(|| box_.border_rect());
    }
    for child in &box_.children {
        collect_frames(child, out);
    }
}

struct Builder<'a> {
    doc: &'a Document,
    styles: &'a HashMap<NodeId, ComputedStyle>,
    frames: &'a HashMap<NodeId, Rect>,
}

impl Builder<'_> {
    fn children(&self, parent: NodeId, inherited: Rect) -> Vec<A11yNode> {
        let mut out = Vec::new();
        for &child in self.doc.node(parent).children() {
            if self.doc.node(child).kind() != NodeKind::Element {
                continue;
            }
            // `visibility: hidden` hides one node and is inherited, so a child
            // that sets `visibility: visible` inside it shows again. The hidden
            // node itself is not exposed; its exposed children take its place.
            if self.visibility_hidden(child) {
                out.extend(self.children(child, inherited));
                continue;
            }
            if let Some(node) = self.node(child, inherited) {
                out.push(node);
            }
        }
        out
    }

    fn visibility_hidden(&self, id: NodeId) -> bool {
        self.styles
            .get(&id)
            .and_then(|s| s.get_ident("visibility"))
            .map(|v| v.trim() == "hidden")
            .unwrap_or(false)
    }

    /// The text a screen reader reads for this node: the text of the nodes it
    /// exposes, in tree order.
    ///
    /// It is not `Document::text_content`, which returns what the source says
    /// and therefore includes a subtree the page hid. A parent's accessible
    /// name must not speak `display: none` text or an `aria-hidden` subtree:
    /// the hidden box is not exposed, and neither is its text.
    fn exposed_text(&self, id: NodeId) -> String {
        let mut out = String::new();
        self.push_exposed_text(id, &mut out);
        out
    }

    fn push_exposed_text(&self, id: NodeId, out: &mut String) {
        let node = self.doc.node(id);
        if node.kind() == NodeKind::Text {
            if let Some(text) = node.text() {
                out.push_str(text);
            }
            return;
        }
        if node.kind() == NodeKind::Element {
            if let Some(tag) = node.tag() {
                if is_ignored_tag(&tag.to_ascii_lowercase()) {
                    return;
                }
            }
            if attr(self.doc, id, "aria-hidden")
                .map(|v| v.trim() == "true")
                .unwrap_or(false)
            {
                return;
            }
            if self
                .styles
                .get(&id)
                .map(|s| s.display() == "none")
                .unwrap_or(false)
            {
                return;
            }
        }
        for &child in node.children() {
            self.push_exposed_text(child, out);
        }
    }

    /// The accessible node for one element, or `None` when it is not exposed.
    fn node(&self, id: NodeId, inherited: Rect) -> Option<A11yNode> {
        let doc = self.doc;
        let tag = doc.node(id).tag()?.to_ascii_lowercase();
        if is_ignored_tag(&tag) {
            return None;
        }
        if attr(doc, id, "aria-hidden").map(|v| v.trim() == "true").unwrap_or(false) {
            return None;
        }
        if self.styles.get(&id).map(|s| s.display() == "none").unwrap_or(false) {
            return None;
        }
        let input_type = attr(doc, id, "type").map(|t| t.trim().to_ascii_lowercase());
        if tag == "input" && input_type.as_deref() == Some("hidden") {
            return None;
        }
        let role = role_for(doc, id, &tag, input_type.as_deref());
        // A decorative image (`alt=""`) is not exposed; that is the point of
        // the empty alt, and a screen reader skips it.
        if role == Role::Image && attr(doc, id, "alt").map(|a| a.trim().is_empty()).unwrap_or(false) {
            return None;
        }
        let (frame, exact_frame) = match self.frames.get(&id) {
            Some(rect) => (*rect, true),
            None => (inherited, false),
        };
        let text = collapsed(&self.exposed_text(id));
        let level = if role == Role::Heading {
            attr(doc, id, "aria-level")
                .and_then(|v| v.trim().parse::<u8>().ok())
                .or_else(|| {
                    tag.strip_prefix('h')
                        .and_then(|n| n.parse::<u8>().ok())
                        .filter(|n| (1..=6).contains(n))
                })
        } else {
            None
        };
        let live = match attr(doc, id, "aria-live").map(|v| v.trim().to_ascii_lowercase()) {
            Some(v) if v == "polite" => Live::Polite,
            Some(v) if v == "assertive" => Live::Assertive,
            Some(_) => Live::Off,
            None => role.implicit_live(),
        };
        let children = self.children(id, frame);
        Some(A11yNode {
            node: id,
            role,
            level,
            name: name_for(doc, id, role, &tag, &text),
            value: value_for(doc, id, &tag, input_type.as_deref()),
            text,
            frame,
            exact_frame,
            states: states_for(doc, id, &tag),
            live,
            children,
        })
    }
}

fn is_ignored_tag(tag: &str) -> bool {
    matches!(
        tag,
        "script"
            | "style"
            | "head"
            | "meta"
            | "link"
            | "title"
            | "noscript"
            | "template"
            | "br"
            | "wbr"
    )
}

fn attr<'a>(doc: &'a Document, id: NodeId, name: &str) -> Option<&'a str> {
    doc.node(id).attributes().get(name)
}

fn collapsed(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn role_attr(value: &str) -> Option<Role> {
    Some(match value.trim().to_ascii_lowercase().as_str() {
        "button" => Role::Button,
        "link" => Role::Link,
        "heading" => Role::Heading,
        "img" | "image" => Role::Image,
        "list" => Role::List,
        "listitem" => Role::ListItem,
        "navigation" => Role::Navigation,
        "main" => Role::Main,
        "banner" => Role::Banner,
        "contentinfo" => Role::ContentInfo,
        "form" => Role::Form,
        "textbox" | "searchbox" => Role::TextField,
        "checkbox" => Role::CheckBox,
        "radio" => Role::RadioButton,
        "combobox" => Role::ComboBox,
        "table" => Role::Table,
        "row" => Role::Row,
        "cell" | "gridcell" => Role::Cell,
        "dialog" | "alertdialog" => Role::Dialog,
        "progressbar" => Role::ProgressBar,
        "slider" => Role::Slider,
        "separator" => Role::Separator,
        "status" => Role::Status,
        "alert" => Role::Alert,
        "group" | "region" => Role::Group,
        "paragraph" => Role::Paragraph,
        "document" | "application" => Role::Document,
        _ => return None,
    })
}

fn role_for(doc: &Document, id: NodeId, tag: &str, input_type: Option<&str>) -> Role {
    if let Some(role) = attr(doc, id, "role").and_then(role_attr) {
        return role;
    }
    match tag {
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => Role::Heading,
        "button" => Role::Button,
        "a" if attr(doc, id, "href").is_some() => Role::Link,
        "input" => match input_type {
            Some("checkbox") => Role::CheckBox,
            Some("radio") => Role::RadioButton,
            Some("submit") | Some("button") | Some("reset") | Some("image") => Role::Button,
            Some("range") => Role::Slider,
            _ => Role::TextField,
        },
        "textarea" => Role::TextField,
        "select" => Role::ComboBox,
        "img" => Role::Image,
        "ul" | "ol" | "menu" => Role::List,
        "li" => Role::ListItem,
        "nav" => Role::Navigation,
        "main" => Role::Main,
        "header" => Role::Banner,
        "footer" => Role::ContentInfo,
        "form" => Role::Form,
        "table" => Role::Table,
        "tr" => Role::Row,
        "td" | "th" => Role::Cell,
        "dialog" => Role::Dialog,
        "progress" => Role::ProgressBar,
        "hr" => Role::Separator,
        "p" | "blockquote" | "pre" => Role::Paragraph,
        "html" | "body" | "div" | "span" | "section" | "article" | "aside" => Role::Group,
        _ => Role::Generic,
    }
}

/// The accessible name: `aria-labelledby`, then `aria-label`, then content.
fn name_for(doc: &Document, id: NodeId, role: Role, tag: &str, text: &str) -> String {
    if let Some(labelledby) = attr(doc, id, "aria-labelledby") {
        let mut parts = Vec::new();
        for target in labelledby.split_whitespace() {
            if let Some(target) = doc.get_element_by_id(doc.root(), target) {
                let part = collapsed(&doc.text_content(target));
                if !part.is_empty() {
                    parts.push(part);
                }
            }
        }
        if !parts.is_empty() {
            return parts.join(" ");
        }
    }
    if let Some(label) = attr(doc, id, "aria-label") {
        let label = collapsed(label);
        if !label.is_empty() {
            return label;
        }
    }
    if role == Role::Image {
        if let Some(alt) = attr(doc, id, "alt") {
            let alt = collapsed(alt);
            if !alt.is_empty() {
                return alt;
            }
        }
    }
    if matches!(role, Role::TextField | Role::ComboBox | Role::CheckBox | Role::RadioButton) {
        if let Some(label) = label_text(doc, id, tag) {
            return label;
        }
    }
    if !text.is_empty() {
        return text.to_string();
    }
    if let Some(title) = attr(doc, id, "title") {
        let title = collapsed(title);
        if !title.is_empty() {
            return title;
        }
    }
    String::new()
}

/// A form control's `<label>`: the `for=` one, or a label wrapping the control.
fn label_text(doc: &Document, id: NodeId, tag: &str) -> Option<String> {
    if let Some(own) = attr(doc, id, "id") {
        for candidate in doc.descendants(doc.root()) {
            if doc.node(candidate).tag() != Some("label") {
                continue;
            }
            if attr(doc, candidate, "for") == Some(own) {
                let text = collapsed(&doc.text_content(candidate));
                if !text.is_empty() {
                    return Some(text);
                }
            }
        }
    }
    let mut parent = doc.node(id).parent();
    while let Some(ancestor) = parent {
        if doc.node(ancestor).tag() == Some("label") {
            let text = collapsed(&doc.text_content(ancestor));
            if !text.is_empty() {
                return Some(text);
            }
            return None;
        }
        parent = doc.node(ancestor).parent();
    }
    // A text field with no label still tells the user what it wants.
    if tag == "input" || tag == "textarea" {
        if let Some(placeholder) = attr(doc, id, "placeholder") {
            let placeholder = collapsed(placeholder);
            if !placeholder.is_empty() {
                return Some(placeholder);
            }
        }
    }
    None
}

fn value_for(doc: &Document, id: NodeId, tag: &str, input_type: Option<&str>) -> Option<String> {
    match tag {
        "input" => {
            if matches!(input_type, Some("checkbox") | Some("radio") | Some("hidden")) {
                return None;
            }
            let value = attr(doc, id, "value").unwrap_or("");
            if value.is_empty() && input_type != Some("submit") {
                None
            } else {
                Some(value.to_string())
            }
        }
        "textarea" => Some(doc.text_content(id)),
        "select" => Some(collapsed(&doc.text_content(id))),
        "progress" | "meter" => attr(doc, id, "value").map(|v| v.trim().to_string()),
        _ => None,
    }
}

fn states_for(doc: &Document, id: NodeId, tag: &str) -> States {
    let boolean = |name: &str| {
        attr(doc, id, name)
            .map(|v| !v.trim().is_empty() && v.trim() != "false")
            .unwrap_or(false)
    };
    let tri = |name: &str| {
        attr(doc, id, name).map(|v| match v.trim() {
            "mixed" => true,
            "true" | "" => true,
            _ => false,
        })
    };
    States {
        disabled: boolean("disabled")
            || attr(doc, id, "aria-disabled").map(|v| v.trim() == "true").unwrap_or(false),
        required: boolean("required")
            || attr(doc, id, "aria-required").map(|v| v.trim() == "true").unwrap_or(false),
        invalid: attr(doc, id, "aria-invalid")
            .map(|v| v.trim() == "true")
            .unwrap_or(false),
        // A checkbox that carries `checked` is checked; one without it says
        // nothing at all, which is not the same as unchecked.
        checked: tri("aria-checked")
            .or_else(|| (tag == "input" && boolean("checked")).then_some(true)),
        expanded: tri("aria-expanded"),
        pressed: tri("aria-pressed"),
        selected: tri("aria-selected"),
    }
}
