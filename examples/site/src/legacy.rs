//! 历史文档路径（如 `/docs/MODEL`、`/docs/guide/04-tasks`）与规范化斜杠重定向：
//! GET 与 HEAD 请求命中路径映射表时 301 到现行路由，子路径与查询串原样保留；
//! 非根路径带结尾斜杠（如 `/docs/guide/start/`）统一 308 到无斜杠地址，保持唯一 canonical。

use crate::library::decode_path;
use kxed::axum::extract::{Request, State};
use kxed::axum::http::header::LOCATION;
use kxed::axum::http::{HeaderValue, Method, StatusCode, Uri};
use kxed::axum::middleware::{from_fn_with_state, Next};
use kxed::axum::response::{IntoResponse, Response};
use kxed::plugin::{HttpStage, Plugin, PluginResult, PluginRun};
use std::sync::Arc;

/// 源路径前缀与目标路由映射表，源路径互不相同。
type Moves = Arc<Vec<(String, String)>>;

pub struct LegacyRoutes(Moves);

impl LegacyRoutes {
    pub fn new(moves: &[(String, String)]) -> Self {
        Self(Arc::new(moves.to_vec()))
    }
}

impl Plugin for LegacyRoutes {
    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let moves = Arc::clone(&self.0);
        ctx.http_transform(HttpStage::ApplicationHooks, move |graphs| {
            graphs.map_main(move |router| router.layer(from_fn_with_state(moves, redirect)))
        })
    }
}

async fn redirect(State(moves): State<Moves>, request: Request, next: Next) -> Response {
    if matches!(*request.method(), Method::GET | Method::HEAD) {
        let moved = target(&moves, request.uri());
        let (status, to) = match moved {
            Some(to) => (StatusCode::MOVED_PERMANENTLY, Some(to)),
            None => (StatusCode::PERMANENT_REDIRECT, unslashed(request.uri())),
        };
        if let Some(location) = to.and_then(|to| HeaderValue::from_str(&to).ok()) {
            return (status, [(LOCATION, location)]).into_response();
        }
    }
    next.run(request).await
}

/// 去掉结尾斜杠后的地址（保留查询串），根路径与无结尾斜杠的地址返回 `None`；开头的多个斜杠收成一个，防止 `//host/` 变成跨站 Location。
fn unslashed(uri: &Uri) -> Option<String> {
    let path = uri.path();
    if path == "/" || !path.ends_with('/') {
        return None;
    }
    let trimmed = path.trim_matches('/');
    let query = uri
        .query()
        .map(|query| format!("?{query}"))
        .unwrap_or_default();
    Some(format!("/{trimmed}{query}"))
}

/// 请求路径按整段前缀匹配映射表时替换为目标路由；多项同时匹配时取最长前缀，避免 `/docs/plugins/auth` 吞掉 `/docs/plugins/auth/docs/AUTH`。
/// 路径先经百分号解码再比对，支持含中文标题锚点的子路径。
fn target(moves: &[(String, String)], uri: &Uri) -> Option<String> {
    let decoded = decode_path(uri.path());
    let path = decoded.trim_end_matches('/');
    if !path.starts_with("/docs/") {
        return None;
    }
    let (new, rest) = moves
        .iter()
        .filter_map(|(old, new)| {
            let rest = path.strip_prefix(old.as_str())?;
            (rest.is_empty() || rest.starts_with('/')).then_some((old.len(), new, rest))
        })
        .max_by_key(|(length, _, _)| *length)
        .map(|(_, new, rest)| (new, rest))?;
    let query = uri
        .query()
        .map(|query| format!("?{query}"))
        .unwrap_or_default();
    Some(format!("{new}{}{query}", encode_path(rest)))
}

