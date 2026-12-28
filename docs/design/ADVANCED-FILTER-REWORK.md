# 后台列表高级筛选改为应用自定业务表单

后台列表删除「用户自选列、操作符与全部/任一逻辑」的通用条件构造器（`FilterBuilder` / `FilterCondition` / `FilterMatch`）。高级搜索改为由应用按业务声明固定表单（分组、页签与具体业务控件），`kxed` 只在下层提供表单容器与常用筛选控件、筛选值解析校验、URL 状态与分页联动、SQL/SeaORM 安全下推帮助和权限 `FilterPlan` 合并。

## 1. 现状与边界

当前 `crates/livecell` 存在两套并行的列表筛选机制：

1. **固定业务筛选（保留）**：`TableFilter` 体系（`SelectFilter`、`TextFilter`、`DateRangeFilter`、`NumberRangeFilter`、`TernaryFilter`、`CompositeFilter`、`CustomFilter`），值进入 `TableQuery.filters`（URL 键 `<表>_f_<键>`），排布支持 `FiltersLayout::{Panel, Query, Light, Bar}`。
2. **通用条件构造器（删除）**：用户可动态增删「列 + 操作符 + 值」行并切换 `AND`/`OR` 的规则构造器，横跨 SDUI 组件、状态、URL、内存数据源与 SeaORM 下推。

| 层次 | 仅服务于通用条件构造器的模块与 API（删除） | 下层通用能力（保留或演进） |
| --- | --- | --- |
| SDUI 筛选声明 | `sdui::table::filter::field`（`FilterBuilder`、`FilterField`、`FilterFieldKind`）；`FilterBar::{builder, advanced_modal}`、`Table::{filter_builder, advanced_filter_modal}`、`QueryFilter::{builder, advanced_modal}`、`BarFilter::builder` | `TableFilter`、`PreparedFilter`、`FilterBar::{basic, advanced, filter}`、各内置筛选器与 `options_async` 缓存 |
| SDUI 渲染与样式 | `sdui::table::filter::layout::{builder, builder_value}`；`modal.rs` 中的构造器主体；`chips.rs` 中的 `conditions` 渲染；`filter-advanced.css` 中 `.kxed-filter-builder*`；`buttons.css` 中 `.kxed-filter-builder-remove` | `kxed-filter-modal` 弹窗壳（演进为承载业务高级搜索表单）；`bar.rs`、`query.rs`、`light.rs`、Active Chips 胶囊条 |
| 状态、能力与 URL | `sdui::table::query::filter`（`FilterCondition`、`MAX_FILTER_RULES` 及 `TableQuery` 上的 `conditions` / `filter_match` 9 个方法）；`TableCapabilities` 中 `advanced_filters` / `allow_filter_or` / `max_filter_conditions`；`sdui::table::state::filter_rules`；`sdui::table::url::filter_rules`（`<表>_fc`、`<表>_fm`） | `TableQuery.filters`、`TableCapabilities.filters` / `composite_groups`、`TableState` 草稿态（`draft_<键>` / `FILTER_SUBMIT` / `FILTER_RESET`）、`TableUrl` 编解码与分页重置 |
| 数据源与 SQL 下推 | `MemoryRecords` 中 `conditions_match` / `condition_matches`；`ProcedureRecords::list_input` 写入 `filter_rules`/`filter_match`；`SeaOrmStore` 中 `conditions_filter`、`single_condition_of`、`in_condition`、`with_allow_filter_or`、`with_max_filter_conditions`；`many_to_many` 中 `conditions` 分支；`ColumnRule::filter_ops` 与 `ColumnFilterOps` | `SeaOrmStore` 扁平筛选下推（`column_filter`、`flat_suffix_condition`）、`ColumnRule::{filterable, filterable_exact, filterable_range, filterable_prefix, filterable_contains, indexed}`、`with_strict_indexed_filters`、`with_custom_filter(_for)`、`escape_like` / `like_prefix_pattern` / `like_contains_pattern`、UTC 日期半开区间换算 |
| 权限过滤 | 无直接绑定 | `kxed_core::auth::FilterPlan`、`fly::resource::plan_list_filter`、`DataScope::restrict`（在 `SeaOrmStore::list_scoped` 外层始终与业务条件 `AND` 合并） |
| 跨包边界 | `kxed_core::FilterOp::i18n_key()`（仅 livecell 构造器调用） | `kxed_core::{FilterOp, FilterMatch}` 仍用于 `kxed_runtime::procedure::ListInput` 与 `kxed_plugins::seaorm::procedure::list`，保留在 `kxed_core`，仅从 `livecell::sdui` 移出重导出 |

