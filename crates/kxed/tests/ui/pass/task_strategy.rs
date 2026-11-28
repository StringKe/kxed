use kxed::error::FailureClass;
use kxed::prelude::*;
use kxed::task::{ExclusivePolicy, RetryPolicy, TaskPriority, TaskSpec, UniquePolicy};

#[derive(Serialize, Deserialize)]
struct Urgent;

#[task(
    max_input = 64,
    max_result = 64,
    dead_letter,
    priority = "high",
    queue = "reports",
    retry = "at_least_once"
)]
impl NormalTask for Urgent {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), ChargeError> {
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct Plain;

#[task(max_input = 64, max_result = 64)]
impl NormalTask for Plain {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), ChargeError> {
        Ok(())
    }
}

/// 声明 `retry = "none"` 不读失败分类，错误类型不必实现 `CallFailure`。
#[derive(Serialize, Deserialize)]
struct Once;

#[task(max_input = 64, max_result = 64, retry = "none")]
impl NormalTask for Once {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), String> {
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct Ordinary;

#[task(max_input = 64, max_result = 64)]
impl NormalTask for Ordinary {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), String> {
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct DefaultError;

#[task]
impl NormalTask for DefaultError {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), AppErr> {
        Ok(())
    }
}

#[derive(Debug, Serialize, Deserialize, CallFailure)]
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

#[derive(Serialize, Deserialize)]
struct Charge;

#[task(retry = "at_least_once")]
impl NormalTask for Charge {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), ChargeError> {
        Ok(())
    }
}

mod charge {
    pub(super) type Result<T> = std::result::Result<T, super::ChargeError>;
}

#[derive(Serialize, Deserialize)]
struct Aliased;

#[task(retry = "at_least_once")]
impl NormalTask for Aliased {
    async fn run(self, _ctx: &TaskCtx) -> charge::Result<u32> {
        Ok(1)
    }
}

/// 单参数别名取别名里的错误类型，分类与写全 `Result<O, E>` 时相同。
#[test]
fn result_alias_keeps_its_error_type() {
    let error: <Aliased as TaskSpec>::Error = ChargeError::Declined;
    assert_eq!(class_of::<Aliased>(&error), Some(FailureClass::Settled));
}

fn class_of<T: TaskSpec>(error: &T::Error) -> Option<FailureClass> {
    T::call_failure(error).map(|failure| failure.class())
}

/// 业务错误按 `class()` 与声明的重试档决定是否重试：`Settled` 不重试，未记录分类的 `AppErr` 按状态码推出分类。
#[test]
fn business_errors_retry_by_their_failure_class() {
    use kxed::http::StatusCode;
    let cases = [
        (
            AppErr::new(StatusCode::UNPROCESSABLE_ENTITY, "invalid"),
            FailureClass::Settled,
        ),
        (
            AppErr::internal("connection reset"),
            FailureClass::Indeterminate,
        ),
        (
            AppErr::new(StatusCode::SERVICE_UNAVAILABLE, "busy"),
            FailureClass::NotExecuted,
        ),
        (
            AppErr::new(StatusCode::GATEWAY_TIMEOUT, "timeout"),
            FailureClass::Indeterminate,
        ),
        (AppErr::from(ChargeError::Declined), FailureClass::Settled),
    ];
    for (error, class) in cases {
        assert_eq!(class_of::<DefaultError>(&error), Some(class), "{error}");
    }
    let idempotent = <Charge as TaskSpec>::RETRY.is_idempotent();
    let retried = |error: ChargeError| {
        class_of::<Charge>(&error).is_some_and(|class| class.can_retry(idempotent))
    };
    assert!(!retried(ChargeError::Declined));
    assert!(retried(ChargeError::GatewayBusy));
    assert!(retried(ChargeError::GatewayTimeout));
    assert_eq!(class_of::<Ordinary>(&"any error".to_owned()), None);
}

#[derive(Debug, CallFailure)]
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

