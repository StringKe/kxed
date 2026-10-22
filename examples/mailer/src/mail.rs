use crate::access;
use kxed::prelude::*;
use kxed::serde_json::{json, Value};
use kxed::task::TaskId;
use lettre::message::Mailbox;
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};

pub(crate) type Mailer = AsyncSmtpTransport<Tokio1Executor>;

const FROM: &str = "Shop <shop@example.com>";

/// `mail.smtp_host` 与 `mail.smtp_port`（环境变量 `KXED__MAIL__SMTP_HOST`、`KXED__MAIL__SMTP_PORT`），默认连本机 2525。
#[derive(Deserialize, ConfigSection)]
#[serde(deny_unknown_fields)]
#[config(check = check_mail)]
pub(crate) struct MailConfig {
    #[config(default = "127.0.0.1")]
    smtp_host: String,
    #[config(default = 2525)]
    smtp_port: u16,
}

fn check_mail(config: &MailConfig) -> Result<(), String> {
    if config.smtp_host.trim().is_empty() || config.smtp_port == 0 {
        return Err("smtp_host must not be empty and smtp_port must not be 0".into());
    }
    Ok(())
}

impl MailConfig {
    /// 不加密、不做 SMTP 认证，只用于本机开发。
    pub(crate) fn mailer(&self) -> Mailer {
        Mailer::builder_dangerous(self.smtp_host.as_str())
            .port(self.smtp_port)
            .build()
    }
}

#[derive(Serialize, Deserialize)]
pub(crate) struct SendReceipt {
    pub(crate) customer: String,
    pub(crate) order_id: u64,
    pub(crate) email: String,
}

/// 与 durable 投递同一重试策略写在声明上，提交点不必再写重试。
#[task(dead_letter, retry = "at_least_once", max_input = 512)]
impl NormalTask for SendReceipt {
    async fn run(self, ctx: &TaskCtx) -> Result<(), AppErr> {
        let mailer = ctx.require_state::<Mailer>()?;
        let message_id = format!("<receipt-{}-{}@example.com>", self.customer, self.order_id);
        send_receipt(&mailer, &message_id, self.order_id, &self.email).await
    }
}

pub(crate) fn rejected(code: &'static str) -> AppErr {
    AppErr::unprocessable("receipt cannot be delivered").with_code(code)
}

pub(crate) async fn send_receipt(
    mailer: &Mailer,
    message_id: &str,
    order_id: u64,
    email: &str,
) -> Result<(), AppErr> {
    let subject = format!("Receipt for order {order_id}");
    let text = format!("Thanks for order {order_id}.");
    send_mail(mailer, message_id, email, &subject, text).await
}

/// 4xx 回复表示服务端没收下，返回 503；连接或读写中断时邮件可能已被接收，返回 502（`Indeterminate`）；5xx、非法地址与构造不出的邮件返回 422 直接进死信。
/// 重发时 `message_id` 不变，收件端据此识别至少一次投递带来的重复。
pub(crate) async fn send_mail(
    mailer: &Mailer,
    message_id: &str,
    email: &str,
    subject: &str,
    text: String,
) -> Result<(), AppErr> {
    let to: Mailbox = email.parse().map_err(|_| rejected("invalid_recipient"))?;
    let message = Message::builder()
        .from(FROM.parse().map_err(|_| rejected("invalid_sender"))?)
        .to(to)
        .message_id(Some(message_id.to_owned()))
        .subject(subject)
        .body(text)
        .map_err(|_| rejected("invalid_message"))?;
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

/// 幂等键让同一用户对同一订单的重复请求只排一次 Task。
pub(crate) async fn queue_receipt(
    ctx: &AppCtx,
    customer: String,
    order_id: u64,
    email: String,
) -> Result<TaskId, AppErr> {
    // 键里带请求者：只按订单号作键时，另一个用户先提交同一订单号就能占住这个键。
    let key = format!("receipt:{customer}:{order_id}");
    let receipt = SendReceipt {
        customer,
        order_id,
        email,
    };
    Ok(ctx.submit(receipt).key(key).await?.id())
}

pub(crate) async fn order_receipt(
    ctx: AppCtx,
    Path(order): Path<u64>,
) -> Result<(StatusCode, Json<Value>), AppErr> {
    let (customer, email) = access::requester(&ctx).await?;
    let task_id = queue_receipt(&ctx, customer, order, email).await?;
    Ok((
        StatusCode::ACCEPTED,
        Json(json!({ "task_id": task_id.to_string() })),
    ))
}
