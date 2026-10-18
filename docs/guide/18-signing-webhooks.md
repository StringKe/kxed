# 签名 URL、加密与 webhook

本篇签发一条带期限的退订链接，路由只接受签过名的请求，再接收一个按 HMAC-SHA256 签名校验的 webhook 回调。

## 写代码

新建 `Cargo.toml`，签名、加密与 webhook 验签都在框架内，不用打开 feature：

```toml
[package]
name = "guide-signing-webhooks"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git" }
```

回调方是另一个自己写的服务，双方约定一个随机串作签名密钥，格式用缺省的 `kxed`。真实部署把密钥放进环境变量 `KXED__WEBHOOKS__BILLING__SECRET`，不写进文件。

新建 `config/webhooks.toml`：

```toml
[billing]
secret = "local-test-secret"
```

新建 `src/main.rs`：

```rust
use kxed::prelude::*;
use std::time::Duration;

/// `NAME` 选配置 `webhooks.billing`。
struct Billing;

impl WebhookSource for Billing {
    const NAME: &'static str = "billing";
}

#[derive(Deserialize)]
struct BillingEvent {
    id: String,
}

/// 链接 24 小时内有效；path、query 与 `expires` 任一处被改，签名都对不上。
async fn invite(ctx: AppCtx) -> Result<String, AppErr> {
    let link = ctx
        .signer()?
        .sign_url("/unsubscribe?u=7", Some(Duration::from_secs(86_400)))?;
    Ok(format!("{link}\n"))
}

async fn unsubscribe() -> &'static str {
    "unsubscribed\n"
}

/// 签名按原始 body 校验，验过之后 `json()` 才解码。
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

`.webhook::<Billing>()` 把来源登记进预检。本篇的 `Billing` 用缺省的 `kxed` 格式，没写 `secret` 时由 `app.key` 派生，两者都没有时 `config check` 与启动直接失败；第三方格式缺 `secret` 或解不开时同样失败，不用等第一条回调。预检还对 `webhooks` 下没登记的来源名告警，多半是名字拼错。签名 URL 与加密用应用密钥 `app.key`，验证的第一条命令生成它。

## 验证

生成一把 64 字节的 `app.key`，写进 `app` 配置：

```bash exec
printf 'key = "%s"\n' "$(openssl rand 64 | base64 | tr -d '\n')" > config/app.toml
```

启动进程：

```bash run
cargo run
```

取一条签过名的链接并打开它，再把 `u=7` 改成 `u=8`，最后请求不带签名的地址：

```bash exec
LINK=$(curl --fail --silent http://127.0.0.1:8080/invite)
curl --fail --silent "http://127.0.0.1:8080$LINK"
curl --silent --output /dev/null --write-out '%{http_code}\n' "http://127.0.0.1:8080$(printf '%s' "$LINK" | sed 's/u=7/u=8/')"
curl --silent --output /dev/null --write-out '%{http_code}\n' 'http://127.0.0.1:8080/unsubscribe?u=7'
```

预期输出：

```text output
unsubscribed
403
403
```

按 `kxed` 格式给回调签名：MAC 输入是时间戳、`.` 与 body，密钥是约定的随机串。先发签对的回调，再用同一个签名发另一个 body：

```bash exec
TS=$(date +%s)
BODY='{"id":"evt_1"}'
SIG=$(printf '%s.%s' "$TS" "$BODY" | openssl dgst -sha256 -hmac 'local-test-secret' | sed 's/^.*= //')
curl --fail --silent -H "kxed-timestamp: $TS" -H "kxed-signature: sha256=$SIG" -d "$BODY" http://127.0.0.1:8080/hooks/billing
curl --silent --output /dev/null --write-out '%{http_code}\n' -H "kxed-timestamp: $TS" -H "kxed-signature: sha256=$SIG" -d '{"id":"evt_2"}' http://127.0.0.1:8080/hooks/billing
```

预期输出：

```text output
received evt_1
403
```

## 加密与签名

退订链接、邀请 token、购物车 cookie 这类数据交给客户端保存时，要防篡改或不让客户端读到。生产环境用 `openssl rand 64 | base64 | tr -d '\n'` 生成 `app.key`，放进 `KXED__APP__KEY`，集群内每个进程取同一个值。

prelude 匿名引入 `AppCtxCrypto`，任何上下文直接用 `ctx.crypto()?` 加解密、`ctx.signer()?` 签发 URL 与 token；`Cookies` 是 handler 参数，写入在响应时变成 `Set-Cookie`：

<!-- 不编译：片段 -->
```rust,ignore
use std::time::Duration;

async fn invite(ctx: AppCtx) -> Result<String, AppErr> {
    let link = ctx.signer()?.sign_url("/unsubscribe?u=7", Some(Duration::from_secs(86_400)))?;
    let token = ctx.signer()?.sign_token("invite", &7u64, Duration::from_secs(3_600))?;
    let secret = ctx.crypto()?.encrypt_json("billing card", &serde_json::json!({"card": "4242"}))?;
    Ok(format!("{link} {token} {secret}"))
}

async fn cart(cookies: Cookies) -> Result<&'static str, AppErr> {
    cookies.add_private(Cookie::new("cart", "sku-7"))?;
    Ok("ok")
}

