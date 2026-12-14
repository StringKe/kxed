# kxed 身份与授权整体重设计（Cedar 方案）

> [!NOTE]
> 本文是 kxed 身份认证、授权判定、数据过滤、跨实例分发与审计体系的整体重设计方案。设计以 Cedar（`cedar-policy`）为唯一进程内授权引擎，将原有分散的 7 个相关模块收敛为「**1 契约（`core::auth`）+ 1 插件（`plugins::auth`）**」，其余通用设施与调用方各归本位。高风险路径的原型实测（含依赖与编译增量、生成 SQL、SQLite 全量对拍与微秒级延迟基准）见 [Cedar 授权原型实测报告](AUTHZ-CEDAR-PROTOTYPE.md)。

## 1. 背景与目标

kxed 选定 Cedar（`cedar-policy = "4.15"`，启用 `tpe` 特性，当前原型验证版本 `4.15.0`）作为唯一的进程内授权引擎，并对全栈身份与授权相关模块做整体重设计，不再在现有结构上做局部补丁。

### 1.1 为什么选定 Cedar 作为唯一引擎

基于进程内嵌入、静态可校验、支持数据过滤、对 AI 编写业务代码友好四项标准，候选方案的筛选结论如下：

| 候选路线 | 结论 | 核心依据 |
| --- | --- | --- |
| **Cedar（`cedar-policy` 4.15）** | **选定** | 纯 Rust 进程内嵌入（`Send + Sync`，MSRV 1.89 兼容 kxed 1.98.1）；默认拒绝、`forbid` 优先；Schema 在加载期执行严格类型校验；返回命中策略 ID 诊断；支持类型感知部分求值（TPE）产出良类型残差，可翻译为 `sea_query::Condition` |
| Casbin（`casbin-rs`） | 淘汰 | 匹配式为字符串，运行期经 `rhai` 脚本求值，写错无法在编译期或启动期发现；`Enforcer` 非线程安全需加锁；无行级数据过滤能力 |
| Oso 开源库 | 淘汰 | 仓库已归档且停止维护 |
| OpenFGA / SpiceDB / Permify / Topaz / Keto | 淘汰 | 独立外部服务（引入额外运维面），且 `ListObjects` / `LookupResources` 只返回受上限约束的 ID 集合，无法生成与业务条件组合的 SQL `WHERE` |
| Rego（`regorus`）/ Biscuit | 淘汰 | `regorus` 部分求值未稳定；Biscuit 是授权令牌而非资源列举引擎 |
| 全自研授权引擎 | 淘汰 | 安全语义与表达力边界需长期自行维护，研发与验证范围过大 |

### 1.2 为什么必须整体重设计而非边角补丁

当前 kxed 的问题不是「缺少一个授权引擎」，而是概念分裂已经贯穿身份表达、权限判定、通配匹配、令牌收窄、账户角色存储与审计全链路：

- **同一件事有五种写法**：`core::access`、`plugins::authz`、`plugins::mesh::iam`、`livecell::fly::resource::access`、`livecell::fly::account` 各自维护一套规则，应用开发者（人或 AI）每次都要猜测入口。
- **规则无法下推到查询**：现有五处实现均只能对单条内存对象或请求路径做布尔判定，列表与导出被迫逐行检查或手写第二份 SQL 过滤条件，存在权限漂移与性能瓶颈。
- **认证与授权边界错位**：旧 `AuthPlugin` 越界托管了 `GuardAccessRegistry`、`ScopedAccess` 与独立的 `RequireRecentAuth` 旁路，导致 Token `abilities` 收窄在三处重复实现且语义互相冲突。
- **模块过度碎片化**：身份、授权、跨实例同步被拆成 `core::access`、`plugins::auth`、`plugins::authz`、`plugins::mesh::iam` 等多个顶层模块与配置段，数据模型重复且缺治理字段。

### 1.3 设计目标

1. **极简模块面**：核心身份与授权收敛为「1 契约（`core::auth`）+ 1 插件（`plugins::auth`）」，应用只需装配 1 个 `AuthPlugin`、写 1 段 `[auth]` 配置、导入 1 套 `kxed::auth`。
2. **早失败、默认拒绝**：实体、动作、资源由 Rust 类型声明并自动生成 Cedar Schema；策略在启动期完成严格校验；任何未声明动作的端点阻止启动；策略求值出错或残差无法翻译时一律 fail-closed（按拒绝处理）。
3. **单条与列表同源**：同一套 Cedar 策略既负责单条判定，也经 TPE 残差翻译为 `sea_query::Condition` 下推数据库查询，并通过同数据集对拍测试保证两边结果一致。
4. **可解释、可审查、全量审计**：每次判定输出命中策略 ID 与结构化原因（开发环境可显、生产仅落日志）；支持一条命令导出完整权限矩阵供仓库 diff；授权变更与全部授权决策默认 100% 全量记录双主体审计。

---

## 2. 现状全盘点与重复/冲突分析

对 kxed 仓库七个现状模块的代码盘点结果如下（`gw-*` 下游调用统计见第 8 节）。

### 2.1 七大现状模块职责与问题逐项盘点

#### 1. 旧 `plugins::auth`

- **核心位置**：`crates/plugins/src/auth/{plugin,guards,stateful,pat,scope,recent_auth,jwt,oauth,two_factor,accounts,account_api,layer,observer}`
- **实际职责**：HTTP `Authentication` 阶段解析 Bearer/PAT/JWT/Cookie 凭据、构建 `IdentitySet` 并发布 `IdentityRevalidation`；管理有状态会话签发/续期/撤销/模拟登录；提供硬编码密码账户表 `kxed_users`、OAuth/OIDC 与 TOTP 两步验证。
- **调用方**：旧 `plugins::authz`、`plugins::livecell`（`FlyAccountPlugin` 内部装配）、`runtime::procedure`（`ProcedureRecentAuth`）、`plugins::templates`；`gw-*` 应用无直接 Rust 调用，仅在 `config/auth.toml` 配置 2 行路径策略。
- **重复与冲突**：
  - 越界承担授权职责：`AuthGuard::with_access` 收集 `GuardAccess` 并经 `ScopedAccess` 包装后发布 `GuardAccessRegistry`，将授权数据注册强耦合到认证插件。
  - `ScopedAccess::narrow` 仅支持 `*` 与 `.*` 通配，遇到 `mesh::iam` 的 `:*` 会失效。
  - `SeaOrmAccounts`（`kxed_users`）与 `livecell::fly::seaorm::account`（`fly_users`）平行重复实现了密码哈希、安全戳、停用、TOTP 加密与恢复码。
  - `RecentAuth`（`require_recent_auth` / `ProcedureRecentAuth`）独立于授权引擎，无法与角色或资源属性条件组合。

#### 2. `plugins::session`

- **核心位置**：`crates/plugins/src/session/{plugin,handle,csrf,flash,layer,lock,store}`
- **实际职责**：HTTP Cookie 会话基础设施（签名/AEAD 加密、Memory/Redis/SQL/Client 后端、轮换、并发锁、CSRF 令牌、Flash 消息与 SSO Cookie 覆写）。
- **调用方**：`plugins::auth`（`auth-session` feature）、`plugins::livecell`（`FlyAccountPlugin`）；`gw-*` 应用无直接 Rust 调用。
- **重复与冲突**：本身不做授权，职责清晰；但 Cookie 登录会同时写 `kxed_session_records` 与 `kxed_auth_records` 两层存储，且 `recent_auth` 状态键耦合写入 session。

#### 3. 旧 `core::access`（含 `core::request::identity`）

- **核心位置**：`crates/core/src/access/{mod,layer,registry,revalidation}.rs`、`crates/core/src/access/policy/{mod,context,registry}.rs`、`crates/core/src/request/{identity,identity_set}.rs`
- **实际职责**：定义 `Identity` / `IdentitySet`；提供基于 `GuardAccess` -> `Grants` 的 `require_role` / `require_permission` 中间件，以及基于 `Policy<R>` trait 的对象级判定（`AppCtx::authorize` / `can` / `inspect`）。
- **调用方**：`kxed` facade、旧 `plugins::auth`、旧 `plugins::authz`、`plugins::livecell`；`gw-*` 仅 `gw-binedge` 有 1 处 `ctx.grants().await`，`Policy<R>` 与 `require_*` 均为 0 调用。
- **重复与冲突**：
  - 与旧 `plugins::authz` 形成两套平行路由授权入口。
  - `matches_permission` 仅认 `*` / `.*`，与 `mesh::iam` 和 `livecell` 的 `:*` 语法冲突。
  - `Policy<R>` 动作是裸 `&str`，无 Schema 校验，无法下推 SQL，且无命中策略原因诊断。
  - `Decision::NotFound` 把「防枚举」HTTP 投影语义混入底层授权结果。

