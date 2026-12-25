//! 远程登录态生命周期：登录剥离 token、登出、钥匙串恢复、1/8 周期闪断退避重试与 401 即清。

use crate::host::ClientHost;
use kxed_core::{AppErr, SecretString, StatusCode};
use kxed_runtime::procedure::{RemoteProcedures, RpcRouter, WireOutput, placement_conflict};
use serde_json::Value;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio::time::sleep;

const MIN_RECHECK: Duration = Duration::from_millis(1);

impl ClientHost {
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
                .with_code("rpc_remote_mismatch"));
            }
            Err(error) if error.status() == StatusCode::UNAUTHORIZED => {
                return Err(self.revoked(error));
            }
            Err(error) => return Err(error),
        }
        self.settle().await
    }

    pub async fn recheck(&self) -> Result<(), AppErr> {
        if !self.0.token_held.load(Ordering::Acquire) {
            return Ok(());
        }
        self.refresh().await
    }

    pub fn spawn_recheck(&self) -> tokio::task::JoinHandle<()> {
        let host = self.clone();
        tokio::spawn(async move { host.recheck_forever().await })
    }

    /// 正常每隔 `idle_timeout / 2` 复查；失败时按 `idle_timeout / 8` 退避重试。
    pub async fn recheck_forever(&self) {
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

    pub fn forget(&self) -> Result<(), AppErr> {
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
