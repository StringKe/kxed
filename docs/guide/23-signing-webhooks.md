# 签名 URL 与 webhook

签发限时退订链接，按原始请求体验证 Webhook 签名。篡改参数或正文后都应被拒绝。

## 编写签名与回调接口

新建 `Cargo.toml`。

```toml
[package]
name = "guide-signing-webhooks"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = "0.0.19-alpha"
```

新建 `config/webhooks.toml`，配置回调共享密钥（线上通过环境变量 `KXED__WEBHOOKS__BILLING__SECRET` 注入，切勿提交真实密钥）。

```toml
[billing]
secret = "local-test-secret"
```

新建 `src/main.rs`，实现退订签名链接与回调验签接口。

```rust
use kxed::prelude::*;
use std::time::Duration;

/// `NAME` 对应配置段 `[webhooks.billing]`。
struct Billing;

impl WebhookSource for Billing {
    const NAME: &'static str = "billing";
}

#[derive(Deserialize)]
struct BillingEvent {
    id: String,
}

/// 签发 24 小时有效的退订链接；路径、查询参数或过期时间任一处被改动都会验签失败。
async fn invite(ctx: AppCtx) -> Result<String, AppErr> {
    let link = ctx
        .signer()?
        .sign_url("/unsubscribe?u=7", Some(Duration::from_secs(86_400)))?;
    Ok(format!("{link}\n"))
}

async fn unsubscribe() -> &'static str {
    "unsubscribed\n"
}

/// 框架先按原始请求体校验签名，通过后业务再调用 `hook.json()` 反序列化。
async fn billing_hook(hook: VerifiedWebhook<Billing>) -> Result<String, AppErr> {
    let event: BillingEvent = hook.json()?;
    Ok(format!("received {}\n", event.id))
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .webhook::<Billing>()
        .routes(|router| {
            router
                .route("/invite", get(invite))
                .route("/unsubscribe", get(unsubscribe).layer(require_signature()))
                .route("/hooks/billing", post(billing_hook));
        })
        .run()
        .await
}
```

- `.webhook::<Billing>()` 将该回调源纳入 `./app config check` 与启动预检，密钥缺失时在启动阶段立即报错，并对配置文件中拼错的未注册来源名给出告警。
- 签名 URL 与应用加解密依赖 `app.key` 主密钥；默认 `Kxed` 协议的内部 webhook 若未单独配置 `secret`，也会从 `app.key` 安全派生密钥。

## 验证

在新工程里生成 `app.key` 后启动服务。不要覆盖已有项目的密钥。

```bash exec
printf 'key = "%s"\n' "$(openssl rand 64 | base64 | tr -d '\n')" > config/app.toml
```

```bash run
cargo run
```

获取退订签名链接，依次访问原链接、篡改参数 `u=8` 的链接与去掉签名的裸链接：

```bash exec
LINK=$(curl --fail --silent http://127.0.0.1:8080/invite)
curl --fail --silent "http://127.0.0.1:8080$LINK"
curl --silent --output /dev/null --write-out '%{http_code}\n' "http://127.0.0.1:8080$(printf '%s' "$LINK" | sed 's/u=7/u=8/')"
curl --silent --output /dev/null --write-out '%{http_code}\n' 'http://127.0.0.1:8080/unsubscribe?u=7'
```

预期输出如下。

```text output
unsubscribed
403
403
```

按 `kxed` 格式对 `<时间戳>.<body>` 计算 HMAC-SHA256，分别发送合法回调与篡改请求体的回调：

```bash exec
TS=$(date +%s)
BODY='{"id":"evt_1"}'
SIG=$(printf '%s.%s' "$TS" "$BODY" | openssl dgst -sha256 -hmac 'local-test-secret' | sed 's/^.*= //')
curl --fail --silent -H "kxed-timestamp: $TS" -H "kxed-signature: sha256=$SIG" -d "$BODY" http://127.0.0.1:8080/hooks/billing
curl --silent --output /dev/null --write-out '%{http_code}\n' -H "kxed-timestamp: $TS" -H "kxed-signature: sha256=$SIG" -d '{"id":"evt_2"}' http://127.0.0.1:8080/hooks/billing
```

