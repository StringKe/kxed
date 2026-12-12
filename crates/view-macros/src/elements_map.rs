use std::collections::HashSet;

use proc_macro2::{Ident, Span};

/// Standard HTML5 void elements that never have closing tags.
pub fn html_void_elements() -> HashSet<&'static str> {
    [
        "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param",
        "source", "track", "wbr",
    ]
    .into_iter()
    .collect()
}

/// Returns true if `name` is an HTML5 boolean attribute (presence = true, absence = false).
pub fn is_boolean_html_attr(name: &str) -> bool {
    matches!(
        name,
        "allowfullscreen"
            | "async"
            | "autofocus"
            | "autoplay"
            | "checked"
            | "controls"
            | "default"
            | "defer"
            | "disabled"
            | "formnovalidate"
            | "hidden"
            | "inert"
            | "ismap"
            | "itemscope"
            | "loop"
            | "multiple"
            | "muted"
            | "nomodule"
            | "novalidate"
            | "open"
            | "playsinline"
            | "readonly"
            | "required"
            | "reversed"
            | "selected"
    )
}

/// Returns true if `name` bypasses strict HTML5 standard attribute checking
/// (custom data/ARIA/Alpine/HTMX/reactive event attributes).
pub fn is_escape_hatch_attr(name: &str) -> bool {
    name.starts_with("data-")
        || name.starts_with("aria-")
        || name.starts_with("x-")
        || name.starts_with("hx-")
        || name.starts_with("on:")
        || name.starts_with('@')
        || name.starts_with(':')
        || name.starts_with("xmlns:")
}

/// Returns true if `name` is a URL-bearing attribute where `javascript:` / `vbscript:` must be rejected.
pub fn is_url_attr(name: &str) -> bool {
    matches!(name, "href" | "src" | "action" | "formaction" | "poster")
}

/// Basic compile-time check for dangerous static URLs (`javascript:`, `vbscript:`).
pub fn is_safe_static_url(url: &str) -> bool {
    let trimmed = url.trim().to_ascii_lowercase();
    !trimmed.starts_with("javascript:") && !trimmed.starts_with("vbscript:")
}

/// Returns true if `tag` is an HTML5 RCDATA/RawText or browser-opaque container
/// (`<title>`, `<textarea>`, `<style>`, `<script>`, `<noscript>`, `<iframe>`, `<noembed>`, `<noframes>`, `<xmp>`)
/// whose inner content cannot host live hydration anchors.
pub fn is_rcdata_or_raw_text_element(tag: &str) -> bool {
    matches!(
        tag.to_ascii_lowercase().as_str(),
        "title"
            | "textarea"
            | "style"
            | "script"
            | "noscript"
            | "iframe"
            | "noembed"
            | "noframes"
            | "xmp"
    )
}

/// Converts a standard HTML/SVG attribute name into the Rust method identifier on `kxed_view_core::elements::*`.
/// Returns `None` for hyphenated/namespaced attributes that are not checked via method stubs.
pub fn attr_to_check_ident(name: &str, span: Span) -> Option<Ident> {
    if name.contains('-') || name.contains(':') || name.contains('.') {
        return None;
    }
    let lowered = name.to_ascii_lowercase();
    let raw_kw = match lowered.as_str() {
        "type" => Some("type"),
        "for" => Some("for"),
        "async" => Some("async"),
        "loop" => Some("loop"),
        "as" => Some("as"),
        "in" => Some("in"),
        _ => None,
    };
    if let Some(kw) = raw_kw {
        Some(Ident::new_raw(kw, span))
    } else {
        Some(Ident::new(&lowered, span))
    }
}