#### 4. 旧 `plugins::authz`

- **核心位置**：`crates/plugins/src/authz/{plugin,config,engine,layer,ctx,metrics,service}`
- **实际职责**：在 `HttpStage::Authorization` 与 `/_rpc/{name}` 按 TOML 静态配置执行「按 guard 隔离的带域 RBAC + deny-override + grouping 角色继承」。
- **调用方**：`plugins::livecell::route_authz`、`runtime::procedure`（经 `ProcedureAuthorizer`）；`gw-*` 全部 8 个应用均为 0 调用、0 配置。
- **重复与冲突**：
  - 与旧 `core::access` 和旧 `mesh::iam` 三方重复。
  - 仅能匹配 HTTP 路径与 HTTP Method，无法表达业务资源属性，不能生成 SQL 过滤。
  - 内部重写了一套 `ability_allows` 收窄逻辑，与 `auth::scope` 重复；且 `GuardAccess` 返回的角色不参与 `grouping` 继承展开，模型割裂。

#### 5. 旧 `plugins::mesh::iam`

- **核心位置**：`crates/plugins/src/mesh/iam/{types,role_types,policy,hub,spoke,store,fly}`
- **实际职责**：跨应用 RBAC 中心（Hub 存应用清单、角色、用户×租户×角色绑定；Spoke 注册 `AppManifest`，经 `iam.resolve_access` 拉取 `ResolvedAccess` 并本地缓存，变更经 `iam.invalidate` 广播驱逐）；提供 `QuadPolicy` 与三套 Fly 管理页资源。
- **调用方**：`plugins::livecell`（`viewer_grants`、`fly/grants`、`fly/session/access`）及全部 8 个 `gw-*` 应用（重度使用）。
- **重复与冲突**：
  - 独立实现第三套 `matches_permission`（支持 `:*`）。
  - `QuadPolicy` 使用 `"{app}:{domain}:{resource}:{action}"` 字符串拼接，无编译期类型校验、无 `forbid` 护栏、无资源属性过滤。
  - 数据库表 `kxed_mesh_iam_roles` / `kxed_mesh_iam_user_roles` 缺失 `guard` 隔离维度，缺失到期/授予人/原因字段，未接入 `core::audit` 9 列审计规范。
  - 与 `fly_tenant_members` 并存，迫使同一用户维护两套角色。

#### 6. `livecell`（`fly::resource::access`、`fly::account`、`viewer_grants` 与 `plugins::livecell` 桥接）

- **核心位置**：`crates/livecell/src/fly/{resource/access,account}`, `crates/livecell/src/live/{viewer,viewer_grants}.rs`, `crates/plugins/src/livecell/{viewer_grants,fly}`
- **实际职责**：通过 `ResourceContract::access(&self, viewer, id) -> ResourceAccess` 控制后台 CRUD 权限与菜单可见性；`enrich_viewer` 汇总多源权限构建 `ViewerGrants`；`FlyAccountPlugin` 打包装配 `AuthPlugin` + `SessionPlugin` + `fly_users`/`fly_tenants`/`fly_tenant_members` + `TenantRoles`/`Operators`/`ManagerGuard`。
- **调用方**：全部 8 个 `gw-*` 应用（最高频授权调用面）。
- **重复与冲突**：
  - `fly_users` 与 `kxed_users` 双账户表重复；`fly_tenant_members`（单角色有序秩）与 `kxed_mesh_iam_user_roles`（多角色）冲突，应用代码中普遍出现 `viewer.has_any_role(...) || viewer.can(...)` 双体系混判。
  - `enrich_viewer` 先查 `GuardAccessRegistry`（`FlyAccounts::grants` 内部已查过 `stateless_sso` 与 `MeshIamSpoke`），随后又重复查询了一次 `stateless_claims` 与 `MeshIamSpoke`。
  - `Viewer` 复制了 `Identity` 但丢失 `abilities`、`scheme`、`metadata` 与完整 `impersonator` 结构。
  - `fly/session/roles.rs::has_account_scope` 第三次实现 `abilities` 判断，且受限 Token 在此处直接整人拒绝，与前两处「剥角色留交集」语义冲突。
  - `ResourceAccess` 仅支持操作级位掩码，行级权限靠 `authorize_bounded` 逐行判定，无法下推 SQL。

#### 7. `core::audit`

- **核心位置**：`crates/core/src/audit/{mod,actor,actor_wire,scope,sql}.rs`
- **实际职责**：统一操作者 `Actor` 异步作用域传播、跨进程 wire 编码、9 列审计字段 DDL 生成，配合 `kxed_audit_log` 记录实体变更与 `auth` 登录事件。
- **调用方**：`plugins::auth`、`plugins::seaorm`、`runtime`、`kxed` 及 `gw-hub`。
- **重复与冲突**：
  - `Actor::from_identity` 只保留 `impersonator` 并丢弃被模拟的 `subject`，审计记录丢失完整委托链。
  - 旧 `mesh::iam` 表变更与旧 `authz` 判定事件均未进入 `kxed_audit_log`。
  - `Actor::actor_type` 复用裸字符串 `guard`，尚未与强类型实体标识统一。

### 2.2 现状重复与冲突总矩阵

| 冲突维度 | 现存并行实现 | 具体位置 | 冲突表现 | Cedar 统一方向 |
| --- | --- | --- | --- | --- |
| **身份表示（5 套）** | `Identity` / `Viewer` / `Actor` / `FlyActor` / `AuthPrincipal` | `core/request`, `livecell/live`, `core/audit`, `livecell/fly/account`, `plugins/auth` | 字段互相残缺；`FlyActor` 锁死 `i64`；`Actor` 丢弃被模拟者 | 统一为 `core::auth` 的强类型 `Principal`（Cedar `EntityUid`）+ `AuthContext`；`core::audit::Actor` 统一为 `(EntityType, EntityId)` |
| **授权判定（5 处）** | 旧 `core::access` / 旧 `plugins::authz` / 旧 `mesh::iam` / `livecell::ResourceAccess` / `fly::account` | 跨 3 个 crate、7 个子模块 | 同一业务有 5 种写法；无统一解释与 SQL 过滤下推 | 收敛为 `core::auth` 唯一契约入口 + `plugins::auth::engine`（Cedar 引擎），其余模块删除或退化为调用方 |
| **权限快照（3 套）** | `Grants` / `ViewerGrants` / `ResolvedAccess` | `core/access`, `livecell/live`, `mesh/iam` | `enrich_viewer` 重复查询；静态字符串快照无法做属性与上下文判定 | 移除全部字符串快照，改为透传 `Principal` + `AuthContext`，由 `plugins::auth::engine` 按实体存储实时求值 |
| **通配函数（3 套）** | `core::access::matches_permission` / `mesh::iam::matches_permission` / `livecell::matches_viewer_permission` | 3 个 crate 各自实现 | `core::access` 不认 `:*`，迫使旧 Fly grants 模块按 manifest 手工展开 | 用 Cedar 强类型 `Action` 与 `ActionGroup` 层级替代通配，三套函数全部删除 |
| **Token 收窄（3 处）** | `auth::scope::ScopedAccess` / `authz::engine::ability_allows` / `fly::session::roles::has_account_scope` | `plugins/auth`, `plugins/authz`, `plugins/livecell` | 前两处剥角色留权限交集，后一处整人拒绝，语义冲突 | 删掉三处逻辑；`token_abilities` 进 Cedar `AuthContext`，由 `plugins::auth::engine` 内置全局 `forbid` 护栏统一拦截 |
| **账户表（2 套）** | `kxed_users` vs `fly_users` | `plugins/auth/accounts`, `livecell/fly/seaorm/account` | 框架硬编码两套冲突表，密码、安全戳、停用、TOTP、恢复码完整写两遍 | 框架不硬编码账户表：有几张账户表由应用开发者自行决定，每张表对应独立 `AuthPrincipal`（Cedar `EntityType`），`plugins::auth::authn` 只提供可组合的无状态能力与可选表模板 |
| **角色/成员表（2 套）** | `fly_tenant_members`（`TenantRoles`+`Operators`） vs 旧 mesh iam 角色与用户角色表 | `livecell/fly/seaorm`, `plugins/mesh/iam/store` | 一套单角色有序秩、一套多角色无 `guard`；两套均缺到期/授予人/原因/审计 | 统一为 `plugins::auth::engine` 的 Cedar `EntityStore`（带域成员边 + 生命周期字段 + 9 列审计） |

