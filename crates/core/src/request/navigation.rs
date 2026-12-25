//! 浏览器页面导航的两项判定：请求是否要 HTML 页面，登录后要回到的地址是否留在本站。

use crate::http::HeaderMap;
use crate::http::header::ACCEPT;

/// 回跳地址的长度上限，与浏览器和代理普遍接受的请求行长度同一量级。
pub const MAX_RETURN_PATH_BYTES: usize = 2048;

/// 浏览器解析 Location 时删掉 TAB、LF、CR 并把 `\` 当作 `/`，`/<TAB>/host` 与 `/\host` 都会变成站外的 `//host`；
/// 所以只接受以单个 `/` 开头、不含 `\`、`#`、空格与 ASCII 控制字符、不超过 [`MAX_RETURN_PATH_BYTES`] 的本站路径（可带查询串）。
/// `raw` 是已解码的查询参数值，不合格时返回 `None`，调用方回落到缺省页。
pub fn local_return_path(raw: &str) -> Option<&str> {
    let accepted = raw.len() <= MAX_RETURN_PATH_BYTES
        && raw.starts_with('/')
        && !raw.starts_with("//")
        && !raw.contains(['\\', '#'])
        && !raw
            .bytes()
            .any(|byte| byte.is_ascii_control() || byte == b' ');
    accepted.then_some(raw)
}

/// 浏览器的页面导航与表单提交在 `Accept` 里列出 `text/html`，`fetch`、curl 与 API 客户端不列；媒体类型不区分大小写，参数不参与判定。
pub fn accepts_html(headers: &HeaderMap) -> bool {
    headers
        .get_all(ACCEPT)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .filter_map(|item| item.split(';').next())
        .any(|media| media.trim().eq_ignore_ascii_case("text/html"))
}

/// 精确解析 `Accept` 头是否声明接受 `text/markdown`（忽略 `q=0`，拒绝子串或参数内嵌欺骗）。
pub fn accepts_markdown(headers: &HeaderMap) -> bool {
    headers
        .get_all(ACCEPT)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .any(|header| {
            split_accept_items(header)
                .into_iter()
                .any(is_accepted_markdown_item)
        })
}

fn split_accept_items(header: &str) -> Vec<&str> {
    let mut items = Vec::new();
    let mut start = 0;
    let mut in_quotes = false;
    let mut escaped = false;
    for (idx, ch) in header.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_quotes => escaped = true,
            '"' => in_quotes = !in_quotes,
            ',' if !in_quotes => {
                items.push(&header[start..idx]);
                start = idx + 1;
            }
            _ => {}
        }
    }
    items.push(&header[start..]);
    items
}

fn is_accepted_markdown_item(item: &str) -> bool {
    let mut parts = item.split(';');
    let Some(media) = parts.next() else {
        return false;
    };
    if !media.trim().eq_ignore_ascii_case("text/markdown") {
        return false;
    }
    for param in parts {
        let Some((key, raw_val)) = param.split_once('=') else {
            continue;
        };
        if key.trim().eq_ignore_ascii_case("q") {
            let val = raw_val.trim();
            if is_zero_qvalue(val) {
                return false;
            }
        }
    }
    true
}

fn is_zero_qvalue(val: &str) -> bool {
    if val.is_empty() {
        return false;
    }
    if let Ok(parsed) = val.parse::<f32>() {
        return parsed <= 0.0;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::{MAX_RETURN_PATH_BYTES, accepts_html, accepts_markdown, local_return_path};
    use crate::http::HeaderMap;
    use crate::http::header::ACCEPT;
    use crate::testing::HOSTILE_RETURN_PATHS;
    use percent_encoding::percent_decode_str;

    #[test]
    fn a_local_path_with_a_query_is_kept_and_every_hostile_value_is_refused() {
        let longest = format!("/{}", "x".repeat(MAX_RETURN_PATH_BYTES - 1));
        for path in [
            "/",
            "/orders?tab=open&page=2",
            "/t/acme/文章",
            longest.as_str(),
        ] {
            assert_eq!(local_return_path(path), Some(path), "{path}");
        }
        let oversized = format!("{longest}x");
        let decoded: Vec<String> = HOSTILE_RETURN_PATHS
            .iter()
            .map(|encoded| percent_decode_str(encoded).decode_utf8_lossy().into_owned())
            .collect();
        let refused = decoded.iter().map(String::as_str).chain([
            oversized.as_str(),
            "",
            "orders",
            "/a b",
            "/a#b",
            "/a\u{7f}",
        ]);
        for path in refused {
            assert_eq!(local_return_path(path), None, "{path:?}");
        }
    }

    #[test]
    fn only_a_listed_text_html_media_type_asks_for_a_page() {
        let accepts = |values: &[&str]| {
            let mut headers = HeaderMap::new();
            for value in values {
                headers.append(ACCEPT, value.parse().unwrap());
            }
            accepts_html(&headers)
        };
        assert!(accepts(&["text/html,application/xhtml+xml,*/*;q=0.8"]));
        assert!(accepts(&["application/json", "Text/HTML;q=0.9"]));
        assert!(!accepts(&[]));
        assert!(!accepts(&["*/*"]));
        assert!(!accepts(&["application/json"]));
        assert!(!accepts(&["text/htmlx"]));
    }

    #[test]
    fn accepts_markdown_matches_exact_type_and_rejects_q_zero_or_spoofs() {
        let accepts = |values: &[&str]| {
            let mut headers = HeaderMap::new();
            for value in values {
                headers.append(ACCEPT, value.parse().unwrap());
            }
            accepts_markdown(&headers)
        };
        assert!(accepts(&["text/markdown"]));
        assert!(accepts(&["Text/Markdown; charset=utf-8; q=0.9"]));
        assert!(accepts(&["text/html, text/markdown;q=0.8"]));
        assert!(accepts(&["application/json", "text/markdown; q=0.5"]));
        assert!(accepts(&["text/markdown; q=0, text/markdown; q=0.5"]));
        assert!(!accepts(&[]));
        assert!(!accepts(&["*/*"]));
        assert!(!accepts(&["text/*"]));
        assert!(!accepts(&["text/html"]));
        assert!(!accepts(&["text/markdown; q=0"]));
        assert!(!accepts(&["text/markdown; q=0.000"]));
        assert!(!accepts(&["text/markdown; charset=utf-8; Q=0.0"]));
        assert!(!accepts(&["text/markdownx"]));
        assert!(!accepts(&[r#"application/json; x="text/markdown""#]));
        assert!(!accepts(&[r#"application/json; x="a,text/markdown""#]));
    }
}
