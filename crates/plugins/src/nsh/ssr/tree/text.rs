use std::fmt::Write;

use kxed_utils::text::escape_html_text;
use nsh_core::{css_font_families, AttributedText, ResolvedTextStyle, ATTACHMENT_CHAR};

use super::html::{address, attr};

pub(super) fn font(style: &ResolvedTextStyle) -> String {
    let mut css = format!(
        "color:#{:08x};font-size:{}px;font-weight:{};line-height:{}px;",
        style.color.0,
        style.font_size.0,
        style.font_weight,
        style.approx_line_height().0,
    );
    if let Some(font) = style.font_family {
        let family = css_font_families(&font.name());
        let _ = write!(css, "font-family:{family};");
    }
    if style.italic {
        css.push_str("font-style:italic;");
    }
    if style.letter_spacing.0 != 0.0 {
        let _ = write!(css, "letter-spacing:{}px;", style.letter_spacing.0);
    }
    match (style.decoration.underline, style.decoration.line_through) {
        (true, true) => css.push_str("text-decoration:underline line-through;"),
        (true, false) => css.push_str("text-decoration:underline;"),
        (false, true) => css.push_str("text-decoration:line-through;"),
        _ => {}
    }
    if let Some(bg) = style.background {
        let _ = write!(css, "background-color:#{:08x};", bg.color.0);
    }
    if style.hidden {
        css.push_str("visibility:hidden;");
    }
    css
}

pub(super) fn runs(out: &mut String, text: &AttributedText, allow_links: bool) {
    // nsh 的样式和链接端点均为 UTF-16 下标。两者可能在不同位置切分。
    let units: Vec<u16> = text.text.encode_utf16().collect();
    let mut cuts = vec![0, units.len() as u32];
    cuts.extend(text.spans.iter().flat_map(|s| [s.start, s.end]));
    if allow_links {
        cuts.extend(text.links.iter().flat_map(|link| [link.start, link.end]));
    }
    cuts.sort_unstable();
    cuts.dedup();
    for pair in cuts.windows(2) {
        let start = pair[0];
        let Some(slice) = units.get(start as usize..pair[1] as usize) else {
            continue;
        };
        let piece = if slice.contains(&(ATTACHMENT_CHAR as u16)) {
            text.copied_text(start..pair[1])
        } else {
            String::from_utf16_lossy(slice)
        };
        let href = if allow_links {
            text.links
                .iter()
                .enumerate()
                .filter(|(_, link)| link.start <= start && start < link.end)
                .min_by_key(|(_, link)| link.end - link.start)
                .and_then(|(idx, _)| text.link_href(idx))
                .filter(|value| !value.trim_start().starts_with('#'))
                .and_then(|value| address(value, true))
        } else {
            None
        };
        out.push_str("<span class=\"nsh-run\"");
        if let Some(span) = text.span_at(start) {
            attr(out, "style", &font(&span.style));
        }
        out.push('>');
        if let Some(value) = href.as_deref() {
            out.push_str("<a");
            attr(out, "href", value);
            out.push('>');
        }
        out.push_str(&escape_html_text(&piece));
        if href.is_some() {
            out.push_str("</a>");
        }
        out.push_str("</span>");
    }
}
