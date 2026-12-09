# Cedar 授权原型实测报告

> [!NOTE]
> 本文记录 `crates/authz-cedar-proto`（包名 `kxed-authz-cedar-proto`，分支 `feat/cedar-authz-prototype`，基线提交 `1bb327527`，测量日期 2026-12-08）对 `cedar-policy = "4.15.0"`（启用 `tpe` 特性）的实测结果，用于验证 [kxed 身份与授权整体重设计](AUTHZ-CEDAR-REDESIGN.md) 中的高风险路径。

## 1. 可行性结论与核心限制

**结论：Cedar 路线在 kxed 中可行，已通过全部 6 类场景、认证上下文护栏与真实 SQLite 逐行对拍验证，未出现阻塞级卡点。**

核心实测结果汇总：

| 验证维度 | 实测结果 | 结论 |
| --- | --- | --- |
| 启动期 Schema 校验 | 语法错、未知属性、类型不匹配、未知动作均在 `Validator::validate(ValidationMode::Strict)` 加载期拦截 | 满足早失败要求 |
| Fail-closed 运行时护栏 | `forbid` 出现 `i64` 溢出报错时，框架检查 `diagnostics().errors()` 强制拒绝，未放行 `permit` | 弥补了 Cedar 默认出错跳过语义 |
| 列表过滤（TPE -> `sea_query::Condition`） | 12 条边界数据、真实内存 SQLite 执行结果与逐行 `authorize` **100% 一致**；不可翻译节点一律拒译 | 单条判定与列表查询可做到同源 |
| Release 延迟 | 单次 `authorize` `21.29 ~ 32.28 us`；`compile_filter` `15.38 ~ 47.53 us` | 满足高频在线请求与列表过滤要求 |
| 依赖与编译增量 | `Cargo.lock` `+56`（外部依赖 `+55`）；原型 release 冷编译 `23.55s`、热编译 `0.18s` | 增量可控 |
| 核心接入代码量 | `src/` 共 6 文件、有效代码 `1,051` 行（其中 TPE 翻译器 `501` 行） | 框架内部维护成本可控 |

仍需关注的限制与边界：
- **`tpe` 仍为实验特性**：`cedar-policy 4.15.0` 的 `tpe` 不在 semver 稳定性保证内；依赖按正常 semver（`cedar-policy = { version = "4.15", features = ["tpe"] }`）随上游更新，防护完全依赖架构隔离（封装在 `plugins::auth::engine::filter` 单一内部模块）与 CI 全量 SQL 对拍测试门禁。
- **实体层级 `resource in Folder::"x"` 不直接下推**：若业务表无祖先闭包列，对非标量集合的 `BinaryOp::In` 必须拒绝翻译，防止语义漂移。
- **`PolicySet::from_str` 不自动映射 `@id`**：需框架层显式读取 `policy.annotation("id")` 还原可读策略名。

---

## 2. 依赖增量与 Release 编译耗时

### 2.1 依赖包数增量

依赖配置：`cedar-policy = { version = "4.15.0", features = ["tpe"] }`，复用 workspace 内的 `kxed-sea-orm`（`sqlx-sqlite`、`runtime-tokio-rustls`）、`serde`、`serde_json`、`thiserror`、`tokio`。

| 指标 | 基线（引入前） | 引入原型后 | 增量 |
| --- | ---: | ---: | ---: |
| `Cargo.lock` 总包数 | 793 | 849 | +56（含原型自身 1 个，外部依赖 +55） |
| `cargo metadata --format-version 1 --locked` 包数 | 730 | 789 | +59 |
| `default-features = false, features = ["tpe"]` 对比 | 793 / 730 | 849 / 789 | 0 差异（建议保留默认特性） |

