use super::*;

fn no_op(_: &TaskService) -> Result<(), TaskRegistrationError> {
    Ok(())
}

fn declaration(kind: u16, identity: &'static str, mode: TaskMode) -> TaskDeclaration {
    TaskDeclaration {
        kind,
        identity,
        source: identity,
        version: 1,
        mode,
        register: no_op,
    }
}

#[test]
fn declarations_are_ordered_independently_of_link_order() {
    let map = Box::leak(Box::new(declaration(5002, "tests::Map", TaskMode::Map)));
    let normal = Box::leak(Box::new(declaration(
        5001,
        "tests::Normal",
        TaskMode::Normal,
    )));
    let reduce = Box::leak(Box::new(declaration(
        5003,
        "tests::Reduce",
        TaskMode::MapReduce,
    )));
    let tasks = Tasks::build([map as &_, normal as &_, reduce as &_]).unwrap();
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
        tasks.get_by_identity("tests::Reduce").map(|item| item.kind),
        Some(5003)
    );
}

#[test]
fn duplicate_kind_reports_both_identities() {
    let first = Box::leak(Box::new(declaration(
        5001,
        "tests::First",
        TaskMode::Normal,
    )));
    let second = Box::leak(Box::new(declaration(
        5001,
        "tests::Second",
        TaskMode::Normal,
    )));
    assert!(matches!(
        Tasks::build([first as &_, second as &_]),
        Err(TaskRegistryError::DuplicateKind {
            kind: 5001,
            first: "tests::First",
            second: "tests::Second",
        })
    ));
}

#[test]
fn invalid_metadata_fails_before_installation() {
    let reserved = Box::leak(Box::new(declaration(
        31,
        "tests::Reserved",
        TaskMode::Normal,
    )));
    assert!(matches!(
        Tasks::build([reserved as &_]),
        Err(TaskRegistryError::ReservedKind { .. })
    ));
    let invalid = Box::leak(Box::new(declaration(
        5001,
        "tests invalid",
        TaskMode::Normal,
    )));
    assert!(matches!(
        Tasks::build([invalid as &_]),
        Err(TaskRegistryError::InvalidIdentity { .. })
    ));
}

/// 两个 module 里的同名类型得到同一个缺省 identity：报错要指出两处声明，而不是把同一个 identity 报成 kind 冲突。
#[test]
fn duplicate_identity_names_both_declaration_sources() {
    let first = Box::leak(Box::new(TaskDeclaration {
        source: "app::billing::Export",
        ..declaration(5001, "app::Export", TaskMode::Normal)
    }));
    let second = Box::leak(Box::new(TaskDeclaration {
        source: "app::reports::Export",
        ..declaration(5001, "app::Export", TaskMode::Normal)
    }));
    let error = Tasks::build([first as &_, second as &_])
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
