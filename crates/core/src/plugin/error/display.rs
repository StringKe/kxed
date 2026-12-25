use super::PluginError;
use std::fmt::{Display, Formatter};

impl Display for PluginError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Message(message) | Self::Config(message) | Self::Capacity(message) => {
                formatter.write_str(message)
            }
            Self::ConfigRejected(error) => match error.code() {
                Some(code) => write!(formatter, "{code}: {error}"),
                None => write!(formatter, "{error}"),
            },
            Self::DuplicatePlugin { plugin } => write!(formatter, "duplicate plugin {plugin}"),
            Self::EmbeddedPluginConflict {
                plugin,
                first,
                second,
            } => write!(
                formatter,
                "plugin {plugin} is registered twice through {first} and {second}; remove the duplicate registration or use a bundle that does not embed {plugin}"
            ),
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
                        write!(
                            formatter,
                            "; {composite} already includes {other}: remove the separately registered {other}, or register {composite} through an entry that does not include {other}"
                        )
                    }
                    None => Ok(()),
                }
            }
            Self::MissingCapability {
                plugin,
                capability,
                hint,
            } => {
                write!(
                    formatter,
                    "plugin {plugin} requires missing capability {capability}"
                )?;
                match hint {
                    Some(hint) => write!(
                        formatter,
                        "; register {} (Cargo feature `{}`)",
                        hint.plugin, hint.feature
                    ),
                    None => Ok(()),
                }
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

fn join_errors(errors: &[PluginError]) -> String {
    errors
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("; ")
}