## 2. 新模型设计

### 2.1 选型原则：多数列表只用简单筛选

列表顶部的全局搜索（`Table::searchable()`）、四套筛选排布（`Panel`、`Query`、`Light`、`Bar`）、基础/次高频固定筛选（`FilterBar::basic`、`FilterBar::advanced`）与 Active Chips 胶囊条全部保持不变。

迁移和新建列表时**不要把旧的 `FilterBuilder` 机械换成一张大表单**。只有 3 到 6 个常规筛选项的资源直接用顶部简单筛选（`FilterBar::basic` / `FilterBar::advanced`）即可；只有业务上确实需要多维组合、按业务域分组、分页签或批量输入查询的列表（例如会员、转化、存款、订单明细等）才声明 `AdvancedSearch`，字段按业务含义与使用场景组织，不照搬数据库列清单。

### 2.2 业务高级搜索表单（`AdvancedSearch`）与 UI 摆放解耦

业务字段多、需要按业务分组或分页签查询的列表，通过 `AdvancedSearch` 声明一张固定业务表单。表单声明与 UI 摆放位置解耦：

- **挂在表格工具条**：通过 `FilterBar::advanced_search(...)` 或 `Table::advanced_search(...)` 挂载；默认居中宽弹窗（`.modal()`，复用 `kxed-filter-modal` 与 `kxedDrawer` 焦点管理，桌面宽度 `min(58rem, ...)`），也可切换为右侧抽屉 `.drawer()`（边看结果边调条件）或表格上方内联卡片 `.inline()`。
- **独立摆放在页面任意位置**：使用 `AdvancedSearchPanel::make(&state, search)` 把表单直接渲染在列表外的任意区块（如独立折叠卡、页头统计区下方或侧栏），与 `Table` / `List` 共享同一个 `TableState`（或 `FilterState`）的草稿、URL 状态和提交事件，不绑死在表格弹窗中。
- **单一数据源与零重复声明**：`AdvancedSearch` 的布局容器（`FilterSection`、`SearchTabs`/`SearchTab`）直接容纳实现了 `TableFilter` 的业务控件。`Table::capabilities()`（含非 URL 键标记）、`ListPage` 的 `options_async` 并发预取、Active Chips 胶囊条与角标计数全部从这棵树自动收集，应用不需要把字段键再写一遍。
- **草稿与分页联动**：高级搜索内所有控件自动工作在草稿模式（`$table.<表>.draft_<键>`），修改时不触发查询；点「搜索」一次性并入 `TableQuery.filters`、清草稿、重置分页到第 1 页、关闭弹层并重载；点「重置」恢复 `defaults`。
- **`BatchTextFilter` 不进 URL 时的翻页与导出联动（`<表>_fref` 短句柄）**：
  - `BatchTextFilter` 默认标记 `off_url`（任意单值编码超过 2048 字节也会自动转入快照），不直接拼入 URL 以避免 414 URI Too Long。
  - 编码地址栏、翻页链接、排序链接与导出链接时，框架将当前非 URL 条件写入服务端 `FilterSnapshotStore`（按 `viewer_scope` = `tenant + subject` 隔离，使用进程随机密钥 `blake3::keyed_hash` 去重，默认 30 分钟 TTL），URL 只附带 32 字节十六进制短句柄 `<表>_fref=<token>`。
  - 翻页、排序、浏览器回退及独立导出路由（`/export?...&<表>_fref=...`）通过 `TableState::read_location` 按当前 `viewer_scope` 自动回填同一批条件；若导出时 `fref` 已过期、已驱逐或属于他人（`TableState::has_missing_filter_ref()`），导出执行 **fail-closed 拒绝**（返回 `fly-export-filter-expired` 提示重新搜索），绝不退化为全表导出。多副本部署需开启会话粘滞，或将长条件改为共享会话外存。

