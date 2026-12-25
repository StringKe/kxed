use crate::procedure::governance::CallGovernance;
use kxed_core::{GuardName, TaskIdentity, TenantId};
use std::net::IpAddr;
use std::sync::Arc;

/// 待核对的凭据：Livecell 页面与 Tauri 本机执行只持有它，经 [`super::IdentityResolution`] 到认证存储核对后才得到身份。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Credential {
    pub guard: GuardName,
    pub auth_session: Arc<str>,
    pub subject: Arc<str>,
    pub tenant: Option<Arc<str>>,
}

/// 调用从哪里来。`Remote` 与 `Local` 是对外入口，限流与暴露规则一样；`InProcess` 是进程内代码。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Origin {
    /// 网络上的客户端，含 Livecell 浏览器页面；匿名调用按 IP 计数。
    Remote { client_ip: Option<IpAddr> },
    /// 本机 IPC（Tauri）：没有 IP，限流按凭据主体计数。
    Local,
    /// 进程内 `ctx.call`：接受全部 procedure，不限流。
    InProcess,
}

/// 传输随调用带来的元信息，各适配器从自己的帧或请求头里取出后原样交给流水线。
#[derive(Clone, Debug, Default)]
pub struct CallMeta {
    pub idempotency_key: Option<Arc<str>>,
    pub api_version: Option<u32>,
    /// `recent_auth` 用的密码确认 token。
    pub confirmation: Option<Arc<str>>,
    /// 适配器名，进日志与指标：`http`、`sse`、`ws`、`livecell`、`tauri`、`tcp`、`udp`。
    pub transport: &'static str,
}

impl CallMeta {
    /// 版本头缺席时返回 `None`，格式非法时按版本 0 处理。
    #[doc(hidden)]
    pub fn api_version_from_headers(headers: &kxed_core::http::HeaderMap) -> Option<u32> {
        headers.get(crate::procedure::API_HEADER).map(|value| {
            value
                .to_str()
                .ok()
                .and_then(|text| text.trim().parse().ok())
                .unwrap_or(0)
        })
    }
}

/// 调用方：来源、凭据、元信息与调用级治理参数。对外入口的构造在 `host` feature 下，只有宿主 adapter 能造出。
#[derive(Clone, Debug)]
pub struct Caller(
    pub(crate) Source,
    pub(crate) CallMeta,
    pub(crate) CallGovernance,
);

#[derive(Clone, Debug)]
pub(crate) enum Source {
    /// 沿用 ctx 上的身份：进程内调用，或传输层已验证身份的对外入口。
    Ambient(Origin),
    /// 对外入口只带凭据，经 `IdentityResolution` 核对后得到身份。
    Credential(Origin, Credential),
    System {
        tenant: Option<TenantId>,
        on_behalf_of: Option<TaskIdentity>,
    },
    /// dispatch、task 与 resident 位置的执行进程：发起人随载荷带来，按它重跑授权。
    Delegated { who: TaskIdentity },
}

impl Caller {
    /// 与 [`crate::procedure::AppCtxProcedures::call`] 相同：沿用 ctx 请求上下文里的身份，接受全部 procedure，不限流。
    pub fn in_process() -> Self {
        Self(
            Source::Ambient(Origin::InProcess),
            CallMeta::default(),
            CallGovernance::default(),
        )
    }

    pub(crate) fn system(tenant: Option<TenantId>, on_behalf_of: Option<TaskIdentity>) -> Self {
        Self(
            Source::System {
                tenant,
                on_behalf_of,
            },
            CallMeta::default(),
            CallGovernance::default(),
        )
    }

    pub(crate) fn delegated(who: TaskIdentity) -> Self {
        Self(
            Source::Delegated { who },
            CallMeta::default(),
            CallGovernance::default(),
        )
    }

    /// 对外入口：身份已由传输层写进 ctx（HTTP 认证层、Livecell 页面会话）。
    #[cfg(any(test, feature = "procedure-host"))]
    #[doc(hidden)]
    pub fn remote(client_ip: Option<IpAddr>) -> Self {
        Self(
            Source::Ambient(Origin::Remote { client_ip }),
            CallMeta::default(),
            CallGovernance::default(),
        )
    }