---

## 3. 对初稿「九、统一架构」的审视与修正

初稿（`kxed-authz-direction.md` 第九节）提出了「授权只剩一个 Cedar 插件、其余四处退化为数据源或调用方」的方向。对照全模块代码盘点，逐项审视哪些保留、哪些推翻并修正。

### 3.1 初稿中合理且保留的部分

1. **唯一引擎与唯一判定入口**：授权引擎只保留一个进程内 Cedar 实例，所有业务、路由、RPC 与后台资源走同一判定与过滤入口。
2. **两层暴露策略**：Rust 类型声明与常用生成器作为默认层，`policies/*.cedar` 作为进阶层，共享同一份 Cedar Schema 并在启动期校验。
3. **实体存储统一**：角色、组与成员关系统一收敛到 Cedar `EntityStore`（支持 SQL / Redis / Memory 三后端），删掉 `QuadPolicy` 与本地静态 TOML 规则。
4. **调用方强制声明**：HTTP 路由、Procedure/RPC 与 Livecell 资源均改为调用方，未声明动作在注册或启动期报错。

### 3.2 初稿中不合理的部分及修正理由

| 初稿判断 | 问题所在 | 修正方案 |
| --- | --- | --- |
| **1. 仍保留 7 个独立模块（`auth`、`session`、`access`、`authz`、`mesh::iam`、`livecell`、`audit`）** | 把认证、授权契约、授权引擎、跨实例同步人为拆成 4 个平行顶层安全模块与多段配置，导致用户与 AI 仍需记忆多个插件、多条导入路径和多段 TOML；**更关键的是，把角色/组/绑定放进 `plugins::mesh::iam` 属于错位耦合**——单机独立应用同样需要完整的 IAM / RBAC / 多租户权限管理，不应被迫绑定 Mesh 才能使用 | **极简合并为「1 契约 + 1 插件」，IAM 回归单机原生能力**：将 `core::Identity` 与旧 `core::access` 合并为唯一契约层 `core::auth`；将旧 `plugins::auth`、`plugins::authz`、`plugins::mesh::iam` 合并为唯一安全插件 `plugins::auth`（内部 `authn` / `engine` / `sync` 三子模块，统一 `[auth]` 配置段）。`engine` 承载完整 IAM / RBAC / ABAC 与 `EntityStore` 对单机开箱即用，`sync` 只是其上可选的分布式同步适配器；删除 `core::access`、`plugins::authz`、`plugins::mesh::iam` 三个冗余顶层模块 |
| **2.「认证（`auth`、`session`）不变」** | 盘点证实旧 `AuthPlugin` 并非纯认证：它托管 `GuardAccessRegistry`、在 `ScopedAccess` 里改写 `Grants`、用独立 `RequireRecentAuth` 旁路拦截路由，且 `GuardName` 仍是字符串导致跨 guard ID 易碰撞 | **推翻「认证不变」**：`plugins::auth::authn` 只保留纯凭据验签与会话管理；把 `GuardName`、Token/PAT `abilities`、`RecentAuth`、`Impersonator`/`on_behalf_of`、凭据形态全部按 Cedar 模型归位到 `Principal` 与 `AuthContext`（详述见 3.3） |
| **3. 未涉及双账户表重复** | 框架硬编码了 `kxed_users` 与 `fly_users` 两套冲突表，密码/安全戳/停用/TOTP 维护两份实现，且剥夺了应用自定义账号体系的自由度 | 框架不预设冲突双表：账户表数量（1 张、2 张或 N 张）由应用开发者自行决定，每张表绑定独立强类型 `AuthPrincipal`（映射为独立 Cedar `EntityType`）；`plugins::auth::authn` 提供可组合的无状态账户能力 trait 与可选表模板，`fly::account` 不再持有独立用户表与成员表 |
| **4. 未处理 `livecell` 的 `Viewer` 镜像与双重查询** | `kxed-livecell` 独立于 `kxed-core` 造了 `Viewer` + `ViewerGrants`，丢失 `abilities`/`scheme`/`impersonator`，且 `enrich_viewer` 重复查询 `MeshIamSpoke` 与 `stateless_sso` | 取消 `ViewerGrants` 字符串快照；`Viewer` 仅携带轻量 `Principal` 标识与 `AuthContext` 句柄，直接消费 `core::auth`，消除重复查询与镜像字段缺失 |
| **5. 审计只提了「变更产审计事件」** | `core::audit::Actor` 当前丢弃被模拟目标、未统一实体类型；且授权决策缺少全量审计结构 | `Actor` 统一为 Cedar `(EntityType, EntityId)`；引入双主体 `(principal, act_on_behalf_of / impersonator)`；授权实体表接入标准 9 列，授权变更与全部授权决策默认 100% 全量写入 `kxed_audit_log` |
| **6. 未区分底层拒绝与防枚举 404** | 现行 `core::access::Decision::NotFound` 把 HTTP 防枚举混入引擎结果 | 授权引擎严格只返回 `Allow` / `Deny` + 结构化诊断；读操作防枚举由列表/单条过滤层（查询不到即返回 `404`）实现，不污染核心裁决语义 |

### 3.3 认证侧概念向 Cedar `Principal` / `AuthContext` 的精确归位

1. **`GuardName` -> Cedar `Principal` 的强类型 `EntityType`**
   - 每个账号体系映射为独立的 Cedar Principal 实体类型（如 `AdminUser::"7"`、`Customer::"7"`、`Service::"billing"`、`ApiClient::"key_1"`）。
   - Cedar Schema 在加载期即强制隔离不同实体类型：针对 `AdminUser` 的策略永远无法匹配 `Customer::"7"`，彻底消除运行期 `GuardBinding` 字符串比对与跨 guard 主键碰撞。
2. **Token / PAT `abilities` -> Cedar `AuthContext` + 框架内置全局 `forbid` 护栏**
   - `plugins::auth::authn` 只提取 `is_restricted_token: Bool` 与 `token_abilities: Set<String>`（精确 `Action` ID 集合）放入 `AuthContext`。
   - `plugins::auth::engine` 内置一条最高优先级的全局 `forbid` 策略：当 `context.is_restricted_token && !(context.action_id in context.token_abilities)` 时无条件拒绝。主体的角色与组关系照常保留，权限上限由 `forbid` 统一收口，三处散落的收窄代码全部删除。
3. **`RecentAuth`（二级重认证） -> Cedar `AuthContext`**
   - `plugins::auth::authn` 保留无状态确认令牌的签发、验签与限流逻辑，将解析结果写入 `context.recent_auth = { verified: Bool, age_secs: Long, factor: String }`。
   - 策略可直接在 `when` / `unless` 中将其与动作和资源属性组合（例如高金额或删除操作要求 `context.recent_auth.verified && context.recent_auth.age_secs <= 300`），取代独立的 `RequireRecentAuth` 旁路。
4. **`Impersonator` / `on_behalf_of` / 凭据形态 -> Cedar `AuthContext`**
   - 模拟登录时 `principal` 为被模拟实体，`context.impersonator` 为真实操作者 `EntityUid`；服务间委托调用时 `principal` 为 `Service::"..."`，`context.on_behalf_of` 为发起人 `EntityUid`。
   - 框架内置 `forbid` 护栏禁止模拟会话执行改密、重置 2FA、注销账号等动作；资金与删除类策略可在 Cedar 中同时校验服务身份与 `on_behalf_of` 发起人权限。
   - `auth_scheme`、`is_cookie_session`、`tenant`、`client_ip` 统一作为标准字段进入 `AuthContext`。

---

## 4. 极简模块边界与依赖图（1 契约 + 1 插件）

### 4.1 模块去留与职责总表

核心身份与授权体系只保留 **2 个模块（1 契约 + 1 插件）**，彻底删除 **3 个冗余顶层模块**，其余 **3 个通用设施/调用方**划出授权版图、各归本位：

