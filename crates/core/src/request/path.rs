use percent_encoding::percent_decode_str;
use std::borrow::Cow;

/// axum 按原始路径路由，参数和静态文件却按解码后的值取用，所以按路径做的安全裁决都用解码后的路径。
/// 解码会改变分段（编码的 `/`、点段、中间空段）或转义残缺的路径没有唯一解释，返回 `None`。
pub fn canonical_path(raw: &str) -> Option<Cow<'_, str>> {
    if !raw.starts_with('/') || !escapes_are_complete(raw) {
        return None;
    }
    let decoded = percent_decode_str(raw).decode_utf8().ok()?;
    if slashes(&decoded) != slashes(raw) {
        return None;
    }
    let mut segments = decoded[1..].split('/').peekable();
    while let Some(segment) = segments.next() {
        let last = segments.peek().is_none();
        if segment == "." || segment == ".." || (segment.is_empty() && !last) {
            return None;
        }
    }
    Some(decoded)
}

/// `prefix` 覆盖自身与段边界下的子路径，`/` 覆盖全部路径；`/docs` 不覆盖 `/docsx`。
fn path_prefix_matches(path: &str, prefix: &str) -> bool {
    prefix == "/"
        || path == prefix
        || path
            .strip_prefix(prefix)
            .is_some_and(|suffix| suffix.starts_with('/'))
}

/// 按段边界前缀给路径取值，多条命中时取最长前缀；auth 与 authz 的路径规则共用这一份语义。
pub struct PathPrefixTable<T> {
    rules: Box<[(Box<str>, T)]>,
}

impl<T> PathPrefixTable<T> {
    pub fn new<P: Into<Box<str>>>(rules: impl IntoIterator<Item = (P, T)>) -> Self {
        let mut rules = rules
            .into_iter()
            .map(|(prefix, value)| (prefix.into(), value))
            .collect::<Vec<_>>();
        rules.sort_by_key(|(prefix, _)| std::cmp::Reverse(prefix.len()));
        Self {
            rules: rules.into_boxed_slice(),
        }
    }

    /// `path` 须是 `canonical_path` 的结果。
    pub fn lookup(&self, path: &str) -> Option<&T> {
        self.rules
            .iter()
            .find(|(prefix, _)| path_prefix_matches(path, prefix))
            .map(|(_, value)| value)
    }
}

fn escapes_are_complete(raw: &str) -> bool {
    raw.split('%').skip(1).all(|escaped| {
        escaped
            .as_bytes()
            .get(..2)
            .is_some_and(|pair| pair.iter().all(u8::is_ascii_hexdigit))
    })
}

fn slashes(path: &str) -> usize {
    path.bytes().filter(|byte| *byte == b'/').count()
}

#[cfg(test)]
mod tests {
    use super::PathPrefixTable;

    #[test]
    fn prefix_table_matches_segment_boundaries_and_prefers_longest_prefix() {
        let table = PathPrefixTable::new([
            ("/", "root"),
            ("/docs/private", "private"),
            ("/docs", "docs"),
        ]);
        assert_eq!(table.lookup("/docs"), Some(&"docs"));
        assert_eq!(table.lookup("/docs/a/b"), Some(&"docs"));
        assert_eq!(table.lookup("/docs/private"), Some(&"private"));
        assert_eq!(table.lookup("/docs/private/x"), Some(&"private"));
        assert_eq!(table.lookup("/docs/privatex"), Some(&"docs"));
        assert_eq!(table.lookup("/docsx"), Some(&"root"));

        let scoped = PathPrefixTable::new([("/api", 1)]);
        assert_eq!(scoped.lookup("/api/"), Some(&1));
        assert_eq!(scoped.lookup("/apix"), None);
        assert_eq!(scoped.lookup("/"), None);
    }
}
