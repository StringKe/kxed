# 邮件收发

[官方插件](README.md) · [订单邮件示例](../../../examples/mailer/README.md)

发信用 `mail`，接收邮件另开 `mail-imap` 或 `mail-pop3`。模板和附件分别需要 `templates` 和 `object-store`。事务提交后异步发信见[通知](NOTIFY.md)。

## 快速接入

```toml
[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", branch = "main", features = ["mail"] }
```

在项目的 `config` 目录下新建 `mail.toml`。文件名已经提供 `mail` 前缀，表名只写 `[smtp]`。启动前用 `KXED__MAIL__SMTP__PASSWORD` 或加密配置提供与用户名配套的密码。默认关闭连接探测，`config check` 只检查本地配置。

```toml
[smtp]
smtp_host = "smtp.example.com"
smtp_port = 587
username = "mailer@example.com"
from_address = "noreply@example.com"
from_name = "Acme System"
tls_mode = "starttls"
```

在应用入口注册 `MailPlugin::new()`，业务代码中通过 `ctx.mailer()?` 取得绑定当前请求/任务剩余期限的 `Mailer` 句柄发送邮件：

<!-- 不编译：应用侧经 kxed 主包接入示例 -->
```rust,ignore
use kxed::plugins::mail::{MailMessage, MailPlugin};
use kxed::prelude::*;

#[derive(Debug, Serialize, Deserialize, Validate, ToSchema)]
pub struct ReportRecipient {
    #[garde(length(min = 1, max = 254))]
    pub to: String,
}

#[mutation(name = "reports.email", post = "/api/reports/email")]
pub async fn send_report_email(ctx: &AppCtx, input: ReportRecipient) -> Result<usize, AppErr> {
    let message = MailMessage::new()
        .to(input.to)
        .subject("对账单已生成")
        .text("请登录后台查看对账单。");
    let receipt = ctx.mailer()?.send(message).await?;
    Ok(receipt.recipient_count())
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .plugin(MailPlugin::new())
        .run()
        .await
}
```