| 分组 | 模块 | 处置 | 一句话职责 |
| --- | --- | --- | --- |
| **核心安全（1 契约）** | `core::auth`（Layer 2） | 新建（合并 `core::Identity` + 旧 `core::access`） | 唯一身份与授权契约层：定义强类型 `Principal`、`Action`、`Resource`、`AuthContext`、`Authorizer`、`FilterPlan`、`SchemaFragment` 与路由/Procedure 强制声明元数据；全框架调用方统一导入 `kxed::auth` |
| **核心安全（1 插件）** | `plugins::auth`（Layer 4） | 重写（合并旧 `plugins::auth` + `plugins::authz` + `plugins::mesh::iam`） | 唯一安全插件 `AuthPlugin`（统一 `[auth]` 单段配置），内分 `authn`（凭据验签/会话/无状态账户能力）、`engine`（Cedar 引擎/TPE 过滤/Entity Store/全量审计）、`sync`（可选 Mesh 分布式同步适配器）三子模块 |
| **彻底删除（3 个）** | `core::access` | **删除** | 契约能力并入 `core::auth`，删除 `Grants`、`matches_permission`、`Policy<R>`、`require_role`/`require_permission` |
| **彻底删除（3 个）** | `plugins::authz` | **删除** | 删除旧 TOML 静态引擎与 `ability_allows`，Cedar 引擎并入 `plugins::auth::engine` |
| **彻底删除（3 个）** | `plugins::mesh::iam` | **删除** | 删除 `QuadPolicy`、`ResolvedAccess` 与独立插件配置，多实例清单上报/同步/失效广播降级并入 `plugins::auth::sync` |
| **通用设施（各归本位）** | `plugins::session` | 保留 | 通用 HTTP Cookie 会话容器、加密/存储后端、CSRF 与并发锁，供 `plugins::auth::authn` 按需复用，不涉及授权语义 |
| **通用设施（各归本位）** | `core::audit` | 增强保留 | 通用审计基础设施：接收 `core::auth` 的 `(EntityType, EntityId)` 双主体，提供 9 列审计并全量落库 `authz_change` 与 `authz_decision` |
| **纯调用方（各归本位）** | `livecell`（含 `fly::account`） | 改为纯调用方 | 纯 UI 与后台资源调用方：删除 `fly_users`、`fly_tenant_members`、`ViewerGrants`、`TenantRoles`、`Operators`、`ManagerGuard`，直接消费 `core::auth` 判定、列表过滤与应用声明的 `AuthPrincipal` |

### 4.2 精简后的单向无环依赖图

依赖方向严格遵守 kxed 6 层 Cargo 边界（`core` / `livecell` 不依赖 `plugins`；所有调用方只依赖 `core::auth` 契约，不感知 Cedar 实现）：

```mermaid
flowchart TD
    subgraph L2["Layer 2: 核心契约层 (kxed-core / kxed-livecell)"]
        audit["core::audit (双主体 Actor / 9 列 / 全量审计)"]
        core_auth["core::auth (Principal / Action / Resource / AuthContext / Authorizer / FilterPlan)"]
        livecell_res["livecell::fly (纯 UI / ResourceContract / 轻量 Viewer)"]
    end

    subgraph L3["Layer 3: 运行时层 (kxed-runtime)"]
        http_router["HTTP Router (注册期强制声明 Action)"]
        rpc_proc["Procedure / RPC (注册期强制声明 Action)"]
    end

    subgraph L4["Layer 4: 插件实现层 (kxed-plugins)"]
        session["plugins::session (通用 Cookie / CSRF)"]
        subgraph PAuth["plugins::auth (唯一安全插件 AuthPlugin / 统一 [auth] 配置)"]
            authn["authn (凭据验签 / 会话 / Revalidation / 无状态账户能力)"]
            engine["engine (Cedar 引擎 / engine::filter TPE 转 SQL / EntityStore)"]
            sync["sync (可选 Mesh 适配器: Manifest / 快照 / 失效广播)"]
        end
        livecell_host["plugins::livecell (宿主适配器)"]
    end

    subgraph L5["Layer 5: 应用装配层 (kxed facade / 业务应用)"]
        app["App (1 个 AuthPlugin + 1 段 [auth] + kxed::auth + policies/*.cedar)"]
    end

    core_auth --> audit
    http_router --> core_auth
    rpc_proc --> core_auth
    authn --> session
    authn --> core_auth
    authn --> audit
    engine --> core_auth
    engine --> audit
    sync --> engine
    livecell_host --> livecell_res
    livecell_host --> core_auth
    app --> http_router
    app --> rpc_proc
    app --> PAuth
    app --> livecell_host
```

### 4.3 合并前后开发者接入对比

| 对比维度 | 重设计前（7 模块分散） | 重设计后（1 契约 + 1 插件） |
| --- | --- | --- |
| **需要装配的安全插件** | `AuthPlugin` + `AuthorizationPlugin` + `MeshIamHub`/`Spoke` + `FlyAccountPlugin` | 仅 1 个 `AuthPlugin`（启用 Mesh 时内部 `sync` 自动激活） |
| **配置文件段** | `[auth]` + `[authorization]` + `[mesh.iam]` + `[fly]` | 仅 1 段 `[auth]` |
| **业务代码导入路径** | `core::access`、`plugins::auth`、`plugins::authz`、`plugins::mesh::iam`、`livecell::fly` | 全框架统一导入 `kxed::auth` |
| **账户表与账号体系** | 硬编码 `kxed_users` 与 `fly_users` 双表冲突 + `GuardName` 字符串 | 应用自定义 1/2/N 张账户表，每张表绑定独立强类型 `AuthPrincipal` |
| **单条判定与列表过滤** | 5 处并行判定、无 SQL 过滤下推、3 套通配函数 | 唯一入口 `ctx.auth().authorize` / `inspect` / `plan_filter`，Cedar 单源驱动 |

### 4.4 各层与子模块职责边界详述

1. **契约层（`core::auth`）**：
   - 不依赖 `cedar-policy` 具体实现，定义稳定的框架级 trait、强类型主体/资源/动作、`AuthContext`、`AuthReport`、三态 `FilterPlan` 与 `SchemaFragment`。
   - 向上为 HTTP Router、Procedure/RPC、Livecell 与业务 Service 提供唯一入口；向下由 `plugins::auth` 注册唯一实现。
2. **唯一安全插件（`plugins::auth`）**：
   - **`authn` 子模块**：负责凭据解析与验签（Bearer / PAT / JWT / Cookie / OAuth / OIDC / Telegram）、可组合的无状态账户能力 trait 与可选表模板（密码哈希、安全戳、停用/锁定、TOTP/恢复码、登录限流）、有状态会话签发撤销与长连接 `IdentityRevalidation`；产出强类型 `PrincipalUid` 与完整 `AuthContext`。
   - **`engine` 子模块（单机原生 IAM / RBAC / ABAC）**：对单机独立应用开箱即用，不依赖 Mesh。无论应用只需要简单 RBAC、完整多租户 IAM 还是任意自定义 ABAC 授权模型，全部由 `engine` 内的 Cedar 引擎、统一 `EntityStore`（SQL/Redis/Memory）与角色/组/主体/策略管理原生支撑；启动期汇总内置护栏、Rust 类型生成的 `SchemaFragment` 与 `policies/*.cedar`，构建 `cedar_policy::Schema` 并以 `ValidationMode::Strict` 校验（任一错误阻止启动）；提供 fail-closed 判定、`@id` 映射；将全部 `cedar-policy` / `tpe` / `pst` 细节隔离在内部子模块 `plugins::auth::engine::filter` 中（对外只暴露 `FilterPlan`）。
   - **`sync` 子模块（可选多实例 / Mesh 同步适配器）**：只是同一套 `EntityStore` 与 `PolicySet` 之上的可选分布式同步适配器。检测到应用启用 Mesh 时自动激活，负责 Spoke 上报 `AppAuthzManifest`、Hub 校验合并后下发增量快照、以及变更版本化失效广播。开启与否完全不影响上层任何模型、策略写法或业务 API，单机与多实例集群共用同一套业务代码。
3. **通用设施与纯调用方**：
   - `plugins::session` 仅提供通用 Cookie 与 CSRF 设施；`core::audit` 接收 `core::auth` 双主体并全量落库审计；HTTP Router、Procedure 与 `livecell`（含 `fly::account`）均作为 `core::auth` 的纯调用方，启动期强制声明动作或显式 `.public(...)`。

---

## 5. 对应用开放的 API 草案（两层暴露）

kxed 对应用提供「同一引擎、两层写法」：常规业务只用默认层的 Rust 类型声明与策略预设，不手写一行 Cedar；复杂自定义规则可直接在 `policies/*.cedar` 编写原生 Cedar 策略，两层共享同一份由框架合成的 Schema 并在启动期校验。所有公开符号统一收口在 `kxed::auth`。

