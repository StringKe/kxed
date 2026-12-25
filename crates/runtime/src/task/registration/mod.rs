use crate::task::task_id::{RESERVED_TASK_KEY_MAX, key_of};
use crate::task::{TaskMode, TaskRegisterError, TaskService, TaskServiceError};
use std::collections::HashMap;
use std::sync::LazyLock;

#[doc(hidden)]
pub type TaskRegister = fn(&TaskService) -> Result<(), TaskRegisterError>;

#[doc(hidden)]
pub struct TaskRegistration {
    pub key: u64,
    pub name: &'static str,
    /// 名字由 `name = ".."` 显式写出；为 false 时取类型名，改类型名即改名字。
    pub explicit: bool,
    /// 声明绑定的别名列表；每个别名及其派生键均解析至当前声明。
    pub aliases: &'static [&'static str],
    /// 声明所在的 `module_path!()::TypeName`，只用于冲突诊断。
    pub source: &'static str,
    pub version: u32,
    pub mode: TaskMode,
    /// `TaskSpec::QUEUE`；预检据此判定配置里的队列名都有声明用到。
    pub queue: &'static str,
    /// `TaskSpec::RETRY` 与 `TaskSpec::DEAD_LETTER`；预检据此指出重试耗尽后不留存的声明。
    pub retry: crate::task::RetryPolicy,
    pub dead_letter: bool,
    /// `TaskSpec::ENCRYPTED`；预检与启动据此要求配置 `app.key`。
    pub encrypted: bool,
    pub register: TaskRegister,
    /// `TaskSpec::storage_refusal`；没有持久存储时预检与注册据此给出同一个错误。
    pub storage_refusal: fn() -> Option<TaskRegisterError>,
}

inventory::collect!(TaskRegistration);

impl TaskRegistration {
    /// 主名字与全部别名，各带派生键。
    pub fn names(&self) -> impl Iterator<Item = (u64, &'static str)> + '_ {
        std::iter::once((self.key, self.name))
            .chain(self.aliases.iter().map(|alias| (key_of(alias), *alias)))
    }
}

pub struct Tasks {
    ordered: Vec<&'static TaskRegistration>,
    by_key: HashMap<u64, &'static TaskRegistration>,
    by_name: HashMap<&'static str, &'static TaskRegistration>,
}

impl Tasks {
    pub fn build(
        declarations: impl IntoIterator<Item = &'static TaskRegistration>,
    ) -> Result<Self, TaskRegistryError> {
        let mut ordered = Vec::new();
        let mut by_key = HashMap::new();
        let mut by_name = HashMap::new();
        for declaration in declarations {
            validate(declaration)?;
            for (key, name) in declaration.names() {
                // 同名必然派生同键，先查名字才能报出两处声明的位置。
                if let Some(first) = by_name.insert(name, declaration) {
                    return Err(TaskRegistryError::DuplicateName {
                        name,
                        first_source: first.source,
                        second_source: declaration.source,
                    });
                }
                if let Some(first) = by_key.insert(key, declaration) {
                    return Err(TaskRegistryError::DuplicateKey {
                        key,
                        first: first.name,
                        second: name,
                    });
                }
            }
            ordered.push(declaration);
        }
        ordered.sort_unstable_by_key(|declaration| (phase(declaration.mode), declaration.name));
        Ok(Self {
            ordered,
            by_key,
            by_name,
        })
    }

    /// 按主键或别名键查找。
    pub fn get(&self, key: u64) -> Option<&'static TaskRegistration> {
        self.by_key.get(&key).copied()
    }