    /// 对外入口：只持有凭据，没有凭据时按匿名处理。
    #[cfg(any(test, feature = "procedure-host"))]
    #[doc(hidden)]
    pub fn with_origin(origin: Origin, credential: Option<Credential>) -> Self {
        let source = match credential {
            Some(credential) => Source::Credential(origin, credential),
            None => Source::Ambient(origin),
        };
        Self(source, CallMeta::default(), CallGovernance::default())
    }

    /// [`crate::procedure::Session`] 的调用方：来源已由 `Session::open` 限定为 `Remote` 或 `Local`。
    pub(crate) fn from_session(origin: Origin, credential: Option<Credential>) -> Self {
        let source = match credential {
            Some(credential) => Source::Credential(origin, credential),
            None => Source::Ambient(origin),
        };
        Self(source, CallMeta::default(), CallGovernance::default())
    }

    /// 附加调用级传输元数据。
    #[must_use]
    pub fn with_meta(mut self, meta: CallMeta) -> Self {
        self.1 = meta;
        self
    }

    /// 标记本次调用是否以 `dry_run` 演练模式执行。
    #[must_use]
    pub fn with_dry_run(mut self, dry_run: bool) -> Self {
        self.2.dry_run = dry_run;
        self
    }

    /// 透传乐观锁期望版本号供业务 Procedure 校验。
    #[must_use]
    pub fn with_expected_version(mut self, version: Option<i64>) -> Self {
        self.2.expected_version = version;
        self
    }

    /// 读取调用携带的传输元数据。
    pub fn meta(&self) -> &CallMeta {
        &self.1
    }

    /// 本次调用是否请求 `dry_run` 演练模式。
    pub fn is_dry_run(&self) -> bool {
        self.2.dry_run
    }

    /// 本次调用透传的期望版本号。
    pub fn expected_version(&self) -> Option<i64> {
        self.2.expected_version
    }

    pub(crate) fn effective_governance(&self) -> CallGovernance {
        if matches!(self.origin(), Some(Origin::InProcess)) {
            let ambient = crate::procedure::governance::current();
            CallGovernance {
                dry_run: self.2.dry_run || ambient.dry_run,
                expected_version: self.2.expected_version.or(ambient.expected_version),
            }
        } else {
            self.2
        }
    }

    /// 指标与日志里的来源标签：对外入口按 Remote、Local 区分，进程内与系统调用各有自己的名字。
    pub(crate) fn label(&self) -> &'static str {
        fn of(origin: &Origin) -> &'static str {
            match origin {
                Origin::Remote { .. } => "remote",
                Origin::Local => "local",
                Origin::InProcess => "in_process",
            }
        }
        match &self.0 {
            Source::Ambient(origin) | Source::Credential(origin, _) => of(origin),
            Source::System { .. } => "system",
            Source::Delegated { .. } => "delegated",
        }
    }

    /// 读取非系统、非委托调用的入口来源。
    pub fn origin(&self) -> Option<&Origin> {
        match &self.0 {
            Source::Ambient(origin) | Source::Credential(origin, _) => Some(origin),
            _ => None,
        }
    }

    /// 对外入口（`Remote` 与 `Local`）只接受非 `internal`，并执行入口层（限流、`recent_auth`）。
    pub(crate) fn is_external(&self) -> bool {
        matches!(self.origin(), Some(Origin::Remote { .. } | Origin::Local))
    }

    /// 代用户的系统调用按该用户判定，不受「只接受 internal」限制。
    pub(crate) fn is_system(&self) -> bool {
        matches!(
            self.0,
            Source::System {
                on_behalf_of: None,
                ..
            }
        )
    }

    pub(crate) fn client_ip(&self) -> Option<IpAddr> {
        match self.origin() {
            Some(Origin::Remote { client_ip }) => *client_ip,
            _ => None,
        }
    }
}
