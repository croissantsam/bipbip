//! Serializing an inline `<svg>` element back to markup so it can be painted
//! as an image.

/// SVG 1.1's mixed-case attribute names, keyed by the lowercased form the HTML
/// tokenizer produces, sorted by that key (the lookup binary-searches it).
///
/// This table is the single source of truth: the tests iterate it and assert
/// every key is lowercase, sorted and lowercases back to itself, so a typo or
/// an out-of-order entry fails a test instead of silently staying lowercase.
const SVG_ATTRIBUTE_NAMES: &[(&str, &str)] = &[
    ("attributename", "attributeName"),
    ("attributetype", "attributeType"),
    ("basefrequency", "baseFrequency"),
    ("baseprofile", "baseProfile"),
    ("calcmode", "calcMode"),
    ("clippathunits", "clipPathUnits"),
    ("contentscripttype", "contentScriptType"),
    ("contentstyletype", "contentStyleType"),
    ("diffuseconstant", "diffuseConstant"),
    ("edgemode", "edgeMode"),
    ("filterres", "filterRes"),
    ("filterunits", "filterUnits"),
    ("glyphref", "glyphRef"),
    ("gradienttransform", "gradientTransform"),
    ("gradientunits", "gradientUnits"),
    ("kernelmatrix", "kernelMatrix"),
    ("kernelunitlength", "kernelUnitLength"),
    ("keypoints", "keyPoints"),
    ("keysplines", "keySplines"),
    ("keytimes", "keyTimes"),
    ("lengthadjust", "lengthAdjust"),
    ("limitingconeangle", "limitingConeAngle"),
    ("markerheight", "markerHeight"),
    ("markerunits", "markerUnits"),
    ("markerwidth", "markerWidth"),
    ("maskcontentunits", "maskContentUnits"),
    ("maskunits", "maskUnits"),
    ("numoctaves", "numOctaves"),
    ("pathlength", "pathLength"),
    ("patterncontentunits", "patternContentUnits"),
    ("patterntransform", "patternTransform"),
    ("patternunits", "patternUnits"),
    ("pointsatx", "pointsAtX"),
    ("pointsaty", "pointsAtY"),
    ("pointsatz", "pointsAtZ"),
    ("preservealpha", "preserveAlpha"),
    ("preserveaspectratio", "preserveAspectRatio"),
    ("primitiveunits", "primitiveUnits"),
    ("refx", "refX"),
    ("refy", "refY"),
    ("repeatcount", "repeatCount"),
    ("repeatdur", "repeatDur"),
    ("requiredextensions", "requiredExtensions"),
    ("requiredfeatures", "requiredFeatures"),
    ("specularconstant", "specularConstant"),
    ("specularexponent", "specularExponent"),
    ("spreadmethod", "spreadMethod"),
    ("startoffset", "startOffset"),
    ("stddeviation", "stdDeviation"),
    ("stitchtiles", "stitchTiles"),
    ("surfacescale", "surfaceScale"),
    ("systemlanguage", "systemLanguage"),
    ("tablevalues", "tableValues"),
    ("targetx", "targetX"),
    ("targety", "targetY"),
    ("textlength", "textLength"),
    ("viewbox", "viewBox"),
    ("viewtarget", "viewTarget"),
    ("xchannelselector", "xChannelSelector"),
    ("ychannelselector", "yChannelSelector"),
    ("zoomandpan", "zoomAndPan"),
];

/// The HTML tokenizer lowercases attribute names, but SVG's own parser expects
/// camel case for these, so a serialized copy restores it.
fn svg_attr_name(name: &str) -> &str {
    match SVG_ATTRIBUTE_NAMES.binary_search_by(|(lower, _)| (*lower).cmp(name)) {
        Ok(i) => SVG_ATTRIBUTE_NAMES[i].1,
        Err(_) => name,
    }
}

/// SVG 1.1's mixed-case element names, keyed and sorted like
/// [`SVG_ATTRIBUTE_NAMES`].
const SVG_ELEMENT_NAMES: &[(&str, &str)] = &[
    ("altglyph", "altGlyph"),
    ("altglyphdef", "altGlyphDef"),
    ("altglyphitem", "altGlyphItem"),
    ("animatecolor", "animateColor"),
    ("animatemotion", "animateMotion"),
    ("animatetransform", "animateTransform"),
    ("clippath", "clipPath"),
    ("colorprofile", "colorProfile"),
    ("feblend", "feBlend"),
    ("fecolormatrix", "feColorMatrix"),
    ("fecomponenttransfer", "feComponentTransfer"),
    ("fecomposite", "feComposite"),
    ("feconvolvematrix", "feConvolveMatrix"),
    ("fediffuselighting", "feDiffuseLighting"),
    ("fedisplacementmap", "feDisplacementMap"),
    ("fedistantlight", "feDistantLight"),
    ("feflood", "feFlood"),
    ("fefunca", "feFuncA"),
    ("fefuncb", "feFuncB"),
    ("fefuncg", "feFuncG"),
    ("fefuncr", "feFuncR"),
    ("fegaussianblur", "feGaussianBlur"),
    ("feimage", "feImage"),
    ("femerge", "feMerge"),
    ("femergenode", "feMergeNode"),
    ("femorphology", "feMorphology"),
    ("feoffset", "feOffset"),
    ("fepointlight", "fePointLight"),
    ("fespecularlighting", "feSpecularLighting"),
    ("fespotlight", "feSpotLight"),
    ("fetile", "feTile"),
    ("feturbulence", "feTurbulence"),
    ("foreignobject", "foreignObject"),
    ("glyphref", "glyphRef"),
    ("lineargradient", "linearGradient"),
    ("radialgradient", "radialGradient"),
    ("textpath", "textPath"),
];

