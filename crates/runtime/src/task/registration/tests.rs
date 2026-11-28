use super::*;
use crate::task::RetryPolicy;
use std::time::Duration;

fn no_op(_: &TaskService) -> Result<(), TaskRegisterError> {
    Ok(())
}

fn declaration(key: u64, name: &'static str, mode: TaskMode) -> TaskRegistration {
    TaskRegistration {
        key,
        name,
        explicit: true,
        aliases: &[],
        source: name,
        version: 1,
        mode,
        queue: crate::task::DEFAULT_TASK_QUEUE,
        retry: RetryPolicy::none(),
        dead_letter: false,
        encrypted: false,
        register: no_op,
        storage_refusal: || None,
    }
}

fn retried(key: u64, name: &'static str, retry: RetryPolicy) -> TaskRegistration {
    TaskRegistration {
        retry,
        ..declaration(key, name, TaskMode::Normal)
    }
}

fn leak(declaration: TaskRegistration) -> &'static TaskRegistration {
    Box::leak(Box::new(declaration))
}

/// `routes` 只能把本 binary 的 Normal 声明（按主名）改投到 `default` 或某个声明用到的队列，其余都在预检与启动时失败。
#[test]
fn routes_must_name_a_normal_declaration_and_a_declared_queue() {
    let reports = leak(TaskRegistration {
        queue: "reports",
        aliases: &["tests::Before"],
        ..declaration(5101, "tests::Report", TaskMode::Normal)
    });
    let mail = leak(declaration(5102, "tests::Mail", TaskMode::Normal));
    let map = leak(declaration(5103, "tests::Map", TaskMode::Map));
    let tasks = Tasks::build([reports, mail, map]).unwrap();
    let routed = |task: &str, queue: &str| {
        let mut settings = crate::task::TaskSettings::default();
        settings.routes.insert(task.to_owned(), queue.to_owned());
        tasks.check_queues(&settings)
    };
    assert_eq!(routed("tests::Mail", "reports"), Ok(()));
    assert_eq!(routed("tests::Report", "default"), Ok(()));
    for (task, queue) in [
        ("tests::Absent", "reports"),
        ("tests::Before", "reports"),
        ("tests::Map", "reports"),
        ("tests::Mail", "reprots"),
    ] {
        assert_eq!(
            routed(task, queue),
            Err(TaskServiceError::UndeclaredRoute {
                task: task.to_owned(),
                queue: queue.to_owned(),
            }),
            "{task} -> {queue}"
        );
    }
}

#[test]
fn declarations_are_ordered_independently_of_link_order() {
    let map = leak(declaration(5002, "tests::Map", TaskMode::Map));
    let normal = leak(declaration(5001, "tests::Normal", TaskMode::Normal));
    let reduce = leak(declaration(5003, "tests::Reduce", TaskMode::MapReduce));
    let tasks = Tasks::build([map, normal, reduce]).unwrap();
    let modes = tasks.iter().map(|item| item.mode).collect::<Vec<_>>();
    assert_eq!(
        modes,
        vec![TaskMode::Normal, TaskMode::Map, TaskMode::MapReduce]
    );
    assert_eq!(tasks.get(5001).map(|item| item.name), Some("tests::Normal"));
    assert_eq!(
        tasks.get_by_name("tests::Reduce").map(|item| item.key),
        Some(5003)
    );
}

#[test]
fn an_alias_resolves_by_its_own_key_and_name() {
    let renamed = leak(TaskRegistration {
        aliases: &["tests::OldName"],
        ..declaration(key_of("tests::NewName"), "tests::NewName", TaskMode::Normal)
    });
    let tasks = Tasks::build([renamed]).unwrap();
    assert_eq!(
        tasks.get(key_of("tests::OldName")).map(|item| item.name),
        Some("tests::NewName")
    );
    assert_eq!(
        tasks.get_by_name("tests::OldName").map(|item| item.key),
        Some(key_of("tests::NewName"))
    );
}

#[test]
fn an_alias_that_collides_with_another_name_is_rejected() {
    let first = leak(declaration(
        key_of("tests::A"),
        "tests::A",
        TaskMode::Normal,
    ));
    let second = leak(TaskRegistration {
        aliases: &["tests::A"],
        ..declaration(key_of("tests::B"), "tests::B", TaskMode::Normal)
    });
    assert!(matches!(
        Tasks::build([first, second]),
        Err(TaskRegistryError::DuplicateName {
            name: "tests::A",
            ..
        })
    ));
}

/// 两个声明绑定相同别名时因归属歧义在启动前拒绝，并同时报告两处声明路径。
#[test]
fn two_declarations_cannot_share_the_same_alias() {
    let first = leak(TaskRegistration {
        aliases: &["tests::Old"],
        source: "app::first::A",
        ..declaration(key_of("tests::A"), "tests::A", TaskMode::Normal)
    });
    let second = leak(TaskRegistration {
        aliases: &["tests::Old"],
        source: "app::second::B",
        ..declaration(key_of("tests::B"), "tests::B", TaskMode::Normal)
    });
    assert_eq!(
        Tasks::build([first, second]).err(),
        Some(TaskRegistryError::DuplicateName {
            name: "tests::Old",
            first_source: "app::first::A",
            second_source: "app::second::B",
        })
    );
}

