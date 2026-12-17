# 大规模多站点授权清单设计

> **实现状态（2026-12-18）**：本文推荐的**阶段一（流式注册 + 独立清单表 + 摘要确认与可选就绪门控）**与**阶段二（B1 职责模板与站点作用域解耦：Cedar Policy Template 与 Template-Linked Policies 全栈支持）**均已落地。

单个 Spoke 应用需要管理上千个站点时，按「每站点一个 `AppRole` 模板」上报 `AppAuthzManifest` 会同时撞上 Mesh 单帧上限、SQL 存储列宽与全量同步膨胀。本文记录设计背景、两条演进路线对比与落地方案。

## 1. 现状与瓶颈

按当前实现（[Spoke 同步](../../crates/plugins/src/auth/sync/spoke_mesh.rs)、[Hub 同步](../../crates/plugins/src/auth/sync/hub.rs)、[SQL 建表](../../crates/plugins/src/auth/engine/store_sql/schema.rs) 与 [插件装配](../../crates/plugins/src/auth/plugin/authz_setup.rs)），每站注册一个 `RoleTemplateManifest` 在 1000 站点规模下存在四处硬约束：

| 环节 | 当前实现 | 1000 站点下的具体表现 |
| --- | --- | --- |
| 清单注册帧 | `register_manifest_via_mesh` 走单帧 `MeshClient::call`，受 `DEFAULT_MAX_FRAME_BYTES`（64 KiB）约束 | 仅角色键与动作列表的 JSON 即超过 69 KiB；每站 3 至 5 个岗位时达 200 至 500 KiB，注册必然失败（相比之下 `pull_delta` 已走 `wire.rs` 流式分块） |
| Hub 清单落库 | `register_manifest_persisted` 将整份清单写入 `kxed_auth_entities.metadata_json`（类型 `TEXT`） | MySQL / TiDB 的 `TEXT` 上限为 65,535 字节，超限直接写入失败；PostgreSQL / SQLite 虽无 64 KiB 截断，但单行超大文本与求值实体混表 |
| 快照与物化膨胀 | `AppAuthzManifest` 存在 `kxed_auth_entities` 表内；`AppRoleManifestMaterializer` 逐条物化为 `AppRole` 实体 | Hub 全量 `export_delta(0)` 会把全部应用的清单广播给每一个 Spoke；1000 站点 × $k$ 岗位产生 $1000k$ 条 `AppRole` 实体，全表加载与单批物化事务随站点数 $O(S)$ 线性膨胀 |
| 启动注册静默降级 | `spawn_sync_reconcile` 在后台循环重试注册，失败仅记 `debug` 日志 | 注册因超帧或落库失败时，服务仍标记就绪且无告警；Spoke 无法查询 Hub 是否已接受当前清单版本 |

## 2. 两条演进路线对比

### 路线 A：原生大清单（流式传输 + 独立大表 + 确认闭环）

保持「应用可在清单里上报大体积模板」的能力，对传输、存储与启动状态做基础设施升级：

1. **流式注册**：复用 `wire.rs` 的「总字节长度前缀 + `MeshStream::max_item_bytes` 分块」协议，将 `MESH_METHOD_REGISTER_MANIFEST` 清单注册 RPC 改为流式传输，彻底消除 64 KiB 单帧限制。
2. **清单分表与大列宽**：在 Hub 侧将 `AppAuthzManifest` 从 `kxed_auth_entities` 拆出，独立落表 `kxed_auth_manifests(app_slug, build_version, digest, manifest_json, revision, updated_at)`；MySQL / TiDB 使用 `MEDIUMTEXT`（上限 16 MiB），PostgreSQL / SQLite 使用 `TEXT`。清单不再混入 `export_delta` 全量快照。
3. **版本确认与就绪门控**：Spoke 注册时携带清单内容摘要 `digest`（SHA-256）；Hub 在回执中返回已接受的 `(accepted, revision, authority_id, manifest_digest)` 并提供只读状态查询接口 `MESH_METHOD_MANIFEST_STATUS`；Spoke 暴露 `manifest_status()` / `query_hub_manifest_status_via_mesh()`、将连续失败升级为 `warn`，并支持可选 `[auth.sync]` `require_manifest_registered` 就绪门控（默认关闭，开启后未注册成功保持 `not_ready`）。

