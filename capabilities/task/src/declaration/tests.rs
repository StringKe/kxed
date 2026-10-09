use super::*;

fn no_op(_: &TaskService) -> Result<(), TaskRegistrationError> {
    Ok(())
}

fn declaration(key: u64, identity: &'static str, mode: TaskMode) -> TaskDeclaration {
    TaskDeclaration {
        key,
        identity,
        explicit: true,
        aliases: &[],
        source: identity,
        version: 1,
        mode,
        queue: crate::DEFAULT_TASK_QUEUE,
        register: no_op,
    }
}

fn leak(declaration: TaskDeclaration) -> &'static TaskDeclaration {
    Box::leak(Box::new(declaration))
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
    assert_eq!(
        tasks.get(5001).map(|item| item.identity),
        Some("tests::Normal")
    );
    assert_eq!(
        tasks.get_by_identity("tests::Reduce").map(|item| item.key),
        Some(5003)
    );
}

#[test]
fn an_alias_resolves_by_its_own_key_and_identity() {
    let renamed = leak(TaskDeclaration {
        aliases: &["tests::OldName"],
        ..declaration(key_of("tests::NewName"), "tests::NewName", TaskMode::Normal)
    });
    let tasks = Tasks::build([renamed]).unwrap();
    assert_eq!(
        tasks
            .get(key_of("tests::OldName"))
            .map(|item| item.identity),
        Some("tests::NewName")
    );
    assert_eq!(
        tasks.get_by_identity("tests::OldName").map(|item| item.key),
        Some(key_of("tests::NewName"))
    );
}

#[test]
fn an_alias_that_collides_with_another_identity_is_rejected() {
    let first = leak(declaration(
        key_of("tests::A"),
        "tests::A",
        TaskMode::Normal,
    ));
    let second = leak(TaskDeclaration {
        aliases: &["tests::A"],
        ..declaration(key_of("tests::B"), "tests::B", TaskMode::Normal)
    });
    assert!(matches!(
        Tasks::build([first, second]),
        Err(TaskRegistryError::DuplicateIdentity {
            identity: "tests::A",
            ..
        })
    ));
}

/// 两个声明认领同一个旧 identity：旧记录无法确定交给谁，启动前拒绝并指出两处声明。
#[test]
fn two_declarations_cannot_alias_the_same_old_identity() {
    let first = leak(TaskDeclaration {
        aliases: &["tests::Old"],
        source: "app::first::A",
        ..declaration(key_of("tests::A"), "tests::A", TaskMode::Normal)
    });
    let second = leak(TaskDeclaration {
        aliases: &["tests::Old"],
        source: "app::second::B",
        ..declaration(key_of("tests::B"), "tests::B", TaskMode::Normal)
    });
    assert_eq!(
        Tasks::build([first, second]).err(),
        Some(TaskRegistryError::DuplicateIdentity {
            identity: "tests::Old",
            first_source: "app::first::A",
            second_source: "app::second::B",
        })
    );
}

/// 别名写成声明自己的 identity 是同一名字登记两次，同样拒绝。
#[test]
fn an_alias_equal_to_its_own_identity_is_rejected() {
    let renamed = leak(TaskDeclaration {
        aliases: &["tests::Same"],
        ..declaration(key_of("tests::Same"), "tests::Same", TaskMode::Normal)
    });
    assert!(matches!(
        Tasks::build([renamed]),
        Err(TaskRegistryError::DuplicateIdentity {
            identity: "tests::Same",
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
        Err(TaskRegistryError::InvalidIdentity { .. })
    ));
}

/// 两个 module 里的同名类型得到同一个缺省 identity：报错要指出两处声明，而不是把同一个 identity 报成键冲突。
#[test]
fn duplicate_identity_names_both_declaration_sources() {
    let first = leak(TaskDeclaration {
        source: "app::billing::Export",
        ..declaration(5001, "app::Export", TaskMode::Normal)
    });
    let second = leak(TaskDeclaration {
        source: "app::reports::Export",
        ..declaration(5001, "app::Export", TaskMode::Normal)
    });
    let error = Tasks::build([first, second])
        .err()
        .expect("duplicate identity");
    assert_eq!(
        error,
        TaskRegistryError::DuplicateIdentity {
            identity: "app::Export",
            first_source: "app::billing::Export",
            second_source: "app::reports::Export",
        }
    );
    let message = error.to_string();
    assert!(
        message.contains("app::billing::Export") && message.contains("app::reports::Export"),
        "{message}"
    );
}
