//! 开标签属性解析、安全校验与轻量属性差分（与浏览器端 `KxedViewPatcher` 保持语义等价）。

use super::html::{html_unescape, AsciiCi};
use crate::PatchOp;
use std::collections::{HashMap, HashSet};

const ATTR_INDEX_THRESHOLD: usize = 16;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum AttrValue<'a> {
    Bool,
    Value(&'a str),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ParsedTag<'a> {
    pub(super) name: &'a str,
    pub(super) self_closing: bool,
    pub(super) attrs: Vec<(&'a str, AttrValue<'a>)>,
}

pub(super) fn is_safe_attr_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    let first_ok = first.is_ascii_alphabetic() || matches!(first, b'_' | b':' | b'@');
    if !first_ok {
        return false;
    }
    if !bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b':' | b'@' | b'-')) {
        return false;
    }
    let lower = name.to_ascii_lowercase();
    !lower.starts_with("on") && lower != "srcdoc"
}

fn is_url_attr(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "href" | "src" | "action" | "formaction" | "xlink:href" | "poster"
    )
}

pub(super) fn is_safe_url(url: &str) -> bool {
    let cleaned: String = url
        .chars()
        .filter(|&c| (c as u32) > 0x20 && (c as u32) != 0x7f)
        .collect();
    if cleaned.is_empty()
        || cleaned.starts_with('/')
        || cleaned.starts_with('#')
        || cleaned.starts_with('?')
        || cleaned.starts_with("./")
        || cleaned.starts_with("../")
    {
        return true;
    }
    let Some((scheme, rest)) = cleaned.split_once(':') else {
        return true;
    };
    match scheme.to_ascii_lowercase().as_str() {
        "http" | "https" | "mailto" | "tel" | "blob" => true,
        "data" => is_safe_data_image(rest),
        _ => false,
    }
}

fn is_safe_data_image(rest: &str) -> bool {
    let Some((header, payload)) = rest.split_once(',') else {
        return false;
    };
    let mime_ok = matches!(
        header.to_ascii_lowercase().as_str(),
        "image/png;base64"
            | "image/jpeg;base64"
            | "image/jpg;base64"
            | "image/gif;base64"
            | "image/webp;base64"
            | "image/avif;base64"
    );
    mime_ok
        && !payload.is_empty()
        && payload
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
}

fn is_bool_prop(name: &str) -> bool {
    matches!(
        name,
        "disabled" | "hidden" | "required" | "multiple" | "open" | "checked" | "selected"
    )
}

pub(super) fn parse_open_tag(tag_open: &str) -> Option<ParsedTag<'_>> {
    let bytes = tag_open.as_bytes();
    if bytes.len() < 3 || bytes[0] != b'<' || *bytes.last()? != b'>' {
        return None;
    }
    let mut i = 1usize;
    let name_start = i;
    while i < bytes.len() - 1
        && !bytes[i].is_ascii_whitespace()
        && bytes[i] != b'/'
        && bytes[i] != b'>'
    {
        i += 1;
    }
    if i == name_start {
        return None;
    }
    let name = &tag_open[name_start..i];
    let mut end = bytes.len() - 1;
    while end > i && bytes[end - 1].is_ascii_whitespace() {
        end -= 1;
    }
    let self_closing = end > i && bytes[end - 1] == b'/';
    if self_closing {
        end -= 1;
    }

    let mut attrs: Vec<(&str, AttrValue<'_>)> = Vec::new();
    let mut seen: Option<HashSet<AsciiCi<'_>>> = None;
    while i < end {
        while i < end && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= end {
            break;
        }
        let attr_start = i;
        while i < end
            && !bytes[i].is_ascii_whitespace()
            && bytes[i] != b'='
            && bytes[i] != b'/'
            && bytes[i] != b'>'
        {
            i += 1;
        }
        if i == attr_start {
            return None;
        }
        let attr_name = &tag_open[attr_start..i];
        if let Some(set) = seen.as_mut() {
            if !set.insert(AsciiCi(attr_name)) {
                return None;
            }
        } else if attrs
            .iter()
            .any(|(existing, _)| existing.eq_ignore_ascii_case(attr_name))
        {
            return None;
        } else if attrs.len() + 1 >= ATTR_INDEX_THRESHOLD {
            let mut set = HashSet::with_capacity(ATTR_INDEX_THRESHOLD * 2);
            set.extend(attrs.iter().map(|&(name, _)| AsciiCi(name)));
            set.insert(AsciiCi(attr_name));
            seen = Some(set);
        }
        while i < end && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i < end && bytes[i] == b'=' {
            i += 1;
            while i < end && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i >= end {
                return None;
            }
            let val = if bytes[i] == b'"' || bytes[i] == b'\'' {
                let quote = bytes[i];
                i += 1;
                let val_start = i;
                while i < end && bytes[i] != quote {
                    i += 1;
                }
                if i >= end {
                    return None;
                }
                let slice = &tag_open[val_start..i];
                i += 1;
                slice
            } else {
                let val_start = i;
                while i < end && !bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                &tag_open[val_start..i]
            };
            attrs.push((attr_name, AttrValue::Value(val)));
        } else {
            attrs.push((attr_name, AttrValue::Bool));
        }
    }

    Some(ParsedTag {
        name,
        self_closing,
        attrs,
    })
}