/// 别名写成声明自己的 name 是同一名字登记两次，同样拒绝。
#[test]
fn an_alias_equal_to_its_own_name_is_rejected() {
    let renamed = leak(TaskRegistration {
        aliases: &["tests::Same"],
        ..declaration(key_of("tests::Same"), "tests::Same", TaskMode::Normal)
    });
    assert!(matches!(
        Tasks::build([renamed]),
        Err(TaskRegistryError::DuplicateName {
            name: "tests::Same",
            ..
        })
    ));
}

#[test]
fn duplicate_key_reports_both_identities() {
    let first = leak(declaration(5001, "tests::First", TaskMode::Normal));
    let second = leak(declaration(5001, "tests::Second", TaskMode::Normal));
    assert!(matches!(
        Tasks::build([first, second]),
        Err(TaskRegistryError::DuplicateKey {
            key: 5001,
            first: "tests::First",
            second: "tests::Second",
        })
    ));
}

#[test]
fn invalid_metadata_fails_before_installation() {
    let reserved = leak(declaration(31, "tests::Reserved", TaskMode::Normal));
    assert!(matches!(
        Tasks::build([reserved]),
        Err(TaskRegistryError::ReservedKey { .. })
    ));
    let invalid = leak(declaration(5001, "tests invalid", TaskMode::Normal));
    assert!(matches!(
        Tasks::build([invalid]),
        Err(TaskRegistryError::InvalidName { .. })
    ));
}

/// 两个 module 里的同名类型得到同一个缺省名字：报错要指出两处声明与 `name = ".."` 的改法，而不是报成键冲突。
#[test]
fn a_duplicate_name_names_both_declaration_sources() {
    let first = leak(TaskRegistration {
        source: "app::billing::Export",
        ..declaration(5001, "app::Export", TaskMode::Normal)
    });
    let second = leak(TaskRegistration {
        source: "app::reports::Export",
        ..declaration(5001, "app::Export", TaskMode::Normal)
    });
    let error = Tasks::build([first, second]).err().expect("duplicate name");
    assert_eq!(
        error,
        TaskRegistryError::DuplicateName {
            name: "app::Export",
            first_source: "app::billing::Export",
            second_source: "app::reports::Export",
        }
    );
    let message = error.to_string();
    assert_eq!(
        message,
        "Task name `app::Export` is declared twice: app::billing::Export and app::reports::Export; give one of them #[task(name = \"..\")]"
    );
}

/// 预检与启动各算一次，结论只取决于声明与存储模式：重试的 Normal Task 缺死信、或重试档位不含结果未知的失败时列出名字。
#[test]
fn retried_tasks_that_lose_or_never_retry_their_failures_are_listed() {
    let at_least_once = RetryPolicy::at_least_once();
    let plain = leak(declaration(5001, "tests::Plain", TaskMode::Normal));
    let kept = leak(TaskRegistration {
        dead_letter: true,
        ..retried(5002, "tests::Kept", at_least_once)
    });
    let dropped = leak(retried(5003, "tests::Dropped", at_least_once));
    let fixed = leak(TaskRegistration {
        dead_letter: true,
        ..retried(5004, "tests::Fixed", RetryPolicy::fixed(3, Duration::ZERO))
    });
    let graph = leak(TaskRegistration {
        retry: at_least_once,
        ..declaration(5005, "tests::Graph", TaskMode::Map)
    });
    let tasks = Tasks::build([plain, kept, dropped, fixed, graph]).unwrap();
    let durable = tasks.retention_warnings(true);
    assert_eq!(durable.unretained, ["tests::Dropped"]);
    assert_eq!(durable.settled_only, ["tests::Fixed"]);
    assert_eq!(tasks.retention_warnings(true), durable);
    let memory = tasks.retention_warnings(false);
    assert!(memory.unretained.is_empty());
    assert_eq!(memory.settled_only, ["tests::Fixed"]);
    tasks.warn_retention(true);
}

/// 没有持久存储时第一条需要它的声明连同名字一起报出，预检与 build 共用这一个结论。
#[test]
fn a_declaration_that_needs_storage_is_refused_with_its_name() {
    let plain = leak(declaration(5001, "tests::Plain", TaskMode::Normal));
    let unique = leak(TaskRegistration {
        storage_refusal: || Some(TaskRegisterError::UniqueRequiresDurable { key: 5002 }),
        ..declaration(5002, "tests::Unique", TaskMode::Normal)
    });
    assert_eq!(
        Tasks::build([plain]).unwrap().refuse_without_storage(),
        Ok(())
    );
    let error = Tasks::build([plain, unique])
        .unwrap()
        .refuse_without_storage()
        .expect_err("unique needs storage");
    assert_eq!(
        error,
        TaskRegistryError::Registration {
            name: "tests::Unique",
            source: TaskRegisterError::UniqueRequiresDurable { key: 5002 },
        }
    );
    assert!(error.to_string().contains("tasks.storage.url"), "{error}");
}

#[test]
fn tasks_without_retry_are_never_listed() {
    let plain = leak(declaration(5001, "tests::Plain", TaskMode::Normal));
    let tasks = Tasks::build([plain]).unwrap();
    assert_eq!(tasks.retention_warnings(true), RetentionWarnings::default());
    assert_eq!(
        tasks.retention_warnings(false),
        RetentionWarnings::default()
    );
}