    /// 按名字或别名查找。
    pub fn get_by_name(&self, name: &str) -> Option<&'static TaskRegistration> {
        self.by_name.get(name).copied()
    }

    pub fn iter(&self) -> impl Iterator<Item = &'static TaskRegistration> + '_ {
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

    /// 配置的队列与 `routes` 都要对上声明：拼错的队列名、不存在或不是 Normal 的 Task 名、没有声明的目标队列，预检与启动给出同一个错误。
    pub fn check_queues(
        &self,
        settings: &crate::task::TaskSettings,
    ) -> Result<(), TaskServiceError> {
        let queues = self.queues();
        if let Some(queue) = settings.undeclared_queue(&queues) {
            return Err(TaskServiceError::UndeclaredQueue(queue.to_owned()));
        }
        for (task, queue) in &settings.routes {
            let normal = self.get_by_name(task).is_some_and(|declaration| {
                declaration.name == task && declaration.mode == TaskMode::Normal
            });
            let declared =
                queue == crate::task::DEFAULT_TASK_QUEUE || queues.contains(&queue.as_str());
            if !normal || !declared {
                return Err(TaskServiceError::UndeclaredRoute {
                    task: task.clone(),
                    queue: queue.clone(),
                });
            }
        }
        Ok(())
    }

    /// 有 `#[task(encrypted)]` 声明而没有 `app.key` 时给出列出这些声明的错误；预检与启动调用同一个判定。
    pub fn check_encryption(&self, has_app_key: bool) -> Result<(), String> {
        let encrypted: Vec<&str> = self
            .ordered
            .iter()
            .filter(|declaration| declaration.encrypted)
            .map(|declaration| declaration.name)
            .collect();
        if encrypted.is_empty() || has_app_key {
            return Ok(());
        }
        Err(format!(
            "Tasks {} are declared #[task(encrypted)] and need app.key to encrypt their input; set app.key (KXED__APP__KEY) to the output of `openssl rand 64 | base64 | tr -d '\\n'`",
            encrypted.join(", ")
        ))
    }

    /// 声明了重试的 Normal Task 里失败后留不住或重试不到的那些；`durable` 为 false 时死信本就不可用，不算缺失。
    pub fn retention_warnings(&self, durable: bool) -> RetentionWarnings {
        let mut warnings = RetentionWarnings::default();
        for declaration in &self.ordered {
            if declaration.mode != TaskMode::Normal || declaration.retry.max_attempts() <= 1 {
                continue;
            }
            if durable && !declaration.dead_letter {
                warnings.unretained.push(declaration.name);
            }
            if !declaration.retry.is_idempotent() {
                warnings.settled_only.push(declaration.name);
            }
        }
        warnings
    }

    /// `config check` 预检与启动走同一个入口，同一份声明得到同样的 warn。
    pub fn warn_retention(&self, durable: bool) {
        let RetentionWarnings {
            unretained,
            settled_only,
        } = self.retention_warnings(durable);
        if !unretained.is_empty() {
            let tasks = unretained.join(", ");
            tracing::warn!(tasks = %tasks, "these Tasks declare retry without dead_letter: after the last attempt the failure is kept only for tasks.results.ttl; add dead_letter to #[task(..)] to keep failed runs for `task dead list` and `task dead retry`");
        }
        if !settled_only.is_empty() {
            let tasks = settled_only.join(", ");
            tracing::warn!(tasks = %tasks, "these Tasks retry without RetryPolicy::idempotent(): a failure whose outcome is unknown ends the Task instead of retrying; use retry = \"at_least_once\" or .idempotent() when the handler is safe to run twice");
        }
    }

    pub fn is_empty(&self) -> bool {
        self.ordered.is_empty()
    }

    pub fn len(&self) -> usize {
        self.ordered.len()
    }

    /// 没有持久存储时第一条需要它的声明；`TaskPlugin` 的 build 与 `config check` 预检都调它，两处结论相同。
    pub fn refuse_without_storage(&self) -> Result<(), TaskRegistryError> {
        for declaration in &self.ordered {
            if let Some(source) = (declaration.storage_refusal)() {
                let name = declaration.name;
                return Err(TaskRegistryError::Registration { name, source });
            }
        }
        Ok(())
    }

    pub(crate) fn install(&self, service: &TaskService) -> Result<(), TaskRegistryError> {
        for declaration in &self.ordered {
            (declaration.register)(service).map_err(|source| TaskRegistryError::Registration {
                name: declaration.name,
                source,
            })?;
        }
        Ok(())
    }
}

/// 声明层面的失败留存提示，各列出声明名，按名字排序。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RetentionWarnings {
    /// 设了重试却没有 `dead_letter`：重试耗尽后的失败只按 `tasks.results.ttl` 留存，不进死信。
    pub unretained: Vec<&'static str>,
    /// 重试策略不是 `idempotent()` 档：结果未知的失败不会重试。
    pub settled_only: Vec<&'static str>,
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 256
        && name.is_ascii()
        && !name.bytes().any(|byte| byte.is_ascii_whitespace())
}

fn validate(declaration: &TaskRegistration) -> Result<(), TaskRegistryError> {
    for (key, name) in declaration.names() {
        if key <= RESERVED_TASK_KEY_MAX {
            return Err(TaskRegistryError::ReservedKey { key, name });
        }
        if !valid_name(name) {
            return Err(TaskRegistryError::InvalidName { key, name });
        }
    }
    if declaration.version == 0 {
        return Err(TaskRegistryError::InvalidVersion {
            key: declaration.key,
            name: declaration.name,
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
    LazyLock::new(|| Tasks::build(inventory::iter::<TaskRegistration>));

pub fn validate_registry() -> Result<&'static Tasks, TaskRegistryError> {
    TASKS.as_ref().map_err(Clone::clone)
}

#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TaskRegistryError {
    #[error(
        "Task key {key} for `{name}` is reserved; give the #[task] another #[task(name = \"..\")]"
    )]
    ReservedKey { key: u64, name: &'static str },
    #[error(
        "Task key {key} is derived by both `{first}` and `{second}`; give one of them #[task(name = \"..\")]"
    )]
    DuplicateKey {
        key: u64,
        first: &'static str,
        second: &'static str,
    },
    #[error(
        "Task name `{name}` is declared twice: {first_source} and {second_source}; give one of them #[task(name = \"..\")]"
    )]
    DuplicateName {
        name: &'static str,
        first_source: &'static str,
        second_source: &'static str,
    },
    #[error(
        "Task key {key} has invalid name `{name}`: it must be 1 to 256 ASCII bytes without whitespace"
    )]
    InvalidName { key: u64, name: &'static str },
    #[error("Task key {key} for `{name}` has version zero")]
    InvalidVersion { key: u64, name: &'static str },
    #[error("Task declaration `{name}` cannot be installed: {source}")]
    Registration {
        name: &'static str,
        source: TaskRegisterError,
    },
}

#[cfg(test)]
mod tests;
