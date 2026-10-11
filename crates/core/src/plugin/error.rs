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
    DuplicatePlugin {
        plugin: &'static str,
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
}

impl PluginError {
    pub fn message(message: impl Into<String>) -> Self {
        Self::Message(message.into())
    }

    /// 依赖返回的错误加上 plugin 自己的上下文，写作 `.map_err(|error| PluginError::context("articles migration", error))?`。
    pub fn context(context: impl Display, error: impl Display) -> Self {
        Self::Message(format!("{context}: {error}"))
    }

    pub(crate) fn lifecycle(plugin: &'static str, phase: PluginPhase, source: PluginError) -> Self {
        Self::Lifecycle {
            plugin,
            phase,
            source: Box::new(source),
        }
    }
}

impl Display for PluginError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Message(message) | Self::Capacity(message) => formatter.write_str(message),
            Self::DuplicatePlugin { plugin } => write!(formatter, "duplicate plugin {plugin}"),
            Self::MissingDependency { plugin, dependency } => {
                write!(
                    formatter,
                    "plugin {plugin} requires missing plugin {dependency}"
                )
            }
            Self::DuplicateCapability {
                capability,
                first,
                second,
                composite,
            } => {
                write!(
                    formatter,
                    "plugin capability {capability} is provided by both {first} and {second}"
                )?;
                match composite {
                    Some(composite) => {
                        let other = if composite == first { second } else { first };
                        write!(formatter, "; {composite} already includes {other}: remove the separately registered {other}, or register {composite} through an entry that does not include {other}")
                    }
                    None => Ok(()),
                }
            }
            Self::MissingCapability { plugin, capability } => {
                write!(
                    formatter,
                    "plugin {plugin} requires missing capability {capability}"
                )
            }
            Self::DependencyCycle { plugins } => {
                write!(
                    formatter,
                    "plugin dependency cycle: {}",
                    plugins.join(" -> ")
                )
            }
            Self::DuplicateState {
                state,
                first,
                second,
            } => write!(
                formatter,
                "plugin state {state} is provided by both {first} and {second}"
            ),
            Self::MissingState { state } => write!(formatter, "plugin state {state} is missing"),
            Self::StateClosed { state } => {
                write!(
                    formatter,
                    "plugin state {state} cannot be provided after startup"
                )
            }
            Self::InactiveContext { plugin, phase } => {
                write!(
                    formatter,
                    "plugin {plugin} {phase} context is no longer active"
                )
            }
            Self::WrongPhase {
                plugin,
                operation,
                phase,
                expected,
            } => write!(
                formatter,
                "plugin {plugin} called {operation} during {phase}; it is only allowed during {expected}"
            ),
            Self::DuplicateHttpStage {
                stage,
                first,
                second,
            } => write!(
                formatter,
                "HTTP stage {stage:?} is registered by both {first} and {second}"
            ),
            Self::DuplicateHttpRegistration { plugin, stage } => write!(
                formatter,
                "plugin {plugin} registered HTTP stage {stage:?} more than once"
            ),
            Self::HttpPipelineSealed { plugin } => {
                write!(
                    formatter,
                    "plugin {plugin} cannot modify the sealed HTTP pipeline"
                )
            }
            Self::HttpPipelineAlreadySealed => {
                formatter.write_str("HTTP pipeline is already sealed")
            }
            Self::InvalidLifecycle { operation, state } => {
                write!(formatter, "cannot {operation} plugin manager while {state}")
            }
            Self::Lifecycle {
                plugin,
                phase,
                source,
            } => write!(formatter, "plugin {plugin} failed during {phase}: {source}"),
            Self::LifecycleTimeout {
                plugin,
                phase,
                timeout,
            } => write!(
                formatter,
                "plugin {plugin} exceeded {timeout:?} during {phase}"
            ),
            Self::Rollback { primary, errors } => write!(
                formatter,
                "{primary}; rollback also failed: {}",
                join_errors(errors)
            ),
            Self::Shutdown { errors } => {
                write!(formatter, "plugin shutdown failed: {}", join_errors(errors))
            }
            Self::Registration { errors } => {
                write!(
                    formatter,
                    "plugin registration failed: {}",
                    join_errors(errors)
                )
            }
            Self::TaskFailed {
                plugin,
                task,
                message,
            } => write!(formatter, "plugin {plugin} task {task} failed: {message}"),
            Self::TaskTimeout { plugin, timeout } => {
                write!(formatter, "plugin {plugin} tasks exceeded {timeout:?}")
            }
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

fn join_errors(errors: &[PluginError]) -> String {
    errors
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("; ")
}

#[cfg(test)]
mod tests {
    use super::PluginError;

    #[test]
    fn context_prefixes_the_dependency_error() {
        let io = std::io::Error::other("disk full");
        let error = PluginError::context("articles migration", io);
        assert!(
            matches!(&error, PluginError::Message(text) if text == "articles migration: disk full")
        );
        assert!(error.to_string().contains("articles migration: disk full"));
    }
}
