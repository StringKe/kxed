# 向测试邮箱投递订单邮件

准备 Docker 和 OpenSSL。分别触发付款事件、收据任务和发货通知，在 Mailpit 检查三封邮件。

做法见[任务队列教程](../../docs/guide/10-tasks.md)、[发布事件教程](../../docs/guide/12-events.md)和[站内信教程](../../docs/guide/13-notifications.md)，发信配置见[邮件手册](../../crates/plugins/docs/MAIL.md)。

## 启动

先启动本机 [Mailpit](https://mailpit.axllent.org/)，SMTP 使用 2525，收件箱使用 8025。

```bash
docker run --rm --name mailer-mailpit -p 127.0.0.1:2525:1025 -p 127.0.0.1:8025:8025 axllent/mailpit
```

另开终端，在仓库根目录生成本机密钥并启动应用。默认业务库为当前目录的 `mailer.sqlite`。以下命令使用独立的临时库，以免先前的投递记录触发去重。

```bash
demo_dir="$(mktemp -d)"
export KXED__DATABASE__URL="sqlite://$demo_dir/mailer.sqlite?mode=rwc"
export KXED__AUTH__JWT__SECRET="$(openssl rand -base64 32)"
cargo run --locked -p kxed-example-mailer &
server_pid=$!
```

| 配置键 | 环境变量 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `smtp.host` | `KXED__SMTP__HOST` | `127.0.0.1` | SMTP 服务器主机名或 IP |
| `smtp.port` | `KXED__SMTP__PORT` | `2525` | SMTP 端口（对应宿主机 Mailpit 端口） |

## 验证

服务就绪后，在同一个终端签发 JWT 并依次触发三条路由。令牌有效期 10 分钟，过期后重复签发命令。收件人来自登录用户的 `email` 声明。缺少该声明时请求在认证层就会被拒绝。

```bash
token="$(cargo run --quiet --locked -p kxed-example-mailer -- token issue 1 ada@example.com)"
curl --fail -i -X POST -H "authorization: Bearer $token" http://127.0.0.1:8080/orders/42/paid
curl --fail -i -X POST -H "authorization: Bearer $token" http://127.0.0.1:8080/orders/42/receipt; echo
curl --fail -i -X POST -H "authorization: Bearer $token" http://127.0.0.1:8080/orders/42/shipped
```

三个请求均应返回 202。等后台投递后，在[测试收件箱](http://127.0.0.1:8025)核对收件人 `ada@example.com`、主题和 `Message-ID`。

| 路由后缀 | 处理方式 | 结果 |
| --- | --- | --- |
| `/paid` | 发布持久化 `OrderPaid` 事件，订阅者发送回执 | 主题为 `Receipt for order 42`，同一用户、同一订单重复发布会去重 |
| `/receipt` | 直接提交带死信的 Task，返回 `task_id` | 另发一封同主题收据，按用户和订单生成独立的任务键 |
| `/shipped` | 写入站内信，由通知 Outbox 的 `mail` 通道异步投递 | 主题为 `Order 42 has shipped`，重试时保留由 Outbox 行号生成的 `Message-ID` |

SMTP 临时不可用或连接中断时会退避重试，永久拒收会进入死信。付款和收据查 Task，发货通知查通知通道。保持同一终端的数据库和签名配置。

```bash
cargo run --locked -p kxed-example-mailer -- task dead list
cargo run --locked -p kxed-example-mailer -- notify dead list --channel mail
```

修复 SMTP 后，根据失败行的来源分别执行 `task dead retry <id>` 或 `notify dead retry <id> --channel mail`。用返回的 ID 和收件箱复查投递结果。

用 `kill "$server_pid"` 停止应用，在 Mailpit 终端按 Ctrl+C 关闭临时收件箱。以下测试自带 SMTP 服务。

```bash
cargo test --locked -p kxed-example-mailer
```

## 源码

| 要看什么 | 文件 |
| --- | --- |
| 入口与访问控制 | [main.rs](src/main.rs) · [access.rs](src/access.rs) |
| 付款与通知 | [mail.rs](src/mail.rs) · [paid.rs](src/paid.rs) · [notice.rs](src/notice.rs) |
| 测试 | [tests/mod.rs](src/tests/mod.rs) · [tests/notice.rs](src/tests/notice.rs) |
