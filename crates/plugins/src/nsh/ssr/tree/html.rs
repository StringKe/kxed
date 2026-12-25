use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fmt::Write;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use kxed_utils::text::{escape_html_attr, escape_html_text};
use nsh_core::{
    AccessibilityRole, AutoFill, InputConfig, KeyboardType, MAX_TREE_DEPTH, NodeId, ROOT_ID,
    ResizeMode, ViewKind, element::PropEnum,
};
use serde_json::Value;

use super::{Document, Node, layout, text};

enum Visit {
    Open(NodeId, bool, Option<usize>),
    Close(&'static str, bool),
}

fn enqueue(pending: &mut Vec<Visit>, parent: &Node, children: &[NodeId], in_link: bool) {
    // DOM 保留阅读顺序，水合时按 zIndex 产生的绘制顺序认领匿名节点。
    let paint: HashMap<_, _> = if children == parent.children {
        HashMap::new()
    } else {
        parent
            .children
            .iter()
            .copied()
            .enumerate()
            .map(|(i, id)| (id, i))
            .collect()
    };
    pending.extend(
        children
            .iter()
            .rev()
            .map(|&id| Visit::Open(id, in_link, paint.get(&id).copied())),
    );
}

pub(super) fn render(doc: &Document, assets: &Value) -> Result<String, String> {
    let mut html = String::new();
    let mut pending = Vec::new();
    let mut seen = HashSet::new();
    let mut boundary_keys = HashSet::new();
    let mut depth = 0;
    let root = &doc.nodes[&ROOT_ID];
    enqueue(&mut pending, root, &doc.children(root), false);
    while let Some(step) = pending.pop() {
        match step {
            Visit::Open(id, in_link, paint_order) => {
                if !seen.insert(id) || depth >= MAX_TREE_DEPTH {
                    return Err(format!("nsh 节点 {id} 重复挂载或层级过深"));
                }
                let node = &doc.nodes[&id];
                if node.boundary().is_some() && !boundary_keys.insert(node.key()) {
                    return Err(format!("nsh 节点 {id} 使用了重复的渲染边界 id"));
                }
                let children = doc.children(node);
                let style = layout::style(doc, node, &children);
                let mut tag = element(node);
                // 块级子元素会提前闭合 p，嵌套的链接也会使浏览器重排节点。
                let paragraph = tag == "p" && !children.is_empty();
                if paragraph || (in_link && tag == "a") {
                    tag = "div";
                }
                let in_link = in_link || tag == "a";
                let attrs = Attributes {
                    tag,
                    paint_order,
                    paragraph,
                    rtl: doc.rtl && depth == 0,
                    in_link,
                };
                open(&mut html, node, &style, attrs, assets);
                pending.push(Visit::Close(tag, node.boundary().is_some()));
                enqueue(&mut pending, node, &children, in_link);
                depth += 1;
            }
            Visit::Close(tag, boundary) => {
                if boundary {
                    html.push_str("</div>");
                }
                let _ = write!(html, "</{tag}>");
                depth -= 1;
            }
        }
    }
    if html.is_empty() {
        return Err("nsh 服务端首屏没有可输出的节点".to_owned());
    }
    Ok(html)
}

fn kind_name(kind: ViewKind) -> &'static str {
    match kind {
        ViewKind::View => "view",
        ViewKind::Text => "text",
        ViewKind::Image => "image",
        ViewKind::Scroll => "scroll",
        ViewKind::Input => "input",
        ViewKind::Stack => "stack",
        ViewKind::Screen => "screen",
        ViewKind::Modal => "modal",
        ViewKind::HeaderItem => "header",
        ViewKind::InputAccessory => "accessory",
        ViewKind::Canvas => "canvas",
        ViewKind::WebView => "web",
        ViewKind::Native => "native",
        ViewKind::Video => "video",
    }
}

fn element(node: &Node) -> &'static str {
    let Some(props) = node.props.as_deref() else {
        return "div";
    };
    if !matches!(node.kind, ViewKind::View | ViewKind::Text) {
        return "div";
    }
    if let Some(tag) = props.web_element {
        return tag.js_name();
    }
    match props.accessibility.role {
        AccessibilityRole::Header => {
            let level = props.accessibility.level.unwrap_or(2).clamp(1, 6);
            ["h1", "h2", "h3", "h4", "h5", "h6"][level as usize - 1]
        }
        AccessibilityRole::Link if props.href.is_some() => "a",
        _ => "div",
    }
}

pub(super) fn attr(out: &mut String, name: &str, value: &str) {
    let _ = write!(out, " {name}=\"{}\"", escape_html_attr(value));
}

pub(super) fn address(raw: &str, link: bool) -> Option<Cow<'_, str>> {
    let value = raw.trim();
    if value.is_empty() || value.chars().any(char::is_control) {
        return None;
    }
    match url::Url::parse(value) {
        Ok(url) if matches!(url.scheme(), "http" | "https") => Some(value.into()),
        Ok(url) if link && matches!(url.scheme(), "mailto" | "tel") => Some(value.into()),
        // 打包页面没有 <base>，相对地址与 Player 一样从清单的站点根解析。
        Err(url::ParseError::RelativeUrlWithoutBase) if value.starts_with('/') => {
            Some(value.into())
        }
        Err(url::ParseError::RelativeUrlWithoutBase) => Some(format!("/{value}").into()),
        _ => None,
    }
}

struct Attributes {
    tag: &'static str,
    paint_order: Option<usize>,
    paragraph: bool,
    rtl: bool,
    in_link: bool,
}