新增 55 个外部 crate 按类别分布：
- **Cedar 核心（3）**：`cedar-policy 4.15.0`、`cedar-policy-core 4.15.0`、`cedar-policy-formatter 4.15.0`。
- **语法解析与图/格式化（14）**：`lalrpop`、`lalrpop-util`、`petgraph 0.7.1`、`pretty`、`ena`、`typed-arena`、`ascii-canvas`、`bit-set`、`bit-vec`、`string_cache`、`phf_shared`、`term`、`pico-args`、`rustc-literal-escaper`。
- **Schema / 序列化 / 宏工具（16）**：`schemars`（0.9 / 1.2）、`serde_with` / `serde_with_macros`、`darling` 系列、`educe`、`enum-ordinalize` 系列、`ref-cast` 系列、`dyn-clone`、`nonempty`、`smol_str`、`bs58`。
- **栈保护 / 集合 / Unicode（9）**：`stacker`、`psm`、`arrayvec`、`hashbrown 0.12.3`、`indexmap 1.9.3`、`linked-hash-map`、`linked_hash_set`、`unicode-script`、`unicode-security`。
- **时区与平台辅助（13）**：`jiff` 系列、`iana-time-zone` 系列、`android_system_properties`、`ar_archive_writer`、`object`、`windows-*`。

### 2.2 Release 编译耗时

测试环境：`rustc 1.98.1`，空 `target/release`，执行命令：`/usr/bin/time -p cargo build --release --locked -p kxed-authz-cedar-proto --timings`。

| 编译项 | Cargo 报告耗时 | `/usr/bin/time -p` |
| --- | ---: | --- |
| 原型 crate release 冷编译（含 `cedar-policy` + `kxed-sea-orm` + `sqlx-sqlite`） | 23.55s | `real 23.59s` / `user 251.50s` / `sys 12.88s` |
| 原型 crate release 热编译（无改动二次） | 0.18s | `real 0.22s` / `user 0.12s` / `sys 0.08s` |
| 对照基线：`kxed-core` release 冷编译 | 14.16s | `real 14.20s` / `user 111.90s` / `sys 11.48s` |

关键单 crate 编译耗时（摘自 `cargo --timings`）：`cedar-policy-core` `14.10s`（build-script `1.78s`）、`kxed-sea-orm` `8.36s`（已有）、`cedar-policy` `7.74s`（build-script `0.37s`）、`lalrpop` `4.07s`、`sea-query` `2.37s`（已有）、`cedar-policy-formatter` `2.22s`、`kxed-authz-cedar-proto` `1.35s`。多核并行下，引入 Cedar 对整仓冷编译的墙钟增量约 `10 ~ 15s`，热编译无感。

---

## 3. 接入代码量统计

原型实现位于 `crates/authz-cedar-proto/`，完整核心接入层仅 `1,051` 行有效代码：

| 文件 | 总行数 | 有效代码行数（非空非注释） | 职责 |
| --- | ---: | ---: | --- |
| `src/lib.rs` | 13 | 10 | 公共 API 导出 |
| `src/error.rs` | 23 | 16 | 统一错误类型 `AuthzError` |
| `src/schema.rs` | 209 | 175 | Rust 类型声明 -> Cedar JSON Schema 导出器 |
| `src/store.rs` | 212 | 176 | `EntityStore` trait、多级组继承闭包组装、`Context` 构造 |
| `src/engine.rs` | 211 | 173 | 启动期 `Validator` 校验、统一 `authorize`、fail-closed 护栏、`@id` 映射 |
| `src/filter.rs` | 577 | 501 | `PolicySet::tpe` 调用、`pst::Expr` -> `sea_query::Condition` 翻译器与 fail-closed 护栏 |
| **`src/` 合计** | **1,245** | **1,051** | 完整核心接入层 |
| 原型集成测试（`scenarios_and_parity`） | 901 | — | 6 类场景、认证上下文、负面测试与 SQLite 全量对拍 |
| 原型基准程序（`bench`） | 401 | — | SQL 样例输出与 Release 延迟基准 |

---

## 4. 生成 SQL 样例与 SQLite 全量对拍结果

验证命令：`cargo test --release --locked -p kxed-authz-cedar-proto`
结果：**7 passed, 0 failed（耗时 0.02s）**。在 12 条边界文档数据（覆盖多 `app`、`tenant`、`owner`、`scope`、`region`、`sensitivity`、`archived`、`tag` 为 `NULL` 与非 `NULL`）上，所有场景的真实内存 SQLite 查询结果集与逐行 `authorize` 结果集 **100% 逐行一致**。

