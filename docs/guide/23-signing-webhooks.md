# 签名 URL 与 webhook

签发限时退订链接，按原始请求体验证 Webhook 签名。篡改参数或正文后都应被拒绝。

## 编写签名与回调接口

新建 `Cargo.toml`。

```toml
[package]
name = "guide-signing-webhooks"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.101.0"

[dependencies]
kxed = "0.0.19-alpha"
```

新建 `config/webhooks.toml`。下面的密钥只用于本地练习。部署时用 `KXED__WEBHOOKS__BILLING__SECRET` 注入与发送方约定的密钥。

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

这里用了两把密钥。退订链接由 `app.key` 签发，`Billing::NAME` 则选中 `webhooks.toml` 的 `[billing]` 表，使用其中的 `secret` 验证回调。两者可以独立轮换。

`.webhook::<Billing>()` 把来源登记到配置检查和启动预检。只有默认 `Kxed` 协议允许省略单独的密钥，从应用主密钥按来源名派生。若省略，本章用 `local-test-secret` 生成的签名就无法通过。见[来源密钥的选择](../../crates/core/src/crypto/webhook/mod.rs)。

## 验证

接下来的命令会直接写入 `config/app.toml`，请只在新建的练习工程运行。已有项目保留原密钥，避免使之前签发的链接失效。

```bash exec
printf 'key = "%s"\n' "$(openssl rand 64 | base64 | tr -d '\n')" > config/app.toml
```

```bash run
cargo run
```

另开终端获取退订链接。先保留完整链接，再只把 `u=7` 改成 `u=8`，最后彻底去掉签名。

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

第一条响应表明请求到达退订函数。后两条都在签名检查时被拒绝，状态码相同。链接在 24 小时内可以重复打开。示例只返回一行文字，实际接入要按已验签的用户标识更新订阅状态，并让重复访问得到一致结果。

接着验证回调。按 `Kxed` 格式对时间戳、英文句点和原始请求体计算 HMAC-SHA256。`printf` 不追加尾部换行，签名和发送时使用同一份 `BODY`。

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

第二次请求保留签名，只把事件 ID 从 `evt_1` 改成 `evt_2`。它应返回 403。若第一条也失败，先重新生成时间戳和签名，再比对发送前后的原始字节。即使 JSON 内容等价，换行或空格不同也会改变签名。

用相同的正确签名重发第一条请求，在时间窗口内仍能收到 `received evt_1`。发送方若换时间戳重签，同一个业务事件还会产生不同的 `replay_key()`。处理账单时要让来源和事件 ID 共同唯一，在同一事务中登记事件并更新业务状态。

需要对外发送通知时，可把待发事件和业务变更一起写入 [Outbox](../../crates/plugins/docs/OUTBOX.md)。如何启动投递循环和重试失败的请求，见 [Webhook](../../crates/plugins/docs/WEBHOOK.md)。

## 加密与签名

集群中的各节点必须使用相同的 `app.key`。下表区分只需验证内容与需要保密的场景。

| 调用入口 | 是否加密隐藏内容 | 典型用途 |
| --- | --- | --- |
| `ctx.signer()?.sign_url(path, ttl)` + `require_signature()` | 否（URL 参数可见，防篡改） | 邮件退订链接、临时文件下载链接、免登录确认跳转 |
| `ctx.signer()?.sign_token(purpose, &data, ttl)` | 否（载荷可读，防伪造） | 跨步表单状态传递、短期验证凭据，单次消费另做去重 |
| `ctx.crypto()?.encrypt_json(purpose, &data)` | 是（AEAD 密文） | 数据库存储第三方 API 密钥、敏感卡号或隐私字段 |
| `cookies.add_private(cookie)` / `add_signed(cookie)` | `private` 加密，`signed` 仅防篡改 | 客户端保存敏感购物车状态或防篡改偏好设置 |

