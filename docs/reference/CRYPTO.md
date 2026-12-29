# 加密与签名

[参考手册](README.md)

保护敏感数据用 `ctx.crypto()?`。需要让客户端读取内容并防止篡改时，用 `ctx.signer()?`。第三方回调见 [Webhook 验签](#webhook)。

| 场景 | 选择 |
| --- | --- |
| 客户端携带一段服务端可读的加密数据 | [`Crypto::encrypt` 与 `decrypt`](#加解密数据)，签发和读取时使用相同的 `purpose` |
| 应用自行保存需要恢复的敏感字段 | [`encrypt_secret_with_aad`](#迁移敏感字段)，把密文绑定到对应记录和用途 |
| 分享有时效的下载链接 | `Signer::sign_url` 配合 `require_signature()`，使用包含路由前缀的路径 |
| 同一域名下部署多套应用 | `Cookies::scoped()` 按 `app.slug` 或 `app.name` 区分 Cookie。未配置应用前缀时保留原名，`__Host-` 和 `__Secure-` 仍位于最前 |

## 配置

| 键 | 缺省 | 说明 |
| --- | --- | --- |
| `app.key` | 未设置 | 标准 base64（可带 `base64:` 前缀），解码后至少 64 字节；生成命令 `openssl rand 64 \| base64 \| tr -d '\n'` |
| `app.previous_keys` | `[]` | 平滑轮换期间保留的旧主密钥，仅用于解密与验签（兼容旧版重复字节密钥过渡，完成后移除）；环境变量用逗号分隔 |
| `app.url` | 未设置 | 对外绝对根地址（如 `https://app.example.com`）；`sign_url` 据此拼接完整链接（不读请求 `Host` 头），未设置时输出站内相对路径 |

- `app` 命名空间由框架独占，三个键均为集群一致键；`app.key` 与 `app.previous_keys` 在 `config show` 中自动脱敏为 `<redacted>`。
- 未配置 `app.key` 时调用加密、签名或受保护 Cookie 接口返回 500 `app_key_missing`；密钥长度不足、base64 非法或仅配 `previous_keys` 缺主密钥会在启动预检时直接拦截。

## 密钥派生

BLAKE3 `derive_key` 按用途派生加密、签名和扩展密钥，同时生成 4 字节密钥编号。解码和派生缓冲在释放时清零。未配置独立密钥的模块跟随 `app.key` 轮换。

| 派生用途名 | 长度 | 消费模块 | 独立覆盖配置键 |
| --- | --- | --- | --- |
| `session cookie` | 64 字节 | Session Cookie 的 `signed` 与 `private` 保护 | `session.cookie.protection.key` |
| `fly totp` | 32 字节 | Fly 后台账户 TOTP 密钥落库加密 | `fly.accounts.totp_key` |
| `livecell upload token` | 32 字节 | Livecell 对象存储上传令牌 MAC | `livecell.uploads.token_key` |
| `webhook <name>` | 32 字节 | 来源 `<name>` 的 `kxed` 自有格式 Webhook 验签 | `webhooks.<name>.secret` |
| `kxed secret field v1` | 32 字节 | 应用级敏感字段加密（再经 HKDF-SHA256 派生 AES-256-GCM 密钥） | 无（始终绑定 `app.key`） |

## 格式

| 接口 | 输出编码格式 | 安全与长度约束 |
| --- | --- | --- |
| `Crypto::encrypt*` | 无填充 base64url：`版本(1B) + 密钥号(4B) + 随机 nonce(12B) + 密文与 16B 标签` | 版本、密钥号与 `purpose` 写入 AAD 防跨字段挪用；密文上限 65536 字符（明文上限 49119 字节） |
| `encrypt_secret*` | `kxed:v1:` 前缀 + 无填充 base64url：`随机 nonce(12B) + 密文与 16B 标签` | 独立 HKDF-SHA256 子密钥域隔离，域标签与可选业务 AAD 共同绑定认证；`AppKeyRing` 直接提供轮换加解密、防二次加密（`encrypt_secret_once*`）与历史明文兼容（`decrypt_secret_or_plaintext*`），配套 `is_encrypted_secret` 与 `mask_secret` |
| `Signer::sign_token` | `base64url(版本 1B + 大端过期秒 8B + JSON 载荷).base64url(MAC)` | 仅防篡改不加密，载荷可读；MAC 覆盖 `purpose` 与完整消息体 |
| `Signer::sign_url` | 在原路径后追加可选 `expires=<unix 秒>` 与 `signature=<base64url(MAC)>` | MAC 覆盖百分号编码后的路径、按参数名排序的 query 与 `expires`（同名多值参数顺序敏感，不含 Host） |
| `Cookies::add_signed` | `base64url(MAC).到期 unix 秒.原值` | MAC 同时绑定 Cookie 名称、到期秒数与原值 |
| `Cookies::add_private` | 同 `encrypt`，明文内嵌 8 字节大端到期秒加原值 | AAD 绑定 Cookie 名称，无法挪到其他名称下解密 |

## 加解密数据

`ctx.crypto()?` 返回用 `app.key` 的 `Crypto` 句柄。每个方法都要一个 `purpose` 字符串。`purpose` 是这段密文的用途标签，解密时必须与加密时完全一致。

<!-- 不编译：示意在处理函数里加密并读回成员手机号 -->
```rust,ignore
let crypto = ctx.crypto()?;
let purpose = format!("members.phone:{}", member.id);
let sealed = crypto.encrypt_string(&purpose, &phone)?;
let opened = crypto.decrypt_string(&purpose, &sealed)?;
```

| 数据 | 方法 |
| --- | --- |
| 字节 | `encrypt`、`decrypt` |
| 字符串 | `encrypt_string`、`decrypt_string` |
| 可序列化的结构体 | `encrypt_json`、`decrypt_json` |

- `purpose` 带上表名、列名和记录 ID。只写 `"phone"` 时，有数据库写权限的人能把一行的密文贴到另一行。
- 用途不对、内容被改或密钥不对，都返回同一个错误，对应 400 `decrypt_failed`。
- 换钥后旧密文仍能解开，前提是旧密钥在 `app.previous_keys` 里。读到数据后用 `needs_reencrypt(&sealed)` 判断是否要重新加密写回。
- `needs_reencrypt` 只认这一节的格式。下一节的 `kxed:v1:` 密文不带密钥编号，它一律返回 `false`，换钥时要把全部记录重写一遍。

## 迁移敏感字段

`ctx.encrypt_secret_with_aad(value, aad)` 和 `ctx.decrypt_secret_with_aad(stored, aad)` 处理 `kxed:v1:` 格式的字段。例如将稳定的记录 ID 和列名拼成 `aad`，加密和解密必须提供完全相同的字节。变更记录 ID 或列名前先安排迁移。不同用途的密文和签名不能互换。

历史数据既有明文又有密文时，用 `AppKeyRing` 区分读写路径。

1. 写入端使用 `encrypt_secret_once_with_aad`。如果输入已带 `kxed:v1:` 前缀，方法会拒绝再次加密。
2. 过渡期读取用 `decrypt_secret_or_plaintext_with_aad`。没有前缀时返回原值，有前缀时依次使用当前密钥和旧密钥解密。若失败，保留原记录并检查密钥和附加数据。`is_encrypted_secret` 只检查前缀，无法确认内容有效。
3. 将明文记录和需要轮换的旧密文用当前密钥重新加密。抽查新值能用相同附加数据解密、改用其他记录的附加数据会失败。确认迁移完成后切到严格的 `decrypt_secret_with_aad`。

无附加数据时使用对应的不带 `_with_aad` 的方法。展示给操作人员时可调用 `mask_secret`，空值仍为空，短值显示 `***`，其余只保留首尾各四个字符。核对轮换、前缀和篡改失败路径见[敏感字段测试](../../crates/core/src/crypto/secret_tests.rs)。

## 轮换

只有 `app.key` 用于新签发和加密。`app.previous_keys` 只用于验签与解密。

1. 多节点先将新密钥加入所有节点的 `app.previous_keys`，滚动重启。此时旧节点能读取新节点的签发物。
2. 把新密钥设为 `app.key`，旧密钥加入 `app.previous_keys`，再次滚动重启。
3. 等待短期链接和令牌过期。用 `Crypto::needs_reencrypt(token)` 查旧密文并重写。会话 Cookie 在验签后自动重签。
4. 对 SeaORM 加密列逐列运行 `./app db rekey <entity> <column>`，对 Fly TOTP 运行 `./app fly totp rekey`。确认输出 `unreadable 0`，核对仍在用的上传令牌。
5. 确认没有数据再依赖旧密钥后，将其移出 `app.previous_keys` 并滚动重启。此后旧签名失效。

## 失败语义与 Cookies

| 错误场景 | HTTP 状态码 | 错误码 `code` |
| --- | --- | --- |
| 未配置 `app.key` | 500 | `app_key_missing` |
| 签名不符、已过期、用途不匹配或 Webhook 验签失败 | 403 | `signature_invalid` |
| 密文格式错误或解密失败（`CryptoError`） | 400 | `decrypt_failed` |
| 系统随机数源不可用 | 503 | `random_unavailable` |
| 明文序列化失败或超出 49119 字节上限 | 500 | `encrypt_failed` |
| 目标 URL 或载荷无法签名 | 500 | `signature_unsignable` |
| 未挂载 `CookieLayer` 即提取 `Cookies` | 500 | `cookies_unavailable` |

### 签名路径和 Cookie 属性

- **嵌套路由验签**：`require_signature()` 按请求原始完整路径 `OriginalUri` 校验，调用 `sign_url` 时必须传入含挂载前缀的完整路径；过期时间按整秒向上取整。
- **Cookie 默认安全属性**：`Cookies` 的 `add` 系列默认设置 `Path=/`、`HttpOnly`、`SameSite=Lax` 与 `Secure`（`app.url` 为 `http://` 时自动省略 `Secure`）；`add_signed` 与 `add_private` 将 `Max-Age` 或 `Expires` 封入内部防客户端篡改续命。

## Webhook

在路由参数中使用 `VerifiedWebhook<S>`（`S: WebhookSource`），框架会按 `webhooks.<name>` 配置读取原始字节并先行常量时间验签，通过后才允许调用 `.json::<T>()` 反序列化。通过 `App::webhook::<S>()` 登记后可在启动期与 `config check` 预检密钥配置。

| `scheme` | 校验请求头 | HMAC-SHA256 签名原文 | 密钥来源与时间窗 |
| --- | --- | --- | --- |
| `kxed`（默认） | `Kxed-Signature`、`Kxed-Timestamp` | `时间戳.body` | `secret` 原文（未配时从 `app.key` 派生），容差 ±300 秒 |
| `stripe` | `Stripe-Signature: t=<ts>,v1=<hex>` | `t.body` | `secret` 原文，容差 ±300 秒 |
| `github` | `X-Hub-Signature-256: sha256=<hex>` | `body` | `secret` 原文，无时间戳（重放保留窗 72 小时） |
| `standard_webhooks` | `webhook-signature`、`webhook-id`、`webhook-timestamp`（兼容 `svix-*`） | `id.时间戳.body` | 剥除可选 `whsec_` 后的 base64 解码密钥，容差 ±300 秒 |
| `shared_token` | `WebhookScheme::SharedToken { header }` | 不签请求体，仅常量时间比对固定头 | `secret` 非空原文，业务须自行按事件 ID 去重 |

### 防重放与出站签名

- **两阶段防重放**：配合 `kxed-plugins` 调用 `Cache::once(&hook, future)`，按受签名保护字节生成的 `replay_key()` 先写 60 秒处理中锁，成功后延长至 `replay_window()`（带时间戳 600 秒，无时间戳 72 小时），失败或取消立即删锁（多进程须配 Redis 缓存）。
- **出站签名与轮换**：出站或测试造数调用 `ctx.webhook::<S>()?.sign(body)`；第三方平台换钥时将旧密钥配置在 `previous_secrets` 过渡。

## Fuzz 覆盖

仓库内置两个模糊测试目标：`app_signed_token`（`fuzz_entry::signed_token`）覆盖五类加密签名编解码往返不变量，`webhook_signature`（`fuzz_entry::webhook`）覆盖五种 Webhook 协议头与载荷解析。
