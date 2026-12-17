# SDUI 表格与批量操作

[组件索引](SDUI.md) · [查询权限](#查询权限和地址同步) · [分页](#数据源和分页) · [错误](#加载和错误状态) · [筛选](#筛选器) · [动作列与行内编辑](#动作驱动列与行内编辑) · [批量操作](#批量操作条) · [绑定 Procedure](#列表-procedure-作为表格数据源)

## 表格

`TableState` 保存查询条件和当前页。`RecordSource` 在 `mount` 或 `event` 中异步取数。`TableColumn` 在 `render` 中同步生成单元格。

下面的表格支持排序、姓名搜索、分页和批量操作。

<!-- 不编译：省略了 use 导入与外层页面上下文的用法示例 -->
```rust,ignore
struct Members {
    table: TableState,
    archived: usize,
}

impl Members {
    fn new() -> Self {
        let rows = [
            ("Ada Lovelace", "管理员", 12),
            ("Grace Hopper", "编辑", 8),
            ("Alan Turing", "访客", 3),
            ("Edsger Dijkstra", "编辑", 5),
            ("Barbara Liskov", "管理员", 9),
            ("Donald Knuth", "访客", 2),
        ];
        let source = record_loader(move |query: TableQuery| async move {
            let records = rows
                .iter()
                .enumerate()
                .map(|(id, (name, role, seats))| json!({"id": id, "name": name, "role": role, "seats": seats}));
            MemoryRecords::new(records.collect::<Vec<Value>>())
                .searchable(["name"])
                .load(&query)
                .await
        });
        let table =
            TableState::new("members", source).with_defaults(TableQuery::new().with_per_page(4));
        let capabilities = Self::view(&table).capabilities();
        Self {
            table: table.declare(capabilities),
            archived: 0,
        }
    }

    fn view(state: &TableState) -> Table {
        Table::make(state)
            .caption("成员")
            .column(
                TextColumn::make("name")
                    .label("姓名")
                    .sortable()
                    .searchable(),
            )
            .column(TextColumn::make("role").label("角色").badge().sortable())
            .column(NumberColumn::make("seats").label("席位").sortable())
            .searchable()
            .search_placeholder("搜索姓名")
            .selectable()
            .bulk_actions(
                Schema::new().component(
                    Action::make("archive_selected")
                        .label("归档")
                        .color(Color::Danger),
                ),
            )
    }
}

impl LiveComponent for Members {
    async fn mount(&mut self, _ctx: &mut MountCtx<'_>) -> LiveResult {
        self.table.load().await;
        Ok(())
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        if event.target == "archive_selected" {
            self.archived += 1;
            ctx.notify(
                "success",
                format!("已请求归档（累计 {} 次）", self.archived),
            );
            return Ok(());
        }
        match self.table.handle(&event, ctx).await {
            TableEvent::Ignored => Err(LiveError::not_found(format!(
                "unknown event {}",
                event.target
            ))),
            _ => Ok(()),
        }
    }

    fn render(&self, ctx: RenderCtx<'_>) -> impl RenderSsr {
        ctx.render(Self::view(&self.table))
    }
}
```

### 查询权限和地址同步

在 `mount` 中从 URL 恢复查询。在 `event` 中处理交互并同步地址。

<!-- 不编译：`LiveComponent` 的 `mount` 与 `event` 方法体，读写所在组件的 `self.table` -->
```rust,ignore
async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
    self.table.read_location(ctx.path(), ctx.query());
    self.table.load().await;
    Ok(())
}

async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
    if self.table.handle(&event, ctx).await == TableEvent::Reload {
        self.table.sync_url(ctx);
    }
    Ok(())
}
```

在 `read_location` 前调用 `declare`，传入 `Table::capabilities()` 允许的查询参数。

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_livecell::sdui::*;
use std::sync::Arc;

fn users_table(state: &TableState) -> Table {
    Table::make(state)
        .column(TextColumn::make("name").sortable().searchable())
        .filter(SelectFilter::make("role"))
        .searchable()
}

fn users_state(source: SharedRecordSource) -> TableState {
    let table = TableState::new("users", source);
    let capabilities = users_table(&table).capabilities();
    let table = table.declare(capabilities);
    table
}
```

- **能力收集** `TableCapabilities` 汇总 `sortable` 排序列、`searchable` 单列搜索、`TableFilter`、`group` 分组列及工具条 `searchable()`（默认排序/分组列可翻转方向。自定义筛选用 `TableCapabilities::filters` 补充后 `merge`）。
- **排序与默认排序切换** `TableState` 提供 `default_sort`、`default_sort_asc`、`default_sort_desc`、`default_sorts`、`without_default_sort` 与 `set_defaults`（`TableQuery::without_default_sort` 显式关闭全局默认排序）。未设默认排序时，点击列头在「升序 → 降序 → 清除」三态切换；设了默认排序（例如 `created_at` 降序）后，点击默认列在降序与升序间切换（切回默认方向时 URL 保持干净），点击其他列走「升序 → 降序 → 回到默认排序」。按住 Shift 点击列头或键盘 `Shift+Enter` 可叠加多列排序；未声明的排序列数组会被直接忽略，保留现有排序。
- **白名单过滤** 未调 `declare` 时仅开放翻页、条数与列显隐。未声明的 URL 参数在 `TableUrl::decode` 中跳过，同类事件返回 `Unchanged`，`TableQuery::capabilities()` 随查询传给数据源（纯服务端构造为 `None`）。
- **事件三态** `apply_event` 返回 `Ignored`、`Unchanged` 或 `Reload`。`handle_event` 在 `Reload` 时自动取数，`handle` 额外将整页全选写回 store。
- **URL 同步** `sync_url` 调用 `EventCtx::navigate` 重新挂载并释放旧页。列显隐、列顺序与密度变化返回 `Unchanged`，可在 `!TableState::matches_location()` 时调 `sync_url` 写入地址。
- **参数钳制与退页** 搜索词截断至 `MAX_SEARCH_CHARS`（256 字符），每页条数限制在 `1..=MAX_PER_PAGE`（100）。页码模式越界时 `TableState::load` 自动退回末页（总数为 0 退第 1 页，同 `PaginationState::set_total`）重查。

### 数据源和分页

实现 `RecordSource::load(&self, query: &TableQuery)`。数据源可从数据库、HTTP API 或缓存读取记录。

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_livecell::sdui::*;
use serde_json::Value;

struct UserRepository;

impl UserRepository {
    async fn page(&self, _offset: u64, _limit: u32, _search: &str, _sort: Option<&TableSort>) -> Result<(Vec<Value>, u64), String> {
        Ok((Vec::new(), 0))
    }
}

struct Users { repository: UserRepository }

impl RecordSource for Users {
    async fn load(&self, query: &TableQuery) -> Result<RecordPage, RecordError> {
        let (rows, total) = self
            .repository
            .page(query.offset(), query.per_page(), query.search(), query.sort())
            .await
            .map_err(|error| {
                tracing::warn!(%error, "users page load failed");
                RecordError::new("用户列表暂时无法加载，请稍后重试。")
            })?;
        let records = rows.into_iter().enumerate().map(|(index, row)| Record::keyed(row, "id", index));
        Ok(RecordPage::new(records).with_total(total))
    }
}
```

- **数据源包装**
  - `TableState::new` 与 `ListState::new` 接受 `RecordSource`、`SharedRecordSource::new(source)` 或 `record_loader(...)` 异步闭包。数据源通过 `query.sorts()` 读取完整多列排序（`query.sort()` 返回首列）。
  - `Record::keyed` 提取行主键写入 `data-livecell-key`（缺失回退行序号）供 morph 复用。
- **内存数据源** `MemoryRecords` 为进程内副本（支持 `MemoryRecords::searchable`），多实例部署须改用共享存储数据源。排序时缺失字段与 `null` 等价，精确比较大整数与 RFC 3339 时间戳，且支持多列排序与游标排序。
- **页码分页（默认）**
  - `RecordPage::with_total` 渲染完整页码条（文案键 `sdui-pagination-total`，条数下拉取 `per_page_options` 或 `per_page_options_or`，超 7 页由 `page_items` 折叠为 `kxed-pagination-ellipsis`）。
  - 仅调 `with_more` 时只显示上下页。
- **简单分页** 查询设 `PaginationMode::Simple`（`TableQuery::with_pagination_mode` 或 `simple_pagination()`；Fly 资源用 `ResourceContract::pagination_mode()`，它同时设查询与表格），数据源跳过 `COUNT(*)`。分页条显示上一页、当前页序号与下一页，左侧写「第 a-b 条」，与游标分页同一文案键。`Table::pagination_mode` 只改分页条外观，不让数据源少数一次，应当改查询。
- **游标分页**
  - `TableQuery::new().cursor_pagination()` 开启，数据源读 `query.cursor()` 并以 `RecordPage::with_cursors(previous, next)` 返回前后游标（提供 `previous_url`/`next_url`，要求唯一标量行键）。
  - 查询条件变更会清空游标，内置游标上限 16 KiB 且不含权限签名，每次加载仍须校验权限。游标排序须在末尾追加确定性主键 tie-breaker。
  - 分页条显示上一页、当前页序号与下一页，左侧写「第 a-b 条」（文案键 `sdui-pagination-range`），不数总数。序号由翻页链接逐页加减，翻页间有记录插入或删除时是近似值。

### 加载和错误状态

表体用 `data-state` 标出加载结果。刷新保留原记录，由 `data-kxed-busy="true"` 或 `aria-busy="true"` 触发延时遮罩。

| 表体 `data-state` | 触发条件与界面表现 |
| --- | --- |
| `loading` | 首次取数尚未返回时渲染 `skeleton_rows` 行骨架，首行带 `loading_label` 读屏提示 |
| `empty` | 取数成功但记录为空时渲染空态与引导动作 |
| `error` | 可重试失败保留旧行并渲染带重试键（发 `TableState::reload_action()` 即 `$table.<表>.$reload`）的 `role="alert"` 行。`RecordError::permanent` 清空记录与选中项且无重试键 |
| `forbidden` | `RecordError::forbidden`（永久错误子类）仅渲染 `forbidden_heading`、错误说明与 `forbidden_actions(..)`，不混入空态动作 |

- **错误多语言** `RecordError` 用 `with_builtin_message(builtin.message(key))` 或 `RecordError::translated(...)` 绑定目录（渲染调 `localized_message(ctx)`，日志读 `message()`，与 `ResourceError` 互转，见[界面语言](SDUI.md#界面语言)）。
- **内置错误与日志** SDUI 取数错误带 `sdui-record-error-` 前缀。主键缺失/重复或分页模式不匹配时提示联系管理员，并在 `kxed::livecell` warn 日志记录 `reason`（`missing_key`、`duplicate_key`、`pagination_mode_mismatch`）。`record_failure` 对框架默认文案或空串的 `Unconfirmed`、`Unavailable` 与 `Forbidden` 分别绑定 `sdui-record-error-unconfirmed`、`sdui-record-error-unavailable` 与 `sdui-record-error-forbidden`（保留业务自定义文案不覆盖），应用可在自身 `.ftl` 目录覆写这些键。

### URL 参数和内部状态

用表名区分多张表。与 `with_defaults` 相同的参数可省略，游标首页保留游标标记。

| 键 | 含义 |
| --- | --- |
| `<表>_search` | 全局搜索词 |
| `<表>_sort` | 单列名或逗号分隔的多列排序（如 `col1:asc,col2:desc`）；省略时沿用默认排序，空串 `<表>_sort=` 显式清除排序 |
| `<表>_dir` | 单列排序时的方向 `asc`（默认）或 `desc`；多列排序方向内联于 `<表>_sort` |
| `<表>_page` | 1-based 页码（`TableQuery::offset()` 返回 0-based 偏移）。游标模式下是翻页链接累计的页序号（`TableQuery::cursor_page()`），只用于显示，不参与取数 |
| `<表>_cursor` | 不透明游标，仅游标模式翻页后写出（首页省略多余的 `<表>_cursor=`） |
| `<表>_per_page` | 每页条数，限制在 `1..=MAX_PER_PAGE` |
| `<表>_f_<名>` | 单维筛选值，空串表示清除 |
| `<表>_s_<列>` | 单列搜索词 |
| `<表>_group` / `<表>_group_dir` | 分组列名与方向（`asc` 或 `desc`） |
| `<表>_cols` / `<表>_order` | 逗号分隔的可见列名与用户自定义列顺序（未列出的已声明列按原序排在末尾） |
| `<表>_density` | 行密度：`large`、`middle`（默认）或 `small` |

- **Store 查询路径** 控件写 `field:$table.<表>.<键>`（含 `search`、`sort`、`dir`、`page`、`cursor`、`per_page`、`f_<名>`、`s_<列>`、`group`、`group_dir`。纯数字表名补前缀如 `$table._2024`）。
- **Store 视图路径** 同命名域还保存 `cols`、`order`、`density`、`selected`、`expanded`、`details`、`draft_<名>` 与 `filters_open`。全选、展开、列移动按钮经 `data-livecell-update` 与 `data-livecell-update-value` 发送。
- **拖拽重排** 容器写 `data-livecell-reorder="$table.<表>.$reorder"`，行带 `draggable="true"`、`data-livecell-reorder-index`/`key`，落定后由 `TableState::reorder` 返回 `Option<TableReorder>`。
- **行选择与失效** `selectable()` 开启勾选与整页全选（发 `{"$page": true}` 写回 `$table.<表>.selected`，上限 `MAX_PER_PAGE`）。查询变化默认置位 `selection_stale` 清空选中（`keep_selection_on_reload` 保留）。
- **批量与行动作求值** 服务端应从 `TableState::selection(ctx.field_store())` 读取选中主键。`bulk_actions` 求值根为 `{"selected": [...], "count": n, "available": m}`，`row_actions` 求值根为单行记录。
- **行内编辑** 可编辑列绑定至转义后的 `$table.<表>.$edit.<列>:<行 key>`，在 `event` 中调用 `Table::edit(ctx, event)` 解析并复核，返回 `Option<TableEdit { column, key, value }>`（业务层仍须按 `Viewer` 校验权限）。`Table::row_editable_if` 与 `Table::column_editable_if` 的判定在渲染禁用态与 `Table::edit` 服务端复核间共用；`Table::column_inline_action`、`Table::column_inline_procedure` 与 `Table::inline_columns` 用于读取列声明的动作与 procedure 绑定。

| 复核对象 | 服务端放行条件 |
| --- | --- |
| 列 | 已声明可编辑（`TableColumn::accepts_edit`）且表级 `visible` 为真（用户列显隐偏好不影响复核） |
| 行与单元格 | 位于当前页，`row_editable_if` 与 `column_editable_if` 均为真，且列级 `disabled` 求值为假 |
| 下拉 / 数字 / 布尔值 | 下拉值须在当前动态或静态候选选项内。数字须为有限数且满足 `integer`、`min`、`max` 边界。开关与勾选框须为布尔值 |

### 筛选器

`TableFilter` 定义单个筛选维度，`FilterBar` 与 `Table::filter_bar` / `filters_layout(FiltersLayout)` 组织顶部 3 列查询卡片、单行筛选栏与已选筛选 Chips。

**布局选用规则**：筛选条件超过 3 个，或查询的是大表（每次查询代价高，不宜改一个控件就重查）时用 `FiltersLayout::Query`，改动先成草稿，点「查询」才提交；其余用默认的 `FiltersLayout::Panel`，控件一改就生效。

- **预设筛选器**
  - `SelectFilter`（原生单选、`multiple()` 多选，或 `searchable()` 启用下拉内搜索框，可搜索单选在有值时显示清除键回到「全部」，`without_empty()` 时不显示；`options_async(...)` 与同字段名 `FilterField::select` 共享 `$async_filter_options` 缓存）、`TernaryFilter`（是/否/全部）。
  - `TextFilter`：支持精确 `exact()`（默认，URL 键 `<键>`）、前缀 `prefix()`（`<键>_prefix`，可走前缀索引）与包含 `contains()`（`<键>_contains`），面板内按回车或 change 提交。`rule(Rule)`、`rules([..])` 把规则下发给浏览器，面板没有 form 外壳也会在输入框下提示错误；筛选值照常回传，服务端 `TableQuery` 的筛选值不走 `Rule`，不会据此拒绝请求。
  - `DateRangeFilter`：单个按钮式输入框显示 `开始 至 结束`，点击打开月历弹层，输入框与 `RangePicker` 相同（见 [日期字段](SDUI-FIELDS.md#日期字段)）。URL 键 `<键>_from`/`_to`，占位键 `sdui-date-from-placeholder`/`sdui-date-to-placeholder`；内置快捷预设（今日 / 昨日 / 近 7 天 / 近 30 天 / 本月 / 上月）收进弹层左侧栏。
  - `NumberRangeFilter`：单行双端数值输入（`<键>_min`/`_max`），支持 `integer()`、`step()`、`unit(...)`（或 `suffix(...)`）与 `prefix()`。
  - `CompositeFilter`：单格左侧切换筛选维度（如「订单号 / 客户姓名」），右侧动态渲染对应子控件并隐藏外层静态标签，切换维度时服务端自动清理兄弟维度草稿。
  - **基础/高级分层与首格搜索**：所有预设筛选器均可调用 `.advanced()` 或 `.tier(FilterTier::Advanced)` 归入折叠行（默认 `FilterTier::Basic` 留在首行）。`FilterBar` 可用 `.basic(..)`、`.advanced(..)` 与 `.with_visible_count(n)` 控制展开/收起；`Query` 下启用 `Table::searchable()` 时搜索框自动并入查询卡片第 0 格（可用 `Table::search_label(...)` 定制标签），工具条下方展示可单项清除的 Active Chips，输入框按回车即提交。
- **次级高级条件弹窗（`FilterBuilder`）**
  - 当业务需要动态「字段 + 操作符 + 值」及 `全部(AND)`/`任一(OR)` 组合时，通过 `FilterBuilder::new().field(FilterField::text/number/select/date/boolean(..))` 挂载到 `FilterBar::builder(..)` / `Table::filter_builder(..)`（`advanced_modal(..)` 与 `advanced_filter_modal(..)` 是同义写法）。`FiltersLayout::Query` 下只要挂了构建器，操作列就渲染「高级筛选」入口，不再渲染普通页面的顶部「普通 / 高级」切换条。
  - `FilterField::text(..)` 默认开放 `Eq`/`Ne`/`Prefix`（`Contains` 需显式 `.allow_contains()`，`FilterBuilder` 默认禁用 `OR`，需显式 `.allow_or()`），防止大表前导通配与跨列 `OR` 穿透索引；`FilterField::select(..)` 支持 `.options_async(...)` 与 `SelectFilter` 共用缓存。
- **自定义筛选器与兼容声明**
  - 既有 `Table::filter(..)`、`Table::filters(..)` 与 `Table::filters_layout(..)` 写法保持完全兼容；`Table::advanced_filter(..)` 可直接向旧式声明追加折叠层筛选器。
  - `CustomFilter::make` 接收用 `TableState::filter_path` 命名的即时生效 Schema；`CustomFilter::bound(label, keys, build)` 按 `PreparedFilter::field_name(key)` 适配草稿并用 `PreparedFilter::value`/`text` 赋初值。`Panel` 没有提交按钮，`PreparedFilter::is_drafting()` 为假时字段须自行即时回传（如 `live_with(LiveBinding::new().on_change())`），否则改动进不了查询；`TextFilter`、`NumberRangeFilter`、`DateRangeFilter` 与 `CompositeFilter` 已内置处理。

| `FiltersLayout` | 展示位置与窄屏响应 | 生效方式 |
| --- | --- | --- |
| `Panel`（默认） | 工具条折叠面板，已生效项额外展示指示条与清除链接 | 控件改动立即生效 |
| `Query` | 上方 `role="search"` 3 列左标签栅格查询卡（合并 `Table::searchable()` 至首格，右侧固定「查询」「重置」（「重置」同时把筛选、搜索与排序恢复成默认值），底部居中原地「展开 / 收起」写 `filters_open`），按需挂载次级「高级筛选」弹窗与 Active Chips；992px 以下 2 列，640px 以下收为抽屉 `$drawer.<表>-filters` | 草稿写 `draft_<键>`，回车或点「查询」/「重置」发 `$table.<表>.$filters` |
| `Bar` | 顶部常显单行高频筛选栏，右侧按需挂载「高级筛选」抽屉（承载高级维度或 `FilterBuilder`），下方同步渲染 Active Chips；40rem 以下收进筛选抽屉 | 基础项即时或回车提交，抽屉内按「应用」生效 |
| `Light` | 工具条内一行摘要标签（取 `TableFilter::summary`），点击展开 `kxedDisclosure` 浮层。`.advanced()` 的筛选收进行末「展开」键，已生效的照常露出；`SelectFilter::without_empty()` 不选时标签上用弱化色显示占位（`TableFilter::idle_summary`），交代默认范围 | 草稿写 `draft_<键>`，浮层内点「应用」生效 |

脱离表格单独筛选 `List` 等组件时，使用同名的 `FilterState` 搭配 `BarFilter`、`QueryFilter` 或 `LightFilter` 共享 URL 查询键（文案可通过 `filter_texts(FilterTexts)` 替换）。

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_livecell::sdui::*;
use std::sync::Arc;

fn status_filter() -> SelectFilter { SelectFilter::make("status") }

fn feed(source: SharedRecordSource) {
    let filters = FilterState::new("feed");
    let capabilities = QueryFilter::make(&filters).filter(status_filter()).capabilities();
    let filters = filters.declare(capabilities.clone());
    let list = ListState::new("feed", source).declare(capabilities);

    // render 里，`filters` 是组件持有的同一份 FilterState：
    QueryFilter::make(&filters).filter(status_filter()).visible_filter_count(2);
    let _ = list;
}
```

### 工具栏和列

- **区域顺序与吸顶**
  - 自上而下依次为查询表单、工具条（起始侧 `kxed-table-toolbar-search` 放搜索与筛选，末尾侧 `kxed-table-toolbar-options` 放 `toolbar` 动作、分组、密度与列设置）、生效筛选条、批量操作条、表格（带键盘可聚焦横向滚动区，由 `caption` 提供可访问名）与分页条。
  - Panel 内的表格（含 `scroll_x`、`min_width` 与固定列）在 48rem 以上默认将表头吸顶于顶栏下方；Panel 外与窄屏用 `sticky_header()` 开启，`max_height` 表格在自己的滚动区里吸顶，固定列表头格压在滑过的表头格之上。
- **顶部筛选标签**
  - `Table::filter_tabs(FilterTabs)` 渲染标签栏，`TableState::declare_tabs` 登记标签键与附加筛选（每次登记整体替换，标签组可动态生成）。
  - 切换标签写 URL 的 `tab` 并重置分页，默认保留当前筛选。
  - `FilterTabs::reset_filters_on_switch()` 时筛选、全局搜索与单列搜索回到 `with_defaults` 的取值（默认查询里的固定范围不丢），排序、分组、每页条数与列设置保留，点当前标签不清空。
- **汇总与分组** 数据源通过 `RecordPage::with_summaries` 提供整表汇总、通过 `RecordGroup` 提供分组头与组汇总。列通过 `summarize()`、`summarize_with(...)` 与 `summary_label(...)` 声明汇总渲染。
- **列显隐与密度**
  - 列设置默认列出全部数据列（选择列与操作列除外），勾选写 `<表>_cols`（`Table::visible_column_names` 读取）。`hidden_by_default()` 让列初始收起，`always_visible()` 让列常显、不给勾选框。
  - `<表>_cols` 一旦存在即是完整的可见集合：未列入的非常显列收起，旧链接只带部分列时其余列随之收起。
  - `reorderable_columns()` 写 `order`。
  - `without_column_settings()` 不渲染列设置面板，列显隐与顺序固定为声明的样子，适合嵌在页签里的小表。
  - `density(TableDensity)` 与 `with_density_select()` 管行高（见[尺寸体系](SDUI.md#尺寸体系)）。
- **宽度与窄屏** `width`、`min_width`、`align` 控制列宽与对齐。`hidden_on_narrow()`（`kxed-col-narrow-hidden`）在 40rem 以下隐藏该列，`Table::stacked_on_narrow()` 则在 40rem 以下将每行转为堆叠卡片。
- **工具条刷新按钮** `Table::refreshable()` 在工具条右侧选项区渲染刷新按钮（文案由 `Table::refresh_label` 定制；`FiltersLayout::Query` 且有查询控件时改排在表单操作行「查询」「重置」之后），点击发送 `TableState::reload_action()`（`$table.<表>.$reload`）。
- **行链接、单元格快捷交互与导航骨架** `record_url` 设置整行跳转链接，配合 `record_skeleton(RouteSkeleton)` 或按行求值的 `record_skeleton_by(|ctx| ..)` 声明目标页骨架；`record_action` 与 `record_arguments` 绑定整行点击动作（`record_url` 存在时优先）。整行点击只落在标题列上，标题列同时是窄屏卡片的标题：缺省取第一个未被 `hidden_on_narrow` 收起的列，首列是徽标、状态这类辅助列时给主标识列标 `.record_title()`。展示型单元格按列 `.url(..)`（搭配 `.open_in_new_tab()`、`.skeleton(..)`）> `.quick_filter()` / `.filter_link(key)` / `.filter_link_value(key, value)`（须已声明对应筛选能力且筛选值非空）> `.action(name)` / `.action_arguments(args)`（默认参数 `[row_key]`）> 整行链接的优先级渲染；可编辑列、动作列与快捷筛选列默认关闭 `record_link`。
- **固定列与滚动**
  - `fixed_start()`、`fixed_end()` 固定首尾数值宽度列，`fixed_actions(width)` 固定操作列（关键字宽度由 runtime 测量 `data-kxed-table-actions` 写入 `--kxed-table-actions-width`）。
  - `scroll_x(min_width)` 与 `max_height(height)` 控制横纵滚动，大数据集走服务端分页。横向滚动条是细条，颜色随主题。
  - `sticky_header()` 让表头随页面滚动吸顶（默认关闭），`sticky_header_offset(css)` 指定距视口顶部的距离（缺省 0，Panel 内缺省为顶栏高度 `--kxed-topbar-height`，表头停在顶栏下沿）。横向滚动区（`scroll_x`、固定列、窄屏溢出）里同样生效：整个表头纵向贴住页面，横向随表体滚动并逐列对齐，固定列表头格压在滑过的表头格与表体固定格之上，顶栏压在表头之上。设了 `max_height` 的表格仍在自己的滚动区里吸顶；`stacked_on_narrow()` 的表格在 40rem 以下转成卡片后，排序链接条不吸顶。
  - 页面吸顶依赖浏览器的单轴滚动容器（`@supports named-feature(single-axis-scroll-container)`）；不支持的浏览器里表头随页面滚走，Panel 的默认吸顶同样只在支持时生效。
  - 列设置与筛选面板的开合只存在浏览器里，勾选列后的重绘不会收起面板。
  - 表格比容器宽时，末端固定列在初始位置盖住它下面的内容列，固定列左缘出现阴影提示后面还有内容，向右滚动即可完整看到被盖的列；Tab 键聚焦到被盖住的控件时滚动区自动滚开，不让焦点留在固定列下面。

### 动作驱动列与行内编辑

- **动作驱动列**
  - `ActionToggleColumn`：不写入 `$edit` store，点击直接执行或确认后派发行级动作，默认关闭整行跳转。开关画成 Switch 的 sm 档（38×20），与表单开关同尺寸，不跟表格密度换档。
    - 状态与动作：`.make(name)`、`.state_using(|ctx| ...)`（自定义当前开闭判定）、`.on_value(value)`（未设 `state_using` 时按值相等判断，均缺省时按 `is_truthy`）、`.on_action(name)` / `.off_action(name)` / `.action(name)`（当前为开时取 `off_action` 回退 `action`，关时取 `on_action` 回退 `action`）。
    - 文案与禁用：`.on_label(..)` / `.off_label(..)` / `.without_labels()`；`.disabled()`、`.disabled_if(..)`、`.disabled_when_on()`、`.disabled_when_off()`。
    - 方向性确认：`.confirm_on(..)` / `.confirm_on_description(..)` / `.confirm_on_color(..)`、`.confirm_off(..)` / `.confirm_off_description(..)` / `.confirm_off_color(..)`、`.confirm_placement(OverlayPlacement)`（默认 `OverlayPlacement::Start`）；列级确认文案与颜色覆盖绑定动作自带的 Popconfirm 配置。
    - DOM 渲染：输出 `<button type="button" role="switch" aria-checked="...">`，包裹容器带 `data-livecell-key="action-toggle:{col}:{action}:{row_key}"`，支持直接触发、`Popconfirm` 与 `ModalTrigger`。
  - `ActionSelectColumn`：以紧凑着色徽章下拉触发器展开行动作菜单，点击目标项派发动作或打开确认浮层，默认关闭整行跳转。
    - 选项与颜色：`.make(name)`、`.options(..)`（`SelectOption`）、`.options_with(|ctx| ...)`、`.color_for(value, Color)` / `.colors(..)`。
    - 动作与确认：`.action_for(value, action)` / `.action(name)`（单动作模式向参数追加当前选项值）、`.confirm_for(value, ..)` / `.confirm_for_description(value, ..)` / `.confirm_for_color(value, ..)`、`.disabled()` / `.disabled_if(..)`。
    - 过滤与降级：自动过滤当前选中值、禁用项以及无权或未绑定的动作；整列禁用或无可用操作项时降级为只读彩色徽章（`kxed-badge kxed-action-select-badge`）。
  - **解耦桥接** `ActionToggleColumn` 与 `ActionSelectColumn` 只依赖 `RowActionBindings` trait（`is_allowed`、`resolve`）与 `BoundRowAction`（`Direct` / `Popconfirm` / `ModalTrigger`）。通过 `Table::with_row_action_bindings(Arc<dyn RowActionBindings>)` 注入权限与触发解析器（未注入时退回 `BoundRowAction::direct`），通过 `Table::claimed_action_names()` 按声明顺序收集去重后的列认领动作名。
- **可编辑列**
  - 所有可编辑列共用 `.disabled()`、`.disabled_if(..)`、`.debounce(Duration)`、`.inline_action(name)` 与 `.run(procedure)`（向页面登记 `ProcedureUsage::Write`），并可通过 `Table::row_editable_if(..)` 与 `Table::column_editable_if(..)` 统一控制。
  - `ToggleColumn`：支持 `.on_label(..)` / `.off_label(..)` / `.without_labels()`；支持方向性 Popconfirm 确认 `.confirm(title)`、`.confirm_turn_on(title)`、`.confirm_turn_off(title)`、`.confirm_description(..)`、`.confirm_color(..)`（默认 `Color::Danger`）、`.confirm_placement(OverlayPlacement)`（默认 `OverlayPlacement::Top`），确认后以 `data-livecell-optimistic="false"` 提交布尔 `$edit` 等待服务端回刷。
  - `SelectColumn`：支持 `.options(..)`（`ColumnOption`）、`.options_with(|ctx| ...)`（渲染与 `accepts_edit` 共用同一动态选项）、`.empty_option(label)`、`.color_for(value, Color)` / `.colors(..)`。
  - `TextInputColumn`：默认监听 `input` 事件并防抖 500 ms；调用 `.commit_on_change()` 改为 `change` 事件且防抖归零（失焦或回车立即提交），另支持 `.input_type(..)`、`.numeric()`、`.min(..)`、`.max(..)`、`.step(..)`。
  - `NumberInputColumn`：`.make(name)`，默认右对齐、`type="number"` 与 `change` 即时提交（提供 `.min(f64)`、`.max(f64)`、`.step(f64)`、`.integer()`、`.commit_on_change()` 及 `.prefix`/`.suffix`），服务端 `accepts_edit` 复核有限数、整数与上下限。
  - `CheckboxColumn`：`.make(name)`，即时 `change` 提交布尔值并由 `accepts_edit` 复核。
### 树形表和展开行

- **树形行**
  - 记录带 `Record::with_children`/`with_lazy_children`（`tree_records` 组装），查询调 `TableQuery::with_tree`。
  - 首列按 `tree_indent` 缩进，写 `$table.<表>.expanded` 调 `RecordSource::children`（深度上限 `MAX_DEPTH` = 32）。
- **树形勾选** `aria-checked="mixed"` 与 `data-livecell-indeterminate` 表达半选，`TableState::check_strictly()` 关联动，`check_state` 返回 `RowCheckState`。
- **展开行** `expandable(|row| ...)` 接收 `ExpandedRow { ctx, record, detail }`，经 `$table.<表>.details` 调 `RecordSource::detail` 预取详情。
### 数值和日期

- 点分列名可用 `sortable_by` 指定排序字段。`NumberColumn` 支持 `format_number`、`currency`、`prefix`、`suffix` 与 `viewer_locale()`。
- `DateColumn` 和 `DateEntry` 接受 ISO 时间、Unix 秒或毫秒。时刻可用 `viewer_time_zone()`、`relative()`。纯日期用 `calendar_date()`，不加 `data-livecell-tz`。
- `DatePicker` 和 `DateTimePicker` 支持双向时区转换。`DateRangeFilter` 可按 `ViewerTimezone` 或 IANA 时区转换为 UTC 半开区间。
- 使用 `viewer_time_zone()` 显示瞬时时刻时，页面已指定的时区优先，包括显式设置的 UTC。未设置面板时区上下文时，由浏览器按本地时区显示，服务端保留 UTC 回退文本。
- `TextColumn::monospace()` 让单元格用等宽字体（`--kxed-font-mono`），适合 ID、哈希与代码；详情里的同类字段用 `TextEntry::monospace()`。
- **安全与扩展** 编号列用 `nowrap()`/`wrap()`，行操作用 `ActionGroup::overflow(2)`。仅 `TextColumn::html` 直出 HTML，链接走 `is_safe_href`。
- **自定义列** 实现 `TableColumn` 并调 `column_builders!`、`column_link_builders!`、`column_edit_builders!`（见 `examples/livecell-foundation` `/users`）。

## 批量操作条

`ActionBar` 在存在已选记录时展示已选计数、「全选」、「清除选择」与批量操作按钮。选中集合为空时不输出任何 DOM。批量操作按钮没写变体与尺寸时取和页头相同的位置默认（`Default`、sm 36px，危险色为 `Outline`，只有图标的为 input-sm ActionIcon）；「全选」「清除选择」为灰色 subtle sm。

勾选表格任意行可在底部看到 `ActionBar`。

<!-- 不编译：省略了 use 导入与外层页面上下文的用法示例 -->
```rust,ignore
struct Members {
    table: TableState,
    archived: usize,
}

impl Members {
    fn new() -> Self {
        let rows = [
            ("Ada Lovelace", "管理员", 12),
            ("Grace Hopper", "编辑", 8),
            ("Alan Turing", "访客", 3),
            ("Edsger Dijkstra", "编辑", 5),
            ("Barbara Liskov", "管理员", 9),
            ("Donald Knuth", "访客", 2),
        ];
        let source = record_loader(move |query: TableQuery| async move {
            let records = rows
                .iter()
                .enumerate()
                .map(|(id, (name, role, seats))| json!({"id": id, "name": name, "role": role, "seats": seats}));
            MemoryRecords::new(records.collect::<Vec<Value>>())
                .searchable(["name"])
                .load(&query)
                .await
        });
        let table =
            TableState::new("members", source).with_defaults(TableQuery::new().with_per_page(4));
        let capabilities = Self::view(&table).capabilities();
        Self {
            table: table.declare(capabilities),
            archived: 0,
        }
    }

    fn view(state: &TableState) -> Table {
        Table::make(state)
            .caption("成员")
            .column(
                TextColumn::make("name")
                    .label("姓名")
                    .sortable()
                    .searchable(),
            )
            .column(TextColumn::make("role").label("角色").badge().sortable())
            .column(NumberColumn::make("seats").label("席位").sortable())
            .searchable()
            .search_placeholder("搜索姓名")
            .selectable()
            .bulk_actions(
                Schema::new().component(
                    Action::make("archive_selected")
                        .label("归档")
                        .color(Color::Danger),
                ),
            )
    }
}

impl LiveComponent for Members {
    async fn mount(&mut self, _ctx: &mut MountCtx<'_>) -> LiveResult {
        self.table.load().await;
        Ok(())
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        if event.target == "archive_selected" {
            self.archived += 1;
            ctx.notify(
                "success",
                format!("已请求归档（累计 {} 次）", self.archived),
            );
            return Ok(());
        }
        match self.table.handle(&event, ctx).await {
            TableEvent::Ignored => Err(LiveError::not_found(format!(
                "unknown event {}",
                event.target
            ))),
            _ => Ok(()),
        }
    }

    fn render(&self, ctx: RenderCtx<'_>) -> impl RenderSsr {
        ctx.render(Self::view(&self.table))
    }
}
```

| 方法 | 说明 |
| --- | --- |
| `ActionBar::make(target, selected)` | 绑定选中数组所在的 `field:` 目标路径与当前有效主键列表 |
| `.select_all(value, available)` | 声明全选写入值与当前页可选总数（限当前已加载记录，已选满时自动隐藏按钮） |
| `.actions(schema)` | 挂载 `Action`、`Button` 或 `ActionGroup`。求值根为 `{"selected": [...], "count": n, "available": m}` |
| `.position(ActionBarPosition)` / `.sticky()` | `Top`（独立使用时的默认）内联在数据区上方。`Bottom` 或 `sticky()` 吸底浮动，随数据区滚出视口离开 |
| `.texts(ActionBarTexts)` | 替换 `label`（默认 `Bulk actions`）、`selected`、`clear` 与 `select_all` 文案 |

- **无障碍与样式** 外壳为 `role="toolbar"`，计数位于 `aria-live="polite"` 区域。样式见 `action-bar.css`（槽位 `kxed-action-bar`、`-count`、`-actions`、`-top`、`-bottom`），全选与清除经 `$kxed.request.update` 发送。
- **`Table` 集成** 默认取 `ActionBarPosition::Bottom` 避免勾选时挤压表体，全选发送 `{"$page": true}`（上限 100），通过 `selected_count_label`、`action_bar_label`、`action_bar_position`、`select_all_label` 与 `clear_selection_label` 定制。
- **`List` 集成**
  - 未选中时显示等高的「全选」工具条。
  - 默认取 `Top`（选中后原位替换为 `ActionBar`，设为 `Bottom` 时保留顶部条并在列表末尾浮动），通过 `ListTexts::selected_count`（默认 `sdui-action-bar-selected`「已选 { $count } 项」）、`List::action_bar_position` 与 `action_bar_label` 定制。

### 列表 procedure 作为表格数据源

在 `mount` 或 `event` 中通过 `ProcedureRecordsExt` 调用 `ctx.records(list_orders)?` 可将列表 query procedure 直接作为 `TableState` 的数据源（Fly 回收站等额外参数通过 `ProcedureRecords::with_input` 注入）。

| `TableQuery` | `ListInput` |
|---|---|
| `search`、`column_searches` | `search`、`col_search` |
| `sorts`（`sort`） | `sort`（全部 `SortKey` 列表，支持多列排序） |
| `group`、`filters`、`tree_parent` | `group`、`filters`、`parent` |
| `pagination`（页码或游标）、`per_page` | `page` 或 `after`、`per_page` |
| `visible_columns`、`column_order`、`density`、`capabilities` | 不进 input：只影响展示，可排序、可筛选的列由服务端的 `ListSpec` 判定 |

- **错误映射与适用边界** 输出的 `Collection` 经 `record_page` 转为 `RecordPage`，报错经 `record_failure` 映射为表格四态（403 无权限、404 空页、校验与冲突为不可重试错误、其余为可重试错误）。需要分组汇总、树形子行或展开行预取的表格请继续实现自定义 `RecordSource`。
