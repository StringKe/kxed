use crate::access;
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
    pub(crate) customer: String,
    pub(crate) order_id: u64,
    pub(crate) email: String,
}

impl NormalTask for SendReceipt {
    async fn run(self, ctx: &TaskCtx) -> Result<(), AppErr> {
        let mailer = ctx.app().require_state::<Mailer>()?;
        send_receipt(&mailer, &self.customer, self.order_id, &self.email).await
    }
}

fn rejected(code: &'static str) -> AppErr {
    AppErr::new(
        StatusCode::UNPROCESSABLE_ENTITY,
        "receipt cannot be delivered",
    )
    .with_code(code)
}

/// 4xx 回复表示服务端没收下，返回 503；连接或读写中断时邮件可能已被接收，返回 502（`Indeterminate`）；5xx 与非法地址返回 422 直接进死信。
/// 固定的 `Message-ID` 让收件端能识别至少一次投递带来的重复。
pub(crate) async fn send_receipt(
    mailer: &Mailer,
    customer: &str,
    order_id: u64,
    email: &str,
) -> Result<(), AppErr> {
    let to: Mailbox = email.parse().map_err(|_| rejected("invalid_recipient"))?;
    let message = Message::builder()
        .from(FROM.parse().map_err(AppErr::internal)?)
        .to(to)
        .message_id(Some(format!("<receipt-{customer}-{order_id}@example.com>")))
        .subject(format!("Receipt for order {order_id}"))
        .body(format!("Thanks for order {order_id}."))
        .map_err(AppErr::internal)?;
    match mailer.send(message).await {
        Ok(_) => Ok(()),
        Err(error) if error.is_permanent() => Err(rejected("recipient_rejected")),
        Err(error) if error.is_transient() => Err(AppErr::new(
            StatusCode::SERVICE_UNAVAILABLE,
            error.to_string(),
        )
        .with_code("mail_unavailable")),
        Err(error) => {
            Err(AppErr::new(StatusCode::BAD_GATEWAY, error.to_string())
                .with_code("mail_interrupted"))
        }
    }
}

/// 与 durable 投递选入同样的五类；选入可能已运行的类别后必须带幂等键。
pub(crate) async fn queue_receipt(
    ctx: &AppCtx,
    customer: String,
    order_id: u64,
    email: String,
) -> Result<TaskId, AppErr> {
    let retry =
        RetryPolicy::exponential(10, Duration::from_millis(500)).with_retryable_failures(&[
            RetryableFailure::NotExecuted,
            RetryableFailure::Indeterminate,
            RetryableFailure::AttemptTimeout,
            RetryableFailure::Business,
            RetryableFailure::Panic,
        ]);
    // 键里带请求者：只按订单号作键时，另一个用户先提交同一订单号就能占住这个键。
    let key = IdempotencyKey::new(format!("receipt:{customer}:{order_id}"))?;
    let options = TaskOptions::default()
        .with_retry(retry)
        .with_idempotency_key(key);
    let receipt = SendReceipt {
        customer,
        order_id,
        email,
    };
    Ok(ctx.submit(receipt, options).await?.id())
}

pub(crate) async fn order_receipt(
    ctx: AppCtx,
    Path(order): Path<u64>,
) -> Result<(StatusCode, Json<Value>), AppErr> {
    let (customer, email) = access::requester(&ctx)?;
    let task_id = queue_receipt(&ctx, customer, order, email).await?;
    Ok((
        StatusCode::ACCEPTED,
        Json(json!({ "task_id": task_id.to_string() })),
    ))
}
