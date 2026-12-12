//! HTML 水合锚点扫描器：按浏览器 `KxedViewPatcher` 槽位语义顺序产出文本槽位、嵌套子树、`data-kx-s` 元素槽位与顶层块事件。

use super::attrs::parse_data_kx_s_slots;
use super::html::{find_matching_text_end, find_tag_end, raw_text_close_tag, skip_raw_text_body};

#[derive(Default)]
pub(super) struct ScanState {
    pub(super) auto_slot: u32,
    pub(super) template_depth: u32,
    pub(super) svg_depth: u32,
    pending_raw_close: Option<&'static str>,
}

pub(super) enum ScanEvent<'a> {
    TextSlot {
        static_end: usize,
        slot_id: u32,
        content: &'a str,
        next_pos: usize,
        in_template: bool,
    },
    EmbeddedSubtree {
        static_end: usize,
        slot_id: u32,
        raw_span: &'a str,
        next_pos: usize,
    },
    Block {
        static_end: usize,
        block_id: Option<u32>,
        raw_id: &'a str,
        inner: &'a str,
        next_pos: usize,
        in_template: bool,
        in_svg: bool,
    },
    ElementSlot {
        static_end: usize,
        slot_ids: Vec<u32>,
        tag_open: &'a str,
        next_pos: usize,
        in_template: bool,
    },
    End,
    Abort,
}

fn advance_auto_slot(auto_slot: &mut u32, id: u32) -> bool {
    if id >= *auto_slot {
        let Some(next) = id.checked_add(1) else {
            return false;
        };
        *auto_slot = next;
    }
    true
}

