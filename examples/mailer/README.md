# mailer

事务邮件的最小写法：下单后提交带死信的持久 Task `SendReceipt`，Task 经 [lettre](https://docs.rs/lettre) 的 SMTP 客户端发出回执。框架不带邮件客户端，这个示例只演示应用怎样接入。

## 运行

示例连本机 `127.0.0.1:2525` 上的 SMTP 服务（`MAILER_SMTP_HOST`、`MAILER_SMTP_PORT` 可改），不加密、不认证，只用于本机开发。生产环境给 lettre 开 `tokio1-rustls` 与 `ring` feature，用 `AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(host)` 或 `relay(host)` 加凭据建客户端。

```bash
cargo run --locked -p kxed-example-mailer
curl -X POST -H 'content-type: application/json' -d '{"email":"ada@example.com"}' http://127.0.0.1:8080/orders/42/receipt
```

## 失败与重试

| 情况 | handler 返回 | 结局 |
|---|---|---|
| SMTP 接受 | `Ok(())` | Task 成功 |
| 临时错误：4xx 回复、连接失败或中断 | 503 `mail_unavailable` | 按指数退避重试，最多 10 次，用尽后进死信 |
| 地址非法 | 422 `invalid_recipient` | 判为 `Settled`，首次即进死信 |
| 永久拒收：5xx 回复 | 422 `recipient_rejected` | 判为 `Settled`，首次即进死信 |

Normal Task 默认只执行一次。`queue_receipt` 用 `RetryPolicy::exponential` 选入 `NotExecuted`、`Business` 与 `AttemptTimeout`，并以订单号作幂等键，同一订单的重复提交按幂等键去重。

投递是至少一次：SMTP 已经收下、确认却在途中丢失时 Task 会重发。固定的 `Message-ID`（`<receipt-<订单号>@example.com>`）让收件端能识别重复；不能接受重复时，在业务库里按订单号记下已发送，发信前先查。

## 测试

`src/tests.rs` 起一个最小 SMTP 服务端，验证回执的 `Message-ID`、永久拒收与临时错误的分类，以及 HTTP 提交到 Task 发信的完整路径。

```bash
cargo test --locked -p kxed-example-mailer
```