原型基准程序 `bench` 输出的真实 SQL（`SqliteQueryBuilder`）：

1. **S1 带域 RBAC（`bob` 属于 `Group::"readers"`）**
   ```sql
   SELECT "id" FROM "documents" WHERE "app" = 'alpha' AND "tenant" = 't1'
   ```
2. **S2 多级组继承（`backend -> eng -> staff`）+ 一人多组（`backend` + `auditors`）+ `has`（`alice`）**
   ```sql
   SELECT "id" FROM "documents" WHERE ("app" = 'alpha' AND "tenant" = 't1' AND "sensitivity" <= 2) OR ("app" = 'alpha' AND "tag" IS NOT NULL)
   ```
3. **S3a `forbid` 护栏：排除归档文档（`alice`）**
   ```sql
   SELECT "id" FROM "documents" WHERE "app" = 'alpha' AND "tenant" = 't1' AND (NOT "archived" = TRUE)
   ```
4. **S3a `forbid` 护栏：停用用户静态折叠（`carol`，`active = false`）**
   ```text
   AlwaysDeny (命中恒真 forbid 策略: [s3-forbid-inactive-user])
   ```
5. **S4 资源属性范围过滤：`owner == principal` 或 `allowed_scopes` / `allowed_regions` 包含（`alice`）**
   ```sql
   SELECT "id" FROM "documents" WHERE ("app" = 'alpha' AND "scope" IN ('core', 'edge') AND "region" IN ('ap', 'eu')) OR "owner_id" = 'alice'
   ```
6. **S4 空集合边界折叠（`bob`，`allowed_scopes = []`）**
   ```sql
   SELECT "id" FROM "documents" WHERE "owner_id" = 'bob' OR ("app" = 'alpha' AND FALSE AND "region" IN ('ap'))
   ```
7. **S5a 服务委托调用（`Service::"worker-1"` + `context.actor == User::"alice"`）**
   ```sql
   SELECT "id" FROM "documents" WHERE "app" = 'alpha' AND "tenant" IN ('t1', 't2') AND "owner_id" = 'alice'
   ```
8. **S5b PAT 令牌能力缩权护栏（`auth_method == "pat"`，缺少 `"doc:delete"` scope）**
   ```text
   AlwaysDeny (命中恒真 forbid 策略: [s5b-forbid-pat-missing-delete-scope])
   ```
9. **S5c 敏感操作重认证护栏（`action == delete`，`recent_auth_secs = 120`，机密文档要求 `<= 60s`）**
   ```sql
   SELECT "id" FROM "documents" WHERE "owner_id" = 'alice' AND (NOT "archived" = TRUE) AND "sensitivity" < 3
   ```

可读性与索引友好度评估：
- 所有 SQL 均为扁平单表谓词，无冗余子查询，可直接命中 `app`、`tenant`、`owner_id`、`scope`、`region`、`sensitivity` 等常规索引。
- `sea_query` 对单条件 `NOT (sensitivity >= 3)` 自动做德摩根化简为 `"sensitivity" < 3`。
- 对静态恒假条件（如停用用户 S3a、PAT 越权 S5b），TPE 直接返回 `AlwaysDeny`，免去一次数据库查询。

---

## 5. 错误检出时机与 Fail-Closed 护栏实测

原型通过专门的负面测试用例验证了不同阶段错误的拦截位置：