上例只发送纯文本。实际调用前先校验发件权限与收件人范围。测试时按[测试替身](#测试替身-mailfake)替换邮件传输。需要 HTML 模板时再启用 `templates` 并注册 `TemplatesPlugin`，从对象存储附加文件还要启用 `object-store`、注册 `ObjectStorePlugin` 并准备真实对象。

## 发送、接收与解析邮件

### 构造邮件与安全校验

`MailMessage` 采用声明式链式构造，发送前和调用 `message.validate()` 时都会检查邮箱格式、CRLF 与控制字符注入、收件人总数和附件体积上限。

- **地址与展示名**：支持 `.from(...)` / `.named_from(name, addr)`、`.to(...)` / `.extend_to(...)`、`.cc(...)`、`.bcc(...)`、`.reply_to(...)`；也可用 `MailAddress::parse("Name <user@example.com>")` 预先校验。未显式设置发件人时自动回落到 `mail.smtp.from_address` 或 `MailPlugin::with_default_from(...)`。
- **正文与模板**：可设置 `.text(...)`、`.html(...)` 或（开启 `templates` 且注册 `TemplatesPlugin` 时）`.html_template(name, context)`；同时提供纯文本与 HTML 时自动编码为 `multipart/alternative`。
- **幂等键与扩展头**：`.message_id("<id@example.com>")` 便于至少一次投递重发时由收件端去重；`.header(name, value)` 添加自定义扩展头（如 `X-Correlation-Id`），禁止覆写 `From`、`To`、`Subject`、`MIME-Version` 等保留头。

### 附件与内联资源

| 构造方式 | 适用场景与行为 |
| --- | --- |
| `MailAttachment::bytes(filename, content_type, data)` | 内存中的小型附件；校验文件名不含路径分隔符与双引号 |
| `MailAttachment::from_object_store(disk, key, filename, content_type)` | 开启 `object-store` 且注册 `ObjectStorePlugin` 后可用；发送时分块流式拉取并实时检查累计体积不超过 `mail.smtp.max_attachment_bytes` |
| `.inline_cid(cid)` | 标记为内联资源，供 HTML 正文通过 `<img src="cid:logo@example.com">` 引用 |

### 传输安全与截止时刻控制

默认 `mail.smtp.tls_mode = "starttls"` 要求服务器支持 STARTTLS。端口 465 的 SMTPS 通常选 `implicit`。`none` 默认只允许 `127.0.0.1`、`::1` 和 `localhost` 这些回环地址。要用明文连接其他地址，须同时设 `mail.smtp.allow_insecure_plaintext = true`，否则启动检查拒绝配置。

`ctx.mailer()?` 继承请求截止时刻，发送预算取当前剩余时间和 `mail.smtp.send_timeout` 的较小值。`send_for(msg, timeout)` 可指定单次预算。开启 `mail.smtp.verify_on_startup` 或调用 `MailPlugin::with_verify_on_startup(true)` 后，插件在 ready 阶段用 SMTP `NOOP` 检查连通性，在退出时关闭连接池。

### 动态多账号与 XOAUTH2 认证

除 `mail.smtp` 里的默认账号外，可在运行时使用 `MailAccountConfig` 与 `MailAuth`（`None` / `Password` / `OAuth2`）按租户或用户动态创建独立的 `Mailer` 连接池：

<!-- 不编译：动态多账号与 XOAUTH2 发信示例 -->
```rust,ignore
use kxed::plugins::mail::{MailAccountConfig, MailAddress, MailAuth, MailMessage, Mailer};
use kxed_core::SecretString;

async fn send_as_tenant(token: SecretString) -> Result<(), kxed::plugins::mail::MailError> {
    let account = MailAccountConfig::new("smtp.gmail.com", 587)
        .with_auth(MailAuth::oauth2("tenant@example.com", token))
        .with_from(MailAddress::new("tenant@example.com")?);
    let mailer = Mailer::connect(&account)?;
    let result = mailer
        .send(MailMessage::new().to("user@example.com").subject("通知").text("你好"))
        .await;
    mailer.shutdown().await;
    result.map(|_| ())
}
```

这里的令牌由调用方提供。应用负责刷新访问令牌，用新凭据建立连接池并关闭旧池。自己创建的池要在发送失败后也执行 `shutdown`。

### IMAP 与 POP3 收信（`mail-imap` / `mail-pop3`）

收信需要在 `Cargo.toml` 开启 `mail-imap` 或 `mail-pop3`，两个特性默认都关闭，不开启就不引入收信依赖。

```toml
[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", branch = "main", features = ["mail", "mail-imap", "mail-pop3"] }
```

注册 `MailPlugin::new()` 后，从 `ctx.imap()?` 或 `ctx.pop3()?` 取得默认账号的句柄。按租户单独建连时，使用 `kxed::plugins::mail` 下的 `imap` 和 `pop3` 模块。

| 操作 | IMAP | POP3 |
| --- | --- | --- |
| 多账号 | `ImapClient::connect(&ImapAccountConfig)` | `Pop3Client::connect(&Pop3AccountConfig)` 立即连接，`from_account` 延后建连 |
| 浏览 | `list_mailboxes` 列出邮箱，`select_mailbox` 选中，`examine_mailbox` 只读打开 | `stat`、`list`、`uidl` 列出状态、大小和标识 |
| 读取 | `search`、`fetch_uid`、`fetch_since_uid` | `top`、`retrieve`、`fetch_new_since` |
| 改动 | `set_seen`、`add_flags`、`remove_flags`、`move_uid`、`delete_uid` | `delete` 标记删除，`reset` 撤回当前会话的删除标记，`quit` 提交并关闭连接 |
| 会话 | 用 `ImapIdleCancel` 结束 `idle`，发出 `DONE` | `noop` 检查连接 |
| 替身 | `MailPlugin::new().with_imap_fake(ImapFake::new())` | `MailPlugin::new().with_pop3_fake(Pop3Fake::new())` |

**IMAP 增量同步**要把邮箱、`UIDVALIDITY` 和上次处理成功的 UID 一起保存。若 `fetch_since_uid` 报告 `UIDVALIDITY` 变更，重新建立该邮箱的进度，旧 UID 已不能标识原来的邮件。参见 [IMAP 操作](../src/mail/imap/client/ops.rs)。

**POP3 增量同步**要保存处理成功的 UIDL 集合。`fetch_new_since(&seen_uids)` 先过滤已处理邮件，再用 `LIST` 检查 `max_message_bytes`。不要把当前连接的消息序号当成跨会话标识。参见 [POP3 客户端](../src/mail/pop3/client.rs)。

### 与 NotifyPlugin 协同投递

业务写库与通知入队可放在同一个事务中。提交后由 [Notify 的邮件通道](NOTIFY.md#邮件通道与大附件) 调用 SMTP，负责退避、重试和死信重放。数据库回滚无法撤回已交给 SMTP 的邮件，避免在事务中直接发送。

### 测试替身 MailFake

`Mailer::fake(&fake)` 可在测试中拦截出站邮件，仍会检查地址、附件大小和 MIME 编码。下面先发送带附件的欢迎邮件，再让下一次发送返回临时错误。集成测试可把同一个 `MailFake` 传给 `MailPlugin::fake(fake.clone())`。

<!-- 不编译：应用侧集成测试使用 MailFake 示例 -->
```rust,ignore
use kxed::plugins::mail::{MailAttachment, MailError, MailFake, MailMessage, Mailer};

fn welcome() -> MailMessage {
    MailMessage::new()
        .from("noreply@example.com")
        .to("alice@example.com")
        .subject("欢迎加入")
        .text("请查阅附件。")
        .attachment(MailAttachment::bytes("guide.txt", "text/plain", b"guide".to_vec()))
}

async fn test_welcome_email() {
    let fake = MailFake::new();
    let mailer = Mailer::fake(&fake);
    mailer.send(welcome()).await.expect("欢迎邮件应发送成功");
    fake.assert_sent_count(1);
    fake.assert_sent_to("alice@example.com");
    fake.assert_sent(|mail| mail.subject().contains("欢迎") && mail.attachments().len() == 1);

    fake.fail_next(MailError::Transient {
        status: Some(421),
        reason: "try again later".into(),
    });
    assert!(matches!(
        mailer.send(welcome()).await,
        Err(MailError::Transient { status: Some(421), .. })
    ));
}
```

## 配置

同一 `MailPlugin` 管理启用的协议。下表以 `config` 目录下的 `mail.toml` 为例。主机与端口的字段在发信和收信时不同。

| 协议 | 文件中的表和字段 | 覆盖主机的环境变量 | 认证方式 |
| --- | --- | --- | --- |
| [SMTP](../../../docs/reference/CONFIGURATION.md#smtp-邮件发送) | `[smtp]` 下写 `smtp_host`、`smtp_port`，默认 587 | `KXED__MAIL__SMTP__SMTP_HOST` | 密码模式下用户名与密码成对设置或同时省略。设 `auth_mechanism = "xoauth2"` 后改用用户名和 `oauth2_access_token` |
| [IMAP](../../../docs/reference/CONFIGURATION.md#imap-邮件接收) | `[imap]` 下写 `host`、`port`，默认 993 | `KXED__MAIL__IMAP__HOST` | `username` 配 `password` 或 `oauth2_token`，两种凭据互斥 |
| [POP3](../../../docs/reference/CONFIGURATION.md#pop3-邮件接收) | `[pop3]` 下写 `host`、`port`，默认 995 | `KXED__MAIL__POP3__HOST` | 同 IMAP，另保存已处理的 UIDL |

从 `0.0.19-alpha` 标签升级到当前源码时，把旧的顶层 `mail` 发信字段移入 `mail.smtp`，把 `mail_imap`、`mail_pop3` 移入 `mail.imap`、`mail.pop3`。将原先分开的收信插件换成 `MailPlugin`，检查部署环境中相应的密钥路径。旧配置文件也要移走，避免同时加载两套段名。

IMAP 和 POP3 默认以隐式 TLS 建连。单次命令默认限时 30 秒，连接默认限时 5 秒。单批最多拉取 50 封，单封默认上限分别为 25 MiB 和 20 MiB。IMAP 的 `IDLE` 默认等待 29 分钟。需要在启动时验证连通性时，再对相应协议设置 `verify_on_startup = true`。

## 错误分类与 Prometheus 指标

`MailError` 完整实现 `CallFailure`，转成 `AppErr` 时只返回固定文案，响应里不带上游地址和认证凭据。排查用的明细记在服务端日志和死信表里。

| `MailError` 变体 | 重试分类（`FailureClass`） | HTTP 状态码 | 错误码 | 典型原因 |
| --- | --- | ---: | --- | --- |
| `InvalidRequest` | `Settled`（不重试） | 400 | `mail_invalid_request` | 邮箱格式非法、CRLF 注入、超收件人或附件上限 |
| `AttachmentNotFound` | `Settled`（不重试） | 404 | `mail_attachment_not_found` | 对象存储中指定的附件对象不存在 |
| `AttachmentFailed` / `TemplateFailed` | `Settled`（不重试） | 500 | `mail_attachment_failed` / `mail_template_failed` | 附件权限拒绝、未注册所需插件或模板渲染出错 |
| `Rejected` | `Settled`（不重试） | 502 | `mail_rejected` | SMTP 服务端返回 5xx 永久拒收或认证失败 |
| `AttachmentUnavailable` / `DeadlineExceeded` / `Unavailable` / `Transient` | `NotExecuted`（可安全重试） | 503 | `mail_attachment_unavailable` / `mail_deadline_exceeded` / `mail_unavailable` | 对象存储抖动、调用期限已尽、TLS/建连失败或 SMTP 4xx |
| `Timeout` / `Interrupted` | `Indeterminate`（建议带 `Message-ID` 重试） | 504 / 502 | `mail_timeout` / `mail_interrupted` | 发送超时或传输中断，对方可能已收信 |

| 指标 | 类型与标签 | 含义 |
| --- | --- | --- |
| `kxed_mail_send_total` | Counter（`outcome`） | 发信结局累计次数（`ok` / `invalid` / `attachment_failed` / `template_failed` / `timeout` / `transient` / `interrupted` / `rejected` / `cancelled`） |
| `kxed_mail_send_duration_seconds` | Histogram | 单次发信端到端耗时（含模板渲染与附件拉取，单位秒） |
| `kxed_mail_attachment_bytes` | Histogram | 发信成功时的单封邮件附件总字节数分布 |
| `kxed_mail_in_flight` | Gauge | 当前正在发送中的在途邮件数 |
| `kxed_mail_imap_operations_total` | Counter（`op`, `outcome`） | IMAP 命令执行累计次数 |
| `kxed_mail_imap_operation_duration_seconds` | Histogram（`op`） | IMAP 单次命令耗时（秒） |
| `kxed_mail_imap_messages_total` | Counter | IMAP 成功拉取的邮件封数累计 |
| `kxed_mail_imap_in_flight` | Gauge | 当前在途 IMAP 操作数 |
| `kxed_mail_pop3_ops_total` | Counter（`op`, `outcome`） | POP3 命令执行累计次数 |
| `kxed_mail_pop3_op_duration_seconds` | Histogram（`op`） | POP3 单次命令耗时（秒） |
| `kxed_mail_pop3_message_bytes` | Histogram | POP3 单封拉取邮件字节数分布 |
| `kxed_mail_pop3_in_flight` | Gauge | 当前在途 POP3 操作数 |