### 5.1 默认层：Rust 类型声明与自动 Schema 生成

应用用 Rust 强类型声明主体类型、资源类型、可下推属性列与动作枚举，框架派生宏自动生成 Cedar Schema 片段与 SQL 列映射元数据：

<!-- 不编译：API 草案，示意默认层 kxed::auth 强类型声明与预设策略构建 -->
```rust,ignore
use kxed::auth::{
    ActionSet, AuthPrincipal, AuthResource, PolicyPreset,
};

#[derive(AuthPrincipal)]
#[auth(entity = "AdminUser", groups = ["Group", "Role"])]
pub struct AdminUser(pub i64);

#[derive(AuthPrincipal)]
#[auth(entity = "Service")]
pub struct ServiceIdentity(pub String);

#[derive(AuthResource)]
#[auth(entity = "Record", table = "records")]
pub struct RecordResource {
    #[auth(id)]
    pub id: i64,
    #[auth(column = "tenant_id")]
    pub tenant_id: i64,
    #[auth(column = "owner_id")]
    pub owner_id: i64,
    #[auth(column = "visibility")]
    pub visibility: String,
}

#[derive(ActionSet)]
#[auth(namespace = "Record", resource = RecordResource)]
pub enum RecordAction {
    #[auth(read)]
    List,
    #[auth(read)]
    View,
    #[auth(write)]
    Create,
    #[auth(write)]
    Update,
    #[auth(write, sensitive)]
    Delete,
}

// 常用模式通过类型化生成器产出 Cedar 策略，无需手写 DSL 字符串：
let presets = [
    PolicyPreset::role_grants::<AdminUser, _>(
        "record_editor",
        &[RecordAction::List, RecordAction::View, RecordAction::Update],
    )
    .in_tenant_scope(),
    PolicyPreset::owner_can::<AdminUser, RecordResource>(&[
        RecordAction::View,
        RecordAction::Update,
    ]),
];
```

关键约束：
- 应用开发者自行决定需要几张账户表（1 张、2 张或 N 张）；每张账户表对应一个独立的 `#[derive(AuthPrincipal)]` 类型（如 `AdminUser`、`Customer`），映射为独立的 Cedar `EntityType`，并按需组合 `plugins::auth::authn` 提供的无状态密码/安全戳/停用/TOTP 能力或可选表模板。handler 签名写死主体类型（如 `Principal<AdminUser>`），传错账号体系直接编译失败。
- 动作枚举成员即唯一的权限标识，拼写错误在编译期报错。
- 路由、Procedure 与 Fly 资源注册从一开始就强制要求动作声明或显式公开标注，不设跳过或告警降级开关：

<!-- 不编译：API 草案，示意路由与 Procedure 强制声明动作与显式公开 -->
```rust,ignore
// HTTP 路由：未调用 .action(...) 或 .public(...) 的路由在 build() 时直接返回 StartupError
router
    .get("/records", list_records).action(RecordAction::List)
    .delete("/records/{id}", delete_record).action(RecordAction::Delete)
    .get("/status", status_page).public("health_probe");

// Procedure：宏必须携带 auth = ... 或 public = "理由"
#[kxed::procedure(auth = RecordAction::Update)]
async fn update_record(ctx: AppCtx, input: UpdateInput) -> kxed::Result<RecordDto> {
    // ...
}
```

### 5.2 进阶层：`policies/*.cedar` 与统一 `[auth]` 配置

当预设不足以表达复杂业务规则（如按资源属性集合过滤、委托双主体限制、时间/金额与重认证联动）时，应用在 `policies/` 目录直接编写 `.cedar` 文件。`kxed::auth` 重导出 `cedar-policy` 的核心类型（`Schema`、`PolicySet`、`EntityUid`、`Context` 等），不额外造一层抽象概念：

```cedar
@id("ops-team-read-records")
permit(
    principal in Group::"ops_team",
    action in [Record::Action::"List", Record::Action::"View"],
    resource is Record
) when {
    resource.tenant_id == context.tenant_id &&
    principal.allowed_visibilities.contains(resource.visibility)
};

@id("service-delegated-delete-record")
permit(
    principal is Service,
    action == Record::Action::"Delete",
    resource is Record
) when {
    principal in Role::"internal_writer" &&
    context has on_behalf_of &&
    context.on_behalf_of in Role::"record_deleter" &&
    context.recent_auth.verified &&
    context.recent_auth.age_secs <= 300
};
```

全部认证、引擎、策略目录与可选 Mesh 同步统一收敛在一段 `[auth]` 配置中：

```toml
[auth]
policies_dir = "policies"
store = "sql" # sql | redis | memory
audit_decisions = true # 默认全量记录全部 Allow / Deny / EvaluationError

[auth.sync]
mode = "spoke" # 仅在启用 Mesh 时生效：hub | spoke
```

启动校验流程：
1. 收集所有已注册 `AuthPrincipal` / `AuthResource` / `ActionSet` 与框架内置 `AuthContext` Schema，合成唯一 `Schema`。
2. 加载内置护栏策略、默认层生成的策略与 `policies/*.cedar`，合并为 `PolicySet`。
3. 调用 `Validator::new(schema).validate(&policy_set, ValidationMode::Strict)`。任何未声明实体、拼错属性名、类型不匹配、未注册动作或缺失/重复 `@id` 都会在启动期直接失败并打印精确位置。

### 5.3 统一判定入口与 fail-closed 护栏

`core::auth` 暴露唯一单条判定入口，返回包含决策与诊断的结构化值，而不是裸 `bool`：

<!-- 不编译：API 草案，示意唯一判定入口与 fail-closed 封装 -->
```rust,ignore
pub struct AuthReport {
    pub decision: AuthDecision, // Allow | Deny
    pub determining_policies: Vec<String>, // 经 @id 映射后的可读策略名
    pub errors: Vec<AuthEvalError>,
    pub reason_code: &'static str,
}

// 唯一单条判定入口（路由 / Procedure / Livecell / Service 通用）
let report = ctx.auth().inspect(RecordAction::Delete, &record).await?;
// 或直接拦截（开发态带结构化 breakdown，生产态仅返回 403 并将完整 report 全量写入日志与审计）
ctx.auth().authorize(RecordAction::Delete, &record).await?;
```

**Fail-closed 护栏与策略名映射（强制不变量）**：
- Cedar 默认语义在单条策略求值出错时会跳过该策略——如果出错的是 `forbid` 策略，跳过会导致越权放行。`plugins::auth::engine` 在调用 `Authorizer::is_authorized` 后，必须检查 `resp.diagnostics().errors()`：只要存在任意求值错误，无论 Cedar 原始决策是否为 `Allow`，一律改写为 `AuthDecision::Deny`（原因码 `auth.eval_error`），并记录错误告警与审计日志（已在原型 `s3_forbid_guardrail_and_error_fail_closed` 实测验证）。
- `PolicySet::from_str` 批量解析 `.cedar` 时默认分配 `policy0`/`policy1`，不会自动用 `@id("...")` 覆盖 `PolicyId`。引擎加载与诊断输出层必须通过 `policy.annotation("id")` 映射可读策略名，并强制校验策略 `@id` 唯一。

### 5.4 列表过滤入口（`plugins::auth::engine::filter`）

列表、报表与导出统一调用 `ctx.auth().plan_filter`，获得三态结果，与 SeaORM 查询直接组合：

<!-- 不编译：API 草案，示意 TPE 列表过滤与 SeaORM 组合 -->
```rust,ignore
pub enum FilterPlan {
    AlwaysAllow,
    AlwaysDeny,
    Condition(sea_query::Condition),
}

let plan = ctx.auth().plan_filter::<RecordResource>(RecordAction::List).await?;
let rows = match plan {
    FilterPlan::AlwaysDeny => vec![],
    FilterPlan::AlwaysAllow => RecordEntity::find().filter(biz_cond).all(db).await?,
    FilterPlan::Condition(authz_cond) => {
        RecordEntity::find().filter(biz_cond.add(authz_cond)).all(db).await?
    }
};
```