#### 框架新增与补齐的筛选控件

| 控件 / 布局 | 用途 | URL / 键约定 |
| --- | --- | --- |
| `AdvancedSearch` | 业务高级搜索表单根容器，支持 `.title(...)`、`.modal()` / `.drawer()` / `.inline()`、`.section(...)`、`.tabs(...)`、`.filter(...)`、`.full_width(...)` | 聚合子项全部键与 `off_url` 键 |
| `AdvancedSearchPanel` | 独立渲染载体，把 `AdvancedSearch` 摆放在页面任意位置并与表格共享 `TableState` | 共享 `TableState` 的 URL 与 `<表>_fref` |
| `FilterSection` | 业务分组（标题、可选说明、默认 2 列栅格、支持某项 `.full_width()` 跨两列） | 聚合子项全部键 |
| `SearchTabs` / `SearchTab` | 表单内纯客户端零往返页签（如「注册登录信息」「财务信息」），全部面板均渲染进 DOM，切换页签不丢草稿 | 聚合各页签子项键 |
| `DateFilter`（新增） | 单日选择器（如「会员生日」「账期日」），补齐仅有 `DateRangeFilter` 的缺口 | `<key>`（`YYYY-MM-DD`） |
| `BatchTextFilter`（新增） | 多行文本框，用于逗号/换行分隔的批量账号、ID、手机号查询，支持 `.max_items(10_000)`、`.placeholder(...)`、`.rows(...)`，默认 `off_url` 经 `<表>_fref` 保持翻页与导出一致 | `<key>`（经 `<表>_fref` 短句柄传递） |
| `CompositeFilter::radio()`（增强） | 在现有下拉切换维度外新增单选按钮行模式（上方一行 `Radio` 切维度 + 下方全宽控件，可配 `BatchTextFilter`） | 选中子控件的键；切维度自动清理兄弟维度草稿 |
| `CustomFilter::bound`（已有） | 任意自定义多控件组合（例如一行并排「操作系统 + 注册方式」两个下拉） | 由调用方声明 `keys` |

#### 下层逻辑与 SQL 帮助函数

1. **前后端共享类型化筛选键（`crates/livecell/src/sdui/table/query/keys.rs`）与值解析（`values.rs` / `ranges.rs`）**
   - 零开销 `Copy` 常量键：`FilterKey::new(name)`（`str`/`text`/`bool`/`i64`/`u64`/`f64`/`strings`/`date`）、`DateRangeKey::new(base)`（自动展开 `<base>_from`、`<base>_to`，`read` / `read_in_tz` 按 `ViewerTimezone` 换算 UTC 半开区间）、`NumberRangeKey::new(base)`（自动展开 `<base>_min`、`<base>_max`，`read_i64` / `read_f64` 校验 `min <= max`）与 `BatchKey::new(name, max_items)`（`read` 拆分逗号/中文逗号/换行并保序去重）。
   - 键集合展开：`FilterKeySet` trait（`expand_keys(&self) -> Vec<String>`）统一支持字符串、四类类型化键、切片、定长数组、`Vec` 及 2~4 元组，传给后端 `FilterStage` / `with_query_filter` 时自动展开区间后缀并保序去重。
   - UI 控件对齐：`SelectFilter`、`TextFilter`、`TernaryFilter`、`DateFilter`、`DateRangeFilter`、`NumberRangeFilter`、`BatchTextFilter` 均提供 `for_key(...)` 构造入口（`BatchTextFilter::for_key` 自动同步 `max_items`），编译期消除 UI 键名与后端查询键漂移。
   - 直接读取方法：`TableQuery` 同时提供 `filter_str`、`filter_text`、`filter_bool`、`filter_i64`、`filter_u64`、`filter_f64`、`filter_strings`、`filter_batch`、`filter_date`、`filter_date_range(_in_tz)` 与 `filter_number_range_{i64,f64}`。
