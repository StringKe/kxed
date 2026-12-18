//! `RpcRouter`：配置了 `rpc.remote` 时的放置表与转发。名字匹配 `rpc.local` 前缀的在本机执行，其余对外 procedure 带本机保管的 token 转发远程；`ctx.call`、`/_rpc` 与 Tauri IPC 都经 `kxed-runtime::procedure` 的 `ProcedurePlacement` 查同一张表。

mod http;

use super::config::RpcConfig;
use super::document::names as registered;
use super::summary;
use crate::procedure::{
    CallRequest, Delivery, ProcedureDescriptor, ProcedureKind, RemoteProcedures, WireOutput,
};
use futures_util::future::BoxFuture;
use kxed_core::{AppCtx, AppErr, SecretString};
use serde_json::Value;
use std::collections::BTreeSet;
use std::sync::{Arc, RwLock};

/// 一个名字的执行地点。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placement {
    Local,
    Remote,
}

/// 克隆共享同一个 token：AppState 里的放置表与桌面胶水持有的句柄看到同一次登录。
#[derive(Clone)]
pub struct RpcRouter {
    remote: String,
    config: RpcConfig,
    api_version: u32,
    http: reqwest::Client,
    token: Arc<RwLock<Option<SecretString>>>,
}

impl RpcRouter {
    /// `config.remote` 必须已配置；`api_version` 写进转发请求的 `X-Kxed-Api`，与生成的客户端同一语义。
    pub fn new(config: &RpcConfig, api_version: u32) -> Result<Self, String> {
        let remote = config
            .remote
            .as_deref()
            .ok_or("rpc: RpcRouter needs rpc.remote")?;
        let options = crate::http_client::OutboundHttpOptions::default();
        let http = crate::http_client::build_client(&options)
            .map_err(|error| format!("rpc: the HTTP client cannot start: {error}"))?;
        Ok(Self {
            remote: remote.trim_end_matches('/').to_owned(),
            config: config.clone(),
            api_version,
            http,
            token: Arc::new(RwLock::new(None)),
        })
    }

    /// 与 `./app rpc list` 的 placement 列同一个判定（[`RpcConfig::is_local`]）。
    pub fn placement(&self, name: &str) -> Placement {
        if self.config.is_local(name) {
            Placement::Local
        } else {
            Placement::Remote
        }
    }

    /// `rpc.remote`，不带结尾的 `/`。
    pub fn remote(&self) -> &str {
        &self.remote
    }

    /// 没有任何 `rpc.local` 前缀：全部名字都转发，本机不执行业务 procedure。
    pub fn is_remote_only(&self) -> bool {
        self.config.local.is_empty()
    }

    /// 登录成功后写入，登出时清空；token 只在本进程内，不经 IPC 返回给页面。
    pub fn set_token(&self, token: Option<SecretString>) {
        *self
            .token
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = token;
    }

    fn token(&self) -> Option<SecretString> {
        self.token
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// 启动期核对：每个 `local` 前缀至少匹配一个已注册的对外 procedure，写错的前缀不会悄悄把调用全部转发出去。
    pub fn check_local(&self) -> Result<(), String> {
        let unmatched = summary::unmatched_prefixes(&self.config);
        if unmatched.is_empty() {
            Ok(())
        } else {
            Err(summary::unmatched_message(&unmatched))
        }
    }

    /// 首次登录后对照远程描述：本机前缀下的名字远程也有时要求改名；既不在本机前缀下、远程也没有的名字是误链接。
    pub async fn verify_remote(&self) -> Result<(), String> {
        let describe = self
            .get("/_rpc/_describe")
            .await
            .map_err(|error| format!("rpc: the remote description is unavailable: {error}"))?;
        let remote: BTreeSet<String> = describe["procedures"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|procedure| procedure["name"].as_str().map(str::to_owned))
            .collect();
        let mut problems = Vec::new();
        for name in registered() {
            match (self.placement(name), remote.contains(name)) {
                (Placement::Local, true) => problems.push(format!("`{name}` runs locally under rpc.local but the remote also has it; rename one of them")),
                (Placement::Remote, false) => problems.push(format!("`{name}` is linked into this binary, matches no rpc.local prefix and the remote does not have it")),
                _ => {}
            }
        }
        if problems.is_empty() {
            Ok(())
        } else {
            Err(problems.join("; "))
        }
    }
}

impl RemoteProcedures for RpcRouter {
    fn is_remote(&self, name: &str) -> bool {
        self.placement(name) == Placement::Remote
    }

    fn call(&self, name: &str, input: Value) -> BoxFuture<'static, Result<WireOutput, AppErr>> {
        let router = self.clone();
        let name = name.to_owned();
        Box::pin(async move { router.call_keyed(&name, input, None).await })
    }
}

impl RpcRouter {
    pub(in crate::procedure) fn for_subscription(
        ctx: &AppCtx,
        descriptor: &ProcedureDescriptor,
    ) -> Option<Arc<Self>> {
        if descriptor.kind != ProcedureKind::Subscription || descriptor.internal {
            return None;
        }
        let router = ctx.state::<Self>()?;
        let remote = crate::procedure::placement::forwarded(ctx, descriptor.name)?;
        Arc::ptr_eq(&remote, &(router.clone() as Arc<dyn RemoteProcedures>)).then_some(router)
    }

    pub(in crate::procedure) async fn subscribe(
        &self,
        descriptor: &ProcedureDescriptor,
        request: CallRequest,
    ) -> Result<WireOutput, AppErr> {
        let cursor = match (
            descriptor.delivery,
            request.resume_from,
            request.resume_epoch,
        ) {
            (Delivery::Reliable, Some(seq), Some(epoch)) => {
                if !super::http::valid_epoch(&epoch) {
                    return Err(AppErr::bad_request("invalid subscription epoch")
                        .with_code("invalid_last_event_id"));
                }
                Some(format!("{epoch}:{seq}"))
            }
            (Delivery::Reliable, Some(seq), None) => Some(seq.to_string()),
            _ => None,
        };
        match self
            .post(descriptor.name, request.input, None, None, cursor)
            .await?
        {
            WireOutput::Value(_) => Err(crate::procedure::placement::shape_mismatch(
                "expected a subscription stream",
            )),
            stream => Ok(stream),
        }
    }

    /// 转发一次调用并带上页面送来的 `Idempotency-Key`：远程的 task 位置据此去重，转发不改写键。
    pub async fn call_keyed(
        &self,
        name: &str,
        input: Value,
        key: Option<&str>,
    ) -> Result<WireOutput, AppErr> {
        self.call_with_headers(name, input, key, None).await
    }

    /// 转发一次调用并带上 `Idempotency-Key` 与近期认证确认令牌 `X-Password-Confirmation`。
    pub async fn call_with_headers(
        &self,
        name: &str,
        input: Value,
        key: Option<&str>,
        confirmation: Option<&str>,
    ) -> Result<WireOutput, AppErr> {
        self.post(name, input, key, confirmation, None).await
    }
}
