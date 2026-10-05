use crate::identity::RESERVED_TASK_KIND_MAX;
use crate::{TaskMode, TaskRegistrationError, TaskService};
use std::collections::HashMap;
use std::sync::LazyLock;

#[doc(hidden)]
pub type TaskRegister = fn(&TaskService) -> Result<(), TaskRegistrationError>;

#[doc(hidden)]
pub struct TaskDeclaration {
    pub kind: u16,
    pub identity: &'static str,
    /// 声明所在的 `module_path!()::TypeName`，只用于冲突诊断。
    pub source: &'static str,
    pub version: u32,
    pub mode: TaskMode,
    pub register: TaskRegister,
}

inventory::collect!(TaskDeclaration);

pub struct Tasks {
    ordered: Vec<&'static TaskDeclaration>,
    by_kind: HashMap<u16, &'static TaskDeclaration>,
    by_identity: HashMap<&'static str, &'static TaskDeclaration>,
}

impl Tasks {
    pub fn build(
        declarations: impl IntoIterator<Item = &'static TaskDeclaration>,
    ) -> Result<Self, TaskRegistryError> {
        let mut ordered = Vec::new();
        let mut by_kind = HashMap::new();
        let mut by_identity = HashMap::new();
        for declaration in declarations {
            validate(declaration)?;
            // 同 identity 必然派生同 kind，先查 identity 才能报出两处声明的位置。
            if let Some(first) = by_identity.insert(declaration.identity, declaration) {
                return Err(TaskRegistryError::DuplicateIdentity {
                    identity: declaration.identity,
                    first_source: first.source,
                    second_source: declaration.source,
                });
            }
            if let Some(first) = by_kind.insert(declaration.kind, declaration) {
                return Err(TaskRegistryError::DuplicateKind {
                    kind: declaration.kind,
                    first: first.identity,
                    second: declaration.identity,
                });
            }
            ordered.push(declaration);
        }
        ordered.sort_unstable_by_key(|declaration| (phase(declaration.mode), declaration.identity));
        Ok(Self {
            ordered,
            by_kind,
            by_identity,
        })
    }

    pub fn get(&self, kind: u16) -> Option<&'static TaskDeclaration> {
        self.by_kind.get(&kind).copied()
    }

    pub fn get_by_identity(&self, identity: &str) -> Option<&'static TaskDeclaration> {
        self.by_identity.get(identity).copied()
    }

    pub fn iter(&self) -> impl Iterator<Item = &'static TaskDeclaration> + '_ {
        self.ordered.iter().copied()
    }

    pub fn is_empty(&self) -> bool {
        self.ordered.is_empty()
    }

    pub fn len(&self) -> usize {
        self.ordered.len()
    }

    pub(crate) fn install(&self, service: &TaskService) -> Result<(), TaskRegistryError> {
        for declaration in &self.ordered {
            (declaration.register)(service).map_err(|source| TaskRegistryError::Registration {
                identity: declaration.identity,
                source,
            })?;
        }
        Ok(())
    }
}

fn validate(declaration: &TaskDeclaration) -> Result<(), TaskRegistryError> {
    if declaration.kind <= RESERVED_TASK_KIND_MAX {
        return Err(TaskRegistryError::ReservedKind {
            kind: declaration.kind,
            identity: declaration.identity,
        });
    }
    if declaration.identity.is_empty()
        || declaration.identity.len() > 256
        || !declaration.identity.is_ascii()
        || declaration
            .identity
            .bytes()
            .any(|byte| byte.is_ascii_whitespace())
    {
        return Err(TaskRegistryError::InvalidIdentity {
            kind: declaration.kind,
            identity: declaration.identity,
        });
    }
    if declaration.version == 0 {
        return Err(TaskRegistryError::InvalidVersion {
            kind: declaration.kind,
            identity: declaration.identity,
        });
    }
    Ok(())
}

const fn phase(mode: TaskMode) -> u8 {
    match mode {
        TaskMode::Normal => 0,
        TaskMode::Map | TaskMode::MapReduce => 1,
    }
}

static TASKS: LazyLock<Result<Tasks, TaskRegistryError>> =
    LazyLock::new(|| Tasks::build(inventory::iter::<TaskDeclaration>));

pub fn validate_registry() -> Result<&'static Tasks, TaskRegistryError> {
    TASKS.as_ref().map_err(Clone::clone)
}

#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TaskRegistryError {
    #[error(
        "Task kind {kind} for {identity} is reserved; specify a distinct non-reserved #[task] kind"
    )]
    ReservedKind { kind: u16, identity: &'static str },
    #[error("Task kind {kind} is declared by both {first} and {second}; specify a distinct non-reserved #[task] kind")]
    DuplicateKind {
        kind: u16,
        first: &'static str,
        second: &'static str,
    },
    #[error("Task identity {identity} is declared twice: {first_source} and {second_source}; give one an explicit identity")]
    DuplicateIdentity {
        identity: &'static str,
        first_source: &'static str,
        second_source: &'static str,
    },
    #[error("Task kind {kind} has invalid identity {identity}")]
    InvalidIdentity { kind: u16, identity: &'static str },
    #[error("Task kind {kind} for {identity} has version zero")]
    InvalidVersion { kind: u16, identity: &'static str },
    #[error("Task declaration {identity} cannot be installed: {source}")]
    Registration {
        identity: &'static str,
        source: TaskRegistrationError,
    },
}

#[cfg(test)]
mod tests;
