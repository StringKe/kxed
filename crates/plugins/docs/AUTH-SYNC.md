# 跨应用授权同步

[官方插件](README.md)

总台（Hub）维护授权数据，子站（Spoke）通过 [Mesh](MESH.md) 登记本应用的动作与角色，再把授权快照应用到本地 [Cedar](AUTHZ.md)。注册成功、权限已同步、用户已登录是三个不同的检查结果。

## 设置总台和子站

两端都启用 `auth-sync`，注册 `MeshPlugin` 和 `AuthPlugin`。设置不同的 `app.slug`。确保 `mesh.enabled = true`、双方信任对应密钥和应用标识，接听端配置 `mesh.bind`，至少一端配置拨号地址。先用 `ctx.mesh().instances()` 确认目标在线。

| `auth.toml` 的 `[sync]` 字段 | 默认值 | 行为 |
| --- | --- | --- |
| `mode` | `"standalone"` | `"hub"` 发布快照，`"spoke"` 拉取快照，单机默认不启动同步 |
| `hub_peer` | 未指定时用 `"hub"` | 子站实际连接的总台应用标识，也是可发送失效通知的唯一对端 |
| `reconcile_interval_secs` | 30 | 子站定期核对和重试的周期。运行时最短 1 秒 |
| `require_manifest_registered` | `false` | 开启后，子站在清单得到总台接受前保持未就绪。此项不检查每一条策略是否生效 |

### 总台

1. 设置 `mode = "hub"`，在 `AuthPlugin` 上用 `with_sync_allowed_peers` 限定允许调用的子站。显式传空列表会拒绝所有对端。该限制同时作用于注册清单、查询状态、拉取快照和个人访问令牌验签。
2. 按需调用 `with_app_role_manifest_materialization()`，自动创建 `App` 和 `AppRole` 实体。要接入业务存储逻辑时，用 `with_manifest_materializer` 指定实现。
3. 通过 `AuthSyncHub::manifest_status` 查询持久化摘要。自建注册流程用 `register_manifest_persisted`，成功后更新本地缓存并调用 `on_manifest_updated` 注册的观察者。`register_manifest` 只写内存。
4. 变更生效后，用 `build_invalidation` 与 `broadcast_invalidation` 并发通知全部在线子站的健康副本拉取。广播经 `broadcast_all` 发送，跳过本机 `app.slug` 与正在排水的实例。返回的 `AuthzInvalidationReport` 包含总实例数、已送达数、跳过的排水实例数和失败清单 `AuthzInvalidationFailure`。离线子站靠周期核对恢复。需要恢复总台的清单缓存时用 `load_persisted_manifests`，要重新生成实体时用 `materialize_persisted_manifests`。

### 子站

设置 `mode = "spoke"`，用 `with_sync_manifest` 传入 `AppAuthzManifest`。`app_slug` 要与发起连接的 `app.slug` 一致。未显式传入清单时，插件从已登记的 schema 组合动作，使用固定名称 `spoke`，不会自动代入业务应用名。

