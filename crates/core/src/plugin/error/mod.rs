mod display;

use super::CapabilityHint;
use crate::request::HttpStage;
use std::fmt::{Display, Formatter};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PluginPhase {
    Register,
    Build,
    Start,
    Ready,
    BeginDrain,
    Drain,
    Shutdown,
}

impl Display for PluginPhase {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Register => "register",
            Self::Build => "build",
            Self::Start => "start",
            Self::Ready => "ready",
            Self::BeginDrain => "begin_drain",
            Self::Drain => "drain",
            Self::Shutdown => "shutdown",
        })
    }
}

#[derive(Debug)]
#[non_exhaustive]
pub enum PluginError {
    Message(String),
    /// 配置判定没有通过。启动因它失败时进程以 78 退出，与 `config check` 对同一份配置的结论一致。
    Config(String),
    DuplicatePlugin {
        plugin: &'static str,
    },
    /// 某插件既单独注册又被组合插件经 `embedded_plugins()` 内嵌，或被两个组合插件同时内嵌。
    EmbeddedPluginConflict {
        plugin: &'static str,
        first: &'static str,
        second: &'static str,
    },
    MissingDependency {
        plugin: &'static str,
        dependency: &'static str,
    },
    /// `composite` 是其中内嵌了另一方的组合 plugin（见 [`Plugin::embedded_plugins`](crate::plugin::Plugin::embedded_plugins)），报错据此给出改法。
    DuplicateCapability {
        capability: &'static str,
        first: &'static str,
        second: &'static str,
        composite: Option<&'static str>,
    },
    MissingCapability {
        plugin: &'static str,
        capability: &'static str,
        hint: Option<CapabilityHint>,
    },
    DependencyCycle {
        plugins: Vec<&'static str>,
    },
    DuplicateState {
        state: &'static str,
        first: &'static str,
        second: &'static str,
    },
    MissingState {
        state: &'static str,
    },
    StateClosed {
        state: &'static str,
    },
    InactiveContext {
        plugin: &'static str,
        phase: PluginPhase,
    },
    /// `PluginRun` 由 `start` 与 `ready` 共用，只属于其中一个阶段的操作在另一个阶段调用。
    WrongPhase {
        plugin: &'static str,
        operation: &'static str,
        phase: PluginPhase,
        expected: PluginPhase,
    },
    DuplicateHttpStage {
        stage: HttpStage,
        first: &'static str,
        second: &'static str,
    },
    DuplicateHttpRegistration {
        plugin: &'static str,
        stage: HttpStage,
    },
    HttpPipelineSealed {
        plugin: &'static str,
    },
    HttpPipelineAlreadySealed,
    InvalidLifecycle {
        operation: &'static str,
        state: &'static str,
    },
    Lifecycle {
        plugin: &'static str,
        phase: PluginPhase,
        source: Box<PluginError>,
    },
    LifecycleTimeout {
        plugin: &'static str,
        phase: PluginPhase,
        timeout: Duration,
    },
    Rollback {
        primary: Box<PluginError>,
        errors: Vec<PluginError>,
    },
    Shutdown {
        errors: Vec<PluginError>,
    },
    Registration {
        errors: Vec<PluginError>,
    },
    TaskFailed {
        plugin: &'static str,
        task: String,
        message: String,
    },
    TaskTimeout {
        plugin: &'static str,
        timeout: Duration,
    },
    /// 托管任务或进程 blocking 队列已满：容量拒绝，稍后重试即可，不表示 plugin 已关闭。
    Capacity(String),
    /// 配置判定没有通过，且命令与 HTTP 入口对同一问题返回这个 `AppErr`：启动失败带同一个 code，进程以 78 退出。
    ConfigRejected(crate::AppErr),
}

impl PluginError {
    pub fn message(message: impl Into<String>) -> Self {
        Self::Message(message.into())
    }

    /// 依赖返回的错误加上 plugin 自己的上下文，写作 `.map_err(|error| PluginError::context("articles migration", error))?`。
    pub fn context(context: impl Display, error: impl Display) -> Self {
        Self::Message(format!("{context}: {error}"))
    }

    /// 配置判定没有通过，写作 `PluginError::config("orders.limit must be at least 1")`；`ConfigError` 经 `?` 转成它。
    pub fn config(message: impl Display) -> Self {
        Self::Config(message.to_string())
    }

    /// 配置判定没有通过，且命令与 HTTP 入口对同一问题返回这个 `AppErr`：`PluginError::config_rejected(placement_conflict(..))`。
    #[must_use]
    pub fn config_rejected(error: crate::AppErr) -> Self {
        Self::ConfigRejected(error)
    }

    /// 启动失败沿生命周期与回滚包装找到的 [`PluginError::ConfigRejected`]，测试与运维据它的 code 判定。
    pub fn app_err(&self) -> Option<&crate::AppErr> {
        match self {
            Self::ConfigRejected(error) => Some(error),
            Self::Lifecycle { source, .. } => source.app_err(),
            Self::Rollback { primary, .. } => primary.app_err(),
            Self::Registration { errors } => errors.iter().find_map(Self::app_err),
            _ => None,
        }
    }

