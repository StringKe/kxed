# kxed-plugin-notify

`kxed-plugin-notify` 是官方通知 plugin。一种通知声明自己走哪些通道，handler、Task、durable 订阅与命令里用 `ctx.notify(&to, n)` 发送，用 `ctx.notifications(&to)` 读站内信。站内信与业务写入在同一个事务里落库；在线推送与应用登记的通道（短信、Slack、邮件）先写进 outbox，提交后由后台 relay 按租约投递，失败有退避、死信和运维命令。

```toml
[dependencies]
kxed-core = { git = "https://github.com/StringKe/kxed.git" }
kxed-plugin-seaorm = { git = "https://github.com/StringKe/kxed.git", features = ["postgres", "migration"] }
kxed-plugin-notify = { git = "https://github.com/StringKe/kxed.git" }
```

kxed 还没有发布到 crates.io，依赖写成 git 依赖，写法见[仓库 README 快速开始](../../README.md#快速开始)。

应用可以直接把 `NotifyPlugin::new()` 注册到 `kxed-core` lifecycle，也可以启用 `kxed` 的 `notify` feature 后使用 `kxed::plugins::notify`，`AppCtxNotify` 随 `kxed::prelude` 引入。`NotifyPlugin` 依赖 `SeaOrmPlugin`，数据库驱动由 `seaorm-*` feature 选择。

本文代码按直接依赖写。`HttpChannel` 在本 crate 的 `http` feature 里，经 facade 时同时打开 `notify` 与 `http-client` 即有。只依赖 `kxed` 时写 `use kxed::plugins::notify::{Channels, Notification, NotifyPlugin, Recipient};`，`AppCtx`、`AppErr`、`ctx.notify`、`ctx.notifications`、`ctx.db()` 与 `begin_write` 随 `use kxed::prelude::*;` 引入，换算规则见[官方插件总表的经 facade 使用](../README.md#经-facade-使用)，完整工程见[通知教程](../../docs/guide/17-notifications.md)。

## 定义与发送

通知是一个实现 `Notification` 的类型：`NAME` 是落库与下发给客户端的稳定名字，`via` 返回这条通知发给某个收件人时走的通道，`to_database` 返回站内信正文。在线推送的正文缺省与站内信相同，要不同时覆写 `to_push`。

```rust
use kxed_core::{AppCtx, AppErr, GuardName, Uid};
use kxed_plugin_notify::{AppCtxNotify, Channels, Notification, Recipient};
use kxed_plugin_seaorm::sea_orm::{SqliteTransactionMode, TransactionOptions, TransactionTrait};
use kxed_plugin_seaorm::AppCtxDatabase;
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
    // 业务写入用同一个 `transaction`。
    ctx.notify(&to, InvoicePaid { invoice })
        .within(&transaction)
        .await?;
    transaction.commit().await?;
    Ok(())
}
```

`ctx.notify(&to, n).await?` 不带 `.within` 时自行开事务并提交。带 `.within(&txn)` 时通知随业务事务提交或回滚：回滚后没有站内信，也不会推送。事务要开在 `SeaOrmPlugin` 的库上，SQLite 上以 IMMEDIATE 开始，先读后写的业务事务因此不会在升级写锁时失败；上面按直接依赖写出了 IMMEDIATE 选项，经 facade 时写 `ctx.db()?.begin_write().await?`（`BeginWrite` 随 prelude 引入），与 Task、Event 的 `.within` 同一写法，见[通知教程](../../docs/guide/17-notifications.md)。

返回值 `Sent` 带通知 id（32 位十六进制的 UUIDv7）与这次实际走的通道。`via` 返回 `Channels::new()` 时不写任何东西，适合「收件人关闭了这类通知」的场景。

`ctx.notify` 与 `ctx.notifications` 的收件人收 `impl Into<Recipient>`，登录用户直接传它的 `Uid`：有身份时写 `identity.uid()`，手里只有账户 id 时写 `Uid::of(&guard, id)`，同一个值也直接交给 `ctx.push` 与 Livecell 的 `ctx.livecell()?.notify`。`Recipient::user(&identity)` 与 `Recipient::user_of(&guard, id)`（参数顺序与 `Uid::of` 相同）得到同一个收件人。不在请求里的代码（Task、Cron、durable 订阅、命令）没有身份，guard 用 auth 的 `ctx.default_guard()?`（`AppCtxAuth`，即 `auth.default_guard`）取，不在代码里写死 guard 名。收件人的种类是 `identity`，id 是 `Uid::of(guard, subject)` 的文本 `<guard>:<subject>`，与框架给 channels 和 `Sse::from_topic` 连接登记的 uid、`Identity::uid()` 相同，所以两个 guard 的同名 subject 各有各的站内信，在线推送也只到所属 guard 的连接；自己 `bind` 的连接写 `bind(identity.uid())` 才收得到推送。id 上限 `MAX_RECIPIENT_ID_BYTES` 是 289 字节，容纳最长 32 字节的 guard 名、`:` 与 `Identity` 允许的 256 字节 subject。

`Recipient::entity("team", id)` 表示用户之外的实体，它们没有在线连接，只能收站内信：对它选 `push` 通道时 `notify` 返回 `InvalidRequest`。它不叫 `of`，与指定登录用户的 `Uid::of(guard, subject)` 在名字上就分开。用户种类 `identity` 与升级前的 `user` 只能由带 guard 的 uid 得到，`Recipient::entity("user", id)` 这类手写种类的收件人与不带 guard 的裸 uid（`Uid::from("42")`）在发送和读站内信时都返回 `InvalidRequest`，不会绕过 guard；同一个裸 uid 交给 Livecell 的 `ctx.livecell()?.notify` 也返回 400 `notify_invalid_request`。

本 plugin 不带邮件、短信客户端：应用实现 `NotifyChannel` 登记自己的通道，见下文的[应用通道](#应用通道)；不需要站内信、只发一封事务邮件时也可以写 `#[on(E, durable)]` 订阅者或 Task，见 [SPEC 能力边界的事务邮件一行](../../docs/SPEC.md#11-能力边界)。

`Recipient` 没有租户维度，收件人只由 kind 与 id 决定，同一个用户 id 在所有租户下是同一个收件人。多租户应用按下面两种情况处理：

- 用户 id 在同一个 guard 内也不是全局唯一（不同租户里可能有同一个 id）时，`Identity::subject()` 本身要带上租户，例如 `acme:42`，用户收件人与在线连接的 uid 才不会跨租户。
- 同一个用户属于多个租户、站内信要按租户分开时，站内信用带租户的收件人发送与读取，例如 `Recipient::entity("member", format!("{tenant}:{user}"))`；在线推送另用 `identity.uid()` 只选 `push` 通道发一次。

| 通道 | 写法 | 何时可见 | 保证 |
| --- | --- | --- | --- |
| 站内信 | `Channels::new().database()` | 发送所在的事务提交后立即可读 | 与业务写入同一事务，要么都有要么都没有 |
| 在线推送 | `Channels::new().push()` | 提交后由 relay 推给收件人此刻在线的全部连接 | 尽力而为：离线不补发，见「投递」 |
| 应用通道 | `Channels::new().custom("sms")` | 提交后由 relay 交给 `NotifyPlugin::with_channel("sms", ..)` 登记的通道 | 至少一次：失败退避重试，用尽或确定失败进死信，见「应用通道」 |

站内信是事实来源，在线推送只是让在线用户马上看到的提示。需要「一定看到」的通知两个通道都选。

## 站内信

`ctx.notifications(&to)` 返回这个收件人的站内信句柄，每个操作都带收件人条件。`to` 取自可信身份，不取自请求参数。

```rust
use kxed_core::{AppCtx, AppErr, Collection, CursorQuery};
use kxed_plugin_notify::{AppCtxNotify, DatabaseNotification};

async fn inbox(
    ctx: AppCtx,
    query: CursorQuery,
) -> Result<Collection<DatabaseNotification>, AppErr> {
    let me = ctx.require_identity().await?.uid();
    Ok(ctx.notifications(&me).unread().page(&query).await?)
}

async fn mark_read(ctx: AppCtx, id: String) -> Result<(), AppErr> {
    let me = ctx.require_identity().await?.uid();
    ctx.notifications(&me).mark_read(&id).await?;
    Ok(())
}
```

| 方法 | 结果 |
| --- | --- |
| `.page(&query)` | 新的在前的一页，`query` 是 handler 参数 `CursorQuery`（`?after=<token>&limit=20`），返回的 `Collection` 可直接作为响应 |
| `.unread()` | 让 `page` 只返回未读 |
| `.unread_count()` | 未读条数 |
| `.mark_read(id)` | 标为已读；不属于这个收件人、不存在或已读过时返回 `false` |
| `.mark_all_read()` | 把全部未读标为已读，返回条数 |
| `.delete(id)` | 删除一条；不属于这个收件人或不存在时返回 `false` |

`DatabaseNotification` 的字段是 `id`、`name`、`body`、`read_at` 与 `created_at`，时间序列化为 RFC 3339。站内信不自动清理，保留期由应用用自己的 Cron 按 `created_at` 删除 `kxed_notifications` 的行，`created_at` 上有索引。

Fly Panel 的通知中心（铃铛与 Drawer）读的就是这里的站内信，正文里的 `title`、`body` 与 `url` 三个字符串键是它显示的标题、说明与「查看」链接；写入时不知道读者语言的通知改写 `title_key`、`body_key`，值是应用文案目录的 key，打开抽屉时按读者的页面语言翻译，优先于同名的 `title`、`body`；同时开 `livecell-fly` 时，在线推送经过 relay 还会刷新收件人打开着的 Panel 页面，只选 `database` 的通知在不带 `.within` 的发送提交后经 `InstalledUserPush::refresh_inbox` 同样刷新，见 [Fly 的通知中心](../../docs/FLY.md#通知中心)。

## 客户端收到的帧

在线推送以事件 `kxed.notification` 下发，WebSocket 客户端收到的 JSON 是：

```json
{"kind":"kxed.notification","body":{"id":"0199c2f0a1b27c3e9d4f5a6b7c8d9e0f","name":"invoice_paid","body":{"invoice":7}}}
```

`body.id` 是通知 id，与站内信的 `id` 相同：客户端用它去重，也用它调用标记已读的接口。`body.name` 是 `Notification::NAME`，`body.body` 是 `to_push` 的返回值。

## 应用通道

短信、Slack、邮件这类通道由应用实现 `NotifyChannel` 并登记。通知在 `via` 里用 `Channels::custom(name)` 选它，正文由 `to_channel(name)` 给出，缺省与站内信相同：

```rust
use kxed_core::{AppCtx, AppErr};
use kxed_plugin_notify::{ChannelDelivery, Channels, HttpChannel, Notification, NotifyChannel, NotifyPlugin, Recipient};
use serde_json::{json, Value};

/// 应用自己的短信网关客户端，由 `App::provide` 放进 state。
struct SmsGateway;

impl SmsGateway {
    async fn send(&self, _key: u64, _phone: &str, _text: &str) -> Result<(), AppErr> {
        Ok(())
    }
}

struct SmsChannel;

impl NotifyChannel for SmsChannel {
    type Error = AppErr;

    async fn deliver(&self, ctx: &AppCtx, delivery: &ChannelDelivery) -> Result<(), AppErr> {
        let gateway = ctx.require_state::<SmsGateway>()?;
        let phone = delivery.body["phone"].as_str().ok_or_else(|| AppErr::unprocessable("the notification has no phone"))?;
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

    fn via(&self, _to: &Recipient) -> Channels {
        Channels::new().custom("sms")
    }

    fn to_database(&self) -> Value {
        json!({ "code": self.code })
    }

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

应用通道的行与在线推送写进同一张 outbox，由同一个 relay 按租约领取，`notify.*` 的批量、并发、退避、尝试次数与死信保留期同样适用，死信用同一组 `notify dead` 命令查看、重放与删除。同一收件人的行按发送顺序逐条投递。`deliver` 收到的 `ctx` 没有请求，截止时刻是本轮投递的截止（四分之三租约），`ctx.require_state` 与各 plugin 的访问器照常可用。

`ChannelDelivery` 的字段是 `outbox_id`、`notification_id`、`name`、`recipient`、`body` 与 `attempts`（含本次）。投递至少一次：`outbox_id` 是幂等键，同一行重试与被其他进程接手时不变，交给短信或邮件服务作去重键或 `Message-ID`；`notify dead retry` 按新的 outbox 行重放，键随之改变，通知 id 不变。

| `deliver` 的结局 | 去向 |
| --- | --- |
| `Ok(())` | 删除，计 `delivered` |
| 错误的 `CallFailure::class()` 是 `NotExecuted` 或 `Indeterminate`（如 503、502） | 计一次尝试，按 `backoff` 退避后重试，到 `notify.max_attempts` 进死信 |
| 错误的 `class()` 是 `Settled`（如 4xx、号码非法） | 直接进死信 |
| 本轮截止前没有返回 | 计一次尝试后重试：投递可能已经执行，接收方按 `outbox_id` 去重 |
| 正文无法解析成 JSON | 直接进死信 |

死信与 `last_error` 的原因写成 `<code>: <Display>`，code 取 `CallFailure::code()`；错误的 `Display` 会写进库里，不要带凭据或完整的密钥 URL。指标的 `channel` 标签是登记的名字，`notify status` 列出本进程登记的全部通道。

通道名是 1 到 32 字节的 `[a-z0-9_.-]`，不能是 `push`、`database` 或已登记的名字，违反时 `config check` 预检与启动都以配置错误失败。`via` 选了本进程没有登记的名字时 `notify` 返回 `InvalidRequest`，什么都不写。收件人可以是任何种类，`Recipient::entity` 也可以选应用通道。通道依赖别的 plugin 时覆写 `NotifyChannel::declare` 声明，缺少时启动失败。

`HttpChannel::post_json(url)`（`http` feature）把 `to_channel` 的返回值原样 POST 到 `url`，带 `Idempotency-Key: <outbox_id>`，适合 Slack、飞书这类 incoming webhook 和应用自己的投递服务。请求经 `HttpClientPlugin` 发出，期限取 `http_client.timeout` 与本轮截止中较早的，`http_client.only_public_targets` 与测试的 `HttpFake` 照常生效；它声明依赖 `HttpClientCapability`，没有注册 `HttpClientPlugin` 时启动失败。上游 2xx 算送达，不看回包内容，超过 `MAX_RESPONSE_BYTES` 或不是文本的回包同样算送达；5xx、429、408、建连失败与超时退避重试；其余 4xx 与没有跟随的 3xx 进死信。原因里的 URL 只保留 host 与像词的路径段，令牌段只记长度。

## 迁移

三张表由应用的 Migrator 建立。把 `NotifyStore::migrations()` 放在自己的迁移前面，与业务表在同一把迁移锁下执行：

```rust
use kxed_plugin_notify::NotifyStore;
use kxed_plugin_seaorm::sea_orm_migration::async_trait::async_trait;
use kxed_plugin_seaorm::sea_orm_migration::{MigrationTrait, MigratorTrait};
use kxed_plugin_seaorm::{MigrationLock, SeaOrmPlugin};

struct Migrator;

#[async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        NotifyStore::migrations()
            .into_iter()
            .chain(business_migrations())
            .collect()
    }
}

fn business_migrations() -> Vec<Box<dyn MigrationTrait>> {
    Vec::new()
}

fn database() -> SeaOrmPlugin {
    SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new("app.migrations"))
}
```

| 表 | 内容 |
| --- | --- |
| `kxed_notifications` | 站内信，主键是通知 id，按收件人与 `created_at` 建索引 |
| `kxed_notify_outbox` | 待投递的行，一条通知在一个需要投递的通道上一行，带租约列，按领取顺序与通道建索引 |
| `kxed_notify_dead_letter` | 放弃自动重试的投递，按通道与移入时刻建索引 |

三张表都有 `recipient_kind` 与 `recipient_id` 两列，登录用户的行是 `identity` 与 `<guard>:<subject>`。`NotifyStore::migrations()` 含两条迁移：第一条建表，第二条把按旧宽度 `VARCHAR(255)` 建出的 `recipient_id` 加宽到 `MAX_RECIPIENT_ID_BYTES`。连接 uid 带 guard 之前写下的用户行种类是 `user`、id 是裸 subject，新版本读不到，用 `notify recipient update --guard <name>` 改写，执行时机见 [UPGRADING 的 connection-uid-guard](../../docs/UPGRADING.md#connection-uid-guard)。

服务进程启动时探测三张表，缺表或缺列则启动失败并指出要并入的迁移。命令进程不探测，`migrate up` 因此可以在空库上运行。迁移实现了 `down`：回滚会删除三张表连同其中的通知。三张表以 `kxed_` 开头，`migrate fresh` 不删它们，重跑迁移时 `CREATE TABLE IF NOT EXISTS` 跳过已有的表，所以 `fresh` 之后站内信、待投递与死信数据都还在；开发库要连通知一起清空时用 `migrate reset` 或 `migrate refresh`。

## 投递

`push` 与应用通道的行在业务事务里写进 `kxed_notify_outbox`，一个通道一行。每个服务进程的 `NotifyPlugin` 托管一个 relay：用条件 UPDATE 按租约领取一批，逐条交给通道，再按结局统一结算。同一进程里不带 `.within` 的发送会在提交后叫醒 relay；带 `.within` 的发送和其他进程写入的行由轮询领取，最迟 `notify.poll_interval` 后开始投递。

领取按 id 序取到期行，一批里同一收件人的行按写入顺序投递。候选沿 claim 索引 `(id, lease_until)` 扫描，跳过未到期的项，取满 `notify.batch_size` 条到期行即停：每轮扫描量是第 `batch_size` 条到期行之前的索引项数，不是全部到期行。id 靠前的行大量未到期时（重试退避中，或通道不可用时整批推后），每轮都要扫过这一段，扫描量与它的长度成正比，每个进程各扫一遍；列序 `(lease_until, id)` 在到期行多时要取出全部到期行再按 id 排序，两种列序各有不利的分布。

| 在线推送的结局 | 去向 |
| --- | --- |
| 已交给连接 | 删除，计 `delivered` |
| 收件人不在线 | 删除，计 `offline`，不补发 |
| 路由收敛期内没有等到确认，帧可能已送达 | 删除，计 `unconfirmed`，不重发：重发会让用户看到两条提示 |
| 连接发送队列满、目标进程不可用 | 计一次尝试，按 `backoff` 退避后重试，到 `notify.max_attempts` 进死信 |
| 本进程投递面未运行（启动早期、停机中） | 退避后重试，不计尝试次数 |
| 帧超过大小上限、正文无法编码 | 直接进死信 |
| 行里的通道名本进程不认识 | 退避后重试，不计尝试次数；滚动升级时留给认识它的新版本进程，多进程部署的每个服务进程都要登记同样的应用通道 |

应用通道的结局见上文的[应用通道](#应用通道)。

`backoff(n)` 从 `notify.poll_interval` 起每次翻倍，封顶 `notify.max_backoff`。投递至少一次：进程在推送之后、结算之前崩溃时，租约到期后由其他进程重新推送，客户端按 `body.id` 去重。同一收件人的通知按发送顺序逐条投递，重试与多进程之间不保证顺序。一轮领到的行按收件人分组，至多 `notify.delivery_concurrency` 个收件人同时投递，每条推送与整轮都以四分之三租约为截止，截止时还没轮到的行交还。

死信按 `notify.dead_letter_retention`（缺省 7 天）保留，从移入死信的时刻算起。relay 每分钟删除一批至多 256 条到期的死信，删满一批时下一轮接着删；要提前删除用 `notify dead purge`。

数据库错误不是通知的失败：一轮遇到数据库错误或超过租约时，交还本轮的行并退还这次尝试。停机时 `drain` 给进行中的一轮留退出窗口的四分之一（至少 500 ms），到期后放弃并交还它的行，再留十分之一（至少 250 ms）完成交还。

## N>1

| 状态 | 所在位置 | 多进程下的行为 |
| --- | --- | --- |
| 站内信、outbox、死信 | `SeaOrmPlugin` 的库 | 全部进程共享；任何进程写入，任何进程读到 |
| relay | 每个服务进程一个 | 靠 outbox 的租约分工，一行同一时刻只属于一个 relay；进程崩溃或被冻结超过 `notify.lease_duration` 后，它持有的行由其他进程接手 |
| 到期死信的删除 | 每个服务进程的 relay | 各进程每分钟各删一批，按 id 删除，重复删除同一行没有副作用，不需要选主；N 个进程时删除速度约为 N 倍 |
| 在线连接 | 持有连接的进程内存 | relay 所在进程不需要持有收件人的连接：推送经框架按 uid 路由到持有连接的进程 |
| 叫醒 relay 的信号 | 进程内 | 只叫醒本进程的 relay，其他进程靠轮询 |

SQLite 文件库同一时刻只有一个写者：被 SIGSTOP 冻结的进程若正持有写锁，其他进程的 `notify(..)` 与结算会等到这把锁释放，等满连接的 `busy_timeout`（5s）后返回 `Unavailable`。冻结的进程恢复后写入继续，数据不丢，调用方按 `Unavailable` 重试即可；PostgreSQL、MySQL 与 TiDB 没有全库写锁，`notify` 轮次里同一个多进程用例在这三个后端上 PASS，冻结的 relay 只让它已领到的行等租约到期后由其他进程接手。

租约比较用各进程的应用时钟，进程间时钟偏差要远小于 `notify.lease_duration`。`database.url` 是 SQLite 内存库时三张表只在本进程，`SeaOrmPlugin` 按进程内数据面处理，本 plugin 的命令以 69 拒绝。

命令进程（`./app <command>`）不运行 relay，也没有连接：在命令里 `ctx.notify(..)` 照常写入站内信与 outbox，推送由服务进程的 relay 完成。

## 配置

| key | default | contract |
| --- | ---: | --- |
| `notify.batch_size` | `100` | `1..=1000`，一轮至多领取的行数 |
| `notify.delivery_concurrency` | `8` | `1..=64`，一轮里同时投递的收件人数，同一收件人的行仍逐条投递 |
| `notify.lease_duration` | `30s` | `1s`..=`1h`，领取后独占的时长 |
| `notify.poll_interval` | `500ms` | `10ms`..=`60s`，且短于 `notify.lease_duration`；空闲时的轮询间隔，也是退避的起点 |
| `notify.max_backoff` | `1m` | `notify.poll_interval`..=`1h` |
| `notify.max_attempts` | `10` | `1..=1000`，超过后进死信 |
| `notify.dead_letter_retention` | `7d` | `1m`..=`365d`，死信从移入时刻起保留的时长，到期后由 relay 删除 |

时长取 humantime 文本。未知键、整数时长与越界取值在启动前报错，`config check` 预检与启动给出同一结论。通知名至多 128 字节的可见 ASCII，一条通道正文序列化后至多 16384 字节，收件人种类至多 64 字节的 `[a-z0-9_.-]`，收件人 id 至多 289 字节；超限在 `notify` 与读站内信时返回 `InvalidRequest`。

## 命令

| 命令 | 作用 |
| --- | --- |
| `notify status` | 各通道的待投递行数、最早一条的等待秒数与死信数 |
| `notify dead list [--channel <name>] [--limit <n>] [--after <id>]` | 按 id 分页列出死信，`--limit` 缺省 64、最大 256；还有下一页时结果带 `next` |
| `notify dead retry <id>...` 或 `notify dead retry --all [--channel <name>] [--after <id>]` | 按 id 或全部把死信放回 outbox，尝试次数从零开始，结果是 `{retried, next}`，不存在的 id 跳过；`--all` 一次至多 10000 条，还有剩余时结果带 `next`，用 `--all --after <next>` 续接 |
| `notify dead purge <id>...` 或 `notify dead purge --all [--channel <name>]` | 删除死信，结果是 `{purged, more}`；`--all` 一次至多 10000 条，`more` 为 true 时重跑同一条命令删除其余的 |
| `notify recipient update --guard <name>` | 把站内信、outbox 与死信里升级前的用户行（种类 `user`、裸 subject）改写成 `Recipient::user_of(<name>, subject)`，结果是 `{updated, more}`；一次至多 10000 行，`more` 为 true 时重跑同一条命令；改写过的行不再匹配，重跑只处理剩下的旧行 |

重放的死信按新的 outbox 行重新投递，通知 id 不变。`notify dead retry`、`notify dead purge` 与 `notify recipient update` 被存储错误打断时先输出已处理的条数，再按那个错误退出。`notify dead purge` 是破坏性命令，在终端上确认一次，非终端要带 `--force`。代码里同样的操作是 `NotifyStore::replay_dead_letters_by_id(&ids)`、`NotifyStore::replay_dead_letters(channel, after, max_rows)`、`NotifyStore::purge_dead_letters(&ids)`、`NotifyStore::prune_dead_letters(before, limit)` 与 `NotifyStore::update_legacy_recipients(&guard, max_rows)`。

还没改写的旧 outbox 行不推送：裸 subject 在多 guard 应用里会送到别的 guard 的同名在线连接，relay 把它原样记成死信，原因写明先跑 `notify recipient update --guard <name>`。改写会一并覆盖这些死信，之后 `notify dead retry` 按 `<guard>:<subject>` 重新投递。

## 指标

| 指标 | 含义 |
| --- | --- |
| `kxed_notify_deliveries_total{channel,outcome}` | 通道投递结局：`delivered`、`offline`、`unconfirmed`、`retried`、`unavailable`、`failed` |
| `kxed_notify_dead_letters_total{channel}` | 写入死信的条数 |
| `kxed_notify_outbox_pending_rows{channel}` | 待投递行数，relay 每 5 秒至多刷新一次；每次至多数到 `MAX_COUNTED_PENDING_ROWS`（100000）行，积压更多时报这个值，`notify status` 给出精确数 |
| `kxed_notify_outbox_oldest_age_seconds{channel}` | 最早一条待投递行的等待秒数 |
| `kxed_notify_relay_round_failure_total` | 因数据库错误或超过租约而失败的轮数 |
| `kxed_notify_relay_last_success_timestamp_seconds` | 最近一轮成功的 Unix 时间 |

数据库故障期间积压 gauge 停在旧值，停滞由轮次失败计数与最近成功时间发现。刷新时每个通道一条带上限的计数与一条按 `(channel, created_at)` 索引取首行的查询，积压再多每次也至多扫上限行；N 个进程各自刷新。

## 错误

`NotifyError` 有四类，消息由本 crate 构造，不携带连接串、SQL 或通知正文。

| 变体 | HTTP | code | 含义 |
| --- | --- | --- | --- |
| `InvalidRequest` | 400 | `notify_invalid_request` | 通知名、收件人、通道或正文不符合约束 |
| `Unavailable` | 503 | `notify_unavailable` | 数据库连接层故障或暂时性错误，重发是安全的 |
| `Storage` | 500 | `notify_failed` | 其余数据库错误，原文只写日志 |
| `NotRegistered` | 500 | `state_not_registered` | 应用没有注册 `NotifyPlugin` |

## Lifecycle

`NotifyPlugin` 声明对 `SeaOrmPlugin` 的依赖并提供 `NotifyCapability`，登记的应用通道在 `declare` 里追加各自的依赖，在自己的 start 或 drain 里发通知的 plugin 用 `require_capability::<NotifyCapability>()` 排在它之后。start 发布 `NotifyStore` 与 `NotifyRelay`，服务进程再探测表并启动 relay。在线推送经 `kxed_core::push_spi::InstalledUserPush`：facade 的 `notify` feature 已经装好，自行装配 `kxed-core` lifecycle 的 host 要在注册 plugin 之前提供自己的实现，否则 start 失败；`UserPush::refresh_inbox` 缺省什么也不做，host 有要刷新的页面时才覆写。两轮 drain 期间 `NotifyStore` 仍可写入，relay 在 drain 中停止；数据库连接由 `SeaOrmPlugin` 关闭。

## 测试

`cargo nextest run --locked -p kxed-plugin-notify --all-features` 在 SQLite 文件库上运行配置、lifecycle、发送、站内信、relay 结算、应用通道与命令的合同。在线推送由测试注入的 `InstalledUserPush` 记录并按脚本回应，应用通道由测试实现的 `NotifyChannel` 按脚本回应，`HttpChannel` 的请求由 `HttpFake` 回应。`processes::relays_survive_kill_and_stop` 是真实多进程用例：三个服务子进程的 relay 共用一个 SQLite 文件库，父进程持续发送期间 SIGKILL 一个、SIGSTOP 另一个超过三倍租约再恢复，排空后每条通知至少推送一次、没有死信；冻结期间父进程的写入在 8s 内成功或以 `Unavailable` 失败，冻结之外的写入必须成功。`notify` 轮次（`cargo xtask services rounds --sql <pg|mysql|tidb> --only notify`）的 `shared_database_contract` 在真实库上运行同一个多进程用例，并用后端各自的写入拒绝（pg 与 mysql 的 trigger，tidb 的行锁超时）打断一批 `notify recipient update`，断言 `interrupted`、已提交批次的 `updated`、出错批整批回滚与重跑收敛。

`shared_database_contract` 标为 ignored，把同一条主线放到真实库上：`KXED_TEST_NOTIFY_DATABASE_URL` 指向可丢弃的 PostgreSQL、MySQL 或 TiDB 测试库，开头回滚并重建三张表。运行方式是 `cargo test --locked -p kxed-plugin-notify --test integration shared_database_contract -- --ignored`，或经 `cargo xtask services rounds --sql <pg|mysql|tidb> --only notify`。
