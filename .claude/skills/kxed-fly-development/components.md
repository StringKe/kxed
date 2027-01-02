# 需求对照表

左列是业务说法和常见实现词，中列是要用的类型与方法，右列是不要自己写的东西。`sdui` 与 `fly` 两个模块从 `kxed::plugins::livecell` 引入。标在 `TextColumn` 上的通用列方法，其他列类型多数也有。

目录：[表格单元格](#表格单元格) / [表格整体](#表格整体) / [详情与只读](#详情与只读) / [总览与图表](#总览与图表) / [动作弹窗反馈](#动作弹窗反馈) / [表单与账户](#表单与账户) / [整页与布局](#整页与布局)

## 表格单元格

见[表格手册](../../../crates/livecell/docs/SDUI-TABLES.md)。

| 需求 | 用 | 不要手写 |
| --- | --- | --- |
| 两行单元格、主副标题、名称加备注、slug | `TextColumn::description_below`、`TextColumn::description_above`；副行等宽加 `TextColumn::description_monospace` | 纵向 flex 容器加两个 `<span>` |
| 副行直接取同条记录的另一字段 | `TextColumn::subtitle_field`，支持点分路径 | 为拼副行另写渲染闭包 |
| 一格多个标签、分隔字符串拆标签 | `sdui::TagListColumn`：`TagListColumn::separator`、`TagListColumn::max_tags`、`TagListColumn::color_for` | 拼徽标 HTML |
| 同一格多种币种金额 | `sdui::MultiMoneyColumn`，详情用 `sdui::MultiMoneyEntry` | 每个币种一列或拼字符串 |
| 状态码、文案、颜色在列表、详情、筛选、下拉复用 | `sdui::StateCatalog` 配 `sdui::StateSpec`：`StateCatalog::badge_column`、`StateCatalog::badge_entry`、`StateCatalog::select_filter`、`StateCatalog::select_options` | 每处各写一份状态映射 |
| 链接单元格、蓝字跳转、外链 | `TextColumn::url`，外链加 `TextColumn::open_in_new_tab`；整行入口见 `Table::record_url` | `<a>` 加下划线样式，行尾「查看」列 |
| 等宽、代码、可复制、copy | `TextColumn::monospace`、`TextColumn::copyable` | 单独加一列复制按钮 |
| 长链接、长备注、省略号、ellipsis | `TextColumn::truncate`；要换行用 `TextColumn::wrap` | 固定像素宽度加省略样式 |
| 状态、徽标、badge、颜色药丸 | `sdui::BadgeColumn` 加 `color_for`；单色用 `TextColumn::badge` | 带颜色值的 `<span>` |
| 是否、启停图标 | `sdui::BooleanColumn`、`sdui::IconColumn` | 自己拼「是」「否」 |
| 行内开关、下拉改状态 | `sdui::ActionToggleColumn`、`sdui::ActionSelectColumn`；直接改字段用 `sdui::ToggleColumn`、`sdui::SelectColumn` | 行尾「启用」「停用」两个按钮 |
| 金额、货币、盈亏 | `sdui::MoneyColumn`：`MoneyColumn::currency_field`、`MoneyColumn::pnl`、`MoneyColumn::major_units`、`MoneyColumn::scale`。账本小数位与内置币种不同时用 `Currency::register_decimals` 或 `scale`，见[账本的小数位](../../../crates/livecell/docs/SDUI-DISPLAY.md#账本的小数位) | 自写千分位函数、右对齐样式 |
| 数量、千分位 | `sdui::NumberColumn` | 把数字先格式化成字符串放进行数据 |
| 时间、时区、相对时间 | `sdui::DateColumn` 加 `viewer_time_zone` 或 `relative`；纯日期用 `calendar_date` | 读查看者时区后自己格式化 |
| 缩略图、头像、色块、进度、评分、JSON | `sdui::ImageColumn`、`sdui::ColorColumn`、`sdui::ProgressColumn`、`sdui::RatingColumn`、`sdui::JsonColumn` | `<img>`、进度条 `<div>` |
| 一格多种内容、键值对、多个徽标 | `TextColumn::html_with` 里渲染 `sdui::Stack`、`sdui::Group`、`sdui::Badge`、`sdui::Code`、`sdui::Link`，写法见[陷阱与缺口](pitfalls.md#单元格里渲染组件) | 标签字符串 |

## 表格整体

| 需求 | 用 | 不要手写 |
| --- | --- | --- |
| 静态小表、几行对照、不分页 | `Table::static_rows`；自定义页里要独立取数用 `fly::FlyTable` 加 `FlyTable::without_pagination` | `<table>`、`thead`、`tbody` |
| 整行点击、进详情 | `Table::record_url`、`TextColumn::record_title` | 行点击脚本 |
| 搜索框、筛选条、filter | `Table::searchable`、`Table::filter_bar` 配 `FilterBar::basic` 与 `FilterBar::advanced`；控件用 `sdui::SelectFilter`、`sdui::DateRangeFilter`、`sdui::TextFilter`、`sdui::TernaryFilter`、`sdui::NumberRangeFilter`、`sdui::BatchTextFilter` | GET 表单加 `<select>` 和查询按钮 |
| 表格上方的分类页签、计数切换 | `Table::filter_tabs` 配 `sdui::FilterTabs` 与 `sdui::TableTab` | 一排 `<a>` 当页签 |
| 批量操作、多选、勾选后审批 | 资源用 `ActionScope::Bulk` 的 `fly::ResourceAction`；独立表格用 `Table::bulk_action`；其他数据区用 `sdui::ActionBar` | 自己维护选中集合 |
| 空状态、暂无数据 | `Table::empty_heading`、`Table::empty_description`、`Table::empty_actions`；`FlyTable::empty_heading` | `colspan` 单元格 |
| 合计行、多列共用表头 | `sdui::MoneyColumn` 等列的 `summarize`、`Table::summary_row`、`Table::column_group` | 页面里另算一行合计 |
| 窄屏、手机卡片 | `Table::stacked_on_narrow`、`TextColumn::hidden_on_narrow` | 媒体查询覆盖表格结构 |
| 导出、导入 | `fly::ExportAction`、`fly::ImportAction`；自建下载路由取查看者时区用 `fly::ViewerTimezone::from_query` 配 `ViewerTimezone::scope` | 自建下载路由和上传表单 |
| 软删除列表筛选已删除行 | `fly::SeaOrmStore::with_deleted_filter(key)`，按筛选值切换未删除、`only` 与 `all` | 绕过软删除范围另写一套查询 |

见[筛选器](../../../crates/livecell/docs/SDUI-TABLES.md#筛选器)、[汇总行与列分组](../../../crates/livecell/docs/SDUI-TABLES.md#汇总行与列分组)、[批量操作条](../../../crates/livecell/docs/SDUI-TABLES.md#批量操作条)与[导出和导入](../../../crates/livecell/docs/FLY.md#导出与导入)。

## 详情与只读

| 需求 | 用 | 不要手写 |
| --- | --- | --- |
| 键值展示、基本信息、descriptions | `sdui::Infolist` 配 `sdui::TextEntry` 等条目；键值对整包用 `sdui::KeyValuesEntry` | `<dl>`、两列 `<div>` |
| 字段里存的是 JSON 字符串 | `KeyValuesEntry::parse_json`、`CodeEntry::pretty_json` | 页面里先解析再重排 |
| 详情页布局、分区、左右两栏 | `ResourceContract::detail` 里用 `sdui::Section`、`sdui::Grid`、`sdui::Split`、`sdui::Tabs`；标题旁状态用 `ResourceContract::record_heading` | 自定义页面重做详情 |
| 详情下的子表、关联列表 | `ResourceContract::embedded_relations`；页签混排用 `ResourceContract::view_content` | 手动拼父子路由 |
| 详情里的明细行 | `sdui::RepeatableEntry` 配 `RepeatableEntry::table` 或 `RepeatableEntry::compact_table` | 拼表格 HTML 后用 `TextEntry::html` 输出 |
| 标签列表、超出折叠成 +N、带色点 | `ListEntry::limit`、`ListEntry::item_color` | 带换行样式的徽标容器 |
| 改动对比、diff、版本历史、回滚 | `sdui::DiffViewer`、`sdui::FieldDiff`、`fly::VersionHistoryPanel`，见[版本历史](../../../crates/livecell/docs/FLY.md#版本历史与差异对比) | 「已变更」文字加内联颜色 |
| 时间线、跟进记录、操作流水 | `sdui::Timeline` 配 `sdui::TimelineItem` | 圆点和竖线样式 |
| 带头像和摘要的记录流、消息列表 | `sdui::List` 配 `sdui::ListState` | 循环拼卡片 |
| 文件与图片预览、下载 | `sdui::ImageEntry`、`sdui::UrlEntry`；表单字段用 `FileUpload::openable`、`FileUpload::downloadable`、`FileUpload::preview_url` | 图片弹层脚本 |
| 二维码展示 | `sdui::QrCode`（`QrCode::make`、`QrCode::from_svg`、`QrCode::caption`），裸 SVG 调 `sdui::render_qr_svg` | 调第三方二维码外链或手拼 SVG |
| 代码、JSON、Markdown | `sdui::CodeEntry`、`sdui::JsonEntry`、`TextEntry::markdown` | `<pre>` |
| 详情里可复制 | `TextEntry::copyable` | 复制脚本 |
| 次要说明文字、灰字小字 | `sdui::TextBlock` 配 `TextBlock::size`、`TextBlock::dimmed`、`TextBlock::span` | 带 `color` 与 `font-size` 的 `<span>` |

`detail()` 中声明的条目默认自动投影；仅极端动态分支或未实现 `projected_fields` 的自定义组件需额外声明 `ResourceContract::detail_fields`。见[展示组件](../../../crates/livecell/docs/SDUI-DISPLAY.md#展示组件)与[详情项](../../../crates/livecell/docs/SDUI-CHARTS.md#详情项)。

## 总览与图表

| 需求 | 用 | 不要手写 |
| --- | --- | --- |
| 仪表盘、工作台首页 | `fly::DashboardContract` 经 `Panel::dashboard` 注册；固定列数覆写 `DashboardContract::columns` | 自定义栅格和断点 CSS |
| 单个数字指标 | `DashboardWidgets::stat_fn` | 单独实现一个部件类型 |
| 一组统计卡、KPI、同环比、多币种金额 | 一个 `sdui::StatWidget` 装多个 `sdui::Stat`：`Stat::number`、`Stat::amounts`、`Stat::group_separator`、`Stat::currency`、`Stat::trend`、`Stat::url`；需要处理的数字加 `Stat::badge`。不要一卡一个部件 | 卡片网格和数值颜色样式 |
| 部件占整行 | `StatWidget` 默认占整行；其他部件调 `column_span_full()` | 按断点改栅格 CSS |
| 列表页上方的汇总卡、图表 | `ListPage::header_summary`、`ListPage::header_widgets` | 另做一页 |
| 页头随筛选变的问号说明与小字 | `header_widgets` 返回的 `Widgets::page_help`、`Widgets::page_subheading`；表格标题后的标签用 `ListPage::table_heading_badge`，标题图标用 `ListPage::table_heading_icon` | 在部件里另放说明文字 |
| 报表页的统计卡与图表跟着筛选变，筛选要在它们上方 | `ListPage::filters_above_widgets` | 缺省筛选在表格容器里，不用写 |
| 一块面板里并排几个数字 | `sdui::Section` 里放 `StatWidget::divided` | 自己写分隔线样式 |
| 一个标题下并排几张图 | `sdui::Section` 配 `Section::icon`、`Section::columns_md`，`sdui::ChartWidget` 直接放进 `Section::child`；`Section` 可放进 `sdui::Widgets`、`ListPage::header_widgets` 和 `DashboardWidgets::widget_fn` | 灰底容器和白面板样式 |
| 迷你趋势、占比条 | `Stat::chart`、`Stat::meter` | SVG |
| 折线、柱状、饼图、漏斗等图表 | `sdui::ChartWidget` 配 `sdui::ChartKind`、`sdui::ChartSeries` 与 `ChartWidget::number_format`（`ChartNumberFormat::number`/`percent`/`money`）；仪表指针用 `sdui::GaugeChart`，热力叠加用 `sdui::HeatmapOverlay` | 引第三方图表脚本 |
| 进度条、环形进度 | `sdui::Progress`、`sdui::RingProgress` | 定宽 `<div>` |
| 仪表盘里的小表 | `fly::TableWidget`，链接用 `TableWidget::record_url` | 卡片里手写表格 |
| 自定义页里拼卡片 | `fly::PageGrid` 经 `PageBody::grid`：`PageGrid::stat_widget`、`PageGrid::chart`、`PageGrid::table`、`PageGrid::alert`、`PageGrid::schema` | 应用自己的栅格类名 |
| 面板块：仪表盘里放任意内容 | 见[缺口写法](pitfalls.md#仪表盘里放任意内容) | 每个页面各抄一份部件 |

见[仪表盘](../../../crates/livecell/docs/FLY.md#仪表盘)与[统计卡片和图表](../../../crates/livecell/docs/SDUI-CHARTS.md#统计卡片和图表)。

## 动作弹窗反馈

| 需求 | 用 | 不要手写 |
| --- | --- | --- |
| 按钮、链接按钮 | `sdui::Action`、`sdui::Button`、`sdui::Link`、`sdui::ActionGroup` | `<a>` 加按钮类名 |
| 弹窗表单、侧滑抽屉 | `ResourceAction::configure` 里调 `Action::modal`、`Action::slide_over`；独立抽屉用 `sdui::Drawer` | 弹层脚本 |
| 弹窗宽度 | `Action::modal_size`、`Modal::size` | 全局覆盖弹窗面板的 CSS |
| 弹窗里按当前记录列条目 | `Modal::schema` 传闭包，读 `ctx.record()`，见[弹窗读取所属记录](../../../crates/livecell/docs/FLY.md#弹窗读取所属记录) | `format!` 拼说明 HTML |
| 详情页区块标题右侧的记录动作 | `ResourceAction::in_detail_section` 配 `Section::key`，见[放进详情区块](../../../crates/livecell/docs/FLY.md#列表动作列自动桥接与折叠布局) | 自己包一层动作放进 `Section::header_actions`，或整个替换页头动作区 |
| 改一两个字段 | `ResourceAction::quick_edit` | 单独做编辑页 |
| 二次确认 | `ResourceAction::popconfirm`、`Action::requires_confirmation`；高危预演 `ResourceAction::with_preview`；高危保存 `fly::FormConfirm` | `confirm()` 脚本 |
| 提示条、横幅、警告、错误框 | `sdui::Alert`：`Alert::warning`、`Alert::error`、`Alert::description`、`Alert::actions`；页面里用 `PageBody::alert` 与 `PageBody::alert_some` | 带底色的 `<div>` |
| 整块空状态、引导下一步 | `sdui::EmptyState` 配 `EmptyState::actions` | 居中占位 `<div>` |
| 加载占位、结果页 | `sdui::Skeleton`、`sdui::ResultView` | 转圈样式 |
| 悬停说明、气泡卡片 | `sdui::Tooltip`、`sdui::Popover`、`sdui::HoverCard` | `title` 属性堆说明 |
| 连通性检测、健康诊断结果反馈 | `sdui::ActionDiagnostic`：`ActionDiagnostic::to_alert`、`ActionDiagnostic::to_notification_text` | `format!` 拼诊断说明 |
| 审计日志里的敏感字段脱敏 | `fly::redact_sensitive_payload`，按 `Schema` 的敏感字段声明处理 | 按字段名黑名单过滤 |
| 密钥只显示一次 | `fly::SecretRevealStore` 与 `fly::OneTimeSecret`（居中大号等宽弹窗加 `OneTimeSecret::modal()`），经 `ResourceContract::secret_reveal` | 把明文放进通知或地址 |

见[动作与弹窗](../../../crates/livecell/docs/FLY.md#自定义动作)与[一次性展示密钥](../../../crates/livecell/docs/FLY.md#一次性展示密钥)。

## 表单与账户

| 需求 | 用 | 不要手写 |
| --- | --- | --- |
| 分步表单、向导、step | `sdui::Wizard` 配 `sdui::Step` | 自己维护当前步骤 |
| 只读进度、流程走到哪一步 | `sdui::FlowSteps` 配 `sdui::FlowStep` | 序号圆点样式 |
| 可增删的子行、键值编辑；固定条目分块配置并排序用 `Repeater::section_items` | `sdui::Repeater`、`sdui::KeyValue`、`sdui::Builder` | 增删行脚本 |
| 字段按 JSON 或分隔字符串存取 | `KeyValue::json_object`、`KeyValue::json_string`、`Repeater::json_string`、`TagsInput::delimited` | 水合与提交时手写序列化 |
| 下拉选项异步读取、显式清空 | `Select::options_async`、`Select::options_async_with`、`Select::clear_action_option` 配 `sdui::ClearableChange` | 弹窗打开前自查选项、自定哨兵值 |
| 下拉候选服务端搜索，表单与筛选共用 | `Select::remote_options` 与 `SelectFilter::remote_options` | 一次载入全表、自写搜索接口 |
| 日期、时间可清空 | `DatePicker::clearable` 等 | 旁边另放一个「清除」按钮 |
| 手机框预览 | `sdui::PhonePreview` 配 `Grid::sidebar` | 手写手机外框和缩放样式 |
| 域名、HTTP 地址、JSON 对象、分金额区间校验 | `sdui::Rule::domain`、`sdui::Rule::http_url`、`sdui::Rule::json_object`、`sdui::Rule::minor_money_range` | 提交回调里手写 if |
| 穿梭框、树形选择 | `sdui::Transfer`、`sdui::TreeSelect` | 两个列表加按钮 |
| 图片与文件上传 | `sdui::ImageUpload`、`sdui::FileUpload`，都要写 `FileUpload::verify_token`；一组同类图片用 `ImageUpload::tile` 放进 `sdui::Grid`，见[文件与图片字段](../../../crates/livecell/docs/SDUI-FIELDS.md#文件与图片字段) | 上传接口和进度条 |
| 金额输入框、按元填按分存 | `sdui::MoneyInput` | 数字框加乘除 100 |
| 一组勾选、按模块勾权限 | `sdui::CheckboxList` 配 `sdui::CheckboxGroup` | 循环拼复选框 |
| 自定义控件还有本地工作未完成时拦住保存 | 在自己的状态元素上写 `data-kxed-pending`，见[页面运行时](../../../crates/livecell/docs/LIVECELL.md) | 捕获阶段拦截提交的脚本 |
| 账户页卡片、改密码、绑定设置 | `sdui::AccountPage` 的 `AccountPage::card`，字段用 `sdui::AccountForm`（表单级错误用 `AccountForm::error`、异步 hook 卡片用 `AccountForm::render_card_to`）与 `sdui::AccountInput`（长度限制 `min_length`/`max_length`） | 手抄账户页类名 |
| 登录类窄页面 | `sdui::SimplePage` | 整页 HTML 字符串 |

见[表单手册](../../../crates/livecell/docs/SDUI-FORMS.md)与[认证表单](../../../crates/livecell/docs/SDUI-FORMS.md#认证表单)。

## 整页与布局

| 需求 | 用 | 不要手写 |
| --- | --- | --- |
| 单张表的增删改查 | `#[derive(FlyResource)]`，见[用派生宏声明资源](../../../crates/livecell/docs/FLY.md#用派生宏声明资源) | 逐个方法手写转发到存储 |
| 列表、详情页加一块说明或统计 | `ResourceContract::view_slots`、`ResourceContract::list_slots` 返回 `fly::PageSlots` | 重写整个页面 |
| 数据变了页面自己更新、轮询 | `ResourceContract::list_refresh`、`PageContract::refresh_policy` 返回 `fly::RefreshPolicy` | 定时刷新脚本 |
| 配置页、规则页、工作台这类非 CRUD 页 | `fly::PageContract` 经 `Panel::fly_page` 注册，正文用 `fly::PageBody` | 自带路由、权限检查和页面外壳 |
| 整页前端、编辑器、试玩页、iframe | `fly::FrontendPage` 经 `Panel::frontend_page` 注册；产物用 `FrontendAssets::dir` 或 `FrontendAssets::embedded`；铺满视口覆写 `FrontendPage::is_full_screen`；预览来源用 `FrontendCsp::frame_src` | `<!doctype html>` 字符串、自己做权限和转义 |
| 纵向排列、横向排列 | `sdui::Stack`、`sdui::Group`，间距用 `gap` | flex 容器内联样式 |
| 区块标题行右侧放开关或按钮，标题前放图标 | `Section::header_actions`、`Section::icon` | 绝对定位 |
| 改列表页表格的标题 | 默认是「全部」加资源名，用 `ListPage::table_heading` 改写，传空串不显示 | 在表格上方另写标题 |
| 卡片容器 | `sdui::Card`、`sdui::CardSection` | 带边框的 `<section>` |

见[自定义页面](../../../crates/livecell/docs/FLY.md#自定义页面)与[自定义前端页面](../../../crates/livecell/docs/FLY.md#自定义前端页面)。后台之外的公开文档站与内容站没有现成组件。
