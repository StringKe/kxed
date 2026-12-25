use super::attrs::{AttrValue, parse_open_tag};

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
