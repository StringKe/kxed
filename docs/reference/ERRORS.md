# 按错误码排查

先记录 HTTP 状态码和响应体里的 `error`。用 `request_id` 或响应头 `x-request-id` 查服务日志。对外 `message` 可能已脱敏。写操作超时后先按业务号查结果，再决定是否重试。

| 问题 | 参考 |
| --- | --- |
| 请求为什么被拒绝 | [响应格式、认证和权限](SPEC.md#apperr-与错误响应) · [身份校验](#身份校验) · [外部登录](#oauth-与-oidc) |
| 相同错误在不同协议里长得不一样 | [错误格式与操作编号](#错误格式与操作编号) |
| 主端口能访问，内部端口不通 | [独立监听与进程角色](HTTP.md#独立-http-监听) · [请求体限制](LIMITS.md#12-http长连接与网络传输) |
| 长连接断开，调用结果未返回 | [TCP 与 UDP 调用结果](../../crates/kxed/src/protocol/README.md) |
| 能否重试 | [写请求收到 503 或 504](#写请求收到-503-或-504) · [失败分类](SPEC.md#12-有界接纳和错误语义) · [各类调用的结果](SPEC.md#121-跨能力调用一览) |
| 上游调用超时、断连 | [出站 HTTP](../../crates/plugins/docs/HTTP-CLIENT.md#失败分类与状态码) |
| 读写失败 | [数据库](../../crates/plugins/docs/SEAORM.md#数据库错误) · [对象存储](../../crates/plugins/docs/OBJECT-STORE.md#多实例与错误码速查) · [缓存等插件](SPEC.md#插件错误) |
| 验证码无效 | [独立 OTP](../../crates/plugins/docs/OTP.md#错误码与指标) · [两步登录](../../crates/plugins/docs/AUTH-README.md#json-两步登录) |
| 聊天室查询失败 | [在线成员](#在线成员) · [WebSocket](WEBSOCKET.md#presence-成员表) |
| 后台作业失败 | [任务](../../crates/runtime/docs/TASK.md) · [事件](../../crates/runtime/docs/EVENT.md) · [常驻对象](../../crates/runtime/docs/RESIDENT.md) |

## 错误格式与操作编号

默认 `AppErr` 返回[标准错误体](SPEC.md#apperr-与错误响应)。需要给外部调用方统一格式时，实现 `kxed::error::ErrorFormatter`。`format_error` 接收脱敏后的 `ErrorBody` 与 `ErrorFormatCtx`，返回 `None` 时保留默认响应。上下文有状态码、出口类型和可选的请求编号、操作编号。

| 出口 | 在哪里注册 | 输出位置 |
| --- | --- | --- |
| HTTP | 在 `Router` 或 API 路由组调用 `.error_formatter(formatter)` | 处理范围内的非 HTML 4xx、5xx，包含 404、405。默认把结果放进 `error`，用 `format_http` 自定义顶层结构。保留状态码和 `Retry-After`，HEAD 仍是空体 |
| JSON-RPC | `App::error_formatter` 供插件读取 | 业务错误放在 `error.data`，`jsonrpc_code` 可覆写数字错误码。协议格式见 [JSON-RPC](../../crates/plugins/docs/RPC-JSONRPC.md) |
| MCP | `App::error_formatter` 供插件读取 | 工具错误放在 `structuredContent.error`，见 [MCP](../../crates/plugins/docs/RPC-MCP.md) |

只在 `App` 注册不会自动替所有 HTTP 路由改写错误体。按 `/api` 路径组挂载时，组外响应与已有 HTML 错误页保持原样。更换结构时同步检查 OpenAPI 的 `with_error_schema`，并对照[格式化集成测试](../../crates/kxed/tests/integration/error_formatter.rs)核对字段错误和响应头。

`request_id` 定位一次请求。`operation_id` 可关联同一操作的多次请求。HTTP 格式化器依次查找 `ErrorBody.details["operation_id"]`、请求扩展 `OperationId`、响应头 `idempotency-operation-id`，采用第一个非空值。

## 写请求收到 503 或 504

保留原请求的业务 ID、幂等键和请求内容。即使响应带有 `Retry-After`，也应先读 `error`，确认哪个阶段失败。仅从 HTTP 状态推导出的 `NotExecuted` 不能证明写入一定没发生。

| 错误或阶段 | 如何确认 | 下一步 |
| --- | --- | --- |
| `503 ledger_commit_indeterminate` | 提交方没有收到确定答复。按原单号和 `group_id` 查[账本记录](../../crates/ledger/docs/LEDGER.md#存储和执行节点) | 若已经入账，返回原结果。确需重提时沿用相同 ID 和内容，不另建一笔 |
| `503 database_transaction_timeout` | `transaction_for` 未发起提交。如果超时发生在 `Body`，闭包可能已经执行，检查清理句柄和闭包发出的外部请求 | [确认回滚](../../crates/plugins/docs/SEAORM.md#带超时的事务取消与回滚确认)并核对外部结果后，按业务幂等条件决定能否重试 |
| `504 database_transaction_timeout` | `Commit` 阶段超时，提交结果未知 | 先查业务记录或操作日志。发现已生效的结果就停止重放 |
| `503 mesh_peer_forbidden` 等 Mesh 拒绝 | 查[机器码](../../crates/plugins/docs/MESH.md#机器错误码与失败分类)，确定是接入配置、对端身份还是容量问题 | 配置、白名单或参数问题先修正，短时不可用再按退避策略重试 |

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
| 400 | `event_invalid` | 事件名称为空或信封元数据非法 |
| 400 | `invalid_redirect_host` | 登录或会话覆盖重定向目标 Host 不合法 |
| 403 | `http_csrf_rejected` | 请求未通过 CSRF 来源或令牌校验 |
| 403 | `http_websocket_origin_denied` | WebSocket 握手 `Origin` 未在允许列表内 |
| 400 / 405 / 426 | `invalid_websocket_upgrade` | WebSocket 握手请求缺少或包含非法的 `Upgrade`、`Connection`、`Sec-WebSocket-Version`、`Sec-WebSocket-Key` 头，或未使用 `GET` 方法 |
| 500 | `http_connect_info_missing`、`http_extension_missing`、`http_matched_path_missing` | 路由或中间件未向请求扩展注入 `ConnectInfo`、目标 `Extension` 或 `MatchedPath` |
| 500 | `event_encode_failed` | 事件载荷编码失败 |
| 500 | `event_exceeded` | 事件总线级联传播超过最大跳数上限 |
| 500 | `event_max_hops_exceeded` | 运行时事件扇出触发防循环放大跳数上限 |
| 503 | `event_rejected` | 事件总线队列满、载荷超限或处于禁止发射来源 |
| 503 | `event_unavailable` | 事件总线或持久化任务存储暂时不可用 |
| 503 | `http_invalid_forwarded_header` | 受信任代理未提供合法转发头 |
| 400 | `invalid_locale`、`invalid_upload` | 语言标签格式非法或上传请求缺少有效文件体 |
| 403 | `csrf_rejected` | 表单或 Passkey 操作缺少合法 CSRF 令牌 |
| 404 | `livecell_asset_not_found` | 请求的 Livecell 静态资源不存在 |
| 405 | `livecell_method_unsupported` | Livecell 页面或上传端点不接受该 HTTP 方法 |
| 411 | `livecell_length_required` | Livecell 上传端点要求携带合法 `Content-Length` |
| 422 | `livecell_locale_unsupported` | 请求切换的语言未在当前站点允许列表中 |
