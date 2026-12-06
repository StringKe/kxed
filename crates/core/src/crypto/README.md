# 加密与签名

框架内置应用级对称加解密、防篡改签名 URL、限时签名 Token、受保护 Cookie 以及第三方入站 Webhook 验签。在 `kxed` 主包中配置 `app.key` 后，直接在请求或任务上下文调用 `ctx.crypto()?`、`ctx.signer()?`、提取 `Cookies` 或 `VerifiedWebhook<S>` 即可使用。

## 配置

| 键 | 缺省 | 说明 |
| --- | --- | --- |
| `app.key` | 未设置 | 标准 base64（可带 `base64:` 前缀），解码后至少 64 字节；生成命令 `openssl rand 64 \| base64 \| tr -d '\n'` |
| `app.previous_keys` | `[]` | 平滑轮换期间保留的旧主密钥，仅用于解密与验签（兼容旧版重复字节密钥过渡，完成后移除）；环境变量用逗号分隔 |
| `app.url` | 未设置 | 对外绝对根地址（如 `https://app.example.com`）；`sign_url` 据此拼接完整链接（不读请求 `Host` 头），未设置时输出站内相对路径 |

- `app` 命名空间由框架独占，三个键均为集群一致键；`app.key` 与 `app.previous_keys` 在 `config show` 中自动脱敏为 `<redacted>`。
- 未配置 `app.key` 时调用加密、签名或受保护 Cookie 接口返回 500 `app_key_missing`；密钥长度不足、base64 非法或仅配 `previous_keys` 缺主密钥会在启动预检时直接拦截。

## 密钥派生

每把主密钥在加载时经 BLAKE3 `derive_key` 派生出严格隔离的 AES-256-GCM 加密子密钥、BLAKE3 MAC 签名子密钥、4 字节密钥编号与扩展派生根（原始主密钥不常驻内存，且 `AppKey`、派生中间缓冲与 base64 解码缓冲在离开作用域时经 `zeroize` / `ZeroizeOnDrop` 清零）。其他官方子系统在未显式配置独立密钥时，自动通过 `AppKey::derive(purpose, out)` 从 `app.key` 派生并随其轮换：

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
| `encrypt_secret*` | `kxed:v1:` 前缀 + 无填充 base64url：`随机 nonce(12B) + 密文与 16B 标签` | 独立 HKDF-SHA256 子密钥域隔离，域标签与可选业务 AAD 共同绑定认证；配套 `mask_secret` 脱敏展示 |
| `Signer::sign_token` | `base64url(版本 1B + 大端过期秒 8B + JSON 载荷).base64url(MAC)` | 仅防篡改不加密，载荷可读；MAC 覆盖 `purpose` 与完整消息体 |
| `Signer::sign_url` | 在原路径后追加可选 `expires=<unix 秒>` 与 `signature=<base64url(MAC)>` | MAC 覆盖百分号编码后的路径、按参数名排序的 query 与 `expires`（同名多值参数顺序敏感，不含 Host） |
| `Cookies::add_signed` | `base64url(MAC).到期 unix 秒.原值` | MAC 同时绑定 Cookie 名称、到期秒数与原值 |
| `Cookies::add_private` | 同 `encrypt`，明文内嵌 8 字节大端到期秒加原值 | AAD 绑定 Cookie 名称，无法挪到其他名称下解密 |

## 轮换

签发与加密始终使用当前 `app.key`；验签按 `app.key` -> `app.previous_keys` 依次匹配，解密按头部 4 字节密钥编号直接定位。标准不停机滚动轮换流程：

1. **多节点滚动混跑预装新密钥**（单节点部署可跳过）：先生成新密钥并加入全部节点的 `app.previous_keys`（当前主密钥 `app.key` 暂保持旧密钥），滚动重启全部节点，使旧节点先具备解密与验签新密钥的能力，避免混跑期间新节点签发物路由到旧节点后不可读。
2. **切换主密钥**：将新密钥填入 `app.key`，将原主密钥移入 `app.previous_keys`，滚动重启全部节点。
3. **重加密与等待过期**：等待短期签名 URL / Token 自然过期（Session Cookie 验签通过后当次响应自动用新密钥重签）；业务在读取持久化密文后可调用 `Crypto::needs_reencrypt(token)` 校验头部版本字节与当前主密钥编号，命中时无感用当前主密钥重加密回写；对官方持久加密列也可批量执行迁移：SeaORM `Encrypted<T>` 列逐列运行 `./app db rekey <entity> <column>`，TOTP 密钥分别运行 `./app fly totp rekey` 或 `./app auth totp rekey`，确认均输出 `unreadable 0`（若有历史业务记录仍引用旧密钥签发的 Livecell 上传令牌，需继续保留该旧密钥）。
4. **退役旧密钥**：从 `app.previous_keys` 移除旧密钥并滚动重启，旧密钥签发物即刻全部作废。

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

使用提示：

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

防重放与出站签名：

- **两阶段防重放**：配合 `kxed-plugins` 调用 `Cache::once(&hook, future)`，按受签名保护字节生成的 `replay_key()` 先写 60 秒处理中锁，成功后延长至 `replay_window()`（带时间戳 600 秒，无时间戳 72 小时），失败或取消立即删锁（多进程须配 Redis 缓存）。
- **出站签名与轮换**：出站或测试造数调用 `ctx.webhook::<S>()?.sign(body)`；第三方平台换钥时将旧密钥配置在 `previous_secrets` 过渡。

## Fuzz 覆盖

仓库内置两个模糊测试目标：`app_signed_token`（`fuzz_entry::signed_token`）覆盖五类加密签名编解码往返不变量，`webhook_signature`（`fuzz_entry::webhook`）覆盖五种 Webhook 协议头与载荷解析。
