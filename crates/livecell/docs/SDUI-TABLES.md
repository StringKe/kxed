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

- **能力收集** `TableCapabilities` 汇总 `sortable` 排序列、`searchable` 单列搜索、`TableFilter`、`group` 分组列及工具条 `searchable()`（默认排序/分组列可翻转方向。自定义筛选用 `TableCapabilities::filters` 补充后 `merge`）。
- **排序与默认排序切换** `TableState` 提供 `default_sort`、`default_sort_asc`、`default_sort_desc`、`default_sorts`、`without_default_sort` 与 `set_defaults`（`TableQuery::without_default_sort` 显式关闭全局默认排序）。未设默认排序时，点击列头在「升序 → 降序 → 清除」三态切换；设了默认排序（例如 `created_at` 降序）后，点击默认列在降序与升序间切换（切回默认方向时 URL 保持干净），点击其他列走「升序 → 降序 → 回到默认排序」。按住 Shift 点击列头或键盘 `Shift+Enter` 可叠加多列排序；未声明的排序列数组会被直接忽略，保留现有排序。
- **白名单过滤** 未调 `declare` 时，默认不开放任意搜索、排序、分组和筛选键。页码、每页条数、列设置与密度仍可变化。声明列名后，未声明列的固定请求会被忽略。`TableQuery::capabilities()` 随查询传给数据源，纯服务端构造的查询可为 `None`。
- **事件三态** `apply_event` 返回 `Ignored`、`Unchanged` 或 `Reload`。`handle_event` 在 `Reload` 时自动取数，`handle` 还把整页全选、树形勾选、展开集合和列顺序的解析结果写回字段存储。
- **URL 同步** `sync_url` 调用 `EventCtx::navigate`，新页挂载后释放旧页。选中记录只存在于当前页，分享链接不带勾选状态。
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

要显示总数和任意页跳转，使用标准页码分页。只需要前后翻页时，根据数据源是否使用偏移量选择简单分页或游标。以下设置作用于取数，`Table::pagination_mode` 单独调用只改变分页条。Fly 的 `ResourceContract::pagination_mode()` 同时配置查询与分页条。

| 模式 | 数据源输入和返回值 | 分页条 |
| --- | --- | --- |
| 标准页码（默认） | 按 `offset` 和 `per_page` 取数，`RecordPage::with_total` 返回筛选后总数。只给 `with_more` 时没有完整页码窗口 | 显示范围与总数（`sdui-pagination-total`）。超过 7 页用 `page_items` 折叠中间页。条数下拉取 `per_page_options` 或 `per_page_options_or` |
| 简单分页 | `TableQuery::simple_pagination()` 或 `with_pagination_mode(PaginationMode::Simple)`。可多取一条判断 `has_more`，去掉额外一条并用 `with_more` 返回。支持该模式的数据源可以省去 `COUNT(*)` | 上一页、当前序号、下一页和「第 a-b 条」（`sdui-pagination-range`） |
| 游标分页 | `TableQuery::new().cursor_pagination()`。读 `query.cursor()`，用 `RecordPage::with_cursors(previous, next)` 返回前后游标。提供 `previous_url` 与 `next_url`，行键需为唯一标量 | 与简单分页相同。序号随翻页链接逐页加减，期间有插入或删除时只表示大致位置 |

**游标约束** 查询条件变化会清空游标。内置游标上限 16 KiB，不携带权限签名。每次加载都要重新授权。排序键最后包含唯一主键，避免多行同值时漏行或重复。

验证时让末页只剩一条记录，删除后刷新，检查页码是否退回有数据的页。再换搜索词，确认从第一页开始。可对照[分页回归用例](../src/sdui/table/tests/summary_and_paging.rs)。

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

用表名区分多张表。分页模式由 `TableState::with_defaults` 接收的查询决定。给页码表加 `_cursor` 不会切换到游标模式，给游标表加 `_page` 也不会按偏移量取数。可对照[游标地址测试](../src/sdui/table/tests/cursor.rs)。