2. **SQL / SeaORM 查询层、可复用漏斗单元与防爆仓（`crates/livecell/src/fly/seaorm/`）**
   - UI 按业务域组织控件，底层数据往往横跨多张表：例如在用户列表或工单列表上按「已购商品 SKU + 下单时间」查用户，实际要经过商品、订单明细与订单表收窄 `user_id`。
   - **可跨列表复用的业务域漏斗单元 `FilterStage`**：商品域只需写一次 `bought_product_stage(owner_user_id_col)`，声明 `FilterStage::keys((PRODUCT_SKU, BOUGHT_AT))` 与同步或异步逻辑。前端可把对应控件放在用户高级搜索弹窗，也可放在独立 `AdvancedSearchPanel`；后端在用户列表挂 `with_filter_stage(bought_product_stage(users::Column::Id))`，在工单列表挂 `with_filter_stage(bought_product_stage(tickets::Column::UserId))`，一行复用。
   - **链式候选集漏斗与交集短路（`FunnelCtx` / `FunnelOutcome` / `NarrowIds`）**：多个异步阶段按注册顺序运行。上游通过 `FunnelOutcome::narrow(col, values, max_ids, chunk_size)` 返回候选集后，下游从 `FunnelCtx::narrowed_ids` / `narrowed_i64` / `narrowed_strings` 直接读取上一阶段结果进一步收窄；连续同列阶段自动取交集，任一阶段产出空集或交集为空立即短路返回空 `RecordPage`（`total = 0`），跳过后续阶段与主表查询，最终由管线统一生成一次分片 `IN` 下推主表。
   - **高基数防爆仓与下推优先级**：`FunnelOutcome::narrow` 与 `FunnelOutcome::from_in_values_bounded` 均执行保序去重与上限校验，命中数超 `max_ids` 时拒绝查询并返回三语错误键 `fly-filter-funnel-too-broad`。同库跨表查询优先用 `exists_subquery` / `not_exists_subquery` / `in_subquery` 直接留在数据库内执行，仅跨库、外部索引或分阶段裁剪时走候选 ID 漏斗。
   - **底层辅助与兼容入口**：保留单列扁平下推、`with_strict_indexed_filters()` 与 `with_custom_filter(_for)`；`with_query_filter` 与 `with_async_query_filter` 均升级为接收 `impl FilterKeySet`；`fly::seaorm` 与 `fly::seaorm::filter_helpers` 同步导出 `FilterStage`、`FunnelCtx`、`FunnelOutcome`、`NarrowIds`、`QueryFunnel<E>`（手写 `Select<E>` 可调用 `stage_sync` / `stage_async` / `stage_with_context` / `apply_stage` / `into_select`）、`in_values_chunked`（默认 `DEFAULT_IN_CHUNK_SIZE = 500`）、`date_range_utc`、`date_range_unix_secs`、`number_range`、`eq_if_some`、`prefix_if_some`、`contains_if_some`、`escape_like` 与 `require_at_most_one_group`。
   - **权限隔离边界**：`plan_list_filter` 生成的权限条件经 `DataScope::restrict` 传入 `SeaOrmStore::list_scoped`，在最外层与业务条件、漏斗结果及分片 `IN` 始终以 `AND` 合并，无法绕过租户与行级隔离。

### 2.3 API 草图与 `gw-igaming` 会员列表改写示例

对应业务高级搜索目标布局与 `gw-igaming` 会员列表：