/// Maps an HTML5 or SVG tag name to its marker struct name in `kxed_view_core::elements`.
pub fn html_element_struct(tag: &str) -> Option<&'static str> {
    Some(match tag {
        "html" => "Html",
        "head" => "Head",
        "body" => "Body",
        "meta" => "Meta",
        "link" => "Link",
        "script" => "Script",
        "noscript" => "Noscript",
        "style" => "Style",
        "title" => "Title",
        "base" => "Base",
        "div" => "Div",
        "span" => "Span",
        "p" => "P",
        "h1" => "H1",
        "h2" => "H2",
        "h3" => "H3",
        "h4" => "H4",
        "h5" => "H5",
        "h6" => "H6",
        "hgroup" => "Hgroup",
        "address" => "Address",
        "header" => "Header",
        "footer" => "Footer",
        "main" => "Main",
        "nav" => "Nav",
        "section" => "Section",
        "article" => "Article",
        "aside" => "Aside",
        "search" => "Search",
        "ul" => "Ul",
        "ol" => "Ol",
        "menu" => "Menu",
        "li" => "Li",
        "dl" => "Dl",
        "dt" => "Dt",
        "dd" => "Dd",
        "table" => "Table",
        "thead" => "Thead",
        "tbody" => "Tbody",
        "tfoot" => "Tfoot",
        "tr" => "Tr",
        "th" => "Th",
        "td" => "Td",
        "caption" => "Caption",
        "colgroup" => "Colgroup",
        "col" => "Col",
        "form" => "Form",
        "input" => "Input",
        "textarea" => "Textarea",
        "select" => "Select",
        "option" => "OptionEl",
        "optgroup" => "Optgroup",
        "button" => "Button",
        "label" => "Label",
        "fieldset" => "Fieldset",
        "legend" => "Legend",
        "datalist" => "Datalist",
        "output" => "Output",
        "progress" => "Progress",
        "meter" => "Meter",
        "a" => "A",
        "img" => "Img",
        "picture" => "Picture",
        "source" => "Source",
        "figure" => "Figure",
        "figcaption" => "Figcaption",
        "br" => "Br",
        "wbr" => "Wbr",
        "hr" => "Hr",
        "pre" => "Pre",
        "code" => "Code",
        "var" => "Var",
        "samp" => "Samp",
        "kbd" => "Kbd",
        "strong" => "Strong",
        "em" => "Em",
        "small" => "Small",
        "b" => "B",
        "i" => "I",
        "u" => "U",
        "s" => "S",
        "cite" => "Cite",
        "q" => "Q",
        "dfn" => "Dfn",
        "ruby" => "Ruby",
        "rt" => "Rt",
        "rp" => "Rp",
        "data" => "Data",
        "mark" => "Mark",
        "bdi" => "Bdi",
        "bdo" => "Bdo",
        "sub" => "Sub",
        "sup" => "Sup",
        "abbr" => "Abbr",
        "time" => "Time",
        "ins" => "Ins",
        "del" => "Del",
        "blockquote" => "Blockquote",
        "dialog" => "Dialog",
        "details" => "Details",
        "summary" => "Summary",
        "template" => "Template",
        "slot" => "Slot",
        "canvas" => "Canvas",
        "iframe" => "Iframe",
        "embed" => "Embed",
        "object" => "Object",
        "video" => "Video",
        "audio" => "Audio",
        "track" => "Track",
        "map" => "Map",
        "area" => "Area",
        "svg" => "Svg",
        "path" => "Path",
        "circle" => "Circle",
        "ellipse" => "Ellipse",
        "rect" => "Rect",
        "line" => "Line",
        "polyline" => "Polyline",
        "polygon" => "Polygon",
        "g" => "G",
        "defs" => "Defs",
        "linearGradient" | "lineargradient" => "LinearGradient",
        "radialGradient" | "radialgradient" => "RadialGradient",
        "stop" => "Stop",
        "clipPath" | "clippath" => "ClipPath",
        "mask" => "Mask",
        "use" => "Use",
        "symbol" => "Symbol",
        "text" => "Text",
        "tspan" => "Tspan",
        "foreignObject" | "foreignobject" => "ForeignObject",
        "desc" => "Desc",
        "image" => "Image",
        "pattern" => "Pattern",
        "marker" => "Marker",
        "filter" => "Filter",
        _ => return None,
    })
}
