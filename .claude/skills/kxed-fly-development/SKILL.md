---
name: kxed-fly-development
description: 新建、修改或审阅 kxed Fly 管理后台页面、资源、表单、只读详情、关联列表与动作时使用；提供同版页面选型顺序、四条简洁交互原则、页面计划模板与六课正反例。
---
先核对当前二进制锁定的 kxed 版本与已启用特性，不静默对照远端主分支，也不要访问已退役的 `kxed.dev`。

```bash
cargo run -- ai describe --json
cargo run -- ai docs show
cargo run -- ai page plan --kind resource --goal "运营在订单页核对状态并执行退款"
```

- 修订号为 `unknown` 或 `-dirty` 时，以当前锁定的本地检出源码与测试为准。
- 完整 API 与分层边界见[界面参考](../../references/livecell.md)、[Fly 设计规范](../../../crates/livecell/docs/FLY-DESIGN.md)、[Fly 手册](../../../crates/livecell/docs/FLY.md)与[表单手册](../../../crates/livecell/docs/SDUI-FORMS.md)。

列表、详情、表单、设置与自定义页的起步写法见 [Fly 设计规范的页面配方](../../../crates/livecell/docs/FLY-DESIGN.md#页面配方)。

## 页面选型顺序

动手前先用一句话答出：**谁在什么对象上，看到什么后，要做哪一个决定**。这句话决定第一屏，再按下面顺序选择入口：

| 顺序 | 业务场景 | 优先选用的现有入口 | 何时换入口 |
| --- | --- | --- | --- |
| 1 | 在一批对象中查找、处理某一条 | `Panel` / `Cluster` 下的 `ResourceContract`（列表 → 详情 / 编辑） | 没有单条主对象、多个数据源共同支持一个任务时，考虑 `PageContract` |
| 2 | 新建与修改同一对象 | 共享 `form()`；差异小用操作条件，结构不同用 `create_form` / `edit_form` | 多步且前一步决定后一步才用 `Wizard` |
| 3 | 只读查询与业务判断 | 简单对象用 `infolist()`，有重点与分组用 `detail()` + `record_heading` + `detail_fields()` | 需挂单张子列表先用 `embedded_relations`；多表混排再评估自定义宿主 |
| 4 | 改状态、填理由、二次确认 | 指定页面/记录/批量作用域的 `ResourceAction`；少量值看 `quick_edit` | 需对照多组数据、编辑长集合或 10+ 控件时优先独立编辑页 |
| 5 | 按维度改规则并看预览 | `PageContract` 组合 `PageTabs`、`FlyForm`、`FlyTable`、`PageBody` | 简单元数据设置先看 `SettingsPage<T>` |
| 6 | 看趋势与指标再下钻 | `DashboardContract` 与统计/图表/`TableWidget` 卡片 | 主任务是逐条处理记录时回列表；混合表单与专用操作换 `PageContract` |
| 7 | 只改某个资源的一页 | 先用配置、页头、局部钩子；需独立生命周期用 `resource_page_override` | 覆写前列出须保留的授权、回跳、错误与刷新行为 |

### 三组易混淆概念

- **页签**：`Tabs` 组织内容（可用 `persist_tab().location(...)` 保留查询参数）；`PageTabs` 同步 URL 业务维度；`EmbeddedRelation` 管理父记录下的子列表。先问是分内容、切维度，还是管子资源。
- **表**：几行说明用只读条目或预载 `Table`；指标摘要用 `TableWidget`；独立筛选分页用 `FlyTable`；沿用资源动作/路由/授权保留 `ListPage`。不要把 `PageGrid::table(TableWidget)` 当成互动列表。
- **表单状态**：资源新建、编辑、行内编辑与动作弹窗各有校验与提交来源；自定义页 `FlyForm` 另有作用域。字段定义可复用，写入范围须按入口选。

## 四条简洁交互原则

1. **即时生效**：能就地完成的操作不强加无意义的二次跳转或人工同步步骤。
2. **系统自做**：资源写操作优先通过 `audit_entity()` 开启自动审计并挂通用修改记录子表；无注册项的系统页默认隐藏导航。
3. **按可逆性与影响面定摩擦**：可逆轻操作低摩擦；高危表单保存用 `FormConfirm`，批量/高危动作加 `ResourceAction::with_preview()` 两步预演；行内开关/下拉与动作确认保持单一事实源。
4. **统一心智模型**：列表、表单、详情、仪表盘与自定义页沿用一致的页头、3 键平铺上限、边距与错误呈现约定。

## 页面计划模板

涉及多区块、多个操作、跨权限或状态变化时，开工前先输出这份短计划（简单加字段可缩为一两句，只对影响结果的业务选择提问；也可用 `cargo run -- ai page plan --kind <kind>` 生成骨架）：

| 要说明的事 | 必须回答 |
| --- | --- |
| 角色与结果 | 谁在什么对象上看到什么，完成后去向哪里 |
| 现有位置 | 复用哪个资源/页面，保留哪些路由、父对象与既有入口 |
| 先后与状态 | 首屏顺序、各区块分页/筛选/维度隔离、未授权区块策略 |
| 数据边界 | 数据来源、币种/时区/统计口径、不从当前分页求总额 |
| 可用性判定 | 局部失败可重试不影响他区、翻页不串页、390px 窄屏可用 |
| 差距与待确认 | 当前版本的宿主边界、额外职责及待业务确认项 |

## 六课实战（正确写法 · 反例 · 验收）

### 第 1 课：加字段与布局分组

- **原则**：在原分组找业务邻居。表单默认宽屏两列、窄屏一列，不写列数；长内容字段自动占整行，长说明的 `Placeholder` 写 `.column_span_full()`，整张单列写 `Schema::columns(1)`。少于 7 项不分组，7–15 项加小标题，超过两屏拆 `Section`。复杂配置放独立编辑页，不硬塞默认窄弹窗。
- **最小正确写法**：

<!-- 不编译：示意最小分组写法，完整工程需在 ResourceContract::form 内引入 kxed::plugins::livecell::sdui::* -->
```rust,ignore
Section::make("联系人").schema(schema![
    TextInput::make("name").label("姓名").required(),
    TextInput::make("role").label("职务"),
    Textarea::make("note").label("备注"),
])
```

- **故意写错的反例**：在表单顶层 `Tabs` 内再套带标题外框的 `Section`（造成双层边框），或在默认窄弹窗里放两列 10+ 控件并硬写 `column_span(2)` 挤窄输入框。
- **验收**：1440px 与 390px 核对左缘对齐、同行等高、无双层边框与无整页横向滚动。

### 第 2 课：表单联动四件事

每个联动开工前写清四件事：**触发项与作用范围、显示与必填条件、切换时如何处理旧值、最终允许提交哪些键**。互相依赖的输入放同一区块，不拆到相邻页签。

| 开关关闭时的写法 | 空值触发必填错误 | 旧值进入提交数据 |
| --- | --- | --- |
| 只设 `Section::body_visible_when(on)` | 是（常见坑） | 是（常见坑） |
| 受控字段同步加 `.visible_when(on)` | 否 | 否 |
| 受控字段加 `.visible_when(on).saved(true)` | 否 | 是 |

- **故意写错的反例**：只用 `body_visible_when` 收起区块，用户关闭开关后点保存仍被隐藏必填项拦截，或旧值悄悄覆盖后端数据。
- **验收**：用 `Validator::from_schema` 与 `Dehydrator::from_schema` 测开关开/关、空值与旧值，覆盖编辑回填、逆向切换与异步选项失效。

### 第 3 课：只读详情与 `detail_fields`

详情从第一屏要回答的判断开始，三条路径同等有效：
1. 简单读取：默认 `infolist()`，或用 `Infolist::make(v).form_fields(Self::form(), ["name"])` 复用叫法与选项。
2. 先有阅读需求：只读对象直接写 `detail()` + `detail_fields()`，无需捏造空表单。
3. 表单与详情共用字段组：抽共享函数按需引用，向导步骤、输入提示与敏感字段不自动搬到详情。

- **故意写错的反例**：在 `detail()` 新增了 `form()` 里没有的 `is_reply` / `reply_count` 条目却漏写 `detail_fields()` —— 详情页有标签无值，数字显示「—」，缺失的布尔值被误判为「否」。
- **最小修正**：实现 `fn detail_fields() -> &'static [&'static str] { &["is_reply", "reply_count"] }`；脱敏与异步查名放服务层投影，不把整条原始记录塞给客户端。
- **验收**：用真值、假值、真实 `0` 与缺失值做对照挂载测试，确认不把缺失布尔误判为假、不把 `0` 显示为「—」。

### 第 4 课：关联与多列表

- **原则**：父记录下挂单张子列表优先用 `embedded_relations`。需要在同一主题混排摘要与多张独立表时，确保每张表有独立实例键、事件命名空间、筛选/排序/分页与局部错误重试。
- **故意写错的反例**：两张关联表共用事件键或分页状态，导致第一张表翻到第 2 页时第二张表跟着串页，或一表查询失败拖垮整页。
- **验收**：核对两表翻页互不影响、一表失败可局部重试、切回列表或切换父记录后旧状态已隔离清理。

### 第 5 课：动作与确认

- **原则**：声明页面/记录/批量作用域；弹窗输入与目标记录分开读取；服务端逐条复核当前对象、权限与幂等键。高危保存用 `FormConfirm`，批量/高危预演用 `ResourceAction::with_preview()`。
- **故意写错的反例**：自定义 `PageContract` 声明了可执行 `ResourceAction` 却未绑定 procedure 也未覆写 `run_action`，点击后弹出假成功提示；或只隐藏前端按钮而服务端不验权。
- **验收**：在 `LivecellRuntime::test` 验证提交后读回结果、失败保留可恢复输入、取消不改对象、撤权后服务端明确拒绝。

### 第 6 课：交付检查与回流 kxed

交付前凑齐三份证据：
1. **声明**：`cargo run -- ai describe --json` 与 `cargo run -- config check` 通过。
2. **挂载**：`LivecellRuntime::test` 覆盖正常路径、空值/0 值/缺失值、联动切换、动作失败与撤权。
3. **浏览器**：真实进入新建、编辑、列表、详情与动作入口，检查 `1440px` 与 `390px` 明暗主题下的尺寸、顺序、溢出、焦点、返回恢复与保存后读回。

遇到框架级通用缺口（如断点错排、外框规则、多列表托管或表单过滤）时，带最小复现与回归用例回到 `kxed` 修复，不在各业务应用里各自打私有 CSS 或手写事件分流补丁。

## 建议源码拆分

沿用 `kxed::plugins::livecell` 与项目已有 `src/admin/` 目录：小资源留单文件；需要拆分时按 `admin/<对象>/{mod,form,detail,table,relations,actions,tests}.rs` 拆分，已有 `members.rs` + `member_view.rs` 类结构就地扩展。
