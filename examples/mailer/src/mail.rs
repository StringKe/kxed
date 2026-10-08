use kxed::axum::http::StatusCode;
use kxed::prelude::*;
use kxed::serde_json::{json, Value};
use kxed::{IdempotencyKey, RetryPolicy, RetryableFailure, TaskId};
use lettre::message::Mailbox;
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};
use std::time::Duration;

pub(crate) type Mailer = AsyncSmtpTransport<Tokio1Executor>;

const FROM: &str = "Shop <shop@example.com>";

#[task(identity = "mailer.send-receipt", dead_letter, max_input = 512)]
pub(crate) struct SendReceipt {
    pub(crate) order_id: u64,
    pub(crate) email: String,
}

impl NormalTask for SendReceipt {
    async fn run(self, ctx: &TaskCtx) -> Result<(), AppErr> {
        let mailer = ctx.app().require_state::<Mailer>()?;
        send_receipt(&mailer, self.order_id, &self.email).await
    }
}

fn rejected(code: &'static str) -> AppErr {
    AppErr::new(
        StatusCode::UNPROCESSABLE_ENTITY,
        "receipt cannot be delivered",
    )
    .with_code(code)
}

/// SMTP 临时错误（4xx 回复、连接中断）返回 503，按退避重试；地址非法或永久拒收（5xx 回复）返回 422，判为 `Settled` 直接进死信。
/// 固定的 `Message-ID` 让收件端能识别至少一次投递带来的重复。
pub(crate) async fn send_receipt(
    mailer: &Mailer,
    order_id: u64,
    email: &str,
) -> Result<(), AppErr> {
    let to: Mailbox = email.parse().map_err(|_| rejected("invalid_recipient"))?;
    let message = Message::builder()
        .from(FROM.parse().map_err(AppErr::internal)?)
        .to(to)
        .message_id(Some(format!("<receipt-{order_id}@example.com>")))
        .subject(format!("Receipt for order {order_id}"))
        .body(format!("Thanks for order {order_id}."))
        .map_err(AppErr::internal)?;
    match mailer.send(message).await {
        Ok(_) => Ok(()),
        Err(error) if error.is_permanent() => Err(rejected("recipient_rejected")),
        Err(error) => Err(
            AppErr::new(StatusCode::SERVICE_UNAVAILABLE, error.to_string())
                .with_code("mail_unavailable"),
        ),
    }
}

/// Normal Task 默认只执行一次：重试 SMTP 临时故障要选入可能已运行的类别，选入后必须带幂等键。
pub(crate) async fn queue_receipt(
    ctx: &AppCtx,
    order_id: u64,
    email: String,
) -> Result<TaskId, AppErr> {
    let retry =
        RetryPolicy::exponential(10, Duration::from_millis(500)).with_retryable_failures(&[
            RetryableFailure::NotExecuted,
            RetryableFailure::Business,
            RetryableFailure::AttemptTimeout,
        ]);
    let options = TaskOptions::default()
        .with_retry(retry)
        .with_idempotency_key(IdempotencyKey::new(format!("receipt:{order_id}"))?);
    let handle = ctx.submit(SendReceipt { order_id, email }, options).await?;
    Ok(handle.id())
}

pub(crate) async fn order_receipt(
    ctx: AppCtx,
    Path(order): Path<u64>,
    Json(body): Json<Value>,
) -> Result<(StatusCode, Json<Value>), AppErr> {
    let email = body["email"].as_str().ok_or_else(|| {
        AppErr::new(StatusCode::BAD_REQUEST, "email is required").with_code("email_required")
    })?;
    let task_id = queue_receipt(&ctx, order, email.to_owned()).await?;
    Ok((
        StatusCode::ACCEPTED,
        Json(json!({ "task_id": task_id.to_string() })),
    ))
}