/// 路径里除字母、数字、`-_.~` 与 `/` 之外的字节写成百分号编码，Location 头里只有 ASCII。
fn encode_path(path: &str) -> String {
    let mut encoded = String::with_capacity(path.len());
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~/".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

#[cfg(test)]
mod tests {
    use super::{target, unslashed};
    use kxed::axum::http::Uri;

    fn moves() -> Vec<(String, String)> {
        [
            ("/docs/plugins/auth", "/docs/reference/auth"),
            (
                "/docs/plugins/auth/docs/AUTH",
                "/docs/reference/auth-contract",
            ),
            ("/docs/guide/04-tasks", "/docs/guide/tasks"),
            (
                "/docs/reference/spec/10-n1n1-和进程能力",
                "/docs/reference/spec/processes",
            ),
        ]
        .map(|(old, new)| (old.to_owned(), new.to_owned()))
        .to_vec()
    }

    fn to(path: &str) -> Option<String> {
        target(&moves(), &path.parse::<Uri>().unwrap())
    }

    #[test]
    fn an_old_address_and_the_pages_below_it_move_with_their_query() {
        assert_eq!(to("/docs/guide/04-tasks"), Some("/docs/guide/tasks".into()));
        assert_eq!(
            to("/docs/guide/04-tasks/%E6%AD%BB?q=1#x"),
            Some("/docs/guide/tasks/%E6%AD%BB?q=1".into())
        );
        assert_eq!(
            to("/docs/guide/04-tasks/"),
            Some("/docs/guide/tasks".into())
        );
    }

    #[test]
    fn the_longest_old_address_wins_and_whole_segments_only() {
        assert_eq!(
            to("/docs/plugins/auth/docs/AUTH"),
            Some("/docs/reference/auth-contract".into())
        );
        assert_eq!(
            to("/docs/plugins/auth"),
            Some("/docs/reference/auth".into())
        );
        assert_eq!(to("/docs/plugins/authz"), None);
    }

    #[test]
    fn an_old_sub_page_address_matches_whether_or_not_the_browser_encoded_it() {
        let moved = Some("/docs/reference/spec/processes".to_owned());
        assert_eq!(to("/docs/reference/spec/10-n1n1-和进程能力"), moved);
        assert_eq!(
            to("/docs/reference/spec/10-n1n1-%E5%92%8C%E8%BF%9B%E7%A8%8B%E8%83%BD%E5%8A%9B"),
            moved
        );
    }

    #[test]
    fn current_addresses_and_other_paths_are_left_alone() {
        assert_eq!(to("/docs/guide/tasks"), None);
        assert_eq!(to("/docs"), None);
        assert_eq!(to("/examples/hello"), None);
    }

    #[test]
    fn restored_public_aliases_point_to_current_pages() {
        let site = crate::checked_in_site();
        let moves = site.library.moved();
        for (old, current) in [
            ("/docs/guide/04-tasks", "/docs/guide/tasks"),
            ("/docs/guide/21-routing", "/docs/guide/http-advanced"),
            ("/docs/plugins/auth", "/docs/reference/auth-plugin"),
            ("/docs/plugins/auth/docs/AUTH", "/docs/reference/auth"),
        ] {
            let legacy = format!("{old}/?from=readme").parse::<Uri>().unwrap();
            let expected = format!("{current}?from=readme");
            assert_eq!(target(moves, &legacy).as_deref(), Some(expected.as_str()));
            assert!(site.library.doc(current).is_some());
            assert_eq!(target(moves, &current.parse::<Uri>().unwrap()), None);
        }
    }

    fn slashless(path: &str) -> Option<String> {
        unslashed(&path.parse::<Uri>().unwrap())
    }

    #[test]
    fn a_trailing_slash_is_dropped_with_the_query_and_never_points_at_another_host() {
        assert_eq!(
            slashless("/docs/guide/start/"),
            Some("/docs/guide/start".into())
        );
        assert_eq!(slashless("/docs/?q=1"), Some("/docs?q=1".into()));
        assert_eq!(slashless("/docs//"), Some("/docs".into()));
        assert_eq!(slashless("//evil.example/"), Some("/evil.example".into()));
        assert_eq!(slashless("/"), None);
        assert_eq!(slashless("/docs/guide/start"), None);
    }
}