```rust
const TARGET_ALIAS: FilterKey = FilterKey::new("target_alias");
const PLATFORM: FilterKey = FilterKey::new("platform");
const STATUS: FilterKey = FilterKey::new("status");
const BIRTHDAY: FilterKey = FilterKey::new("birthday");
const REGISTER_IP: FilterKey = FilterKey::new("register_ip");
const USERNAMES: BatchKey = BatchKey::new("usernames", 10_000);
const USER_IDS: BatchKey = BatchKey::new("user_ids", 10_000);
const PHONES: BatchKey = BatchKey::new("phones", 10_000);
const INVITER_CODES: BatchKey = BatchKey::new("inviter_codes", 10_000);
const REGISTERED_AT: DateRangeKey = DateRangeKey::new("registered_at");
const LAST_LOGIN_AT: DateRangeKey = DateRangeKey::new("last_login_at");
const TOTAL_DEPOSIT: NumberRangeKey = NumberRangeKey::new("total_deposit");

let batch_lookup = CompositeFilter::make("member_lookup")
    .radio()
    .option(BatchTextFilter::for_key(USERNAMES).label("会员账号").placeholder("多个账号用英文逗号隔开，最多支持10000个"))
    .option(BatchTextFilter::for_key(USER_IDS).label("会员ID"))
    .option(BatchTextFilter::for_key(PHONES).label("手机号"))
    .option(BatchTextFilter::for_key(INVITER_CODES).label("邀请码"));

let advanced = AdvancedSearch::new()
    .title("高级搜索")
    .section("会员基本信息", |s| {
        s.columns(2)
            .filter(SelectFilter::for_key(TARGET_ALIAS).label("目标站点").options_async(load_targets))
            .full_width(batch_lookup)
            .filter(SelectFilter::for_key(PLATFORM).label("平台").options(platform_options()))
            .filter(SelectFilter::for_key(STATUS).label("账号状态").options(status_options()))
            .filter(DateFilter::for_key(BIRTHDAY).label("会员生日"))
    })
    .section("其他信息", |s| {
        s.description("按业务分块筛选").tabs("member_extra", |t| {
            t.tab("注册登录信息", |g| {
                g.columns(2)
                    .filter(DateRangeFilter::for_key(REGISTERED_AT).label("注册时间").viewer_time_zone())
                    .filter(TextFilter::for_key(REGISTER_IP).label("注册IP").exact().trim())
                    .filter(DateRangeFilter::for_key(LAST_LOGIN_AT).label("最后登录时间").viewer_time_zone())
            })
            .tab("财务信息", |g| {
                g.columns(2)
                    .filter(NumberRangeFilter::for_key(TOTAL_DEPOSIT).label("累计充值").unit("元"))
            })
        })
    });

let filter_bar = FilterBar::new()
    .query()
    .basic(SelectFilter::for_key(PLATFORM).label("平台").options(platform_options()))
    .basic(TextFilter::for_key(TARGET_ALIAS).label("目标站点").exact())
    .basic(TextFilter::make("user_idx").label("会员 ID").exact())
    .advanced_search(advanced);
```

查询层消费（使用同一批类型化键，配合 `FilterStage` 或手写 `Select<E>`）：

```rust
let member_stage = FilterStage::keys((PLATFORM, TARGET_ALIAS, USER_IDS, REGISTERED_AT))
    .with_sync(|_viewer, query| {
        let mut cond = Condition::all();
        if let Some(platform) = PLATFORM.str(query) {
            cond = cond.add(member::Column::Platform.eq(platform));
        }
        if let Some(target) = TARGET_ALIAS.str(query) {
            cond = cond.add(member::Column::TargetAlias.eq(target));
        }
        let user_ids = USER_IDS.read(query)?;
        if !user_ids.is_empty() {
            cond = cond.add(in_values_chunked(member::Column::UserIdx, user_ids, 500));
        }
        if let Some(range) = REGISTERED_AT.read(query)? {
            cond = cond.add(date_range_utc(member::Column::RegisteredAt, range));
        }
        Ok(Some(cond))
    });
```

跨列表复用业务域漏斗（以「用户 / 订单 / 商品」为例）：

