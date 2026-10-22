# crypto

应用级加解密、签名 URL、签名 token 与签名或加密的 cookie。四者共用一组密钥：配置 `app.key` 与 `app.previous_keys`。入站 webhook 验签在 `webhook/`，格式与密钥按来源配置，只有 kxed 自有格式在没写密钥时从 `app.key` 派生，见 [Webhook](#webhook)。

## 配置

| 键 | 缺省 | 说明 |
| --- | --- | --- |
| `app.key` | 未设置 | 标准 base64，解码后至少 64 字节，可带 `base64:` 前缀；生成：`openssl rand 64 | base64 | tr -d '\n'`。未设置时 `ctx.crypto()`、`ctx.signer()`、`require_signature()` 与 `add_signed`、`add_private` 返回 500、code `app_key_missing` |
| `app.previous_keys` | `[]` | 轮换前用过的密钥，只用于解密与验签；环境变量写逗号分隔 |
| `app.url` | 未设置 | 对外绝对地址，例如 `https://app.example.com`；`sign_url` 按它拼出绝对地址，不读请求的 Host 头；未设置时返回站内地址 |

三个键都是集群一致键，`app.key` 与 `app.previous_keys` 在 `config show` 中显示为 `<redacted>`。短 key、非 base64 与只有 `previous_keys` 没有 `key` 在 `config check` 与启动时同样被拒绝，错误不回显输入。

`app` namespace 由框架认领，应用自己的配置 section 不能再用 `app`。

## 密钥派生

每把主密钥用 BLAKE3 `derive_key` 按用途派生四份：AES-256-GCM 加密子密钥、BLAKE3 keyed hash 签名子密钥、4 字节密钥编号与派生根。主密钥不保留在内存里；加密与签名用不同子密钥，一种用途的输出不帮助伪造另一种。

`AppKey::derive(purpose, out)` 用派生根做 BLAKE3 keyed XOF，按用途名给其他组件派生任意长度的子密钥；`AppConfig::keys()` 按 `app.key`、`app.previous_keys` 的顺序列出主密钥，组件用第一把的派生结果签发、用全部派生结果验证。框架内的用途：

| 用途名 | 长度 | 使用方 | 显式覆盖 |
| --- | --- | --- | --- |
| `session cookie` | 64 字节 | session cookie 的 `signed` 与 `private` 保护 | `session.cookie.protection.key` |
| `fly totp` | 32 字节 | Fly 账户 TOTP 密钥的落库加密 | `fly.accounts.totp_key` |
| `livecell upload token` | 32 字节 | Livecell 对象存储上传 token 的 MAC | `livecell.uploads.token_key` |
| `webhook <name>` | 32 字节 | 来源 `<name>` 的 `kxed` 格式 webhook HMAC 密钥 | `webhooks.<name>.secret` |

显式覆盖的键写了值时只用它，不再从 `app.key` 派生；不写时随 `app.key` 一起轮换。

## 格式

| 用途 | 输出 | 说明 |
| --- | --- | --- |
| `Crypto::encrypt*` | base64url（无填充）的 `版本 1 字节 + 密钥编号 4 字节 + nonce 12 字节 + 密文与 16 字节标签` | 版本、密钥编号与 `purpose` 进认证数据；nonce 每次随机。整串至多 65536 字符（明文至多 49119 字节）：`decrypt*` 在解码之前拒绝更长的输入，返回 `CryptoError::Malformed`，`encrypt*` 遇到会超出的明文返回 `CryptoError::Encode` |
| `Signer::sign_token` | `base64url(版本 1 字节 + 过期 unix 秒 8 字节大端 + JSON 载荷) . base64url(MAC)` | 只签不加密，持有者能读到载荷；MAC 覆盖 `purpose` 与整个 body |
| `Signer::sign_url` | 原地址追加 `expires=<unix 秒>`（有 TTL 时）与 `signature=<base64url(MAC)>` | path 里的空格与非 ASCII 字符先按浏览器的规则百分号编码，已编码的 `%XX` 原样保留；MAC 覆盖编码后的 path、按参数名稳定排序的解码后 query 与 `expires`，不覆盖 scheme 与 Host：不同名参数换序仍验得过，同名参数（`?file=a&file=b`）调换相对顺序后验不过。校验按请求的原始 path 逐字节比较 |
| `Cookies::add_signed` | `base64url(MAC).到期 unix 秒.原值` | MAC 覆盖 cookie 名、到期时刻与值；会话 cookie 的到期时刻写 `0` |
| `Cookies::add_private` | 与 `encrypt` 同格式，明文是 8 字节大端到期 unix 秒加原值 | 认证数据追加 cookie 名，密文挪到另一个名字下解不开 |

`encrypt`、`encrypt_string`、`encrypt_json` 与对应的 `decrypt*` 第一个参数都是 `purpose`，与 `sign_token` 同一写法：同一把 `app.key` 下，邀请载荷的密文贴到重置密码处、一列的密文贴到另一列都解不开，与被篡改一样返回 `CryptoError::Invalid`。用途串按字段或场景取固定的名字（`"users.phone"`、`"invite"`），写进认证数据的是固定前缀加用途串，与 private cookie 名的上下文不会撞上。

MAC 输入的每个字段带 8 字节长度前缀，并以用途域名开头（`kxed signed token v1`、`kxed signed url v1`、`kxed signed cookie v2`），一种用途的签名不能拿去当另一种用。比较用常量时间。

## 轮换

签发与加密只用 `app.key`；验签按 `app.key`、`app.previous_keys` 顺序逐把尝试，解密按密文里的密钥编号选密钥。轮换步骤：

1. 新 key 写进 `app.key`，旧 key 移进 `app.previous_keys`，全部进程滚动重启。
2. 等旧 token、旧签名 URL 与旧 cookie 过期，或把需要长期保存的密文用新 key 重新加密：SeaORM 的 `Encrypted<T>` 列逐列运行 `db rekey <entity> <column>`，都输出 `unreadable 0` 后再进行下一步。
3. 从 `app.previous_keys` 删掉旧 key。删掉之后它签发与加密的内容一律验不过、解不开。

从 `app.key` 派生子密钥的组件随同一组键轮换：session cookie 用旧 key 验过后在同一响应里按新 key 重签下发，登录态不中断；Fly 账户的 TOTP 密钥在本人下一次通过两步验证时按新 key 重新加密写回，第 3 步之前由运维运行 `fly totp rekey` 把其余账户一并重新加密，输出 `unreadable 0` 后再删旧 key；`AuthPlugin::with_accounts()` 账户表的 TOTP 密钥直接用 `app.key` 这组键加密，同样在本人通过两步验证时写回，删旧 key 前运行 `auth totp rekey`，输出 `unreadable 0` 后再删；Livecell 上传 token 存在业务记录里，旧 key 签发的 token 在旧 key 删掉后按 404 处理，还有记录引用它们时保留旧 key。

## 失败语义

| 来源 | HTTP | code |
| --- | --- | --- |
| 未配置 `app.key` | 500 | `app_key_missing` |
| 签名无效、过期、用途不符或载荷类型不符（`SignatureError` 转 `AppErr`，`require_signature()`，`VerifiedWebhook`） | 403 | `signature_invalid` |
| 解密失败（`CryptoError` 的 `Malformed`、`Invalid`、`Decode` 转 `AppErr`） | 400 | `decrypt_failed` |
| 取不到系统随机数（`CryptoError::Random`，`NotExecuted`） | 503 | `random_unavailable` |
| 明文序列化失败（`CryptoError::Encode`） | 500 | `encrypt_failed` |
| 签发的 URL 或载荷不能签名（`SignatureError::Unsignable`） | 500 | `signature_unsignable` |
| 没装 `CookieLayer` 就用 `Cookies` | 500 | `cookies_unavailable` |

`require_signature()` 挂在嵌套路由上时按 `OriginalUri` 校验，签名时写完整路径。

## Cookies

`Cookies` 是 handler 参数，读写都在请求内生效，写入由 `CookieLayer` 在响应时转成 `Set-Cookie`。`add` 系列未设置的属性取缺省 `Path=/`、`HttpOnly`、`SameSite=Lax` 与 `Secure`；`app.url` 写明 `http://` 时不带 `Secure`，本地 http 开发的浏览器才收得下，与 session cookie 缺省 `secure = true`、维护放行 cookie 同一口径。调用方显式写了 `.secure(false)` 的照写。`remove` 未写 `Path` 时按 `/` 删除。

`add_signed` 与 `add_private` 把 `Max-Age`（优先）或 `Expires` 算出的到期时刻写进签名或密文，`get_signed` 与 `get_private` 读到已到期的值返回 `None`：客户端改掉 cookie 的到期属性或留着被窃取的旧值，服务端照样按写入时的期限拒绝，不必等 `app.key` 轮换。没有设置到期属性的会话 cookie 在值里不带到期时刻，期限更短的服务端凭据用 `Signer::sign_token` 签发。

## Webhook

`VerifiedWebhook<S>` 是 handler 参数，`S: WebhookSource` 的 `NAME` 选配置 `webhooks.<name>`。它读完原始 body（受 `server.http.max_body_bytes` 约束）后验签，验过才交给 handler；`json::<T>()` 在验签之后才解码，不信任的字节不会先进 serde。

`S::SCHEME`（`WebhookScheme`，缺省 `kxed`）选格式，配置只给密钥。`App::webhook::<S>()` 把 `S` 登记进预检：`config check` 与启动按 `S::SCHEME` 检查第三方格式缺 `secret` 或解不开，没登记的来源到请求时才返回 500 `webhook_invalid_secret`，第一次用到时每进程写一条 warn 提示登记。MAC 都是 HMAC-SHA256，时间戳都是十进制 Unix 秒，只收数字，最多 20 位：

| `scheme` | 签名头 | MAC 输入 | 密钥 |
| --- | --- | --- | --- |
| `kxed`（缺省） | `Kxed-Signature: sha256=<hex>`，另有 `Kxed-Timestamp` | 时间戳头原文、`.`、body | `secret` 原文字节，或派生密钥 |
| `stripe` | `Stripe-Signature: t=<ts>,v1=<hex>`；`t` 恰好一个，`v1` 任一对上即可，解不开的 `v1` 与 `v0` 等其他项跳过 | `t` 原文、`.`、body | `secret` 原文字节 |
| `github` | `X-Hub-Signature-256: sha256=<hex>` | body | `secret` 原文字节 |
| `standard_webhooks` | `webhook-signature: v1,<base64>`，空格分隔多个，`v1a` 等其他版本跳过；另有 `webhook-id`、`webhook-timestamp`。没有 `webhook-signature` 时读 `svix-id`、`svix-timestamp`、`svix-signature` | id 原文、`.`、时间戳原文、`.`、body | `secret` 去掉可选的 `whsec_` 后按标准 base64 解码 |

先用常量时间比较验 MAC，再看时间戳与本机时间的差，超过 `WEBHOOK_TOLERANCE`（300 秒）按过期拒绝，前后两个方向都算，`github` 没有时间戳不做这一步；缺头、同名头出现多次、签名不符与过期都是 403 `signature_invalid`。窗口内的重放不拦截。

去重键 `replay_key()` 是 `webhook:<NAME>:` 加一段 SHA-256 十六进制，只取签名覆盖的内容：`standard_webhooks` 取已签的 `webhook-id`，对方重投同一消息时不变；其余格式取 MAC 输入（上表的前缀与 body）。未签名的头（例如 `X-GitHub-Delivery`）不参与，改写它们不会换出新键。`replay_window()` 是这个键需要保留的时长：带时间戳的格式 600 秒（2 × `WEBHOOK_TOLERANCE`），之后同一份投递已按过期拒绝；`github` 没有时间窗，取 `UNTIMED_REPLAY_RETENTION`（72 小时），更早的重放挡不住。

kxed-plugin-cache 的 `Cache::once(&hook, future)` 分两步写键：先用 `insert_if_absent` 写 `WEBHOOK_PROCESSING_TTL`（60 秒）的处理中标记再运行 `future`，成功后把键改为保留 `replay_window()`；`future` 返回 `Err`、panic 或被取消时撤销标记。进程在处理途中崩溃时撤销执行不到，标记最长保留 `WEBHOOK_PROCESSING_TTL`，这段时间内的重投按重放返回，之后再处理。`standard_webhooks` 与 `github` 的重投与首次投递是同一个键，靠撤销或标记过期才能再处理；`kxed` 与 `stripe` 重投时带新时间戳重新签名，键随之变化。N>1 要用 Redis 后端；主节点故障切换期间写入的键可能丢失，业务幂等仍按事件 id。

`WebhookSecretError`（`Webhook::new` 的密钥为空或解不开，或来源缺 `secret`、`secret` 解不开）能用 `?` 转成 500 `webhook_invalid_secret`，响应不回显密钥。`WebhookScheme` 标了 `#[non_exhaustive]`，新增格式不是破坏性变化。

`secret` 签发，它与 `previous_secrets` 都用来验证，对方轮换时旧值放进 `previous_secrets`。`previous_secrets` 没有 `secret` 时 `config check` 与启动拒绝；登记过的来源在 `kxed` 以外的格式没有 `secret`、`standard_webhooks` 的密钥解不开时同样被拒绝，错误不回显密钥。`Webhook::configured::<S>(&config)` 是这项检查与请求时取句柄共用的入口，失败是 `WebhookConfigError`。只有 `kxed` 格式在没写 `secret` 时从 `app.key` 派生：用 `app.key` 的派生结果签发，`app.key` 与 `app.previous_keys` 的派生结果都用来验证；派生密钥只用于同一应用的进程之间，跨应用配显式 `secret`，不为此共用 `app.key`。

`ctx.webhook::<S>()?` 与 `Webhook::new(scheme, secret)` 的 `sign(body)` 按格式生成签名头，用于出站投递与在测试里模拟对方投递；`standard_webhooks` 每次生成随机的 `webhook-id`。

## fuzz

`fuzz_entry::signed_token`（`fuzz` feature）是 fuzz target `app_signed_token` 的入口，覆盖全部解客户端带回字节的入口：签名 token、签名 URL、带用途的 `decrypt` 密文、private cookie 与 signed cookie，由输入首字节选择。验过或解开的内容用同一把 key 再签、再加密一次必须得回同一个内容，任意输入都不 panic。`fuzz_entry::seeds` 为五个入口各产出一个合法输入，另有带同名参数的签名 URL、长度正好到上限的密文与超出上限一个字符的密文。

`fuzz_entry::webhook` 是 fuzz target `webhook_signature` 的入口，输入首字节对 4 取余选格式，其后是该格式的各个头值与原始 body，用 `0` 字节分隔，按固定时刻验签。验过的签发时刻必须在窗口内，用同一时刻与 id 重签的头必须再验过；`fuzz_entry::webhook_seeds` 为每种格式产出 JSON body 与空 body 两个合法输入。

`sign_token` 与 `sign_url` 的过期时间精确到秒，`ttl` 不足一秒的部分向上取整。
