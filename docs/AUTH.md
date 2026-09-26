# 认证合同

`kxed-plugin-auth` 统一拥有请求身份、服务端认证记录和密码验证。`kxed-plugin-session` 拥有 cookie 与通用 session 数据。Fly 组合登录、第二因素、账户和租户流程，通过 Auth 完成登录态管理。业务 service 拥有用户、密码哈希、成员关系、权限和安全戳。

接入步骤见 [Auth README](../plugins/auth/README.md)，Fly 账户流程见 [Fly](FLY.md#账户与会话)。

## 身份方式

| 方式 | 客户端凭据 | 服务端依据 | 登出与撤销 |
| --- | --- | --- | --- |
| token | `Authorization: Bearer kxt1_...` | 每次查询 AuthStore，比较 SHA-256 摘要并调用 validator | 删除认证记录；后续请求立即拒绝 |
| session | HttpOnly cookie | SessionStore 中的认证 ID、AuthStore 中的认证记录与 validator | 先撤销认证记录，再清空 cookie session |
| JWT | `Authorization: Bearer ...` | 启动期编译的签名、issuer、audience、有效期与 claim 规则 | 无服务端撤销；依赖 JWT 到期或外部发行方策略 |

JWT 默认关闭。框架不维护 JWT 黑名单，不把清除客户端 JWT 描述成服务端撤销。业务登录态使用 token 或 session。JWT 身份没有认证记录，`Identity::expires_at()` 是 `exp` 加 `clock_skew_secs`，即 HTTP 校验不再接受这张 JWT 的时刻；没有 `exp` 的 JWT 身份不带到期时间。

AuthPlugin 签发与验证的 token、session 和 JWT 身份都属于 guard `user`（`AUTH_GUARD`），`Identity::guard()` 返回该名字。

`AuthPlugin::with_store` 接受 `Arc<dyn AuthStore>`。`with_sessions()` 启用 cookie 登录，并要求 `SessionCapability`。`with_validator` 注入账户有效性检查。`AuthSessions` 由 plugin 发布到 `AppState`；独立 service 可以通过 `AuthSessions::new` 创建只使用 token 的实例。

## 签发与使用

`AuthPrincipal` 包含 subject、可选 tenant 和安全戳。签发前由业务验证密码、TOTP、账户状态与租户资格。携带安全戳的 principal 必须配置 validator；缺少 validator 时拒绝签发和认证。`AuthSessionValidator::valid` 每次查询当前账户状态，不能使用长期缓存绕过撤销。

`issue_token(principal, options)` 返回 `IssuedToken`，含认证记录摘要和原文 `SecretString`。token 使用随机 128-bit 记录 ID 与 256-bit secret，数据库只保存完整 token 的 SHA-256 摘要。原文不能从存储恢复，不进入 Debug、日志或 URL。

`login(session, principal, options)` 验证 principal，撤销旧认证记录，清空 session 并轮换 cookie ID。cookie 数据先持久化，认证记录确认写入后才开放身份。写入失败时清空新 cookie；存储故障不能降级成匿名签发或 JWT。

`LoginOptions` 提供 device、abilities、有效期、闲置超时与登录策略。device 最多 128 bytes，abilities 最多 64 条，每条最多 128 bytes，拒绝重复或空值。默认 abilities 为空，`allows(identity, ability)` 只有显式能力或 `*` 才返回 true。abilities 是 token 的授权上限，不能替代业务行级、租户和操作权限。

| 登录策略 | 同一 subject 下的行为 |
| --- | --- |
| `Concurrent` | 保留已有记录，超过容量时拒绝 |
| `ReplaceDevice` | 原子撤销同 device 的 token 和 session，再创建新记录 |
| `ReplaceAll` | 原子撤销该账户所有 token 和 session，再创建新记录 |

device 是应用提供的管理标签，不是可信设备指纹。设备标签逐字节匹配，大小写与尾部空格都参与区分。一个账户跨租户的记录共享 subject 容量与全端撤销范围。多个账户域需要不同 namespace，或使用域内唯一 subject。

## 撤销与活动

| API | 行为 |
| --- | --- |
| `sessions(subject)` | 列出尚未过期的记录摘要，不含 token 摘要、cookie ID 或安全戳 |
| `session(id)` | 重新验证认证记录、账户和 cookie，返回可用记录摘要 |
| `revoke_current(identity)` | 撤销当前认证记录 |
| `revoke(subject, RevokeScope::Session(id))` | 撤销该账户指定记录，不能删除其他 subject 的记录 |
| `RevokeScope::Device(device)` | 撤销账户指定设备的记录 |
| `RevokeScope::Except(id)` | 保留指定记录，撤销其他记录 |
| `RevokeScope::All` | 全端下线，包括所有 token 和 session |
| `logout(session)` | 撤销当前 cookie 关联的认证记录并 flush session |
| `change_session_tenant(session, tenant)` | 用新租户重新验证 principal，轮换 cookie，由 `AuthStore::replace` 把旧记录原子换成新记录，保留原绝对到期时间；旧记录已被并发撤销时不签发新记录，清空 cookie session 并返回 `Unauthorized` |
| `validate_identity(identity)` | 为长连接重新验证身份，不延长闲置期限 |
| `record_activity(identity)` | 重新验证并记录客户端活动 |

这些管理 API 供可信服务端代码使用，不自动暴露 HTTP 路由。管理其他 subject 或设备前由业务检查权限。请求身份不能从表单中的 subject、tenant 或 session ID 构造。

认证记录与 cookie 数据分开保存。并发请求即使在登出之后把旧 cookie 数据写回，也不能重建已经删除的认证记录。活动续期只更新现存且未过期的记录，不执行 upsert。退出结果成功返回之前必须完成存储撤销；存储故障返回错误。

HTTP 每次认证刷新活动时间；活动时间精确到秒，同一秒内的重复认证只读不写存储。Livecell WebSocket 在接入、命令、推送和保活时复查；只有客户端命令记录活动，服务端推送和内部保活不延长闲置期限。其他 WebSocket 或业务协议应在操作前调用 `validate_identity` 或 `record_activity`。这两个方法对带认证记录的身份复查记录，对没有认证记录的身份只在带到期时间且尚未到期时返回 `true`；Livecell 同样在每次复查时拒绝已到期的 JWT 身份并关闭连接。cookie 本身的 SessionStore expiry 仍是独立上限。

撤销保证下一次认证检查拒绝，不能撤回已经进入业务 service 的操作。密码或 TOTP 变更应在业务事务中同时更新安全戳，再撤销该 subject 的认证记录；即使撤销清理暂时失败，旧安全戳也必须使验证失败。应用需要同步各实例时钟，有效期比较使用 UTC Unix seconds。

## 存储与生命周期

`MemoryAuthStore::new(capacity)` 提供有界进程内存储，重启丢失记录。`SqlAuthStore` 通过 SeaORM 支持 SQLite、PostgreSQL、MySQL，分别启用 `storage-sqlite`、`storage-postgres`、`storage-mysql`。facade 对应 `auth-sqlite`、`auth-postgres`、`auth-mysql`；`auth-session` 开启 cookie 接入。

数据源由调用方选择，Auth 不读取进程数量或 Fabric。多实例需连接同一共享数据库和 namespace；cookie session 还需要共享 SessionStore。SQLite 文件只适用于能可靠访问同一个数据库文件的部署，不能用各实例独立文件声称共享撤销；多个进程共用一个文件时设置 `database.sqlite_journal_mode = "wal"`，默认的 rollback journal 下一个停在读事务里的进程会让其他进程的写入持续 BUSY。

`SqlAuthStore::migrate(&database)` 幂等创建 `kxed_auth_accounts` 与 `kxed_auth_sessions`。`SqlAuthStore::new(database, namespace)` 使用已迁移的连接，namespace 为 1..=64 bytes 的字母、数字、`.`、`_`、`-`。SQL 条件总是包含 namespace。数据库连接由调用方管理，AuthPlugin 不关闭共享连接。

SQL 的账户行按 subject 摘要索引。签发、设备替换、容量判断、换租户替换和撤销在同一账户行锁下执行，防止跨实例超额签发或部分替换。后台清理先按摘要顺序锁住本批记录所属的账户行再删除，与登录保持相同的加锁顺序。`expires_at` 列保存绝对到期与闲置到期中较早者，写入和续期时维护，清理沿 `(namespace, expires_at)` 索引范围扫描，不遍历仍有效的记录；绝对到期以记录 body 为准。旧版本写入的记录该列为绝对到期，其中闲置过期的记录在绝对到期后清理。MySQL 写事务使用 READ COMMITTED，不同 subject 的并发登录不会因间隙锁互相死锁；SQLite 写事务以 IMMEDIATE 开始。账户行保留作为串行化依据；账户永久删除且所有访问停止后，应用可以在自己的删除事务中清理相应锚点。存储自定义实现必须保持相同原子性。

AuthPlugin 启动检查存储可用性。plugin 所有的后台任务按配置分批删除过期认证记录，失败将 readiness 设为 NotReady，恢复后设为 Ready。shutdown 和启动回滚取消该任务。清理不影响到期即时拒绝。数据库连接、validator 与存储错误对外统一为稳定类别，不回显原始连接字符串。

## 配置

配置 namespace 为 `auth`，来源优先级与其他 typed ConfigSection 一致。以下字段位于 `auth.stateful`，环境变量使用 `KXED__AUTH__STATEFUL__字段名大写`。

| 字段 | 默认值 | 范围与用途 |
| --- | ---: | --- |
| `token_lifetime_seconds` | 2592000 | 1..=31536000，token 默认及单次签发最大有效期 |
| `session_lifetime_seconds` | 86400 | 1..=31536000，session 默认及单次签发最大有效期 |
| `session_idle_seconds` | 1800 | 0..=session 有效期，0 关闭闲置限制；token 默认无闲置限制 |
| `max_sessions_per_subject` | 64 | 1..=1024，token 与 session 合计 |
| `operation_timeout_seconds` | 5 | 1..=60，单次 AuthStore、账户 validator 或 cookie 有效性复查的调用期限 |
| `cleanup_interval_seconds` | 300 | 1..=3600，后台清理间隔 |
| `cleanup_batch_size` | 1000 | 1..=10000，每轮最多删除记录数 |

签发 options 可以缩短有效期，闲置超时不得大于本次有效期。密码验证、JWT 和路径策略配置见 [Auth README](../plugins/auth/README.md)。cookie 属性、存储和 expiry 见 [Session README](../plugins/session/README.md)。

## 应用责任

cookie 登录要求 `HttpOnly` 和 path `/`，生产环境启用 `Secure`。使用 cookie 的修改操作必须有 CSRF 验证；AuthSessions 只提供身份 API，不从任意自定义路由推断 CSRF 策略。Fly 原生账户表单与 Livecell 协议各自验证 CSRF。凭据验证、来源及账户限流、持久化 TOTP 与恢复码原子消费由业务和入口安全层负责。

设计参考经 Context7 核对：[Sa-Token 会话模型](https://github.com/dromara/sa-token/blob/dev/sa-token-doc/fun/session-model.md)、[Laravel authentication](https://laravel.com/docs/13.x/authentication)、[Sanctum](https://laravel.com/docs/13.x/sanctum)。采用服务端会话管理、明确失效和摘要 token 的机制，不承诺其他框架 API 兼容。