fn open(out: &mut String, node: &Node, css: &layout::Styles, attrs: Attributes, assets: &Value) {
    let props = node.props.as_deref();
    let tag = attrs.tag;
    let label = props.and_then(|p| p.accessibility.label.as_deref());
    let _ = write!(out, "<{tag}");
    attr(out, "data-nsh-kind", kind_name(node.kind));
    if let Some(id) = node.key() {
        attr(out, "data-testid", id);
    }
    if let Some(index) = attrs.paint_order {
        attr(out, "data-nsh-order", &index.to_string());
    }
    if let Some(boundary) = node.boundary() {
        attr(out, "data-nsh-boundary", boundary);
    }
    if attrs.rtl {
        attr(out, "dir", "rtl");
    }
    if !css.outer.is_empty() {
        attr(out, "style", &css.outer);
    }
    if tag == "a" {
        if let Some(href) = props.and_then(|p| address(p.href.as_deref()?, true)) {
            attr(out, "href", &href);
        }
    } else if attrs.paragraph {
        attr(out, "role", "paragraph");
    } else if node.press || props.is_some_and(|p| p.accessibility.role == AccessibilityRole::Button)
    {
        attr(out, "role", "button");
    }
    if props.is_some_and(|p| p.accessibility.hidden) {
        attr(out, "aria-hidden", "true");
    }
    if let Some(label) = label.filter(|_| !matches!(node.kind, ViewKind::Input | ViewKind::Image)) {
        attr(out, "aria-label", label);
    }
    out.push('>');
    if node.boundary().is_some() {
        out.push_str("<div data-nsh-content");
        if !css.content.is_empty() {
            attr(out, "style", &css.content);
        }
        out.push('>');
    }
    match node.kind {
        ViewKind::Input => input(out, node, label),
        ViewKind::Image => image(out, node, label, assets),
        _ => {
            if let Some(runs) = &node.text {
                text::runs(out, runs, !attrs.in_link);
            }
        }
    }
}

fn input(out: &mut String, node: &Node, label: Option<&str>) {
    let default = InputConfig::default();
    let config = node.input.as_deref().unwrap_or(&default);
    let secret = config.secure
        || matches!(
            config.auto_fill,
            AutoFill::Password
                | AutoFill::NewPassword
                | AutoFill::OneTimeCode
                | AutoFill::CreditCardSecurityCode
                | AutoFill::CreditCardNumber
        );
    if config.multiline {
        out.push_str("<textarea");
    } else {
        out.push_str("<input");
        let kind = match config.keyboard {
            _ if config.secure => "password",
            KeyboardType::Email => "email",
            KeyboardType::Phone => "tel",
            KeyboardType::Url => "url",
            _ => "text",
        };
        attr(out, "type", kind);
        if !secret {
            attr(out, "value", &node.value);
        }
    }
    attr(out, "class", "nsh-field");
    if let Some(limit) = config.max_length {
        let value = if secret { "" } else { &node.value };
        let remaining = (limit as usize).saturating_sub(value.chars().count());
        let units = remaining
            .saturating_add(value.encode_utf16().count())
            .min(i32::MAX as usize);
        attr(out, "maxlength", &units.to_string());
    }
    let mut css = text::font(&config.style);
    layout::field(&mut css, node);
    attr(out, "style", &css);
    if let Some(label) = label {
        attr(out, "aria-label", label);
    }
    if !config.placeholder.is_empty() {
        attr(out, "placeholder", &config.placeholder);
    }
    if !config.editable {
        out.push_str(" readonly");
    }
    out.push('>');
    if config.multiline {
        if !secret {
            // HTML 解析器会吞掉 textarea 开始标签后的首个换行。
            if node.value.starts_with('\n') {
                out.push('\n');
            }
            out.push_str(&escape_html_text(&node.value));
        }
        out.push_str("</textarea>");
    }
}

fn image(out: &mut String, node: &Node, label: Option<&str>, assets: &Value) {
    out.push_str("<img class=\"nsh-fill\"");
    attr(out, "alt", label.unwrap_or(""));
    if let Some((source, resize)) = &node.image {
        let fit = match resize {
            ResizeMode::Cover => "cover",
            ResizeMode::Contain => "contain",
            ResizeMode::Stretch => "fill",
            ResizeMode::Center => "none",
            ResizeMode::ScaleDown => "scale-down",
        };
        let _ = write!(out, " style=\"object-fit:{fit}\"");
        if let Some(data) = &source.data {
            let mime = source
                .uri
                .strip_prefix("data:")
                .and_then(|s| s.split_once(';'))
                .map(|(mime, _)| mime)
                .filter(|mime| {
                    matches!(
                        *mime,
                        "image/png"
                            | "image/jpeg"
                            | "image/svg+xml"
                            | "image/avif"
                            | "image/webp"
                            | "image/gif"
                            | "image/bmp"
                    )
                })
                .unwrap_or("image/png");
            let _ = write!(out, " src=\"data:{mime};base64,");
            BASE64.encode_string(data.bytes(), out);
            out.push('"');
        } else {
            let uri = if let Some(path) = source.uri.strip_prefix("asset:/") {
                let path = path.trim_start_matches('/');
                assets.get(path).and_then(Value::as_str).unwrap_or(path)
            } else {
                &source.uri
            };
            if let Some(src) = address(uri, false) {
                attr(out, "src", &src);
            }
        }
    }
    out.push('>');
}