```rust
pub const PRODUCT_SKU: FilterKey = FilterKey::new("product_sku");
pub const BOUGHT_AT: DateRangeKey = DateRangeKey::new("bought_at");

/// 商品域写一次，用户列表与工单列表各自绑定外键列复用。
pub fn bought_product_stage<C: ColumnTrait + Copy + Send + Sync + 'static>(
    owner_user_id_col: C,
) -> FilterStage {
    FilterStage::keys((PRODUCT_SKU, BOUGHT_AT)).with_async(
        move |ctx: FunnelCtx, _viewer, query| async move {
            let Some(sku) = PRODUCT_SKU.str(&query) else {
                return Ok(FunnelOutcome::Pass);
            };
            let range = BOUGHT_AT.read(&query)?;
            let prior = ctx.narrowed_i64();
            let user_ids = query_buyers(ctx.db(), sku, range, prior.as_deref()).await?;
            FunnelOutcome::narrow(owner_user_id_col, user_ids, 5_000, 500)
        },
    )
}

// 后端分别挂到用户列表和工单列表：
// user_store.with_filter_stage(bought_product_stage(users::Column::Id));
// ticket_store.with_filter_stage(bought_product_stage(tickets::Column::UserId));
```

## 3. 删除清单与旧 URL 处理

### 3.1 删除清单

| 类别 | 具体项 |
| --- | --- |
| 整文件删除 | `sdui::table::filter::field`、`sdui::table::filter::layout::{builder, builder_value}`、`sdui::table::query::filter`、`sdui::table::state::filter_rules`、`sdui::table::url::filter_rules`、`sdui::table::tests::filter_rules`（原 `crates/livecell/src/sdui/table/` 下对应 7 个源文件） |
| 公开类型与重导出删除 | `FilterBuilder`、`FilterField`、`FilterFieldKind`、`FilterCondition`、`MAX_FILTER_RULES`、`KEY_FILTER_RULES`、`KEY_FILTER_MATCH`、`DRAFT_CONDITIONS_PREFIX`、`DRAFT_FILTER_MATCH`、`FILTER_ADD_CONDITION`、`FILTER_REMOVE_CONDITION`、`FILTER_CLEAR_CONDITIONS`；从 `livecell::sdui` 移出 `FilterOp`、`FilterMatch` 重导出；删除 `kxed_core::FilterOp::i18n_key`；删除 `fly::seaorm::ColumnFilterOps` |
| 配置与方法删除 | `FilterBar::{builder, advanced_modal}`、`Table::{filter_builder, advanced_filter_modal}`、`QueryFilter::{builder, advanced_modal}`、`BarFilter::builder`、`TableQuery::{conditions, filter_match, set_conditions, add_condition, remove_condition, clear_conditions, set_filter_match, with_condition, with_filter_match}`、`TableCapabilities::{advanced_filter, with_allow_filter_or, with_max_filter_conditions, allows_advanced_filter, allowed_filter_ops, advanced_filter_fields, allows_filter_or, max_filter_conditions}`、`TableState::clear_condition_url`、`SeaOrmStore::{with_allow_filter_or, with_max_filter_conditions}`、`ColumnRule::filter_ops` |
| `FilterTexts` 字段删除（10 个） | `match_all`、`match_any`、`add_condition`、`remove_condition`、`clear_conditions`、`empty_conditions`、`field`、`operator`、`value`、`value_to` |
| i18n 文案键删除（24 个 × 3 语言：`zh-CN.ftl` / `en.ftl` / `hi.ftl`） | `sdui-filter-{match-all, match-any, add-condition, remove-condition, clear-conditions, empty-conditions, field, operator, value, value-to, values-placeholder}` 与 13 个 `sdui-filter-op-*` |
| CSS 删除 | `crates/livecell/web/src/patterns/filter-bar/filter-advanced.css` 中 `.kxed-filter-builder*` 全部规则；`crates/livecell/web/src/components/button/buttons.css` 中 `.kxed-filter-builder-remove` |
| 测试与文档更新 | 删除或重写 `crates/livecell/src/sdui/table/tests/filter_bar.rs`、`crates/livecell/src/sdui/table/records/memory/tests.rs`、`crates/livecell/src/fly/seaorm/tests/{filters.rs, filter_scalar.rs}`、`crates/livecell/src/fly/resource/pages/list/tests_async_options.rs`、`crates/livecell/web/src/patterns/filter-bar/__tests__/filter-form.browser.test.mjs`、`crates/livecell/web/tests/integration/{overlay-focus, overlay-polish, morph-component-swap}.browser.test.mjs`、`crates/core/src/handler/pagination/tests.rs` 中的旧构造器用例；同步更新 `crates/livecell/docs/{SDUI-TABLES.md, FLY.md}` 与 `CHANGELOG.md` |

