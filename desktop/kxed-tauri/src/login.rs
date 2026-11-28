//! 远程登录态的生命周期：登录、登出、从钥匙串恢复、周期复查与清除。放置冲突校验只在首次连通后做一次，离线启动时推迟到第一次成功的复查；远程返回 401 清登录，网络错误保留快照到期。

use crate::desktop::Desktop;
use kxed_core::{AppErr, SecretString, StatusCode};
use kxed_runtime::procedure::{placement_conflict, RemoteProcedures, RpcRouter, WireOutput};
use serde_json::Value;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio::time::sleep;

/// `idle_timeout` 为零时等待也是零，复查循环会空转占满一个核，间隔至少取这个值。
const MIN_RECHECK: Duration = Duration::from_millis(1);

impl Desktop {
    /// 启动时从钥匙串恢复登录；远程不可达时保留 token，首次连通时由复查补上快照与冲突校验。
    pub async fn restore(&self) -> Result<(), AppErr> {
        let Some(router) = &self.0.router else {
            return Ok(());
        };
        let Some(token) = self.0.keychain.load()? else {
            return Ok(());
        };
        self.adopt(router, token);
        self.refresh().await
    }

    fn adopt(&self, router: &RpcRouter, token: SecretString) {
        router.set_token(Some(token));
        self.0.verified.store(false, Ordering::Release);
        self.0.token_held.store(true, Ordering::Release);
    }

    /// 重新取远程 `session.current`，成功就把快照的到期时间推后一个 `idle_timeout`，还没做过冲突校验时顺带补做。
    /// 远程 401 清登录，网络错误保留快照到期，不当作撤销。
    pub async fn refresh(&self) -> Result<(), AppErr> {
        let (Some(router), Some(session)) = (&self.0.router, &self.0.session) else {
            return Ok(());
        };
        match router.call("session.current", Value::Null).await {
            Ok(WireOutput::Value(current)) => session.accept(&current)?,
            Ok(WireOutput::Stream(_)) => {
                return Err(AppErr::new(
                    StatusCode::BAD_GATEWAY,
                    "the remote session.current returned a stream",
                )
                .with_code("rpc_remote_mismatch"))
            }
            Err(error) if error.status() == StatusCode::UNAUTHORIZED => {
                return Err(self.revoked(error))
            }
            Err(error) => return Err(error),
        }
        self.settle().await
    }

    /// 周期复查的一次：有登录态才取 `session.current`。
    pub async fn recheck(&self) -> Result<(), AppErr> {
        if !self.0.token_held.load(Ordering::Acquire) {
            return Ok(());
        }
        self.refresh().await
    }

    /// 启动嵌入进程时调用的那个复查循环，句柄 abort 即停止。
    pub fn spawn_recheck(&self) -> tauri::async_runtime::JoinHandle<()> {
        let desktop = self.clone();
        tauri::async_runtime::spawn(async move { desktop.recheck_forever().await })
    }

    /// 每隔 `idle_timeout` 的一半复查一次，使快照在用户在线期间持续续期；失败时记录日志并按八分之一周期重试，在快照到期前保留多次重试窗口以容忍瞬时网络抖动。
    async fn recheck_forever(&self) {
        let Some(session) = &self.0.session else {
            return;
        };
        let steady = (session.idle() / 2).max(MIN_RECHECK);
        let retry = (session.idle() / 8).max(MIN_RECHECK);
        let mut wait = steady;
        loop {
            sleep(wait).await;
            wait = match self.recheck().await {
                Ok(()) => steady,
                Err(error) => {
                    tracing::warn!(%error, "the remote session could not be rechecked; retrying before the snapshot expires");
                    retry
                }
            };
        }
    }

    async fn settle(&self) -> Result<(), AppErr> {
        if self.0.verified.load(Ordering::Acquire) {
            return Ok(());
        }
        if let Err(error) = self.verify().await {
            self.forget()?;
            return Err(error);
        }
        self.0.verified.store(true, Ordering::Release);
        Ok(())
    }

    async fn verify(&self) -> Result<(), AppErr> {
        let Some(router) = &self.0.router else {
            return Ok(());
        };
        router.verify_remote().await.map_err(|problems| {
            tracing::error!(%problems, "the procedure placement disagrees with the remote description");
            placement_conflict(problems)
        })
    }

    fn forget(&self) -> Result<(), AppErr> {
        self.0.token_held.store(false, Ordering::Release);
        self.0.verified.store(false, Ordering::Release);
        if let Some(router) = &self.0.router {
            router.set_token(None);
        }
        if let Some(session) = &self.0.session {
            session.clear();
        }
        self.0.keychain.delete()
    }

    /// 远程拒绝了本次登录态：清除本机登录快照，原样向调用方返回该错误。
    fn revoked(&self, error: AppErr) -> AppErr {
        if let Err(cleanup) = self.forget() {
            tracing::error!(%cleanup, "the keychain token could not be deleted after the remote rejected the session");
        }
        error
    }

    pub(crate) async fn sign_in(
        &self,
        router: &RpcRouter,
        name: &str,
        input: Value,
    ) -> Result<Value, AppErr> {
        let WireOutput::Value(mut answer) = router.call(name, input).await? else {
            return Err(AppErr::new(
                StatusCode::BAD_GATEWAY,
                "the remote login returned a stream",
            )
            .with_code("rpc_remote_mismatch"));
        };
        let token = answer
            .as_object_mut()
            .and_then(|fields| fields.remove("token"))
            .and_then(|token| token.as_str().map(str::to_owned));
        let token = token.ok_or_else(|| {
            AppErr::new(
                StatusCode::BAD_GATEWAY,
                "the remote login returned no token",
            )
            .with_code("rpc_remote_mismatch")
        })?;
        self.0.keychain.save(&token)?;
        self.adopt(router, SecretString::from(token));
        self.refresh().await?;
        Ok(answer)
    }

    pub(crate) async fn sign_out(&self, router: &RpcRouter, name: &str) -> Result<Value, AppErr> {
        match router.call(name, Value::Null).await {
            Ok(_) => {}
            Err(error) if error.status() == StatusCode::UNAUTHORIZED => {}
            Err(error) => return Err(error),
        }
        self.forget()?;
        Ok(Value::Null)
    }

    /// 转发远程的调用；远程回 401 说明会话已被撤销，本机登录随之清掉。
    pub(crate) async fn forward(
        &self,
        router: &RpcRouter,
        name: &str,
        input: Value,
        key: Option<&str>,
        confirmation: Option<&str>,
    ) -> Result<WireOutput, AppErr> {
        match router
            .call_with_headers(name, input, key, confirmation)
            .await
        {
            Err(error)
                if error.status() == StatusCode::UNAUTHORIZED
                    && self.0.token_held.load(Ordering::Acquire) =>
            {
                Err(self.revoked(error))
            }
            other => other,
        }
    }
}