**局限**：单靠路线 A 无法消除数据模型的 $O(S)$ 膨胀。只要仍按「每站 N 个 `AppRole`」建角色，1000 站点仍会在 Hub 产生数千个 `AppRole` 实体与海量授权边；每次新增或下线站点都必须改动 Spoke 清单、重新注册并重放物化；Hub 管理台角色选择器在数千个角色下也难以运维。

### 路线 B：可扩展的站点授权模型（职责模板与站点作用域解耦）

将「做什么（动作模板）」与「在哪些站点上做（作用域实体或资源属性）」正交拆分，使 `AppAuthzManifest` 体积与站点数 $S$ 无关（$O(1)$）：

1. **恒定清单**：Spoke 仅在 `AppAuthzManifest` 中声明固定数量的岗位模板（如 `site_admin`、`site_editor`、`site_viewer`），不论站点数是 10 个还是 10,000 个，清单始终在数 KiB 以内。
2. **避免笛卡尔积权限泄漏**：若同一员工在站点 A 是 `site_admin`、在站点 B 是 `site_viewer`，不能写成「`principal in AppRole::"site_admin"` 且 `resource.site_id in principal.sites`」，否则该员工在站点 B 也会拿到管理权。必须将岗位与站点成对绑定，常见有两种 Cedar 建模方式：
   - **B1（Cedar Policy Template / 作用域策略链接）**：由 Spoke 提供静态策略模板（如 `permit(principal in ?principal, action in ActionGroup::"site_admin", resource is Site) when { resource.site_id == ?site_id };` 或 `resource in ?site`），Hub 为员工/用户组与站点创建轻量链接实例。TPE `plan_filter` 可直接把同一主体命中的多条链接折算为 `site_id IN (...)`，天然兼容 SQL 过滤与内存目录批量授权。
   - **B2（作用域实体 / 边绑定）**：站点本身由业务目录或 Hub 动态同步为 `Site` 实体（不进静态清单），授予关系以 `(principal, role_key, site_id)` 边或绑定实体表达。但 Cedar 策略若需通过边遍历三元关系，TPE 无法直接下推实体闭包，需要额外将「当前主体对某动作允许的 `site_id` 集合」投影到主体属性或动态策略，增加了引擎复杂度。

**局限**：纯路线 B 不修清单注册通道与静默失败问题。若其他大型应用（例如包含大量页面动作与权限分组的中台）清单体积本身逼近 64 KiB，或因网络/schema 问题注册失败，仍然会静默降级。

## 3. 四维量化对比

| 维度 | 路线 A（仅原生大清单） | 路线 B（仅作用域模型） | 推荐组合（B1 主模型 + 轻量 A 底座） |
| --- | --- | --- | --- |
| Hub 存储 | 独立 `kxed_auth_manifests` 表（MySQL `MEDIUMTEXT`），但 `kxed_auth_entities` 仍存 $O(S \times k)$ 条 `AppRole` | `AppAuthzManifest` 恒定数 KiB；仅存实际发生授权的 `(principal, role, site)` 链接，无空站冗余实体 | 清单独立落表不污染快照；实体表仅存真实授权绑定，与空闲站点数无关 |
| 同步帧大小 | 注册改流式支持 MB 级清单；但全量 `pull_delta` 仍携带数千条 `AppRole` 实体 | 注册恒定几 KiB；全量/增量 `pull_delta` 仅含实际已授权绑定，体积缩小 1 至 2 个数量级 | 注册与拉取统一流式分块（无 64 KiB 隐患），且业务载荷保持 $O(\text{活跃授权})$ |
| 撤权延迟 | 撤单个站点角色边走增量失效广播（毫秒级），但新增/下线站点需重发整份大清单并全量物化 | 撤单站授权仅删除对应绑定或链接并广播增量事件（毫秒级、单条载荷数百字节），加减站点零清单变更 | 撤单站毫秒级增量生效；无需因站点增删重启或重注册 Spoke |
| 存量 `AppRole` 迁移兼容 | 零改造，完全兼容现有每站 `AppRole` | 需多站点应用从每站 `AppRole` 迁到「职责模板 + 站点作用域」 | 小规模单站应用保持现有 `AppRole` 不动；多站点应用按双轨期迁移，旧每站 `AppRole` 经 `deprecated` 平滑退场 |

