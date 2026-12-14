# 向测试邮箱投递订单邮件

准备 Docker 和 OpenSSL。分别触发付款事件、收据任务和发货通知，在 Mailpit 检查三封邮件。

## 启动

先启动本机 [Mailpit](https://mailpit.axllent.org/)，SMTP 使用 2525，收件箱使用 8025。

```bash
docker run --rm --name mailer-mailpit -p 127.0.0.1:2525:1025 -p 127.0.0.1:8025:8025 axllent/mailpit
```

另开终端签发演示密钥并在后台启动应用。

```bash
export KXED__AUTH__JWT__SECRET="$(openssl rand -base64 32)"
cargo run --locked -p kxed-example-mailer &
server_pid=$!
```

| 配置键 | 环境变量 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `smtp.host` | `KXED__SMTP__HOST` | `127.0.0.1` | SMTP 服务器主机名或 IP |
| `smtp.port` | `KXED__SMTP__PORT` | `2525` | SMTP 端口（对应宿主机 Mailpit 端口） |

## 验证

服务就绪后，在同一个终端签发 JWT 并依次触发三条路由。

```bash
token="$(cargo run --quiet --locked -p kxed-example-mailer -- token issue 1 ada@example.com)"
curl --fail -X POST -H "authorization: Bearer $token" http://127.0.0.1:8080/orders/42/paid
curl --fail -X POST -H "authorization: Bearer $token" http://127.0.0.1:8080/orders/42/receipt; echo
curl --fail -X POST -H "authorization: Bearer $token" http://127.0.0.1:8080/orders/42/shipped
```

检查[测试收件箱](http://127.0.0.1:8025)里发往 `ada@example.com` 的三封邮件。

付款和收据失败查 `task dead list`，发货通知失败查 `notify dead list --channel mail`。

用 `kill "$server_pid"` 停止应用。以下测试自带 SMTP 服务。

```bash
cargo test --locked -p kxed-example-mailer
```

## 源码

| 要看什么 | 文件 |
| --- | --- |
| 入口与访问控制 | [main.rs](src/main.rs) · [access.rs](src/access.rs) |
| 付款与通知 | [mail.rs](src/mail.rs) · [paid.rs](src/paid.rs) · [notice.rs](src/notice.rs) |
| 测试 | [tests/mod.rs](src/tests/mod.rs) · [tests/notice.rs](src/tests/notice.rs) |