不同业务使用不同的 `purpose`。密钥轮换期间将旧密钥保留在 `app.previous_keys`，见[轮换](../reference/CRYPTO.md#轮换)。

### 按对方协议算 HMAC

第三方接口规定了签名串和共享密钥时，用 `kxed::utils::crypto` 里的函数。不要自己引入 HMAC 依赖，也不要用 `==` 比对签名。自己应用内的链接和令牌仍用上表的 `ctx.signer()`。

| 要做什么 | 函数 |
| --- | --- |
| 取 32 字节标签 | `crypto::hmac_sha256` |
| 取小写十六进制串 | `crypto::hmac_sha256_hex` |
| 常量时间校验对方给的标签 | `crypto::verify_hmac_sha256` 返回 `Result`，`crypto::matches_hmac_sha256` 返回 `bool` |

两个校验函数接收原始字节。对方传十六进制串时，先用 `kxed::utils::codec::decode_hex` 解码。下面这段测试按「时间戳、点号、原始正文」拼签名串。

<!-- 不编译：摘自 crates/core/src/crypto/webhook/tests/mod.rs，测试片段，应用里把 kxed_utils 换成 kxed::utils -->
```rust,ignore
let mut signed = format!("{AT}.").into_bytes();
signed.extend_from_slice(BODY);
let expected = kxed_utils::crypto::hmac_sha256_hex(b"shared secret", &signed);
```

## 接收 webhook

对接第三方平台时，在 `impl WebhookSource` 中声明 `const SCHEME: WebhookScheme`，在 `webhooks.toml` 的对应来源表中填写平台签名密钥。

| 回调来源 | `SCHEME` 取值 | 自动校验的请求头 | `secret` 填什么 |
| --- | --- | --- | --- |
| Stripe | `Stripe` | `Stripe-Signature`（`t=`、`v1=`） | Stripe 后台提供的 `whsec_...` |
| GitHub | `Github` | `X-Hub-Signature-256` | GitHub Webhook 设置中的 Secret |
| Standard Webhooks（Svix、Clerk、Resend 等） | `StandardWebhooks` | `webhook-id`、`webhook-timestamp`、`webhook-signature`（兼容 `svix-` 前缀） | `whsec_` 开头的 Base64 密钥 |
| 自研服务或另一个 kxed 应用 | `Kxed`（默认） | `Kxed-Signature`、`Kxed-Timestamp` | 双方约定的随机密钥串 |

- 按原始字节验签后再解码。轮换时将旧密钥放入 `webhooks.<name>.previous_secrets`。
- 需要持久去重时，在业务事务内领取去重键，失败时一并回滚。只做短期缓存去重可能挡住上游的合法补发。
- 跨服务使用独立密钥。发送和重试见[发货回调](../../examples/webhook/README.md)。

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 签发链接或加解密返回 `500` `app_key_missing` | 未配置主密钥 `app.key` | 运行 `openssl rand 64 \| base64 \| tr -d '\n'` 生成密钥写入 `config/app.toml` 或 `KXED__APP__KEY` |
| 访问刚签发的链接返回 `403` `signature_invalid` | 前置反向代理剥离了 URL 路径前缀，或多节点 `app.key` 不一致 | 按代理转发给后端的实际路径签名，确保全集群节点共用同一把 `app.key` |
| 回调返回 403 `signature_invalid` | 签名头、密钥、协议或原始正文不匹配，或带时间戳的协议超出 5 分钟容差 | 核对 `WebhookSource::SCHEME` 和签名专用密钥。带时间戳的协议还要校准时钟。GitHub 格式没有时间戳检查 |
| 已验签的回调返回 400 `invalid_json` | `hook.json()` 无法把原始正文解析为 `BillingEvent` | 对照实际事件结构调整解码类型。[`VerifiedWebhook`](../../crates/core/src/crypto/webhook/extract.rs) 读取请求体，放在参数列表最后，不再叠加 `Json` 提取器 |

继续阅读 [加密与签名](../reference/CRYPTO.md)、[SPEC 的加密与签名](../reference/SPEC.md#加密与签名)、[webhook 示例](../../examples/webhook/README.md)、[认证](07-auth.md)。
