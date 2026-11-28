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

pub const MAX_PATH_RULE_BYTES: usize = 512;

/// auth 与 authz 全部路径规则的唯一合法性标准，完整规则见 `plugins/auth/docs/AUTH.md` 身份合同。
/// `?`、`#`、`%XX` 在规则文本里分不清是 URL 语法还是解码后的字面值，一律拒绝，解码后仍含它们的请求路径只能由父前缀覆盖。
/// 尾斜杠形式由不带尾斜杠的规则覆盖，所以规则本身不以 `/` 结尾。
pub fn is_path_rule(path: &str) -> bool {
    let escaped = path.as_bytes().windows(3).any(|window| {
        window[0] == b'%' && window[1].is_ascii_hexdigit() && window[2].is_ascii_hexdigit()
    });
    path.len() <= MAX_PATH_RULE_BYTES
        && !path.contains(['?', '#'])
        && !path.bytes().any(|byte| byte < 0x20 || byte == 0x7f)
        && (path == "/"
            || (path.starts_with('/')
                && !escaped
                && path[1..]
                    .split('/')
                    .all(|segment| !matches!(segment, "" | "." | ".."))))
}

/// 只还原 `>= 0x80` 的非 ASCII UTF-8 百分号序列，保留 `< 0x80` 的 ASCII `%XX` 原貌：
/// URI 线上非 ASCII 路径规则（如 `/登录`）必然写成 `%E7%99%BB...`，而把 ASCII 路由字面量编码成 `/%70ublic` 会与静态路由失配。
pub fn decode_non_ascii_path(raw: &str) -> Option<Cow<'_, str>> {
    if !raw.as_bytes().contains(&b'%') {
        return Some(Cow::Borrowed(raw));
    }
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hi = char::from(*bytes.get(i + 1)?).to_digit(16)?;
            let lo = char::from(*bytes.get(i + 2)?).to_digit(16)?;
            let decoded = ((hi << 4) | lo) as u8;
            if decoded >= 0x80 {
                out.push(decoded);
            } else {
                out.extend_from_slice(&bytes[i..i + 3]);
            }
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok().map(Cow::Owned)
}

/// `prefix` 覆盖自身与段边界下的子路径，`/` 覆盖全部路径；`/docs` 不覆盖 `/docsx`。
pub fn matches_path_prefix(path: &str, prefix: &str) -> bool {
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
    pub fn get(&self, path: &str) -> Option<&T> {
        self.get_matched(path).map(|(_, value)| value)
    }

    /// 返回命中的最长前缀及其对应值，供白名单核对原始路径是否落入同一静态前缀。
    pub fn get_matched(&self, path: &str) -> Option<(&str, &T)> {
        self.rules
            .iter()
            .find(|(prefix, _)| matches_path_prefix(path, prefix))
            .map(|(prefix, value)| (prefix.as_ref(), value))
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
    use super::{is_path_rule, PathPrefixTable, MAX_PATH_RULE_BYTES};

    #[test]
    fn only_bounded_paths_equal_to_their_decoded_form_are_valid_rules() {
        let longest = format!("/{}", "x".repeat(MAX_PATH_RULE_BYTES - 1));
        for path in [
            "/",
            "/api",
            "/files/my docs",
            "/100%",
            "/a%2",
            "/%zz/b",
            "/café",
            longest.as_str(),
        ] {
            assert!(is_path_rule(path), "{path}");
        }
        let oversized = format!("{longest}x");
        for path in [
            oversized.as_str(),
            "/a?b",
            "/a#b",
            "/a\tb",
            "/a\u{7f}",
            "",
            "api",
            "/files/my%20docs",
            "/%61dmin",
            "/a%2Fb",
            "//a",
            "/a//b",
            "/a/",
            "/./a",
            "/a/..",
            "/a/./b",
        ] {
            assert!(!is_path_rule(path), "{path}");
        }
    }

    #[test]
    fn prefix_table_matches_segment_boundaries_and_prefers_longest_prefix() {
        let table = PathPrefixTable::new([
            ("/", "root"),
            ("/docs/private", "private"),
            ("/docs", "docs"),
        ]);
        assert_eq!(table.get("/docs"), Some(&"docs"));
        assert_eq!(table.get("/docs/a/b"), Some(&"docs"));
        assert_eq!(table.get("/docs/private"), Some(&"private"));
        assert_eq!(table.get("/docs/private/x"), Some(&"private"));
        assert_eq!(table.get("/docs/privatex"), Some(&"docs"));
        assert_eq!(table.get("/docsx"), Some(&"root"));

        let scoped = PathPrefixTable::new([("/api", 1)]);
        assert_eq!(scoped.get("/api/"), Some(&1));
        assert_eq!(scoped.get("/apix"), None);
        assert_eq!(scoped.get("/"), None);
    }
}
