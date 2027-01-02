# SDUI 表格与批量操作

[组件索引](SDUI.md) · [查询权限](#查询权限和地址同步) · [分页](#数据源和分页) · [错误](#加载和错误状态) · [筛选](#筛选器) · [级联选项](#按站点刷新渠道选项) · [动作列与行内编辑](#动作驱动列与行内编辑) · [批量操作](#批量操作条) · [绑定 Procedure](#列表-procedure-作为表格数据源)

## 表格

`TableState` 保存查询条件和当前页。`RecordSource` 在 `mount` 或 `event` 中异步取数。`TableColumn` 在 `render` 中同步生成单元格。

| 需求 | 从哪里配置 |
| --- | --- |
| 表头排序、搜索和翻页 | `TableQuery` 与 `TableCapabilities`，还要在数据源落实允许的条件和排序 |
| 查看、跳转到详情 | `record_url` 与 `.record_title()`，见[工具栏和列](#工具栏和列) |
| 按值执行操作 | `ActionToggleColumn` 或 `ActionSelectColumn`，绑定已授权的行级动作 |
| 修改单个字段 | `ToggleColumn`、`SelectColumn` 或输入列，用 `Table::edit` 解析更新 |
| 一次操作多行 | [批量操作条](#批量操作条)，服务端读取选中主键后逐条授权 |

下面的成员表支持排序、姓名搜索、分页和批量选择。勾选两人再点「预览归档」，应显示将要归档的人数。示例只读选中集合，不写入数据。

<!-- 不编译：省略了 use 导入与外层页面上下文的用法示例 -->
```rust,ignore
struct Members {
    table: TableState,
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
            .reorderable_columns()
            .pinnable_columns()
            .with_density_select()
            .selectable()
            .bulk_actions(
                Schema::new().component(Action::make("preview_archive").label("预览归档")),
            )
    }
}

impl LiveComponent for Members {
    async fn mount(&mut self, _ctx: &mut MountCtx<'_>) -> LiveResult {
        self.table.load().await;
        Ok(())
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        if event.target == "preview_archive" {
            let selected = self.table.selection(ctx.field_store());
            if selected.is_empty() {
                return Err(LiveError::conflict("请重新选择成员"));
            }
            ctx.notify("info", format!("将归档 {} 名成员", selected.len()));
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

在 `mount` 中从 URL 恢复查询。在 `event` 中处理交互并同步地址。显隐、移动或固定列，以及调整行密度时，`handle` 返回 `Unchanged`，无需重新取数。此时仍要检查地址是否与当前查询一致。

<!-- 不编译：`LiveComponent` 的 `mount` 与 `event` 方法体，读写所在组件的 `self.table` -->
```rust,ignore
async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
    self.table.read_location(ctx.path(), ctx.query());
    self.table.load().await;
    Ok(())
}

async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
    match self.table.handle(&event, ctx).await {
        TableEvent::Reload => self.table.sync_url(ctx),
        TableEvent::Unchanged if !self.table.matches_location() => self.table.sync_url(ctx),
        TableEvent::Unchanged => {}
        TableEvent::Ignored => {
            return Err(LiveError::not_found(format!("unknown event {}", event.target)));
        }
    }
    Ok(())
}
```

沿用上面的成员表时，保留 `preview_archive` 分支，再处理表格事件。同页有多张表时，把 `Ignored` 事件交给下一张表。所有处理器都不认识的事件才返回错误。调整列顺序后复制地址，重新打开应能恢复该顺序。单纯勾选一行不会改变地址。

在 `read_location` 前调用 `declare`，传入 `Table::capabilities()` 允许的查询参数。

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_livecell::sdui::*;

fn users_table(state: &TableState) -> Table {
    Table::make(state)
        .column(TextColumn::make("name").sortable().searchable())
        .filter(SelectFilter::make("role").options([
            FilterOption::new("admin", "管理员"),
            FilterOption::new("editor", "编辑"),
        ]))
        .searchable()
}

fn users_state(source: SharedRecordSource) -> TableState {
    let table = TableState::new("users", source);
    let capabilities = users_table(&table).capabilities();
    table.declare(capabilities)
}
```

- `Table::capabilities()` 返回 `TableCapabilities`，内容来自 `sortable` 排序列、`searchable` 单列搜索、`TableFilter`、`group` 分组列和工具条 `searchable()`。默认排序列和默认分组列不用声明，也能翻转方向。自定义筛选的键用 `TableCapabilities::filters` 补上，再 `merge` 进来。
- 默认排序用 `TableState` 的 `default_sort`、`default_sort_asc`、`default_sort_desc`、`default_sorts` 或 `set_defaults` 设置。`TableState::without_default_sort` 与 `TableQuery::without_default_sort` 关闭默认排序，`PanelDefaults` 也不再补入。
- 点击列头切换排序。
  - 未设默认排序时，依次为升序、降序、清除。
  - 设了单列默认排序（例如 `created_at` 降序）后，点击默认列在降序与升序间切换，切回默认方向时 URL 不带排序参数。点击其他列依次为升序、降序、回到默认排序。
  - 按住 Shift 点击列头，或按 `Shift+Enter`，可叠加多列排序。
  - 用数组写入多列排序时，未声明的列会被忽略。没有一列可用时保留现有排序。
- 未调 `declare` 时，浏览器不能搜索、排序、分组或筛选，只能改页码、每页条数、列设置与密度。声明列名后，未声明列的固定请求会被忽略。`TableQuery::capabilities()` 随查询传给数据源，纯服务端构造的查询可为 `None`。
- `apply_event` 返回 `Ignored`、`Unchanged` 或 `Reload`。`handle_event` 在 `Reload` 时自动取数。`handle` 还把整页全选、树形勾选、展开集合和列顺序的解析结果写回字段存储。
- `sync_url` 调用 `EventCtx::navigate`，新页挂载后释放旧页。选中记录只存在于当前页，分享链接不带勾选状态。
- 搜索词截断至 `MAX_SEARCH_CHARS`（256 字符），每页条数限制在 `1..=MAX_PER_PAGE`（100）。页码模式越界时，`TableState::load` 退回末页重查。总数为 0 时退回第 1 页，与 `PaginationState::set_total` 相同。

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

- `TableState::new` 与 `ListState::new` 接受 `RecordSource`、`SharedRecordSource::new(source)` 或 `record_loader(...)` 异步闭包。数据源用 `query.sorts()` 读取全部排序列，`query.sort()` 只返回首列。
- `Record::keyed` 取出行主键写入 `data-livecell-key`，页面更新时按它复用已有的行。缺少主键时改用行序号。
- `MemoryRecords` 把数据放在进程内存里，多实例部署须改用共享存储的数据源。用 `MemoryRecords::searchable` 指定全局搜索比对哪些字段。它支持多列排序与游标排序，缺失字段与 `null` 等价，大整数与 RFC 3339 时间戳按精确值比较。

要显示总数和任意页跳转，使用标准页码分页。只需要前后翻页时，根据数据源是否使用偏移量选择简单分页或游标。以下设置作用于取数，`Table::pagination_mode` 单独调用只改变分页条。Fly 的 `ResourceContract::pagination_mode()` 同时配置查询与分页条。

| 模式 | 数据源输入和返回值 | 分页条 |
| --- | --- | --- |
| 标准页码（默认） | 按 `offset` 和 `per_page` 取数，`RecordPage::with_total` 返回筛选后总数。只给 `with_more` 时没有完整页码窗口 | 显示范围与总数（`sdui-pagination-total`）。超过 7 页用 `page_items` 折叠中间页。条数下拉取 `per_page_options` 或 `per_page_options_or` |
| 简单分页 | `TableQuery::simple_pagination()` 或 `with_pagination_mode(PaginationMode::Simple)`。数据源用 `with_more` 返回是否还有下一页，可以省去 `COUNT(*)` | 上一页、当前序号、下一页和「第 a-b 条」（`sdui-pagination-range`） |
| 游标分页 | `TableQuery::new().cursor_pagination()`。读 `query.cursor()`，用 `RecordPage::with_cursors(previous, next)` 返回前后游标。提供 `previous_url` 与 `next_url`，行键需为唯一标量 | 与简单分页相同。序号随翻页链接逐页加减，期间有插入或删除时只表示大致位置 |

简单分页可以多取一条来判断 `has_more`，返回前去掉多取的那条。

使用游标分页时，查询条件变化会清空游标。内置游标上限 16 KiB，不携带权限签名，每次加载都要重新授权。排序键最后要包含唯一主键，否则多行同值时会漏行或重复。

验证时让末页只剩一条记录，删除后刷新，检查页码是否退回有数据的页。再换搜索词，确认从第一页开始。可对照[分页回归用例](../src/sdui/table/tests/summary_and_paging.rs)。

### 加载和错误状态

表体用 `data-state` 标出加载结果。刷新保留原记录，由 `data-kxed-busy="true"` 或 `aria-busy="true"` 触发延时遮罩。

| 表体 `data-state` | 触发条件与界面表现 |
| --- | --- |
| `loading` | 首次取数尚未返回时渲染 `skeleton_rows` 行骨架，首行带 `loading_label` 读屏提示 |
| `empty` | 取数成功但记录为空时渲染空态与引导动作 |
| `error` | 可重试的失败保留旧行，另加一行带重试键的 `role="alert"` 提示。`RecordError::permanent` 清空记录与选中项，没有重试键 |
| `forbidden` | `RecordError::forbidden` 只渲染 `forbidden_heading`、错误说明与 `forbidden_actions(..)`，不显示空态动作。它也是永久错误 |

重试键发送 `TableState::reload_action()`，即 `$table.<表>.$reload`。

- `RecordError` 用 `with_builtin_message(builtin.message(key))` 或 `RecordError::translated(...)` 绑定多语言目录。渲染时调 `localized_message(ctx)`，日志读 `message()`。它可以与 `ResourceError` 互转，见[界面语言](SDUI.md#界面语言)。
- SDUI 取数错误的文案键带 `sdui-record-error-` 前缀，应用可在自己的 `.ftl` 目录覆写。
- 主键缺失、主键重复或分页模式不匹配时，页面提示联系管理员。`kxed::livecell` 的 warn 日志用 `reason` 记录原因，取值为 `missing_key`、`duplicate_key` 或 `pagination_mode_mismatch`。
- `record_failure` 遇到 `Unconfirmed`、`Unavailable` 与 `Forbidden` 时，如果文案为空或是框架默认文案，分别改用 `sdui-record-error-unconfirmed`、`sdui-record-error-unavailable` 与 `sdui-record-error-forbidden`。业务自定义文案不会被覆盖。

### URL 参数和内部状态

用表名区分多张表。分页模式由 `TableState::with_defaults` 接收的查询决定。给页码表加 `_cursor` 不会切换到游标模式，给游标表加 `_page` 也不会按偏移量取数。可对照[游标地址测试](../src/sdui/table/tests/cursor.rs)。

| 键 | 含义 |
| --- | --- |
| `<表>_search` | 全局搜索词 |
| `<表>_sort` | 单列名或逗号分隔的多列排序（如 `col1:asc,col2:desc`）；省略时沿用默认排序，空串 `<表>_sort=` 显式清除排序 |
| `<表>_dir` | 单列排序时的方向 `asc`（默认）或 `desc`；多列排序方向内联于 `<表>_sort` |
| `<表>_page` | 1-based 页码（`TableQuery::offset()` 返回 0-based 偏移）。游标模式下是翻页链接累计的页序号（`TableQuery::cursor_page()`），只用于显示，不参与取数 |
| `<表>_cursor` | 仅游标模式使用。当前游标与默认值相同时省略，通常首页没有这个参数。若默认游标非空，回到首页时用 `<表>_cursor=` 显式清空它 |
| `<表>_per_page` | 每页条数，限制在 `1..=MAX_PER_PAGE` |
| `<表>_f_<名>` | 单维筛选值，空串表示清除。多选写成逗号分隔，读回来是数组。其余没有默认值时是字符串，`MemoryRecords` 与 `SeaOrmStore` 按列的布尔或数字类型比对 |
| `<表>_fref` | 不写进 URL 的筛选条件在服务端的句柄，32 位十六进制。用法与失效处理见[筛选器](#筛选器)里的「批量条件与 `<表>_fref` 句柄」 |
| `<表>_tab` | 选中的筛选标签。读取旧链接时也接受 `tab`，有前缀的键优先 |
| `<表>_s_<列>` | 单列搜索词 |
| `<表>_group` / `<表>_group_dir` | 分组列名与方向（`asc` 或 `desc`） |
| `<表>_cols` / `<表>_order` | 逗号分隔的可见列名与用户自定义列顺序（未列出的已声明列按原序排在末尾） |
| `<表>_pin` | 逗号分隔的固定列设置。解码后的 `name:start,seats:end,role:none` 把姓名固定在开头、席位固定在末尾，并取消角色列原有的固定设置 |
| `<表>_density` | 行密度：`large`、`middle`（默认）或 `small` |

自定义筛选器支持多选时，用 `TableFilter::multi_keys` 声明键名，URL 上的值才会读回数组。

- 查询控件写 `field:$table.<表>.<键>`。键包括 `search`、`sort`、`dir`、`page`、`cursor`、`per_page`、`tab`、`f_<名>`、`s_<列>`、`group` 与 `group_dir`。纯数字表名要加下划线前缀，如 `$table._2024`。
- 同一前缀下还保存 `cols`、`order`、`pin`、`density`、`selected`、`expanded`、`details`、`draft_<名>` 与 `filters_open`。全选、展开、列移动按钮经 `data-livecell-update` 与 `data-livecell-update-value` 发送。
- 拖拽重排时，容器写 `data-livecell-reorder="$table.<表>.$reorder"`，行带 `draggable="true"`、`data-livecell-reorder-index`/`key`。放下后由 `TableState::reorder` 返回 `Option<TableReorder>`。
- `selectable()` 开启勾选与整页全选。全选发送 `{"$page": true}`，结果写回 `$table.<表>.selected`，上限 `MAX_PER_PAGE`。查询变化时默认置位 `selection_stale` 并清空选中，`keep_selection_on_reload` 可保留选中。
- 表格下方的选中合计只显示各数值列的合计，已选行数由批量操作条显示。
  - 合计只认行选择框与 `aria-selected` 行，开关列的勾选框不算。
  - 排序号、权重这类相加没有意义的列写 `.extra_attribute("data-numeric", "false")`，不计入合计。
- 有选中行时，单行操作停用，清除选择后恢复。行选择框照常可用，点链接照常跳转，点行内其余位置切换该行勾选。这只改页面呈现，动作与编辑照常在服务端授权和复核。
  - 行操作区整组写 `inert` 与 `aria-disabled="true"`，鼠标与键盘都进不去，按钮取禁用态。平铺动作、「更多」触发键和 `row_actions` 里的自定义控件都在内。
  - `ToggleColumn`、`CheckboxColumn`、`ActionToggleColumn`、`SelectColumn`、`TextInputColumn` 与 `NumberInputColumn` 渲染成禁用。
  - `ActionSelectColumn` 降级为只读徽章。
- 服务端应从 `TableState::selection(ctx.field_store())` 读取选中主键。`bulk_actions` 求值根为 `{"selected": [...], "count": n, "available": m}`，`row_actions` 求值根为单行记录。
- 可编辑列绑定至转义后的 `$table.<表>.$edit.<列>:<行 key>`。在 `event` 中调用 `Table::edit(ctx, event)` 解析并复核，返回 `Option<TableEdit { column, key, value }>`。业务层仍须按 `Viewer` 校验权限。
  - `Table::row_editable_if` 与 `Table::column_editable_if` 同时决定控件是否禁用和 `Table::edit` 是否放行。
  - `Table::column_inline_action`、`Table::column_inline_procedure` 与 `Table::inline_columns` 读取列上声明的动作与 procedure。

| 复核对象 | 服务端放行条件 |
| --- | --- |
| 列 | 已声明可编辑（`TableColumn::accepts_edit`）且表级 `visible` 为真（用户列显隐偏好不影响复核） |
| 行与单元格 | 位于当前页，`row_editable_if` 与 `column_editable_if` 均为真，且列级 `disabled` 求值为假 |
| 下拉 / 数字 / 布尔值 | 下拉值须在当前动态或静态候选选项内。数字须为有限数且满足 `integer`、`min`、`max` 边界。开关与勾选框须为布尔值 |

### 筛选器

`TableFilter` 定义单个筛选维度。用 `Table::filter_bar` 挂上 `FilterBar`，再用 `filters_layout(FiltersLayout)` 选择排布。

缺省排布是 `Bar`，没指定布局的 `FilterBar` 同样取它，Fly 可用 `PanelDefaults::filters_layout` 统一改。显式调用 `.query()`、`.bar()`、`.light()`、`.panel()` 或 `Table::filters_layout` 的选择优先。筛选条件较多或每次查询成本较高时用 `FiltersLayout::Query`，先编辑草稿，点「查询」才提交。只有几个快捷条件时可用 `Light`。

`Bar` 是单行筛选栏，不画卡片：

- 它排在标题带的第二行，搜索框与列设置在第一行。表格没有标题、页签与搜索时，它与右侧的动作、列设置同一行。按钮紧跟最后一个字段，已生效条件标签接在按钮后面，放不下时折行。
- 字段标签只给读屏器，控件用字段标题当占位。下拉与三态未选时显示标题，不显示「全部」。日期区间两端都空时只显示标题。
- 筛选器自带的 `.placeholder(..)` 显示在这一格的悬停提示里。
- 没有基础筛选时只放高级入口，不显示「重置」。

`Bar` 主行没有「查询」按钮，改动即进查询：

| 主行控件 | 提交时机 |
| --- | --- |
| `SelectFilter` 单选（含可搜索）、`TernaryFilter`、`CompositeFilter` 的维度下拉 | 选中值变化 |
| `SelectFilter` 多选（含可搜索） | 下拉收起时整组一次（`Panel` 同此）；收起状态下移除标签立即提交 |
| `DateFilter`、`DateRangeFilter` | 选定日期；区间的两端一次提交 |
| `TextFilter` | 回车或失焦 |
| `NumberRangeFilter` | 回车或焦点离开整组，两端一次提交（`Panel` 同此） |
| `BatchTextFilter` | 失焦（回车是换行） |
| `CustomFilter` | 任一字段 change |

除 `Query` 外，`Table::searchable()` 的搜索框在停止输入后自动查询。「重置」把筛选、搜索与排序恢复成默认值。右侧抽屉与高级搜索里的字段仍写草稿，点抽屉底部的提交键（缺省「查询」）生效。

36rem 以下，`Bar` 栏里只常显搜索框和带已生效条数的「筛选」键：

- 基础筛选与高级筛选进同一个底部抽屉，基础在前。改完点「查询」一次生效并收起。已生效条件标签仍在筛选栏下方。
- 声明了 `AdvancedSearch` 时，基础筛选并进它的面板，`.modal()` 仍是居中弹窗。用 `.inline()` 时表单卡片留在表格上方，基础筛选另进抽屉。
- 筛选键已在表单里声明的基础筛选，窄屏只用表单里那一份。其余基础控件在栏里与抽屉里各渲染一份。
- 绑不了草稿的筛选器由 `TableFilter::has_draft` 返回 `false`，窄屏留在栏里、改动即生效。`CustomFilter::make` 属于这种，要进抽屉改用 `CustomFilter::bound`。

按用途选择筛选器和表单：

- **预设筛选器**
  - `SelectFilter` 默认单选，`multiple()` 启用多选，`searchable()` 在下拉内显示搜索框。可搜索单选有值时可清除并回到「全部」。用 `without_empty()` 或 `without_empty_if(...)` 隐藏空选项及清除键。同字段名的 `SelectFilter`（含放在 `AdvancedSearch` 中的控件）共享 `$async_filter_options` 缓存。三态条件可用 `TernaryFilter`（是、否、全部）。
  - `TextFilter` 默认用 `exact()` 精确匹配。用 `prefix()` 匹配前缀可走前缀索引，`contains()` 匹配包含的文字。以成员表的姓名为例，三种模式分别写 URL 参数 `members_f_name`、`members_f_name_prefix`、`members_f_name_contains`。面板内按回车或触发 change 提交。`rule(Rule)`、`rules([..])` 在浏览器中提示错误。筛选值照常回传，服务端要自行校验。
  - `DateFilter` 选择单日，如会员生日、账期日。URL 参数为 `<表>_f_<键>`（`YYYY-MM-DD`）。
  - `DateRangeFilter` 用单个按钮式输入框显示 `开始 至 结束`，点击打开与 `RangePicker` 相同的[月历弹层](SDUI-FIELDS.md#日期字段)。URL 参数为 `<表>_f_<键>_from` 和 `<表>_f_<键>_to`，占位键为 `sdui-date-from-placeholder` 和 `sdui-date-to-placeholder`。左侧栏提供今日、昨日、近 7 天、近 30 天、本月和上月等快捷预设。
  - `NumberRangeFilter` 在一行里输入上下限，键为 `<键>_min`/`_max`。支持 `integer()`、`step()`、`unit(...)`（或 `suffix(...)`）与 `prefix()`。
  - `BatchTextFilter` 是多行文本框，用逗号或换行分隔批量账号、ID、手机号。支持 `.max_items(10_000)`、`.rows(n)` 与 `.placeholder(...)`。输入内容默认不写入 URL，见下文「批量条件与 `<表>_fref` 句柄」。
  - `CompositeFilter` 在一格里切换多个互斥维度，如「订单号 / 客户姓名」或「账号 / 会员 ID / 手机号」。
    - 默认用下拉切换。调 `.radio()` 后，单选行在上，全宽控件在下，常与 `BatchTextFilter` 组合。
    - 切换维度时，服务端清掉其他维度的草稿。改动即生效的排布里，新维度填上值后，其他维度已生效的条件退出查询。
  - 所有预设筛选器均可调用 `.advanced()` 或 `.tier(FilterTier::Advanced)` 归入折叠行，默认 `FilterTier::Basic` 留在首行。`FilterBar` 用 `.basic(..)`、`.advanced(..)` 与 `.with_visible_count(n)` 控制哪些筛选折叠。
  - `Query` 下启用 `Table::searchable()` 时，搜索框并入查询卡片第 0 格，标签用 `Table::search_label(...)` 定制，按回车即提交。查询卡片上方的标题带里显示可逐项清除的已生效条件标签。
- **业务高级搜索表单（`AdvancedSearch` 与 `AdvancedSearchPanel`）**
  - 多数列表用 `FilterBar::basic` / `FilterBar::advanced` 与 `Table::searchable()` 就够了。会员、转化、存款、订单等列表需要多维组合、按业务域分组、分页签或批量查询时，再声明 `AdvancedSearch`。控件按业务语义与排查习惯摆放，不要照搬数据表列。
  - 用 `AdvancedSearch::new().section(标题, |s| ...).tabs(名, |t| ...)` 组织固定业务控件，挂到 `FilterBar::advanced_search(..)` 或 `Table::advanced_search(..)`。
    - 默认在操作区渲染「高级筛选」按钮并打开右侧抽屉（`.drawer()`），也可切为居中宽弹窗（`.modal()`）或表格上方内联卡片（`.inline()`）。
    - `FiltersLayout::Bar` 下同时声明了 `.advanced(..)` 筛选时，抽屉和弹窗与它共用一个入口和面板，`.advanced(..)` 的字段排在业务表单前面。
    - 表单内的 `SearchTabs` 在浏览器里切换页签，不请求服务端，也不丢未提交的草稿。
  - 要把高级搜索表单放在独立折叠区或侧栏时，用 `AdvancedSearchPanel` 直接渲染。`AdvancedSearchPanel::make(&state, search)` 接收 `FilterState`，`AdvancedSearchPanel::for_table(&state, search)` 接收 `TableState`。表单与使用同一状态的 `Table`/`List` 共享草稿、URL 和已生效条件标签。
  - 可用 `const` 定义前后端共用的筛选键，代替两边各写一遍的字符串。
    - `FilterKey::new("status")` 用于单值、多选与单日筛选，提供 `name()`、`keys()` 与读取方法 `str`、`text`、`bool`、`i64`、`u64`、`f64`、`strings`、`date`。
    - `DateRangeKey::new("created_at")` 用于日期区间，`from_key()` / `to_key()` / `keys()` 返回 `<base>_from` 与 `<base>_to`。读取用 `read(query)` 与 `read_in_tz(query, iana_tz)`。
    - `NumberRangeKey::new("amount")` 用于数值闭区间，`min_key()` / `max_key()` / `keys()` 返回 `<base>_min` 与 `<base>_max`。读取用 `read_i64(query)` 与 `read_f64(query)`。
    - `BatchKey::new("user_ids", 10_000)` 用于批量输入，`max_items()` 返回上限，`read(query)` 拆分并去重。
    - `FilterKeySet` trait（`expand_keys(&self) -> Vec<String>`）把一组键展开成带区间后缀的键名，保持顺序并去重。`str`、`String`、上面四类键、切片、定长数组、`Vec` 及 2~4 元组都已实现。传给后端 `FilterStage` 或 `SeaOrmStore::with_query_filter` 时，展开结果与 UI 控件生成的 `TableCapabilities` 一致。
    - 内置筛选器除 `make(...)` 外，还可用键构造：`SelectFilter::for_key`、`TextFilter::for_key`、`TernaryFilter::for_key`、`DateFilter::for_key`、`DateRangeFilter::for_key`、`NumberRangeFilter::for_key` 与 `BatchTextFilter::for_key`。最后一个沿用键上的 `max_items`。见[键定义实现](../src/sdui/table/query/keys.rs)。
  - 不建常量键时，直接用 `TableQuery` 的方法按键名读取，见[值解析实现](../src/sdui/table/query/values.rs)。
    - 单值与多选用 `filter_str`、`filter_text`、`filter_bool`、`filter_i64`、`filter_u64`、`filter_f64`、`filter_strings`，批量输入用 `filter_batch(key, max_items)`。
    - 日期用 `filter_date`、`filter_date_range` 与 `filter_date_range_in_tz`，数值区间用 `filter_number_range_i64` / `filter_number_range_f64`。
    - 这些方法会裁剪空白并校验边界。`filter_date_range` 按 `ViewerTimezone` 换算成 UTC 半开区间。
  - **批量条件与 `<表>_fref` 句柄**：`BatchTextFilter` 的内容默认不写进 URL，单值超过 2048 字节的普通筛选也不写。框架生成链接时把它们存进服务端进程内存，地址栏、翻页、排序与导出链接用 `<表>_fref=<32位十六进制>` 代替这些条件。
    - 保存的条件按 `viewer_scope`（`tenant + subject`）隔离，30 分钟没有读写就过期。相同条件用 `blake3` 去重。多副本部署需启用会话粘滞。
    - `fref` 已过期、不在当前实例或属于他人时，`TableState::read_location` / `TableState::load` 与 `ListPage` 把表格置为永久错误 `sdui-record-error-filter-expired`。此时不调用数据源，已有记录与页头汇总清空，错误区提供重置筛选链接。重新筛选或重置后恢复。
    - 列表导出按钮与 Fly 导出路由遇到这样的 `fref` 按 `fly-export-filter-expired` 拒绝，不会改为导出全表。
    - 旧书签里已废弃的 `<表>_fc` / `<表>_fm` 会被忽略，下一次翻页、排序或查询时从地址栏清除。
- **自定义筛选器**
  - 不用 `FilterBar` 时，用 `Table::filter(..)` 或 `Table::filters(..)` 逐个添加筛选器，用 `Table::advanced_filter(..)` 添加归入高级抽屉或折叠区的筛选器。
  - `CustomFilter::make` 接收用 `TableState::filter_path` 命名的 Schema。
  - `CustomFilter::bound(label, keys, build)` 用 `PreparedFilter::field_name(key)` 取字段名，用 `PreparedFilter::value`/`text` 赋初值，因此可以写草稿。
  - `PreparedFilter::is_drafting()` 为假（`Panel` 与 `Bar` 主行）时，字段不用声明回传，框架在外层接收 change，改动即生效。为真时等「查询」或「应用」。

| `FiltersLayout` | 展示位置与窄屏响应 | 生效方式 |
| --- | --- | --- |
| `Panel` | 工具条折叠面板，已生效项额外展示指示条与清除链接 | 控件改动立即生效 |
| `Query` | 表格上方的 3 列查询卡，标签在左，首格放 `Table::searchable()` 的搜索框。卡片宽度 62rem 以下 2 列、36rem 以下 1 列。视口 36rem 以下收为抽屉 `$drawer.<表>-filters` | 草稿写 `draft_<键>`，回车或点「查询」/「重置」发 `$table.<表>.$filters` |
| `Bar`（默认） | 标题带第二行的筛选栏，按需带高级抽屉或 `AdvancedSearch`，后面接已生效条件标签。36rem 以下只留搜索框和「筛选」键，全部筛选进底部抽屉 | 基础项即时或回车提交（36rem 以下点提交键），抽屉或弹窗内点提交键（缺省「查询」）生效 |
| `Light` | 工具条内一行摘要标签（取 `TableFilter::summary`），点击展开 `kxedDisclosure` 浮层 | 草稿写 `draft_<键>`，浮层内点「应用」生效 |

`Query` 查询卡带 `role="search"`，右侧固定「查询」「重置」，底部居中的「展开 / 收起」写 `filters_open`。卡片还可挂业务 `AdvancedSearch`（弹窗/抽屉/内联），已生效条件标签排在卡片上方。

`Light` 把 `.advanced()` 的筛选收进行末「展开」键，已生效的照常显示。`SelectFilter::without_empty()` 不选时，标签上用弱化色显示占位（`TableFilter::idle_summary`），说明默认范围。

`Light` 布局有两个入口。`FilterBar::advanced(filter)` 把不常用条件收进「展开」。`Table::advanced_search(search)` 或 `FilterBar::advanced_search(search)` 增加「高级筛选」入口，打开业务高级搜索表单。可用[筛选布局测试](../src/sdui/table/tests/filter_layout.rs)检查已生效条件和默认范围，用[高级搜索测试](../src/sdui/table/tests/filter_bar.rs)检查表单与 `<表>_fref` 句柄。

脱离表格单独筛选 `List` 等组件时，使用同名的 `FilterState` 搭配 `BarFilter`、`QueryFilter` 或 `LightFilter` 共享 URL 查询键（文案可通过 `filter_texts(FilterTexts)` 替换）。

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_livecell::sdui::*;

fn status_filter() -> SelectFilter {
    SelectFilter::make("status").options([
        FilterOption::new("draft", "草稿"),
        FilterOption::new("published", "已发布"),
    ])
}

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

#### 按站点刷新渠道选项

启用 Fly 后，`ListPage` 挂载时会并发加载异步选项。只依赖登录用户的选项用 `options_async`。渠道还取决于当前站点时，在 `ResourceContract::table_for` 里用 `options_async_with_query`，从已生效的 `TableQuery` 读取站点。

<!-- 不编译：改写自 Fly 列表测试，state 为 ResourceContract::table_for 的参数。 -->
```rust,ignore
use kxed_livecell::sdui::*;

let site = SelectFilter::make("site").label("站点").options([
    FilterOption::new("s1", "站点一"),
    FilterOption::new("s2", "站点二"),
]);
let channel = SelectFilter::make("channel")
    .label("渠道")
    .options_async_with_query(|_viewer, query| {
        let site = query.filter("site").and_then(|v| v.as_str()).map(str::to_owned);
        async move {
            Ok(match site.as_deref() {
                Some("s1") => vec![FilterOption::new("c1", "站点一专属渠道")],
                Some("s2") => vec![FilterOption::new("c2", "站点二专属渠道")],
                _ => Vec::new(),
            })
        }
    });
Table::make(state)
    .column(TextColumn::make("title").label("标题"))
    .filter_bar(FilterBar::new().basic(site).basic(channel))
```

上例未选择站点时不提供渠道。先选择「站点一」，再切到「站点二」。当表格产生 `TableEvent::Reload` 时，Fly 只重载依赖查询的选项。`Query` 布局中先点「查询」提交草稿。重载后应只看到「站点二专属渠道」。[级联筛选测试](../src/fly/resource/pages/list/tests_async_options.rs)也覆盖了通过 URL 预选站点再切换的情况。

- 加载器接收 `&Viewer` 与 `&TableQuery`。异步查库前先取出所需的自有值，按用户权限限制候选项。选项刷新不会替应用验证已经提交的站点和渠道组合，列表查询仍须检查二者的归属。
- `AdvancedSearch` 里的 `SelectFilter` 同样自动接入 `options_async` / `options_async_with_query`。同一轮加载按字段键去重，基础与高级搜索使用相同键时应共用相同的选项规则。重载失败时页面会提示错误并保留已有缓存，下一次查询重载时再试。见[列表事件](../src/fly/resource/pages/list/mod.rs)和[选项加载器](../src/sdui/table/component/mod.rs)。
- 数据源已自行处理某个筛选键时，用 `query.without_filter("site")` 取得移除该键的查询副本。要同时取出原值，用可变查询的 `take_filter("site")`。二者都保留当前页码和游标，见[查询实现](../src/sdui/table/query/mod.rs)。

#### 服务端搜索的筛选项

候选项多到要服务端搜索时用 `SelectFilter::remote_options(loader)`，取数函数与表单的[远程选项](SDUI-FIELDS.md#远程选项)同型，隐含可搜索，可再接 `.multiple()`。`ListPage` 与独立的 `FlyTable` 都支持。

- `query.form_state` 是各筛选键的生效值，用 `query.get_str("market")` 读同页其他筛选。`query.field` 是筛选键，`query.selected` 是生效值加未应用的草稿。
- 打开页面与筛选范围变化时取第一页。搜索和「加载更多」只换选项，不重新取列表。
- 第一页取不到时列表照常打开，标签显示原值。用户搜索时照常报错。

### 工具栏和列

- **区域顺序与吸顶**
  - 表格是一块[灰底区块](SDUI-LAYOUT.md#灰底区块) `kxed-table-block`，自上而下依次为标题带、查询表单、白面板与分页条。批量操作条默认浮在视口底部，内联时排在白面板之前。
  - 标题带第一行起始侧 `kxed-table-toolbar-search` 放搜索，末尾侧 `kxed-table-toolbar-options` 放 `toolbar` 动作、分组、密度与列设置；第二行 `kxed-table-toolbar-filters` 放筛选与已生效条件标签。有标题时标题在第一行最前面，搜索随之靠到末尾侧；Fly 列表页默认带标题，用 [`ListPage::table_heading`](FLY.md#列表页的标题带与部件) 改写或隐藏。
  - Fly 列表页例外：搜索框在第二行开头，页签排在容器外，见[列表页的标题带与部件](FLY.md#列表页的标题带与部件)。下一条只说独立使用的表格。
  - 表格没有标题也没有筛选时，顶部筛选标签占标题的位置，外观与详情页[关联子表](FLY.md#关联-crud-页面)的页签一致，搜索、动作与 `toolbar` 内容在同一行靠末尾侧。有标题或有筛选时，标签排在白面板最上面。手机上标签独占标题带第一行。
  - 白面板 `kxed-table-panel` 里是表格，横向滚动条在白面板内。
  - 表格的横向滚动区可用键盘聚焦，可访问名取自 `caption`。用 Tab 进入时显示焦点环，鼠标点按或拖选文字时不显示。
  - Panel 内的表格在 48rem 以上默认把表头吸顶在顶栏下方，用了 `scroll_x`、`min_width` 或固定列也一样。Panel 外与窄屏用 `sticky_header()` 开启，细节见下文「固定列与滚动」。
- **顶部筛选标签**
  - `Table::filter_tabs(FilterTabs)` 渲染标签栏，`TableState::declare_tabs` 登记标签键与附加筛选（每次登记整体替换，标签组可动态生成）。
  - 切换标签写 URL 的 `<表>_tab` 并重置分页，默认保留当前筛选。`TableTab::make("access", "权限").columns(["name", "role"])` 限制该标签显示的列并指定默认顺序。用户设置的列顺序优先，列仍需通过显隐条件。
  - 调用 `FilterTabs::reset_filters_on_switch()` 后，切换标签时筛选、全局搜索与单列搜索回到 `with_defaults` 的取值，默认查询里的固定范围仍在。排序、分组、每页条数与列设置保留。点当前标签不清空。
- **汇总与分组** 数据源通过 `RecordPage::with_summaries` 提供整表汇总、通过 `RecordGroup` 提供分组头与组汇总。列通过 `summarize()`、`summarize_with(...)` 与 `summary_label(...)` 声明汇总渲染，写法见[汇总行与列分组](#汇总行与列分组)。
- **搜索防抖** 全局搜索和单列搜索停止输入 300 毫秒后才请求数据。用 `search_debounce(Duration)` 与 `column_search_debounce(Duration)` 调整。两者分别设置，改一个不影响另一个。
- **生效筛选条** 筛选行里默认列出正在生效的筛选并可逐个清除，`with_active_chips(false)` 关闭。
- **列显隐与密度**
  - 工具条上的列设置入口只显示图标，名称（`columns_label`）只进可访问名，不带悬停说明。
  - 列设置默认列出全部数据列（选择列与操作列除外），勾选写 `<表>_cols`（`Table::visible_column_names` 读取）。`hidden_by_default()` 让列初始收起，`always_visible()` 让列常显、不给勾选框。
  - 列设置顶栏固定显示「已显示 N / M 列」与「全选」「重置」，列表区限高 18rem、在区内滚动。「全选」勾上全部列，已经全选时置灰。「重置」回到 `hidden_by_default()` 声明的默认列，同时删除这张表在浏览器里保存的列宽，恢复列声明的宽度。显示的列已是默认、也没有保存过列宽时，「重置」置灰。两个按钮各写一次 `<表>_cols`，只恢复列宽时不写。整张表只剩一列可见时，它的勾选框禁用。
  - 地址里有 `<表>_cols` 时，它就是完整的可见列清单。没有列入的列都收起，`always_visible()` 的列除外。
  - `reorderable_columns()` 增加移动按钮，顺序写入 `<表>_order`。`pinnable_columns()` 增加固定到两端或取消固定的按钮。用户的 `<表>_pin` 设置优先于列声明，生效后各组内沿用用户指定的顺序。见[固定、取消与重新打开链接的测试](../src/sdui/table/tests/grid.rs)。
  - 列设置默认只在用得上时出现，满足一条即可：有 `hidden_by_default()` 列（且非 `always_visible()`），写了 `reorderable_columns()` 或 `pinnable_columns()`，或地址里已带 `<表>_cols`。其余表格（包括全部列均默认显示的宽表）不放，工具条因此不会为它单独占一行。总要放就写 `with_column_settings()`。
  - `without_column_settings()` 隐藏列设置面板。要限制哪些列可见，还要在列声明中按权限设置 `visible`，并在数据源限制返回字段。
  - `density(TableDensity)` 与 `with_density_select()` 管行高（见[尺寸体系](SDUI-DESIGN.md#尺寸体系)）。
- **宽度与窄屏** `width`、`min_width`、`align` 控制列宽与对齐。`hidden_on_narrow()`（`kxed-col-narrow-hidden`）在 36rem 以下隐藏该列。`Table::stacked_on_narrow()` 在 36rem 以下把每行排成一张白面板，标题列排在最上面，其余每列一行、列名在左取值在右，没有操作的行不留空行。汇总行也排成同样的卡片，没有值的格子不显示。卡片上方只留可排序列的排序按钮。此时不显示列设置，`hidden_by_default()` 的列在这个宽度打不开。
- **调整列宽** 拖动表头分隔条可调宽，双击按内容调整。分隔条获得焦点后，左右键每次调整 16px，按住 Shift 每次调整 48px。列宽最小 72px，声明了更大 `min_width` 的列与截断列受各自的最小宽度限制。`width()` 与 `grow()` 只是初始宽度，可以拖得更窄或更宽：表头与每行单元格都写 `width:var(--kxed-col-<列名>, <声明的宽度>)`，浏览器调宽时改表格上的这个变量。用 `without_resizable()` 关闭某列的调宽手柄。[浏览器](../web/src/components/table/table-grid-helpers.ts)按表格标识在 `localStorage` 保存列宽，存储不可用时刷新后可能丢失。列设置里的「重置」删除保存的列宽，恢复声明的宽度，不影响其他表格。没有列设置面板的表格不保存列宽，调整只在当前页面有效，刷新后回到声明的宽度。分享地址不带列宽。
- **单元格操作** 没有记录入口的行里，点击普通单元格后，用方向键移动焦点，按 Ctrl+C 或 ⌘C 复制单元格文本。指针点击不画焦点框与底色，开始用键盘操作后才显示。已有文本选区时保留浏览器的复制操作。输入框、按钮和链接保留自己的交互。见[表格键盘处理](../web/src/components/table/table-grid.ts)。
- **工具条刷新按钮** `Table::refreshable()` 在工具条右侧选项区渲染刷新按钮，点击发送 `TableState::reload_action()`。文案由 `Table::refresh_label` 定制。`FiltersLayout::Query` 且有查询控件时，按钮改排在表单操作行「查询」「重置」之后。
- **整行可点** 声明了 `record_url` 或 `record_action` 的行，点行内任意非交互区域都进入记录，指针显示手型。链接只写在标题列上，键盘与读屏每行只有这一个入口，点其余格子由[浏览器](../web/src/components/table/table-row-link.ts)触发它。
  - 按钮、开关、复选框和别的链接保留自己的操作。
  - 选择格、展开格、操作格整格不跳转，开关、勾选框、输入框、下拉所在的格子也一样，包括格内的空白处和状态文字。`ActionSelectColumn` 在有选中行时降级成徽章，这一格仍不跳转。
  - 拖选文字、按住 Shift 或 Alt 点击，以及点一下只为收起打开的下拉时都不跳转。
  - 按住 Cmd 或 Ctrl 点行、中键点行，在新标签页打开记录链接。`record_action` 的行没有地址，不开新标签页。
  - 表里已有选中项时，点行改为切换这一行的勾选，不跳转。树形表里半选的父行、收起的子行和别的页上的选中项都算。点链接本身仍然跳转。
  - 主列的单元格渲染成行标题 `<th scope="row">`。按 `td` 选主列单元格的自定义样式或测试要改用类名或 `th`。
  - 标题列自己写了 `.url()`，或没有一列能承载链接时，整行点不动。调试构建渲染到有地址的行时 panic，报出表名、列名与改法。
  - 行内的上移、下移、展开与树开合按钮，可访问名带上这一行标题列的文字（取值为空时用行主键），如「上移：华东一区」。
  - 什么表该整行可点、链接怎么配色见[行点击的写法](#行点击的写法)。
- **标题列** 记录入口写在标题列上，窄屏卡片也用该列作标题。默认取第一个未标 `hidden_on_narrow` 的列。整行可点的表跳过关了 `record_link` 的列（可编辑列、动作列、快捷筛选列），标了 `.record_title()` 的也一样。
  - 首列是状态徽章时，给名称列加 `.record_title()`。主标识始终要可见时一并设置 `.always_visible()`。
  - 整行可点的表里，标题列被列设置或标签页收起后，链接改落到第一个能承载它的列（没有自己的 `.url()`、没关 `record_link`）。
  - 标题列取值为空时显示占位文字并保留入口（列自己的 `.url()` 优先）。整格可点，读屏读到的是行主键。
- **跳转和动作** `record_url` 优先于 `record_action` 与 `record_arguments`。站内跳转用 `record_skeleton(RouteSkeleton)` 或 `record_skeleton_by(|ctx| ..)` 声明骨架。可编辑列、动作列和快捷筛选列默认关闭 `record_link`。
- **展示单元格优先级** 先看 `.url(..)`（可配 `.open_in_new_tab()`、`.skeleton(..)`），再看 `.quick_filter()`、`.filter_link(key)` 或 `.filter_link_value(key, value)`，然后看 `.action(name)` 与 `.action_arguments(args)`（默认 `[row_key]`），最后用记录链接。快捷筛选须声明对应能力，筛选值不能为空。
- **固定列与滚动**
  - `fixed_start()`、`fixed_end()` 可把多列固定在起始侧或末尾侧。行操作列默认固定在末尾，`fixed_actions(width)` 指定列宽，`without_sticky_actions()` 取消固定。未指定数值宽度时，浏览器测量操作列并写入 `--kxed-table-actions-width`。
  - 可见数据列达到 6 列时默认开启横向滚动。用 `without_scroll_x()` 关闭按列数自动开启的行为，存在固定列时仍会开启。`scroll_x(min_width)` 指定最小宽度，`max_height(height)` 限制纵向高度。大数据集使用服务端分页。
  - `sticky_header()` 让表头随页面滚动吸顶，默认关闭。`sticky_header_offset(css)` 指定距视口顶部的距离，缺省 0，Panel 内缺省为顶栏高度 `--kxed-topbar-height`。
    - 有 `scroll_x`、固定列或窄屏溢出时同样生效。表头纵向贴住页面，横向随表体滚动并逐列对齐。固定列的表头格盖住其他表头格和表体固定格，顶栏盖住表头。
    - 设了 `max_height` 的表格在自己的滚动区里吸顶。`stacked_on_narrow()` 的表格在 36rem 以下转成卡片后，排序链接条不吸顶。
    - 页面吸顶依赖浏览器的单轴滚动容器（`@supports named-feature(single-axis-scroll-container)`）。不支持的浏览器里表头随页面滚走，Panel 的默认吸顶也不生效。
  - 列设置与筛选面板的开合只存在浏览器里，勾选列后的重绘不会收起面板。Fly 列表把列集合写进地址时会换页，换页后原本开着的面板重新展开，焦点回到刚点的勾选框。
  - 表格比容器宽时，末端固定列在初始位置盖住它下面的内容列，左缘的阴影提示后面还有内容，向右滚动可看到被盖的列。Tab 键聚焦到被盖住的控件时，滚动区自动滚开。

### 行点击的写法

列表页、详情子表和总览卡片表用同一套写法。

1. **一行有唯一的去处，整行就可点。** 这一行有自己的详情页，就进它。没有详情页、但一行只代表一个对象（同一对象在表里最多出现一行，如部门成员），就进那个对象的详情页。统计报表、键值对照表、同一对象反复出现的流水不做整行跳转。
2. **主列是这一行的名字。** 选人认得出的名称或编号，不选徽标、序号、分数，不是首列时用 `.record_title()` 指定。它显示成正文色、中等字重（`--kxed-font-weight-medium`），行悬停或聚焦时出下划线，底层是真实链接，所在单元格是行标题。
3. **链接色只给去别处的链接。** 另一个对象、筛选后的列表、外部网址用列的 `.url()`，外部网址加 `.open_in_new_tab()`。链接文字写什么就去什么。去处与整行相同的列不写 `.url()`，也不手写 `<a>`。
4. **行尾只放会做事的操作。** 不放「查看」。「编辑」去编辑页，可以保留。打开弹窗或抽屉的动作放行尾按钮，不绑到整行点击上。
5. **勾选了任意一行后，点行是勾选或取消。** 半选的父行和别的页上的选中项也算。没有勾选时点行照常进详情。复选框所在的格子不跳转，链接、按钮和开关各做各的。
6. **没有去处的行不给可点的样子。** 悬停不变色，不出手型。点它会留下一条标记底色，用来核对很宽的行，颜色与悬停色不同，按 Esc 清除。

整行地址在三种表上写法相同，求值根都是当前行，返回空串的行没有整行入口：

<!-- 不编译：截取的片段，省略 use 与外层函数 -->
```rust,ignore
let member = |ctx: &ClosureCtx<'_>| format!("/admin/employees/{}", cell_text(ctx.get("employee_id")));

Table::make(state).column(TextColumn::make("name").label("姓名")).record_url(member);

RepeatableEntry::make("members")
    .table()
    .record_url(member)
    .entry(TextEntry::make("name").label("姓名"));

TableWidget::make("成员").column("name", "姓名").record_url(member);
```

- Fly 资源列表默认进本资源的详情页或编辑页。某一行两个页面都进不了时（例如详情子表只给了 `List` 权限），用资源 `table()` 里声明的 `record_url`。
- `RepeatableEntry` 只在 `table()` 与 `compact_table()` 下支持。它和 `TableWidget` 的链接默认写在首列。名称不在首列时用 `.record_title()` 指定：前者写在子 entry 上（`compact_table` 写在 `RepeatableColumn` 里的 entry 上），后者写在 `TableWidgetColumn` 上，用 `column_with` 加列。主列自带链接或按钮的行没有整行入口。

### 动作驱动列与行内编辑

「停用服务」「修改角色」需要单独的动作授权或二次确认，用动作列。直接修改字段并走统一校验与写入流程，用编辑列。两者的事件和提交数据不同。

以下列分别在停用时弹出确认框、选定新状态时触发 `set_status`。在 Fly 资源的 `actions()` 中同时声明 `toggle_enabled` 与 `set_status` 两个 `ActionScope::Record` 动作，后者通过 `.value_field("status")` 指定写入字段。配置 `authorize_action` 和 `run_action` 或绑定 procedure。完整实现见[动作列示例与用例](../src/fly/resource/tests/action_columns.rs)。

<!-- 不编译：资源的 table 方法片段，动作定义、授权与处理器见上方示例 -->
```rust,ignore
Table::make(state)
    .column(ActionToggleColumn::make("enabled")
        .action("toggle_enabled")
        .confirm_off("确认停用服务？"))
    .column(ActionSelectColumn::make("status")
        .options([
            SelectOption::new("active", "运行中"),
            SelectOption::new("paused", "已暂停"),
        ])
        .action("set_status"))
```

先取消停用，再确认停用并刷新，检查存储结果。换一个无权用户，确认不能触发动作。Fly 会从行尾移除列中已有的入口，保留、折叠或移动动作见[行操作与页头](FLY.md#列表动作列自动桥接与折叠布局)。

- **动作驱动列**
  - `ActionToggleColumn` 不写入 `$edit` store，点击后直接执行行级动作，或先确认再执行，默认关闭整行跳转。开关画成 Switch 的 sm 档（38×20），与表单开关同尺寸，不跟表格密度换档。
    - 当前开闭由 `.state_using(|ctx| ...)` 判定。没有设置时，用 `.on_value(value)` 比较值是否相等。两者都没有时按 `is_truthy` 判断。
    - 用 `.on_action(name)` / `.off_action(name)` 分别指定打开和关闭时的动作。没有指定的方向用 `.action(name)`。
    - 文案用 `.on_label(..)` / `.off_label(..)` / `.without_labels()`。禁用用 `.disabled()`、`.disabled_if(..)`、`.disabled_when_on()`、`.disabled_when_off()`。
    - 打开前确认用 `.confirm_on(..)` / `.confirm_on_description(..)` / `.confirm_on_color(..)`，关闭前确认用 `.confirm_off(..)` / `.confirm_off_description(..)` / `.confirm_off_color(..)`。`.confirm_placement(OverlayPlacement)` 默认 `OverlayPlacement::Start`。列上设置的确认文案与颜色优先于动作自带的 Popconfirm 配置。
    - 输出 `<button type="button" role="switch" aria-checked="...">`，包裹容器带 `data-livecell-key="action-toggle:{col}:{action}:{row_key}"`。动作可以直接触发，也可以用 `Popconfirm` 或 `ModalTrigger`。
  - `ActionSelectColumn` 显示带颜色的徽章，点击后展开行动作菜单。点菜单项执行动作或打开确认浮层，默认关闭整行跳转。
    - 选项用 `.options(..)`（`SelectOption`）或 `.options_with(|ctx| ...)`，颜色用 `.color_for(value, Color)` / `.colors(..)`。
    - 动作用 `.action_for(value, action)` 按选项指定，或用 `.action(name)` 让全部选项共用一个动作。共用时，选中的选项值追加到动作参数。
    - 确认用 `.confirm_for(value, ..)` / `.confirm_for_description(value, ..)` / `.confirm_for_color(value, ..)`，禁用用 `.disabled()` / `.disabled_if(..)`。
    - 菜单不列出当前选中值、禁用项以及无权或未绑定的动作。整列禁用或没有可用项时，显示为只读彩色徽章（`kxed-badge kxed-action-select-badge`）。
  - 在自定义表格里使用这两种列时，实现 `RowActionBindings` trait（`is_allowed`、`resolve`），返回 `BoundRowAction`（`Direct` / `Popconfirm` / `ModalTrigger`）。
    - 用 `Table::with_row_action_bindings(Arc<dyn RowActionBindings>)` 传入。没有传入时按 `BoundRowAction::direct` 直接触发。
    - `Table::claimed_action_names()` 按声明顺序返回各列用到的动作名，已去重。
- **可编辑列**
  - 所有可编辑列共用 `.disabled()`、`.disabled_if(..)`、`.debounce(Duration)`、`.inline_action(name)` 与 `.run(procedure)`。`.run(procedure)` 向页面登记 `ProcedureUsage::Write`。整表的可编辑条件用 `Table::row_editable_if(..)` 与 `Table::column_editable_if(..)` 设置。
  - `ToggleColumn` 支持 `.on_label(..)` / `.off_label(..)` / `.without_labels()`。缺省文案取 i18n 键 `sdui-toggle-on` 与 `sdui-toggle-off`。
    - `.confirm(title)` 在开和关时都确认，`.confirm_turn_on(title)` 与 `.confirm_turn_off(title)` 只确认一个方向。
    - `.confirm_description(..)` 设置说明，`.confirm_color(..)` 默认 `Color::Danger`，`.confirm_placement(OverlayPlacement)` 默认 `OverlayPlacement::Top`。
    - 确认后以 `data-livecell-optimistic="false"` 提交布尔 `$edit`，等服务端返回后再更新显示。
  - `SelectColumn` 支持 `.options(..)`（`ColumnOption`）、`.options_with(|ctx| ...)`、`.empty_option(label)`、`.color_for(value, Color)` / `.colors(..)`。渲染与 `accepts_edit` 使用同一份动态选项。
  - `TextInputColumn` 默认监听 `input` 事件并防抖 500 ms。调用 `.commit_on_change()` 后改为 `change` 事件且防抖归零，失焦或回车立即提交。另支持 `.input_type(..)`、`.numeric()`、`.min(..)`、`.max(..)`、`.step(..)`。
  - `NumberInputColumn` 默认右对齐，使用 `type="number"`，`change` 时立即提交。支持 `.min(f64)`、`.max(f64)`、`.step(f64)`、`.integer()`、`.commit_on_change()` 及 `.prefix`/`.suffix`。服务端 `accepts_edit` 复核有限数、整数与上下限。
  - `CheckboxColumn` 在 `change` 时立即提交布尔值，由 `accepts_edit` 复核。
### 树形表和展开行

- **树形行**
  - 记录带 `Record::with_children`/`with_lazy_children`（`tree_records` 组装），查询调 `TableQuery::with_tree`。
  - 首列按 `tree_indent` 缩进，写 `$table.<表>.expanded` 调 `RecordSource::children`（深度上限 `MAX_DEPTH` = 32）。
- **树形勾选** 只选部分子行时，父行和表头都显示横杠。半选框带有 `aria-checked="mixed"` 与 `data-livecell-indeterminate`。`TableState::check_strictly()` 关闭父子联动，`check_state` 返回 `RowCheckState`。
- **展开行** `expandable(|row| ...)` 接收 `ExpandedRow { ctx, record, detail }`，经 `$table.<表>.details` 调 `RecordSource::detail` 预取详情。
### 数值和日期

- 点分列名可用 `sortable_by` 指定排序字段。`NumberColumn` 支持 `format_number`、`currency`、`prefix`、`suffix` 与 `viewer_locale()`。
- `DateColumn` 和 `DateEntry` 接受 ISO 时间、Unix 秒或毫秒。时刻可用 `viewer_time_zone()`、`relative()`。纯日期用 `calendar_date()`，不加 `data-livecell-tz`。
- `DatePicker` 和 `DateTimePicker` 支持双向时区转换。`DateRangeFilter` 可按 `ViewerTimezone` 或 IANA 时区转换为 UTC 半开区间。
- 使用 `viewer_time_zone()` 显示瞬时时刻时，页面已指定的时区优先，包括显式设置的 UTC。未设置面板时区上下文时，由浏览器按本地时区显示，服务端保留 UTC 回退文本。
- 整数时间戳默认按数值大小判断是秒还是毫秒。要固定时调用 `unix_secs()` 或 `unix_ms()`。`utc()` 或 `without_viewer_time_zone()` 让时刻固定按 UTC 显示。
- `TextColumn::monospace()` 让单元格用等宽字体（`--kxed-font-mono`），适合 ID、哈希与代码；详情里的同类字段用 `TextEntry::monospace()`。它只作用于主值，说明文字仍用正文字体；只要 `description_above`/`description_below` 的说明文字用等宽字（如名称下方的 slug）时加 `description_monospace()`。
- **长文本截断**
  - `limit(n)` 在服务端按字符数切，多宽的屏幕都只给 n 个字符。`truncate()` 让单元格单行显示，宽度取列实际分到的宽度，放不下用省略号，不撑宽表格。

    <!-- 不编译：只有一列的片段，省略外层 Table -->
    ```rust,ignore
    TextColumn::make("url").label("链接").monospace().copyable().truncate()
    ```

  - 悬停说明总是记录原文（显式 `tooltip` 优先）。`copyable()` 的按钮排在文字后面，不参与截断，复制的是原文。
  - 不需要配 `grow()`：空间够时列按全文宽度分配，不够时与其他截断列一起收窄。一列声明了 `grow()` 时它占走剩余宽度，同表其他截断列只剩最小宽度。
  - 列不窄于 8rem（`--kxed-table-truncate-min-width`，`min_width()` 可覆盖），拖拽调宽同样受它限制。
  - `TextColumn::truncate_start()` 把省略号放在开头、露出末尾，适合前缀相同的键。悬停或键盘聚焦看全文，读屏与复制拿到完整取值。
  - 与 `limit(n)` 叠加时先按字符数切，再按宽度截断。`nowrap()` 可以省略；`truncate()` 与 `wrap()` 后声明者生效。
  - `stacked_on_narrow()` 的表格在窄屏卡片里改为折行显示全文。
- **安全与扩展** 编号列用 `nowrap()`/`wrap()`，行操作用 `ActionGroup::overflow(2)`。仅 `TextColumn::html` 直出 HTML，链接走 `is_safe_href`。
- **自定义列** 实现 `TableColumn` 并调 `column_builders!`、`column_link_builders!`、`column_edit_builders!`（见 `examples/livecell-foundation` `/users`）。

### 列类型

列类型决定一格画成什么。文字用 `TextColumn`，其他值按下表换类型。标题、排序、宽度和显隐的写法各类型相同。

| 类型 | 画什么 | 容易错的默认值 |
| --- | --- | --- |
| `BadgeColumn` | 带颜色的徽章 | `TextColumn` 的布尔值默认也画徽章，要原值时调用 `raw_bool()` |
| `BooleanColumn` | 布尔值的文字或图标 | 默认「是」「否」，`enabled()` 换成「已启用」「已停用」，`on_off()` 换成「开启」「关闭」。`as_icon()` 才画图标 |
| `IconColumn` | 按值选图标 | 框架不带业务图标，用 `icon(value, svg)` 或 `boolean(真, 假)` 提供。没有匹配项也没有 `fallback` 时显示原文 |
| `ImageColumn` | 缩略图 | 不安全的地址只画占位。`alt` 默认取列标题 |
| `ColorColumn` | 色块 | 默认只画色块，`with_value()` 同时显示色值。不认识的颜色按文字显示 |
| `ProgressColumn` | 进度条 | 默认范围 0 到 100。默认不显示数值，`with_value()` 打开 |
| `RatingColumn` | 星级，只读 | 默认 5 颗星。值四舍五入到整星，超出范围按边界显示 |
| `MoneyColumn` | 金额 | 默认把值当最小货币单位整数，1234 显示为 12.34。存元为单位的值时调用 `major_units()`，单列覆盖小数位用 `scale(n)`，全进程按币种声明见[账本的小数位](SDUI-DISPLAY.md#账本的小数位) |
| `MultiMoneyColumn` | 同格多币种金额映射 | 按币种分别格式化展示、不跨币种相加，币种之间留间距并可按币种换行；`without_zero()` 隐藏零值，`stacked()` 逐行堆叠 |
| `TagListColumn` | 多个标签徽章 | 数组或按 `separator` 拆分的字符串渲染为徽章组，`max_tags` 控制折叠上限，`color_for` 按值着色 |
| `JsonColumn` | 可展开的 JSON | 默认最多 4 层、每层 20 项、共 100 个节点 |

可以直接编辑的列见[动作驱动列与行内编辑](#动作驱动列与行内编辑)。下面是几种列的写法，`state` 是页面持有的 `TableState`：

<!-- 不编译：截取的片段，省略 use 与外层函数；列定义取自 examples/full-admin -->
```rust,ignore
Table::make(state)
    .column(BooleanColumn::make("active").label("启用").enabled())
    .column(ImageColumn::make("image").label("主图").dimensions(40, 40).alt(field("name")))
    .column(ProgressColumn::make("on_sale_ratio").label("在售占比").value_suffix("%").with_value())
    .column(RatingColumn::make("turnover").label("周转评级").stars(5))
    .column(ColorColumn::make("color").label("颜色"))
    .column(MoneyColumn::make("amount").label("金额").currency_field("currency"))
```

`currency_field` 从同一行读币种代码。全表一个币种时改用 `currency(Currency::from_static("CNY"))`。

### 汇总行与列分组

汇总行放在表尾，分页时也能看到整个结果集的合计。合计由数据源算好，列只负责显示：数据源用 `RecordPage::with_summaries` 或 `MemoryRecords::summarize` 给出数值，列再调用 `summarize()`。忘了在数据源给值时，汇总格是空的。汇总行与数据行同底同线，只有文字加粗。`MoneyColumn::summarize()` 不会把不同币种加在一起。

需要自定义的行时用 `SummaryRow`。`from_values` 写固定内容，`computed` 根据当前页记录和数据源汇总现算。`computed` 拿到的记录只有当前页，用它算整个结果集的比率会偏。

列分组给相邻几列加一层共同表头。`ColumnGroup` 与 `SummaryRow` 从 `kxed::livecell::sdui::table` 引入。

<!-- 不编译：截取的片段，写法取自 src/sdui/table/tests -->
```rust,ignore
Table::make(state)
    .column(TextColumn::make("name").label("订单批次").fixed_start().width("10rem"))
    .column_group(
        ColumnGroup::make("指标")
            .align(ColumnAlign::Center)
            .column(TextColumn::make("cost").label("费用").summarize().summary_label("合计"))
            .column(TextColumn::make("count").label("单数")),
    )
    .summary_row(SummaryRow::from_values([("name", "目标"), ("cost", "1000.00")]))
```

### 空状态

没有记录时默认显示一句「暂无记录」。要引导用户做第一步时，用下面几个方法。设置标题、说明、图标或按钮中的任意一个后，单句提示换成由它们组成的空状态。

| 方法 | 作用 |
| --- | --- |
| `empty_message(..)` | 只换那一句话 |
| `empty_heading(..)`、`empty_description(..)` | 标题和说明 |
| `empty_icon(..)` | 图标 |
| `empty_actions(schema)` | 按钮或链接，例如「新建订单」 |
| `forbidden_actions(schema)` | 无权查看时显示的按钮 |

<!-- 不编译：截取的片段，写法取自 src/sdui/table/tests/aggregate.rs -->
```rust,ignore
Table::make(state)
    .column(TextColumn::make("name").label("姓名"))
    .empty_heading("还没有成员")
    .empty_description("添加第一位成员后会显示在这里")
    .empty_actions([Link::make("新建成员", "/members/create")])
```

用户正在搜索或筛选而结果为空时，自定义的标题和按钮不显示，换成「无匹配结果」和清除筛选按钮。原因是空结果不代表还没有数据。

默认查询（`TableState::with_defaults` 或 `table_defaults()`）里的筛选值不算用户加的条件。取值等于默认值时，空态仍是自定义的说明，也不出现已生效条件标签、条数和清除入口。改成别的值后才出现，点清除回到默认值。默认范围为空而范围外可能有数据时，在 `empty_description` 里提示用户换一个范围。

## 批量操作条

有已选记录时显示 `ActionBar`。它是一条圆角描边卡片，宽度随内容变化。从行首起依次为已选计数、「全选」按钮、竖分隔线、批量动作和清除选择的关闭键（`aria-label` 是「清除选择」）。

- 默认浮在视口底部，距底 30px，带阴影，在主内容区内水平居中。后台骨架有侧栏时让开侧栏当前宽度，没有骨架时按视口居中。
- 进场与浮动条离场有 200ms 的缩放过渡。
- 显示浮动条时，页面末尾留出它的高度。条不超过两行时，分页与页尾操作不会被盖住。
- 窄屏下动作换到第二行。
- 选中行没有任何动作权限时，批量动作与分隔线不显示，计数、「全选」与关闭键保留。
- 弹窗与抽屉正文里的浮动条贴在正文底部，不盖页脚。

同页有多个可勾选数据区且都有选中时：

- 同一位置的浮动条按文档顺序往上堆叠，间隔 8px，页面末尾按条数留出高度。
- 各条默认文案相同，用 `action_bar_label` 与 `selected_count_label` 写明是哪张表，或写 `Top` 让条留在各自数据区上方。
- 宽屏下 `BottomStart` 与 `BottomEnd` 各占一侧，窄屏下两者居中并一起堆叠。
- 一次 Escape 只清除最上面那条。
- 堆叠依赖浏览器的 CSS 锚点定位，不支持的浏览器里几条仍叠在同一位置。

`Table` 的缺省文案写明范围是本页。「已选本页 n 项」的 n 是已选行数，「全选本页 n 项」的 n 是本页可选行数，表头全选框读作「全选本页」。选中集合为空时不输出批量条。批量操作按钮没写变体与尺寸时为 `Default` compact-sm（26px），危险色为 `Outline`，只有图标的为 lg ActionIcon。「全选」为灰色 subtle compact-sm。

沿用[成员表格](#表格)。勾选任意一行后，底部应出现「预览归档」按钮。再勾选一行，点按钮应提示「将归档 2 名成员」。实际写入前，还要逐条校验当前用户的权限。

表格、树形表格和列表都按服务端确认的结果显示勾选状态。点关闭键清除选择后，手动勾选过的行也会取消勾选。等待回执时又勾选了其他行，或用 `$set` 暂存了新选择，先前的回执会保留这些改动。

1. 将 `self.table.selection(ctx.field_store())` 的返回值交给批量动作。它只保留当前页实际加载的主键，包含已加载的树形子行，去重并限制数量。空集合表示没有可操作的记录。
2. 「全选」提交当前页的选择意图。服务端在处理事件时解析，翻页后以新页为准。修改筛选条件、翻页或权限变化后，请重新核对有效选择。
3. 完成批量操作后重新加载数据，用 `self.table.clear_selection()` 作废选择。如果字段存储中已有 `self.table.selected_path()`，再用 `ctx.write_field` 将它写成空数组，避免重挂时回放旧值。

[Fly 列表事件](../src/fly/resource/pages/list/events.rs)展示了成功与批量调用失败后的重载和清理。Fly 资源的批量动作有跳过或失败时该返回什么，见[批量动作的返回值](FLY.md#批量动作的返回值)。[选中记录测试](../src/sdui/table/tests/wire.rs)和[树形表格测试](../src/sdui/table/tests/tree.rs)覆盖翻页与选择上限。

| 方法 | 说明 |
| --- | --- |
| `ActionBar::make(target, selected)` | 绑定选中数组所在的 `field:` 目标路径与当前有效主键列表 |
| `.select_all(value, available)` | 声明全选写入值与当前页可选总数（限当前已加载记录，已选满时自动隐藏按钮） |
| `.actions(schema)` | 挂载 `Action`、`Button` 或 `ActionGroup`。求值根为 `{"selected": [...], "count": n, "available": m}` |
| `.position(ActionBarPosition)` | `Bottom`（默认）浮在底部、主内容区内居中；`BottomStart`、`BottomEnd` 浮在主内容区底部行首或行尾、距边 30px，窄屏下居中；`Top` 内联在数据区上方，只有边框没有阴影 |
| `.without_close_button()` / `.without_close_button_if(..)` | 去掉行尾关闭键，默认显示 |
| `.close_on_escape()` / `.close_on_escape_if(..)` | 按 Escape 清除选择，默认不响应。有浮层、弹窗或抽屉打开时这一下只归它们 |
| `.texts(ActionBarTexts)` | 替换 `label`（默认 `Bulk actions`）、`selected`、`clear`（关闭键的可访问名称）与 `select_all` 文案 |

- 外壳为 `role="group"`，可访问名称取 `label`。计数位于 `aria-live="polite"` 区域，分隔线为竖向 `separator`。样式见 `action-bar.css`，槽位为 `kxed-action-bar`、`-count`、`-divider`、`-actions`、`-close`、`-top`、`-bottom`、`-start`、`-end`。全选与清除经 `$kxed.request.update` 发送。
- `Table` 默认取 `ActionBarPosition::Bottom`，勾选时表体不会移位。全选一次最多选 100 行。
  - 可定制项有 `selected_count_label`、`action_bar_label`、`action_bar_position`、`without_action_bar_close_button`、`action_bar_close_on_escape`、`select_all_label` 与 `clear_selection_label`。
  - `select_all_label` 同时替换表头全选框和批量条全选键两处。
- `List` 未选中时显示等高的「全选」工具条。
  - 默认取 `Bottom`，选中后保留顶部条，`ActionBar` 浮在视口底部。设为 `Top` 时，选中后顶部条原位换成 `ActionBar`。
  - 可定制项有 `ListTexts::selected_count`、`List::action_bar_position`、`without_action_bar_close_button`、`action_bar_close_on_escape` 与 `action_bar_label`。`ListTexts::selected_count` 默认取 `sdui-action-bar-selected`「已选 { $count } 项」。

### 列表 procedure 作为表格数据源

在 `mount` 或 `event` 中通过 `ProcedureRecordsExt` 调用 `ctx.records(list_orders)?` 可将列表 query procedure 直接作为 `TableState` 的数据源（Fly 回收站等额外参数通过 `ProcedureRecords::with_input` 注入）。

| `TableQuery` | `ListInput` |
|---|---|
| `search`、`column_searches` | `search`、`col_search` |
| `sorts`（`sort`） | `sort`（全部 `SortKey` 列表，支持多列排序） |
| `group`、`filters`、`tree_parent` | `group`、`filters`、`parent` |
| `pagination`、`per_page` | 页码和简单分页传 `page`。游标分页在有游标时传 `after`。始终传 `per_page` |
| `visible_columns`、`column_order`、`density`、`capabilities` | 不进 input：只影响展示，可排序、可筛选的列由服务端的 `ListSpec` 判定 |

[procedure 适配器](../src/sdui/table/records/procedure.rs)用 `record_page` 读取 `Collection.data`，按配置字段生成行键。`meta.total` 产生总数。存在布尔值 `meta.has_more` 时才读取 `meta.next_cursor`。输入不携带简单分页的计数策略，是否执行总数查询由 procedure 决定。需要双向游标、分组汇总、树形子行或展开行预取时，用自定义 `RecordSource`。

`record_failure` 将 `Forbidden` 映射为无权限，`NotFound` 映射为空页，`Invalid` 与 `Conflict` 映射为不可重试错误。其他错误的呈现见[加载和错误状态](#加载和错误状态)。