残差翻译规则与安全边界（全部封装在 `plugins::auth::engine::filter` 内部，对外不暴露 `tpe` / `pst` 类型）：
1. 构造 `PartialRequest`（`principal`、`action` 与 `context` 全已知，`resource` 类型已知且 ID 为 `None`），调用 `PolicySet::tpe(&partial_req, &partial_entities, &schema)`。
2. **错误优先拦截**：若 `tpe_resp.error_forbids()` 或 `tpe_resp.error_permits()` 非空，立即 fail-closed 返回错误拒绝翻译。
3. **静态折叠**：若 `tpe_resp.decision()` 为 `Some(Deny)` 返回 `AlwaysDeny`，为 `Some(Allow)` 返回 `AlwaysAllow`。
4. **受控 AST 翻译**：对 `residual_permits` 与 `residual_forbids` 调用 `policy.to_pst()` 遍历 `pst::Expr`，仅允许可精确映射为 SQL 的安全子集：
   - 比较：`==`、`!=`、`<`、`<=`、`>`、`>=`（一边为 `resource.<col>`，另一边为折叠后字面量）；
   - 集合归属：`resource.<col> in [lit1, lit2, ...]` 与 `set.contains(resource.<col>)`（转 `IN (...)`；空集合直接折叠为 `false`）；
   - 逻辑组合：`&&`、`||`、`!`；
   - 属性存在性：`resource has <col>`（转 `IS NOT NULL`）。
5. **不可翻译即拒**：遇到 `pst::Expr::ResidualError`、`Unknown`、`Like`、嵌套 `HasAttr`（`a has b.c`）、非标量集合的 `BinaryOp::In`（如 `resource in Folder::"x"` 实体祖先闭包）或任何未列入白名单的表达式，一律返回翻译失败错误，调用方 fail-closed 拒绝查询，杜绝空条件放行。
6. **组合公式与常量折叠**：最终条件按 `(OR(permit_conds)) AND NOT (OR(forbid_conds))` 组合（若存在 `true_permits` 则简化为 `NOT (OR(forbid_conds))`），并在输出前对空集合折叠产生的 `AND FALSE` 等子式做布尔常量化简。
7. **MySQL / TiDB 方言一致性**：默认禁用依赖大小写敏感 `LIKE` 的字符串前缀/后缀/包含匹配；`!=` 与 `NOT (...)` 翻译时显式处理 `NULL` 列语义，并通过 CI 全量对拍测试套件（同一批 SQLite/MySQL 数据逐行跑 `is_authorized` 与执行 `plan_filter` 生成的 SQL，断言结果集完全相等）锁定一致性。原型已在 12 条边界数据上验证全部 6 类场景 100% 逐行一致，release 单次判定耗时 `21 ~ 32 us`、列表编译耗时 `15 ~ 48 us`（详见 [Cedar 授权原型实测报告](AUTHZ-CEDAR-PROTOTYPE.md)）。

### 5.5 上下文注入与框架内置 `forbid` 护栏

`plugins::auth::authn` 自动注入的标准 `AuthContext` 字段，配合 `plugins::auth::engine` 内置的最高优先级 `forbid` 策略生效（应用无法覆盖或绕过）：

```cedar
@id("builtin-forbid-restricted-token-out-of-scope")
forbid(principal, action, resource)
when {
    context.is_restricted_token &&
    !(context.action_id in context.token_abilities)
};

@id("builtin-forbid-impersonator-sensitive-account-actions")
forbid(
    principal,
    action in [Auth::Action::"ChangePassword", Auth::Action::"ManageTwoFactor", Auth::Action::"DeleteAccount"],
    resource
) when {
    context has impersonator
};
```

系统内部后台任务（Cron、队列消费、初始化脚本）如需绕过用户身份，必须显式使用具名逃生口 `SystemCall::new("billing_reconcile", reason)`（以内置 `System::"billing_reconcile"` 实体参与 Cedar 策略评估并强制写入审计），框架不提供全局关闭鉴权的开关。

---

## 6. 多实例分发与统一审计

### 6.1 `plugins::auth::sync` 可选分布式同步适配器

IAM、RBAC、ABAC 与多租户角色/组管理是 `plugins::auth::engine` 的**单机原生能力**，单机独立应用无需启用 Mesh 即可直接使用完整 `EntityStore` 与管理能力。在多应用或多实例集群中，启用 Mesh 后 `plugins::auth::sync` 自动激活，作为同一套 `EntityStore` 与 `PolicySet` 之上的**可选 Hub/Spoke 分布式同步适配器**（开启与否不影响上层任何数据模型、策略写法或业务 API，不再单立顶层插件或独立配置段）：

```mermaid
flowchart LR
    spoke_a["Spoke A (plugins::auth::sync)"] -->|"1. 上报 AppAuthzManifest"| hub["Hub (plugins::auth::engine 权威库)"]
    spoke_b["Spoke B (plugins::auth::sync)"] -->|"1. 上报 AppAuthzManifest"| hub
    hub -->|"2. 合并并 Strict 校验"| hub
    hub -->|"3. 增量快照同步 (实体/策略/revision)"| cache_a["Spoke A 本地 engine 缓存"]
    hub -->|"3. 增量快照同步"| cache_b["Spoke B 本地 engine 缓存"]
    admin["管理端写操作 (人/组/角色/策略变更)"] -->|"4. 事务落库 + 9 列审计"| hub
    hub -->|"5. 失效广播 (含 revision)"| cache_a
    hub -->|"5. 失效广播"| cache_b
```

关键机制：
- **应用自声明清单**：Spoke 启动时上报 `AppAuthzManifest`（应用标识、Schema 片段、动作清单、默认角色模板、构建版本）。Hub 校验兼容后落库；新版本新增动作默认没有任何 `permit` 匹配，天然默认拒绝。
- **实体与策略原子发布**：Hub 对策略或实体变更生成单调递增 `revision`，广播携带 `revision` 与受影响 `EntityUid`；Spoke 收到后按需拉取增量并原子替换内存中的 `PolicySet` 与受影响实体缓存；若广播丢失，由短周期版本探测兜底对账。
- **本地策略保留**：Spoke 自己的策略（`[auth]` 段 `policies_dir` 目录里的策略与 `with_policies` 内联策略）是基础层，Hub 下发的策略叠加其上，全量快照也不会冲掉；两边 `@id` 重复时本次同步编译失败，保持旧快照并在下一轮重试。
- **停用即时生效**：主体停用同时触发 `plugins::auth::authn` 撤销该主体全部有状态会话与名下 PAT，并经 `plugins::auth::sync` 广播实体失效事件，已建立的 WebSocket / Livecell 长连接在下一轮 `IdentityRevalidation` 立即断开。

### 6.2 授权数据生命周期治理

`plugins::auth::engine` 的统一 `EntityStore`（SQL 表 `kxed_auth_entities`、`kxed_auth_edges`、`kxed_auth_policies`）弥补旧表字段缺失：

| 治理维度 | 字段与机制 |
| --- | --- |
| **有效期（TTL）** | 成员归属边与直接授予边携带 `expires_at`（可空 UTC 微秒）；实体加载时自动过滤已过期边，后台清理任务定期归档 |
| **展示/辅助元数据隔离（`metadata_json` / `context.metadata`）** | `StoredEntity` 与 `kxed_auth_entities` 表提供独立 `metadata_json` 字段/列，专门存放展示名、邮箱、URL、备注等不参与 Cedar 求值的展示与辅助信息，**绝不扁平化进 Cedar 实体顶层属性，也不参与 Cedar 策略求值**（`load_closure` / `build_cedar_entities` 仅读取强类型 `attrs`），并在 `EntityStore` 与 `auth::sync` 读写中完整保留；同理，`AuthContext` 的扩展杂项统一收口至独立 `context.metadata` 记录，不污染 Context 顶层强类型 Schema |
| **授予人与理由** | 每条授权边与策略变更强制记录 `granted_by_type` / `granted_by_id` 与 `reason`（非空文本），支持按主体、按组、按应用反查每项权限的来源链路 |
| **角色变更与弃用** | 角色具备 `status`（`active` / `deprecated`）与 `replaced_by` 字段；应用改版删除或替换角色时，Hub 在发布前执行影响面预检，支持将旧角色绑定显式平移至目标角色，拒绝静默丢权或静默扩权 |
| **安全底线护栏** | 写路径事务内强校验不变式：禁止停用或降级最后两名全局管理员（可配置最小阈值）；禁止主体修改自身角色或授权边（内置 `forbid` + Store 写前断言双保险） |

### 6.3 `core::audit` 统一审计事件结构