pub(super) fn next_scan_event<'a>(
    html: &'a str,
    from: usize,
    state: &mut ScanState,
) -> ScanEvent<'a> {
    let bytes = html.as_bytes();
    let mut cursor = from;
    if let Some(close_needle) = state.pending_raw_close.take() {
        let Some(after_raw) = skip_raw_text_body(html, cursor, close_needle) else {
            return ScanEvent::Abort;
        };
        cursor = after_raw;
    }

    while cursor < bytes.len() {
        let Some(rel) = html[cursor..].find('<') else {
            break;
        };
        let pos = cursor + rel;
        let rest = &html[pos..];

        if let Some(after_open) = rest.strip_prefix("<!--kx:t") {
            let (slot_id, raw_id, after_marker): (u32, &str, usize) =
                if after_open.starts_with("-->") {
                    let id = state.auto_slot;
                    if !advance_auto_slot(&mut state.auto_slot, id) {
                        return ScanEvent::Abort;
                    }
                    (id, "", pos + "<!--kx:t-->".len())
                } else if let Some(with_colon) = after_open.strip_prefix(':') {
                    let Some(end_rel) = with_colon.find("-->") else {
                        return ScanEvent::Abort;
                    };
                    let raw_id = &with_colon[..end_rel];
                    let Ok(id) = raw_id.parse::<u32>() else {
                        return ScanEvent::Abort;
                    };
                    if !advance_auto_slot(&mut state.auto_slot, id) {
                        return ScanEvent::Abort;
                    }
                    (id, raw_id, pos + "<!--kx:t:".len() + end_rel + "-->".len())
                } else {
                    let Some(comment_end) = rest.find("-->") else {
                        return ScanEvent::Abort;
                    };
                    cursor = pos + comment_end + 3;
                    continue;
                };

            let Some((close_pos, next_pos)) = find_matching_text_end(html, after_marker, raw_id)
            else {
                return ScanEvent::Abort;
            };
            let content = &html[after_marker..close_pos];
            if content.contains('<') {
                return ScanEvent::EmbeddedSubtree {
                    static_end: pos,
                    slot_id,
                    raw_span: &html[pos..next_pos],
                    next_pos,
                };
            }
            return ScanEvent::TextSlot {
                static_end: pos,
                slot_id,
                content,
                next_pos,
                in_template: state.template_depth > 0,
            };
        }

        if let Some(after_block) = rest.strip_prefix("<!--kx:b:") {
            let Some(end_rel) = after_block.find("-->") else {
                return ScanEvent::Abort;
            };
            let raw_id = &after_block[..end_rel];
            let block_id = raw_id.parse::<u32>().ok();
            if let Some(bid) = block_id {
                if !advance_auto_slot(&mut state.auto_slot, bid) {
                    return ScanEvent::Abort;
                }
            }
            let open_tag = format!("<!--kx:b:{raw_id}-->");
            let close_tag = format!("<!--/kx:b:{raw_id}-->");
            let inner_start = pos + open_tag.len();
            let mut depth = 1usize;
            let mut scan = inner_start;
            let mut inner_end = inner_start;
            while scan < bytes.len() {
                let next_open = html[scan..].find(&open_tag).map(|i| scan + i);
                let next_close = html[scan..].find(&close_tag).map(|i| scan + i);
                match (next_open, next_close) {
                    (Some(o), Some(c)) if o < c => {
                        depth += 1;
                        scan = o + open_tag.len();
                    }
                    (_, Some(c)) => {
                        depth -= 1;
                        inner_end = c;
                        scan = c + close_tag.len();
                        if depth == 0 {
                            break;
                        }
                    }
                    _ => return ScanEvent::Abort,
                }
            }
            if depth != 0 {
                return ScanEvent::Abort;
            }
            return ScanEvent::Block {
                static_end: pos,
                block_id,
                raw_id,
                inner: &html[inner_start..inner_end],
                next_pos: scan,
                in_template: state.template_depth > 0,
                in_svg: state.svg_depth > 0,
            };
        }

        if rest.starts_with("<!--/kx:b:")
            || rest.starts_with("<!--kx:k:")
            || rest.starts_with("<!--/kx:k:")
        {
            return ScanEvent::Abort;
        }

        if rest.starts_with("<!--") {
            let Some(comment_end) = rest.find("-->") else {
                return ScanEvent::Abort;
            };
            cursor = pos + comment_end + 3;
            continue;
        }

        if rest.starts_with("</") {
            let Some(gt) = find_tag_end(rest) else {
                return ScanEvent::Abort;
            };
            let tag_lower = rest[2..gt].trim().to_ascii_lowercase();
            if tag_lower == "template" {
                state.template_depth = state.template_depth.saturating_sub(1);
            } else if tag_lower == "svg" {
                state.svg_depth = state.svg_depth.saturating_sub(1);
            }
            cursor = pos + gt + 1;
            continue;
        }

        if bytes.get(pos + 1).is_some_and(|b| b.is_ascii_alphabetic()) {
            let mut tag_end = pos + 1;
            while tag_end < bytes.len() && bytes[tag_end].is_ascii_alphanumeric() {
                tag_end += 1;
            }
            let Some(open_gt) = find_tag_end(rest) else {
                return ScanEvent::Abort;
            };
            let tag_open = &rest[..=open_gt];
            let tag_lower = html[pos + 1..tag_end].to_ascii_lowercase();
            let self_closing = tag_open[..open_gt].trim_end().ends_with('/');
            if !self_closing {
                if tag_lower == "template" {
                    state.template_depth = state.template_depth.saturating_add(1);
                } else if tag_lower == "svg" {
                    state.svg_depth = state.svg_depth.saturating_add(1);
                }
            }
            if tag_open.contains("data-kx-s=") {
                let Some(slot_ids) = parse_data_kx_s_slots(tag_open) else {
                    return ScanEvent::Abort;
                };
                for &id in &slot_ids {
                    if !advance_auto_slot(&mut state.auto_slot, id) {
                        return ScanEvent::Abort;
                    }
                }
                state.pending_raw_close = raw_text_close_tag(&tag_lower);
                return ScanEvent::ElementSlot {
                    static_end: pos,
                    slot_ids,
                    tag_open,
                    next_pos: pos + open_gt + 1,
                    in_template: state.template_depth > 0,
                };
            }
            if let Some(close_needle) = raw_text_close_tag(&tag_lower) {
                let Some(after_raw) = skip_raw_text_body(html, pos + open_gt + 1, close_needle)
                else {
                    return ScanEvent::Abort;
                };
                cursor = after_raw;
                continue;
            }
            cursor = pos + open_gt + 1;
            continue;
        }

        cursor = pos + 1;
    }

    ScanEvent::End
}