### 3.2 旧 URL 书签处理

- 不做兼容层、不翻译旧 `<表>_fc` / `<表>_fm` 条件。
- `TableUrl::decode` 直接忽略 `<表>_fc` 与 `<表>_fm`，查询回落到 `defaults`（其他合法参数如 `<表>_f_*`、`search`、`sort`、`page` 正常生效）。
- `TableUrl::owns` 仍把本表命名空间下的 `fc`、`fm` 视为已归属历史参数且 `own_pairs` 不再写出，用户一旦翻页、排序或再次查询即自动从地址栏清除废弃参数。

## 4. 消费方影响（`growth-workspace` 9 个 `gw-*`）

扫描 `/Users/xiaobai/Code/SuperAnything/growth-workspace/apps/gw-*`（截至 2026-12-18）结果如下，共 8 个后台应用、78 处 `FilterBuilder` 声明受影响（`gw-gamestore` 为 0，`gw-gamestore-app` 非 Rust 后台）：

| 应用 | `FilterBuilder` 数量 | 涉及资源 / 文件 | 额外受影响的下层代码 | 建议改写方式 |
| --- | ---: | --- | --- | --- |
| `gw-igaming` | 19 | `src/admin/filters.rs`（会员、充值、调用记录、发件箱、注册、操作、出款、人工上分、幸运奖励、隔离充值、健康度、同步状态、导出任务、目标站点、执行器、出口、API 客户端、令牌、订阅） | `members.rs` 手写 `conditions()`；`client_relations.rs` 单测；14 个 store 文件 `with_allow_filter_or` | 会员/流水等复杂表改用 `AdvancedSearch` 业务表单；其余简单表直接删 `advanced_modal` 保留固定 `basic`/`advanced`；删 `with_allow_filter_or` |
| `gw-isobay` | 16 | `src/admin/resources/*.rs`（16 个资源：5 处 `advanced_modal` + 11 处 `builder`） | `src/admin/resources/mod.rs` 手写 `conditions()` 解析；8 个资源 `ColumnRule::filter_ops` 与 `with_allow_filter_or` | 删 `FilterBuilder`、`filter_ops`、`with_allow_filter_or` 与 `src/admin/resources/mod.rs` 条件解释器；复杂资源按业务换 `AdvancedSearch` |
| `gw-attr` | 12 | `list_filters.rs`（7 个）+ `channels.rs`、`conversion_report_state.rs`、`pitchers.rs`、`profiles.rs`、`unrouted_events.rs` | 10 个文件 `with_allow_filter_or`；`sink_reported_relation.rs` 用 `FilterCondition` 拼跳转 URL | 删 `FilterBuilder` 与 `with_allow_filter_or`；`sink_reported_relation.rs` 改用 `TableQuery::with_filter` 拼 URL；报表/归因表按需加 `AdvancedSearch` |
| `gw-tg` | 10 | `src/admin/resources/*.rs`（10 个资源视图） | `src/admin/resources/mod.rs` 手写 `conditions()` 解析 | 删 `advanced_modal` 与 `src/admin/resources/mod.rs` 条件解释器；保留固定筛选，复杂表按需换 `AdvancedSearch` |
| `gw-miniapp-shubh-oracle` | 8 | `ai_readings`、`draws`、`gates`、`luck_urls`、`materials`、`players`、`rewards`、`settings` | 8 个文件 `ColumnRule::filter_ops` 与 `with_allow_filter_or` | 全部为小型运营表，直接删 `advanced_modal`、`filter_ops`、`with_allow_filter_or`，保留固定筛选即可 |
| `gw-analytics` | 7 | `daily_rollups`、`event_definitions`、`events`、`ingest_rules`、`projects`、`property_definitions`、`user_profiles` | `src/admin/resources/mod.rs` 中 `apply_an_filters` 的 `conditions()` 分支 | 删 `advanced_modal` 与 `apply_an_filters` 条件分支；事件明细/用户画像可改用 `AdvancedSearch` + 框架 SQL 帮助函数 |
| `gw-hub` | 3 | `employees_view.rs`、`groups_view.rs`、`telegram_auth.rs` | `helpers.rs`、`employees.rs`、`groups.rs`、`iam_apps.rs` 读取 `conditions()` | 删 `advanced_modal` 与 `helpers.rs` 条件求值；员工管理等改为固定业务 `AdvancedSearch` |
| `gw-binedge` | 3 | `customers.rs`、`files.rs`、`src/admin/scans/table.rs` | `files.rs`、`scans.rs` 读取 `conditions()` | 删 `advanced_modal` 与 `conditions()` 分支，改读固定业务筛选键 |
| `gw-gamestore` | 0 | 全部仅用 `Table::filter(SelectFilter::make(...))` | 无 | 无需代码改动，随 workspace 升锁即可 |