1. **数据表 9 列规范**：`EntityStore` 全部 SQL 表接入 `core::audit` 标准 9 列（`created/updated/deleted_{at,by_id,by_type}`），所有管理面写操作与审计记录在同事务内提交。
2. **双主体 `Actor` 扩展**：`core::audit::Actor` 统一为 Cedar `(entity_type, entity_id)`，并增加可选 `acting_as` / `on_behalf_of` / `credential_id` 字段，完整保留「谁以什么凭据、替谁或模拟谁执行操作」。
3. **两类 `kxed_audit_log` 事件**：
   - `kind = "authz_change"`：记录策略发布、实体增删、成员进出组、角色绑定变更的前后值与 `reason`，同事务强制落库。
   - `kind = "authz_decision"`：默认 **100% 全量记录**所有 `Allow`、`Deny` 与 `EvaluationError` 授权判定结果，包含 `request_id`、`principal`、`impersonator` / `on_behalf_of`、`action`、`resource`、`decision`、`determining_policies`（映射后的 `@id`）、`reason_code`、`errors` 与上下文摘要；仅显式标注 `.public(...)` 的免鉴权公开路由不走授权决策。

---

## 7. `11-framework-authz-dx.md` 第 4 节 10 条做法落地方案

逐条将调研总结的 10 条开发者体验与 AI 编程可靠性做法映射到 kxed 的 `core::auth` + `plugins::auth` 极简架构：

| # | 做法（来源 `11-framework-authz-dx.md` 第 4 节） | 落地模块 | 具体 API 与检查机制 | 拦截时机 |
| --- | --- | --- | --- | --- |
| 1 | 注册时必须声明，漏写在启动时失败 | `core::auth`、`runtime`（Router / Procedure）、`livecell` | 路由、Procedure、Fly 资源未绑定 `ActionSet` 且未标 `.public(...)` 时，`App::build()` / 路由表封口直接返回 `StartupError` 并列出全部漏声明项（无逃生开关） | 启动期 |
| 2 | 公开端点显式命名且代码评审可见 | `core::auth`、`runtime` | 提供 `.public("reason")` / `#[procedure(public = "reason")]`；无缺省匿名放行；所有公开端点一并输出进权限矩阵 | 编译期 + 启动期 + CI Diff |
| 3 | 只保留一种声明写法，权限点用类型而非字符串 | `core::auth`、`kxed-macros` | 统一用 `kxed::auth` 的 `#[derive(AuthPrincipal, AuthResource, ActionSet)]`；删除旧 `require_role`/`require_permission`、`QuadPolicy` 与 TOML 静态规则 | 编译期 |
| 4 | 授权放在数据访问层或必经单一入口，不只靠路由 | `core::auth`、`plugins::auth::engine`、`plugins::seaorm` | 路由层做粗粒度动作拦截；Service 与 Fly 资源读写经 `ctx.auth().authorize(...)` 与 `plan_filter(...)`；提供 `AuthorizedQuery` 包装防止业务代码绕过过滤查库 | 编译期 + 运行期 |
| 5 | 判定输出结构化原因，按环境分级披露 | `core::auth`、`plugins::auth::engine` | `inspect` 返回 `AuthReport`（决策、映射后的策略 `@id`、错误、原因码）；开发环境可配置返回 breakdown，生产环境对外固定返回 `403` / `404` 并将完整报告全量写入日志与审计 | 运行期 |
| 6 | 读取默认过滤而非拒绝，防枚举 | `plugins::auth::engine::filter`、`livecell` | 列表查询走 `plan_filter` 自动裁掉无权行；单条读默认走过滤查询，查不到统一返回 `404 NotFound`；写/执行动作走严格判定返回 `403 Forbidden` | 运行期 |
| 7 | 测试工具与规则同源，支持不经 HTTP 的表驱动断言 | `kxed::testing`、`plugins::auth::engine` | 提供 `AuthTestHarness`（脱离 HTTP 直接跑 `(Principal, Action, Resource, AuthContext) -> Expected` 表驱动断言）、路由全覆盖不变式断言，以及「内存判定 vs SQL 过滤」自动对拍器 | 测试期（CI） |
| 8 | 声明式规则可导出权限矩阵与审查图 | `kxed` CLI（`ai describe` / `auth matrix`） | 一条命令遍历已注册路由、Procedure、Fly 资源、Cedar Schema 与策略，导出标准化 Markdown/JSON 权限矩阵与 Mermaid 关系图，提交进仓库并在 CI 核对 diff | CI / 评审期 |
| 9 | 逃生口窄、有名字、可审计 | `core::auth`、`core::audit` | 不提供全局跳过开关；内部任务仅能使用具名 `SystemCall::new(name, reason)`，映射为显式 `System::<name>` 主体经 Cedar 评估并强制写审计；测试用显式测试主体而非关闭鉴权 | 编译期 + 运行期 |
| 10 | 多账号体系作为类型而非字符串参数 | `core::auth`、`plugins::auth::authn` | 应用按需定义 1/2/N 张账户表，每张表对应独立 `AuthPrincipal` Rust 类型并映射独立 Cedar `EntityType`；handler 提取器按类型声明（如 `Principal<AdminUser>`），混用账号体系无法通过编译 | 编译期 + 启动期 |

---

## 8. 实施与代码切换步骤（基于 `gw-*` 8 应用 725 文件精确统计）

当前项目尚未部署生产环境，无需设计任何兼容层、过渡开关、双轨并行或停机迁移脚本。本节直接给出下游 8 个 `gw-*` 应用的受影响调用点统计，以及一步到位的框架改造与代码切换顺序。

### 8.1 受影响调用点汇总表

只读扫描 `growth-workspace/apps/gw-*` 共 8 个应用、725 个 `.rs` / `.toml` 文件（已排除构建与依赖目录），按应用 × 现状模块精确统计如下（格式：`命中行数 / 命中文件数`）：

| 应用 | 扫描文件数 | 旧 `plugins::auth` (Rust) | `plugins::session` (Rust) | 旧 `core::access` | 旧 `plugins::authz` | 旧 `plugins::mesh::iam` | `livecell` 授权 (`ResourceAccess` / `ViewerGrants`) | `livecell::fly::account` | `core::audit` | `config/*.toml` |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| `gw-hub` | 38 | 0 | 0 | 0 | 0 | 78 / 15 | 39 / 6 | 80 / 14 | 10 / 3 | `auth`, `fly`, `mesh` |
| `gw-analytics` | 60 | 0 | 0 | 0 | 0 | 30 / 4 | 92 / 13 | 21 / 5 | 0 | `auth`, `fly`, `mesh` |
| `gw-attr` | 88 | 0 | 0 | 0 | 0 | 12 / 3 | 87 / 9 | 14 / 3 | 0 | `auth`, `fly`, `mesh` |
| `gw-binedge` | 69 | 0 | 0 | 1 / 1 | 0 | 20 / 5 | 50 / 7 | 10 / 4 | 0 | `auth`, `fly`, `mesh` |
| `gw-igaming` | 177 | 0 | 0 | 0 | 0 | 30 / 4 | 156 / 27 | 16 / 4 | 0 | `auth`, `fly`, `mesh` |
| `gw-isobay` | 96 | 0 | 0 | 0 | 0 | 34 / 2 | 95 / 22 | 12 / 2 | 0 | `auth`, `fly`, `mesh` |
| `gw-miniapp-shubh-oracle` | 90 | 0 | 0 | 0 | 0 | 36 / 5 | 85 / 13 | 17 / 4 | 0 | `auth`, `fly`, `mesh` |
| `gw-tg` | 107 | 0 | 0 | 0 | 0 | 36 / 5 | 91 / 21 | 20 / 4 | 0 | `auth`, `fly`, `mesh` |
| **合计** | **725** | **0** | **0** | **1 / 1** | **0** | **276 / 43** | **695 / 118** | **190 / 40** | **10 / 3** | 24 份配置 |

统计揭示三个切换利好：
1. **零存量包袱**：旧 `plugins::authz`（0）、旧 `core::access::Policy`/`require_*`（0）、旧 `plugins::auth`/`session` 显式 Rust 调用（0）均无下游依赖，可直接删除并重写。唯一旧 `core::access` 调用位于下游仓库 gw-binedge 的 media/sign_demo（1 行）。
2. **Spoke 高度集中**：7 个 Spoke 应用的 `QuadPolicy` 与清单已集中在各自的 `src/admin/permissions.rs`（共约 155 处声明），直接替换为 `kxed::auth` 的 `ActionSet` 时无需散点改造业务 handler。
3. **管理面集中在单点**：实体管理页与权威 `EntityStore` 配置仅集中在 `gw-hub` 一处，其余 7 个 Spoke 只需同步切换至 `[auth.sync]` 与 `ActionSet` 资源声明。

