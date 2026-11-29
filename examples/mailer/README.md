# mailer

围绕电商订单付款与发货通知，对比演示接入 [lettre](https://docs.rs/lettre) 发送事务邮件的三种工程写法，并展示防开放中继鉴权、幂等去重与 SMTP 故障分类处理。

## 核心看点

- **三种触发路径对照**：持久事件异步解耦发信（推荐，见 [发送事务邮件](../../docs/guide/10-tasks.md#发送事务邮件)）、直接提交带死信的 Normal Task 拿回 `task_id`，以及经自定义 `NotifyChannel` 同事务写入站内信与邮件 outbox（见 [Notify 应用通道](../../crates/plugins/docs/NOTIFY.md#应用通道)）。
- **防开放发信通道**：收件人邮箱只取自已验签 HS256 JWT 的必填 `email` claim，忽略请求体字段；强制开启 JWT 的配置覆盖手法见 [安全边界](../full-backend/README.md#安全边界)，公网限频可叠加 [handler 内按主体限流](../../crates/plugins/docs/SECURITY.md#handler-内按主体限流)。
- **跨用户防抢占与收件端去重**：幂等键同时绑定调用者 `sub` 与订单号（如 `order:<subject>:<order>`），重发期间保持固定 `Message-ID`。
- **SMTP 错误精准分类**：4xx 临时故障与断连按指数退避最多重试 10 次；5xx 永久拒收或非法邮箱地址首次失败立即转入死信，不浪费重试配额。

| 路由 | 触发机制 | 适用场景 |
| --- | --- | --- |
| `POST /orders/{order}/paid` | `ctx.emit(OrderPaid).key(..)` + `#[on(OrderPaid, durable)]` | 业务主流程与发信彻底解耦（推荐） |
| `POST /orders/{order}/receipt` | 提交 `#[task(dead_letter, retry = "at_least_once")]` 的 `SendReceipt` | 调用方需立即获取 `task_id` 跟踪单封邮件状态 |
| `POST /orders/{order}/shipped` | `ctx.notify(uid, OrderShipped)` 走 `database` + 自定义 `mail` 通道 | 同一数据库事务原子落地站内通知与邮件投递记录 |

## 本地运行

手工验证收信时，先用 Docker 启动本地测试邮局 [Mailpit](https://mailpit.axllent.org/)（SMTP 映射在 `2525`，Web 界面在 `8025`）：

```bash
docker run --rm --name mailer-mailpit -p 2525:1025 -p 8025:8025 axllent/mailpit
```

生成至少 32 字节的 Base64 JWT 密钥并启动应用（监听 `127.0.0.1:8080`，本地 SQLite 默认写 `mailer.sqlite`）：

```bash
export KXED__AUTH__JWT__SECRET="$(openssl rand -base64 32)"
cargo run --locked -p kxed-example-mailer
```

| 配置键 | 环境变量 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `mail.smtp_host` | `KXED__MAIL__SMTP_HOST` | `127.0.0.1` | SMTP 服务器主机名或 IP |
| `mail.smtp_port` | `KXED__MAIL__SMTP_PORT` | `2525` | SMTP 端口（对应宿主机 Mailpit 端口） |

## 验证请求

另开终端导出同一个 `KXED__AUTH__JWT__SECRET`，用离线命令 `token issue` 签发含邮箱的 JWT 并依次触发三条路由：

```bash
token="$(cargo run --quiet --locked -p kxed-example-mailer -- token issue 1 ada@example.com)"
curl --fail -X POST -H "authorization: Bearer $token" http://127.0.0.1:8080/orders/42/paid
curl --fail -X POST -H "authorization: Bearer $token" http://127.0.0.1:8080/orders/42/receipt; echo
curl --fail -X POST -H "authorization: Bearer $token" http://127.0.0.1:8080/orders/42/shipped
```

浏览器打开 `http://127.0.0.1:8025` 即可查看发往 `ada@example.com` 的三封邮件。遇到故障产生死信时，事件与 Task 死信用 `task dead list` / `task dead retry --all` 处理（见 [死信运维](../task-queues/README.md#死信运维)），通知通道死信用 `notify dead list --channel mail` 处理。运行内置模拟 SMTP 的自动化测试（无需启动 Docker）：

```bash
cargo test --locked -p kxed-example-mailer
```

## 关键源码

| 文件 | 职责 |
| --- | --- |
| [src/main.rs](src/main.rs) | 装配 `AuthPlugin`、`SeaOrmPlugin`、`NotifyPlugin`（挂载 `MailChannel`）与订单路由 |
| [src/access.rs](src/access.rs) | 强制启用 JWT 认证与离线凭据签发命令 `token issue <uid> <email>` |
| [src/mail.rs](src/mail.rs) | `MailConfig`、lettre 发信封装、SMTP 状态码分类与 `SendReceipt` Task |
| [src/paid.rs](src/paid.rs) | `OrderPaid` 领域事件发布与 `#[on(OrderPaid, durable)]` 订阅发信 |
| [src/notice.rs](src/notice.rs) | `OrderShipped` 通知结构与实现 `NotifyChannel` 的自定义 `MailChannel` |
| [src/tests/mod.rs](src/tests/mod.rs)、[src/tests/notice.rs](src/tests/notice.rs) | 覆盖三条路径、SMTP 4xx/5xx 分类、未授权拦截与死信落库的集成测试 |
