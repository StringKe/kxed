# 签发 OAuth 令牌与验证受保护资源

[官方插件](README.md)

要让其他应用使用本系统的账号登录，启用 `auth-oauth-provider`，从 `kxed::plugins::auth::provider` 导入服务端类型。让用户用外部账号登录本系统见[第三方登录](OAUTH.md)。两处都叫 `OAuthProviderConfig`，导入时请区分模块。

## 接入授权服务器

1. 实现 [`OAuthSubjectSource`](../src/auth/provider/subject.rs)，把授权请求接到业务账号与登录页。注册 `OAuthProviderPlugin::new(source)`。需要限流时注册 [SecurityPlugin](HTTP-SECURITY.md)，需要后台投递登出消息时注册 [HttpClientPlugin](HTTP-CLIENT.md)。
2. 设置 `oauth_provider.toml` 的 `enabled = true`、公开 `issuer`、[签名密钥](#签名密钥)和允许访问的[客户端](#登记与管理客户端)。未启用时不挂路由、不启动清理或投递任务。调用 `ctx.oauth_provider()?` 需要导入 `AppCtxOAuthProvider`，服务缺失返回 500 `state_not_registered`。
3. 多实例使用[共享存储](#存储和部署)，统一 `app.key`、签名密钥集和公开地址。先执行应用的 `config check`，再核对发现文档的 `issuer`、实际授权地址和 JWKS 中的 `kid`。
4. 先用客户端凭据验证一个受保护接口，再走一次浏览器授权。未携带令牌应被拒绝，缺少指定权限也应被拒绝。照[可运行的授权服务器示例](../../../examples/oauth-provider/README.md)操作。示例的演示 Cookie、请求头和临时密钥仅用于本机验证。

### 宿主账号与重新登录

| `OAuthSubjectSource` 方法 | 业务实现 |
| --- | --- |
| `resolve_session` | 未登录返回 `None`。已登录返回 `AuthenticatedSubject`，填入真实登录时间 `auth_time`、认证方法 `amr`，需要时附带会话 `sid`、租户和认证级别 `acr` |
| `login_redirect_url` | 把授权请求的回跳路径编码后传给登录页。收到 `force_login` 时要求重新验证身份 |
| `load_subject_claims` | 按客户端和已授予的 scope 返回声明。账号停用或不存在返回 `None`。额外声明由宿主筛选 |
| `load_revocation_statuses` | 默认逐个查询主体是否活跃。要提供批量查询、全端撤销时间和应用角色时覆写 |
| `end_local_session` | 终止本地会话，把清除 Cookie 等响应头放入 `LogoutOutcome` |

`prompt=login` 或登录时间超过 `max_age` 时，授权服务器会要求重新登录。宿主成功完成验证并回到授权入口时，用 `with_reauthenticated(true)` **仅标记本次回跳**。切换租户或轮换会话后，宿主需让新会话能消费这次标记。遗漏会反复跳回登录页。仍处于 `requires_reauth` 的账户不能用此标记跳过必选验证。

`prompt=none` 要求静默处理。需要交互时返回 `login_required` 或 `consent_required`。不能与 `login`、`consent` 合用。强制展示同意页用 `prompt=consent`。自定义同意、登出确认和错误页面时，用 `with_page_renderer` 注入 `OAuthPageRenderer`，保留表单中的防伪令牌和操作字段。

## 协议端点

默认前缀 `path_prefix = "/oauth2"`。更改前缀只影响下表中以 `/oauth2` 开头的路径。浏览器交互页面保留会话提取。其他协议路径按精确路径交给 Provider 自验凭据，避免宿主提前处理客户端的 Basic 或 Bearer 头。

| 方法与路径 | 输入、结果与失败处理 |
| --- | --- |
| `GET /.well-known/openid-configuration`、`GET /.well-known/oauth-authorization-server` | 发现授权地址、支持的模式和签名算法 |
| `GET /.well-known/jwks.json` | 读取当前与轮换期公钥 |
| `GET /.well-known/oauth-protected-resource` | 设置 `protected_resource.enabled = true` 且填入 `protected_resource.resource` 后挂载 |
| `GET /oauth2/authorize` | 必须使用 `response_type=code` 和 PKCE S256。回调地址与登记值精确匹配，未知客户端或地址不匹配时直接报错，不跳转 |
| `POST /oauth2/consent` | 提交 `csrf_token` 和决定。批准后回跳并携带授权码，拒绝时带 `access_denied` |
| `POST /oauth2/token` | 表单提交授权码与 verifier、刷新令牌、客户端凭据或设备码。拒绝密码模式 |
| `POST /oauth2/introspect` | 机密客户端查询令牌的 `active` 状态，支持 JWT、不透明令牌与刷新令牌 |
| `POST /oauth2/revoke` | 撤销访问令牌。撤销刷新令牌影响同一令牌族。未知或已撤销令牌也返回成功 |
| `POST /oauth2/register` | JSON 动态注册，默认关闭。启用和限制方式见[客户端管理](#登记与管理客户端) |
| `GET` 或 `POST /oauth2/userinfo` | 携带具有 `openid` 权限的访问令牌，按权限返回用户声明 |
| `POST /oauth2/device_authorization` | 返回 `device_code`、`user_code`、验证地址、有效期和轮询间隔 |
| `GET` 或 `POST /oauth2/device` | 浏览器中核对设备码并批准或拒绝 |
| `GET` 或 `POST /oauth2/logout` | 结束登录。无匹配当前会话的有效 `id_token_hint` 时需确认。登出回跳地址必须事先登记 |
| `POST /oauth2/revocation-status` | 机密客户端批量核对主体状态，见[登出与撤销](#登出与撤销) |

### 换码与续期

授权码只能消费一次。并发兑换或重复使用已消费的授权码会撤销该授权派生的令牌。刷新成功后客户端必须保存新刷新令牌，再次使用旧值会撤销整个令牌族。客户端应串行刷新，遇到 `invalid_grant` 重新发起授权。见[重放与并发兑换测试](../src/auth/provider/tests/oauth21.rs)。

要收到刷新令牌，授权码或设备码客户端必须允许 `refresh_token`，并获授 `offline_access`。客户端凭据模式使用机密客户端，不签发刷新令牌。需要 ID Token 的用户授权包含 `openid`。

设备端按返回的 `interval` 轮询令牌端点，使用 `grant_type=urn:ietf:params:oauth:grant-type:device_code`。收到 `authorization_pending` 继续等待，`slow_down` 延长间隔，`access_denied` 停止，`expired_token` 重新申请设备码。见[设备码测试](../src/auth/provider/tests/device.rs)。

## 配置与默认值

| `oauth_provider.toml` 字段 | 默认值 | 作用 |
| --- | --- | --- |
| `enabled`、`backend` | `false`、`memory` | 开关与存储方式 |
| `issuer`、`allow_insecure_http` | 空串、`false` | 启用时须提供绝对 URL。禁止尾斜杠、查询串与片段。默认使用 HTTPS，回环地址允许 HTTP |
| `access_token_format` | `jwt` | 可改为 `opaque`，允许客户端单独指定 |
| `code_lifetime` | `60s` | 授权码有效期，范围 `10s..=10m` |
| `access_token_lifetime`、`id_token_lifetime` | 各 `5m` | 访问令牌至少 `30s` |
| `refresh_token_lifetime` | `7d` | 刷新令牌有效期 |
| `device_code_lifetime`、`device_poll_interval` | `10m`、`5s` | 轮询间隔至少 `1s` |
| `logout_token_lifetime`、`clock_skew` | `2m`、`60s` | 登出令牌有效期与时间偏差 |
| `scopes_supported` | `openid`、`profile`、`email`、`phone`、`offline_access` | 发现文档公开的权限名。客户端还要配置可申请的范围 |

### 签名密钥

配置 `signing_key.algorithm` 选择 `RS256`（默认，RSA 至少 2048 位）或 `ES256`（P-256 PKCS#8）。`kid` 必须互不重复，省略时从公钥计算。通过 `private_key_pem` 或 `private_key_pem_b64` 二选一注入完整 PEM。后者是标准 Base64，编码输入最多 64 KiB。不要把密钥写入版本库。

轮换时把原密钥移到 `previous_signing_keys`。新令牌由当前密钥签名，旧密钥仍出现在验证集合和公开 JWKS 中。等旧令牌与验签端缓存过渡完成后再移除原密钥。使用 `with_signing_keys` 可以由应用提供整个密钥集。见[配置注入和轮换测试](../src/auth/provider/tests/signing_key_b64.rs)。

## 登记与管理客户端

| 入口 | 使用方式 |
| --- | --- |
| `oauth_provider.toml` 中的 `[[clients]]` | 启动时按 `client_id` 同步静态客户端。默认只允许授权码，响应类型为 `code`，允许的 scope 为 `openid`、`profile`、`email`。登记实际使用的 `redirect_uris`、`post_logout_redirect_uris` 和 `audiences` |
| `dynamic_registration` | 默认关闭。启用前设置 `initial_access_token` 和允许的 `allowed_scopes`、`allowed_grant_types`。默认授权模式为授权码和刷新令牌 |
| `OAuthProviderService` | 宿主管理界面先做权限校验，再用 `create_client`、`update_client`、`list_clients`、`get_client`、`set_client_active`、`delete_client`。可限制 `allowed_claims` 与 `allowed_app_roles` |

静态客户端直接配置的 `client_secret` 优先于 `client_secret_env`。只给出环境变量名而变量缺失或为空时，该客户端被标记为停用。两项都未设置才是公开客户端。回调地址不能使用通配符、相对路径或片段。

对机密客户端调用 `rotate_client_secret(client_id, grace_period_secs)` 时，新密钥只返回一次。宽限期为零立即撤销原密钥，否则只缩短其剩余有效期。可用 `revoke_client_secret` 单独撤销。静态配置会在下次启动时写回存储，变更前先确定由配置还是管理界面维护该客户端。

客户端缓存位于当前进程，有效期 2 秒。管理写入后更新本地缓存。其他实例可调用 `reload_client` 按 ID 重新读取，或 `invalidate_client_cache` 清空本进程缓存。`list_clients` 直接查存储。`active_redirect_origins` 返回活跃客户端回调与登出地址的来源，可用于动态设置 CSP。见[客户端生命周期测试](../src/auth/provider/tests/client_console.rs)。

## 登出与撤销

用 `list_client_tokens`、`list_client_consents` 核对影响范围。撤销单个令牌用 `revoke_token_by_hash`，撤销主体授权用 `revoke_client_subject_grants`，撤销整个客户端用 `revoke_all_client_grants`。需要同时禁止新授权时停用客户端。

配置 `backchannel_logout_uri` 后，用 `dispatch_backchannel_logout` 通知关联客户端，`dispatch_backchannel_logout_to_client` 指定一个客户端，`broadcast_backchannel_logout` 通知所有配置此地址的活跃客户端。按会话下线时传入 `sid`。

入队成功不代表下游收到登出。后台每 2 秒处理最多 32 条到期任务。缺少 HTTP 客户端时本轮发送 0 条。失败后依次等待 5 秒、30 秒、2 分钟、10 分钟，第 5 次失败后标记 `Failed`，并调用 `with_backchannel_failure_hook` 注册的告警钩子。

下游还可以用机密客户端 Basic 凭据调用 `POST /oauth2/revocation-status`，发送 JSON `{"subs":["42","98"]}`。每批最多 100 项，先检查数量，再去空和去重。响应的 `statuses` 按主体索引。宿主漏回的主体按非活跃处理。存在 `sso_revoked_before` 时，建立时间不晚于该值的会话失效。

用 `revocation_status_path` 或 `with_revocation_status_path` 可额外挂载查询路径，原地址仍可用。见[重认证、撤销查询和告警测试](../src/auth/provider/tests/revocation_and_reauth.rs)。

## 资源端验签

创建 `OAuthResourceConfig::new(issuer, audience)`，用 `with_required_scopes` 指定必须全部具备的权限。挂载 `OAuthResourceLayer` 后，handler 用 `OAuthBearer` 提取已验证的 `VerifiedAccessToken`。无效令牌返回 401，缺少权限返回 403。用 `with_resource_metadata_url` 指向受保护资源元数据。

| `OAuthResourceVerifier` 构造方法 | JWT | 不透明访问令牌 |
| --- | --- | --- |
| `from_service` | 本地验签。携带 `jti` 且查到记录时还检查撤销状态，带 `client_id` 时检查客户端是否有效 | 默认可查本地令牌存储，可关闭 `allow_opaque_store_lookup` |
| `with_local_keys` | 仅凭公钥验证，无法得知即时撤销 | 不支持 |
| `with_remote_jwks` | 用 `with_jwks_uri` 指定公钥地址，配合 `JwksCache` 和 HTTP 客户端验签 | 不支持 |

远程 JWKS 只提供公钥，不会自动调用内省端点。跨进程需要实时撤销判断时，由业务显式访问内省接口。见[资源验证器](../src/auth/provider/resource/mod.rs)与[资源端测试](../src/auth/provider/tests/resource.rs)。

## 存储和部署

| `backend` | 需要的插件 | 注意事项 |
| --- | --- | --- |
| `memory` | 无 | 状态仅在本进程，重启后丢失。集群预检按认证数据处理 |
| `database` 或 `sql` | [SeaOrmPlugin](SEAORM.md) 与对应驱动 | 启动时检查并创建所需表；使用内存 SQLite 时在多进程预检中按 `auth` 本地存储拦截。用 `with_table_prefix` 或 `with_tables` 指定物理表名 |
| `redis` 或 `valkey` | [RedisPlugin](REDIS.md) | 统一支持单机、主备、Sentinel 和 Cluster。用 `redis_key_prefix` 指定命名空间（未指定时按应用标识派生），键按客户端 `{client:<id>}`、主体 `{sub:<sub>}` 及各类令牌/授权码/设备码/登出标识细粒度分片，批量查询按 Cluster 槽位分组并发，条件替换走 `LuaScript` |

注入 `with_store` 时使用自定义 `OAuthProviderStore`。无论选择哪种存储，多节点表单还依赖相同的 `app.key` 派生防伪密钥。缺少共享密钥时，同意页在一个实例生成、提交到另一个实例可能失败。审计事件用 `with_audit_sink` 接收。独立挂载 `oauth_provider_router` 时，宿主还要负责静态客户端同步、登出投递和过期记录清理。

登出投递和过期记录清理由 `oauth-provider-logout-relay` 与 `oauth-provider-cleanup` 两个后台循环完成。它们只在 `worker` 或 `all` 角色运行，响应 `/drain/tasks` 排空，`web` 进程不启动。清理任务删除过期的授权记录，以及送达或最终失败满 7 天的登出投递，待投递的不删。Redis 后端改用键过期时间，登出投递记录在最后一次写入一天后消失。

拆分进程角色时，生产环境至少要有一个 `worker` 进程，见[四种进程拓扑组合与切换](../../../docs/how-to/SCALING.md#四种进程拓扑组合与切换)。没有 `worker` 代跑时，`web` 进程会按清理周期检查登出投递和过期记录。积压超过宽限时间后（宽限时间不短于一个清理周期），它向 `kxed::oauth_provider` 记一条 `warn`（`oauth_provider background work is overdue and this process does not run it`，带 `role`、`overdue`、`suppressed`），每小时最多一条。
