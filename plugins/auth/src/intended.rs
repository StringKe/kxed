//! 登录后回原页，对应 Laravel 的 `redirect()->intended()`：未登录的浏览器 GET 登录页时，认证层把查询参数 `return_to` 校验后
//! 按 guard 存进 session，登录 POST 在 `AuthSessions::login` 之后取出并删除。登录会清空 session 里的匿名数据，本 guard 的这一项随登录保留。

use crate::{AuthGuards, AuthSessions};
use axum::extract::{Query, Request};
use axum::http::Method;
use kxed_core::{GuardName, RequestContext};
use kxed_plugin_session::{Session, SessionError};
use serde::Deserialize;

/// 每个 guard 一项：一个 guard 的登录页存下的原地址不会被另一个 guard 的登录取走。
pub(crate) fn intended_key(guard: &GuardName) -> String {
    format!("kxed.auth.intended.{guard}")
}

#[derive(Deserialize)]
struct Back {
    return_to: Option<String>,
}

/// 认证层在身份解析之后调用：`path`（已 canonical）是某个 guard 的登录页、请求是不带 bearer 的 GET、这个 guard 尚未登录、
/// 请求带 session 时，存下 `return_to`，不带或不合格时删掉上一次留下的值。登录页 handler 因此不必自己记。
pub(crate) fn remember_on_login_page<'a>(
    guards: &'a AuthGuards,
    request: &Request,
    path: &str,
    bearer: bool,
    session: Option<&'a Session>,
) -> impl std::future::Future<Output = Result<(), SessionError>> + Send + 'a {
    // future 不借 request：`Request<Body>` 不是 Sync，引用跨 await 会让认证层的 future 不是 Send。
    let target = intended_target(guards, request, path, bearer, session);
    async move {
        match target {
            Some((sessions, session, return_to)) => {
                sessions.store_intended(session, return_to.as_deref()).await
            }
            None => Ok(()),
        }
    }
}

fn intended_target<'a>(
    guards: &'a AuthGuards,
    request: &Request,
    path: &str,
    bearer: bool,
    session: Option<&'a Session>,
) -> Option<(&'a AuthSessions, &'a Session, Option<String>)> {
    let session = session.filter(|_| !bearer && request.method() == Method::GET)?;
    let guard = guards.login_page_guard(path)?;
    let sessions = guards.get(guard.as_str())?;
    let signed_in = request
        .extensions()
        .get::<RequestContext>()
        .is_some_and(|context| context.identity_for(guard.as_str()).is_some());
    if signed_in {
        return None;
    }
    let return_to = Query::<Back>::try_from_uri(request.uri())
        .ok()
        .and_then(|Query(back)| back.return_to);
    Some((sessions, session, return_to))
}

impl AuthSessions {
    /// `return_to` 经 [`return_path`](crate::return_path) 按本 guard 的账户路由校验后存为原地址；`None` 与不合格的地址都删掉上一次留下的值。
    /// 只在存下的值要变时写 session：没有 cookie 又没有要记的地址时不新建记录，爬虫反复打开登录页也不写存储。
    async fn store_intended(
        &self,
        session: &Session,
        return_to: Option<&str>,
    ) -> Result<(), SessionError> {
        let key = intended_key(self.guard());
        let routes = self.account_route_refs();
        let accepted = return_to.and_then(|path| crate::return_path(path, &routes));
        let unchanged = match (session.get_value(&key).await?, accepted) {
            (None, None) => true,
            (Some(stored), Some(path)) => stored.as_str() == Some(path),
            _ => false,
        };
        if unchanged {
            return Ok(());
        }
        match accepted {
            Some(path) => session.insert(&key, path).await?,
            None => {
                session.remove_value(&key).await?;
            }
        }
        session.save().await?;
        Ok(())
    }

    /// 登录成功后调用：取出并删除本 guard 存下的原地址，只用一次；取出时按存入的同一规则再校验（排除登录页与
    /// `with_account_routes` 登记的账户路由），不合格或没有时为 `None`，调用方回落到缺省页。
    pub async fn take_intended(&self, session: &Session) -> Result<Option<String>, SessionError> {
        let Some(stored) = session.remove_value(&intended_key(self.guard())).await? else {
            return Ok(None);
        };
        session.save().await?;
        let routes = self.account_route_refs();
        let accepted = stored
            .as_str()
            .and_then(|path| crate::return_path(path, &routes));
        Ok(accepted.map(str::to_owned))
    }

    pub(crate) fn with_account_routes(mut self, routes: Vec<String>) -> Self {
        self.account_routes = routes.into();
        self
    }

    fn account_route_refs(&self) -> Vec<&str> {
        self.account_routes.iter().map(String::as_str).collect()
    }
}