| 键 | 含义 |
| --- | --- |
| `<表>_search` | 全局搜索词 |
| `<表>_sort` | 单列名或逗号分隔的多列排序（如 `col1:asc,col2:desc`）；省略时沿用默认排序，空串 `<表>_sort=` 显式清除排序 |
| `<表>_dir` | 单列排序时的方向 `asc`（默认）或 `desc`；多列排序方向内联于 `<表>_sort` |
| `<表>_page` | 1-based 页码（`TableQuery::offset()` 返回 0-based 偏移）。游标模式下是翻页链接累计的页序号（`TableQuery::cursor_page()`），只用于显示，不参与取数 |
| `<表>_cursor` | 仅游标模式使用。当前游标与默认值相同时省略，通常首页没有这个参数。若默认游标非空，回到首页时用 `<表>_cursor=` 显式清空它 |
| `<表>_per_page` | 每页条数，限制在 `1..=MAX_PER_PAGE` |
| `<表>_f_<名>` | 单维筛选值，空串表示清除。多选写成逗号分隔，读回来是数组（自定义筛选器用 `TableFilter::multi_keys` 声明）。其余没有默认值时是字符串，`MemoryRecords` 与 `SeaOrmStore` 按列的布尔或数字类型比对 |
| `<表>_fref` | 非 URL 筛选条件（如 `BatchTextFilter` 或单值超过 2048 字节的筛选项）的服务端快照短句柄（32 位十六进制，按 `viewer_scope` 隔离、30 分钟 TTL）。旧书签中的废弃 `<表>_fc` 与 `<表>_fm` 会被静默忽略，并在下一次翻页、排序或查询时自动清除 |
| `<表>_tab` | 选中的筛选标签。读取旧链接时也接受 `tab`，有前缀的键优先 |
| `<表>_s_<列>` | 单列搜索词 |
| `<表>_group` / `<表>_group_dir` | 分组列名与方向（`asc` 或 `desc`） |
| `<表>_cols` / `<表>_order` | 逗号分隔的可见列名与用户自定义列顺序（未列出的已声明列按原序排在末尾） |
| `<表>_pin` | 逗号分隔的固定列设置。解码后的 `name:start,seats:end,role:none` 把姓名固定在开头、席位固定在末尾，并取消角色列原有的固定设置 |
| `<表>_density` | 行密度：`large`、`middle`（默认）或 `small` |

- **Store 查询路径** 控件写 `field:$table.<表>.<键>`（含 `search`、`sort`、`dir`、`page`、`cursor`、`per_page`、`tab`、`f_<名>`、`s_<列>`、`group`、`group_dir`。纯数字表名补前缀如 `$table._2024`）。
- **Store 视图路径** 同命名域还保存 `cols`、`order`、`pin`、`density`、`selected`、`expanded`、`details`、`draft_<名>` 与 `filters_open`。全选、展开、列移动按钮经 `data-livecell-update` 与 `data-livecell-update-value` 发送。
- **拖拽重排** 容器写 `data-livecell-reorder="$table.<表>.$reorder"`，行带 `draggable="true"`、`data-livecell-reorder-index`/`key`，落定后由 `TableState::reorder` 返回 `Option<TableReorder>`。
- **行选择与失效** `selectable()` 开启勾选与整页全选（发 `{"$page": true}` 写回 `$table.<表>.selected`，上限 `MAX_PER_PAGE`）。查询变化默认置位 `selection_stale` 清空选中（`keep_selection_on_reload` 保留）。表格下方的选中合计只认行选择框与 `aria-selected` 行（开关列的勾选框不算），只显示各数值列合计，已选行数由批量操作条显示。排序号、权重这类相加没有意义的列写 `.extra_attribute("data-numeric", "false")`，不计入合计。
- **有选中行时停用单行操作** 每一行的行操作区整组写 `inert` 与 `aria-disabled="true"`（平铺动作、「更多」触发键和 `row_actions` 里的自定义控件，鼠标与键盘都进不去，按钮取禁用态），`ToggleColumn`、`CheckboxColumn`、`ActionToggleColumn`、`SelectColumn`、`TextInputColumn` 与 `NumberInputColumn` 渲染成禁用，`ActionSelectColumn` 降级为只读徽章。行选择框与标题列进详情照常，清除选择后恢复。这只改页面呈现，动作与编辑照常在服务端授权和复核。
- **批量与行动作求值** 服务端应从 `TableState::selection(ctx.field_store())` 读取选中主键。`bulk_actions` 求值根为 `{"selected": [...], "count": n, "available": m}`，`row_actions` 求值根为单行记录。
- **行内编辑** 可编辑列绑定至转义后的 `$table.<表>.$edit.<列>:<行 key>`，在 `event` 中调用 `Table::edit(ctx, event)` 解析并复核，返回 `Option<TableEdit { column, key, value }>`（业务层仍须按 `Viewer` 校验权限）。`Table::row_editable_if` 与 `Table::column_editable_if` 的判定在渲染禁用态与 `Table::edit` 服务端复核间共用；`Table::column_inline_action`、`Table::column_inline_procedure` 与 `Table::inline_columns` 用于读取列声明的动作与 procedure 绑定。

| 复核对象 | 服务端放行条件 |
| --- | --- |
| 列 | 已声明可编辑（`TableColumn::accepts_edit`）且表级 `visible` 为真（用户列显隐偏好不影响复核） |
| 行与单元格 | 位于当前页，`row_editable_if` 与 `column_editable_if` 均为真，且列级 `disabled` 求值为假 |
| 下拉 / 数字 / 布尔值 | 下拉值须在当前动态或静态候选选项内。数字须为有限数且满足 `integer`、`min`、`max` 边界。开关与勾选框须为布尔值 |

### 筛选器

`TableFilter` 定义单个筛选维度，`FilterBar` 与 `Table::filter_bar` / `filters_layout(FiltersLayout)` 组织顶部 3 列查询卡片、单行筛选栏与已选筛选 Chips。单行筛选栏（`Bar`）和搜索框、列设置排在工具条同一行（排不下时筛选栏整块挪到第二行铺满工具条，按钮紧跟最后一个字段），不画卡片，字段标签只给读屏器，控件改用字段标题当占位（下拉与三态未选时显示标题而不是「全部」，日期区间两端都空时只显示标题），筛选器自带的 `.placeholder(..)` 挪到这一格的悬停提示；没有基础筛选时只放高级入口，不出「重置」。

