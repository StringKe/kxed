# webhook

围绕订单发货通知演示可靠的出站 Webhook 投递方案，解决回调接口慢响应拖垮主流程、重复触发、签名防篡改以及临时故障自动退避与死信兜底问题。

## 核心看点

- 发货接口发布 `OrderShipped` 事件，订阅者以幂等键 `order-shipped-<order>` 提交持久 Task `DeliverWebhook`，同一订单重复触发只排队一次。
- 每次尝试读取 `ctx.delivery_key()` 作为稳定事件 `id` 供对端去重，并用 `ctx.webhook::<Subscriber>()?.sign(&body)` 生成实时 `kxed-timestamp` 与 `kxed-signature` 请求头。
- 可通过 `WebhookSource::SCHEME` 一行切换为 Stripe、GitHub 或 Standard Webhooks 签名格式，见 [接收 webhook](../../docs/guide/18-signing-webhooks.md#接收-webhook) 与 [crypto README](../../crates/core/src/crypto/README.md)。
- 按 `ctx.http()` 响应分类自动决策：网络中断、超时、408、429 与 5xx 按指数退避重试；401、410 等明确拒收不重试直接转入死信。若回调 URL 由外部用户填写，出站请求须加 `.only_public_targets()` 防护内网探测，见 [重定向与 SSRF](../../crates/plugins/docs/HTTP-CLIENT.md#重定向与-ssrf)。

```mermaid
flowchart LR
    api["POST /orders/{order}/shipped"] --> evt["OrderShipped 事件"]
    evt --> task["DeliverWebhook Task<br/>幂等键 + 指数退避 + dead_letter"]
    task --> sign["Webhook::sign + ctx.http()"]
    sign --> sub["订阅方 :9000<br/>Webhook::verify 验签"]
```

## 本地运行

配置与订阅方约定的共享签名密钥（切勿复用 `app.key`）并启动服务，默认监听 `127.0.0.1:8080`：

```bash
KXED__WEBHOOKS__SUBSCRIBER__SECRET=local-test-secret cargo run --locked -p kxed-example-webhook
```

| 配置键 | 默认值 | 说明 |
| --- | --- | --- |
| `webhooks.subscriber.secret` | 必填（无默认） | 共享签名密钥（环境变量 `KXED__WEBHOOKS__SUBSCRIBER__SECRET`） |
| `delivery.url` | `http://127.0.0.1:9000/hooks/orders` | 订阅方回调接收地址 |
| `delivery.max_attempts` | `10` | 最大投递次数（1..=16），耗尽后进入 `kxed-tasks.sqlite` 死信表 |
| `delivery.backoff_ms` | `500` | 首次退避毫秒数（1..=60000），后续每次翻倍 |

## 验证请求

在第二个终端运行 `nc -l 9000` 充当本地接收端，在第三个终端触发订单 `42` 发货：

```bash
curl --fail -X POST http://127.0.0.1:8080/orders/42/shipped
```

`nc` 终端将收到携带 `kxed-timestamp`、`kxed-signature` 与订单 JSON 载荷的 HTTP POST 请求。若对端持续下线导致耗尽重试进入死信，可用内建命令查看并重放：

```bash
cargo run --locked -p kxed-example-webhook -- task dead list
cargo run --locked -p kxed-example-webhook -- task dead retry --all --name DeliverWebhook
```

运行完整自动化测试（内含真实本地 HTTP 验签端、报文篡改拦截、503 故障恢复与 410 直入死信验证）：

```bash
cargo test --locked -p kxed-example-webhook
```

## 关键源码

| 文件 | 职责 |
| --- | --- |
| [src/main.rs](src/main.rs) | 注册 `HttpClientPlugin`、Webhook 签名源 `Subscriber` 与发货接口 |
| [src/orders.rs](src/orders.rs) | 发布 `OrderShipped` 事件并在处理器中按订单幂等键提交投递 Task |
| [src/delivery.rs](src/delivery.rs) | `DeliveryConfig` 参数校验、`DeliverWebhook` 签名出站请求与错误分类映射 |
| [src/tests/mod.rs](src/tests/mod.rs)、[src/tests/delivery.rs](src/tests/delivery.rs) | 本地验签服务、指数退避恢复、4xx 死信结算与幂等去重集成测试 |
