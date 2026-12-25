//! 混合模式下 sd loopback 页面的身份载体：每个 webview 一个进程内随机句柄，放在仅属于该 webview 数据存储的 HttpOnly cookie 里。
//! 嵌入 kxed 凭句柄找到远程快照，`Credential` 四个字段全部取自快照；页面自己的 cookie、脚本与 input 均不参与。

use crate::snapshot::Session;
use kxed_core::http::header::COOKIE;
use kxed_core::http::middleware::Next;
use kxed_core::http::response::{IntoResponse, Response};
use kxed_core::http::{HeaderMap, Request};
use kxed_core::{AppErr, GuardName, RequestContext, StatusCode};
use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, RwLock};

/// cookie 值是 `<label>.<句柄>`；句柄是 32 位十六进制，不含 `.`。
pub const PAGE_COOKIE: &str = "kxed_page";

/// 签发给各 webview 的句柄（`label -> 句柄`）。进程重启后全部作废；同一 label 重新签发时前序句柄立即失效。
#[derive(Default)]
pub struct PageSessions {
    issued: RwLock<HashMap<String, Arc<str>>>,
}

impl PageSessions {
    /// 返回写进 cookie 的值。
    pub fn issue(&self, label: &str) -> String {
        let handle: Arc<str> = Arc::from(uuid::Uuid::new_v4().simple().to_string());
        let value = format!("{label}.{handle}");
        self.issued
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(label.to_owned(), handle);
        value
    }

    /// 关窗时调用，之后该句柄与伪造的一样返回 401。
    pub fn revoke(&self, label: &str) {
        self.issued
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(label);
    }

    /// 句柄必须是签发给 cookie 里写的那个 label 的：拿 A 窗口的句柄冒充 B 窗口不成立。
    pub fn admits(&self, value: &str) -> bool {
        let Some((label, handle)) = value.rsplit_once('.') else {
            return false;
        };
        self.issued
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(label)
            .is_some_and(|issued| **issued == *handle)
    }
}

fn page_cookie(headers: &HeaderMap) -> Option<&str> {
    headers
        .get_all(COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .find_map(|pair| pair.trim().strip_prefix(PAGE_COOKIE)?.strip_prefix('='))
}

/// `HttpStage::Authentication` 上的中间件，同时套在 HTTP 与 WebSocket 两张图上，`/_rpc` 与 `/_livecell` 共用。
pub(crate) async fn authenticate(
    pages: Arc<PageSessions>,
    session: Arc<Session>,
    trusted: Arc<BTreeSet<GuardName>>,
    request: Request,
    next: Next,
) -> Response {
    let Some(value) = page_cookie(request.headers()) else {
        return next.run(request).await;
    };
    if !pages.admits(value) {
        return AppErr::unauthorized().into_response();
    }
    if let Some(credential) = session.credential() {
        let identity = match session.resolve(&trusted, &credential) {
            Ok(identity) => Some(identity),
            Err(error) if error.status() == StatusCode::UNAUTHORIZED => None,
            Err(error) => return error.into_response(),
        };
        if let Some(identity) = identity {
            let Some(context) = request.extensions().get::<RequestContext>() else {
                return AppErr::internal("the request has no RequestContext").into_response();
            };
            if let Err(error) = context.set_identity(Arc::new(identity)) {
                return AppErr::internal(error).into_response();
            }
        }
    }
    next.run(request).await
}