缺省排布是 `Bar`，没指定布局的 `FilterBar` 同样取它，Fly 可用 `PanelDefaults::filters_layout` 统一改。显式调用 `.query()`、`.bar()`、`.light()`、`.panel()` 或 `Table::filters_layout` 的选择优先。筛选条件较多或每次查询成本较高时用 `FiltersLayout::Query`，先编辑草稿，点「查询」才提交。只有几个快捷条件时可用 `Light`。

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

`Table::searchable()` 的搜索框不分排布（`Query` 除外），停止输入后自动查询。「重置」把筛选、搜索与排序恢复成默认值。右侧抽屉与高级搜索里的字段仍写草稿，点抽屉底部的提交键（缺省「查询」）生效。

36rem 以下 `Bar` 栏里只常显搜索框和带已生效条数的「筛选」键，基础筛选与高级筛选进同一个底部抽屉（基础在前），改完点「查询」一次生效并收起，已生效条件标签仍在筛选栏下方。声明了 `AdvancedSearch` 时基础筛选并进它的面板（`.modal()` 仍是居中弹窗）；`.inline()` 的表单卡片留在表格上方，基础筛选另进抽屉。筛选键已在表单里声明的基础筛选，窄屏只用表单里那一份。其余基础控件在栏里与抽屉里各渲染一份，绑不了草稿的筛选器由 `TableFilter::has_draft` 返回 `false`，窄屏留在栏里、改动即生效。`CustomFilter::make` 属于这种，要进抽屉改用 `CustomFilter::bound`。

