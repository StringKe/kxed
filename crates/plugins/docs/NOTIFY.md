# 站内信与外部通知

[官方插件](README.md)

站内信和业务记录一起提交。外部渠道先写待发记录，再由 `NotifyRelay` 投递。使用 `HttpChannel` 时另开 `http-client`。见[通知教程](../../../docs/guide/13-notifications.md)。

```mermaid
flowchart LR
    biz["ctx.notify(&to, n).within(&txn)"] --> txn["同一数据库事务提交"]
    txn --> inbox["kxed_notifications 站内信表（立即可读）"]
    txn --> outbox["kxed_notify_outbox 待投递表"]
    outbox --> relay["后台 NotifyRelay（租约领取 + 退避重试）"]
    relay --> push["InstalledUserPush 在线实时推送（WebSocket）"]
    relay --> ext["应用外部渠道（短信 / Webhook / 邮件，超限入死信）"]
```

## 快速接入

```toml
[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", branch = "main", features = [
    "notify",
    "seaorm-sqlite",
    "seaorm-migration",
] }
```

在应用配置中填写可写的 SQLite 数据库路径。下例使用 `with_auto_migrate` 执行插件声明的迁移。应用已有业务迁移时见[数据库表迁移](#数据库表迁移)。

```toml
# config/database.toml
url = "sqlite://notifications.db?mode=rwc"
```

下例将站内信和待投递记录写入同一个事务。事务提交后，`NotifyRelay`才尝试推送。示例以当前登录用户为收件人，省略了应用认证、订单权限检查与状态更新。实际发货时应按订单查收件人，并在同一个事务中更新订单。

`CursorQuery` 是原生路由的提取器，因此用 `get(unread_inbox)` 注册收件箱。可参考[完整后端示例](../../../examples/full-backend/src/notice.rs)接入在线推送。

<!-- 不编译：应用侧经 kxed 主包接入示例 -->
```rust,ignore
use kxed::plugins::notify::{Channels, DatabaseNotification, Notification, NotifyPlugin, Recipient};
use kxed::plugins::seaorm::{MigrationLock, SeaOrmPlugin};
use kxed::prelude::*;
use kxed::serde_json::{json, Value};

struct OrderShipped {
    order_id: i64,
}

impl Notification for OrderShipped {
    const NAME: &'static str = "order_shipped";

    fn via(&self, _to: &Recipient) -> Channels {
        Channels::new().database().push()
    }

    fn to_database(&self) -> Value {
        json!({ "title": "订单已发货", "order_id": self.order_id })
    }
}

#[derive(Serialize, Deserialize, Validate, ToSchema)]
pub struct ShipOrder {
    #[garde(range(min = 1))]
    pub order_id: i64,
}

#[mutation(name = "orders.ship", post = "/api/orders/{order_id}/ship")]
pub async fn ship_order(ctx: &AppCtx, input: ShipOrder) -> Result<(), AppErr> {
    let order_id = input.order_id;
    let to = ctx.require_identity().await?.uid();
    let db = ctx.db()?;
    let txn = kxed::plugins::seaorm::begin_transaction(&db).await?;
    // 在同一个 txn 中更新订单状态...
    ctx.notify(&to, OrderShipped { order_id }).within(&txn).await?;
    txn.commit().await?;
    Ok(())
}

async fn unread_inbox(ctx: AppCtx, query: CursorQuery) -> Result<Collection<DatabaseNotification>, AppErr> {
    let me = ctx.require_identity().await?.uid();
    Ok(ctx.notifications(&me).unread().page(&query).await?)
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .plugin(SeaOrmPlugin::new().with_auto_migrate(MigrationLock::new("app.migrations")))
        .plugin(NotifyPlugin::new())
        .routes(|router| {
            router.route("/api/inbox", get(unread_inbox));
        })
        .run()
        .await
}
```

## 选择渠道与处理回执

### 定义与发送通知

为每种业务通知实现 `Notification`（`NAME` 为客户端识别标识，`via` 按收件人返回投递通道组合，返回空 `Channels::new()` 时静默跳过；在线推送载荷默认复用 `to_database`，也可单独覆写 `to_push`）：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_core::{AppCtx, AppErr, GuardName, Uid};
use kxed_plugins::notify::{AppCtxNotify, Channels, Notification, Recipient};
use kxed_plugins::seaorm::sea_orm::{SqliteTransactionMode, TransactionOptions, TransactionTrait};
use kxed_plugins::seaorm::AppCtxDatabase;
use serde_json::{json, Value};

struct InvoicePaid {
    invoice: u64,
}

impl Notification for InvoicePaid {
    const NAME: &'static str = "invoice_paid";

    fn via(&self, _to: &Recipient) -> Channels {
        Channels::new().database().push()
    }

    fn to_database(&self) -> Value {
        json!({ "invoice": self.invoice })
    }
}

async fn pay(ctx: AppCtx, guard: &GuardName, user_id: &str, invoice: u64) -> Result<(), AppErr> {
    let to = Uid::of(guard, user_id);
    let immediate = TransactionOptions {
        sqlite_transaction_mode: Some(SqliteTransactionMode::Immediate),
        ..TransactionOptions::default()
    };
    let transaction = ctx.db()?.begin_with_options(immediate).await?;
    ctx.notify(&to, InvoicePaid { invoice }).within(&transaction).await?;
    transaction.commit().await?;
    Ok(())
}
```

延迟与批量发送：`Notify` 与 `NotifyMany` 均支持 `.deliver_at(DateTimeUtc)` 和 `.delay(Duration)`（零 schema 变更直接写 outbox `lease_until`），并可通过 `ctx.notify_many(recipients, notification)` 经分块 multi-row INSERT 原子群发。需要按收件人独立隔离写入时调用 `.send_individually().await`（在外部 SQL 事务内经 `.within(&txn).send_individually()` 时按收件人建立 savepoint 隔离，不支持事务内单收件人隔离的后端在写入前返回 `InvalidRequest`）；全部成功返回 `Ok(outcomes)`，存在任一失败项时返回 `Err(NotifyError::BatchFailed { outcomes })`，可通过 `batch_outcomes()` 或 `into_batch_outcomes()` 按原顺序读取每人结果以仅重试失败项。

收件人（`Recipient`）寻址与多租户隔离规则：

- **按 Guard 隔离用户收件人**：有登录上下文时传 `identity.uid()`，后台任务只有用户 ID 时传 `Uid::of(&ctx.default_guard()?, id)`（格式 `<guard>:<subject>`）。不要传不带 guard 的裸字符串 ID，不同 guard 下的同一个 ID 会指向不同的人。
- **组织或项目级收件人**：使用 `Recipient::entity("team", id)`，支持写入站内信与自定义应用通道（不支持在线连接 `push`）。多租户应用若希望同一用户的站内信按租户独立分箱，可用 `Recipient::entity("member", format!("{tenant}:{user}"))` 存取站内信，另用 `identity.uid()` 触发实时推送。

### 站内信

调用 `ctx.notifications(&to)` 获取绑定该收件人的站内信查询与状态更新句柄。`to` 要取自已认证身份。直接用客户端传来的值，调用者就能读别人的站内信。

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_core::{AppCtx, AppErr, Collection, CursorQuery};
use kxed_plugins::notify::{AppCtxNotify, DatabaseNotification};

async fn inbox(ctx: AppCtx, query: CursorQuery) -> Result<Collection<DatabaseNotification>, AppErr> {
    let me = ctx.require_identity().await?.uid();
    Ok(ctx.notifications(&me).unread().page(&query).await?)
}

async fn mark_read(ctx: AppCtx, id: String) -> Result<(), AppErr> {
    let me = ctx.require_identity().await?.uid();
    ctx.notifications(&me).mark_read(&id).await?;
    Ok(())
}
```

| 方法 | 作用 |
| --- | --- |
| `.page(&cursor_query)` / `.unread().page(&cursor_query)` | 按时间倒序游标分页返回全部或未读站内信 `Collection<DatabaseNotification>` |
| `.unread_count()` | 查询当前收件人的未读总数 |
| `.mark_read(id)` / `.mark_all_read()` | 单条标记已读（跨收件人或已读返 `false`）或一键全部标为已读 |
| `.delete(id)` | 删除指定站内信（过期历史消息可由应用自定义 Cron 定期按 `created_at` 清理） |

与 Fly 管理后台联动：Fly 顶部通知铃铛与抽屉直接读取此表（识别正文中的 `title`、`body`、`url` 或多语言键 `title_key`、`body_key`，见 [Fly 通知中心](../../livecell/docs/FLY.md#通知中心)）。在线 WebSocket 客户端收到的实时推送帧格式为 `{"kind":"kxed.notification","body":{"id":"..","name":"..","body":{..}}}`，其中 `id` 与站内信主键一致，方便前端去重与调标记已读接口。

### 应用通道

接入短信网关、邮件服务或企微/Slack/飞书机器人时，实现 `NotifyChannel` 并通过 `NotifyPlugin::with_channel(name, channel)` 注册；纯 JSON Webhook 可直接使用内置的 `HttpChannel::post_json(url)`（自动附带 `Idempotency-Key: <outbox_id>`）：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_core::{AppCtx, AppErr};
use kxed_plugins::notify::{ChannelDelivery, Channels, HttpChannel, Notification, NotifyChannel, NotifyPlugin, Recipient};
use serde_json::{json, Value};

struct SmsGateway;
impl SmsGateway {
    async fn send(&self, _key: u64, _phone: &str, _text: &str) -> Result<(), AppErr> { Ok(()) }
}

struct SmsChannel;
impl NotifyChannel for SmsChannel {
    type Error = AppErr;

    async fn deliver(&self, ctx: &AppCtx, delivery: &ChannelDelivery) -> Result<(), AppErr> {
        let gateway = ctx.require_state::<SmsGateway>()?;
        let phone = delivery.body["phone"].as_str().ok_or_else(|| AppErr::unprocessable("missing phone"))?;
        let text = delivery.body["text"].as_str().unwrap_or_default();
        gateway.send(delivery.outbox_id, phone, text).await
    }
}

struct LoginCode {
    code: u32,
    phone: String,
}

impl Notification for LoginCode {
    const NAME: &'static str = "login_code";
    fn via(&self, _to: &Recipient) -> Channels { Channels::new().custom("sms") }
    fn to_database(&self) -> Value { json!({ "code": self.code }) }
    fn to_channel(&self, _channel: &str) -> Value {
        json!({ "phone": self.phone, "text": format!("Your code is {}", self.code) })
    }
}

fn notify_plugin() -> NotifyPlugin {
    NotifyPlugin::new()
        .with_channel("sms", SmsChannel)
        .with_channel("slack", HttpChannel::post_json("https://hooks.slack.com/services/T000/B000/XXXX"))
}
```

重试与幂等去重：`ChannelDelivery::outbox_id` 在跨进程重试期间保持不变，可传给下游网关作幂等键；通道可覆写 `NotifyChannel::deliver_outcome` 返回 `ChannelOutcome::Delivered`、`ChannelOutcome::Dropped`（不进死信）、`ChannelOutcome::RetryAfter(delay)`（按上游限速退避）或 `ChannelOutcome::Uncertain`（请求已发出但结果不明，框架为避免重复发送不再重试，直接带 `[uncertain]` 标记移入死信等待人工核对）。直接返回 `Err` 时，`NotExecuted` / `Indeterminate` 退避重试，`Settled` 直接移入死信。

### Web Push 与 FCM 推送通道

两个特性都启用 `http-client`。需要等待服务商响应时直接调用通道的 `send`。希望进程重启后继续投递时，把通道交给 `NotifyPlugin` 并通过通知接口入队。

| 接入项 | Web Push | FCM HTTP v1 |
| --- | --- | --- |
| 特性和构造 | `notify-webpush`、`WebPushChannel::new(config)` | `notify-fcm`、`FcmChannel::new(config)` |
| 凭据 | `WebPushConfig` 提供 P-256 VAPID 密钥，ES256 签名，正文用 `aes128gcm` 加密 | `FcmConfig` 提供 Google 服务账号，RS256 签名换取 OAuth2 令牌，按凭据合并并发刷新请求 |
| 目标 | `WebPushMessage` 携带 `WebPushSubscription`，默认校验公网目标 | `FcmMessage` 的 `FcmTarget` 可选 `Token`、`Topic`、`Condition`，兼容旧的 `{"token":"..."}` |
| 载荷 | Service Worker 使用 `WebPushNotification`，声明式推送使用 `DeclarativeWebPushNotification`。可设 `WebPushUrgency` 和 `content_type` | 可设 `image`、`fcm_options`、`analytics_label`，只校验消息时设 `validate_only` |
| 失效处理 | 410 或 404 触发 `on_invalid_subscription` 或带投递信息的 `on_invalid_subscription_with_delivery` | 单设备目标返回 404 或 `UNREGISTERED` 时，触发 `on_invalid_token` 或 `on_invalid_token_with_delivery` |
| 暂时失败 | 429 或 503 带有效 `Retry-After` 时返回 `ChannelOutcome::RetryAfter` | 401 强制刷新令牌后重试一次。遇到 `QUOTA_EXCEEDED` 返回 `RetryAfter` 或可重试的限流错误 |

失效目标返回 `ChannelOutcome::Dropped`。应用在回调中移除对应订阅或设备令牌，否则后续消息仍会选中同一目标。

多租户可以实现 `WebPushCredentialResolver` 或 `FcmCredentialResolver`。只用动态凭据时调用 `from_resolver`。已有默认配置时用 `with_credential_resolver` 增加按消息选用凭据的能力，未带 `credential_key` 的消息继续用默认配置。解析和清除缓存时，通道都会去掉 `credential_key` 首尾的空白。显式传入的键不能全是空白。轮换密钥后调用 `invalidate_credential` 清掉对应缓存，或调用 `clear_credential_cache` 全部清除。参见 [FCM 目标与凭据测试](../src/notify/fcm/tests/targets_and_resolver.rs)。

### 短信选路、回执与重复发送

厂商适配器实现 `SmsProvider`。同步验证码可以直接调用 `SmsProvider::send` 或 `SmsChannel::send`。异步通知把 `SmsChannel::new(router)` 注册为通道。短信路由只需 `notify` 特性。

`SmsRouter` 从 `SmsMessage` 的 `metadata` 读取 `region` 和 `scene`，依次查找精确组合、地区默认、场景默认、全局默认。用 `set_route`、`set_region_default`、`set_scene_default`、`set_default_route` 分别配置。直接调用 `send_routed` 或 `send_via` 时，可从 `SmsDispatchResult` 查看每次尝试的 `SmsAttemptTrace`。

| 本次结果 | 后续操作 |
| --- | --- |
| 未注册该厂商或明确返回 `Rejected` | 有备用通道时继续尝试 |
| `Accepted` | 停止切换，等待送达回执 |
| `Uncertain` | 停止切换。异步通道将消息移入死信，可用 `on_uncertain` 告警。先向厂商查单再决定是否补发 |
| 厂商直接返回 `Err(SmsError)` | 路由器向调用方返回错误，不自动切换到下一家 |

需要查单或解析厂商回调时，用 `register_receipt_resolver` 注册 `SmsReceiptResolver`，先查看 `SmsCapabilities`。调用 `query_report` 取得 `SmsDeliveryReport`，或用 `parse_receipts` 解析为 `SmsDeliveryReceipt`。参见 [短信路由测试](../src/notify/sms/router_tests.rs)。

### 邮件通道与大附件

同时开启主包 `notify` 与 `mail` 特性并注册 `MailPlugin` 后，可直接挂载内置的 `SmtpChannel` 经 Outbox 异步可靠发信（详见 [邮件发送插件](MAIL.md)）：

<!-- 不编译：应用侧经 kxed 主包组合 NotifyPlugin 与 SmtpChannel 示例 -->
```rust,ignore
use kxed::plugins::mail::MailPlugin;
use kxed::plugins::notify::{
    Channels, Notification, NotifyPlugin, Recipient, SmtpChannel, SmtpChannelAttachment,
    SmtpChannelMessage,
};
use kxed::prelude::*;
use kxed::serde_json::{json, Value};

struct InvoiceEmail {
    email: String,
    invoice_no: String,
    pdf_key: String,
}

impl Notification for InvoiceEmail {
    const NAME: &'static str = "invoice_email";

    fn via(&self, _to: &Recipient) -> Channels {
        Channels::new().database().custom("email")
    }

    fn to_database(&self) -> Value {
        json!({ "title": "发票已生成", "invoice_no": self.invoice_no })
    }

    fn to_channel(&self, _channel: &str) -> Value {
        SmtpChannelMessage::new(&self.email, format!("发票 {}", self.invoice_no))
            .text("请查看附件中的电子发票。")
            .template("mail/invoice.html", json!({ "invoice_no": self.invoice_no }))
            .attachment(SmtpChannelAttachment::object_store(
                None,
                &self.pdf_key,
                format!("invoice-{}.pdf", self.invoice_no),
                "application/pdf",
            ))
            .to_value()
    }
}

fn plugins() -> (MailPlugin, NotifyPlugin) {
    let smtp = SmtpChannel::new()
        .with_from("Acme Billing <billing@example.com>")
        .with_message_id_domain("example.com");
    (MailPlugin::new(), NotifyPlugin::new().with_channel("email", smtp))
}
```

- **稳定幂等 `Message-ID` 与错误分级**：`SmtpChannel` 自动为每条 Outbox 记录生成 `<notify-{outbox_id}@{domain}>`（也可在 `SmtpChannelMessage::message_id(...)` 中覆写），并在多次重试时保持不变；SMTP 4xx、连接抖动与对象存储临时故障按 `NotExecuted`/`Indeterminate` 指数退避重试，5xx 拒收、非法邮箱与缺失附件按 `Settled` 直接转入死信队列。
- 通道 JSON 上限为 16,384 字节。较大的 PDF、报表和压缩包先存入[对象存储](OBJECT-STORE.md)，用 `SmtpChannelAttachment::object_store(disk, key, filename, content_type)` 在 Outbox 里登记引用。小段文本可用 `SmtpChannelAttachment::text(...)`。
- 投递时 `NotifyRelay` 再读取附件。每封邮件的附件总量受 `mail.smtp.max_attachment_bytes` 限制，默认 20 MiB，设为 0 禁止附件。投递和重试完成前保留被引用的对象。

### 数据库表迁移

默认 SQL 存储使用 `kxed_notifications`、`kxed_notify_outbox` 和 `kxed_notify_dead_letter`。服务启动时校验表结构。若提示表缺失或过旧，确认迁移和运行进程连接同一数据库并已执行迁移。

注册 `NotifyPlugin` 后，`with_auto_migrate` 和 `migrate::<Migrator>` 都能收集插件声明的迁移，见 [SeaORM 迁移](SEAORM.md#业务表迁移)。应用已有的迁移列表若显式包含 `NotifyStore::migrations()`，同名迁移只执行一次。

改表名用 `with_table_prefix` 或 `with_tables`。手写迁移时用 `NotifyStore::migrations_for` 并传入与插件一致的 `NotifyTables`。如果已有自己的存储，实现 `NotifyStoreBackend` 并用 `with_store` 注入，此时插件不再声明 SQL 迁移。见[插件初始化](../src/notify/plugin/mod.rs)。

下例演示只使用手写迁移列表。调用 `without_plugin_migrations()` 后，其他插件需要的迁移也由应用负责。

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_plugins::notify::NotifyStore;
use kxed_plugins::seaorm::sea_orm_migration::async_trait::async_trait;
use kxed_plugins::seaorm::sea_orm_migration::{MigrationTrait, MigratorTrait};
use kxed_plugins::seaorm::{MigrationLock, SeaOrmPlugin};

struct Migrator;

#[async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        NotifyStore::migrations()
    }
}

fn database() -> SeaOrmPlugin {
    SeaOrmPlugin::new()
        .migrate::<Migrator>(MigrationLock::new("app.migrations"))
        .without_plugin_migrations()
}
```

## 配置

| 配置键 | 默认值 | 含义与范围 |
| --- | ---: | --- |
| `notify.batch_size` | `100` | 单轮领取的 Outbox 行数上限，范围 `1..=1000` |
| `notify.delivery_concurrency` | `8` | 单轮并发投递的不同收件人数上限（同一收件人的多条通知严格按序串行投递），范围 `1..=64` |
| `notify.lease_duration` | `30s` | Outbox 行领取租约独占时长，范围 `1s..=1h` |
| `notify.poll_interval` | `500ms` | 空闲轮询间隔与失败退避起点，范围 `10ms..=60s`（须小于 `lease_duration`） |
| `notify.max_backoff` | `1m` | 指数退避最大间隔，范围 `poll_interval..=1h` |
| `notify.max_attempts` | `10` | 转入死信队列前的最大尝试次数，范围 `1..=1000` |
| `notify.dead_letter_retention` | `7d` | 死信记录自动清理保留期，范围 `1m..=365d` |

单条通知通道 JSON 正文上限为 16,384 字节，通知名 <= 128 字节可见 ASCII，越界返回 400 `notify_invalid_request`。

## 运行期边界、多实例与运维命令

### 投递

每个承担后台工作的服务进程（`server.role = "all"` 或 `"worker"`）托管一个 `NotifyRelay` 并接入 `BackgroundDrain` 排空；注册 `RedisPlugin` 且启用 `redis` 特性时自动经 [Outbox 唤醒通道](OUTBOX.md#运行唤醒和停机)实现跨进程实时唤醒：

- `push` 遇到离线收件人时记录 `offline` 并结清本次投递。需要用户重新上线后能查阅消息时，同时选择站内信通道。
- 外部通道通过 [Outbox](OUTBOX.md) 重试，服务商接收后若本地确认失败，可能再次投递。能识别幂等键的服务商应复用同一个投递标识。
- **滚动升级与数据库抖动免罚**：进程遇到尚不认识的新通道名（滚动发布过渡期）或遇到数据库临时故障时，自动退避或交还租约且不扣减 `attempts`；停机排空（`drain`）留出宽限期完成当前投递并主动交还剩余租约。

### N>1

- **跨节点自动分工与推送路由**：多副本共享数据库三张表，通过 Outbox 条件更新租约自动分担投递（任一节点崩溃后租约到期由存活节点接手）；执行投递的节点无需自己持有目标用户的 WebSocket 连接，底层自动按 `Uid` 路由到连接所在节点下发。各节点时钟偏差需远小于 `notify.lease_duration`。

### 运维命令、Fly 面板与指标

同时启用 `livecell-fly` 与 `notify` 时，可将内置的 `NotifyChannelsResource` 与 `NotifyDeadLettersResource` 挂载至 Fly 后台（数据面由 `NotifyAdmin` / `StoreNotifyAdmin` 提供，自动经 `AppState` 注入），在网页端查看各通道积压与死信，并执行按通道、单条或批量重放与清理。

| CLI 命令 | 作用 |
| --- | --- |
| `notify status` | 查看各通道当前待投递积压数、最老等待秒数与死信数 |
| `notify dead list [--channel <name>] [--limit <n>] [--after <id>]` | 分页查看死信详情与失败原因 |
| `notify dead retry (<id>... \| --all) [--channel <name>] [--after <id>] [--dry-run]` | 将指定或全部死信重新放回 Outbox 投递。`--all` 单次至多 10,000 条，还有剩余时结果带 `next`，用 `--after <next>` 接着处理。`--channel` 和 `--after` 只能与 `--all` 同用 |
| `notify dead purge (<id>... \| --all) [--channel <name>] [--dry-run]` | 提前物理删除死信记录（破坏性命令，非交互终端带 `--force`）。`--all` 单次至多 10,000 条，再次运行继续删除 |

`retry` 和 `purge` 加 `--dry-run` 只预览会处理哪些死信，不改存储。

开启主包 `notify` 特性后，`/metrics` 自动输出以下指标（`NotifyError` 映射为 400 `notify_invalid_request`、503 `notify_unavailable` 与 500 `notify_failed`；其中 `BatchFailed` 全部失败项均为 `Unavailable` 时失败分类为 `NotExecuted`，其余为 `Settled`）：

| 指标 | 含义 |
| --- | --- |
| `kxed_notify_deliveries_total{channel,outcome}` | 各通道投递计数（`delivered`/`dropped`/`offline`/`unconfirmed`/`retried`/`unavailable`/`failed`） |
| `kxed_notify_dead_letters_total{channel}` | 累计进入死信队列的通知数 |
| `kxed_notify_outbox_pending_rows{channel}` | 当前待投递积压行数（每 5s 刷新，封顶 100,000） |
| `kxed_notify_outbox_oldest_age_seconds{channel}` | 最早一条未投递记录的等待秒数 |
| `kxed_notify_relay_round_failure_total` | Relay 轮次因数据库异常失败的次数 |
| `kxed_notify_relay_last_success_timestamp_seconds` | 最近一次成功完成投递轮次的 Unix 秒级时间戳 |
