//! 登录后回原页，对应 Laravel 的 `redirect()->intended()`：登录页把认证层带来的 `return_to` 校验后按 guard 存进 session，
//! 登录 POST 在 `AuthSessions::login` 之后取出并删除。登录会清空 session 里的匿名数据，本 guard 的这一项随登录保留。

use crate::AuthSessions;
use kxed_core::GuardName;
use kxed_plugin_session::{Session, SessionError};

/// 每个 guard 一项：一个 guard 的登录页存下的原地址不会被另一个 guard 的登录取走。
pub(crate) fn intended_key(guard: &GuardName) -> String {
    format!("kxed.auth.intended.{guard}")
}

impl AuthSessions {
    /// 登录页 GET 调用：`return_to` 经 [`return_path`](crate::return_path) 校验后存为本 guard 的原地址，返回是否存下；
    /// `None` 与不合格的地址都删掉上一次留下的值。`account_routes` 是登录、退出等账户路由，回到它们只会再次登录或立即退出。
    pub async fn remember_intended(
        &self,
        session: &Session,
        return_to: Option<&str>,
        account_routes: &[&str],
    ) -> Result<bool, SessionError> {
        let key = intended_key(self.guard());
        let accepted = return_to.and_then(|path| crate::return_path(path, account_routes));
        match accepted {
            Some(path) => session.insert(&key, path).await?,
            None => {
                session.remove_value(&key).await?;
            }
        }
        session.save().await?;
        Ok(accepted.is_some())
    }

    /// 登录成功后调用：取出并删除本 guard 存下的原地址，只用一次；取出时按同一规则再校验，不合格或没有时为 `None`，
    /// 调用方回落到缺省页。
    pub async fn take_intended(
        &self,
        session: &Session,
        account_routes: &[&str],
    ) -> Result<Option<String>, SessionError> {
        let Some(stored) = session.remove_value(&intended_key(self.guard())).await? else {
            return Ok(None);
        };
        session.save().await?;
        let accepted = stored
            .as_str()
            .and_then(|path| crate::return_path(path, account_routes));
        Ok(accepted.map(str::to_owned))
    }
}
