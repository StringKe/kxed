# 按错误码排查

先看 `status` 和 `error`。响应体有 `request_id` 或响应头有 `x-request-id` 时，用它查对应日志。`message` 可能已脱敏。重试写操作前，先判断上一次是否已经执行。

| 问题 | 参考 |
| --- | --- |
| 请求为什么被拒绝 | [响应格式、认证和权限](SPEC.md#apperr-与错误响应) · [身份校验](#身份校验) · [外部登录](#oauth-与-oidc) |
| 能否重试 | [失败分类](SPEC.md#12-有界接纳和错误语义) · [各类调用的结果](SPEC.md#121-跨能力调用一览) |
| 上游调用超时、断连 | [出站 HTTP](../../crates/plugins/docs/HTTP-CLIENT.md#失败分类与状态码) |
| 读写失败 | [数据库](../../crates/plugins/docs/SEAORM.md#数据库错误) · [对象存储](../../crates/plugins/docs/OBJECT-STORE.md#多实例与错误码速查) · [缓存等插件](SPEC.md#插件错误) |
| 验证码无效 | [独立 OTP](../../crates/plugins/docs/OTP.md#错误码与指标) · [两步登录](../../crates/plugins/docs/AUTH-README.md#json-两步登录) |
| 聊天室查询失败 | [在线成员](#在线成员) · [WebSocket](WEBSOCKET.md#presence-成员表) |
| 后台作业失败 | [任务](../../crates/runtime/docs/TASK.md) · [事件](../../crates/runtime/docs/EVENT.md) · [常驻对象](../../crates/runtime/docs/RESIDENT.md) |

## 身份校验

| HTTP | `error` | 怎么处理 |
| --- | --- | --- |
| 400 | `auth_invalid_scope`、`auth_invalid_factor` | 限流范围或认证因子名只允许 `[a-z0-9_.-]`，长度为 1 至 64 字节 |
| 400 | `auth_invalid_identifier` | 提供非空的限流标识 |
| 401 | `invalid_login_challenge` | 登录挑战失效、被修改或安全戳已变，重新登录 |
| 401 | `invalid_two_factor` | 重新输入第二步验证码 |
| 409 | `totp_enabled_conflict`、`totp_disabled_conflict` | 重新获取账户的 TOTP 启用状态 |
| 422 | `invalid_password`、`invalid_reauth_proof` | 核对密码或自定义认证凭据 |
| 422 | `totp_invalid_setup`、`totp_invalid_code` | 检查设置令牌的账户和有效期，或重新输入确认码 |
| 429 | `rate_limited` | 等待限流窗口结束 |
| 500 | `auth_password_confirmation_unsupported` | 检查身份是否包含可用于[近期认证](../../crates/plugins/docs/AUTH-README.md#确认密码)的会话记录或凭据信息 |

## OAuth 与 OIDC

| HTTP | `error` | 检查项 |
| --- | --- | --- |
| 400 | `auth_invalid_oauth_input` | 必填字段和长度 |
| 401 | `auth_oauth_state_mismatch`、`auth_oauth_state_expired`、`auth_oauth_state_rejected`、`auth_oauth_redirect_uri_mismatch` | 回调的 state 是否匹配、有效且未被重放，以及 redirect_uri 是否与发起阶段一致 |
| 401 | `auth_oauth_nonce_mismatch`、`auth_invalid_oauth_token` | ID Token 的 nonce、签名和声明 |
| 401 | `auth_oauth_signature_rejected`、`auth_oauth_auth_date_expired` | 外部登录签名和时间戳 |
| 401 | `auth_oauth_provider_rejected` | 身份提供方返回的授权错误 |
| 403 | `auth_oauth_email_rejected` | 是否有已验证的邮箱可用于合并账户 |
| 404 | `auth_oauth_not_found` | 外部身份是否已绑定 |
| 409 | `auth_oauth_conflict` | 该外部身份是否已被其他账户绑定 |
| 409 | `auth_oauth_last_factor_forbidden` | 解绑前先添加另一种登录方式 |
| 500 | `auth_invalid_oauth_config` | 提供方地址、签发方、客户端 ID 和回调地址 |
| 503 | `auth_oauth_jwks_rate_limited` | 密钥集刷新过于频繁，稍后重试 |
| 503 | `auth_oauth_storage_unavailable`、`random_unavailable` | 身份存储、系统随机源 |

## 会话和数据库

| HTTP | `error` | 检查项 |
| --- | --- | --- |
| 429 | `session_busy` | 会话锁等待超时，按 `Retry-After` 重试 |
| 500 | `session_record_too_large`、`session_unsupported`、`session_invalid` | [会话存储](../../crates/plugins/docs/SESSION.md#选择存储)的容量、后端支持范围或记录格式 |
| 503 | `session_unavailable` | 存储连接和超时 |
| 409 | `database_version_conflict` | 乐观锁冲突，重新读取后再修改 |
| 500 | `database_connection_missing` | `ctx.db_of(name)` 的连接名与配置是否一致 |

## 在线成员

`topic_members(topic, limit)` 会跨节点汇总并去重。单节点回包上限为 64 KiB，2 秒内没有响应的节点会计入 `unreachable`，此时结果可能不全。

| HTTP | `error` | 怎么处理 |
| --- | --- | --- |
| 400 | `presence_invalid_topic`、`presence_invalid_limit` | 检查主题和请求数量，`limit` 上限为 1024 |
| 503 | `presence_topic_members_busy` | 每个实例最多同时查询 64 个节点。可用配额低于 `min(对端数, 8)` 时减少并发 |

## 入站 Webhook

| HTTP | `error` | 检查项 |
| --- | --- | --- |
| 404 | `webhook_host_denied`、`webhook_credential_not_found` | 请求 `Host` 未命中白名单或路径参数对应的目标凭据不存在 |
| 401 | `webhook_signature_rejected` | 共享密钥头或 HMAC-SHA256 签名不匹配、或时间窗过期 |
| 500 | `webhook_inbound_failed` | 凭据加载或幂等去重存储读写失败 |