/// The HTML tokenizer lowercases element names too, and the SVG parser is case
/// sensitive about the mixed-case ones.
fn svg_element_name(name: &str) -> &str {
    match SVG_ELEMENT_NAMES.binary_search_by(|(lower, _)| (*lower).cmp(name)) {
        Ok(i) => SVG_ELEMENT_NAMES[i].1,
        Err(_) => name,
    }
}

/// Whether an attribute can be written back as XML. `xlink:href` is SVG 1.1's
/// spelling of `href` and the serialized root declares that namespace; the `xml`
/// prefix is predefined. Any other prefix (`inkscape:label`, …) has no
/// declaration, and an undeclared prefix makes the whole document ill-formed, so
/// such an attribute is dropped — the SVG parser would ignore it anyway.
fn svg_attr_is_serializable(name: &str) -> bool {
    match name.split_once(':') {
        Some((prefix, _)) => prefix == "xlink" || prefix.eq_ignore_ascii_case("xml"),
        None => true,
    }
}

/// `currentColor` cannot be resolved by the SVG parser, so a serialized copy
/// substitutes the theme's neutral grey; otherwise the shape falls back to
/// black on a dark background.
fn svg_paint_value<'a>(name: &str, value: &'a str) -> std::borrow::Cow<'a, str> {
    if (name == "fill" || name == "stroke") && value.contains("currentColor") {
        std::borrow::Cow::Owned(value.replace("currentColor", "#5f6368"))
    } else {
        std::borrow::Cow::Borrowed(value)
    }
}

/// Escape a decoded attribute value for XML.
///
/// The tokenizer decodes `&amp;`/`&quot;` into a bare `&`/`"`, but the
/// serialized copy is re-parsed as XML, where a raw `&` or a quote inside a
/// double-quoted value makes the whole document ill-formed: the image then
/// fails to decode and nothing paints at all.
fn escape_attr_into(value: &str, out: &mut String) {
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
}

/// Escape decoded text content for XML (a `"` needs no escape outside an
/// attribute value).
fn escape_text_into(text: &str, out: &mut String) {
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
}

/// Serialize an inline `<svg>` for the SVG parser, supplying the `xmlns` an
/// inline SVG in HTML does not carry.
pub(super) fn serialize_svg(d: &swiftforge_dom::Document, id: swiftforge_dom::NodeId) -> String {
    serialize_element(d, id, true)
}

/// Point every inline `<svg>` box at the pixels cached for its current markup.
///
/// The cache key is a hash of the serialized markup, so a key already present
/// holds exactly the pixels this frame needs. Decoding on every frame was 3.9 ms
/// of a 4.2 ms layout stage on a page of inline icons, while the layout engine
/// itself took 0.3 ms: the decode, not the layout, was the cost.
///
/// A markup change mints a new key and decodes it once; the old key stays in the
/// cache for the frames that use it again.
pub(super) fn refresh_inline_svgs(
    d: &swiftforge_dom::Document,
    root: &mut swiftforge_layout::LayoutBox,
) {
    for id in d.descendants(d.root()) {
        if d.node(id).tag() != Some("svg") {
            continue;
        }
        let xml = serialize_svg(d, id);
        let key = super::images::inline_svg_key(&xml);
        let cached = swiftforge_render::image_cache()
            .lock()
            .map(|c| c.contains_key(&key))
            .unwrap_or(false);
        if !cached {
            let _ = swiftforge_render::cache_image(&key, xml.as_bytes());
        }
        super::images::retarget_image_src(root, id, &key);
    }
}

fn serialize_node(d: &swiftforge_dom::Document, id: swiftforge_dom::NodeId) -> String {
    let n = d.node(id);
    match n.kind() {
        swiftforge_dom::NodeKind::Text => {
            let mut out = String::new();
            escape_text_into(n.text().unwrap_or(""), &mut out);
            out
        }
        swiftforge_dom::NodeKind::Comment => String::new(),
        _ => serialize_element(d, id, false),
    }
}

