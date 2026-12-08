use super::commands::{interrupted, NO_DOWN_CODE};
use crate::seaorm::RollbackError;
use kxed_core::command::Output;
use kxed_core::StatusCode;
use sea_orm::DbErr;

fn failure(rolled_back: &[&str], error: DbErr) -> RollbackError {
    RollbackError {
        migration: Some("m2_tags".to_owned()),
        rolled_back: rolled_back.iter().map(|name| (*name).to_owned()).collect(),
        state_unknown: false,
        error,
    }
}

/// 失败后读不出迁移状态：没有可列的表，错误里写明留下了什么未知与下一步，原因仍不出现在命令行。
#[test]
fn an_unreadable_status_after_the_failure_is_reported_as_unknown() {
    let mut unknown = failure(&[], DbErr::Custom("scripted down failure".to_owned()));
    unknown.state_unknown = true;
    let message = interrupted(unknown).unwrap_err().to_string();
    assert!(message.contains("migration m2_tags failed"), "{message}");
    assert!(message.contains("is unknown"), "{message}");
    assert!(message.contains("migrate status"), "{message}");
    assert!(!message.contains("scripted"), "{message}");
}

#[test]
fn a_migration_without_down_is_named_and_coded() {
    let missing = DbErr::Migration("We Don't Do That Here".to_owned());
    let error = interrupted(failure(&[], missing)).unwrap_err();
    assert_eq!(error.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(error.code(), Some(NO_DOWN_CODE));
    let message = error.to_string();
    assert!(message.contains("m2_tags has no down()"), "{message}");
}

/// DDL 隐式提交的后端上，失败之前的回滚留在库里：它们照常列出，错误只说哪个迁移失败，原因不出现在命令行。
#[test]
fn rollbacks_left_in_the_database_are_listed_before_the_error() {
    let scripted = DbErr::Custom("scripted down failure".to_owned());
    let output = interrupted(failure(&["m3_links"], scripted)).unwrap();
    assert!(output.is_failed());
    let message = output.error().expect("the interrupting error").to_string();
    assert!(message.contains("migration m2_tags failed"), "{message}");
    assert!(!message.contains("scripted"), "{message}");
    match output.body() {
        Output::Table(table) => assert_eq!(table.rows()[0][0].text(), "m3_links"),
        other => panic!("expected a table, got {other:?}"),
    }
}
