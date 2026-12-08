//! `auth user create` 建号之后读不回账户是 500 `Settled`：重试读到同一份账户表，`may_have_executed` 为真，因为账户已经提交。

#[cfg(any(
    feature = "auth-sqlite",
    all(feature = "auth", feature = "seaorm-sqlite")
))]
mod dry_run;

use super::accounts::{created_id, created_user};
use kxed_core::{AppErr, CallFailure, FailureClass, StatusCode};

fn assert_settled_invariant(error: AppErr) {
    assert_eq!(error.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(error.class(), FailureClass::Settled);
    assert!(error.may_have_executed(), "the account row is committed");
}

#[test]
fn a_subject_that_is_not_an_account_id_is_a_settled_invariant() {
    assert_eq!(created_id("42").unwrap(), 42);
    assert_settled_invariant(created_id("not-a-number").unwrap_err());
}

#[test]
fn a_created_account_that_cannot_be_read_back_is_a_settled_invariant() {
    assert_settled_invariant(created_user(None).unwrap_err());
}