### 8.2 五处现有授权向 `core::auth` + `plugins::auth` 的直接替换路径

| 现有授权位置 | 替换目标 | 直接替换动作 |
| --- | --- | --- |
| 1. 旧 `core::access`（`Grants` + `Policy<R>` + `require_*`） | `core::auth` | 删除 `core::access` 整个模块，由 `core::auth`（`Authorizer` / `FilterPlan` / `AuthContext`）取代；`gw-binedge` 唯一 1 处 `ctx.grants()` 改为 `ctx.auth().inspect(...)` |
| 2. 旧 `plugins::authz`（静态 TOML 带域 RBAC） | `plugins::auth::engine` | 删除 `plugins::authz` 整个模块，Cedar 引擎与 `engine::filter` TPE 翻译器直接落入 `plugins::auth::engine` |
| 3. 旧 `plugins::mesh::iam`（`QuadPolicy` + `ResolvedAccess`） | `plugins::auth::engine` + `plugins::auth::sync` | 删除 `plugins::mesh::iam` 顶层模块、`QuadPolicy`、`ResolvedAccess` 与重复 `matches_permission`；清单上报、增量同步与失效广播迁入 `plugins::auth::sync` |
| 4. `livecell`（`ResourceAccess` + `ViewerGrants`） | `core::auth` 纯调用方 | 删除 `ViewerGrants`、`matches_viewer_permission` 与 `enrich_viewer` 重复查询；`ResourceContract` 直接绑定 `ActionSet` 并调用 `core::auth`，列表查询一律走 `plan_filter` 下推 SQL |
| 5. `fly::account`（`fly_users` + `fly_tenant_members` + `TenantRoles` + `Operators` + `ManagerGuard`） | 应用自定义账户表 + `plugins::auth` | 删除 `fly_users`、`fly_tenant_members`、`TenantRoles`、`Operators`、`ManagerGuard` 与 `has_account_scope`；`fly::account` 只保留 UI 视图与路由装配，绑定应用声明的 `AuthPrincipal` 与 `plugins::auth::engine` EntityStore；移除应用里的 `with_roles`/`with_operators` 与 `has_any_role` 混判 |

### 8.3 实施顺序

按模块依赖自底向上直接完成框架改造，再统一更新 8 个 `gw-*` 应用代码：

| 步骤 | 改造范围 | 交付与验收标准 |
| --- | --- | --- |
| **Step 1：构建 `core::auth` 契约、派生宏与双主体审计** | 合并原 `core::Identity` 与 `core::access` 为 `core::auth` 并删除 `core::access`；在 `kxed-macros` 实现 `AuthPrincipal` / `AuthResource` / `ActionSet`；扩充 `core::audit` 双主体 `Actor` 与 `authz_change` / `authz_decision` 全量落库结构 | 契约层编译通过，旧 `Grants`、`matches_permission`、`Policy<R>`、`require_*` 彻底删除 |
| **Step 2：实现 `plugins::auth::engine`（Cedar 引擎 + TPE 过滤）** | 删除旧 `plugins::authz`，在 `plugins::auth::engine` 中接入 `cedar-policy = { version = "4.15", features = ["tpe"] }`（TPE 隔离在 `plugins::auth::engine::filter`），实现 Schema 合成、`ValidationMode::Strict`、`@id` 映射、fail-closed 封装、SQL/Redis/Memory `EntityStore`、内置全局 `forbid` 护栏与全量决策审计 | 6 类场景、认证上下文护栏与真实 SQLite/MySQL 全量对拍测试 100% 通过；全量决策审计落库验证通过 |
| **Step 3：重构 `plugins::auth::authn` 与 `plugins::auth::sync`** | `authn` 移除 `GuardAccessRegistry`、`ScopedAccess` 与硬编码 `kxed_users` 冲突，提供可组合无状态账户能力 trait 与可选表模板，向 `RequestContext` 注入强类型 `Principal` 与完整 `AuthContext`；删除旧 `plugins::mesh::iam`，将清单上报、增量同步与失效广播落入 `plugins::auth::sync`（统一 `[auth]` 配置段） | Token 收窄、重认证、模拟登录与委托调用全部由 Cedar 上下文与内置 `forbid` 生效；三处旧 abilities 收窄彻底删除 |
| **Step 4：调用方强制声明、Livecell 瘦身与工具链** | HTTP Router 与 Procedure 强制要求动作声明或显式 `.public(...)`（启动期硬失败，无逃生开关）；`livecell` 与 `fly::account` 删除独立用户/成员表与旧守卫，改为纯 `core::auth` 调用方并接入 `plan_filter`；补齐 `AuthTestHarness` 与权限矩阵导出 CLI | 漏声明路由/Procedure 启动期直接报错；权限矩阵可导出；`kxed` 全量测试、`docs-check` 与 `manifest-check` 全绿 |
| **Step 5：`gw-*` 8 应用代码切换** | `gw-hub` 声明自身账户表与 `AuthPrincipal`、接入新 `EntityStore` 管理页与 `[auth.sync]` Hub 模式；7 个 Spoke 将 `src/admin/permissions.rs` 从 `QuadPolicy` 替换为 `ActionSet`，清理 `has_any_role \|\| can` 混判；`gw-binedge` 替换唯一 1 处 `ctx.grants()`；各应用收口配置至 `[auth]`、补齐动作声明并提交权限矩阵 | 全部 8 个 `gw-*` 应用编译与测试全绿；`gw-hub` 与 Spoke 联调通过停用即时失效、多组继承、列表 SQL 过滤与全量决策审计验收 |

---

## 9. 已确认的设计决策

以下 6 项关键架构取舍均已由用户拍板确认并完整落入本文设计：

| # | 决策议题 | 已确认结论 | 设计落实 |
| --- | --- | --- | --- |
| 1 | **极简模块合并与 IAM 单机原生化** | 从 7 个模块合并为「**1 契约 + 1 插件**」，彻底删除 3 个冗余顶层模块；**IAM / RBAC / ABAC 回归单机原生能力，不绑定 Mesh** | 核心安全只保留 `core::auth`（契约）与 `plugins::auth`（`AuthPlugin`，统一 `[auth]` 配置），彻底删除 `core::access`、`plugins::authz`、`plugins::mesh::iam`；`plugins::auth::engine`（Cedar + `EntityStore` + 角色/组/策略管理）对单机开箱即用，`plugins::auth::sync` 仅作为可选多实例/Mesh 同步适配器且不影响上层 API；`plugins::session`、`core::audit`、`livecell` 各归本位 |
| 2 | **账户表归属与数量** | 由应用开发者自行决定（1 张、2 张或 N 张），框架不硬编码 `kxed_users` 与 `fly_users` 双表 | 每张应用账户表绑定独立 `#[derive(AuthPrincipal)]`（映射独立 Cedar `EntityType`）；`plugins::auth::authn` 提供可组合的无状态账户能力与可选表模板；`fly::account` 不再持有独立用户表或成员表 |
| 3 | **`cedar-policy` 依赖版本与 `tpe` 防护** | 随正常 semver 更新，不硬锁小版本 | 使用 `cedar-policy = { version = "4.15", features = ["tpe"] }`；将全部 `cedar-policy` / `tpe` / `pst` API 隔离在 `plugins::auth::engine::filter` 单一内部模块，由 CI 全量 SQL 对拍测试门禁保障升级安全 |
| 4 | **目标架构一步到位，无临时过渡** | 不设过渡开关、不留兼容桥、不搞双轨并行 | 路由与 Procedure 从一开始即启动期严格校验动作声明（无降级告警开关）；直接删除五处旧授权实现与全部旧快照/通配函数 |
| 5 | **代码切换方式（无生产存量包袱）** | 尚未部署生产，无停机窗口或双写数据迁移需求 | 第 8 节按依赖顺序直接完成框架改造与 `gw-*` 8 应用代码切换，不编写存量生产迁移脚本或双写校验层 |
| 6 | **授权决策审计级别** | 默认全量记录 | `kxed_audit_log` 的 `kind = "authz_decision"` 默认 100% 全量记录所有 `Allow`、`Deny` 与 `EvaluationError`（含双主体与策略 `@id`）；仅显式 `.public(...)` 免鉴权公开路由不走授权决策 |

以上 6 项设计决策均已确认，当前无未决架构分歧，设计已收敛，待确认即可进入编码实施。
