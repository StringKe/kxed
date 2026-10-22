# mailer

事务邮件的最小写法：已登录用户付款后，handler 发布 durable Event `OrderPaid`，`#[on(OrderPaid, durable)]` 订阅经 [lettre](https://docs.rs/lettre) 的 SMTP 客户端把回执发到这个用户自己的邮箱。这是 [教程的发送事务邮件](../../docs/guide/04-tasks.md#发送事务邮件) 推荐的写法；另一条路由演示对照写法，handler 直接提交带死信的 Normal Task `SendReceipt`；发货通知演示通知写法：`ctx.notify` 写站内信，同时经应用自建的 notify 通道 `mail` 发信。框架不带邮件客户端，这个示例只演示应用怎样接入。

| 路由 | 写法 | 源码 |
|---|---|---|
| `POST /orders/{order}/paid` | `ctx.emit(event).key(..)` 发布 `OrderPaid`，durable 订阅发信 | `src/paid.rs` |
| `POST /orders/{order}/receipt` | 提交 Normal Task `SendReceipt`，返回 `task_id` | `src/mail.rs` |
| `POST /orders/{order}/shipped` | `ctx.notify(uid, OrderShipped)` 写站内信，并由 `mail` 通道 `MailChannel` 发信 | `src/notice.rs` |

只发一封回执时用前两种写法。通知既要进站内信、又要发邮件时用第三种：邮件通道是实现 `NotifyChannel` 的 `MailChannel`，用 `NotifyPlugin::with_channel("mail", MailChannel)` 登记，`OrderShipped::via` 写 `Channels::new().database().custom("mail")`，`to_channel` 给出收件地址与订单号。站内信与 outbox 行在同一个事务里写入，relay 提交后投递邮件，重试与死信走 notify 的 outbox，合同见 [Notify README 的应用通道](../../plugins/notify/README.md#应用通道)。

## 收件人与滥用防护

收件地址只取自请求者的身份：路由要求 HS256 JWT，收件人是 token 里必填的 `email` claim，请求体里的地址一律不读。接受客户端给出的收件地址等于开放发信口，任何人都能借站点的域名与 SMTP 信誉向任意地址发信。真实应用按订单号从业务库取订单，校验订单属于当前用户，再用账户库里已验证的地址。

发货通知的收件人是登录身份的 uid，邮件地址同样取自 `email` claim，写进 outbox 行的通道正文：relay 在别的时刻、可能在别的进程投递，那时没有请求者的身份。

回执两条路由的幂等键都带请求者：durable 发布用 `order:<JWT subject>:<订单号>`，Task 用 `receipt:<JWT subject>:<订单号>`，同一用户对同一订单的重复请求只发一次；键里不带请求者时，另一个用户先提交同一订单号就能占住这个键。认证要求在 `access::require_auth` 里以最高优先级 override 写入，配置文件与环境变量关不掉，写法与 full-backend 相同，见 [full-backend 安全边界](../full-backend/README.md#安全边界)。

示例不限流。公网部署按账户限制发信频率，用 `SecurityPlugin` 发布的 `RateLimiter` 在 handler 里按 JWT subject 计数，见 [handler 内按主体限流](../../plugins/security/README.md#handler-内按主体限流)。

## 配置

`mail` 段用 `#[derive(ConfigSection)]` 声明，SMTP 客户端经 `App::provide_with` 由它构造；JWT 密钥直接用 AuthPlugin 的 `auth.jwt.secret`。`kxed-example-mailer config check` 预检会校验这些键，取值与框架配置一样来自配置文件、`.env` 与 `KXED__*` 环境变量：

| 键 | 环境变量 | 默认 | 说明 |
|---|---|---|---|
| `mail.smtp_host` | `KXED__MAIL__SMTP_HOST` | `127.0.0.1` | SMTP 服务地址 |
| `mail.smtp_port` | `KXED__MAIL__SMTP_PORT` | `2525` | SMTP 端口 |
| `auth.jwt.secret` | `KXED__AUTH__JWT__SECRET` | 无，必填 | 校验 token 的 HS256 密钥，标准 base64，解码后至少 32 字节 |

通知的三张表所在的库由 `database.url` 指定，示例在 `src/main.rs` 里给它的默认值是 `sqlite://mailer.sqlite?mode=rwc`，启动时自动迁移；多进程时用 `KXED__DATABASE__URL` 指向全部进程共享的 PostgreSQL 或 MySQL，并开对应的 `seaorm-*` feature。

示例连 SMTP 时不加密、不做 SMTP 认证，只用于本机开发。生产环境给 lettre 开 `tokio1-rustls` 与 `ring` feature，用 `AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(host)` 或 `relay(host)` 加凭据建客户端。

## 运行

先在本机起一个 SMTP 收件服务。[Mailpit](https://mailpit.axllent.org/) 接收全部邮件但不外发，SMTP 在 1025 端口，网页在 8025 端口：

```bash
docker run --rm --name mailer-mailpit -p 2525:1025 -p 8025:8025 axllent/mailpit
```

未设置 `KXED__AUTH__JWT__SECRET` 时拒绝启动。`kxed-example-mailer token issue <uid> <email>` 用同一把密钥签发 10 分钟有效的本机演示 token，生产环境由账户服务签发。它是 `src/access.rs` 里用 `#[derive(Command)]` 声明的离线命令，只读配置，不启动 plugin、不连 SMTP：

```bash
export KXED__AUTH__JWT__SECRET="$(openssl rand -base64 32)"
cargo run --locked -p kxed-example-mailer
# 另开一个终端，带上同一个 KXED__AUTH__JWT__SECRET
token="$(cargo run --quiet --locked -p kxed-example-mailer -- token issue 1 ada@example.com)"
curl -X POST -H "authorization: Bearer $token" http://127.0.0.1:8080/orders/42/paid
```

curl 得到 202。回执随即出现在 http://127.0.0.1:8025 的收件箱里，收件人是 `ada@example.com`，主题是 `Receipt for order 42`。把路径换成 `/orders/42/receipt` 走 Normal Task，响应是 202 与 `{"task_id":"..."}`；换成 `/orders/42/shipped` 走通知，响应是 202，收件箱出现主题为 `Order 42 has shipped` 的邮件。不带 token 或 token 里没有 `email` claim 时三条路由都返回 401，不发信。工作目录里的 `mailer.sqlite` 及其 `-wal`、`-shm` 文件是示例的库。

停掉 Mailpit 再提交一次，durable 投递、Task 与 `mail` 通道都按退避重试，10 次用尽后进死信。Task 与 durable 投递的死信用同一个 binary 的内建命令查看与重放，例如 `cargo run --locked -p kxed-example-mailer -- task dead list` 与 `task dead retry --all`，见 [task-queues](../task-queues/README.md#死信运维)，对应的 `TaskService` API 见 [SPEC 第 7.11 节](../../docs/SPEC.md#711-死信优先级与队列分组)；`mail` 通道的死信用 `notify dead list --channel mail` 与 `notify dead retry --all --channel mail`。

## 失败与重试

`send_receipt` 与 `mail` 通道共用 `send_mail`，三种写法的结局相同：

| 情况 | `send_mail` 返回 | 结局 |
|---|---|---|
| SMTP 接受 | `Ok(())` | 投递、Task 或通道投递成功 |
| 临时错误：4xx 回复 | 503 `mail_unavailable`（`NotExecuted`） | 按指数退避重试，最多 10 次，用尽后进死信 |
| 连接失败、读写中断或回复无法解析 | 502 `mail_interrupted`（`Indeterminate`） | 同上；DATA 之后断开时邮件可能已被接收，不能当作确定未发 |
| 地址非法 | 422 `invalid_recipient` | 判为 `Settled`，首次即进死信 |
| 永久拒收：5xx 回复 | 422 `recipient_rejected` | 判为 `Settled`，首次即进死信 |
| 发件人或邮件构造失败 | 422 `invalid_sender` 或 `invalid_message` | 判为 `Settled`，首次即进死信；重试也构造不出同一封邮件 |

lettre 的错误不区分连接建立之前与 DATA 之后的中断，示例把两者都按可能已发送处理。

durable 订阅自带上表的重试与死信。Normal Task 默认只执行一次，`SendReceipt` 在声明上写 `#[task(dead_letter, retry = "at_least_once")]`，选入与 durable 投递相同的重试预设（`RetryPolicy::at_least_once()`），`queue_receipt` 只用 `.key(..)` 给上面的幂等键。`mail` 通道的错误由 notify 的 relay 按同一分类结算：503 与 502 按 `notify.*` 退避重试，用尽后进 notify 死信，422 首次即进死信。

投递是至少一次：SMTP 已经收下、确认却在途中丢失时会重发。`Message-ID` 在重发时不变，收件端据此识别重复：durable 订阅首参写 `ctx: &TaskCtx`，用 `ctx.delivery_key()` 拼成 `<receipt-<投递键>@example.com>`，Task 用 `<receipt-<subject>-<订单号>@example.com>`，`mail` 通道用 outbox 行号拼成 `<notify-<outbox_id>@example.com>`。不能接受重复时，在业务库里按订单号记下已发送，发信前先查。

## 测试

`src/tests/mod.rs` 起一个最小 SMTP 服务端，验证回执的 `Message-ID`、永久拒收、临时错误与 DATA 后断开三种失败的分类；`/orders/{order}/paid` 经 durable 订阅发出回执、`Message-ID` 来自投递键、同 key 重发被接受；`/orders/{order}/receipt` 经 Task 发信的完整路径只发往 token 里的地址、忽略请求体里的地址；不带 token 或缺 `email` claim 的请求返回 401 且不发信；`token issue` 命令签出的 token 被服务进程接受，缺 `auth.jwt.secret` 时命令以非零码退出且 stdout 为空。`src/tests/notice.rs` 验证 `/orders/{order}/shipped` 写下一条未读站内信、经 `mail` 通道发出带 `<notify-..>` `Message-ID` 的邮件，永久拒收时这一行首次即进 `mail` 通道的死信。测试的库是 `sqlite::memory:`。

```bash
cargo test --locked -p kxed-example-mailer
```