    /// 给 `start` 里才能下结论的配置判定标上配置类别，文案不变：`verify(&config).map_err(PluginError::into_config)?`。
    /// [`Plugin::check_config`](crate::plugin::Plugin::check_config) 的结论由框架在 `build` 阶段给出，不需要它。
    #[must_use]
    pub fn into_config(self) -> Self {
        match self {
            Self::Message(message) => Self::Config(message),
            other => other,
        }
    }

    /// 配置与装配一类的失败：配置判定、plugin 的注册与依赖图、不连外部服务的同步 `build` 阶段。
    /// 同一份配置重试不会变好，启动因它失败时进程以 78 退出；`start` 之后的失败只有标成 [`PluginError::Config`] 才算。
    pub fn is_configuration(&self) -> bool {
        match self {
            Self::Config(_)
            | Self::ConfigRejected(_)
            | Self::DuplicatePlugin { .. }
            | Self::EmbeddedPluginConflict { .. }
            | Self::MissingDependency { .. }
            | Self::DuplicateCapability { .. }
            | Self::MissingCapability { .. }
            | Self::DependencyCycle { .. }
            | Self::DuplicateState { .. }
            | Self::DuplicateHttpStage { .. }
            | Self::DuplicateHttpRegistration { .. } => true,
            Self::Lifecycle { phase, source, .. } => {
                matches!(phase, PluginPhase::Register | PluginPhase::Build)
                    || source.is_configuration()
            }
            Self::Rollback { primary, .. } => primary.is_configuration(),
            Self::Registration { errors } => !errors.is_empty(),
            _ => false,
        }
    }

    pub(crate) fn lifecycle(plugin: &'static str, phase: PluginPhase, source: PluginError) -> Self {
        Self::Lifecycle {
            plugin,
            phase,
            source: Box::new(source),
        }
    }
}

impl std::error::Error for PluginError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Lifecycle { source, .. } => Some(source),
            Self::Rollback { primary, .. } => Some(primary),
            _ => None,
        }
    }
}

impl From<String> for PluginError {
    fn from(value: String) -> Self {
        Self::Message(value)
    }
}

impl From<&str> for PluginError {
    fn from(value: &str) -> Self {
        Self::Message(value.to_owned())
    }
}

impl From<crate::ConfigError> for PluginError {
    fn from(error: crate::ConfigError) -> Self {
        Self::Config(error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::{PluginError, PluginPhase};
    use std::time::Duration;

    #[test]
    fn context_prefixes_the_dependency_error() {
        let io = std::io::Error::other("disk full");
        let error = PluginError::context("articles migration", io);
        assert!(
            matches!(&error, PluginError::Message(text) if text == "articles migration: disk full")
        );
        assert!(error.to_string().contains("articles migration: disk full"));
    }

    fn during(phase: PluginPhase, source: PluginError) -> PluginError {
        PluginError::lifecycle("orders", phase, source)
    }

    #[test]
    fn a_rejected_configuration_keeps_its_app_err_through_the_lifecycle() {
        let conflict = crate::AppErr::new(
            crate::http::StatusCode::INTERNAL_SERVER_ERROR,
            "prefix `fs.` matches nothing",
        )
        .with_code("rpc_placement_conflict");
        let error = PluginError::Rollback {
            primary: Box::new(during(
                PluginPhase::Start,
                PluginError::config_rejected(conflict.clone()),
            )),
            errors: Vec::new(),
        };
        assert!(error.is_configuration());
        assert_eq!(error.app_err(), Some(&conflict));
        assert!(
            error
                .to_string()
                .contains("rpc_placement_conflict: prefix `fs.` matches nothing"),
            "{error}"
        );
        assert_eq!(PluginError::config("orders.limit is 0").app_err(), None);
    }

    /// 配置类别跟着错误走：标过的判定在任何阶段都算，`build` 阶段整体算，`start` 里没标的连接失败不算；文案不因类别改变。
    #[test]
    fn configuration_failures_keep_their_category_through_the_lifecycle() {
        let verdict = PluginError::message("cache.capacity must be at least 1").into_config();
        assert_eq!(verdict.to_string(), "cache.capacity must be at least 1");
        assert!(verdict.is_configuration());
        assert!(during(PluginPhase::Start, verdict).is_configuration());
        assert!(PluginError::from(crate::ConfigError::Unavailable).is_configuration());
        assert!(PluginError::config("orders.limit is 0").is_configuration());

        let refused = || PluginError::message("redis connection failed");
        assert!(!refused().is_configuration());
        assert!(!during(PluginPhase::Start, refused()).is_configuration());
        assert!(during(PluginPhase::Build, refused()).is_configuration());
        let timeout = PluginError::LifecycleTimeout {
            plugin: "orders",
            phase: PluginPhase::Start,
            timeout: Duration::from_secs(1),
        };
        assert!(!timeout.is_configuration());

        let missing = PluginError::MissingDependency {
            plugin: "orders",
            dependency: "SeaOrmPlugin",
        };
        assert!(missing.is_configuration());
        let rolled_back = PluginError::Rollback {
            primary: Box::new(during(PluginPhase::Build, refused())),
            errors: vec![refused()],
        };
        assert!(rolled_back.is_configuration());
        let capacity = PluginError::Capacity("blocking queue is full".to_owned()).into_config();
        assert!(matches!(capacity, PluginError::Capacity(_)));
    }
}