## 5. 实施顺序与验收标准

1. **阶段一（本仓库 `kxed`）**：
   - 删除第 3 节清单中的通用条件构造器全部代码、文案键、CSS 与旧测试。
   - 新增 `AdvancedSearch`（分组、页签、居中宽弹窗）、`DateFilter`、`BatchTextFilter`、`CompositeFilter::radio()`、大批量不进 URL 保护。
   - 新增类型化筛选键（`FilterKey` / `DateRangeKey` / `NumberRangeKey` / `BatchKey`、`FilterKeySet` 与 UI `for_key(...)`）、`TableQuery` 类型化值解析、`FilterStage` 跨列表复用、`FunnelCtx` 链式收窄与 `max_ids` 防爆仓（`fly-filter-funnel-too-broad`）、`SeaOrmStore::{with_filter_stage, with_query_filter, with_async_query_filter}` 与 `fly::seaorm::filter_helpers` SQL 下推帮助函数。
   - 补齐单元测试、浏览器运行时测试（`vp run bundle`、`vp check`、`vp test`）、更新 `SDUI-TABLES.md`、`FLY.md` 与 `CHANGELOG.md`。
   - 本地跑通定向测试与 `cargo xtask ci-fast`，快进推送 `kxed` `main`。
2. **阶段二（总控调度 `growth-workspace`）**：
   - 按 `gw-miniapp-shubh-oracle` / `gw-binedge` / `gw-hub` -> `gw-analytics` / `gw-tg` -> `gw-attr` / `gw-isobay` -> `gw-igaming` 顺序逐应用迁移（清理旧调用 + 重点复杂列表改写为业务 `AdvancedSearch`）。
   - 统一更新 `kxed` 锁版本、联测与发版。

### 关键设计决策与验收结论

- **默认弹窗与多载体**：`AdvancedSearch` 默认居中宽弹窗（`min(58rem, ...)`），同时支持 `.drawer()` / `.inline()` 与独立摆放组件 `AdvancedSearchPanel`；原有 `FilterBar::advanced(filter)`（简单页面的展开/收起或右侧抽屉）保留不冲突。
- **批量输入翻页与导出一致**：`BatchTextFilter` 默认不写入明文 URL，通过按 `viewer_scope` 隔离的服务端 `<表>_fref` 短句柄串联翻页、排序、浏览器回退与 `/export` 导出；导出遇到过期或他人 `fref` 执行 fail-closed 拒绝（`fly-export-filter-expired`）。
- **已验证反证项**：浏览器实测已验证弹窗/抽屉内选单不裁切、表单内页签切换不丢草稿、桌面/窄屏布局无溢出；后端单测已验证旧书签 `<表>_fc`/`<表>_fm` 被忽略并在下一次翻页 URL 自动清除、跨表 `EXISTS` 与异步漏斗空结果短路且外层租户 `DataScope` 不可绕过、`BatchTextFilter` 翻页与导出携带同一批条件且跨用户/过期 `fref` 被拒绝。