| 清单内容 | 填写方式 |
| --- | --- |
| `app_slug`、`build_version` | 标识发布清单的应用和版本 |
| `schema_fragment`、`action_ids` | 子站支持的实体、动作和动作 ID |
| `display_name`、`admin_url` | 可选的应用名称与后台地址。要出现在切换器中还需[发布应用入口](LIVECELL-HOST.md#应用切换器和启动器) |
| `role_templates` | 用 `RoleTemplateManifest` 描述角色键、显示名、动作、继承、改名和可选的作用域模板 |

子站激活后会尝试注册和拉取。需要主动核对时调用 `ensure_manifest_registered_via_mesh`。它会串行合并并发注册，已登记到当前总台则返回 `Ok(None)`。调用 `sync_once_via_mesh` 可主动拉取一次，返回值表示是否应用了新版本或新权威来源。

## 按站点分配权限

例如为多个站点分配读写和只读两种职责。只需上报两个角色模板，把站点类型写到 `scope_type`，把带主体与资源占位符的 Cedar 策略写到 `policy_template`。

1. 内置处理器按 `<app_slug>:<role_key>` 创建角色与策略模板。已停用角色保持停用。新清单缺少的原活跃角色标为 `deprecated`，保留关联关系。默认保留已有应用的 `allowed_methods` 属性。
2. 总台为每个主体与站点创建 [`StoredTemplateLink`](AUTHZ.md#同一人在不同站点有不同权限)。注册角色模板本身不授予站点权限。
3. 快照按调用方的应用标识过滤其他应用专属的模板与关联。未指定 `app_slug` 的公共模板仍可下发。验证时同时检查一条允许和一条拒绝的记录。

见[按站点授权和撤销测试](../src/auth/engine/tests/multi_site_manifest/template_links.rs)与[内置处理器](../src/auth/sync/materialize.rs)。

## 大清单与滚动更新

流式上传的单份清单按 JSON 字节数计，最多 8 MiB。「auth.sync.register_manifest」 与 「auth.sync.pull_delta」 都会把内容拆成多帧，接收端先核对总长度。每帧仍受 `mesh.max_frame_bytes` 约束，每次流式操作受 `mesh.default_call_timeout` 约束。清单的 8 MiB 上限不套用到授权快照。

Hub 将清单正文放在专用存储。SQL 使用 `kxed_auth_manifests`，正文不进入实体表或快照。清单回执中的 `manifest_digest` 是已接收内容的 SHA-256 摘要。大快照实际授权见[跨帧快照测试](../../kxed/tests/mesh/auth_sync_snapshot.rs)。

先区分授权快照和清单注册这两个协议，再决定升级顺序。

| 协议 | 两端版本要求 |
| --- | --- |
| 「auth.sync.pull_delta」授权快照 | [总台](../src/auth/sync/hub_mesh.rs)只注册流式方法，[子站](../src/auth/sync/spoke_mesh.rs)按流式协议接收快照。任何一端仍使用旧的单帧快照协议时，双方需要同步升级 |
| 「auth.sync.register_manifest」清单注册 | **双方都已支持流式快照时**，可以滚动切换清单注册协议。建议先升级总台，再升级子站，最后启用大清单和站点模板 |

新总台同时接受同名的单帧清单注册。新子站仅在对端不支持流式注册方法时回退到单帧。旧格式受单帧大小限制，不发送 `scope_type` 与 `policy_template`。超时、摘要不匹配和拒绝访问不会触发这种回退。见[清单注册混合版本测试](../src/auth/engine/tests/multi_site_manifest/rolling_compat.rs)。

## 更换总台或重建数据库

总台把 `authority_id` 保存在存储里。重启并复用同一存储时标识不变。子站按 `(authority_id, revision)` 比较来源和版本，不能单独比较版本号。

| 观察 | 子站行为 |
| --- | --- |
| 标识相同，版本未增加 | 保留原快照，避免旧版本覆盖 |
| 已有镜像首次得到标识 | 补记标识，不因标识原先为空而清空镜像 |
| 标识改变，即使版本相同 | 拉取完整快照再替换本地镜像。旧清单确认失效后，自动向新总台重新注册并检查新生成的数据 |
| 发现新来源却未收到全量快照 | 用 `since_revision = 0` 重拉。仍非全量时本轮失败 |

全量同步会替换镜像的实体、关系、存储策略和模板链接。子站通过配置和代码登记的本地基础策略仍参与编译。两端策略 `@id` 冲突时修正重复声明，再检查下一次刷新。见[总台切换与并发读取测试](../src/auth/engine/tests/sync_authority/)和[策略合并测试](../src/auth/engine/tests/sync_base_policy.rs)。

## 向总台核验个人访问令牌

总台用默认 guard 的 `AuthSessions` 处理 「auth.sync.verify_pat」。独立 [PAT guard](AUTH.md#个人访问令牌) 用 `with_pat_verifier` 绑定对应的 `AuthSessionsPatVerifier`，也可以实现 `HubPatVerifier`。需要额外检查在职状态时用 `with_subject_active_check`。

1. 子站用 `parse_bearer_header` 区分无 Bearer 和显式提供了错误凭据。只有返回 `None` 时才考虑其他认证方式。
2. 用 `AuthSyncSpoke::verify_pat` 取回主体、凭据 ID、guard、租户、能力与到期时间。要先检查一项产品权限，用 `verify_pat_with_ability`。
3. 调用 `VerifyPatResponse::to_auth_context` 保留受限令牌标记和租户。用 `TokenAbilityMap::grant_one` 或 `grant` 把业务权限映射到 Cedar 动作，再用 `with_token_ability_map` 注册。仍须执行普通的资源授权。

`has_ability` 对非空请求接受 `"*"`。映射表默认不展开通配符，需要时显式配置 `with_wildcard(true)`。无效凭据返回 401，权限不足或对端被拒返回 403，验证器缺失、依赖故障或网络失败返回 503。见[远程验签与对端限制测试](../src/auth/engine/tests/pat_sync.rs)。

## 排查同步失败

1. 查 `manifest_status()` 的 `local_digest`、`accepted_digest`、`registered`、`consecutive_failures` 和 `last_error`。检查对端身份、方法权限与清单中的应用名。
2. 调用 `query_hub_manifest_status_via_mesh()`，按 `authority_id`、`build_version`、`digest` 核对总台已保存的内容。检查清单和快照的大小与传输预算。
3. 若登记正常但权限错误，继续核对策略版本、主体关系与具体站点绑定。周期核对或注册连续失败两次后，日志目标 `kxed::auth::sync` 记录警告，恢复后记录一次成功信息。
