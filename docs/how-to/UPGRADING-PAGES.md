# 升级页面代码：Fly 与 SDUI

本篇面向用 `kxed-livecell` 写页面的应用，逐项改掉旧接口和旧缺省值。先按[升级总览](UPGRADING.md)换好依赖。应用自己写的样式和脚本另看[升级样式与脚本](UPGRADING-STYLES.md)。

## Fly 自定义页面迁移（从 `PageSchema` 到 `PageContract`）

原来的 `PageSchema` 以及 `Panel::page_schema` / `Cluster::page_schema` 已移除，统一由 [`PageContract`](../../crates/livecell/docs/FLY.md#自定义页面)、`PageGrid` 与 `Panel::fly_page` / `Cluster::fly_page` 接管，同时补齐实时鉴权、403/503 错误页、`PageActions` 页头与 390px 窄屏单列降级。

1. 新建页面结构体并实现 `PageContract`：`route()` 返回原路径段（如 `"workbench"`），`localized_label` 返回导航与页头标题，在 `mount` 加载所需指标或表格数据。
2. 将原 `PageSchema::make(..)` 中的 `.stat(..)`、`.span(..)`、`.chart(..)`、`.table(..)` 块原样迁入 `render` 中的 `body.grid(PageGrid::new()...)`；若页面同时包含维度切换、配置表单或附属表，直接在同一 `PageBody` 中组合 `PageTabs`、`FlyForm`、`FlyTable` 与 `PageContract::actions()`。
3. 将注册调用由 `Panel::page_schema(path, label, ..)` 或 `Cluster::page_schema(..)` 改为 `Panel::fly_page(factory)`（需覆写路由时用 `Panel::fly_page_at(path, factory)`）或 `Cluster::fly_page(factory)`。
4. 在应用里验证：有权限时导航与页面正常打开、窄屏下多列栅格自动折为单列，无权限时隐藏导航且直访返回 403。

## 弹窗字段开始按记录校验

`Record` 动作的弹窗里，`visible`、`required_if` 或选项读 `ctx.record()` 的字段，此前提交时读不到记录，值被丢弃，校验被跳过，页面仍提示成功。现在提交时读同一条记录，升级后要核对三件事：

- 以前能提交的空值或错误格式会被拦下，并在弹窗里显示错误。
- `run_action` 或 procedure 会收到这些字段的值。为绕开丢值写的兜底可以删掉。
- 页面停留期间记录在服务端已不可用时，提交返回无权限，刷新后重试。

在应用里搜索弹窗 schema 中的 `ctx.record()`，对每个动作各提交一次空值和一次正确值，再回查数据是否写入。

## RichText 字段迁移（从文档 JSON 到 HTML）

`RichText` 的取值是 [HTML 字符串](../../crates/livecell/docs/SDUI-FIELDS.md#富文本正文)，编辑器是 Jodit。框架不读文档 JSON。`0.0.19-alpha` 及更早的标签存的就是 HTML，数据不用转换，从第 3 步开始；跟随主干用过文档 JSON 的应用从第 1 步开始。

1. 用升级前的版本把存量 JSON 转成 HTML：调用旧的 `RichTextDoc::to_html(image_url, target_url)`。
   - `image_url` 返回 `/kxed-media/<token>`，再把结果里的 `/kxed-media/` 替换成 `media:`。旧接口会丢掉不是 http 或站内路径的图片地址，所以不能直接返回 `media:`。
   - `target_url` 返回占位地址 `https://link-target.invalid/<id>`，再把结果里的 `href="https://link-target.invalid/` 替换成 `data-link-target="`，字段用 `link_target_attribute` 改过属性名时换成那个名字。返回 `None` 时链接只剩文字，目标标识会丢失。
   - 旧版把颜色、背景色、字号、行距与对齐输出成 `data-kxed-text-color`、`data-kxed-text-background`、`data-kxed-text-size`、`data-kxed-line-height` 与 `data-kxed-text-align`，表格包在 `data-kxed-table` 里。新版不带这些样式。要保留版式，从升级前版本的 `crates/livecell/assets/richtext-body.css` 取出这些属性与 `table`、`th`、`td` 的规则，以及让空段落和连续空格可见的 `:empty::before` 与 `white-space` 规则，放进自己的 `content_css`。选择器去掉 `.kxed-rich-text-body` 前缀，`--kxed-rich-text-size-small`、`-large`、`-huge` 换成 `0.85em`、`1.25em`、`1.5em`。
2. 把列改成文本列，实体里的类型改成 `String`，空文档写空串。读表单数据时按字符串取值。
3. 改写编译不过的调用：`RichText::value` 传字符串，`RichTextTool::Heading` 换成 `Heading2` 或 `Heading3`。删除 `RichTextTool::DEFAULT`、`link_protocols`、`image_verify_token`、`image_unverified_tokens`、`RichTextDoc`、`RichTextRules` 与 `Dehydrate.sanitize_html` 的引用。`0.0.19-alpha` 的 `link_label`、`unlink_label`、`url_label` 与 `url_placeholder` 也已删除：链接面板是 Jodit 原生界面，文案随界面语言。
4. 展示处用 `TextEntry::rich_text(content_css, image_url)`。自己输出正文时，先把 `media:<token>` 换成真实地址。
5. 正文可能来自不可信的人时，在保存或展示前自己处理。框架不过滤 `RichText` 的内容。
6. 在应用里验证：打开已有记录，不改内容直接保存，数据库里的正文不变；再插入一张图片保存，详情页能显示。

## Livecell / SDUI / Fly 统一组合与契约升级

同一功能的两套旧写法和只在特定位置可用的接口已经移除，动作、插槽、字段联动与页面组合各用一套统一的声明。先在应用里搜索下表第一列的旧名字并按第三列替换。

| 已删除或变更的接口 | 现在的行为 | 迁移 |
| --- | --- | --- |
| `OperationAction::resource_action(&self)` | 已删除（此前会丢弃授权与执行回调） | 改用 `op.into_action()` 或 `ResourceAction::from(op)`，无损保留全部回调 |
| `OperationAction::authorize`（在页面与直接调用间上下文不同） | 渲染期目标可见性走 `authorize_target(&OperationTargetCtx)`；提交期 `authorize` 统一接收已校验表单数据 | 按钮是否显示改写到 `authorize_target`，依赖表单字段的业务鉴权留在 `authorize` |
| `ResourceContract::actions() -> Vec<ResourceAction>` | 改为实例方法 `fn actions(&self) -> Vec<ResourceAction>`，可直接捕获 service/db | 给签名补上 `&self`，业务动作迁入 `OperationAction` 消除 `actions`/`authorize_action`/`run_action` 三处拆分 |
| `hint_action`、`Field::after_label_component`、`Section::heading_suffix` | 已删除；字段 8 个插槽与 `Section`/`CollapsePanel`/`Drawer`/`Modal`/`Table` 统一收 `IntoSchemaSlot`（文本自动 HTML 转义，组件与 `Action` 原位保留在 `RenderCtx`） | 直接把文本、组件、动作或元组传入 `after_label` / `after_content` / `Section::header_actions` / `Section::footer`；原始 HTML 显式传 `PreEscaped` 或 `SchemaSlot::raw_html` |
| `Section::body_visible_when`（此前仅视觉隐藏） | 容器 `visible_when` 与 `body_visible_when` 统一向子字段传播条件：隐藏即不校验不提交，除非子字段显式 `.saved(true)` | 纯视觉折叠改用 `Section::collapsible()` / `collapsed()`；整组停用不再需要给每个子字段重复写 `visible_when` |
| `ResourceContract::{create_form, edit_form, validator, create_validator, edit_validator, dehydrator, create_dehydrator, edit_dehydrator}` | 已删除，统一为 `FormScope { Create, Edit, InlineEdit, Import }` + `form_for(&self, scope)` / `validator_for(&self, scope)` / `dehydrator_for(&self, scope)` | 按 `scope` 覆写 `form_for`（或继续用静态 `form()`）；自定义校验/脱水只覆写 `validator_for` / `dehydrator_for`，新建、编辑、行内编辑与导入一致生效 |
| `FormChangeHandler`、`ResourceContract::form_change()` | 已删除 | 改在字段旁写 `.depends_on([...])`、`.after_state_updated(...)`、`.after_state_updated_async(...)` 与 `Select::remote_options(...)` / `options_async_with(...)`；Repeater 同行用 `get_sibling` / `set_sibling_if_empty`，无关选择字段自动保留浏览器本地处理 |
| `ResourceContract::render_hook` 与 `ListPage`/`ViewPage`/`CreatePage`/`EditPage::page(ResourcePage)` | 已删除 | 改用 `ResourceContract::{list_slots, view_slots, create_slots, edit_slots}` 或页面 `.slots(PageSlots::new()...)` 逐块替换 `header`/`actions`/`summary`/`content`/`sidebar`/`footer`；自定义页用 `PageWorkbench` + `RefreshPlan` 托管刷新 |
| 详情页手工维护 `detail_fields()` / `record_value()` 仅为了补展示字段 | `default_record_value` 自动收集 `detail()` 中的条目与 `Entry::needs_fields` / `Schema::needs_fields` / `SchemaComponent::projected_fields()` | 常规详情直接写 `detail()` 即可保留真实 `0`/`false`/`""`；仅极端动态分支或脱敏场景保留 `detail_fields()` / `record_value()` |
| `ListPage::header_widgets_below_filters()` | 已删除；列表页筛选默认收进表格灰底区块，报表页的统计卡与图表随筛选重算时改用 `ListPage::filters_above_widgets()` | 删除旧调用；需要筛选留在部件上方时换成 `filters_above_widgets()` |

## 组件缺省值与尺寸档变更

`kxed-livecell` 的一批组件改了缺省值、尺寸档和状态外观。先在应用里搜索下表第一列的组件、接口和类名，再按第三列改。改完重做按旧外观写的截图和浏览器用例。

| 组件与接口 | 现在的行为 | 迁移 |
| --- | --- | --- |
| `PinInput` | 缺省接受字母与数字，服务端不再拒绝字母 | 纯数字验证码写 `.numeric()` |
| `TextInput::password()`、`SecretInput` | 缺省带显示密码键；显示键能用 Tab 聚焦，名称固定为「显示」加字段称呼 | 不要显示键时写 `.revealable_if(false)`；`AccountInput::reveal_labels(show, hide)` 换成 `.reveal_label(name)` |
| `TagsInput` | 缺省按 Enter 成标签，`split_keys` 在此基础上追加；没有草稿时 Enter 照常提交表单 | 删掉重复声明的 `Enter` |
| `Autocomplete` | 聚焦即展开，`min_chars` 缺省 0、`limit` 缺省不限，没有匹配时收起浮层 | 要旧行为写 `.min_chars(1)`、`.limit(10)`；要无匹配提示写 `.empty_message(...)`，覆盖过 `sdui-autocomplete-empty` 的翻译删掉该键 |
| `TreeSelect` | 缺省画连接线 | 不要连接线写 `.with_lines_if(false)` |
| `Indicator` | 取值 0 缺省显示；缺省主色、无描边 | 删掉 `.with_zero()`，要隐藏 0 写 `.without_zero()` |
| `Spin` | 缺省只向读屏播报文案 | 删掉 `.silent()`，要可见说明写 `.tip(...)` |
| `Skeleton` | 缺省带呼吸动画 | 删掉 `.active()`，不要动画写 `.without_animation()` |
| `Alert` | 缺省不画图标 | 删掉 `.without_icon()`，要图标写 `.icon(...)` |
| 通知 | 缺省停留 5 秒，带操作的与 `danger` 通知不自动消失；指针停在任意一条上时全部暂停，焦点只暂停所在的那一条，离开后重新计时 | 需要更久时显式设置停留时长 |
| `ActionBar`、`List` 批量操作条 | 缺省固定在视口底部浮动 | 要内联在数据区上方时，`ActionBar` 写 `.position(ActionBarPosition::Top)`，`List` 写 `.action_bar_position(ActionBarPosition::Top)` |
| 批量操作条的结构 | 「清除选择」文字按钮改为行尾关闭键，外壳由 `role="toolbar"` 改为 `role="group"`，动作前加竖分隔线 | 按文字点清除的用例改按可访问名称「清除选择」点关闭键，按 `role="toolbar"` 查找的改查 `.kxed-action-bar` |
| 批量操作条的动作默认值 | 从 filled 36px 改为 `Default` compact-sm（26px），只有图标的为 lg ActionIcon；`PositionDefault::ACTION_BAR` 不再等于 `PAGE_HEADER` | 保持原外观时动作写 `.variant(Variant::Filled)` 与 `.size(Size::Sm)` |
| `ActionBar` 的 `sticky()` | 已删除 | 删掉调用，默认就是底部浮动 |
| `ActionBarPosition` | 新增 `BottomStart`、`BottomEnd` | 穷尽匹配它的代码补两个分支 |
| `Affix` | 缺省 `AffixPosition::FixedEnd(0)` | 要吸顶写 `.position(AffixPosition::StickyTop(0))` |
| `Anchor` | 缺省变体 `AnchorVariant::Filled` | 要侧边指示线写 `.variant(AnchorVariant::Line)` |
| `DatePicker` | 选完日期自动关闭浮层；`DateTimePicker` 不关 | 要保持打开写 `.close_on_date_selection_if(false)` |
| `Select`、`Cascader`、`TreeSelect` 等下拉 | 选中项不再铺浅主色底、不加粗，单选在行尾画勾；键盘当前项主色实心 | 依赖选中底色区分选项的样式与截图基线要更新 |
| `CardSection` | 缺省不带内边距，`inherit_padding()` 只补左右内边距 | 需要内边距处显式声明；样式里的 `kxed-card-section-inset` 改为 `kxed-card-section-padded` |
| `RingProgress` | 环心缺省留空 | 要显示合计百分比时传 `.center(...)` |
| `SemiCircleProgress` | 缺省线宽 6 | 要旧线宽写 `.thickness(8)` |
| 日期与时间字段 | 输入框没有日历或时钟图标；时间面板没有列头和确认按钮，点面板外或按 Esc 关闭 | 删掉依赖 `kxed-date-input-section`、`kxed-time-col-head`、`kxed-time-footer`、`kxed-time-done` 的样式与用例步骤 |
| `Tabs` | 没有滑动指示条 | 删掉针对 `.kxed-tab-ink` 的样式 |
| 过渡与 token | `kxed-motion-zoom-*`、`kxed-motion-slide-*` 与标题收紧字距的 token 已删除；`Tooltip` 延时改读 `--kxed-delay-tooltip-open`、`--kxed-delay-tooltip-close` | 过渡 class 改为 `kxed-motion-pop-*`；靠覆盖 `--kxed-delay-hover-*` 调 `Tooltip` 的主题改覆盖新名字 |
| Fly 后台容器与多区块表单 | 最外层 `Section`/`Tabs`、独立表格、仪表盘部件与关联子表改为[灰底区块](../../crates/livecell/docs/SDUI-LAYOUT.md#灰底区块)；两个及以上带标题区块的整页表单改用贴底保存栏；分节与部件的表格列设置并进标题带 | 单独区块不要灰底写 `.surface(Surface::Plain)`，仪表盘部件写 `.bare()`；按旧卡片外观写的截图基线同步更新 |
| Fly 后台 `Stat` 统计卡 | `color` 只作用于图标块与迷你图，数值一律正文色；多币种金额改用 `Stat::amounts(...)` | 不再依赖数值本身变色表达趋势，用 `trend`、`trend_label` 或 `badge` 区分；多币种读数迁到 `Stat::amounts` |

尺寸档按下表改写。「保持原大小」一列写的是最接近原几何的档位。

| 组件 | 原来（缺省档与各档） | 现在 | 保持原大小 |
| --- | --- | --- | --- |
| `Badge` | 缺省 sm；高 18/22/26/26/26px | 缺省 md；高 16/18/20/26/32px | 原 xs 写 `Sm`；原 sm 或不写的写 `Md`；原 md、lg、xl 写 `Lg` |
| `Tag` | 缺省 sm；高 18/22/26/26/26px | 缺省 sm；高 18/22/25/28/32px | xs、sm 不变（xs 字号变为 10px）；原 md、lg、xl 写 `Md` |
| `TagsInput`、`Cascader`、`TreeSelect` 的已选项 | 随字段档位 18/22/26/26/26px | 随字段档位 18/22/25/28/32px | 已选项没有单独档位 |
| `Chip`、`ChipGroup` | 缺省 sm；高 30/36/42/50/60px | 缺省 sm；高 23/28/32/36/40px | 原 xs 写 `Md`，原 sm 写 `Lg`，原 md、lg、xl 写 `Xl` |
| `Slider` | 缺省 sm；拇指 16/20/24/30/36px，字段标题随档位 | 缺省 md；拇指 8/12/16/20/24px，字段标题不随档位 | 原 xs 写 `Md`，原 sm 写 `Lg`，原 md、lg、xl 写 `Xl` |
| `ColorPicker` | 浮层各档 248px 宽 | 缺省 sm，取色区宽 180/200/240/280/320px | 写 `Md` |
| 日期与时间面板 | 缺省 sm；日格 lg 50px、xl 60px；时间单元高 30px | 缺省 sm；日格 lg 48px、xl 54px；时间单元高随档 24/28/32/36/40px | 档名不用改 |
| `Pagination` | 缺省 sm（36px）；30/36/42/42/42px | 缺省 md（32px）；22/26/32/38/44px | 原 xs 写 `Md`，原 sm 写 `Lg`，原 md、lg、xl 写 `Xl` |
| `Avatar` | 缺省 sm（38px）；26/38/56/56/56px | 缺省 md（38px）；16/26/38/56/84px | 原 xs 写 `Sm`，原 sm 写 `Md` 或不写，原 md、lg、xl 写 `Lg` |
| `Card` | 缺省 sm；内边距 12/16/24/24/24px | 缺省 md；内边距 10/12/16/20/32px | 原 xs 写 `Xs`，原 sm 写 `Md`，原 md、lg、xl 写 `Lg` |
| `Progress`（线型） | 缺省 sm；轨道 4/8/12/12/12px | 缺省 md；轨道 3/5/8/12/16px | 原 xs 写 `Sm` 或 `Xs`，原 sm 写 `Md`，原 md、lg、xl 写 `Lg` |
| `Progress`（环形）、`RingProgress` | 缺省 120px；80/120/160/160/160px | 缺省 md（120px）；80/100/120/140/160px | 原 xs 写 `Xs`，原 sm 写 `Md`，原 md、lg、xl 写 `Xl` |
| `Spin` | 缺省 sm；22/36/44/44/44px | 缺省 md；18/22/36/44/58px | 原 xs 写 `Sm`，原 sm 写 `Md` 或不写，原 md、lg、xl 写 `Lg` |
| `LoadingOverlay` | 加载圈 44px | 加载圈 36px | 没有尺寸参数 |
| `Timeline` | 缺省 sm；字号 14px、条目间距 24px | 缺省 sm；字号 16px、条目间距 32px | 原字号没有对应档 |
| `Wizard` | 缺省 sm；序号圈 24/32/40/40/40px | 缺省 md；序号圈 34/36/42/48/52px | 原 xs 写 `Xs`，原 sm 写 `Xs` 或 `Sm`，原 md、lg、xl 写 `Md` |
| `FlowSteps` | 序号圈 32px | 序号圈 42px | 没有尺寸参数 |

[升级总览](UPGRADING.md) · [操作指南](README.md)