## 4. 推荐方案与落地节奏

推荐采用 **「B1（职责模板 + 站点作用域）作为多站点授权标准模型，叠加轻量 A 的三项公共底座加固」**，按两阶段实施：

### 阶段一：公共同步底座加固（所有 Hub / Spoke 应用直接受益）

1. **流式注册清单**：`MESH_METHOD_REGISTER_MANIFEST` 清单注册通道复用 `wire.rs` 流式分块协议，彻底移除清单注册的 64 KiB 单帧约束。
2. **清单与求值实体解耦**：Hub 新增独立清单存储（MySQL / TiDB `MEDIUMTEXT`，PostgreSQL / SQLite `TEXT`），`AppAuthzManifest` 不再写入 `kxed_auth_entities`，不再随 `export_delta` 广播到无关 Spoke。
3. **注册确认与失败显性化**：`AppAuthzManifest` 注册携带内容摘要 `digest`，Hub 返回 `RegisterManifestAck { accepted, revision, manifest_digest }`；Spoke 暴露 `manifest_status()` 查询接口，注册失败连续达到阈值升级为 `warn` 日志，并在 `[auth.sync]` 新增拟议开关 `require_manifest_registered`（开启后注册成功前服务不报告就绪）。

### 阶段二：多站点作用域授权模型（B1）

1. **清单声明作用域维度**：在 `RoleTemplateManifest` 增加可选作用域声明（如 `scope_type: Option<String>`，例如 `"Site"`），表示该岗位模板不是全局单例，而是按站点实例授予。
2. **Hub 作用域绑定与物化**：Hub 不再为每个站点预先物化静态 `AppRole`，而是按岗位模板 + 动态站点标识下发作用域授权绑定（优先基于 Cedar Policy Template / 作用域策略链接，避免单岗多站笛卡尔积权限泄漏）。
3. **TPE 与内存目录联动**：借助作用域规则，同一主体对某动作可访问的站点列表在 `plan_filter` 中直接折叠为 `id IN (...)` 或 `site_id IN (...)`，SQL 查询与内存目录批量授权共享同一套判定。
4. **存量平滑迁移**：
   - 未声明 `scope_type` 的应用继续走现有 `AppRole` 路径，零破坏。
   - 已有每站 `AppRole` 的多站点应用（如 `gw-game`）：第一步在 Hub 同步导入现有员工与站点的作用域绑定并开启双策略并存（保留旧 `AppRole` 策略与新作用域策略）；第二步切换 Spoke 清单为固定岗位模板（旧 `AppRole` 自动进入 `deprecated` 状态保留审计）；第三步验证线上无旧角色命中后清理旧每站策略。

## 5. 待确认事项

实施前需确认三项取舍：

1. 是否同意按「阶段一（底座 3 件套）+ 阶段二（B1 职责模板与站点作用域解耦）」推进。
2. 阶段二的作用域绑定底层选型：采用 **Cedar Policy Template 链接**（TPE 原生折叠为 `IN`、零笛卡尔积泄漏，需要 `EntityStore` / `StoreDelta` 支持 template-link 同步），还是采用 **作用域绑定表投影为每角色策略/属性**（不改动 `cedar-policy` 模板存储模型）。
3. 阶段一的 `[auth.sync]` 拟议开关 `require_manifest_registered` 默认值：默认关闭（仅升级 `warn` + 暴露状态查询，避免 Hub 晚启动时阻塞 Spoke 启动），由需要强门控的应用显式开启，是否符合预期。