预期输出如下。

```text output
received evt_1
403
```

## 加密与签名

集群中的各节点必须使用相同的 `app.key`。下表区分只需验证内容与需要保密的场景。

| 调用入口 | 是否加密隐藏内容 | 典型用途 |
| --- | --- | --- |
| `ctx.signer()?.sign_url(path, ttl)` + `require_signature()` | 否（URL 参数可见，防篡改） | 邮件退订链接、临时文件下载链接、免登录确认跳转 |
| `ctx.signer()?.sign_token(purpose, &data, ttl)` | 否（载荷可读，防伪造） | 跨步表单状态传递、短期一次性验证凭据 |
| `ctx.crypto()?.encrypt_json(purpose, &data)` | 是（AEAD 密文） | 数据库存储第三方 API 密钥、敏感卡号或隐私字段 |
| `cookies.add_private(cookie)` / `add_signed(cookie)` | `private` 加密，`signed` 仅防篡改 | 客户端保存敏感购物车状态或防篡改偏好设置 |

不同业务使用不同的 `purpose`。密钥轮换期间将旧密钥保留在 `app.previous_keys`，见[轮换](../../crates/core/src/crypto/README.md#轮换)。

## 接收 webhook

对接外部平台回调时，在 `impl WebhookSource` 中指定 `const SCHEME: WebhookScheme`，并在 `webhooks.<name>.secret` 配置平台提供的签名密钥：

| 回调来源 | `SCHEME` 取值 | 自动校验的请求头 | `secret` 填什么 |
| --- | --- | --- | --- |
| Stripe | `Stripe` | `Stripe-Signature`（`t=`、`v1=`） | Stripe 后台提供的 `whsec_...` |
| GitHub | `Github` | `X-Hub-Signature-256` | GitHub Webhook 设置中的 Secret |
| Standard Webhooks（Svix、Clerk、Resend 等） | `StandardWebhooks` | `webhook-id`、`webhook-timestamp`、`webhook-signature`（兼容 `svix-` 前缀） | `whsec_` 开头的 Base64 密钥 |
| 自研服务或另一个 kxed 应用 | `Kxed`（默认） | `Kxed-Signature`、`Kxed-Timestamp` | 双方约定的随机密钥串 |

- 按原始字节验签后再解码。轮换时将旧密钥放入 `webhooks.<name>.previous_secrets`。
- 防止重复处理时，用 `ctx.cache()?.once` 拦截短期重放，再为事件 ID 建数据库唯一索引。
- 跨服务使用独立密钥。发送和重试见[发货回调](../../examples/webhook/README.md)。

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 签发链接或加解密返回 `500` `app_key_missing` | 未配置主密钥 `app.key` | 运行 `openssl rand 64 \| base64 \| tr -d '\n'` 生成密钥写入 `config/app.toml` 或 `KXED__APP__KEY` |
| 访问刚签发的链接返回 `403` `signature_invalid` | 前置反向代理剥离了 URL 路径前缀，或多节点 `app.key` 不一致 | 按代理转发给后端的实际路径签名，确保全集群节点共用同一把 `app.key` |
| 第三方 Webhook 始终返回 `403` `signature_invalid` | `SCHEME` 与平台不匹配、填成了 API Key 而非 Webhook `whsec_` 密钥，或服务器时钟偏差超 5 分钟 | 核对 `WebhookSource::SCHEME` 与平台签名密钥，校准机器 NTP 时间，确保 `VerifiedWebhook` 排在提取参数首位 |

继续阅读 [crypto README](../../crates/core/src/crypto/README.md)、[SPEC 的加密与签名](../reference/SPEC.md#加密与签名)、[webhook 示例](../../examples/webhook/README.md)、[认证](07-auth.md)。
