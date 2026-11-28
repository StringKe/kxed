//! Task 的错误是 `#[derive(CallFailure)]` 枚举时，副作用之后的 `?` 与 `AppErr` handler 同一种写法，结局是结果未知。

use kxed_core::{
    AfterSideEffect, AppErr, CallFailure as _, FailureClass, SideEffectFailure, StatusCode,
};

#[derive(
    Debug,
    PartialEq,
    Eq,
    serde::Serialize,
    serde::Deserialize,
    thiserror::Error,
    kxed_macros::CallFailure,
)]
enum Charge {
    #[error("card declined")]
    #[call_failure(code = "card_declined")]
    Declined,
    #[error("charge interrupted: {0}")]
    #[call_failure(code = "charge_interrupted", class = indeterminate, after_side_effect)]
    Interrupted(SideEffectFailure),
}

#[derive(Debug, PartialEq, Eq, thiserror::Error, kxed_macros::CallFailure)]
enum Refund {
    #[error("refund interrupted")]
    #[call_failure(code = "refund_interrupted", class = indeterminate, after_side_effect)]
    Interrupted,
}

fn busy() -> Result<(), AppErr> {
    Err(AppErr::new(StatusCode::SERVICE_UNAVAILABLE, "busy").with_code("event_busy"))
}

fn handler() -> Result<(), AppErr> {
    busy().after_side_effect()?;
    Ok(())
}

fn charge(declined: bool) -> Result<(), Charge> {
    if declined {
        return Err(Charge::Declined);
    }
    busy().after_side_effect()?;
    Ok(())
}

fn refund() -> Result<(), Refund> {
    busy().after_side_effect()?;
    Ok(())
}

#[test]
fn the_question_mark_after_a_side_effect_lands_in_app_err_or_in_the_marked_variant() {
    let error = handler().unwrap_err();
    assert_eq!(error.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(error.class(), FailureClass::Indeterminate);
    assert_eq!(error.retry_after(), None);

    let Err(Charge::Interrupted(failure)) = charge(false) else {
        panic!("the busy error lands in the marked variant");
    };
    assert_eq!(failure.app_err().code(), Some("event_busy"));
    assert_eq!(failure.class(), FailureClass::Indeterminate);
    let interrupted = Charge::Interrupted(failure);
    assert_eq!(interrupted.class(), FailureClass::Indeterminate);
    assert!(interrupted.may_have_executed());
    assert_eq!(charge(true).unwrap_err().class(), FailureClass::Settled);

    let stored = serde_json::to_string(&interrupted).unwrap();
    assert_eq!(
        serde_json::from_str::<Charge>(&stored).unwrap(),
        interrupted
    );

    assert_eq!(refund(), Err(Refund::Interrupted));
    assert_eq!(Refund::Interrupted.code(), "refund_interrupted");
}

/// 反序列化读回的仍是改写后的错误：wire 上的 503 不会以 `NotExecuted` 混进 `SideEffectFailure`。
#[test]
fn a_decoded_side_effect_failure_is_never_not_executed() {
    let busy = AppErr::new(StatusCode::SERVICE_UNAVAILABLE, "busy");
    let wire = serde_json::to_string(&busy).unwrap();
    let decoded: SideEffectFailure = serde_json::from_str(&wire).unwrap();
    assert_eq!(decoded.class(), FailureClass::Indeterminate);
    assert_eq!(
        AppErr::from(decoded).status(),
        StatusCode::INTERNAL_SERVER_ERROR
    );
}