- **预设筛选器**
  - `SelectFilter` 默认单选，`multiple()` 启用多选，`searchable()` 在下拉内显示搜索框。可搜索单选有值时可清除并回到「全部」。用 `without_empty()` 或 `without_empty_if(...)` 隐藏空选项及清除键。同字段名的 `SelectFilter`（含放在 `AdvancedSearch` 中的控件）共享 `$async_filter_options` 缓存。三态条件可用 `TernaryFilter`（是、否、全部）。
  - `TextFilter` 默认用 `exact()` 精确匹配。用 `prefix()` 匹配前缀可走前缀索引，`contains()` 匹配包含的文字。以成员表的姓名为例，三种模式分别写 URL 参数 `members_f_name`、`members_f_name_prefix`、`members_f_name_contains`。面板内按回车或触发 change 提交。`rule(Rule)`、`rules([..])` 在浏览器中提示错误。筛选值照常回传，服务端要自行校验。
  - `DateFilter` 为单日选择器（如会员生日、账期日），URL 参数为 `<表>_f_<键>`（`YYYY-MM-DD`）。`DateRangeFilter` 用单个按钮式输入框显示 `开始 至 结束`，点击打开与 `RangePicker` 相同的[月历弹层](SDUI-FIELDS.md#日期字段)。URL 参数为 `<表>_f_<键>_from` 和 `<表>_f_<键>_to`，占位键为 `sdui-date-from-placeholder` 和 `sdui-date-to-placeholder`。左侧栏提供今日、昨日、近 7 天、近 30 天、本月和上月等快捷预设。
  - `NumberRangeFilter`：单行双端数值输入（`<键>_min`/`_max`），支持 `integer()`、`step()`、`unit(...)`（或 `suffix(...)`）与 `prefix()`。
  - `BatchTextFilter`：多行文本框，用于逗号或换行分隔的批量账号、ID、手机号查询，支持 `.max_items(10_000)`、`.rows(n)` 与 `.placeholder(...)`。默认不将原始大文本写入 URL，改由服务端 `<表>_fref` 短句柄在翻页、排序、回退与导出间携带同一批条件（见下文「批量条件与 `<表>_fref` 句柄」）。
  - `CompositeFilter`：单格切换多个互斥维度（如「订单号 / 客户姓名」或「账号 / 会员 ID / 手机号」）。默认下拉切换，调 `.radio()` 可改为上方单选行 + 下方全宽控件（常与 `BatchTextFilter` 组合）；切换维度时服务端自动清理兄弟维度草稿；即时排布里新维度填上值后，兄弟维度已生效的条件随之退出查询。
  - **基础/高级分层与首格搜索**：所有预设筛选器均可调用 `.advanced()` 或 `.tier(FilterTier::Advanced)` 归入折叠行（默认 `FilterTier::Basic` 留在首行）。`FilterBar` 可用 `.basic(..)`、`.advanced(..)` 与 `.with_visible_count(n)` 控制展开/收起；`Query` 下启用 `Table::searchable()` 时搜索框自动并入查询卡片第 0 格（可用 `Table::search_label(...)` 定制标签），工具条下方展示可单项清除的 Active Chips，输入框按回车即提交。
- **业务高级搜索表单（`AdvancedSearch` 与 `AdvancedSearchPanel`）**
  - **选型原则**：多数常规列表只需顶部简单筛选（`FilterBar::basic` / `FilterBar::advanced` 与 `Table::searchable()`），不必为每个列表套一张高级搜索表单；只有会员、转化、存款、订单等确实需要多维组合、按业务域分组、分页签或批量查询的列表才声明 `AdvancedSearch`，控件按业务语义与排查习惯摆放，而不是照搬数据表列。
  - **声明方式与三种载体**：用 `AdvancedSearch::new().section(标题, |s| ...).tabs(名, |t| ...)` 组织固定业务控件，挂到 `FilterBar::advanced_search(..)` 或 `Table::advanced_search(..)`。默认在操作区渲染「高级搜索」按钮并打开右侧抽屉（`.drawer()`），也可切为居中宽弹窗（`.modal()`）或表格上方内联卡片（`.inline()`）。`FiltersLayout::Bar` 下同时声明了 `.advanced(..)` 筛选时，两者共用这一个入口和面板，`.advanced(..)` 的字段排在业务表单前面。表单内 `SearchTabs` 为纯客户端零往返页签，切换页签不丢未提交草稿。
  - **独立摆放（UI 解耦）**：若页面想把高级搜索表单放在表格弹窗之外（例如独立折叠区或侧栏），用 `AdvancedSearchPanel::make(&state, search)` 直接渲染并与 `Table`/`List` 共享同一个 `TableState`（或 `FilterState`），表单的草稿、URL 同步与 Active Chips 自动联动。
  - **类型化筛选键（防前后端键名漂移）**：可用 `const` 定义前后端共享的零开销 `Copy` 键，替代手写字符串键。
    - `FilterKey::new("status")`：单值、多选与单日筛选键，提供 `name()`、`keys()` 与读取方法 `str`、`text`、`bool`、`i64`、`u64`、`f64`、`strings`、`date`。
    - `DateRangeKey::new("created_at")`：日期区间键，`from_key()` / `to_key()` / `keys()` 自动展开 `<base>_from` 与 `<base>_to`，提供 `read(query)` 与 `read_in_tz(query, iana_tz)`。
    - `NumberRangeKey::new("amount")`：数值闭区间键，`min_key()` / `max_key()` / `keys()` 自动展开 `<base>_min` 与 `<base>_max`，提供 `read_i64(query)` 与 `read_f64(query)`。
    - `BatchKey::new("user_ids", 10_000)`：批量输入键，携带 `max_items()` 上限，提供 `read(query)` 拆分去重。
    - `FilterKeySet` trait（`expand_keys(&self) -> Vec<String>`）已为 `str`、`String`、四类类型化键、切片、定长数组、`Vec` 及 2~4 元组实现并自动保序去重；传给后端 `FilterStage` 或 `SeaOrmStore::with_query_filter` 时自动展开区间后缀，与 UI 控件生成的 `TableCapabilities` 一致。
    - 各内置筛选器保留 `make(...)` 并新增 `for_key(...)`：`SelectFilter::for_key`、`TextFilter::for_key`、`TernaryFilter::for_key`、`DateFilter::for_key`、`DateRangeFilter::for_key`、`NumberRangeFilter::for_key` 与 `BatchTextFilter::for_key`（自动继承 `max_items`）。见[键定义实现](../src/sdui/table/query/keys.rs)。
  - **直接按键名读取**：不建常量键时，`TableQuery` 也提供 `filter_str`、`filter_text`、`filter_bool`、`filter_i64`、`filter_u64`、`filter_f64`、`filter_strings`、`filter_batch(key, max_items)`、`filter_date`、`filter_date_range`（及 `filter_date_range_in_tz`）与 `filter_number_range_i64` / `filter_number_range_f64`，统一完成空白裁剪、边界校验和按 `ViewerTimezone` 换算 UTC 半开区间（见[值解析实现](../src/sdui/table/query/values.rs)）。
  - **批量条件与 `<表>_fref` 句柄**：`BatchTextFilter`（或单值超过 2048 字节的普通筛选）不拼明文进 URL，框架在编码链接时自动把非 URL 条件写入服务端进程内快照仓（按 `viewer_scope` = `tenant + subject` 隔离、30 分钟 TTL、`blake3` 去重），地址栏、翻页、排序与导出链接只附带 `<表>_fref=<32位十六进制>`。`TableState::read_location` / `TableState::load` 与 `ListPage` 遇到已过期、跨实例缺失或他人的 `fref` 默认 fail-closed：置为永久错误 `sdui-record-error-filter-expired`（清空快照与页头汇总、不调用数据源，并在错误区提供重置筛选链接），重新筛选或重置后恢复；列表导出按钮与 Fly 导出路由遇到缺失 `fref` 均按 `fly-export-filter-expired` 拒绝，绝不退化为全表列表或全表导出；多副本部署需启用会话粘滞。旧书签中的废弃 `<表>_fc` / `<表>_fm` 会被静默忽略，并在下一次翻页或查询时自动从地址栏清除。
- **自定义筛选器与兼容声明**
  - 既有 `Table::filter(..)`、`Table::filters(..)` 与 `Table::filters_layout(..)` 写法保持完全兼容；`Table::advanced_filter(..)` 可直接向旧式声明追加折叠层筛选器。
  - `CustomFilter::make` 接收用 `TableState::filter_path` 命名的 Schema；`CustomFilter::bound(label, keys, build)` 按 `PreparedFilter::field_name(key)` 适配草稿并用 `PreparedFilter::value`/`text` 赋初值。`PreparedFilter::is_drafting()` 为假（`Panel` 与 `Bar` 主行）时框架在字段外层接住 change，字段不用声明回传，改动即生效；为真时等「查询」或「应用」。

| `FiltersLayout` | 展示位置与窄屏响应 | 生效方式 |
| --- | --- | --- |
| `Panel` | 工具条折叠面板，已生效项额外展示指示条与清除链接 | 控件改动立即生效 |
| `Query` | 上方 `role="search"` 3 列左标签栅格查询卡（合并 `Table::searchable()` 至首格，右侧固定「查询」「重置」（「重置」同时把筛选、搜索与排序恢复成默认值），底部居中原地「展开 / 收起」写 `filters_open`），按需挂载业务 `AdvancedSearch`（弹窗/抽屉/内联）与 Active Chips；卡片宽度 62rem 以下 2 列、36rem 以下 1 列，视口 36rem 以下收为抽屉 `$drawer.<表>-filters` | 草稿写 `draft_<键>`，回车或点「查询」/「重置」发 `$table.<表>.$filters` |
| `Bar`（默认） | 顶部常显单行高频筛选栏，右侧按需挂载高级维度抽屉或 `AdvancedSearch`，下方同步渲染 Active Chips；36rem 以下只留搜索框和「筛选」键，全部筛选进底部抽屉 | 基础项即时或回车提交（36rem 以下点提交键），抽屉或弹窗内点提交键（缺省「查询」）生效 |
| `Light` | 工具条内一行摘要标签（取 `TableFilter::summary`），点击展开 `kxedDisclosure` 浮层。`.advanced()` 的筛选收进行末「展开」键，已生效的照常露出；`SelectFilter::without_empty()` 不选时标签上用弱化色显示占位（`TableFilter::idle_summary`），交代默认范围 | 草稿写 `draft_<键>`，浮层内点「应用」生效 |

在 `Light` 布局区分两个入口。`FilterBar::advanced(filter)` 把不常用条件收进「展开」。`Table::advanced_search(search)` 或 `FilterBar::advanced_search(search)` 增加「高级搜索」入口，打开业务高级搜索表单。可用[筛选布局测试](../src/sdui/table/tests/filter_layout.rs)检查已生效条件和默认范围，用[高级搜索测试](../src/sdui/table/tests/filter_bar.rs)检查表单与 `<表>_fref` 句柄。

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

### 工具栏和列

- **区域顺序与吸顶**
  - 自上而下依次为查询表单、工具条（起始侧 `kxed-table-toolbar-search` 放搜索与筛选，末尾侧 `kxed-table-toolbar-options` 放 `toolbar` 动作、分组、密度与列设置）、生效筛选条、表格（带键盘可聚焦横向滚动区，由 `caption` 提供可访问名，用 Tab 进入时显示焦点环，鼠标点按或拖选文字不显示）与分页条。批量操作条默认浮在视口底部，内联时排在表格之前。
  - Panel 内的表格（含 `scroll_x`、`min_width` 与固定列）在 48rem 以上默认将表头吸顶于顶栏下方；Panel 外与窄屏用 `sticky_header()` 开启，`max_height` 表格在自己的滚动区里吸顶，固定列表头格压在滑过的表头格之上。
- **顶部筛选标签**
  - `Table::filter_tabs(FilterTabs)` 渲染标签栏，`TableState::declare_tabs` 登记标签键与附加筛选（每次登记整体替换，标签组可动态生成）。
  - 切换标签写 URL 的 `<表>_tab` 并重置分页，默认保留当前筛选。`TableTab::make("access", "权限").columns(["name", "role"])` 限制该标签显示的列并指定默认顺序。用户设置的列顺序优先，列仍需通过显隐条件。
  - `FilterTabs::reset_filters_on_switch()` 时筛选、全局搜索与单列搜索回到 `with_defaults` 的取值（默认查询里的固定范围不丢），排序、分组、每页条数与列设置保留，点当前标签不清空。
- **汇总与分组** 数据源通过 `RecordPage::with_summaries` 提供整表汇总、通过 `RecordGroup` 提供分组头与组汇总。列通过 `summarize()`、`summarize_with(...)` 与 `summary_label(...)` 声明汇总渲染。
- **列显隐与密度**
  - 工具条上的列设置入口只显示图标，名称（`columns_label`）只进可访问名，不带悬停说明。
  - 列设置默认列出全部数据列（选择列与操作列除外），勾选写 `<表>_cols`（`Table::visible_column_names` 读取）。`hidden_by_default()` 让列初始收起，`always_visible()` 让列常显、不给勾选框。
  - 列设置顶栏固定显示「已显示 N / M 列」与「全选」「重置」，列表区限高 18rem、在区内滚动。「全选」勾上全部列，「重置」回到 `hidden_by_default()` 声明的默认列，各写一次 `<表>_cols`；已经全选或已经是默认列时对应按钮置灰。整张表只剩一列可见时，它的勾选框禁用。
  - `<表>_cols` 一旦存在即是完整的可见集合：未列入的非常显列收起，旧链接只带部分列时其余列随之收起。
  - `reorderable_columns()` 增加移动按钮，顺序写入 `<表>_order`。`pinnable_columns()` 增加固定到两端或取消固定的按钮。用户的 `<表>_pin` 设置优先于列声明，生效后各组内沿用用户指定的顺序。见[固定、取消与重新打开链接的测试](../src/sdui/table/tests/grid.rs)。
  - Fly 的嵌入式列表（详情页页签里的子表）与自定义页关了分页的 `FlyTable` 在没有全局搜索、单列搜索、筛选器、高级搜索、筛选标签和 `hidden_by_default()` 列时默认不放列设置，上方因此不会为它单独占一行。写 `with_column_settings()`、`reorderable_columns()` 或 `pinnable_columns()` 仍然放。
  - `without_column_settings()` 隐藏列设置面板。要限制哪些列可见，还要在列声明中按权限设置 `visible`，并在数据源限制返回字段。
  - `density(TableDensity)` 与 `with_density_select()` 管行高（见[尺寸体系](SDUI.md#尺寸体系)）。
- **宽度与窄屏** `width`、`min_width`、`align` 控制列宽与对齐。`hidden_on_narrow()`（`kxed-col-narrow-hidden`）在 36rem 以下隐藏该列，`Table::stacked_on_narrow()` 则在 36rem 以下将每行转为堆叠卡片，此时不显示列设置，`hidden_by_default()` 的列在这个宽度打不开。
- **调整列宽** 拖动表头分隔条可调宽，双击按内容调整。分隔条获得焦点后，左右键每次调整 16px，按住 Shift 每次调整 48px。列宽最小 72px。用 `without_resizable()` 关闭某列的调宽手柄。[浏览器](../browser/extensions/table-grid-helpers.ts)按表格标识在 `localStorage` 保存列宽，存储不可用时刷新后可能丢失。分享地址不带列宽。
- **单元格操作** 没有记录入口的行里，点击普通单元格后，用方向键移动焦点，按 Ctrl+C 或 ⌘C 复制单元格文本。指针点击不画焦点框与底色，开始用键盘操作后才显示。已有文本选区时保留浏览器的复制操作。输入框、按钮和链接保留自己的交互。见[表格键盘处理](../browser/extensions/table-grid.ts)。
- **工具条刷新按钮** `Table::refreshable()` 在工具条右侧选项区渲染刷新按钮（文案由 `Table::refresh_label` 定制；`FiltersLayout::Query` 且有查询控件时改排在表单操作行「查询」「重置」之后），点击发送 `TableState::reload_action()`（`$table.<表>.$reload`）。
- **整行可点** 声明了 `record_url` 或 `record_action` 的行，点行内任意非交互区域都进入记录，指针显示手型。链接只写在标题列上，键盘与读屏每行只有这一个入口，点其余格子由[浏览器](../browser/extensions/table-row-link.ts)触发它。
  - 按钮、开关、复选框和别的链接各做各的事。选择格、展开格、操作格，以及开关、勾选框、输入框、下拉所在的格子，空白处和状态文字也不跳转；`ActionSelectColumn` 有选中行时降级成徽章，这一格同样不跳转。拖选文字、按着修饰键点击，以及点一下只为收起打开的下拉时都不跳转。有选中行时点其余格子照常进入记录。
  - 标题列自己写了 `.url()` 或关闭了 `record_link` 时没有整行入口。
- **标题列** 承接记录入口的列，窄屏卡片也用该列作标题。默认取第一个未标 `hidden_on_narrow` 的列。首列是状态徽章时，给名称列加 `.record_title()`。主标识始终要可见时一并设置 `.always_visible()`。标题列取值为空时显示占位文字并保留入口（列自己的 `.url()` 优先），整格可点，读屏读到的是行主键。
- **跳转和动作** `record_url` 优先于 `record_action` 与 `record_arguments`。站内跳转用 `record_skeleton(RouteSkeleton)` 或 `record_skeleton_by(|ctx| ..)` 声明骨架。可编辑列、动作列和快捷筛选列默认关闭 `record_link`。
- **展示单元格优先级** 先看 `.url(..)`（可配 `.open_in_new_tab()`、`.skeleton(..)`），再看 `.quick_filter()`、`.filter_link(key)` 或 `.filter_link_value(key, value)`，然后看 `.action(name)` 与 `.action_arguments(args)`（默认 `[row_key]`），最后用记录链接。快捷筛选须声明对应能力，筛选值不能为空。
- **固定列与滚动**
  - `fixed_start()`、`fixed_end()` 可把多列固定在起始侧或末尾侧。行操作列默认固定在末尾，`fixed_actions(width)` 指定列宽，`without_sticky_actions()` 取消固定。未指定数值宽度时，浏览器测量操作列并写入 `--kxed-table-actions-width`。
  - 可见数据列达到 6 列时默认开启横向滚动。用 `without_scroll_x()` 关闭按列数自动开启的行为，存在固定列时仍会开启。`scroll_x(min_width)` 指定最小宽度，`max_height(height)` 限制纵向高度。大数据集使用服务端分页。
  - `sticky_header()` 让表头随页面滚动吸顶（默认关闭），`sticky_header_offset(css)` 指定距视口顶部的距离（缺省 0，Panel 内缺省为顶栏高度 `--kxed-topbar-height`，表头停在顶栏下沿）。横向滚动区（`scroll_x`、固定列、窄屏溢出）里同样生效：整个表头纵向贴住页面，横向随表体滚动并逐列对齐，固定列表头格压在滑过的表头格与表体固定格之上，顶栏压在表头之上。设了 `max_height` 的表格仍在自己的滚动区里吸顶；`stacked_on_narrow()` 的表格在 36rem 以下转成卡片后，排序链接条不吸顶。
  - 页面吸顶依赖浏览器的单轴滚动容器（`@supports named-feature(single-axis-scroll-container)`）；不支持的浏览器里表头随页面滚走，Panel 的默认吸顶同样只在支持时生效。
  - 列设置与筛选面板的开合只存在浏览器里，勾选列后的重绘不会收起面板。Fly 列表把列集合写进地址时会换页，runtime 按面板绑定的字段路径重新展开原本开着的面板，焦点回到刚点的勾选框。
  - 表格比容器宽时，末端固定列在初始位置盖住它下面的内容列，固定列左缘出现阴影提示后面还有内容，向右滚动即可完整看到被盖的列；Tab 键聚焦到被盖住的控件时滚动区自动滚开，不让焦点留在固定列下面。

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
  - `ActionToggleColumn`：不写入 `$edit` store，点击直接执行或确认后派发行级动作，默认关闭整行跳转。开关画成 Switch 的 sm 档（38×20），与表单开关同尺寸，不跟表格密度换档。
    - 状态与动作：`.make(name)`、`.state_using(|ctx| ...)`（自定义当前开闭判定）、`.on_value(value)`（未设 `state_using` 时按值相等判断，均缺省时按 `is_truthy`）、`.on_action(name)` / `.off_action(name)` / `.action(name)`（当前为开时取 `off_action` 回退 `action`，关时取 `on_action` 回退 `action`）。
    - 文案与禁用：`.on_label(..)` / `.off_label(..)` / `.without_labels()`；`.disabled()`、`.disabled_if(..)`、`.disabled_when_on()`、`.disabled_when_off()`。
    - 方向性确认：`.confirm_on(..)` / `.confirm_on_description(..)` / `.confirm_on_color(..)`、`.confirm_off(..)` / `.confirm_off_description(..)` / `.confirm_off_color(..)`、`.confirm_placement(OverlayPlacement)`（默认 `OverlayPlacement::Start`）；列级确认文案与颜色覆盖绑定动作自带的 Popconfirm 配置。
    - DOM 渲染：输出 `<button type="button" role="switch" aria-checked="...">`，包裹容器带 `data-livecell-key="action-toggle:{col}:{action}:{row_key}"`，支持直接触发、`Popconfirm` 与 `ModalTrigger`。
  - `ActionSelectColumn`：以紧凑着色徽章下拉触发器展开行动作菜单，点击目标项派发动作或打开确认浮层，默认关闭整行跳转。
    - 选项与颜色：`.make(name)`、`.options(..)`（`SelectOption`）、`.options_with(|ctx| ...)`、`.color_for(value, Color)` / `.colors(..)`。
    - 动作与确认：`.action_for(value, action)` / `.action(name)`（单动作模式向参数追加当前选项值）、`.confirm_for(value, ..)` / `.confirm_for_description(value, ..)` / `.confirm_for_color(value, ..)`、`.disabled()` / `.disabled_if(..)`。
    - 过滤与降级：自动过滤当前选中值、禁用项以及无权或未绑定的动作；整列禁用或无可用操作项时降级为只读彩色徽章（`kxed-badge kxed-action-select-badge`）。
  - **自定义表格** `ActionToggleColumn` 与 `ActionSelectColumn` 只依赖 `RowActionBindings` trait（`is_allowed`、`resolve`）与 `BoundRowAction`（`Direct` / `Popconfirm` / `ModalTrigger`）。通过 `Table::with_row_action_bindings(Arc<dyn RowActionBindings>)` 注入权限与触发解析器（未注入时退回 `BoundRowAction::direct`），通过 `Table::claimed_action_names()` 按声明顺序收集去重后的列认领动作名。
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
- **树形勾选** 只选部分子行时，父行和表头都显示横杠。半选框带有 `aria-checked="mixed"` 与 `data-livecell-indeterminate`。`TableState::check_strictly()` 关闭父子联动，`check_state` 返回 `RowCheckState`。
- **展开行** `expandable(|row| ...)` 接收 `ExpandedRow { ctx, record, detail }`，经 `$table.<表>.details` 调 `RecordSource::detail` 预取详情。
### 数值和日期

- 点分列名可用 `sortable_by` 指定排序字段。`NumberColumn` 支持 `format_number`、`currency`、`prefix`、`suffix` 与 `viewer_locale()`。
- `DateColumn` 和 `DateEntry` 接受 ISO 时间、Unix 秒或毫秒。时刻可用 `viewer_time_zone()`、`relative()`。纯日期用 `calendar_date()`，不加 `data-livecell-tz`。
- `DatePicker` 和 `DateTimePicker` 支持双向时区转换。`DateRangeFilter` 可按 `ViewerTimezone` 或 IANA 时区转换为 UTC 半开区间。
- 使用 `viewer_time_zone()` 显示瞬时时刻时，页面已指定的时区优先，包括显式设置的 UTC。未设置面板时区上下文时，由浏览器按本地时区显示，服务端保留 UTC 回退文本。
- `TextColumn::monospace()` 让单元格用等宽字体（`--kxed-font-mono`），适合 ID、哈希与代码；详情里的同类字段用 `TextEntry::monospace()`。只要 `description_above`/`description_below` 的说明文字用等宽字（如名称下方的 slug）时加 `description_monospace()`。
- **安全与扩展** 编号列用 `nowrap()`/`wrap()`，行操作用 `ActionGroup::overflow(2)`。仅 `TextColumn::html` 直出 HTML，链接走 `is_safe_href`。
- **自定义列** 实现 `TableColumn` 并调 `column_builders!`、`column_link_builders!`、`column_edit_builders!`（见 `examples/livecell-foundation` `/users`）。

## 批量操作条

`ActionBar` 在存在已选记录时出现，是一条随内容定宽的圆角描边卡片，从行首起依次为已选计数、「全选」按钮、竖分隔线、批量动作和清除选择的关闭键（`aria-label` 是「清除选择」）。默认浮在视口底部、在主内容区内水平居中（后台骨架有侧栏时让开侧栏当前宽度，没有骨架时按视口居中）、距底 30px、带阴影，进场与浮动条离场有 200ms 的缩放过渡；浮动条在场时页面末尾让出它的高度，条不超过两行时分页与页尾操作不会被盖住。窄屏下动作换到第二行。选中行没有任何动作权限时只剩计数与关闭键。

- **弹窗与抽屉** 正文里的浮动条改为贴在正文底部，不盖页脚。弹窗或抽屉打开期间 Escape 归它们，条上的 `close_on_escape` 不生效。
- **同页多个可勾选数据区** 两边都有选中时，同一位置的浮动条按文档顺序往上堆叠，间隔 8px，页面末尾按条数让位。各条默认文案相同，用 `action_bar_label` 与 `selected_count_label` 写明是哪张表，或写 `Top` 让条留在各自数据区上方。宽屏下 `BottomStart` 与 `BottomEnd` 各占一侧，窄屏下两者居中并一起堆叠。一次 Escape 只清除最上面那条。堆叠依赖浏览器的 CSS 锚点定位，不支持的浏览器里几条仍叠在同一位置。

`Table` 的缺省文案写明范围是本页：「已选本页 n 项」「全选本页 n 项」（n 为本页可选行数），表头全选框读作「全选本页」。选中集合为空时不输出批量条。批量操作按钮没写变体与尺寸时为 `Default` compact-sm（26px），危险色为 `Outline`，只有图标的为 lg ActionIcon；「全选」为灰色 subtle compact-sm。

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

- **无障碍与样式** 外壳为 `role="group"`，可访问名称取 `label`；计数位于 `aria-live="polite"` 区域，分隔线为竖向 `separator`。样式见 `action-bar.css`（槽位 `kxed-action-bar`、`-count`、`-divider`、`-actions`、`-close`、`-top`、`-bottom`、`-start`、`-end`），全选与清除经 `$kxed.request.update` 发送。
- **`Table` 集成** 默认取 `ActionBarPosition::Bottom` 避免勾选时挤压表体，全选发送 `{"$page": true}`（上限 100），通过 `selected_count_label`、`action_bar_label`、`action_bar_position`、`without_action_bar_close_button`、`action_bar_close_on_escape`、`select_all_label` 与 `clear_selection_label` 定制。`select_all_label` 同时替换表头全选框和批量条全选键两处。
- **`List` 集成**
  - 未选中时显示等高的「全选」工具条。
  - 默认取 `Bottom`（保留顶部条，`ActionBar` 固定在视口底部浮动；设为 `Top` 时选中后原位替换为 `ActionBar`），通过 `ListTexts::selected_count`（默认 `sdui-action-bar-selected`「已选 { $count } 项」）、`List::action_bar_position`、`without_action_bar_close_button`、`action_bar_close_on_escape` 与 `action_bar_label` 定制。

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
