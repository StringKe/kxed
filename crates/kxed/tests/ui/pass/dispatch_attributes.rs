#![deny(warnings)]

use kxed::prelude::*;

/// 公开入口保留文档与弃用标记，生成代码自身不触发弃用告警。
#[dispatch]
#[deprecated(note = "use current_call")]
pub async fn legacy_call(_ctx: &AppCtx, value: u32) -> std::result::Result<u32, AppErr> {
    Ok(value)
}

/// `mut` 绑定只属于函数体，公开入口不因此触发 `unused_mut`。
#[dispatch]
pub async fn sort_items(
    _ctx: &AppCtx,
    mut items: Vec<u32>,
) -> std::result::Result<Vec<u32>, AppErr> {
    items.sort();
    Ok(items)
}

/// 首参写 `&AppCtx` 或完整路径都可以；参数名任意。
#[dispatch]
pub async fn through_name(context: &AppCtx, value: u32) -> std::result::Result<u32, AppErr> {
    Ok(value + u32::from(context.state::<u32>().is_some()))
}

#[dispatch]
pub async fn through_path(_app: &kxed::AppCtx) -> std::result::Result<(), AppErr> {
    Ok(())
}

/// dispatch 的业务错误按变体声明结局，框架错误委托给 `DispatchError`。
#[derive(Debug, Serialize, Deserialize, kxed::CallFailure)]
pub enum OrderError {
    #[call_failure(code = "order_paid")]
    Paid,
    #[call_failure(code = "order_locked", class = not_executed)]
    Locked { retry_secs: u32 },
    #[call_failure(code = "order_invalid", executed = false)]
    Invalid(String),
    #[call_failure(transparent, from)]
    Dispatch(DispatchError),
}

impl std::fmt::Display for OrderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Paid => f.write_str("order is already paid"),
            Self::Locked { retry_secs } => write!(f, "order is locked for {retry_secs}s"),
            Self::Invalid(reason) => write!(f, "order is invalid: {reason}"),
            Self::Dispatch(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for OrderError {}

#[dispatch]
pub async fn pay(_ctx: &AppCtx, paid: bool) -> std::result::Result<u32, OrderError> {
    if paid {
        Err(OrderError::Paid)
    } else {
        Ok(1)
    }
}

/// 泛型包装经命名字段委托，内层的 `CallFailure` 约束由派生补上。
#[derive(Debug, kxed::CallFailure)]
pub enum Wrapped<E> {
    #[call_failure(transparent)]
    Inner { error: E },
}

impl<E: std::fmt::Display> std::fmt::Display for Wrapped<E> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Inner { error } => error.fmt(f),
        }
    }
}

impl<E: std::error::Error> std::error::Error for Wrapped<E> {}

#[test]
fn derived_call_failures_follow_their_declarations() {
    use kxed::{CallFailure, FailureClass};
    let cases = [
        (OrderError::Paid, "order_paid", FailureClass::Settled, true),
        (
            OrderError::Locked { retry_secs: 3 },
            "order_locked",
            FailureClass::NotExecuted,
            false,
        ),
        (
            OrderError::Invalid("empty cart".into()),
            "order_invalid",
            FailureClass::Settled,
            false,
        ),
        (
            OrderError::from(DispatchError::Panic),
            "dispatch_panic",
            FailureClass::Indeterminate,
            true,
        ),
        (
            OrderError::from(DispatchError::Unavailable),
            "dispatch_unavailable",
            FailureClass::NotExecuted,
            false,
        ),
    ];
    for (error, code, class, executed) in cases {
        assert_eq!(
            (error.code(), error.class(), error.may_have_executed()),
            (code, class, executed),
            "{error}"
        );
        let wrapped = Wrapped::Inner { error };
        assert_eq!(
            (wrapped.code(), wrapped.class(), wrapped.may_have_executed()),
            (code, class, executed)
        );
    }
}

#[test]
fn compiles_and_runs() {
    let ctx = AppCtx::new(kxed::plugin::AppState::default());
    #[allow(deprecated)]
    let _ = legacy_call(&ctx, 1);
    let _ = sort_items(&ctx, vec![2, 1]);
    let _ = through_name(&ctx, 1);
    let _ = through_path(&ctx);
    let _ = pay(&ctx, true);
}
