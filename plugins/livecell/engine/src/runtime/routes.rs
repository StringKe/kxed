use super::{ComponentFactory, MountError};
use percent_encoding::percent_decode_str;
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::Arc;

#[derive(Default)]
pub(super) struct RouteRegistry {
    entries: Vec<RouteEntry>,
}

pub(super) struct MatchedRoute {
    pub pattern: Arc<str>,
    pub params: BTreeMap<String, String>,
    pub factory: ComponentFactory,
    pub cacheable: bool,
}

struct RouteEntry {
    pattern: Arc<str>,
    segments: Vec<RouteSegment>,
    factory: ComponentFactory,
    cacheable: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum RouteSegment {
    Static(String),
    Parameter(String),
    Tail(String),
}

impl RouteRegistry {
    pub fn insert(
        &mut self,
        pattern: String,
        factory: ComponentFactory,
        cacheable: bool,
    ) -> Result<(), MountError> {
        let segments = parse_pattern(&pattern).ok_or(MountError::InvalidPath)?;
        if self
            .entries
            .iter()
            .any(|entry| entry.pattern.as_ref() == pattern)
        {
            return Err(MountError::DuplicatePath(pattern));
        }
        if let Some(existing) = self
            .entries
            .iter()
            .find(|entry| patterns_conflict(&entry.segments, &segments))
        {
            return Err(MountError::AmbiguousPath {
                path: pattern,
                existing: existing.pattern.to_string(),
            });
        }
        self.entries.push(RouteEntry {
            pattern: Arc::from(pattern),
            segments,
            factory,
            cacheable,
        });
        Ok(())
    }

    pub fn resolve(&self, path: &str) -> Option<MatchedRoute> {
        let path_segments = split_path(path)?;
        self.entries
            .iter()
            .filter_map(|entry| {
                match_segments(&entry.segments, &path_segments).map(|params| (entry, params))
            })
            .max_by(|(left, _), (right, _)| compare_specificity(&left.segments, &right.segments))
            .map(|(entry, params)| MatchedRoute {
                pattern: entry.pattern.clone(),
                params,
                factory: entry.factory.clone(),
                cacheable: entry.cacheable,
            })
    }

    pub fn is_cacheable(&self, pattern: &str) -> bool {
        self.entries
            .iter()
            .any(|entry| entry.cacheable && entry.pattern.as_ref() == pattern)
    }

    pub fn paths(&self) -> Vec<String> {
        let mut paths = self
            .entries
            .iter()
            .map(|entry| entry.pattern.to_string())
            .collect::<Vec<_>>();
        paths.sort();
        paths
    }
}

fn parse_pattern(pattern: &str) -> Option<Vec<RouteSegment>> {
    let raw_segments = split_path(pattern)?;
    let mut names = Vec::new();
    let mut segments = Vec::with_capacity(raw_segments.len());
    for (index, segment) in raw_segments.iter().enumerate() {
        let parsed = if let Some(name) = capture_name(segment, "{*", "}") {
            if index + 1 != raw_segments.len() || !valid_name(name) {
                return None;
            }
            RouteSegment::Tail(name.to_string())
        } else if let Some(name) = capture_name(segment, "{", "}") {
            if !valid_name(name) {
                return None;
            }
            RouteSegment::Parameter(name.to_string())
        } else {
            if segment.contains(['{', '}'])
                || segment.starts_with(':')
                || segment.starts_with('*')
                || (segment.is_empty() && index + 1 != raw_segments.len())
            {
                return None;
            }
            RouteSegment::Static((*segment).to_string())
        };
        if let RouteSegment::Parameter(name) | RouteSegment::Tail(name) = &parsed {
            if names.contains(name) {
                return None;
            }
            names.push(name.clone());
        }
        segments.push(parsed);
    }
    Some(segments)
}

fn split_path(path: &str) -> Option<Vec<&str>> {
    if !path.starts_with('/') || path.contains(['?', '#']) || path.starts_with("//") {
        return None;
    }
    if path == "/" {
        return Some(Vec::new());
    }
    Some(path[1..].split('/').collect())
}

fn capture_name<'a>(segment: &'a str, prefix: &str, suffix: &str) -> Option<&'a str> {
    segment
        .strip_prefix(prefix)
        .and_then(|value| value.strip_suffix(suffix))
}

fn valid_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    matches!(bytes.next(), Some(b'a'..=b'z' | b'A'..=b'Z' | b'_'))
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

fn patterns_conflict(left: &[RouteSegment], right: &[RouteSegment]) -> bool {
    for (left, right) in left.iter().zip(right) {
        match (left, right) {
            (RouteSegment::Static(left), RouteSegment::Static(right)) if left == right => {}
            (RouteSegment::Parameter(_), RouteSegment::Parameter(_)) => {}
            (RouteSegment::Tail(_), RouteSegment::Tail(_))
            | (RouteSegment::Parameter(_), RouteSegment::Tail(_))
            | (RouteSegment::Tail(_), RouteSegment::Parameter(_)) => return true,
            _ => return false,
        }
    }
    left.len() == right.len()
}

fn match_segments(pattern: &[RouteSegment], path: &[&str]) -> Option<BTreeMap<String, String>> {
    let mut params = BTreeMap::new();
    let mut path_index = 0;
    for segment in pattern {
        match segment {
            RouteSegment::Static(expected) => {
                if path.get(path_index).copied() != Some(expected.as_str()) {
                    return None;
                }
                path_index += 1;
            }
            RouteSegment::Parameter(name) => {
                let value = decode_capture(path.get(path_index)?)?;
                params.insert(name.clone(), value);
                path_index += 1;
            }
            RouteSegment::Tail(name) => {
                let value = path.get(path_index..)?.join("/");
                if value.is_empty() || path[path_index].is_empty() {
                    return None;
                }
                params.insert(name.clone(), decode_capture(&value)?);
                path_index = path.len();
            }
        }
    }
    (path_index == path.len()).then_some(params)
}

/// `percent_decode_str` 把残缺的 `%` 序列按字面量放行，但路由捕获必须 fail-closed：
/// 先门禁整串编码合法性，再把解码与 UTF-8 校验交给库。
fn decode_capture(value: &str) -> Option<String> {
    if !value.as_bytes().contains(&b'%') {
        return Some(value.to_string());
    }
    if !fully_percent_encoded(value) {
        return None;
    }
    percent_decode_str(value)
        .decode_utf8()
        .ok()
        .map(Cow::into_owned)
}

fn fully_percent_encoded(value: &str) -> bool {
    let bytes = value.as_bytes();
    let mut index = 0;
    while let Some(offset) = bytes[index..].iter().position(|byte| *byte == b'%') {
        let start = index + offset;
        match bytes.get(start + 1..start + 3) {
            Some(pair) if pair.iter().all(u8::is_ascii_hexdigit) => index = start + 3,
            _ => return false,
        }
    }
    true
}

fn compare_specificity(left: &[RouteSegment], right: &[RouteSegment]) -> std::cmp::Ordering {
    for (left, right) in left.iter().zip(right) {
        let ordering = segment_priority(left).cmp(&segment_priority(right));
        if !ordering.is_eq() {
            return ordering;
        }
    }
    left.len().cmp(&right.len())
}

fn segment_priority(segment: &RouteSegment) -> u8 {
    match segment {
        RouteSegment::Static(_) => 3,
        RouteSegment::Parameter(_) => 2,
        RouteSegment::Tail(_) => 1,
    }
}