fn serialize_element(
    d: &swiftforge_dom::Document,
    id: swiftforge_dom::NodeId,
    root: bool,
) -> String {
    let n = d.node(id);
    let tag = match n.tag() {
        Some(tag) => tag,
        None => return String::new(),
    };
    let name = svg_element_name(tag);
    let mut out = String::new();
    out.push('<');
    out.push_str(name);
    // An inline `<svg>` in HTML carries no declaration of its own; the SVG
    // parser needs the default namespace to read the document at all and the
    // `xlink` one for an `xlink:href` in the source, which is an undeclared
    // prefix in XML and would make the whole document ill-formed.
    if root
        && !n
            .attributes()
            .iter()
            .any(|(k, _)| k.eq_ignore_ascii_case("xmlns"))
    {
        out.push_str(" xmlns=\"http://www.w3.org/2000/svg\"");
    }
    if root
        && !n
            .attributes()
            .iter()
            .any(|(k, _)| k.eq_ignore_ascii_case("xmlns:xlink"))
    {
        out.push_str(" xmlns:xlink=\"http://www.w3.org/1999/xlink\"");
    }
    for (k, v) in n.attributes().iter() {
        if !svg_attr_is_serializable(k) {
            continue;
        }
        out.push(' ');
        out.push_str(svg_attr_name(k));
        out.push_str("=\"");
        escape_attr_into(&svg_paint_value(k, v), &mut out);
        out.push('"');
    }
    out.push('>');
    for &c in n.children() {
        out.push_str(&serialize_node(d, c));
    }
    out.push_str("</");
    out.push_str(name);
    out.push('>');
    out
}

#[cfg(test)]
mod svg_names {
    use super::{svg_attr_name, svg_element_name, SVG_ATTRIBUTE_NAMES, SVG_ELEMENT_NAMES};

    /// Keys the SVG parser needs restored. These are written lowercased only, so
    /// the test cannot drift from the camel-case spelling in the table: it fails
    /// if a name is dropped, not if a name is misspelled here.
    const REQUIRED_ELEMENTS: &[&str] = &[
        "altglyph",
        "animatetransform",
        "clippath",
        "fecolormatrix",
        "fecomponenttransfer",
        "fediffuselighting",
        "fegaussianblur",
        "femergenode",
        "fespecularlighting",
        "fespotlight",
        "fefunca",
        "foreignobject",
        "lineargradient",
        "radialgradient",
        "textpath",
    ];
    const REQUIRED_ATTRIBUTES: &[&str] = &[
        "basefrequency",
        "gradienttransform",
        "gradientunits",
        "markerwidth",
        "patterntransform",
        "patternunits",
        "preserveaspectratio",
        "refx",
        "spreadmethod",
        "startoffset",
        "stddeviation",
        "textlength",
        "viewbox",
        "zoomandpan",
    ];

    /// Properties of a table rather than its contents, so adding or renaming an
    /// entry needs no test edit and a broken entry cannot pass silently.
    #[test]
    fn the_svg_name_tables_are_sorted_and_round_trip() {
        for (table, lookup) in [
            (SVG_ELEMENT_NAMES, svg_element_name as fn(&str) -> &str),
            (SVG_ATTRIBUTE_NAMES, svg_attr_name as fn(&str) -> &str),
        ] {
            for pair in table.windows(2) {
                assert!(
                    pair[0].0 < pair[1].0,
                    "{:?} is out of order after {:?}: the lookup binary-searches this table",
                    pair[1].0,
                    pair[0].0
                );
            }
            for &(lower, camel) in table {
                assert_eq!(
                    lower,
                    lower.to_ascii_lowercase(),
                    "{lower} is not a lowercased key"
                );
                assert_ne!(camel, lower, "{camel} has nothing to restore");
                assert_eq!(
                    camel.to_ascii_lowercase(),
                    lower,
                    "{camel} lowercases to something other than its key"
                );
                assert_eq!(lookup(lower), camel, "the lookup does not find {camel}");
            }
            let mut names: Vec<&str> = table.iter().map(|&(_, camel)| camel).collect();
            names.sort_unstable();
            names.dedup();
            assert_eq!(names.len(), table.len(), "two keys restore the same name");
        }
    }

    /// A subset check on the tables: dropping one of these entries fails here,
    /// and nothing here duplicates the camel-case spelling.
    #[test]
    fn the_svg_names_the_parser_needs_are_restored() {
        for key in REQUIRED_ELEMENTS {
            assert_ne!(
                svg_element_name(key),
                *key,
                "the element {key} is not restored and decodes as an unknown element"
            );
        }
        for key in REQUIRED_ATTRIBUTES {
            assert_ne!(
                svg_attr_name(key),
                *key,
                "the attribute {key} is not restored and is ignored by the parser"
            );
        }
    }

    #[test]
    fn already_lowercase_svg_names_pass_through() {
        assert_eq!(svg_element_name("rect"), "rect");
        assert_eq!(svg_element_name("defs"), "defs");
        assert_eq!(svg_attr_name("fill"), "fill");
        assert_eq!(svg_attr_name("transform"), "transform");
    }
}
