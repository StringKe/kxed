use kxed::prelude::*;
use kxed::{TaskPriority, TaskSpec};

#[task(mode = "normal", output = (), error = String, max_input = 64, max_result = 64, dead_letter, priority = "high", queue = "reports")]
struct Urgent;

impl NormalTask for Urgent {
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
    assert!(!DefaultError::is_retryable(&AppErr::new(
        StatusCode::UNPROCESSABLE_ENTITY,
        "invalid"
    )));
    assert!(DefaultError::is_retryable(&AppErr::internal(
        "connection reset"
    )));
    assert!(DefaultError::is_retryable(&AppErr::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "busy"
    )));
    assert!(DefaultError::is_retryable(&AppErr::new(
        StatusCode::GATEWAY_TIMEOUT,
        "timeout"
    )));
    assert!(!DefaultError::is_retryable(&AppErr::from(
        ChargeError::Declined
    )));
    assert!(!Charge::is_retryable(&ChargeError::Declined));
    assert!(Charge::is_retryable(&ChargeError::GatewayBusy));
    assert!(Charge::is_retryable(&ChargeError::GatewayTimeout));
    assert!(Ordinary::is_retryable(&"any error".to_owned()));
}

/// 死信与优先级只改执行策略，不进入 wire 形状指纹。
#[test]
fn strategy_arguments_set_declaration_constants() {
    const { assert!(<Urgent as TaskSpec>::DEAD_LETTER) };
    assert_eq!(<Urgent as TaskSpec>::PRIORITY, TaskPriority::High);
    const { assert!(!<Ordinary as TaskSpec>::DEAD_LETTER) };
    assert_eq!(<Ordinary as TaskSpec>::PRIORITY, TaskPriority::Normal);
    assert_eq!(<Urgent as TaskSpec>::QUEUE, "reports");
    assert_eq!(
        <Ordinary as TaskSpec>::QUEUE,
        kxed::limits::DEFAULT_TASK_QUEUE
    );
    assert_eq!(Urgent::__KXED_TASK_SHAPE, Ordinary::__KXED_TASK_SHAPE);
}