| 错误类型 | 示例 | 检出时机 | 实测结果 |
| --- | --- | --- | --- |
| 策略语法错误 | `permit (principal action resource);`（缺少逗号） | 启动加载期（`PolicySet::from_str`） | 返回 `Err(AuthzError::PolicyParse(_))` |
| 引用未声明属性 | `resource.non_existent == "x"` | 启动校验期（`Validator::validate`） | 返回 `Err(AuthzError::PolicyValidation { .. })` |
| 属性类型不匹配 | `resource.sensitivity == "high"`（实际为 `Long`） | 启动校验期（`Validator::validate`） | 返回 `Err(AuthzError::PolicyValidation { .. })` |
| 引用未声明动作 | `action == Action::"publish"` | 启动校验期（`Validator::validate`） | 返回 `Err(AuthzError::PolicyValidation { .. })` |
| `forbid` 运行时求值报错 | `forbid` 内发生 `i64::MAX + 1` 溢出 | 运行期（`authorize` / `compile_filter`） | `authorize` 命中 `diagnostics().errors()` 强制返回 `DenyReason::EvaluationError`；`compile_filter` 命中 `error_forbids()` 返回 `Err(AuthzError::FilterTranslationDenied(_))` |
| 不可翻译残差节点 | `like` 通配、未映射列属性、算术表达式残差、嵌套 `has` | 运行期（`compile_filter`） | 返回 `Err(AuthzError::FilterTranslationDenied(_))`，拒绝生成放宽的 SQL |

---

## 6. Release 模式延迟基准

执行命令：`cargo run --release --locked -p kxed-authz-cedar-proto --example bench`（每场景预热 200 次、正式迭代 2,000 次；计时包含 `EntityStore` 多级祖先闭包组装、`Request` / `PartialRequest` Schema 校验与完整求值或 SQL 条件生成）。

| 场景 | 迭代数 | Avg | P50 | P95 | P99 |
| --- | ---: | ---: | ---: | ---: | ---: |
| `authorize`：S1 带域 RBAC | 2,000 | 21.29 us | 21.04 us | 31.17 us | 31.88 us |
| `authorize`：S3 多组继承 + `forbid` | 2,000 | 22.12 us | 21.58 us | 24.71 us | 27.92 us |
| `authorize`：S5 PAT + `recent_auth` | 2,000 | 32.28 us | 32.12 us | 35.46 us | 40.67 us |
| `compile_filter`（TPE -> SQL）：S1 带域 RBAC | 2,000 | 15.38 us | 15.21 us | 17.29 us | 28.46 us |
| `compile_filter`（TPE -> SQL）：S2 多组继承 + `has` | 2,000 | 31.98 us | 31.46 us | 34.58 us | 39.96 us |
| `compile_filter`（TPE -> SQL）：S3a `forbid` 残差 | 2,000 | 30.61 us | 30.33 us | 32.21 us | 37.58 us |
| `compile_filter`（TPE -> SQL）：S4 集合 + `owner` | 2,000 | 30.51 us | 30.25 us | 32.71 us | 35.25 us |
| `compile_filter`（TPE -> SQL）：S5a 服务委托 | 2,000 | 42.53 us | 42.29 us | 43.33 us | 47.46 us |
| `compile_filter`（TPE -> SQL）：S5c 敏感操作护栏 | 2,000 | 47.53 us | 47.17 us | 49.38 us | 55.38 us |

单次判定与列表编译均稳定在 15 ~ 55 微秒级，相比一次网络往返或数据库查询（毫秒级）开销占比不到 5%。

---

## 7. `cedar-policy 4.15.0` 与 `tpe` 实测发现与已知问题

1. **`tpe` 为实验特性，无 semver 稳定性保证**
   - `PartialRequest`、`PartialEntities`、`TpeResponse` 与 `pst::Expr`（`#[non_exhaustive]`）在补丁版本中也可能调整签名。
   - **架构应对**：采用正常 semver 依赖（`cedar-policy = { version = "4.15", features = ["tpe"] }`，不锁定小版本），将所有 `cedar-policy` 与 `pst` 依赖严格隔离在 `plugins::auth::engine::filter` 单一内部模块，对外只暴露 `core::auth` 框架类型，并由 CI 全量 SQL 对拍测试门禁在每次依赖更新时验证行为一致。
2. **`PolicySet::from_str` 不会用 `@id("...")` 覆盖 `PolicyId`**
   - 批量加载 `.cedar` 文本时，Cedar 默认分配 `policy0`、`policy1` 作为 `PolicyId`，诊断里的 `reason()` 返回的也是 `policy1` 而非注解值。
   - **架构应对**：正式引擎须统一经 `policy_set.policy(pid).and_then(|p| p.annotation("id"))` 映射可读策略名（或在加载期拆单条显式命名），确保拒绝原因与审计日志具备可读性。
