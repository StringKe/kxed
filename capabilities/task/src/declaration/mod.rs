use crate::identity::{key_of, RESERVED_TASK_KEY_MAX};
use crate::{TaskMode, TaskRegistrationError, TaskService};
use std::collections::HashMap;
use std::sync::LazyLock;

#[doc(hidden)]
pub type TaskRegister = fn(&TaskService) -> Result<(), TaskRegistrationError>;

#[doc(hidden)]
pub struct TaskDeclaration {
    pub key: u64,
    pub identity: &'static str,
    /// identity 由 `name = ".."` 显式写出；为 false 时取类型名，改类型名即改 identity。
    pub explicit: bool,
    /// 改名前的 identity；每个别名派生的键都指向这条声明。
    pub aliases: &'static [&'static str],
    /// 声明所在的 `module_path!()::TypeName`，只用于冲突诊断。
    pub source: &'static str,
    pub version: u32,
    pub mode: TaskMode,
    /// `TaskSpec::QUEUE`；预检据此判定配置里的队列名都有声明用到。
    pub queue: &'static str,
    pub register: TaskRegister,
}

inventory::collect!(TaskDeclaration);

impl TaskDeclaration {
    /// 主 identity 与全部别名，各带派生键。
    pub fn names(&self) -> impl Iterator<Item = (u64, &'static str)> + '_ {
        std::iter::once((self.key, self.identity))
            .chain(self.aliases.iter().map(|alias| (key_of(alias), *alias)))
    }
}

pub struct Tasks {
    ordered: Vec<&'static TaskDeclaration>,
    by_key: HashMap<u64, &'static TaskDeclaration>,
    by_identity: HashMap<&'static str, &'static TaskDeclaration>,
}

impl Tasks {
    pub fn build(
        declarations: impl IntoIterator<Item = &'static TaskDeclaration>,
    ) -> Result<Self, TaskRegistryError> {
        let mut ordered = Vec::new();
        let mut by_key = HashMap::new();
        let mut by_identity = HashMap::new();
        for declaration in declarations {
            validate(declaration)?;
            for (key, identity) in declaration.names() {
                // 同 identity 必然派生同键，先查 identity 才能报出两处声明的位置。
                if let Some(first) = by_identity.insert(identity, declaration) {
                    return Err(TaskRegistryError::DuplicateIdentity {
                        identity,
                        first_source: first.source,
                        second_source: declaration.source,
                    });
                }
                if let Some(first) = by_key.insert(key, declaration) {
                    return Err(TaskRegistryError::DuplicateKey {
                        key,
                        first: first.identity,
                        second: identity,
                    });
                }
            }
            ordered.push(declaration);
        }
        ordered.sort_unstable_by_key(|declaration| (phase(declaration.mode), declaration.identity));
        Ok(Self {
            ordered,
            by_key,
            by_identity,
        })
    }

    /// 按主键或别名键查找。
    pub fn get(&self, key: u64) -> Option<&'static TaskDeclaration> {
        self.by_key.get(&key).copied()
    }

    pub fn get_by_identity(&self, identity: &str) -> Option<&'static TaskDeclaration> {
        self.by_identity.get(identity).copied()
    }

    pub fn iter(&self) -> impl Iterator<Item = &'static TaskDeclaration> + '_ {
        self.ordered.iter().copied()
    }

    /// 声明用到的队列名，去重排序，`default` 也在内。
    pub fn queues(&self) -> Vec<&'static str> {
        let mut queues: Vec<_> = self
            .ordered
            .iter()
            .map(|declaration| declaration.queue)
            .collect();
        queues.sort_unstable();
        queues.dedup();
        queues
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

fn valid_identity(identity: &str) -> bool {
    !identity.is_empty()
        && identity.len() <= 256
        && identity.is_ascii()
        && !identity.bytes().any(|byte| byte.is_ascii_whitespace())
}

fn validate(declaration: &TaskDeclaration) -> Result<(), TaskRegistryError> {
    for (key, identity) in declaration.names() {
        if key <= RESERVED_TASK_KEY_MAX {
            return Err(TaskRegistryError::ReservedKey { key, identity });
        }
        if !valid_identity(identity) {
            return Err(TaskRegistryError::InvalidIdentity { key, identity });
        }
    }
    if declaration.version == 0 {
        return Err(TaskRegistryError::InvalidVersion {
            key: declaration.key,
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
    #[error("Task key {key} for {identity} is reserved; give the #[task] a different identity")]
    ReservedKey { key: u64, identity: &'static str },
    #[error("Task key {key} is derived by both {first} and {second}; give one of them a different identity")]
    DuplicateKey {
        key: u64,
        first: &'static str,
        second: &'static str,
    },
    #[error("Task identity {identity} is declared twice: {first_source} and {second_source}; give one an explicit identity")]
    DuplicateIdentity {
        identity: &'static str,
        first_source: &'static str,
        second_source: &'static str,
    },
    #[error("Task key {key} has invalid identity {identity}")]
    InvalidIdentity { key: u64, identity: &'static str },
    #[error("Task key {key} for {identity} has version zero")]
    InvalidVersion { key: u64, identity: &'static str },
    #[error("Task declaration {identity} cannot be installed: {source}")]
    Registration {
        identity: &'static str,
        source: TaskRegistrationError,
    },
}

#[cfg(test)]
mod tests;
