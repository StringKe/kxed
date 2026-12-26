//! 零拷贝 HTML 元素树解析器，提取 `id` 与 `data-livecell-key`/`data-kx-key` 供区域增量 Diff 使用。

use super::super::html::html_unescape;
use std::collections::HashMap;

#[derive(Debug)]
pub(super) struct HtmlNode {
    pub(super) raw_start: usize,
    pub(super) raw_end: usize,
    pub(super) open_end: usize,
    pub(super) close_start: usize,
    pub(super) region_ref: Option<String>,
    pub(super) children: Vec<usize>,
}

pub(super) struct ParsedTree<'a> {
    pub(super) html: &'a str,
    pub(super) nodes: Vec<HtmlNode>,
    pub(super) root: usize,
    ref_counts: HashMap<String, usize>,
}

impl<'a> ParsedTree<'a> {
    pub(super) fn slice(&self, idx: usize) -> &'a str {
        let n = &self.nodes[idx];
        &self.html[n.raw_start..n.raw_end]
    }

    pub(super) fn open_tag(&self, idx: usize) -> &'a str {
        let n = &self.nodes[idx];
        &self.html[n.raw_start..n.open_end]
    }

    pub(super) fn unique_ref(&self, idx: usize) -> Option<&str> {
        let r = self.nodes[idx].region_ref.as_deref()?;
        (self.ref_counts.get(r).copied().unwrap_or(0) == 1).then_some(r)
    }
}

pub(super) fn parse_tree(html: &str) -> Option<ParsedTree<'_>> {
    let bytes = html.as_bytes();
    let len = bytes.len();
    let mut nodes: Vec<HtmlNode> = Vec::new();
    let mut stack: Vec<(usize, String)> = Vec::new();
    let mut ref_counts: HashMap<String, usize> = HashMap::new();
    let mut root: Option<usize> = None;
    let mut template_depth: usize = 0;
    let mut i = 0;

    while i < len {
        let Some(rel) = html[i..].find('<') else {
            break;
        };
        i += rel;
        if i + 1 >= len {
            return None;
        }
        if bytes[i..].starts_with(b"<!--") {
            let end = html[i + 4..].find("-->")?;
            i = i + 4 + end + 3;
            continue;
        }
        if bytes[i + 1] == b'!' || bytes[i + 1] == b'?' {
            let end = html[i + 2..].find('>')?;
            i = i + 2 + end + 1;
            continue;
        }
        if bytes[i + 1] == b'/' {
            let close_start = i;
            let end = html[i + 2..].find('>')?;
            let tag_name = html[i + 2..i + 2 + end].trim().to_ascii_lowercase();
            let close_end = i + 2 + end + 1;
            let (node_idx, expected_tag) = stack.pop()?;
            if expected_tag != tag_name {
                return None;
            }
            if expected_tag == "template" {
                template_depth = template_depth.saturating_sub(1);
            }
            nodes[node_idx].close_start = close_start;
            nodes[node_idx].raw_end = close_end;
            i = close_end;
            continue;
        }

        let raw_start = i;
        let name_start = i + 1;
        let mut name_end = name_start;
        while name_end < len
            && !bytes[name_end].is_ascii_whitespace()
            && bytes[name_end] != b'>'
            && bytes[name_end] != b'/'
        {
            name_end += 1;
        }
        if name_end == name_start {
            i += 1;
            continue;
        }
        let tag_name = html[name_start..name_end].to_ascii_lowercase();
        let (open_end, self_closing, id_ref, key_ref) = scan_open_tag(html, name_end)?;
        // `<template>` 内部节点不在浏览器 `querySelectorAll` 可见树内，不计入页内唯一性。
        // 同时带有 `id` 与 key 的元素两边都计数，与浏览器按 `key:` 查找时的唯一性口径一致。
        let region_ref = if template_depth == 0 {
            if let Some(ref r) = id_ref {
                *ref_counts.entry(r.clone()).or_insert(0) += 1;
            }
            if let Some(ref r) = key_ref {
                *ref_counts.entry(r.clone()).or_insert(0) += 1;
            }
            id_ref.or(key_ref)
        } else {
            None
        };
        let node_idx = nodes.len();
        nodes.push(HtmlNode {
            raw_start,
            raw_end: open_end,
            open_end,
            close_start: open_end,
            region_ref,
            children: Vec::new(),
        });
        if let Some(&(parent_idx, _)) = stack.last() {
            nodes[parent_idx].children.push(node_idx);
        } else {
            if root.is_some() {
                return None;
            }
            root = Some(node_idx);
        }

        if self_closing || is_void_tag(&tag_name) {
            i = open_end;
            continue;
        }

        if tag_name == "script" || tag_name == "style" {
            let close_tag = format!("</{tag_name}");
            let mut search = open_end;
            let found = loop {
                let rel_pos = find_ascii_case_insensitive(&html[search..], &close_tag)?;
                let abs = search + rel_pos;
                let after = abs + close_tag.len();
                if after < len && (bytes[after] == b'>' || bytes[after].is_ascii_whitespace()) {
                    let gt = html[after..].find('>')?;
                    break (abs, after + gt + 1);
                }
                search = after;
            };
            nodes[node_idx].close_start = found.0;
            nodes[node_idx].raw_end = found.1;
            i = found.1;
            continue;
        }

        if tag_name == "template" {
            template_depth += 1;
        }
        stack.push((node_idx, tag_name));
        i = open_end;
    }

    if !stack.is_empty() {
        return None;
    }
    let root = root?;
    Some(ParsedTree {
        html,
        nodes,
        root,
        ref_counts,
    })
}