3. **原生求值报错跳过策略（含 `forbid`）**
   - 例如 `forbid` 内的整数溢出可通过 `ValidationMode::Strict`，但运行期跳过会导致 `permit` 生效。
   - **架构应对**：`authorize` 遇 `diagnostics().errors()` 非空即拒绝；`compile_filter` 遇 `error_forbids()` 或 `error_permits()` 非空即拒绝翻译。
4. **`pst::Expr::HasAttr` 支持链式属性**
   - `HasAttr.attrs` 是 `nonempty::NonEmpty<SmolStr>`（支持 `a has b.c`）。翻译器仅应下推单层 `resource has col` 为 `col IS NOT NULL`，嵌套属性必须 fail-closed 拒绝。
5. **非标量 `BinaryOp::In` 不可直接下推为 `=`**
   - Cedar 中 `resource in Folder::"x"` 表示实体祖先闭包归属；若表内没有预先展开闭包，直接下推 `id = 'x'` 会导致错误结果。翻译器只应允许标量集合成员检查（`Set.contains(resource.col)` 与 `resource.col in [...]`），其余 `In` 一律拒译。
6. **`PartialRequest` 要求 `Context` 全已知或全未知**
   - 不支持半已知 `Context`。在 kxed 的 HTTP / RPC / Livecell 入口中，认证上下文（`actor`、`auth_method`、`token_scopes`、`recent_auth_secs`）在请求进入时已全部确定，天然满足该约束，并能让 TPE 直接折叠出 `AlwaysDeny`（如 S5b）。
7. **空集合折叠可进一步化简**
   - 当 `principal.allowed_scopes` 为空集时，TPE 保留 `[].contains(resource.scope)`，原型将其翻译为 `FALSE`（如 S4 的 `"app" = 'alpha' AND FALSE AND "region" IN ('ap')`）。结果 100% 正确，正式版可在翻译器末尾增加一层简单布尔常量折叠（`x AND FALSE => FALSE`、`x OR FALSE => x`）进一步精简 SQL。

---

## 8. 对重设计架构的验证反馈

对照 [kxed 身份与授权整体重设计](AUTHZ-CEDAR-REDESIGN.md)，原型实测给出四项直接反馈：

1. **证实「认证上下文入 Cedar」设计成立**：PAT 能力收窄（S5b）、敏感操作重认证（S5c）与服务委托（S5a）放入 `Context` 后，不仅能在单条判定生效，还能在 TPE 列表过滤阶段直接折叠为 `AlwaysDeny` 或下推为精确 SQL 条件（如 S5c 自动过滤掉 `sensitivity >= 3` 的机密记录），无需在业务层写重复判断。
2. **确认「Rust 类型生成 Schema」开发成本低**：原型 `src/schema.rs` 仅 `175` 行有效代码即可产出完整 Cedar JSON Schema，正式版在 `kxed-macros` 增加派生宏后，默认层应用可零手写 Schema 与零手写 Cedar。
3. **补充两项正式版实现细节**：
   - 策略加载器必须强制要求每条策略带唯一 `@id`（或在 Rust 预设生成器自动赋予确定性 ID），并在诊断与审计输出统一使用映射后的 `@id`。
   - 翻译器在 `sea_query::Condition` 输出前增加布尔常量折叠（清理空集合折叠产生的 `AND FALSE`），并在 MySQL / TiDB 集成测试中补充 `NULL` 列在 `!=` 与 `NOT (...)` 下的对拍用例。
4. **验证了依赖隔离策略的必要性**：`cedar-policy` 带来 `+55` 个外部 crate 与约 `10 ~ 15s` 冷编译增量，将其留在 `plugins::auth::engine`（作为 `plugins::auth` 的可选 feature），可确保不启用授权引擎的轻量 kxed 应用零编译增量。