pub(super) fn canonical_slot(raw: &str) -> Result<Option<u32>, std::num::TryFromIntError> {
    if raw.starts_with('+') || (raw.len() > 1 && raw.starts_with('0')) {
        return Ok(None);
    }
    raw.parse::<u64>()
        .ok()
        .filter(|&id| id <= kxed_view::JS_MAX_SAFE_INTEGER)
        .map(u32::try_from)
        .transpose()
}

pub(super) fn parse_data_kx_s_slots(tag_open: &str) -> Option<Vec<u32>> {
    const SLOT: &[u8] = b"data-kx-s";
    if !tag_open.contains('-')
        || !tag_open
            .as_bytes()
            .windows(SLOT.len())
            .any(|p| p.eq_ignore_ascii_case(SLOT))
    {
        return Some(Vec::new());
    }
    let parsed = parse_open_tag(tag_open)?;
    let mut slots = Vec::new();
    for (name, val) in parsed.attrs {
        if !name.eq_ignore_ascii_case("data-kx-s") {
            continue;
        }
        let AttrValue::Value(raw) = val else {
            return None;
        };
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        for part in trimmed.split(|c: char| c == ',' || c.is_ascii_whitespace()) {
            if part.is_empty() {
                continue;
            }
            slots.push(canonical_slot(part).ok()??);
        }
        return (!slots.is_empty()).then_some(slots);
    }
    Some(slots)
}

/// 比较同一 `data-kx-s` 元素的新旧开标签，产出精确的 `SetAttr` / `RemoveAttr` / `SetBoolProp` 指令；
/// 若标签名变更、属性不安全或存在不可安全差分的结构变化，返回 `false` 通知上层回退 `Effect::Morph`。
pub(super) fn diff_tag_attributes(
    slot: u32,
    old_tag_open: &str,
    new_tag_open: &str,
    out: &mut Vec<PatchOp>,
) -> bool {
    let (Some(old_tag), Some(new_tag)) =
        (parse_open_tag(old_tag_open), parse_open_tag(new_tag_open))
    else {
        return false;
    };
    if !old_tag.name.eq_ignore_ascii_case(new_tag.name)
        || old_tag.self_closing != new_tag.self_closing
    {
        return false;
    }

    let new_names: Option<HashSet<AsciiCi<'_>>> = (new_tag.attrs.len() >= ATTR_INDEX_THRESHOLD)
        .then(|| new_tag.attrs.iter().map(|&(n, _)| AsciiCi(n)).collect());
    for &(old_name, _) in &old_tag.attrs {
        if old_name.eq_ignore_ascii_case("data-kx-s") {
            continue;
        }
        let exists = match &new_names {
            Some(set) => set.contains(&AsciiCi(old_name)),
            None => new_tag
                .attrs
                .iter()
                .any(|(new_name, _)| new_name.eq_ignore_ascii_case(old_name)),
        };
        if !exists {
            if !is_safe_attr_name(old_name) {
                return false;
            }
            if is_bool_prop(old_name) {
                out.push(PatchOp::SetBoolProp {
                    slot,
                    name: old_name.to_owned(),
                    enabled: false,
                });
            } else {
                out.push(PatchOp::RemoveAttr {
                    slot,
                    name: old_name.to_owned(),
                });
            }
        }
    }

    let old_map: Option<HashMap<AsciiCi<'_>, &AttrValue<'_>>> = (old_tag.attrs.len()
        >= ATTR_INDEX_THRESHOLD)
        .then(|| old_tag.attrs.iter().map(|(n, v)| (AsciiCi(n), v)).collect());
    for &(new_name, ref new_val) in &new_tag.attrs {
        if new_name.eq_ignore_ascii_case("data-kx-s") {
            continue;
        }
        let old_val = match &old_map {
            Some(map) => map.get(&AsciiCi(new_name)).copied(),
            None => old_tag
                .attrs
                .iter()
                .find(|(old_name, _)| old_name.eq_ignore_ascii_case(new_name))
                .map(|(_, val)| val),
        };
        if old_val == Some(new_val) {
            continue;
        }
        if !is_safe_attr_name(new_name) {
            return false;
        }
        match new_val {
            AttrValue::Bool => {
                if is_bool_prop(new_name) {
                    out.push(PatchOp::SetBoolProp {
                        slot,
                        name: new_name.to_owned(),
                        enabled: true,
                    });
                } else {
                    out.push(PatchOp::SetAttr {
                        slot,
                        name: new_name.to_owned(),
                        value: String::new(),
                        force: false,
                    });
                }
            }
            AttrValue::Value(raw) => {
                let Some(value) = html_unescape(raw) else {
                    return false;
                };
                if is_url_attr(new_name) && !is_safe_url(&value) {
                    return false;
                }
                if is_bool_prop(new_name) && value.is_empty() {
                    out.push(PatchOp::SetBoolProp {
                        slot,
                        name: new_name.to_owned(),
                        enabled: true,
                    });
                } else {
                    out.push(PatchOp::SetAttr {
                        slot,
                        name: new_name.to_owned(),
                        value,
                        force: false,
                    });
                }
            }
        }
    }

    true
}