router.route("/unsubscribe", get(|| async { "unsubscribed" }).layer(require_signature()));
```

签名无效、被改过或过期返回 403 `signature_invalid`；`require_signature()` 挂在路由上，handler 只会收到签过名的请求。`sign_token` 只签不加密，持有者能读到载荷，需要保密的内容用 `encrypt_json`。`sign_url` 默认返回站内地址，配置 `app.url` 后返回绝对地址。轮换时新 key 写进 `app.key`、旧 key 放进 `app.previous_keys`，旧 key 签发的内容在过渡期仍能验过。格式与轮换步骤见 [crypto README](../../crates/core/src/crypto/README.md)。

`encrypt_json` 与 `sign_token` 一样，第一个参数是用途，解密时写同一个用途；一个字段的密文贴到另一个用途上解不开。改用途串等于换了密文的读法，库里已有的密文要先导出明文再按新用途写回，步骤见 [升级指南](../UPGRADING.md#crypto-purpose)。

`Cookies::add` 系列缺省带 `Secure`，`app.url` 写明 `http://` 时不带；`add_signed` 与 `add_private` 把 `Max-Age` 或 `Expires` 写进值里，过期后 `get_signed`、`get_private` 返回 `None`。

## 接收 webhook

支付、代码托管这类第三方回调要先确认是对方发的。本篇的 `Billing` 就是一个来源：`NAME` 对应配置 `webhooks.<name>`，handler 参数写 `VerifiedWebhook<来源>`。`impl WebhookSource` 里的 `SCHEME` 声明对方的签名格式，缺省 `Kxed`，`secret` 填对方控制台给的签名密钥原文：

| 对方 | `SCHEME` | 校验的头 | `secret` |
| --- | --- | --- | --- |
| Stripe | `Stripe` | `Stripe-Signature`（`t=`、`v1=`） | endpoint 的 `whsec_...` |
| GitHub | `Github` | `X-Hub-Signature-256` | webhook 设置里的 Secret |
| Standard Webhooks（Svix、Clerk、Resend 等） | `StandardWebhooks` | `webhook-id`、`webhook-timestamp`、`webhook-signature`，也认 `svix-` 前缀 | `whsec_` 开头的 base64 |
| 另一个自己写的服务或 kxed 应用 | `Kxed`（缺省） | `Kxed-Signature`、`Kxed-Timestamp` | 双方约定的随机串 |

对方是 Stripe 时，在 `impl WebhookSource for Billing` 里加一行 `const SCHEME: WebhookScheme = WebhookScheme::Stripe;`，`WebhookScheme` 也在 prelude 里。格式只在这里声明，配置只给密钥。`kxed` 以外的格式必须配置 `secret`：登记过 `.webhook::<Billing>()` 时，缺了或解不开会让 `config check` 与启动失败；没登记时要到请求才返回 500 `webhook_invalid_secret`，首次用到时写一条 warn 提示登记。

对方轮换密钥时，新值写进 `secret`，旧值放进 `webhooks.<name>.previous_secrets`，过渡期内两把签的回调都能验过。签名按原始 body 计算，验过之后 `json()` 才解码。签名不符、缺头或时间戳与本机相差超过 5 分钟都返回 403 `signature_invalid`。GitHub 的签名不带时间戳，没有时间窗。

5 分钟内的重放不拦截。开 `cache` feature 后用 `ctx.cache()?.once(&hook, async { .. }).await?` 去重：第一次见到时运行 `async` 块，返回 `Some`；原样重放和处理中到达的同一份投递返回 `None`。块返回 `Err`、panic 或请求被取消时撤销去重键，对方原样重投会再处理。进程在处理途中崩溃时撤销执行不到，处理中标记最长保留 `WEBHOOK_PROCESSING_TTL`（60 秒），这段时间内的重投按重放返回，之后再处理。

处理成功后，Standard Webhooks 与 GitHub 的重投与首次投递是同一个键，GitHub 格式保留 72 小时。键只由签名覆盖的内容算出，`X-GitHub-Delivery` 不在签名范围内，不能作去重键。

去重记录存在 cache 里：缺省的进程内 cache 只挡住落到同一个进程的重放，N>1 时用 Redis 后端（`cache.backend = "redis"`）才是全集群去重。Redis 主节点故障切换期间写入的键可能丢失，`kxed` 与 Stripe 格式重投时也会换出新键，所以业务仍要按事件 id 做幂等，例如事件 id 上的唯一约束，取舍见 [SECURITY.md](../../SECURITY.md#入站-webhook)。

`kxed` 格式不写 `secret` 时，密钥从本应用的 `app.key` 派生，只适合同一个应用的进程之间互相回调。两个不同的应用之间配同一个显式 `secret`，不要为此共用 `app.key`：`app.key` 还保护 cookie、签名 URL 与加密数据，共用后一个应用被攻破，另一个的这些边界一起失效。测试里用 `Webhook::new(WebhookScheme::Stripe, "whsec_test")?.sign(&body)` 生成对方会发的头；发送方用 `ctx.webhook::<Billing>()?.sign(&body)` 得到本来源格式的头，附在出站请求上。各格式的细节见 [SPEC 的加密与签名](../SPEC.md#加密与签名)。

## 参考

- [crypto README](../../crates/core/src/crypto/README.md)：密钥派生、各用途的格式与轮换步骤
- [SPEC 的加密与签名](../SPEC.md#加密与签名)：webhook 各格式的头、MAC 输入与去重键
- [认证](13-auth.md)：登录、受保护路由与授权
