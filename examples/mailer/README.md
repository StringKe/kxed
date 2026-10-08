# mailer

事务邮件的最小写法：已登录用户请求订单回执，handler 提交带死信的持久 Task `SendReceipt`，Task 经 [lettre](https://docs.rs/lettre) 的 SMTP 客户端把回执发到这个用户自己的邮箱。框架不带邮件客户端，这个示例只演示应用怎样接入。

## 收件人与滥用防护

收件地址只取自请求者的身份：路由要求 HS256 JWT，收件人是 token 里必填的 `email` claim，请求体里的地址一律不读。接受客户端给出的收件地址等于开放发信口，任何人都能借站点的域名与 SMTP 信誉向任意地址发信。真实应用按订单号从业务库取订单，校验订单属于当前用户，再用账户库里已验证的地址。

幂等键是 `receipt:<JWT subject>:<订单号>`，同一用户对同一订单的重复请求只发一次；键里不带请求者时，另一个用户先提交同一订单号就能占住这个键。认证路由的写法与 full-backend 相同，以最高优先级 override 写入，配置文件关不掉，见 [full-backend 安全边界](../full-backend/README.md#安全边界)。

示例不限流。公网部署按账户限制发信频率，用 `SecurityPlugin` 发布的 `RateLimiter` 在 handler 里按 JWT subject 计数，见 [handler 内按主体限流](../../plugins/security/README.md#handler-内按主体限流)。

## 运行

先在本机起一个 SMTP 收件服务。[Mailpit](https://mailpit.axllent.org/) 接收全部邮件但不外发，SMTP 在 1025 端口，网页在 8025 端口：

```bash
docker run --rm --name mailer-mailpit -p 2525:1025 -p 8025:8025 axllent/mailpit
```

示例连 `127.0.0.1:2525`（`MAILER_SMTP_HOST`、`MAILER_SMTP_PORT` 可改），不加密、不做 SMTP 认证，只用于本机开发。生产环境给 lettre 开 `tokio1-rustls` 与 `ring` feature，用 `AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(host)` 或 `relay(host)` 加凭据建客户端。

`MAILER_JWT_KEY_BASE64` 是校验 token 的 HS256 密钥，标准 base64，解码后至少 32 字节，未设置时拒绝启动。`kxed-mailer token <uid> <email>` 用同一把密钥签发 10 分钟有效的本机演示 token，生产环境由账户服务签发：

```bash
export MAILER_JWT_KEY_BASE64="$(openssl rand -base64 32)"
cargo run --locked -p kxed-example-mailer
# 另开一个终端，带上同一个 MAILER_JWT_KEY_BASE64
token="$(cargo run --quiet --locked -p kxed-example-mailer -- token 1 ada@example.com)"
curl -X POST -H "authorization: Bearer $token" http://127.0.0.1:8080/orders/42/receipt
```

curl 得到 202 与 `{"task_id":"..."}`。回执随即出现在 http://127.0.0.1:8025 的收件箱里，收件人是 `ada@example.com`，主题是 `Receipt for order 42`。不带 token 或 token 里没有 `email` claim 时返回 401，不发信。

停掉 Mailpit 再提交一次，Task 按退避重试，10 次用尽后进死信。死信经 `TaskService` 的死信 API 查看与重放，API 见 [SPEC 第 7.11 节](../../docs/SPEC.md#711-死信优先级与队列分组)，运维路由的写法见 [task-queues](../task-queues/README.md)。

## 失败与重试

| 情况 | handler 返回 | 结局 |
|---|---|---|
| SMTP 接受 | `Ok(())` | Task 成功 |
| 临时错误：4xx 回复 | 503 `mail_unavailable`（`NotExecuted`） | 按指数退避重试，最多 10 次，用尽后进死信 |
| 连接失败、读写中断或回复无法解析 | 502 `mail_interrupted`（`Indeterminate`） | 同上；DATA 之后断开时邮件可能已被接收，不能当作确定未发 |
| 地址非法 | 422 `invalid_recipient` | 判为 `Settled`，首次即进死信 |
| 永久拒收：5xx 回复 | 422 `recipient_rejected` | 判为 `Settled`，首次即进死信 |

lettre 的错误不区分连接建立之前与 DATA 之后的中断，示例把两者都按可能已发送处理。

Normal Task 默认只执行一次。`queue_receipt` 用 `RetryPolicy::exponential` 选入与 durable 投递相同的五类：`NotExecuted`、`Indeterminate`、`AttemptTimeout`、`Business` 与 `Panic`，并带上面的幂等键。

投递是至少一次：SMTP 已经收下、确认却在途中丢失时 Task 会重发。固定的 `Message-ID`（`<receipt-<subject>-<订单号>@example.com>`）让收件端能识别重复；不能接受重复时，在业务库里按订单号记下已发送，发信前先查。

## 测试

`src/tests.rs` 起一个最小 SMTP 服务端，验证回执的 `Message-ID`、永久拒收、临时错误与 DATA 后断开三种失败的分类，HTTP 提交到 Task 发信的完整路径只发往 token 里的地址、忽略请求体里的地址，以及不带 token 或缺 `email` claim 的请求返回 401 且不发信。

```bash
cargo test --locked -p kxed-example-mailer
```
