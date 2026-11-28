use crate::task::{
    CronOccurrenceId, CronSchedule, CronScheduleId, DeadLetterCursor, IdempotencyKey,
    InstanceTrigger, TaskAffinity, TaskId, TaskOptionsError, MAX_IDEMPOTENCY_KEY_BYTES,
};
use kxed_core::{AppErr, CallFailure, FailureClass, StatusCode};
use std::time::Duration;

fn bad_request<E: CallFailure + Into<AppErr>>(result: Result<impl Sized, E>, code: &str) {
    let Err(error) = result else {
        panic!("{code}: the input was accepted");
    };
    assert_eq!(error.class(), FailureClass::Settled, "{error}");
    assert_eq!(error.code(), code, "{error}");
    let message = error.to_string();
    let response: AppErr = error.into();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{response}");
    assert_eq!(response.code(), Some(code));
    assert_eq!(response.to_string(), message);
}

fn handler(header: &str) -> Result<IdempotencyKey, AppErr> {
    Ok(IdempotencyKey::new(header)?)
}

#[test]
fn a_client_supplied_idempotency_key_is_a_400_through_question_mark() {
    let too_long = "k".repeat(MAX_IDEMPOTENCY_KEY_BYTES + 1);
    for header in ["", too_long.as_str()] {
        let response = handler(header).expect_err("the key is rejected");
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert_eq!(response.code(), Some("task_invalid_idempotency_key"));
    }
    bad_request(IdempotencyKey::new(""), "task_invalid_idempotency_key");
}

#[test]
fn affinity_keys_and_deadlines_are_request_input() {
    bad_request(
        TaskAffinity::new("rooms", Vec::<u8>::new()),
        "task_invalid_affinity_key",
    );
    bad_request(
        TaskAffinity::new("rooms", vec![0xff_u8]),
        "task_invalid_affinity_key",
    );
    bad_request(
        Err::<(), _>(TaskOptionsError::DeadlineNotFuture),
        "task_invalid_deadline",
    );
}

#[test]
fn configuration_violations_stay_internal() {
    let response = AppErr::from(TaskOptionsError::CronLinkedCancellation);
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(response.code(), Some("task_internal"));
    assert_eq!(response.to_string(), "internal error");
    let namespace = TaskAffinity::new("", "room-1").expect_err("empty namespace");
    assert_eq!(namespace.code(), "task_internal");
}

#[test]
fn trigger_construction_errors_are_a_400_invalid_trigger() {
    bad_request(CronSchedule::parse("* *"), "task_invalid_trigger");
    bad_request(
        CronSchedule::parse("CRON_TZ=Nowhere/Unknown 0 * * * *"),
        "task_invalid_trigger",
    );
    bad_request(
        InstanceTrigger::after(Duration::ZERO),
        "task_invalid_trigger",
    );
}

#[test]
fn malformed_ids_from_a_path_are_a_400_invalid_id() {
    bad_request("5a".parse::<TaskId>(), "task_invalid_id");
    bad_request("0x00".parse::<CronScheduleId>(), "task_invalid_id");
    bad_request("a:b:c".parse::<CronOccurrenceId>(), "task_invalid_id");
    bad_request("1.2".parse::<DeadLetterCursor>(), "task_invalid_page");
}
