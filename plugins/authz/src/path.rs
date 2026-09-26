use percent_encoding::percent_decode_str;
use std::borrow::Cow;

/// axum 按原始路径路由，参数和静态文件却按解码后的值取用，所以授权按解码后的路径裁决。
/// 解码会改变分段（编码的 `/`、点段、中间空段）或转义残缺的路径没有唯一解释，返回 `None`。
pub(crate) fn canonical_path(raw: &str) -> Option<Cow<'_, str>> {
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