/// 同一个失败裸返回、经 `transparent` 包装或再转回 `AppErr`，Task、durable 订阅与 Fly 读到的 `class()` 相同。
#[test]
fn wrapped_app_errors_keep_their_class() {
    use kxed::__private::EventOnOutcome;
    use kxed::error::call_failure_error_of;
    use kxed::http::StatusCode;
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
        assert_eq!(make().class(), class);
        assert_eq!(wrapped.class(), class);
        assert_eq!(AppErr::from(SendError::from(make())).class(), class);
        assert_eq!(
            call_failure_error_of(&make(), StatusCode::INTERNAL_SERVER_ERROR).class(),
            class
        );
        assert_eq!(class_of::<DefaultError>(&make()), Some(class));
        assert!(matches!(
            EventOnOutcome::durable_failure(&wrapped),
            EventOnOutcome::Failed { class: Some(durable), .. } if durable == class
        ));
    }
    assert_eq!(SendError::Rejected.class(), FailureClass::Settled);
}

#[derive(Serialize, Deserialize)]
struct Throttled {
    order_id: u64,
}

#[task(
    rate = "60/1m",
    global_concurrency = 2,
    unique = "order:{order_id}",
    unique_until = "started",
    unique_period = "10m",
    unique_on_conflict = "replace"
)]
impl NormalTask for Throttled {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), AppErr> {
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct Nightly {
    account_id: u64,
}

#[task(exclusive = "account:{account_id}", exclusive_policy = "skip")]
impl NormalTask for Nightly {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), AppErr> {
        Ok(())
    }
}

/// 互斥键模板按字段展开，`exclusive_policy` 缺省排队；处置方式是执行策略，不进入形状指纹。
#[test]
fn exclusive_policy_sets_the_declared_disposition() {
    let key = Nightly { account_id: 9 }.exclusive_key();
    assert_eq!(key.as_deref(), Some("account:9"));
    assert_eq!(
        <Nightly as TaskSpec>::EXCLUSIVE_POLICY,
        ExclusivePolicy::Skip
    );
    assert_eq!(
        <Ordinary as TaskSpec>::EXCLUSIVE_POLICY,
        ExclusivePolicy::Queue
    );
    assert_eq!(Nightly::__KXED_TASK_SHAPE, DefaultError::__KXED_TASK_SHAPE);
}

/// 限速与全局并发写成声明常量，唯一键模板按字段展开，`unique_until` 缺省挡到结束；它们都是执行策略，不进入形状指纹。
#[test]
fn limit_and_unique_arguments_set_declaration_constants() {
    use kxed::task::TaskRate;
    use std::time::Duration;
    let minute = Some(TaskRate::new(60, Duration::from_secs(60)));
    assert_eq!(<Throttled as TaskSpec>::RATE, minute);
    assert_eq!(<Throttled as TaskSpec>::GLOBAL_CONCURRENCY, Some(2));
    let order = Throttled { order_id: 7 }.unique_key();
    assert_eq!(order.as_deref(), Some("order:7"));
    assert_eq!(<Ordinary as TaskSpec>::RATE, None);
    assert_eq!(Ordinary.unique_key(), None);
    let started = <Throttled as TaskSpec>::UNIQUE_POLICY;
    assert_eq!(started, UniquePolicy::UntilStarted);
    let finished = <Ordinary as TaskSpec>::UNIQUE_POLICY;
    assert_eq!(finished, UniquePolicy::UntilFinished);
    let window = Some(Duration::from_secs(600));
    assert_eq!(<Throttled as TaskSpec>::UNIQUE_PERIOD, window);
    assert_eq!(<Ordinary as TaskSpec>::UNIQUE_PERIOD, None);
    let replace = <Throttled as TaskSpec>::UNIQUE_CONFLICT;
    assert_eq!(replace, kxed::task::UniqueConflict::Replace);
    let keep = <Ordinary as TaskSpec>::UNIQUE_CONFLICT;
    assert_eq!(keep, kxed::task::UniqueConflict::Keep);
    assert_eq!(
        Throttled::__KXED_TASK_SHAPE,
        DefaultError::__KXED_TASK_SHAPE
    );
}

/// 死信、优先级、队列与重试只改执行策略，不进入形状指纹。
#[test]
fn strategy_arguments_set_declaration_constants() {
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
