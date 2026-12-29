# 用第三方账户登录

[官方插件](README.md)

应用作为客户端接收外部身份，启用 `auth-oauth`。本页的类型从 `kxed::plugins::auth` 导入。向其他应用签发令牌见[授权服务器](OAUTH-PROVIDER.md)。

| 需要做的事 | 入口 | 由应用负责 |
| --- | --- | --- |
| 浏览器跳转后用授权码登录 | `OAuthClient::begin_authorization`、`exchange_code` | 跳转和回调路由、一次性状态存储、浏览器关联校验 |
| 用移动端返回的 ID Token 登录 | `verify_id_token` | 指定正确的客户端 ID、签发方和预期 nonce |
| 接入 Telegram 组件或 Mini App | [独立验签函数](#提供商差异) | 交付原始签名数据，指定可接受的时间窗口 |
| 关联已有账号或解绑 | `ctx.oauth_store()?` | 核验账号、选择身份域、保护最后一种登录方式 |

## 授权码回调

1. 用 [HTTP 客户端](HTTP-CLIENT.md)创建 `OAuthClient::new(http)`。用 `OAuthProviderConfig::google`、`apple`、`facebook`、`oidc` 或 `oauth2` 配置提供商。只给出 OIDC 签发方时，先用 `resolve_provider` 发现缺少的端点。纯 OAuth2 直接提供授权、换码和资料端点。
2. 调用 `begin_authorization(&provider, options)`。各预设默认使用 PKCE S256，请求的 scope 含 `openid` 时默认生成 nonce。用 `OAuthAuthorizationOptions` 按次覆盖 scope、回调地址和有效期。额外查询参数不能覆盖 `state`、`client_id`、`code_challenge` 等协议字段。
3. 在服务端保存 `start.pending` 及发起登录的会话标识，保存成功后再跳转到 `start.authorization_url`。回调先取出一次性状态，核对当前浏览器与发起方一致。仅用返回的 `state` 查到有效记录无法证明是同一浏览器。
4. 先保留 `pending.nonce`，再调用 `exchange_code(&provider, code, state, pending)`。换码会校验提供商、状态和有效期，提交发起时锁定的回调地址与 PKCE verifier。用 `exchange_code_with_redirect_uri` 可在发请求前额外比对预期地址。
5. OIDC 调用 `verify_id_token` 并传入预期 nonce。它核对签名、签发方、受众、授权方和时间声明。纯 OAuth2 用 `fetch_userinfo` 拉取资料。完成[本地关联](#关联和解绑)后，由应用调用[登录或签发接口](AUTH.md#签发与使用)。

### 按站点选择回调地址

在提供商配置中同时设置 `allowed_redirect_origins` 与 `allowed_redirect_paths`。每个非空列表都必须命中，空列表跳过该项检查。回调地址拒绝用户信息、查询串、片段和路径穿越。预先调用 `validate_redirect_uri` 可检查规范化结果。

例如两个站点都使用 `/oauth/callback`，把两个受信来源加入来源列表，路径列表只放这个回调路径。用户登录后要回到的业务页面放在服务端上下文，取出后再用 `return_path` 校验。

### 保存一次性状态

注册 [CachePlugin](CACHE.md) 后，可用 `CacheOAuthStateStore::from_ctx(ctx)?`。同一域内多实例须共享缓存。

| 操作 | 结果 |
| --- | --- |
| `save(pending, context)` | 按剩余有效期保存。可选上下文序列化为 JSON 后最多 16 KiB |
| `consume(provider, state)` | 先核对提供商再原子消费。提供商不符不会消耗合法记录 |
| `consume_any(state)` | 统一回调入口可从返回的 `pending.provider` 选择服务端预先登记的提供商 |

同一状态并发消费只有一个请求能成功。用过的记录保留到原有效期和 5 分钟中较晚的时刻，可用 `with_used_ttl` 改最短保留期。状态已使用、丢失、过期或换码失败都要重新发起登录。实际竞争行为见[缓存状态测试](../src/auth/oauth/tests/state_store.rs)。

## 客户端默认值

`OAuthClient::with_config(http, config)` 接受 `OAuthClientConfig`。复用同一个客户端或它的克隆可以共用公钥与发现文档缓存。

| 字段 | 默认值 | 作用 |
| --- | --- | --- |
| `state_lifetime` | 10 分钟 | 允许按次覆盖，使用 1 秒至 24 小时的整秒时长 |
| `discovery_ttl`、`jwks_ttl` | 各 1 小时 | OIDC 发现文档与公钥集的缓存时间 |
| `jwks_min_refresh_interval` | 30 秒 | 遇到未知 `kid` 时强制刷新公钥的最小间隔 |
| `clock_skew` | 60 秒 | ID Token 时间校验允许的偏差 |
| `allow_private_targets` | `false` | 默认自动开启 `only_public_targets()`，只访问公网地址。访问内网身份服务前先评估目标地址，再改为 `true` |
| `allow_insecure_http` | `false` | 默认要求 HTTPS。本地测试使用明文回环地址时还要处理私网目标限制 |

## 提供商差异

| 入口 | 输入与处理 |
| --- | --- |
| Google | 授权码与移动端 ID Token 都可用。按登录端选择 `client_id`，跨客户端使用时会因受众不符而失败 |
| Apple | `with_apple_client_secret` 注入 `AppleClientSecretConfig`。换码时优先动态签发 ES256 客户端密钥，默认 5 分钟，最长 180 天。首登 `form_post` 的姓名用 `parse_apple_form_post_user` 提取 |
| Facebook | 支持常规 UserInfo 的嵌套头像和 Limited Login 的 OIDC 验签。常规预设的 scope 为 `public_profile`、`email` |
| Telegram Login Widget | `verify_telegram_login` 校验 `TelegramLoginPayload` |
| Telegram Mini App | `verify_telegram_mini_app_init_data` 验签原始 `initData` 并返回身份资料。需要保留用户与启动参数时用 [`verify_telegram_mini_app_data`](../src/auth/oauth/telegram.rs)。重复字段或签名不符会失败 |

Telegram 两种入口都检查 `auth_date`。调用方传入最大年龄，未来偏差最多 60 秒。未验签的展示资料可以被伪造，不要直接用它登录。

## 关联和解绑

注册 `AuthPlugin` 后，用 `ctx.oauth_store()?` 取得 `Arc<dyn OAuthIdentityStore>`。显式 `with_oauth_store` 优先。启用 SQL 支持且启动时存在 SeaORM 连接时，插件自动迁移并提供 `SqlOAuthIdentityStore`，其余情况使用进程内存。自定义表名用 `with_oauth_tables`。

1. 按 `(scope, provider, external_sub)` 查找已有绑定。缺省域是空串，`scope` 最长 128 字节。它隔离不同站点的本地账号，和授权请求的权限列表 `scopes` 分开。
2. 用 `find_by_external_in_scope`、`list_by_subject_in_scope`、`link_in_scope`、`unlink_in_scope` 指定域。内存和 SQL 的具体存储也可用 `scoped` 取得固定域的视图。同一主体重复绑定会更新资料，其他主体占用时返回 409 `AlreadyLinked`。
3. 按邮箱合并前先调用 `can_auto_link_by_email`。只有可信提供商给出非空、已验证邮箱时，再在当前域内查本地账户并调用 `resolve_email_match`。结果为 `LinkExisting` 或 `CreateNew`。未验证邮箱返回 403 `EmailNotVerified`。
4. 解绑时从本地账户核实 `has_other_login_factor`。如果为假且将移除本域最后一个外部身份，返回 409 `LastLoginFactor`。先新增其他可用登录方式，再解绑。

旧身份表缺少 `scope` 时，SQL 存储迁移先添加这一列，已有绑定的域保留为空串。迁移会补建缺失的索引，也会把旧版的 `(provider, external_sub)` 和 `(subject)` 索引换成以 `scope` 开头的索引。若加列后升级中断，再次执行同一迁移即可。遇到与旧版、当前版均不匹配的同名索引时，迁移报错并保留原索引。见[升级与跨域绑定测试](../src/auth/oauth/tests/indexes.rs)。

创建账号与绑定需要一起提交时，使用具体 SQL 存储的 `link_in_tx` 或 `link_in_tx_with_scope`。解绑和查询也有对应的 `_in_tx` 方法。由调用方提交或回滚。见[多域隔离与外部事务测试](../src/auth/oauth/tests/scope_and_tx.rs)。

## 登录失败

| 现象 | 下一步 |
| --- | --- |
| 401 `StateMismatch`、`StateExpired`、`StateReplayed` | 检查提供商、缓存共享与浏览器回跳，重新发起登录 |
| 401 `RedirectUriMismatch`、`NonceMismatch`、`InvalidToken` | 核对本次发起时保存的地址和 nonce，确认签发方、受众与到期时间 |
| 503 `JwksRateLimited` | 确认签发方已发布新公钥，等待刷新间隔结束 |
| 503 `StorageUnavailable` | 恢复缓存或数据库，阻止在无法确认归属时创建第二个本地账户 |

完整映射见 [OAuthError](../src/auth/oauth/error.rs)。出站请求失败按 [HTTP 客户端错误](HTTP-CLIENT.md#失败分类与状态码)处理。