fn scan_open_tag(
    html: &str,
    start: usize,
) -> Option<(usize, bool, Option<String>, Option<String>)> {
    let bytes = html.as_bytes();
    let len = bytes.len();
    let mut i = start;
    let mut id_val: Option<String> = None;
    let mut key_val: Option<String> = None;

    while i < len {
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= len {
            return None;
        }
        if bytes[i] == b'>' {
            return Some((
                i + 1,
                false,
                id_val.map(|v| format!("id:{v}")),
                key_val.map(|v| format!("key:{v}")),
            ));
        }
        if bytes[i] == b'/' {
            if i + 1 < len && bytes[i + 1] == b'>' {
                return Some((
                    i + 2,
                    true,
                    id_val.map(|v| format!("id:{v}")),
                    key_val.map(|v| format!("key:{v}")),
                ));
            }
            // 容错：`/` 后跟空白或其他字符（如 `<img src="x"/ >`）必须前进，绝不死循环。
            i += 1;
            continue;
        }
        let attr_start = i;
        while i < len
            && !bytes[i].is_ascii_whitespace()
            && bytes[i] != b'='
            && bytes[i] != b'>'
            && bytes[i] != b'/'
        {
            i += 1;
        }
        if i == attr_start {
            // 任何意外分隔符（如孤立的 `=`）都前进一字节，保证循环严格终止。
            i += 1;
            continue;
        }
        let attr_name = &html[attr_start..i];
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let mut attr_value: Option<&str> = None;
        if i < len && bytes[i] == b'=' {
            i += 1;
            while i < len && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i >= len {
                return None;
            }
            if bytes[i] == b'"' || bytes[i] == b'\'' {
                let quote = bytes[i];
                i += 1;
                let val_start = i;
                while i < len && bytes[i] != quote {
                    i += 1;
                }
                if i >= len {
                    return None;
                }
                attr_value = Some(&html[val_start..i]);
                i += 1;
            } else {
                let val_start = i;
                while i < len && !bytes[i].is_ascii_whitespace() && bytes[i] != b'>' {
                    i += 1;
                }
                attr_value = Some(&html[val_start..i]);
            }
        }
        if let Some(raw_val) = attr_value
            && !raw_val.is_empty()
        {
            if attr_name.eq_ignore_ascii_case("id") && id_val.is_none() {
                id_val = html_unescape(raw_val);
            } else if (attr_name.eq_ignore_ascii_case("data-livecell-key")
                || attr_name.eq_ignore_ascii_case("data-kx-key"))
                && key_val.is_none()
            {
                key_val = html_unescape(raw_val);
            }
        }
    }
    None
}

fn is_void_tag(tag: &str) -> bool {
    matches!(
        tag,
        "area"
            | "base"
            | "br"
            | "col"
            | "embed"
            | "hr"
            | "img"
            | "input"
            | "link"
            | "meta"
            | "param"
            | "source"
            | "track"
            | "wbr"
    )
}

fn find_ascii_case_insensitive(haystack: &str, needle: &str) -> Option<usize> {
    let hb = haystack.as_bytes();
    let nb = needle.as_bytes();
    if nb.is_empty() || nb.len() > hb.len() {
        return None;
    }
    hb.windows(nb.len())
        .position(|w| w.eq_ignore_ascii_case(nb))
}
