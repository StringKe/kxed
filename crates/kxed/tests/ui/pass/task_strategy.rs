use kxed::prelude::*;
use kxed::{TaskPriority, TaskSpec};

#[task(mode = "normal", output = (), error = ChargeError, max_input = 64, max_result = 64, dead_letter, priority = "high", queue = "reports", retry = "at_least_once")]
struct Urgent;

impl NormalTask for Urgent {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), ChargeError> {
        Ok(())
    }
}

#[task(mode = "normal", output = (), error = ChargeError, max_input = 64, max_result = 64)]
struct Plain;

impl NormalTask for Plain {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), ChargeError> {
        Ok(())
    }
}

/// 声明 `retry = "none"` 不读失败分类，错误类型不必实现 `CallFailure`。
#[task(mode = "normal", output = (), error = String, max_input = 64, max_result = 64, retry = "none")]
struct Once;

impl NormalTask for Once {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), String> {
        Ok(())
    }
}

#[task(mode = "normal", output = (), error = String, max_input = 64, max_result = 64)]
struct Ordinary;

impl NormalTask for Ordinary {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), String> {
        Ok(())
    }
}

#[task]
struct DefaultError;

impl NormalTask for DefaultError {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), AppErr> {
        Ok(())
    }
}

#[derive(Debug, Serialize, Deserialize, kxed::CallFailure)]
enum ChargeError {
    #[call_failure(code = "card_declined", status = 402)]
    Declined,
    #[call_failure(code = "gateway_busy", class = not_executed)]
    GatewayBusy,
    #[call_failure(code = "gateway_timeout", class = indeterminate, status = 504)]
    GatewayTimeout,
}

impl std::fmt::Display for ChargeError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(self, formatter)
    }
}

impl std::error::Error for ChargeError {}

#[task(error = ChargeError)]
struct Charge;

impl NormalTask for Charge {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), ChargeError> {
        Ok(())
    }
}

/// 业务错误的重试判定与 durable 订阅同一口径：`Settled` 不重试，未记录分类的 `AppErr` 5xx 重试。
#[test]
fn business_errors_retry_unless_settled() {
    use kxed::axum::http::StatusCode;
    assert!(!DefaultError::should_retry(&AppErr::new(
        StatusCode::UNPROCESSABLE_ENTITY,
        "invalid"
    )));
    assert!(DefaultError::should_retry(&AppErr::internal(
        "connection reset"
    )));
    assert!(DefaultError::should_retry(&AppErr::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "busy"
    )));
    assert!(DefaultError::should_retry(&AppErr::new(
        StatusCode::GATEWAY_TIMEOUT,
        "timeout"
    )));
    assert!(!DefaultError::should_retry(&AppErr::from(
        ChargeError::Declined
    )));
    assert!(!Charge::should_retry(&ChargeError::Declined));
    assert!(Charge::should_retry(&ChargeError::GatewayBusy));
    assert!(Charge::should_retry(&ChargeError::GatewayTimeout));
    assert!(Ordinary::should_retry(&"any error".to_owned()));
}

#[derive(Debug, kxed::CallFailure)]
enum SendError {
    #[call_failure(code = "recipient_rejected", status = 422)]
    Rejected,
    #[call_failure(transparent, from)]
    App(AppErr),
}

impl std::fmt::Display for SendError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(self, formatter)
    }
}

impl std::error::Error for SendError {}

/// 同一个失败裸返回、经 `transparent` 包装或再转回 `AppErr`，Task、durable 订阅与 Fly 用的 `retry_class` 结论相同。
#[test]
fn wrapped_app_errors_keep_the_retry_decision() {
    use kxed::__private::EventOnOutcome;
    use kxed::axum::http::StatusCode;
    use kxed::{app_err_of, CallFailure, FailureClass};
    let cases: [(fn() -> AppErr, FailureClass); 4] = [
        (
            || AppErr::internal("smtp timeout"),
            FailureClass::Indeterminate,
        ),
        (
            || AppErr::from(std::io::Error::other("reset")),
            FailureClass::Indeterminate,
        ),
        (
            || AppErr::new(StatusCode::UNPROCESSABLE_ENTITY, "invalid"),
            FailureClass::Settled,
        ),
        (
            || AppErr::new(StatusCode::SERVICE_UNAVAILABLE, "busy"),
            FailureClass::NotExecuted,
        ),
    ];
    for (make, class) in cases {
        let wrapped = SendError::from(make());
        assert_eq!(make().retry_class(), class);
        assert_eq!(wrapped.retry_class(), class);
        assert_eq!(AppErr::from(SendError::from(make())).retry_class(), class);
        let rewrapped = app_err_of(&make(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(rewrapped.retry_class(), class);
        let retried = class != FailureClass::Settled;
        assert_eq!(DefaultError::should_retry(&make()), retried);
        assert!(matches!(
            EventOnOutcome::durable_failure(&wrapped),
            EventOnOutcome::Failed { class: Some(durable), .. } if durable == class
        ));
    }
    assert_eq!(SendError::Rejected.retry_class(), FailureClass::Settled);
}

/// 死信、优先级与重试只改执行策略，不进入 wire 形状指纹。
#[test]
fn strategy_arguments_set_declaration_constants() {
    use kxed::RetryPolicy;
    assert_eq!(<Urgent as TaskSpec>::RETRY, RetryPolicy::at_least_once());
    assert_eq!(<Ordinary as TaskSpec>::RETRY, RetryPolicy::none());
    assert_eq!(<Once as TaskSpec>::RETRY, RetryPolicy::none());
    const { assert!(<Urgent as TaskSpec>::DEAD_LETTER) };
    assert_eq!(<Urgent as TaskSpec>::PRIORITY, TaskPriority::High);
    const { assert!(!<Ordinary as TaskSpec>::DEAD_LETTER) };
    assert_eq!(<Ordinary as TaskSpec>::PRIORITY, TaskPriority::Normal);
    assert_eq!(<Urgent as TaskSpec>::QUEUE, "reports");
    assert_eq!(
        <Ordinary as TaskSpec>::QUEUE,
        kxed::limits::DEFAULT_TASK_QUEUE
    );
    assert_eq!(Urgent::__KXED_TASK_SHAPE, Plain::__KXED_TASK_SHAPE);
    assert_eq!(Once::__KXED_TASK_SHAPE, Ordinary::__KXED_TASK_SHAPE);
}
