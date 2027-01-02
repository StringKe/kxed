# 变更记录

先核对应用实际使用的版本，再查变更和修复。`Unreleased` 收录工作区已实现、尚未随 Rust 框架打标签的内容。npm 包单独标版本。记录格式沿用 [Keep a Changelog](https://keepachangelog.com/zh-CN/1.1.0/)，版本号和发布步骤见[发布流程](docs/maintainers/RELEASING.md)。

## [Unreleased]

### 升级前先检查

| 使用场景 | 需要确认的行为 | 验证入口 |
| --- | --- | --- |
| 测试或走查按删除失败的通知查找，或按 `.kxed-table-tabs` 查找没有标题的表格的筛选页签 | 内置删除被业务拒绝时弹窗不关，原因写在弹窗里；没有标题和筛选区的表格，页签移到标题带，类名改为 `kxed-tab-list` 与 `kxed-tab` | [详情页](crates/livecell/docs/FLY-DESIGN.md#详情页)和 [SDUI 表格](crates/livecell/docs/SDUI-TABLES.md) |
| 样式、测试或走查按整页表单的按钮顺序、`.kxed-resource-form` 的直接子元素或页签换行查找 | 按钮靠右，取消在保存之前；有两个及以上带标题的区块时，每块各自成块，错误提示与按钮移到贴底的 `.kxed-resource-form-footer` 里；页签只有一行，放不下时横向滚动 | [新建与编辑页](crates/livecell/docs/FLY-DESIGN.md#新建与编辑页) |
| 可折叠的 `Section` 写了 `description` 且没有 `description_inline()` | 说明由标题下改为标题后的问号；这时外层是 `<section>`，`<details class="kxed-section-fold">` 在里面，按 `details.kxed-section` 写的样式与用例要改 | [布局](crates/livecell/docs/SDUI-LAYOUT.md) |
| 打开操作日志详情，或测试按「日志 ID」副标题、「变更明细」卡片查找 | 改动内容改为对比表，原始 JSON 收进默认折叠的「原始记录」并保留原键名；副标题改为操作者与时间。新增 `change_key_label_for`、`change_value_format_with`、`audit_change_view`、`TextColumn::truncate_start()`、`Section::heading_badge` 与 `Section::heading_note` | [操作日志](crates/livecell/docs/FLY.md) |
| 样式、测试或走查按 `Repeater`、`Builder` 条目折叠键在标题前查找 | 折叠键移到标题行最右侧、删除键之后；卡片布局 `Repeater` 的拖动手柄移到最左，上移下移键在键盘聚焦排序组或触屏时才显示。键盘与读屏顺序同步改变 | [条目排序](crates/livecell/docs/SDUI-FIELDS.md#条目排序) |
| `CheckboxList`、`Radio`、`ToggleButtons` 写了 `columns(n)` | 参数类型由 `u16` 改为 `u8`；容器窄于 36rem 时一律单列，更宽处要分档写 `columns_sm`、`columns_md`、`columns_lg` | [选项字段](crates/livecell/docs/SDUI-FIELDS.md) |
| 页面用了 `Stat` 的 `color`、`trend` 或 `amounts`，或样式与测试按统计卡旧结构查找 | Fly 后台里 `color` 不再给数值上色，需要提醒改用 `badge`；`trend` 变成说明行里的标签，不再给整张卡上色；多币种每项一行 | [统计卡片和图表](crates/livecell/docs/SDUI-CHARTS.md#统计卡片和图表) |
| 列表页调用了 `header_widgets_below_filters()`，或样式、测试按表格工具条、`Section`、仪表盘部件的旧外框与旧顺序查找 | 方法已删除，去掉调用即可。部件固定排在页签之后、表格容器之前；部件跟着筛选重算的报表页要把筛选留在部件之上，加 `ListPage::filters_above_widgets()`。Fly 后台里表格、分节与部件改画灰底区块，默认行高变为 48；筛选固定在工具条第二行，列表页的搜索框也在第二行开头，表格外框移到 `.kxed-table-panel` | [灰底区块](crates/livecell/docs/SDUI-LAYOUT.md#灰底区块)和[列表页的标题带与部件](crates/livecell/docs/FLY.md#列表页的标题带与部件) |
| 用了 `Select::remote` 或 `remote_options` 的 Fly 表单 | 打开页面时就会取第一页，取数函数要能处理空搜索词并返回仍有效的已选项 | [远程选项](crates/livecell/docs/SDUI-FIELDS.md#远程选项) |
| 样式或测试按 `:disabled` 匹配只读的勾选框、单选、开关、下拉、滑块或颜色，或按 `alertdialog`、`.kxed-version-rollback-dialog` 匹配回滚确认 | 只读控件不再带 `disabled`，改带 `aria-readonly` 或 `data-kxed-readonly`，原生提交会带上它的值；只读的 `Repeater`/`Builder` 子字段同样渲染为只读。回滚确认改用表单确认弹窗 | [选择类只读](crates/livecell/docs/SDUI-DESIGN.md) |
| 后台资源用了 `OperationAction`、`FormChangeHandler`、`create_form`/`edit_form`、`render_hook`、`hint_action` 或 `Section::heading_suffix` | 已统一为 `OperationAction::into_action()` + `ResourceContract::actions(&self)`、字段自声明 `.depends_on`/`.after_state_updated*`、`FormScope` + `form_for`/`validator_for`/`dehydrator_for`、`PageSlots` 与统一 `SchemaSlot`；容器 `visible_when`/`body_visible_when` 隐藏即不校验不提交 | [Livecell / SDUI / Fly 升级](docs/how-to/UPGRADING-PAGES.md#livecell--sdui--fly-统一组合与契约升级) |
| 插件表前缀、Identity 存储、Notify 批量、DomainEvents 订阅、事务或前端 SSR 脱水 | 统一走 `AppStorageDefaults` 与 `_` 表前缀；`IdentityPlugin::default()` 跟随 `identity.backend`；`Notify` 自定义后端须显式实现原子批量；`DomainEvents` 默认逐条投递（按实体水位须显式 `.latest_per_entity()`）；非 SQL 句柄写前拒绝 SQL 事务 | [框架一致性与行为语义变更](docs/how-to/UPGRADING.md#框架一致性与行为语义变更) |
| 表单、动作弹窗与抽屉没有写列数 | 默认变成宽屏两列、窄屏一列。要单列时写 `Schema::columns(1)`，长说明的 `Placeholder` 加 `.column_span_full()`。按单列位置做的截图和走查要重做 | [表单列数](crates/livecell/docs/SDUI-FORMS.md#表单列数) |
| 列表没有显式指定筛选排布 | 默认由折叠面板改为顶部筛选栏，主行改动即生效、没有「查询」按钮。查大表想先攒条件时改用 `FiltersLayout::Query` | [筛选器](crates/livecell/docs/SDUI-TABLES.md#筛选器) |
| 列表在手机宽度（36rem 以下）使用 | `Bar` 筛选收进底部抽屉，改完要点「查询」。转成卡片的表格不显示列设置，默认隐藏的列在手机上打不开。窄屏走查与用例要改 | [筛选器](crates/livecell/docs/SDUI-TABLES.md#筛选器) |
| 表格没有默认隐藏的列，也未开启列排序或固定 | 默认不再显示列设置（包含全列默认显示的宽表），用户不能自己藏列。要保留写 `Table::with_column_settings()`，按列设置入口查找的用例要改 | [工具栏和列](crates/livecell/docs/SDUI-TABLES.md#工具栏和列) |
| 详情页有关联子表，或表格开了多选 | 子表的新建和页面动作移到表格工具条。选中行后行内操作和单行写入的列控件停用，多选文案写明本页。按页头位置、「全选」或「n selected」查找的测试要改 | [关联子表](crates/livecell/docs/FLY.md#关联-crud-页面)和[批量操作条](crates/livecell/docs/SDUI-TABLES.md#批量操作条) |
| `Repeater` 写了自定义 `reorder_action` | 参数 `[index, key, 偏移]` 里的偏移现在可能是任意非零整数，组件要按移动处理，不能只认 ±1。内置的 `$field.reorder` 也从互换改为移动 | [条目排序](crates/livecell/docs/SDUI-FIELDS.md#条目排序) |
| 页面用了 `Collapse` | 缺省改为同一时刻只展开一个、没有外框；`.accordion()` 已删除，要多开写 `.multiple()`，保留原外观写 `.surface(Surface::Auto)`，总要外框写 `.surface(Surface::Card)` | [框架一致性与行为语义变更](docs/how-to/UPGRADING.md#框架一致性与行为语义变更) |
| 页面依赖 livecell 组件的缺省值或尺寸档，或按旧外观做了截图与浏览器用例 | 多个组件的缺省档、各档几何和默认行为改了。`PinInput` 缺省接受字母，纯数字验证码要写 `numeric()`；批量操作条缺省浮在视口底部；`Affix` 缺省固定在右下角 | [组件缺省值与尺寸档变更](docs/how-to/UPGRADING-PAGES.md#组件缺省值与尺寸档变更) |
| 应用有自己的样式，或用 `!important` 改过内置样式 | 应用的普通声明现在总是优先于内置样式，`a {}`、`button {}` 这类宽选择器会改到后台组件；`!important` 的胜负反过来 | [内置样式进入层叠层](docs/how-to/UPGRADING-STYLES.md#内置样式进入层叠层) |
| 按文件名引用或覆盖了内置样式，或用过 `kxed-density-compact` 这类旧类 | `fly-polish.css`、`fly-enhancements.css`、`uploads.css` 不再存在，部分规则换了文件，一批没有组件输出的旧类已删除 | [内置样式文件与旧类的变更](docs/how-to/UPGRADING-STYLES.md#内置样式文件与旧类的变更) |
| 应用样式给 `--kxed-button-height`、`--kxed-surface-pad`、`--kxed-card-pad` 这类组件变量赋值，或用 `var()` 读取它们 | 写在外层容器上的值现在会生效并继承到内层；读取时要带默认值 | [组件变量改由外层赋值](docs/how-to/UPGRADING-STYLES.md#组件变量改由外层赋值) |
| 后台设置了默认深色或浅色，或登录页、结果页的样式读 `data-kxed-theme` | 没有选过配色的用户一直看到默认配色。跟随系统时属性值是 `system`，只认 `dark` 的样式要补一条 | [默认配色与首屏主题脚本](docs/how-to/UPGRADING-STYLES.md#默认配色与首屏主题脚本) |
| 应用样式给 `body` 写了 `overflow` 或背景，或覆盖了栅格、详情、查询筛选的列 | `body` 成为尺寸容器，`overflow-x: hidden` 会让吸顶的表头和侧栏失效，要改写到 `:root`。抽屉和弹窗里的栅格按正文区宽度分列 | [栅格按容器宽度分列](docs/how-to/UPGRADING-STYLES.md#栅格按容器宽度分列) |
| 应用样式、脚本或测试用了 `kxed-field-invalid`，或页面里有不带 kxed 类名的勾选框、单选框、滑块与进度条 | 这个类不再输出。原生控件从浏览器默认色变成主题主色 | [字段错误态与原生控件颜色](docs/how-to/UPGRADING-STYLES.md#字段错误态与原生控件颜色) |
| 样式、脚本或测试读 `data-kxed-scroll-lock`，自己拼弹窗或抽屉结构，或按 `role="alertdialog"` 查找离开确认框 | 弹窗打开时背景不能操作也不能滚动，锁定改看弹窗上的 `data-kxed-open`。离开确认框换成原生 `<dialog>` | [弹窗打开时锁定背景](docs/how-to/UPGRADING-STYLES.md#弹窗打开时锁定背景) |
| 应用改过 `Rating`、`CodeEditor` 或 `max_height` 表格表头的样式，或手写了同样的结构 | `Rating` 选项改为从低到高输出，`CodeEditor` 改由外壳滚动，表头整体吸顶 | [Rating、CodeEditor 与吸顶表头的结构](docs/how-to/UPGRADING-STYLES.md#ratingcodeeditor-与吸顶表头的结构) |
| 用了 `visible_when`、`hidden_when` 或 `body_visible_when` | 浏览器的判断改为与服务端相同，数组、`null`、空对象与大小写不同的 `true` 等取值的显隐会变。期望值写成数字时按数值比较，服务端的校验与提交面同样改变 | [本地显隐条件的取值规则](docs/how-to/UPGRADING-STYLES.md#本地显隐条件的取值规则) |
| 应用用 `z-index` 盖住浮层或通知，或直接套用 `kxed-menu-panel` 这类面板类名，或自己用了 `popover` 属性 | 浮层与通知显示期间在浏览器顶层，`z-index` 盖不住它们 | [浮层与通知进入浏览器顶层](docs/how-to/UPGRADING-STYLES.md#浮层与通知进入浏览器顶层) |
| 应用样式给带 `hidden` 的元素写了 `display`，用 `transform` 改过勾选框、开关或滑块，或只用 CSS `direction` 切换书写方向 | 带 `hidden` 的元素一律不显示。控件改用 `translate`、`rotate`、`scale` 定位。镜像取自 `dir` 属性 | [hidden 属性、书写方向与控件位移](docs/how-to/UPGRADING-STYLES.md#hidden-属性书写方向与控件位移) |
| 样式或测试按 `style="..."` 匹配启动页、多选分组、详情行内条目或金额，或自己拼启动页文档 | 固定外观改成类和样式文件，启动页要多登记 `APP_LAUNCHER_STYLE` | [固定内联样式改成类](docs/how-to/UPGRADING-STYLES.md#固定内联样式改成类) |
| 发版时有用户开着页面，或自己写的按钮调用 `kxedMarkdown` 的 `insert` | 已打开的页面上，选择器、页签、折叠、密码显示键、保存前确认框与条件显隐可能没有反应，刷新后恢复。`insert` 改收事件对象 | [组件交互与页面脚本配套](docs/how-to/UPGRADING-STYLES.md#组件交互与页面脚本配套) |
| 有用户使用旧版浏览器 | 最低支持 Chrome 129、Safari 18.4、Firefox 133，更低版本可能出现弹出层错位或样式失效 | [最低浏览器版本](docs/how-to/UPGRADING-STYLES.md#最低浏览器版本) |
| 依赖版本号仍是 `0.0.19-alpha` | 工作区已包含标签之后的接口。先核对依赖来源、特性名和注册位置，再运行新例子 | [能力索引](docs/reference/CAPABILITIES.md)和[教程说明](docs/guide/README.md#怎么读) |
| 代码里用了 `kxed::axum`、`kxed::tower_http` 或 `axum` | 两个导出已删除，路由、提取器、中间件和测试都要改用 `kxed::http`。工具链至少需要 Rust 1.101.0 | [从 axum 迁移](docs/how-to/UPGRADING.md#从-axum-迁移到-kxedhttp) |
| 内部 RPC 与公网接口分开部署 | 检查主口能否访问内部路由、回环地址、进程角色和两个端口的请求体上限 | [独立端口教程](docs/guide/32-jsonrpc-listener.md) |
| 数据库超时后要重试写入 | 区分调用方已超时、服务端已回滚、连接已隔离。TiDB 会话退出后仍可能有残余锁，先按业务键回查 | [回滚验证](docs/guide/33-transaction-timeout.md)与[事务说明](crates/plugins/docs/SEAORM.md#事务与冲突重试) |
| 总台换库、切换站点或调整角色 | 先核对两端是否都支持流式快照。仅支持单次调用时要同步升级。另查授权来源、清单注册、撤权与首位成员的初始角色 | [授权同步](crates/plugins/docs/AUTH-SYNC.md)与[后台权限](crates/livecell/docs/FLY.md) |
| 收发邮件 | 统一注册 `MailPlugin`，拆分发信和收信配置段，更新凭据变量名 | [邮件迁移说明](crates/plugins/docs/MAIL.md#配置) |
| 后台自定义表单、分页和动作 | 弹窗里按 `ctx.record()` 显示的字段，提交时开始校验必填与格式，逐个提交一遍。重测可写字段、拒权后页面、默认排序、游标和简单分页。自定义表单要排除服务端字段 | [表单教程](docs/guide/34-fly-records.md)和[表格手册](crates/livecell/docs/SDUI-TABLES.md) |
| WebSocket 流重连 | 分开设置握手、首帧与首条数据的等待时间。无序号的流要选定重连策略 | [订阅与重连](crates/plugins/docs/RPC-TS.md#websocket-订阅超时与重连) |
| 表单里用了 `RichText` | 取值是 HTML 字符串，框架不再过滤内容。跟随主干用过文档 JSON 的应用先转换存量数据，另接站内链接目标与旧版式样式。再改 `value`、`RichTextTool::Heading`、链接面板文案方法和展示处 | [RichText 字段迁移](docs/how-to/UPGRADING-PAGES.md#richtext-字段迁移从文档-json-到-html) |
| 使用前端 npm 包的接口 | 搜索被删除或改名的名字：`texturePolicy`、`restoreGsapTickerOnDestroy`、`resubscribeDelayMs`、`fetchAssetManifest`，并核对 `AudioBackendAdapter`、`ssrTransport` 和 OTA 更新的 `remote` 实现 | [前端包接口替换](docs/how-to/UPGRADING.md#前端包接口替换) |
| 小游戏使用 `createGameI18n` 或 `GameShell` 文案 | 文案改用 Fluent，字典、占位符和键名都要改写 | [前端包接口替换](docs/how-to/UPGRADING.md#前端包接口替换) |
| 发布站点或原生应用 | 检查 SPA 缓存规则、SSR 回退、资源签名与启动确认。Solid 调用 Tauri 时要接入宿主更新桥 | [前端包](docs/how-to/NPM-PACKAGES.md)和[宿主选择](clients/README.md) |
| 使用 `GrpcProceduresPlugin` 导出动态 gRPC 服务 | 插件现默认强制校验检入仓库的字段编号基线（防止新增可选字段重排编号）；生产服务需用 `export_field_numbers_json` 导出基线并通过 `.with_field_numbers_json(...)` 传入，仅同步替换或测试环境可显式调用 `.with_ephemeral_field_numbers()` | [动态 gRPC](crates/plugins/docs/RPC-GRPC.md#字段编号基线与跨版本演进) |
| 通用表格导入的错行回执需要修正后重传 | 错误回执默认附列改为保留前缀 `__kxed_receipt_line__(行号)` / `__kxed_receipt_error__(错误原因)`（英文为 `Row` / `Error`）并在导入时自动忽略；升级前生成的旧版回执若模式含同名业务列，重传前先删除前两列 | [导入校验与批量导出](crates/plugins/docs/SPREADSHEET.md#导入管线双事务与错误回执) |
| 配置过 `identity.anti_enumeration`、Realm 的语言/时区/重定向来源、`totp.required_for_roles` 或 Realm 级 `re_registration`，或覆写过 `IdentityHooks` 的建号/注销事务钩子 | 前几类键会让启动失败，Realm 级再注册策略开始生效，两个事务钩子已删除 | [统一身份的配置与钩子](docs/how-to/UPGRADING.md#统一身份的配置与钩子) |
| 调用了 `Router::require_route_auth_decls()`，或在 `group`、`host`、`ws`、`fallback`、`nest_http`、`merge_http`、`map_http`、`resource` 后面写了 `.public(..)`、`.action(..)` 这类声明 | 有路由缺授权声明时启动失败，组、域名组和挂载的 `CoreRouter` 都要声明。先用 `./app config check` 列出缺声明的路由 | [路由授权声明在启动时检查](docs/how-to/UPGRADING.md#路由授权声明在启动时检查) |
| 挂载了统一身份的标准路由，且没有关掉 `credentials.oauth` 与 `credentials.passkey`（缺省都开），或自己调用了第三方登录、Passkey、验证码登录的服务方法 | **安全修复，应尽快升级**。第三方登录与 Passkey 的结果此前没有在服务端核对。现在要注册验证器才挂载这几个端点，请求格式与方法签名随之改变，验证码与第三方登录也要过两步验证 | [注册验证器](docs/how-to/UPGRADING.md#第三方登录与-passkey-要注册验证器) |
| 前端调用统一身份的删除账号、签发 API key、提现 PIN、开启两步验证、登记 Passkey、自助绑解绑、重置密码或换票路由 | 前几类敏感操作要先完成近期验证，否则返回 403；首次设置 PIN 和没有确认手段的游客删号除外。PIN 连续输错返回 429，未验证的手机或邮箱不能重置密码，来源会话失效后票据作废 | [近期验证](docs/how-to/UPGRADING.md#删号签发-key-与改-pin-要求近期验证) |
| 拆分服务或滚动升级 | 分别验证后台预排空、解除排空和进程停机。换版本前核对节点和页面协议能否混跑 | [故障与恢复测试](docs/maintainers/RELIABILITY.md)与[部署恢复](deploy/RECOVERY.md) |
| 调用 `emergency_revoke_realm`、自己实现 `IdentityStore`，或开了游客会话并使用多个 Realm | 紧急吊销同时吊销该 Realm 的 API key。游客清理按 Realm 各用各的天数，没写进配置的 Realm 不再清理，`purge_expired_guests` 多一个 `realm_id` 参数 | [紧急吊销与游客清理](docs/how-to/UPGRADING.md#紧急吊销与游客清理按-realm-生效) |
| 用了 `upsert_entity_on_tx` 或 `set_entity_active_on_tx`，或多实例滚动升级 SQL 权限存储 | 这类事务取号后，其他授权写入要等它结束：事务要短、放在业务写入之后，期间不要从另一条连接调用写方法。新旧实例并发写仍可能撞版本号 | [管理授权数据](crates/plugins/docs/AUTHZ.md#管理授权数据) |

下文按[新增](#新增)、[变更](#变更)和[修复](#修复)分类。每类按模块整理，同一功能先列接入方式，再列使用限制。

### 新增

- **Mesh 原生多级委托头与 Fly `App.Access` 策略构造及防通配校验（`kxed-plugins`：`mesh`、`livecell-fly`；`kxed-livecell`：`fly`）**。Mesh 侧新增 `META_ON_BEHALF_OF`、`META_ACTOR_ID`、`WILDCARD_OWNER_APP`、`MeshDelegation`、`MeshDelegationGrant`、`MeshScope`、`MeshScopeError`（4 个 403 机器错误码）、`MeshPeerClient::on_behalf_of` / `with_delegation` 及 `MeshCaller::delegation` / `resolve_scope`，支持跨应用多级委托调用与归属作用域校验；Fly 侧新增 `AppAccessPolicyConfig`、`app_access_policies`、`scoped_app_admin_policies` 与 `assert_no_wildcard_app_access`，按应用列表精确下发 `Fly::Action::"App.Access"` 并拦截通配授权。见[多级委托头与归属作用域校验](crates/plugins/docs/MESH.md#多级委托头与归属作用域校验)与[页面接入](crates/plugins/docs/LIVECELL-HOST.md)。
- **二维码展示组件与 SVG 渲染函数公开导出（`kxed-livecell`：`sdui`）**。新增 `sdui::QrCode`（`make`、`from_svg`、`label`、`caption`、`frame_class`）与纯 Rust 本地生成的 `sdui::render_qr_svg`，用于展示两步验证绑定码、扫码登录或付款码，不依赖外链服务。见[展示组件](crates/livecell/docs/SDUI-DISPLAY.md#展示组件)。
- **列表页头随筛选更新的说明与表格标题标签（`kxed-livecell`：`fly`、`sdui`）**。`Widgets::page_help`、`Widgets::page_subheading` 让 `header_widgets` 的取数结果写页头问号说明与标题下小字，`ResourcePage::help` 给任意页面加问号说明，`ListPage::table_heading_badge` 在表格标题后放灰色标签，`ListPage::table_heading_icon` 换标题前的图标，资源可经 `ResourceContract::table_heading_icon` 给缺省值（操作日志为剪贴板）。部件之上的筛选行自成灰底区块，筛选栏的日期框带日历图标，直接放进 `Grid` 的指标卡间距为 16px，等宽列的空值占位改用正文字体。空态说明为空串时不再输出空段落。见[列表页的标题带与部件](crates/livecell/docs/FLY.md#列表页的标题带与部件)。
- **并排数字的指标组（`kxed-livecell`：`sdui`）**。`StatWidget::divided` 去掉指标底色、用竖线分隔，并在窄格里保留小图标。见[统计卡片和图表](crates/livecell/docs/SDUI-CHARTS.md#统计卡片和图表)。
- **折叠键、区块拖动柄与正文图片清单的外观（`kxed-livecell`：`sdui`）**。`Repeater`、`Builder` 条目折叠键改为主色单箭头；`section_items` 的拖动柄与普通区块标题图标左对齐；`RichText` 的图片清单每张排一行，就绪状态只留给读屏，已有图片只显示地址末段。
- **条目只展开第一条、分组必填标记（`kxed-livecell`：`sdui`）**。`Repeater`、`Builder` 新增 `collapsed_except_first()`，页面上新增的条目直接展开。`Fieldset::required()` / `required_if` 在 legend 上打必填标记；嵌在区块或条目里的紧凑 `Fieldset`，组内标签改为小号次要色。
- **图片平铺格（`kxed-livecell`：`sdui`）**。`ImageUpload::tile()` 让单张图片撑满所在列，字段名在方块下方、删除键在右上角，格式与大小提示只留给读屏。放进 `Grid` 成组使用。见[文件与图片字段](crates/livecell/docs/SDUI-FIELDS.md#文件与图片字段)。
- **选项列数分档（`kxed-livecell`：`sdui`）**。`CheckboxList`、`Radio`、`ToggleButtons` 新增 `columns_sm`、`columns_md`、`columns_lg`，与 `Grid` 同一套断点。
- **条目色点、条目状态与胶囊色点（`kxed-livecell`：`sdui`）**。`Repeater::item_color`、`Repeater::item_status` 在竖排条目标题行显示圆点和状态文字；`ListEntry::item_color` 给胶囊加色点。见[重复条目](crates/livecell/docs/SDUI-FORMS.md)与[详情条目](crates/livecell/docs/SDUI-CHARTS.md)。
- **区块外观的重复条目（`kxed-livecell`：`sdui`）**。`Repeater::section_items` 配合 `item_icon`、`item_header`、`item_body_visible_when`，每条是一个分节区块，可拖动排序。见[重复条目](crates/livecell/docs/SDUI-FORMS.md)。
- **整页提示与多字段错误同时出现（`kxed-livecell`：`fly`）**。`ResourceError::with_field_errors` 标出多个字段，错误文案仍作整页提示。见[冲突与字段错误反馈](crates/livecell/docs/FLY.md)。
- **金额可以指定小数位（`kxed-utils`：`money`；`kxed-livecell`：`sdui`）**。启动时用 `Currency::register_decimals` 声明账本对某个币种的位数，解析、表单、图表和金额组件按它换算；`MoneyColumn::scale`、`MoneyEntry::scale` 只改本组件的显示，`money::format_summary_scaled_i128` 按给定位数格式化。不声明时输出不变。见[账本的小数位](crates/livecell/docs/SDUI-DISPLAY.md#账本的小数位)。
- **自建下载路由取查看者时区（`kxed-livecell`：`fly`）**。`ViewerTimezone::from_query` 读查询串里的 `tz`，`ViewerTimezone::scope` 让格式化在该时区下执行，约定与内置导出相同。见[下载走自己的地址](crates/livecell/docs/FLY.md#下载走自己的地址)。
- **手机框预览的空状态文案与延后载入（`kxed-livecell`：`sdui`）**。`PhonePreview::empty_message` 换掉空状态的缺省文案；iframe 带 `loading="lazy"`，视口外的预览滚到附近才载入。见 [PhonePreview](crates/livecell/docs/SDUI-DISPLAY.md#phonepreview)。
- **认证表单的表单级错误（`kxed-livecell`：`sdui::AccountForm`）**。`AccountForm::error` 在字段上方显示 `role="alert"` 的提示，不把任何字段标为无效。见[认证表单](crates/livecell/docs/SDUI-FORMS.md#认证表单)。
- **页面带常驻的读屏播报区（`kxed-livecell`：`page`、`web`）**。页面根之后输出 `#kxed-announce-polite` 与 `#kxed-announce-assertive`，内置组件经 `announce()` 播报；改写 `body` 插槽的应用保留 `announce-polite` 与 `announce-assertive`。
- **无障碍手册页（`kxed-livecell`：`sdui`、`fly`）**。按组件列出角色、名称来源、按键、焦点与播报，以及应用要补的内容和已知例外。见[无障碍](crates/livecell/docs/SDUI-ACCESSIBILITY.md)。
- **推送钩子运行 axe 与焦点用例（仓库开发：`livecell`、`web`）**。改动 `crates/livecell/web/` 时，`vp check` 之后运行名字带 `a11y`、`focus`、`keyboard` 的前端用例和钩子里列出的几个文件，需要本机有 Chrome；真实服务页面的 axe（含 WCAG 2.2 AA 规则）与 320px 溢出用例仍在 `browser-regression`。
- **强制色（高对比）模式适配（`kxed-livecell`：`web`）**。焦点环、选中与当前项、开关、单选、滑块、进度、星级、排序箭头、分隔线和关闭键改用系统颜色，正常模式外观不变。
- **通知区是有名称的地标，F6 跳到最新一条通知（`kxed-livecell`：`sdui`、`web`）**。焦点在通知里时按 F6 回到原处；键盘关闭后焦点交给另一条，没有时回到原处。通知元素带 `role="group"`、`aria-label` 与 `tabindex="-1"`。
- **可拖拽的树多一个键盘可达的「移动」菜单（`kxed-livecell`：`sdui`、`web`）**。节点可上移、下移、移到上一级或移入前一个同级之下，发同一个 `$move`；树节点的可访问名称固定为节点文案。
- **图表与页面热力图下方带等价数据表（`kxed-livecell`：`sdui`、`web`）**。表格默认折叠；配了 `on_click` / `on_point_click` 时，每个数据点是一个走同一动作的按钮，可用键盘下钻。
- **树形表格带层级语义，展开键支持左右方向键（`kxed-livecell`：`sdui`、`web`）**。树形表格改为 `role="treegrid"`，行带 `aria-level`、`aria-posinset`、`aria-setsize` 与 `aria-expanded`；`kxed_livecell::fly::i18n::text` 公开。
- **详情页明细表与总览卡片表可以指定整行链接落在哪一列（`kxed-livecell`：`sdui`、`fly`）**。`RepeatableEntry` 的子条目（`compact_table()` 里写在 `RepeatableColumn` 内的条目上）与 `TableWidgetColumn` 支持 `record_title()`，没有指定时仍取首列；明细表的窄屏卡片标题跟着主列走。为了整行链接调过列顺序的应用可以改回原顺序。

- **详情页明细表与总览卡片表支持整行链接（`kxed-livecell`：`sdui`、`fly`）**。`RepeatableEntry::record_url`（`table()` 与 `compact_table()`）和 `TableWidget::record_url` 的写法与 `Table::record_url` 相同，链接落在 `record_title()` 指定的列，没指定时取首列。见[行点击的写法](crates/livecell/docs/SDUI-TABLES.md#行点击的写法)。
- **表格列新增 `truncate()`：单元格单行显示，按列实际分到的宽度用省略号截断，悬停看全文，复制仍是原文（`kxed-livecell`：`sdui`、`web`）**。用法见[数值和日期](crates/livecell/docs/SDUI-TABLES.md#数值和日期)。
- **SeaORM 标准错误分类、事务冲突重试与基于 DB 时钟的 `WorkerLease` 原语**（`kxed-plugins` / `kxed`）：
  - 新增 `is_unique_violation(&DbErr)`、`is_retryable_tx_conflict(&DbErr)`（兼容 MySQL/TiDB `1062`/`1213`/`1205`/`9007`/`8002`、PostgreSQL `23505`/`40001`/`40P01`/`55P03` 与 SQLite `UNIQUE`/`SQLITE_BUSY`/`SQLITE_LOCKED`）以及 `TxRetryConfig` / `with_tx_retry` / `with_tx_retry_with_config` 等幅抖动指数退避事务重试辅助函数。
  - 新增 `WorkerLease` 与 `WorkerLeaseStore`（默认表 `DEFAULT_WORKER_LEASE_TABLE = "kxed_worker_leases"`，支持自定义表名与 `ensure_table`），全链路使用数据库服务端统一时钟避免本机时钟漂移双主，提供 `acquire`、`renew`、`verify_owned`、`release`、单调递增 `fencing_token` 与不删行防 ABA 归属校验，并配套事务内行锁归属校验 `WorkerLease::verify_owned_for_update` 与自动续租守卫 `WorkerLease::spawn_renewer`（`LeaseRenewer`）。见[分布式任务租约](crates/plugins/docs/SEAORM.md#分布式任务租约)。
- **领域事件批量标记已发送与三张表按期清理**（`kxed-plugins` / `kxed`）：
  - `DomainEventStore` 新增 `mark_sent_batch(owner, ids, sent_at_ms)`（SQL 实现为单条 `UPDATE ... WHERE lease_owner = ? AND id IN (...)`，默认实现逐条回退兼容内存存储）；`OutboxRelay` 在共享缓冲中按条数或 1 秒间隔批量冲刷已发送记录，停机时先落库未冲刷记录再交还剩余租约。
  - `SqlDomainEventStore::claim_outbox` 仅在无时间下界的全量扫描轮（首轮、每 2 分钟全量轮与积压未扫空时）执行过期耗尽行死信清扫，避免每轮空认领重复全表扫描。
  - 新增 `[domain_events.cleanup]`（`DomainEventsCleanupConfig` / `DomainEventsCleanup` / `DomainEventsCleanupReport` / `CleanupLease` / `DomainEvents::run_cleanup_once_at`），支持按保留期分批限速清理 `outbox`（按雪花主键 `id` 顺序扫描、遇未过期即停、仅删 `sent`）、`inbox`（`MIN(consumer_group)` 跳跃扫描加索引范围扫描）与显式开启的 `watermark`（按主键游标跨轮慢扫，默认不删），多实例互斥单跑且支持停机断点续删。
  - 无版本键事件的 `commit_inbox_sql` 省掉显式 `BEGIN`/`COMMIT` 事务，直接单条自动提交幂等插入；带版本键事件仍保持单事务原子写入 `inbox` 与 `watermark`。
- **权限版本号单语句查询与列表翻页/导出查询优化**（`kxed-plugins` / `kxed-livecell`）：
  - `SqlEntityStore::current_revision` 将 6 张授权表的 `MAX(revision)` 读取合并为单条 `UNION ALL` 查询；写事务分配版本号则改由 `sync_state` 计数行原子取号，并发写不再撞号（见下方修复段与[管理授权数据](crates/plugins/docs/AUTHZ.md#管理授权数据)）。
  - `TableQuery::has_same_scope` 忽略排序、分页位置与每页条数；`ListPage` 翻页、排序、改每页条数时跳过 `header_summary` 与依赖查询的异步筛选选项重算，改筛选/搜索/切标签、写操作重载与自动刷新照常重算。
  - 列表导出首页校验总数上限后，非游标路径自动切为 `PaginationMode::Simple` 并以 `has_more() == Some(false)` 终止，整次导出仅执行 1 次 `COUNT(*)`。

- **Fly 统一自动刷新体系、`EventCtx::publish` 出站广播与 `Badge::pulse`（`kxed-livecell`：`live`、`sdui`、`fly`）**。
  - 统一自动刷新策略：新增 `fly::RefreshPolicy`（及常量 `DEFAULT_REFRESH_COALESCE`、`MIN_REFRESH_COALESCE`、`MIN_REFRESH_INTERVAL`），支持静态与按 `Viewer` 动态派生的 topic 订阅、合并窗口防抖、定时轮询、按行/记录条件轮询（`while_rows`、`while_any_row`、`while_record`）与最大轮询次数护栏（`max_polls`）；用户处于弹窗、抽屉、确认态或行内编辑时自动延后补刷。
  - 页面与子表全覆盖：`ResourceContract::list_refresh` / `view_refresh`、`ListPage::refresh_policy`、`ViewPage::refresh_policy`、`EmbeddedRelation` 内嵌子表、`DashboardContract::refresh_policy` / `DashboardPage::refresh_policy` 与 `PageContract::refresh_policy` / `FlyPage::refresh_policy` 统一接入静默刷新（保留列表勾选与筛选条件）；`ViewPage` 同步新增 `schema_state_with` 合并派生状态。
  - 出站广播与微指示：`EventCtx::publish` 支持组件事件处理完成后直接向 topic 发布出站消息；`Badge::pulse()` 为状态徽章提供呼吸微指示样式。

- **SDUI 表单外壳、槽位同行布局与页签字段模式完善（`kxed-livecell`：`sdui`）**。用法见[字段外壳与槽位排布](crates/livecell/docs/SDUI-LAYOUT.md#字段外壳与槽位排布)与[折叠、页签与步骤](crates/livecell/docs/SDUI-DISPLAY.md#折叠页签与步骤)。
  - 表单外壳与槽位：字段新增 `inline_label()` / `inline_label_if(...)` 左右两栏标签；八个内容槽位中 `before_label`/`after_label` 与 `before_content`/`after_content` 改为同行 flex 容器（`.kxed-field-label-row` / `.kxed-field-content-row`）；`FieldChrome::Boolean` 支持渲染 `hint`；`Placeholder` 补齐 `AsField`、八槽位与 `hidden_label(_if)` / `inline_label(_if)`，`Hidden` 补齐 `AsField`。
  - 页签与单字段多语言：`Tabs` 新增 `compact(_if)`、`contained(_if)` 与字段级头尾（`label`/`tooltip`/`hint`/`helper_text`/`required(_if)`/`mark_as_required(_if)`）；`Tab` 新增 `badge`/`badge_color`/`icon`/`visible`/`hidden(_if)`；`LocalizedTabs::field` 默认启用紧凑单字段模式并自动隐藏面板内子字段重复标签（可用 `without_auto_hidden_labels(_if)` 恢复），新增 `tab_visible`/`tab_badge`/`tab_badge_color` 按语种动态控制。
  - 无障碍补齐：组类表单控件（`CheckboxList`、`Radio`、`ChipGroup`、`ToggleButtons`、`SegmentedControl`、`Rating`、`FileUpload`、`Repeater`、`Builder`）统一补齐标签与角色关联。

- **会话后端服务端回读能力探测（`kxed-plugins`：`session`）**。`SessionStore` 补齐服务端回读能力探测接口并锁定 Cookie 后端兼容行为，依赖服务端回读的会话操作在写前按后端真实能力判定。

- **`xtask target-gc` 增量目录与全量构建目录盘点及预算回收（`xtask`）**。补齐 `target-gc` 对增量编译目录与全量构建目录的盘点统计与按预算回收能力。

- **共享 SQL 复式账本单写者指引与多进程归属用例（`kxed-ledger`）**。补充共享 SQL 的归属前提、只读路径区分（`events_since` 不抢占 `fence`，`account`/`trial_balance` 会触发分片认领）与安全交接步骤，并新增三进程共享 SQL 归属与交接集成测试 `ledger_multiprocess_sql_ownership`。见[共享 SQL 的单写者与安全交接](crates/plugins/docs/LEDGER.md#共享-sql-的单写者与安全交接)与[账本教程](docs/guide/27-ledger.md)。

- **页头可以放带当前查询的链接（`kxed-livecell`：`fly`、`sdui::table`）**。`ResourceAction::page("export").query_link(url)` 渲染成链接，地址带上表格此刻的筛选、搜索与排序，不带分页，用于下载走应用自己路由的列表。自定义页面用 `PageContract::query_link_table` 指定表格，仪表盘用 `DashboardContract::header_links` 按当前筛选给出链接。`TableState::url_with_query(base)` 是同一个地址的取法。用法见[下载走自己的地址](crates/livecell/docs/FLY.md#下载走自己的地址)。

- **Repeater 支持拖动排序（`kxed-livecell`：`sdui::fields`、`browser`）**。卡片、表格与一维数组三种布局的每一行，操作区里多一个拖动手柄，上移、下移按钮保留给键盘与读屏。`without_reordering()` 时没有手柄。用法见[条目排序](crates/livecell/docs/SDUI-FIELDS.md#条目排序)。

- **页签可以分组，并按组筛选（`kxed-livecell`：`sdui`）**。用法见[折叠、页签与步骤](crates/livecell/docs/SDUI-DISPLAY.md#折叠页签与步骤)。
  - `Tab::group(name)` 与 `LocalizedLocale::group(name)` 把相邻的同组页签包进一个浅色圆角框，颜色按蓝、紫、青轮换。组名写在框的最前面，`without_group_labels()` 不显示它。没有分组的页签外观和 DOM 不变。
  - `Tabs` 与 `LocalizedTabs` 新增 `with_group_filter(all_label)`，拆出一排按组筛选的普通页签，可以放在页面的其他位置。`active_group(name)` 决定首次显示哪一组。切换只在浏览器里进行，收起的字段照常提交，出错数显示在筛选页签上。不能与 `persist_tab` 同用。
  - `LocalizedLocale` 多了公开字段 `group`，用结构体字面量构造的代码改用 `LocalizedLocale::new`。

- **Livecell/SDUI/Fly 界面卡顿全面优化（`kxed-view-core`、`kxed-livecell`、`kxed-plugins`：`sdui`、`fly`、`auth`、`identity`）**。
  - 按稳定 `id` / `data-livecell-key` 最小区域补丁与零变化短路：新增 `PatchOp::{RegionPatch, RegionInsert, RegionRemove, RegionMove}` 协议操作、服务端零拷贝 HTML 区域差分（`region_diff`）与渲染零变化短路；`PanelPage` 缓存侧栏/顶栏外壳（`CachedShell`），内层表单、弹窗与表格交互仅下发最小变化区域，目标不唯一时 fail-closed 触发重同步。
  - 本地选择类字段与纯客户端交互：未声明后端联动且无实时依赖的弹窗与表单选择类字段通过 `<script data-livecell-local>` 清单在浏览器端零请求当帧更新并跨局部刷新/重连保留（后续已升级为字段级精准差集保留）；表格密度切换及草稿筛选输入改纯本地先行；通知关闭仍等服务端回包，删除时播放离场动画。
  - 多选勾选与清除键当帧反馈：选项列表常驻勾选图标与清除键，由 `aria-selected` / `data-checked` 与 `hidden` 驱动当帧切换。
  - 浏览器热路径渲染减负：`morph.updated` 携带局部 `scope`、缓存 `--kxed-delay-busy`、`KxedFieldStore` 拆分为按路径独立订阅信号（含父子路径重叠通知）。
  - 服务端同轮鉴权与身份查询去重：`crates/plugins` 合并为单 `TURN_CACHES` 作用域，为身份/租户/会话查询提供 in-flight 合并与同轮去重，写操作自动失效，不跳过任何登录、撤销或权限检查。

- **Fly 后台结果可信、`view_content` 主题组合、布局修复与 AI 开发入口（`kxed-livecell`、`kxed`：`fly`、`cli`）**。
  - 结果可信与漏项诊断：`PageContract::run_action` 默认不再返回 `Ok(())`，未绑定 procedure 且未覆写处理器时返回 `fly-operation-not-implemented` 错误；`BooleanEntry` 严格三态区分缺失键与显式 `false`；新增 `diagnose_detail_projection` / `diagnose_detail_value`（只报结构与原因，不泄露真实值）及 `LiveTest::layout_summary()` 有序结构摘要。
  - 标准详情主题组合：`ResourceContract::view_content(&self, record)` 支持用 `ViewContent` / `ViewTab` 在同一主题页签内有序混排 `detail()`、普通 `Schema` 摘要与多张已登记 `EmbeddedRelation` 列表，各子表按稳定 slug 隔离分页、筛选、报错、重试与 URL 同步，显式编排后不在底部重复渲染关联区。
  - 布局修复与整行跨度：统一 `Split` 与子跨度 `62rem` 断点；字段、条目、容器与 `PageGrid` 统一支持 `column_span_full()`，`PageGrid` 普通块默认占父级整行；穿透透明布局容器消除 `Grid -> Section` 双层外框；弹窗与抽屉设为 `inline-size` 容器使窄容器栅格服从可用宽度。
  - AI 入口与随版本技能：`ai create` 移除失效外链并改为受管区安全写入（保留手工段落）；新增 `ai docs show` 同版离线检索与 `ai page plan` 页面规划子命令，配套 `.claude/skills/kxed-fly-development/SKILL.md`。

- **Fly 后台审计、确认与交互简化基础设施（`kxed-livecell`、`kxed-plugins`：`fly`、`settings-fly`）**。
  - 写操作自动审计：`ResourceContract` 新增 opt-in 的 `audit_entity()` 与 `audit_payload()`，搭配 `ProcedureRunner::resource_mutated` 在新建、编辑、删除、恢复、行内编辑、排序、导入与自定义动作成功后自动写入 `kxed_audit_log`。
  - 单条记录「修改记录」通用子表：新增 `RecordAuditHistoryResource` 与便捷构造器 `audit_history_relation`，在详情页一行挂出按 `(entities, subject_id)` 过滤且排除 `authz_decision` 的修改历史子表。
  - 表单保存前条件确认：新增 `FormConfirm` 与 `ResourceContract::confirm_create` / `confirm_update`，在校验和脱水通过后按业务条件先请操作员确认，点确认后写入前再校验一次，支持 `EditPage`、`CreatePage` 与 `FlyForm`。只有标题和说明时是提交按钮旁的气泡，带明细或 `danger()` 时是弹窗，确认键默认主色。
  - 动作原生两步预览确认：`ResourceAction::with_preview()` 与 `ResourceContract::preview_action` / `PageContract::preview_action` 支持先预览影响摘要再确认执行，无需用报错框模拟预览。
  - 开关确认透传与无开关自动隐藏：`ToggleResolution` 透传气泡位置与按钮文案，`ResourceAction` 新增 `.confirm_turn_on*` / `.confirm_turn_off*`；`Features` 新增 `is_empty()` / `declared_len()`，`FeaturesPage` 默认开启 `hide_when_empty(true)`，无已声明开关时自动隐藏侧栏导航。

- **一批领域事件可以合成一条语句写进 Outbox（`kxed-plugins`、`kxed`：`domain-events-sql`）**。新增 `insert_outbox_batch_in_tx` 与 `insert_outbox_batch_in_tx_with_table`，每 500 条一条插入语句，不读回写入的行。原来逐条写入时每条事件要两次数据库往返。

- **领域事件 Outbox Relay 支持满批立即续跑与投递并发可配（`kxed-plugins`：`domain-events`）**。单轮领满 `batch_size` 且至少投递成功 1 条时立即进入下一轮，不再等待 `poll_interval`；整批失败时仍按 `poll_interval` 等待，避免对端不可用时空转。`DomainEventsConfig` 新增 `relay_concurrency`（默认 `8`，为 `0` 时校验报错），同一顺序键内仍按顺序投递。

- **多选可以声明独占选项（`kxed-livecell`：`sdui::fields`）**。`SelectOption::exclusive()` 用于「全部」这类选项，选中它清掉其余选项，选中其余任一项清掉它。它不校验提交值。`$field.toggle` 的参数可以多带一个独占取值数组。

- **上传字段分为按钮、拖放区、图片墙三种入口（`kxed-livecell`：`sdui::fields`）**。用法见 [SDUI 样式与资产](crates/livecell/docs/SDUI.md#样式与资产)。
  - 普通 `FileUpload` 默认是「选择文件」按钮加文件行。新增 `FileUpload::dropzone()`，入口换成整块可点、可用键盘聚焦的拖放区。
  - `ImageUpload` 与 `FileUpload::image()` 改为图片墙，支持原位换图和上传成功后的本地预览。本地预览改用 `data:` 地址，不再被页面默认的 CSP 拦掉。`dropzone()` 与 `panel_layout` 对图片墙无效。
  - 整个字段控件接拖放，拖入时按 `accept` 和文件个数显示接受或拒绝。提示由字段的准入条件自动生成。传输失败后可以重试或移除。
  - 卡片排布里的图片预览按原比例完整显示，不再裁切。
  - 浏览器事件 `kxed:upload.preview` 换成 `kxed:upload.selected`，不限图片，`detail` 带 `field` 与 `files`。属性 `data-livecell-upload-preview` 和预览图上的 `data-aspect-ratio` 已删除。
  - 删除的类名：`kxed-upload-status`、`kxed-upload-progress`、`kxed-upload-local-previews`、`kxed-upload-local-preview`、`kxed-upload-local-thumb`、`kxed-image-upload-hints`、`kxed-image-upload-hint`。
  - 根节点 `.kxed-file-upload` 用 `data-upload-entry`（`button`、`dropzone`、`wall`）标明入口，状态写在 `data-single`、`data-filled`、`data-uploading`、`data-failed`、`data-accept`、`data-reject`。
  - 新增的类名：入口 `kxed-file-trigger`、`kxed-upload-hint`、`kxed-file-dropzone-title`，文件行 `kxed-file-icon`、`kxed-upload-pending`、`kxed-upload-pending-item`，图片墙 `kxed-image-wall`、`kxed-image-wall-list`、`kxed-image-add`、`kxed-image-tile` 及其 `-view`、`-fresh`、`-actions`、`-progress`、`-reason` 后缀类。
  - `.kxed-file-dropzone` 只在声明 `dropzone()` 时出现，元素是包住 file input 的 `<label>`。图片墙不再使用 `kxed-file-list`、`kxed-file-item` 与 `kxed-file-preview`。
- **页头右侧可以显示次要信息（`kxed-livecell`：`fly::pages`、`sdui::resource`）**。`PageContract::header_meta` 返回若干条文字，例如更新时间、更新人；`ResourcePage::meta(text)` 是同一个位置的构建方法，可多次调用。信息用弱化的小号文字显示在页头最右，有动作按钮时排在按钮左边，窄屏折到标题下方。
- **文案里的数字可以固定用 `0-9`（`@kxed/fluent@0.0.19-alpha.4`、`kxed-i18n`、`kxed-plugins`：`web-ssr`）**。阿萨姆语、马拉地语、乌尔都语等缺省用自己的数字，而且同一种语言在 Chrome 和 Safari 里结果不同，服务端渲染的页面水合后会变字。`createFluentI18n` 传 `numberingSystem: 'latn'` 后，数字、金额和日期都固定用 `0-9`。直出沙箱的 `Intl.NumberFormat` 与 UTC 日期样式同步支持这个选项，`kxed-i18n` 对应 `NumberOptions::latin_digits`、`format_currency_with` 与 `format_date_with`。用完整字段写出 `NumberOptions` 的代码要补上这个字段。

- **客户端可以使用 Fluent 文案，并在线换上新文案（`@kxed/fluent@0.0.19-alpha.1`、`@kxed/game-pixi@0.0.19-alpha.7`、`kxed-i18n`、`kxed-plugins`：`i18n-delivery`）**。
  - 新包 [`@kxed/fluent`](clients/fluent/README.md) 在浏览器和 WebView 里解析 FTL，`NUMBER`、`DATETIME`、语言回退与服务端一致，两端跑同一份对照样例。`@kxed/fluent/solid` 接入 Solid，[`bindFluentText`](clients/game/pixi/README.md#显示多语言文字) 绑定 Pixi 文字节点。
  - 服务端新增 [`publish_messages` 与 `restore_messages`](crates/plugins/docs/I18N.md#发布客户端文案)，检查文案后经 Delivery 签名下发。客户端验签后整批换上，失败时保留正在显示的文案。`max_client_build` 防止旧文案盖住新版客户端自带的文案。
  - `kxed-i18n` 新增 `check_message_sources`，按客户端自带的默认语言核对键名和变量。
- **测试可捕获当前线程日志（`kxed-core`：`testing`）**。新增 `CapturedLogs::install()` 与 `containing(text)`，按消息子串取事件的字段，供断言慢 poll、限流与仪表盘告警的日志字段。
- **列表的跳转占位可以画出统计卡片（`kxed-livecell`：`fly::resource`）**。列表用 `header_summary` 放了统计卡片时，让 `ResourceContract::header_stat_count()` 返回卡片数，占位在表格上方画同样多的卡片。缺省 0，不画。

- **默认记录投影可以带上详情读取的表单外字段（`kxed-livecell`：`fly::resource`）**。
  - `ResourceContract` 新增 `detail_fields()`：自定义 `detail()` 读取、又不在 `form()` 与 `infolist()` 里的字段名（支持点分路径），默认 `record_value` 一并带上。此前这些字段被投影悄悄去掉，详情显示空值或否定值。用法见 [Fly 手册](crates/livecell/docs/FLY.md)。
- **后台可以统一设置保存后进详情与空值文字（`kxed-livecell`：`fly::panel`）**。
  - 新增 `PanelDefaults::open_view_after_save()`，以及单页的 `AfterCreate::View`、`EditPage::after_update(AfterUpdate)`。新建与编辑保存成功后进记录详情，没有查看权限时按原来的去处。不设置时行为不变。穷举匹配 `AfterCreate` 的代码要补上 `View`。
  - 新增 `PanelDefaults::empty_text(text)`，改掉表格、详情与数值格式化里默认的「—」。用法见 [Fly 手册](crates/livecell/docs/FLY.md#全局默认值与默认排序)。
- **自定义表单页的跳转占位按声明画（`kxed-livecell`：`sdui::panel`）**。`PageContract::skeleton()` 返回 `RouteSkeleton::form(&schema)`，占位的分节、栏数、跨列与字段高度就和真实表单一致。表单上方有独立页签时用 `RouteSkeleton::form_with_tabs(页签数, &schema)`。两者需要 `fly` 特性。

- **详情页可以统一显示创建与更新的人和时间（`kxed-livecell`：`fly::panel`）**。
  - 新增 `PanelDefaults::record_trail(RecordTrail)`。详情页标题下一行写「某某 创建于 <时间>，某某 更新于 <时间>」，缺哪项就不写哪项，时间到分钟、按查看者时区显示，姓名由应用给的解析器批量查。有操作人列但值为空的记录写「系统」。不设置时行为不变。`ResourcePage::trail(content)` 给自定义页头同一行小字。用法见 [Fly 手册](crates/livecell/docs/FLY.md#全局默认值与默认排序)。
- **应用测试可以按已注册的插件关闭领域事件后台投递**。[`TestConfigExt`](docs/reference/TESTING.md) 支持保留 Mesh 通信或一并关闭 Mesh。
- **本地文件可以分块写入后再替换**。用 [`kxed::fs::AtomicFile`](crates/utils/README.md#原子替换单个文件) 提交或中止写入。提交前取消或失败会尝试清理临时文件。
- **出站 HTTP 可以按请求限制响应体大小**。[`max_response_bytes`](crates/plugins/docs/HTTP-CLIENT.md) 区分完整超限与传输中断。只需要非 2xx 状态和响应头时可用 `skip_error_body()`。
- **详情页直接取表单字段（`kxed-livecell`：`sdui::infolist`）**。
  - 新增 `Infolist::form_fields(schema, names)`：按名字从表单取字段作条目，与手写 `entry` 混排并保持声明顺序，详情页自己分组时用；敏感字段与此刻不可见的字段不出条目，敏感字段名在声明时即从记录投影剔除。
  - 选项类字段（`Select`、`Radio`、`ToggleButtons`、`SegmentedControl`、`CheckboxList`、`ChipGroup` 等）在声明选项时登记选项文字，`from_schema` 与 `form_fields` 显示的条目据此把取值换成选项文字；不在选项里的存量取值原样显示。`from_schema` 的布尔与日期字段改用对应条目，默认 `columns_md(2)`。用法见[表单投影](crates/livecell/docs/SDUI-CHARTS.md#从表单生成详情和列)。
- **`Section` 标题后可以放控件，正文可以按字段值收起（`kxed-livecell`：`sdui::layouts`）**。
  - 现已统一由 `Section::header_actions(slot)` 与 `Section::body_visible_when(Condition)` 承载，且容器条件统一向子字段传播（隐藏即不校验不提交，`.saved(true)` 显式保留；纯视觉折叠用 `collapsed()`）。用法见[分节](crates/livecell/docs/SDUI-LAYOUT.md)。
  - `header_actions` 里的控件靠标题栏行尾对齐，与标题垂直居中，例如启用开关。折叠分节里控件改排在正文最前面并独占一行。
  - 没用这些方法的 `Section` 输出不变。
- **自定义页面的小表可以关分页（`kxed-livecell`：`fly`）**。`FlyTable::without_pagination()` 一次取回全部行，不渲染分页条与每页条数选择器。一次最多 100 条，超出时仍显示上一页、下一页。
- **自定义页面的表格可以带标题（`kxed-livecell`：`fly`）**。`FlyTable::heading(heading)` 在标题带上显示表格图标与标题，并用作表格的可访问名称，与 `ListPage::table_heading` 相同。不写时没有标题。
- **没有标题的表格把筛选页签放在标题带（`kxed-livecell`：`sdui::table`）**。表格有 `filter_tabs`、没有标题、也没有筛选区和表格上方的部件时，页签占标题的位置，搜索与操作在同一行靠右，外观同详情页关联子表的页签，类名是 `kxed-tab-list` 与 `kxed-tab`。其余情况页签仍在白面板最上面。用法见 [SDUI 表格](crates/livecell/docs/SDUI-TABLES.md)。
- **列表行尾内置的「编辑」改成主色（`kxed-livecell`：`fly::resource`）**。原来是灰色，和资源自己声明的行内动作颜色不一致。「查看」与 `row_links()` 仍是灰色。
- **只有图标的菜单键按变体和颜色显示（`kxed-livecell`：`web`）**。带 `hidden_label()` 的 `Menu` 与 `ActionGroup` 触发键原来一律无边框、无底色、跟随正文颜色，写了颜色和变体也不生效。列表行尾的「更多」图标因此从黑色变成主色。没写变体又不在行内、页头等位置的触发键现在画成实心，要保持无底色就写 `.subtle()`。
- **`Spoiler` 的展开按钮居中（`kxed-livecell`：`sdui::widgets`）**。按钮改为 14px 并带箭头，展开后箭头朝上。内容在折叠高度处直接截断，不再淡出：深色内容淡出后透出浅色背景，看着像盖了一层白。
- **页签条不显示滚动条，溢出用渐隐提示（`kxed-livecell`：`web`）**。还有内容的一侧淡出，当前页签的下划线不淡。指针在页签条上时，普通滚轮横向滚动，到头后页面接着滚；触控板与触屏照常横滑。滚动条原来占在页签与底线之间，选中页签的下划线因此离开底线。`placement` 设为下方或两侧时，选中页签的线恢复主色，此前是透明的。
- **记录动作可以放进详情页的区块标题（`kxed-livecell`：`fly::resource`）**。`ResourceAction::in_detail_section(key)` 把动作排在 `Section::key(key)` 的标题右侧，不再进页头和页头的「更多」，授权、可见、弹窗与执行沿用页头动作那一套。页面里没有这个区块时记 error 日志，动作排到正文末尾。用法见[放进详情区块](crates/livecell/docs/FLY.md#列表动作列自动桥接与折叠布局)。
- **语言页签可以带完成标记（`kxed-livecell`：`sdui::layouts`）**。`LocalizedTabs::tab_mark(|locale, ctx| ...)` 按语言返回图标与读屏文字，图标画在标签后面，14px、成功色。标记随表单的服务端渲染更新，要在输入时跟着变，字段加 `.live()`。
- **表格标题带内边距（`kxed-livecell`：`sdui::table`）**。`caption` 的内边距与单元格一致，随密度变化。
- **小游戏社交竞技与裂变协议扩展及分享返回修复（2026-12-22，`@kxed/solid@0.0.19-alpha.2`、`@kxed/game-core@0.0.19-alpha.6`）**：
  - `@kxed/solid`：`SubAppLifecycleEvent` 新增 `SubAppRewardGrantedEvent`（`type: 'reward_granted'`），`SubAppPlayerInfo.avatarNo` 收紧为正整数 `number`。
  - `@kxed/game-core`：修复 `invokeGameShare` 忽略宿主返回值导致取消分享或旧宿主无返回被误判为成功的问题，取消返回 `{ shared: false, method: 'cancelled' }`，旧宿主无返回按 fail-closed 返回 `{ shared: false, method: 'none' }`，且不透传发放凭证；新增 `getDailyConfig`、`queryLeaderboard`（真实玩家与不占名次的系统目标分判别联合）、`setRegionState`、`getRewardPolicy`、`requestReward`（必填 `idempotencyKey` 且仅认后端有效 `grantToken`）、`checkRewardStatus`、`openAuth`、`onRewardGranted` 及对应类型与常量；扩展 `getSessionTicket`（支持 `mode`/`periodId` 隔离缓存）、`submitScore` 与 `reportMilestone` 服务端回执解析，扩充 `DEFAULT_ALLOWED_GAME_EVENTS` 社交营销白名单，独立运行（`standalone`）全部安全降级且保持旧游戏兼容。

- **`web` / `worker` / `all` 全角色支持、非 Fabric 多进程防呆与 TiDB 迁移锁加固（2026-12-22，`kxed-core`、`kxed-runtime`、`kxed-livecell`、`kxed-plugins`、`kxed`、`xtask`）**：
  - **非 Fabric 多进程与拆分角色防呆底座**：`ProcessTopology` 新增 `multi_process()`、`mark_multi_process()` 与 `is_multi_process()`（不改变 `is_clustered()` 的 Fabric 集群语义），`ProcessLocalSurface` 新增 `DomainEvents`（`"domain_events"`，共 13 项）；新增 `server.multi_process`（`KXED__SERVER__MULTI_PROCESS`，默认 `false`），当 `server.multi_process = true` 或 `server.role != "all"` 时，`config check` 与 `App::start` 自动启用多进程本地数据面 fail-closed 拦截（CLI 一次性命令进程除外）。
  - **`role = "web"` 任务/Cron/清理单源一致**：`TaskSettings::scheduling_enabled` 严格受 `ProcessCapabilities::TASK_SCHEDULING` 约束，`server.role = "web"` 彻底不启动 `start_cron`、`start_prune` 与普通/图 root 任务领取；`App::crons` 在 `web` 角色仅登记本地展示元信息，不读写共享存储，支持仅切换 `KXED__SERVER__ROLE` 在 `all` / `web` / `worker` 间无缝切换。
  - **无 Fabric 多进程 / `web` 角色下 Livecell 自动恢复**：`livecell.recovery.enabled = "auto"` 扩展至 `ProcessTopology::is_multi_process()`（含 `server.role = "web"`、`server.multi_process = true` 与 Fabric 集群），显式 `false` 仍可关闭，`livecell.forward.enabled = "auto"` 仍仅随 Fabric 集群激活；解除 `LivecellRuntime::set_recovery_keys` 的 `livecell-fly` 特性限制，统一优先从 `app.key` / `app.previous_keys` 派生共享恢复密钥并在多进程缺少 `app.key` 时输出 `warn`；补齐本地与转发上传/直传及已连 WS 死页的 `Effect::Remount { reason: Gone }` 信号并去重异节点 cookie 重挂。
  - **按角色控制启动自动迁移与原生会话锁只读快速路径**：`SeaOrmPlugin` 新增 `database.auto_migrate`（`KXED__DATABASE__AUTO_MIGRATE`，默认 `"all"`，类型 `AutoMigrateMode`，可选 `"all"` / `"worker_only"` / `"off"`），控制服务启动期主库与具名库自动 DDL（不影响 `migrate` CLI 命令）；MySQL 与 TiDB 均先走只读无待跑迁移快速路径（稳态零加锁零写入返回），有待跑迁移时统一使用数据库原生会话锁 `GET_LOCK`/`RELEASE_LOCK`（实测 TiDB v8.5.8 与 TiDB Cloud 均真互斥，进程异常断连自动释放，无需自建锁表与续租）。
  - **认证、身份、OAuth 服务端与 Mesh 角色契约加固**：`AuthPlugin` 的 `auth-session-cleanup` 改走 `spawn_worker` + `BackgroundDrain`（仅 `worker`/`all` 运行，`web` 保持就绪健康）；`IdentityPlugin` 保留 `identity-cleanup` 仅在 `worker`/`all` 运行并拆分只读 `identity-settings-sync`（默认跟随 `settings.refresh_interval`，新增 `with_settings_sync_interval`）在全角色持续同步 Settings 覆写；`OAuthProviderPlugin` 的 `oauth-provider-logout-relay` 与 `oauth-provider-cleanup` 切至 `spawn_batch_worker`（命令进程跳过），`update_logout_delivery` 新增 `lease_owner` 租约归属防线（SQL `AND lease_owner = ?`、Redis 原子 Lua 脚本、Memory 同步校验），防止过期 worker 覆写已投递状态，仅 `web` 角色启用时向 `kxed::oauth_provider` 打印 `warn` 提示配套 `worker`，并补齐 SQLite 内存库 `ProcessLocalSurface::Auth` 上报；`MeshPlugin` 固化 `role = "worker"` 且 `mesh.listen_in_worker = false` 时跳过绑定 `mesh.bind` 仅保留出站拨号。
  - **Redis 共享 HTTP 限流故障降级与熔断保护**：`security.rate_limit` 与分档 `routes[]` 新增 `on_backend_failure`（`RateLimitFailurePolicy`：`local` 默认退回本进程同额度限流，`reject` 返回 503），连续 3 次 Redis 报错/超时后进入 5s 短路窗口并单飞试探恢复（避免请求叠加 `backend_timeout`），降级与恢复各自 60s 抑制告警，指标新增 `kxed_security_rate_backend_fallback_total` 明确区分被限流、退回本地与后端被拒；登录/验证码/二步验证等防爆破业务 `RateLimiter` 仍严格 fail-closed 不放宽。
  - **Outbox / Rollups 统一排空、跨进程唤醒与无通道拦截**：`NotifyPlugin`（`NotifyRelay`）、`SearchPlugin`（`SyncRelay`）与 `RollupsPlugin`（`rollups-scheduler`）统一接入 `BackgroundDrain` 对接 `/drain/tasks` 暂停、在途计数与恢复；注册 `RedisPlugin` 且启用 `redis` 特性时，`DomainEventsPlugin`、`NotifyPlugin` 与 `SearchPlugin` 自动接入 `RedisWakeupBus` 按 `kxed:pubsub:{slug}:{component}:wakeup` 派生隔离频道实现 `web` -> `worker` 跨进程实时唤醒（无 Redis 或异常时退回本地唤醒加轮询）；`DomainEventsPlugin` 接入 `ProcessLocalSurface::DomainEvents` 并在配置了出站路由却缺有效投递通道（如未启用 `MeshPlugin` 且无 `transport_override`/`webhook_bridges`）时于预检与启动期 fail-closed 拦截，防止静默退回 `NoopTransport` 丢事件。
  - **全副本跨进程广播通道（`kxed::plugins::redis::broadcast`）**：新增 `BroadcastBus`、`AppCtxBroadcast`、`BroadcastChannelName`、`broadcast_channel_name`、`BroadcastSubscribeOptions`、`BroadcastSubscription`、`RawBroadcastSubscription`、`BroadcastEvent`（`Message`/`Lagged`/`Reconnected`）、`BroadcastError` 与 `DEFAULT_BROADCAST_CAPACITY`（`256`），明确区分 1-of-N 消费与全副本实时推送/缓存失效；`RedisPlugin` 自动注入（无 `redis.url` 时自动降级进程内 `tokio::sync::broadcast`），支持单机/Valkey 与 Cluster `SPUBLISH`/`SSUBSCRIBE` 探测回退、`skip_self` 与断线重连后发出 `BroadcastEvent::Reconnected`。
  - **Redis 多进程 CI 门禁与真实多进程集成测试**：新增 `cargo xtask ci-redis` 与 GitHub Actions `test-redis-multiprocess`（带健康检查 `valkey/valkey:8-alpine` 容器，三层 fail-loud 防静默跳过）；新增 `role_split_processes` 真实多 OS 进程端到端测试（覆盖 SQLite/Redis `web+worker`、`web+worker <-> all` 切换、三进程 Outbox/Mesh/`/drain/tasks`、无 Fabric 双 `web` Livecell 重挂、`multi_process` fail-closed 退出码 78，以及 `2 web + 2 worker` 同时停 `web-1` 与 `SIGKILL worker-1` 租约接管）；同步更新[四种进程拓扑组合与切换](docs/how-to/SCALING.md#四种进程拓扑组合与切换)与配置参考。

- **Identity 与 Fly 后台登录协同补齐（2026-12-22，`kxed-livecell`、`kxed-plugins`、`kxed`：`identity`、`livecell-fly`、`auth-oauth-provider`）**：
  - **OIDC 识别框架已认证会话**：`IdentityOidcSubjects::resolve_session` 在保留既有 `CurrentIdentity` 与 `kxed_sid` Cookie 路径的同时，回落从框架 `RequestContext` / `AuthGuards` / `AuthSessions` 解析 `SessionPlugin` + `AuthPlugin` 浏览器会话（新增 `with_auth_guard` 与 `with_tenancy`），实时核验 Realm、用户可用状态、`security_stamp`、撤销水位 `revoked_before_at`、模拟操作人及租户成员资格，填充 `auth_time`、`sid`、`amr`、`tid` 与 `prompt=login` 一次性重认证标记；存储不可用时严格返回 `StorageUnavailable`（HTTP 503）。`end_local_session` 同步退出框架会话。
  - **区分两步验证与强制改密**：`FlyIdentityAdapter::login` 按 `required_actions` 区分「需要 TOTP（含与改密叠加）」与「仅需强制改密 / 强制绑定 TOTP」，仅需改密时不再误送 `/account/challenge`，直接经 Fly 合规门禁进入 `/account/password/setup` 并在改密前拦截所有后台与 OIDC 授权访问；「先过 TOTP 再改密」原地重签会话时保留 `amr` 中的已认证第二因子。`AccountService` 新增带默认实现的 `requires_totp_enrollment`。
  - **按 Realm 策略多标识解析登录框**：`RealmConfig` 新增 `identity_rules`（Realm 级规则覆写）与 `login_identifiers`（显式解析顺序），`IdentityRule` 新增 `employee_no_default()`，`IdentityPolicy` 新增 `rule_for_realm` 与 `enabled_login_identifiers`，`IdentityService` 新增 `login_with_password_auto` 与 `AutoPasswordLoginRequest`。`FlyIdentityAdapter::login` 改为按本 Realm 策略已启用标识的确定顺序解析（不再硬编码邮箱/手机/用户名），失败统一走单次 `DUMMY_HASH` 校验与 `InvalidCredentials` 错误防枚举。示例 [`identity-staff-oidc`](examples/identity-staff-oidc/README.md) 同步补齐工号登录与 Fly 会话直通 OIDC 回归验证。

- **SDUI 与 Fly 历史版本管理组件族及通用契约（2026-12-21，`kxed-livecell`、`kxed`：`livecell-sdui`、`livecell-fly`）**：
  - **SDUI 通用版本组件（`kxed::plugins::livecell::sdui::versioning`）**：新增 `VersionStatus`、`VersionTimeline` / `VersionItem`、`DiffViewer`（结构化 `FieldDiff` 含 `Redacted` 脱敏保护与 `+N / ~M / -K` 汇总、纯 Rust 有界行级 `LineDiff` 支持 Unified/Split 切换与上下文折叠）、`VersionBanner` 与 `VersionCompareBar`；附亮暗双主题响应式样式与三语词条。
  - **Fly 资源级版本管理契约与面板（`kxed::plugins::livecell::fly::versioning`）**：新增 `VersionHistorySource`、`VersionHistoryPanel`（支持嵌入式 Tab/独立页/抽屉模式、只读预览、A/B 对比、二次确认回滚与 `expected_version` 乐观锁及权限复核），内置 `AuditVersionHistory`（`AuditHistoryVersionSource` 别名，直接映射 `kxed_audit_log` 历史记录）与 `InMemoryVersionHistory`。

- **唯一四表统一身份底座、Fly 管理后台统一收口与全框架底座协同治理（2026-12-21，`kxed-utils`、`kxed-core`、`kxed-runtime`、`kxed-livecell`、`kxed-plugins`、`kxed-ledger`、`kxed-spreadsheet`、`kxed`：`identity`、`identity-sql`、`identity-sqlite`、`identity-postgres`、`identity-mysql`、`livecell-fly`、`livecell-fly-seaorm`）**：
  - **统一四表身份内核（`kxed::plugins::identity`）**：新增 `IdentityPlugin`、`IdentityCapability`、`IdentityService`、`IdentityHandle`、`IdentityRoutes`、`IdentitySessionMiddleware`、`TenancyService` 与 `SqlIdentityStore`（TiDB / MySQL 8 / PostgreSQL / SQLite 四方言，63 位雪花主键、`DATETIME(6)` UTC、9 列审计、表级 `utf8mb4_unicode_ci` 与键列 `utf8mb4_bin`/`ascii_bin`、全量简体中文表/列/索引 `COMMENT`、零物理外键与零 `UNIQUE(..., deleted_at)`）。内置密码/TOTP/恢复码/Passkey/OTP/OAuth/Telegram/PAT/提现 PIN 全认证因子、多 Realm 独立 Cookie、惰性游客建号与原地转正、30 秒一次性 `SessionTicket` 跨源换票、`Forbid`/`ReopenOriginalAfterCooldown`/`AllowNewAccount` 三档删号再注册策略、`SettingsPlugin` 运行时热策略同步、`auth_outage` 503 不误踢合同，以及 `IdentityAuthValidator`、`IdentityOidcSubjects`、`IdentityHubPatVerifier`、`IdentityMcpAuthenticator`、`IdentityJsonRpcAuthenticator`、`CedarIdentitySubscriber`、`FlyIdentityAdapter` 与存量旧 Fly 5 表/`kxed_oauth_identities`/`kxed_auth_passkeys` 无损升级器。详见[统一身份底座](crates/plugins/docs/IDENTITY.md)及新增示例 [`identity-staff-oidc`](examples/identity-staff-oidc/README.md) 与 [`identity-c-multi-region`](examples/identity-c-multi-region/README.md)。
  - **Fly 管理后台统一收口与 `PluginBundle`（`livecell-fly`、`livecell-fly-seaorm`）**：剥离 `kxed-livecell` 重复的旧 5 表 `SeaOrmAccountService`，新增 `FlyIdentityService`、`LivecellCapability`、`FlyAccountCapability`、`FlyAccountPlugin::with_identity` / `with_identity_realm` / `migrations`；`FlyDatabaseAccountPlugin` 淘汰黑盒 `embedded_plugins()` 改实现 `PluginBundle`（经 `App::bundle` 展开为标准顶层 `SessionPlugin`/`AuthPlugin`/`FlyAccountPlugin`），消除与 `SecurityPlugin`、`OAuthProviderPlugin` 与独立 `AuthPlugin` 的组合冲突，完整保留 `stateless_spoke` 兼容。
  - **HTTP 安全管线、反代与多语言/可观测协同**：`kxed-core` 新增 `BlindIndexKeyRing`、`after_capability::<C>()`、`PluginBundle`、`HttpStage::RequestScope`、`EventEmitter`/`PluginEventBus`/`PendingEvents`、`AppStorageDefaults`、`AuditActorMapper`、`RequestTimezone`；`AttachForwardedProxy` 前置至 `HostGuard`/`SitePolicyLayer`/`HostDispatch` 之前；`ErrorPages` 统一拦截反代 400 与维护模式 503；`AnonymousPaths` 升级为 Host 感知 + `Anonymous`/`Passthrough` 区分 + `/{locale}` 剥离，`McpPlugin::restricted` 切为 `Passthrough` 并补齐 RFC 9728 发现元数据；`SecurityPlugin` 新增通用 `CorsExemptPaths`/`WsOriginExemptPaths`/`CsrfExemptPaths`；`I18nPlugin` 新增 `UserPreferenceBeforeCookie`、`PreferredLocale` 与 `NotificationLocale`；`InspectPlugin` 接通 `TraceRegistry` 面板并统一 `Security`/`Session`/`Livecell`/`OAuthProvider`/`Inspect` 错误走 `AppErr`；`SeaOrmPlugin` 主库粘性层外移至 `HttpStage::RequestScope` 并新增统一异步批写 `AuditPipeline`。
  - **基础设施去重与外围包收口**：`outbox::SqlLeaseTable` 统一 `notify`/`search`/`domain_events`/`webhook` 发件箱，`auth/provider` `logout_deliveries` 补齐租约锁与分批清理、`kxed_auth_records` 补齐无损演进列与中文索引注释、`OAuthSubjectSource` 新增 `check_client_access` 与 `SubjectRevocationStatus.extra`；全 SQL 插件统一按生效后端条件经 `PluginMigrations` 发布迁移且在只读 `CommandProcess` 中跳过建表 DDL；`DomainEventsPlugin` 新增 `bridge_event`；`EventPlugin` 注入 `RuntimeEventEmitter`（带跳数上限防循环放大）接通全仓插件事件；`tasks.storage.table_prefix`、`kxed-ledger` MySQL/TiDB 中文注释与 `PluginMigrations`/`LedgerDomainEvent`、以及 `kxed-spreadsheet` 无 `xlsx` 特性 `TransferFormats` 注入一并补齐。

- **Redis / Valkey 四类拓扑全栈统一适配（2026-12-21，`kxed-runtime`、`kxed-plugins`、`kxed`：`redis`、`task-redis`、`cluster-backends`）**：
  - **Cluster 公共基础设施与健康探测（`kxed::plugins::redis`）**：新增 `cluster` 模块并导出 `HASH_SLOT_COUNT`、`escape_hash_tag`、`strip_or_escape_prefix`、`hash_tag`、`tagged_key`、`key_slot`、`key_slot_bytes`、`is_same_slot`、`group_keys_by_slot` 与拓扑感知批量辅助 `mget_values`、`del_keys`（非 Cluster 或单槽单次批量，Cluster 跨槽按槽位分组并发并按输入顺序还原）。`RedisSlotLeaseStore` 统一改用 `tagged_key` 同槽位与原子 Lua 脚本。`RedisPlugin` 健康探测在 Cluster 下追加 `CLUSTER INFO` 核验 `cluster_state:ok`，非 Cluster 下校验 `INFO replication` 拦截降级副本并触发重连；`RedisError` 细化 `CROSSSLOT`（500 `Rejected`）及 `TRYAGAIN`/`READONLY`/`CLUSTERDOWN`/`LOADING`/`MASTERDOWN`/`NOREPLICAS`/`NOPERM`/`Replica`（503 `Unavailable`）；`-cluster` URL 拒绝非零 DB 路径。`LuaScript` 新增 `is_same_slot_keys`，Cluster 下发包前拦截跨槽脚本。
  - **Redis Task 存储全拓扑支持（`task-redis` / `task-redis-tls`）**：移除 `RedisTaskStore` 仅单实例限制，支持全部 14 种 Redis/Valkey URL 协议（单机、主备、Sentinel、Cluster 与 Unix Socket，含明文/TLS 及 Sentinel 独立认证）。健康检查、持久化告警与 `:format` 初始化 `SCAN` 在 Cluster 下定向 `{namespace}` 所属主节点执行；非 Cluster 下校验 `INFO replication` 拦截只读副本；运行期 `READONLY` 触发重连或刷新集群拓扑。详见 [Redis Task 存储](crates/runtime/docs/TASK-REDIS.md)。
  - **认证与 OAuth 服务端 Cluster 分片与防 `CROSSSLOT`（`auth-redis`、`auth-oauth-provider`）**：`RedisAuthStore` 对前缀、命名空间与记录 ID 统一转义，主体索引与锁共用 `{sub:<sha256>}` 槽位，记录键按 ID 自由分片，批量读写/删除走拓扑感知槽位分组并发并改用 `LuaScript`；`RedisOAuthProviderStore` 移除全局 `{oauth_provider}` 单槽热点，改为客户端/主体/令牌等实体级细粒度分片与并发批量读取；`RedisEntityStore` 区分 `{store:<prefix>}` 元数据与 `{ent:<uid>}` 实体边分片。
  - **全量插件后端统一适配**：`Cache`（`increment` 改为单键原子 Lua 脚本并转义前缀）、`Session`（记录与租约按 `{<session>}` 同槽位并转义命名空间）、`Security` 共享限流（转义前缀与客户端键）、`Reliable Push`（转义前缀与主题）、`State Machine`（转义前缀、状态机名与实体 ID）、`Batch Ingest`（规范 `{pipeline:<escaped>}` 键并以单键原子 Lua 脚本替代 `XACK`+`XDEL` 管线）及 `Outbox` 唤醒（Cluster 下优先 `SPUBLISH`/`SSUBSCRIBE` Sharded Pub/Sub，不支持时自动降级全局 Pub/Sub，连接任务退出立即降级由轮询兜底）全部支持单机、主备、Sentinel 和 Cluster 四类拓扑。

- **Mesh 独立私网监听、协议 v2、多副本并发扇出与上层同步升级（`kxed-plugins`、`kxed`：`mesh`、`auth-sync`、`livecell-fly`）**：
  - **三面隔离独立私网监听器**：`MeshPlugin` 改为自主管理独立 TCP 监听器（新增 `mesh.bind`、`mesh.listen_in_worker`、`mesh.tls.{enabled,cert_path,key_path}` 与 `MeshTlsConfig`、`MeshBoundAddr`），不再挂载业务 HTTP 端口（`Plugin::routes` 返回空，移除与 `SecurityPlugin` 的 `MeshEndpointPath` 豁免耦合）。L4 在 TLS/HTTP 解析前按内核 `peer_addr` 校验 `mesh.allow_ips` 与 `mesh.max_connections`（绝不采信转发头），错路径回 `404`、非 WS GET 回 `426`。宿主同步接入 `Running::mesh_addr()`、`AddrFile.mesh`、`./app about` 的 `mesh` 字段、`MeshClient::bound_addr()` 及 `check_config` 端口冲突校验；`ProcessRole::Worker` 默认跳过监听仅保留出站拨号。
  - **协议 v2 与四大边界仲裁**：`MESH_PROTOCOL_VERSION` 升至 `2`，`HelloFrame` 新增 `boot_id`、`dial_slot`、`conn_epoch` 与 `capabilities`（`CAP_E2E_SUPPORTED` / `CAP_E2E_REQUIRED`）并引入结构化 `HelloRejectCode`；防重放窗口改为按 `app_slug` 分桶（每 peer 2,048、全局 16,384，满载 fail-closed）；`e2e_encryption` 替换为 `mesh.e2e_mode`（`MeshE2eMode`：`off` / `preferred` / `required`，默认 `preferred`，支持 `peers.<slug>.e2e_mode` 覆写）。注册表支持同实例多 `dial_slot` 池化并存、同槽位重连 0ms 幽灵淘汰（不强杀 `draining`）、固定 `instance_id` 重启 `<= 1.5s` 锁外探活接管、双活 `InstanceIdConflict` First-Live-Wins 拒绝（`mesh_instance_id_conflict`）与双向互拨确定性 Tie-Break（`mesh_direction_conflict`）。
  - **拨号发现与多副本并发扇出**：`MeshPeerConfig` 新增 `dial_mode`（`MeshDialMode::Failover` / `All`，后者对静态 IP 与 DNS 全记录 A/AAAA 各自建链并按 `mesh.dns_refresh_interval` 周期对账，单 peer 总上限 `MAX_PEER_TOTAL_CONNECTIONS = 64`）；`MeshClient` 新增 `instances() -> Vec<MeshInstanceInfo>`；`MeshPeerClient` 新增无 Ack 并发扇出 `broadcast` 与 `.concurrency(1..=256)`（默认 `DEFAULT_BROADCAST_CONCURRENCY = 16`），`broadcast` / `broadcast_all` 共享截止预算、自动跳过排水实例并在 `MeshBroadcastReport` 中报告 `skipped_draining`、`has_failures()` 与 `is_partial()`；新增指标 `kxed_mesh_rejects_total`、`kxed_mesh_sessions_evict_total` 与 `kxed_mesh_broadcast_failure_total`。
  - **上层同步多副本扇出**：`AuthSyncHub::broadcast_invalidation` 升级为并发扇出全部在线健康副本并返回 `AuthzInvalidationReport`（含 `AuthzInvalidationFailure`）；`FlySwitcherHub::publish_entries` 升级为并发扇出并返回 `SwitcherPublishReport`（含 `SwitcherPublishFailure`）；无状态 SSO `HubRevocationBroadcaster` 升级为 `broadcast` 全副本推送。详见[应用间通信](crates/plugins/docs/MESH.md)。

- **图表可以声明数值格式（`kxed-livecell`：`sdui`、`web`）**。`ChartWidget::number_format(ChartNumberFormat)` 把千分位数字、固定小数位、百分比或金额写进数值轴刻度、悬停提示、数据标签与图下数据表，金额的喂数单位与写法同 `MoneyColumn`。原始选项有多条数值轴时用 `axis_number_format` 分别指定。一条轴的刻度全是整数时，刻度不写小数位。没有声明时输出不变。用法见[图表的数值格式](crates/livecell/docs/SDUI-CHARTS.md#图表的数值格式)。
- **一次性密钥可以用弹窗大字显示（`kxed-livecell`、`kxed`：`fly`）**。`OneTimeSecret::modal()` 把页面顶部的卡片换成居中弹窗，密钥用大号等宽字居中，过长时换小字号并折行，适合要念给别人或抄写的访问码。弹窗只能点确认按钮关闭，按 Esc 与点遮罩会被拦下。缺省仍是卡片，输出不变。`is_modal()` 供自己转存 `OneTimeSecret` 的应用一起保存。用法见[一次性展示密钥](crates/livecell/docs/FLY.md#一次性展示密钥)。
- **Fly 资源页面级操作结果提示（`kxed-livecell`、`kxed`：`fly`）**。新增 `ResourceFeedbackStore`、`ACTION_DISMISS_FEEDBACK`、`DEFAULT_FEEDBACK_TTL`、`MAX_PENDING_FEEDBACKS` 与 `ResourceContract::feedback()`，将 `create`、`update`、`delete`、`restore`、`run_action`、`mount_form` 与 `on_form_change` 写入的 `Alert` 绑定到当前操作者会话及本次操作/挂载的一次性结果编号，在新建、编辑、详情、列表及内嵌关联子表页面顶部持久显示（可跨新建保存后的站内跳转与 `_kxed_result` 整页重载传递，不跨用户、会话或标签页泄漏），直到用户关闭或执行下一次写操作；写入页面级提示后自动跳过通用默认成功通知，并自动滚入视口。用法见[页面级操作结果提示](crates/livecell/docs/FLY.md#页面级操作结果提示)。
- **框架内部表的中文注释（MySQL / TiDB）**。领域事件三表、状态机两表、账户会话两表、OAuth 身份绑定表、审计日志表与迁移记录表的建表语句带上简体中文表、列与索引注释；已有库经新增的幂等迁移与启动探测合并补齐表与列注释（保留已有索引不删建，仅在声明索引缺失时补建带注释索引），其它方言不写注释。设置与功能开关、动态翻译、SQL 缓存、通知、会话存储、可靠推送、汇总账本、检索同步、Webhook outbox 与入站去重、交付制品、Passkey、授权引擎与 OAuth 服务端各表同样补齐，新增的注释迁移以 `m20261220_` 开头，需要并入应用 `Migrator::migrations()` 的模块迁移数随之加一。
- **CloudFront KeyValueStore 客户端与 SigV4A 签名（`kxed-plugins`、`kxed`：`cloudfront`、`aws-sigv4a`）**。`CloudFrontKvsClient` 按 KVS ARN 读、列、写、删键，`put_key_latest`、`delete_key_latest` 自动取最新 `ETag` 并在被抢先时重试一次；`AwsSigV4aSigner` 按 AWS SDK 的派生规则生成 ECDSA P-256 签名。`CloudFrontError::is_stale_etag()` 也识别 KeyValueStore 的 `ConflictException`。
- **CloudFront 多租户客户端（`kxed-plugins`、`kxed`：`cloudfront`）**。`CloudFrontClient` 基于 `AwsSigner` 管理多租户分配下的租户：建租户（域名、参数、连接组、托管证书、标签）、按 `ETag` 改租户与自动重读的参数切换、停用后删除、托管证书状态与验证令牌、连接组 `routing_endpoint`、按租户清缓存与轮询；签发后的托管证书经 `TenantUpdate::certificate` 挂到租户，`Tenant::certificate_arn` 读回当前证书；限流与 5xx 自动退避重试，错误保留 AWS 原始错误码与请求号。用法见 `crates/plugins/docs/CLOUDFRONT.md`。
- **增量汇总支持只靠打标的来源（`kxed-plugins`、`kxed`：`rollups`）**。`RollupSourceSpec::marked_only()` 声明没有游标列的来源表：引擎不扫表，只重算同事务 `rollup_mark` 登记的切片，夜间重扫兜底；写入护栏对未打标的 UPDATE 与 DELETE 报 `MissingRollupMark`。`RollupSource::cursor_column_name` 改为返回 `Option<&str>`，`WatchedTableRule::cursor_column` 改为 `Option<String>`，自行实现 `RollupSource` 的要同步改。
- **DNS 记录写入与对方 DNS 核验（`kxed-plugins`、`kxed`：`dns`、`dns-verify`、`aws-sigv4`）**。
  - 新增 `DnsRecordClient` 与 `CloudflareConfig`、`Route53Config`、`AliDnsConfig`：建改删 A、AAAA、CNAME、TXT（Route53 另支持别名记录，Cloudflare 支持 `proxied` 与自动 TTL），按调用方 owner 标记只改自家记录，同名他人记录返回 `dns_conflict` 且不动，同 owner 重复写幂等；阿里云用 ACS3-HMAC-SHA256 与 `Remark` 标记，需实名的环节见[手册](crates/plugins/docs/DNS.md#待实名)。
  - 新增 `DnsVerifier`：从可配置上游逐跳解析 CNAME 链（最多跳数、防环、不缓存），按期望目标或地址集合给出链路与结论。
  - 新增通用 AWS SigV4 签名器 `AwsSigner`、`AwsCredentials`、`AwsSigV4Request` 与 `sign`，可签 Route53、CloudFront 等任意 AWS 服务，文档含调用 CloudFront 示例。ACME DNS-01 的 Cloudflare 与 Route53 写入改为复用 `DnsRecordClient`，删除主包内重复实现。示例见 [`dns-records`](crates/kxed/examples/dns-records/README.md)。
- **站点挂载下线返回 410（`kxed-plugins`、`kxed`：`site-mount`）**。`SiteMountRegistry` 新增 `set_gone(host)` 与 `is_gone(host)`，已下线主机返回 410 `site_mount_closed` 且不走兜底主机；再次 `set` 恢复上线。
- **QuickJS 渲染库 `SsrRenderer`（`kxed-plugins`、`kxed`：`web-ssr`）**。
  - 新增 `SsrRenderer`、`SsrRenderConfig`、`SsrTemplate`，传入模板 bundle 与 `KxedSsrRequest` 返回 `KxedSsrResult`；编译一次可连续渲染多页多语言，共用 web-ssr 的 Worker 池、白名单沙箱、内存/栈上限与超时，示例见 `crates/kxed/examples/ssr-render`。
#### 数据库、事务和迁移

- **`seaorm::audit` 审计九列建表支持 `AuditSchemaOptions` 可配置选项（`kxed-plugins` 的 `seaorm`，主包经 `kxed::plugins::seaorm::audit` / `kxed::audit` 导出）**。
  - 新增 `AuditSchemaOptions`（`with_nullable_actors`、`with_actor_type_len`（`1..=255`，默认 `64`）与 `with_timestamp_defaults`）以及 `columns_with_options`、`columns_with_default_comments_and_options`、`columns_with_comments_and_options`。
  - 既有 `columns`、`columns_with_default_comments` 与 `columns_with_comments` 保持默认非空、64 字节列宽与时间默认值行为不变。

- **事务调用方可以等待回滚结果**。使用 `transaction_for`、`AppCtxDatabase::transaction_for` 或 `timed_transaction_of` 给操作设置时限。`TransactionTimeoutOptions` 和 `DEFAULT_TRANSACTION_CLEANUP_TIMEOUT` 分别控制选项与默认清理时间。
  - 超时错误 `TimedTransactionError` 通过 `TimeoutPhase` 区分阶段。若返回 `RollbackHandle`，等待后台清理后再按 `RollbackConfirmation` 的 `Confirmed`、`Isolated` 或 `TimedOut` 处理。见[独立读回验证](docs/guide/33-transaction-timeout.md)。
  - MySQL、TiDB 与 PostgreSQL 使用独立控制连接尝试取消查询，池满时可按连接选项直连。回滚和协议同步检查完成后才允许复用连接。清理失败、超时或句柄泄露时隔离连接，监控 `kxed_database_release_close_total{reason="quarantined"}`。

- **自管事务支持取消单条在途语句**。用 `CancellableTransaction::register(&db, txn)` 包装已有事务，也可用 `begin_on` 或 `begin_with_options` 开启。守卫将事务和会话标识保存在一起。
  - 常规路径仍调用 `commit` 或 `rollback`。取消时用 `cancel_and_rollback` 或 `cancel_and_rollback_within`。通过 `supports_cancel`、`can_confirm_after_cancel`、`cleanup_timeout` 查询能力与预算，`with_cleanup` 修改清理选项。
  - 通过 `transaction`、`Deref` 或 `AsRef` 访问底层事务。守卫实现 `ConnectionTrait` 和 `AsConnection`，给 `kxed-plugins` 启用 `seaorm-stream` 时还实现 `StreamTrait`。
  - `TransactionTimeoutOptions::with_lock_wait_timeout` 和 `CancellableTransaction::set_lock_wait_timeout` 设置局部锁等待时间。MySQL 与 TiDB 使用会话级 `innodb_lock_wait_timeout`，按整秒设置并在结束前恢复。PostgreSQL 使用 `SET LOCAL lock_timeout`。
  - TiDB 尽量在当前会话临时关闭 `tidb_pessimistic_txn_fair_locking`，降低取消后再次获锁的风险。无法恢复会话原值时隔离连接。

- **已识别的 TiDB 连接池减少一次事务登记查询**。`CancellableTransaction` 和 `transaction_for` 复用建连、插件启动或首次登记时识别的方言，一次读取连接 ID、版本和公平锁设置。应用调用方式不变。
  - 仍按当前连接的 `@@version` 判定取消语义。合并查询遇到未知系统变量错误 `1193` 时，在同一事务内回退到基础查询，并缓存该池不支持此变量的结果。其他查询错误直接返回。见[登记与回退](crates/plugins/docs/SEAORM.md#tidb-如何读取事务会话信息)。

- **TiDB 专用命名连接池支持可选会话预设**。在 `database.connections.<name>.tidb_session_preset` 启用后，建连与重连自动设置并读回校验 `READ COMMITTED` 与 `tidb_pessimistic_txn_fair_locking = OFF`（导出 `TiDbSessionPresetConfig`、`TiDbSessionPresetFailurePolicy` 与 `begin_transaction_with_options`）。不修改任何库全局变量，默认关闭，主库与其他未启用连接池保持原状。
  - 校验失败或服务端拒绝设置时，按 `on_failure` 明确拒绝连接入池（`reject`，默认）或告警并退回逐笔设置（`fallback`）。
  - 通过 `begin_transaction_with_options`、`CancellableTransaction::begin_with_options` 或 `transaction_for` 请求 `IsolationLevel::ReadCommitted` 时，预设生效池自动省去逐笔 `SET TRANSACTION` 与 `fair_locking` 的 `ON -> OFF -> ON` 往返，仍保留逐笔事务登记、取消守卫与异常隔离。见[TiDB 专用连接池会话预设](crates/plugins/docs/SEAORM.md#tidb-专用连接池会话预设)。

- **TiDB 在途取消的确认条件更严格**。`RollbackConfirmation::Confirmed` 只用于能确认事务已释放锁且不会再取得锁的情况。
  - TiDB 的 `KILL TIDB QUERY` 可能中断跨 Region 悲观锁的清理。先前已取得的同批唯一键锁可能在 TiKV 保留到锁租约到期。即使临时关闭公平锁，`can_confirm_after_cancel()` 在 TiDB 上仍返回 `false`。
  - 取消时先显式回滚、隔离客户端连接，再尝试结束服务端会话。通过 `CLUSTER_PROCESSLIST` 检查，权限受限时回退到 `PROCESSLIST`。确认退出只会把 `Isolated` 中的 `session_terminated` 标为 `true`。
  - 未取消在途语句的 TiDB 普通错误，如业务错误、`3572 NOWAIT` 或 `1205` 锁等待超时，仍可在回滚成功后得到 `Confirmed`。MySQL 和 PostgreSQL 按各自的确认结果返回，PostgreSQL 还通过 `pg_stat_activity` 核对会话退出。

- **`seaorm::audit` 补充 `DateTimeUtc` 微秒截断与 RFC 3339 / Unix 互转（`kxed-plugins` 的 `seaorm`，主包按数据库选择[对应驱动](docs/reference/CAPABILITIES.md#存储和计算)）**。
  - `kxed::audit`（`kxed_plugins::seaorm::audit`）新增 `truncate_micros`、`from_unix_secs`、`from_unix_micros`、`to_unix_secs`、`to_unix_micros`、`from_system_time`、`to_system_time`、`parse_rfc3339`、`parse_rfc3339_lenient` 与 `format_rfc3339_utc`，底层复用 `kxed::utils::time` 原语，统一 `DATETIME(6)` 精度与 UTC `Z` 格式化。

- **TiDB/MySQL 存量库安全 DDL 守卫、`audit::columns` 列注释回调与 SeaORM 分批/限速清理/慢批熔断原语（`kxed-plugins` 的 `seaorm`，主包按数据库选择[对应驱动](docs/reference/CAPABILITIES.md#存储和计算)）**。
  - **存量库安全 DDL 守卫（`seaorm::tidb`）**：新增跨方言 `index_exists`、`drop_index_if_exists`、`reject_duplicates`（建唯一键前查非空重复组并返回冲突样例）、`ensure_index`、`ensure_index_with_comment`（按 `information_schema.statistics` 核验列顺序与唯一性、建唯一键前先查重、支持单引号转义的 MySQL/TiDB 索引 `COMMENT` 并建后回查）与 `build_mysql_add_index_ddl`。
  - **审计列注释回调（`seaorm::audit`）**：新增 `columns_with_comments`、`columns_with_default_comments` 与 `default_audit_column_comment`（MySQL/TiDB 自动附加列注释，SQLite/PostgreSQL 安全忽略）。
  - **分批读写与慢批熔断守护（`seaorm::batch`）**：新增面向共用 TiDB 保守默认值的 `insert_many_chunked`（默认 200 行）、`query_in_chunks`（默认 500 键）、`prune_in_batches`（`PruneOptions` / `PruneReport`，默认每批 500 行、批间停顿 50ms 并自带守护）与 `BackfillGuard` / `SharedBackfillGuard`（`BackfillGuardConfig` / `BackfillGuardDecision` / `BackfillGuardMetrics`，默认单批 3s 硬熔断、800ms 慢批、60s 窗口 3 批熔断、250ms 软退避）。

- **TiDB Cloud 与列存副本**。用 [SeaORM 的建表与迁移接口](crates/plugins/docs/SEAORM.md)选择方言。`ensure_tiflash_replica` 区分已应用、不支持该方言和缺少 TiFlash 节点。只对确认的节点不足错误返回跳过，其他执行或回读错误继续上报。

- **`SeaOrmStore` 自定义筛选、分页批量富化与 SQL `LIKE` 转义辅助（`kxed-livecell`：`fly-seaorm`、`sdui`）**。
  - `SeaOrmStore` 新增 `with_custom_filter` / `with_custom_filter_for` 将虚拟或计算态筛选键映射为任意 `sea_orm::Condition`（支持与 `with_strict_indexed_filters` 组合），新增 `with_page_enricher` 与 `paginate_query_async` 支持分页后按当前页批量异步关联富化（空页自动跳过并保留分页元数据）。
  - `Record` 新增 `value_mut`，`RecordPage` 新增 `map_records` 与 `try_map_records_async`（自动保留 `total`/`has_more`/`summaries`/`groups`/`cursors`）。
  - `fly::seaorm` 公开导出 `escape_like`、`like_prefix_pattern` 与 `like_contains_pattern`。

- **SQL 存储支持替换实现和设置表名**。使用插件提供的 Store 和表名选项，迁移、写入和消费都要指向同一组表。切换前检查存量表结构和积压。例如[检索同步](crates/plugins/docs/SEARCH-SYNC.md)的自定义后台表不会改变默认写入句柄，业务事务需要用同一个 Store 的 `record_changes_in_tx`。

- **TiDB 和 MySQL 索引注释**。`render_create_index` 可为独立索引添加注释。MySQL 与 TiDB 会转义单引号、拒绝 NUL。SQLite 和 PostgreSQL 忽略注释。

#### HTTP、TCP、JSON-RPC 与客户端订阅

- **JSON-RPC 服务端支持必传 `params` 字段约束并在自定义分发上下文区分省略与显式 `null`（`kxed-plugins`、`kxed`：`rpc-jsonrpc`）**。
  - `JsonRpcRouter`、`JsonRpcPlugin` 与 `JsonRpcStrictSingleOptions` 新增 `with_require_params_field(bool)`（默认 `false`；`JsonRpcStrictSingleOptions` 同步提供 `is_params_field_required`），开启后省略 `params` 字段返回 `-32600 Invalid Request`，显式 `"params": null`、对象与数组可继续通过；与 `with_require_object_params(true)` 联用时先拦截省略字段（`-32600`），再对非对象值返回 `-32602`。
  - `JsonRpcCallCtx` 新增 `params_present: bool` 与 `raw_params(&self) -> Option<&Value>`，自定义分发器与方法处理器可准确区分省略 `params` 与显式 `"params": null`，原有 `params: Value` 字段保持不变。

- **独立 HTTP 监听的严格 JSON-RPC Router 与统一协作批次循环（`kxed-core`、`kxed-plugins`、`kxed`）**。
  - 新增框架级独立 HTTP 监听原语 `HttpListenerService`（支持 `with_bind_addr` 与 `with_loopback_only` 强制回环约束）、`ExtraHttpListeners`、`App::http_listener`、`PluginRun::register_http_listener`、`Running::http_listener_addr` 及 `server.http.listeners.<name>.bind` 配置键，独立端口不挂主路由且隔离 `/healthz`/`/readyz`/`/metrics`，由 `TransportPlugin` 统一绑定、冲突预检、就绪探针联动与顺序优雅关闭。
  - `kxed::plugins::rpc::jsonrpc` 新增 `JsonRpcRouter`（默认关闭全局 Procedure 回退，提供 `into_router` / `into_listener_service` 供独立监听挂载，并与主端口 `JsonRpcPlugin` 共存）及 `JsonRpcPlugin::{from_router, with_procedure_fallback, with_dedicated_listener, with_loopback_listener, with_loopback_only}`，完整复用先鉴权后解析、严格单请求解码与自定义协议错误格式。
  - `kxed_core::plugin` / `kxed::plugin` 新增统一协作批次循环 `BatchLoop`、`BatchLoopOptions`、`BatchLoopSchedule`（`FixedDelay` / `FixedRateSkip`）、`BatchLoopControl`、`BatchLoopCtx`（提供 `should_yield`、`yielded`、`wait_for`）、`BackgroundDrain::shutdown` 与 `PluginRun::spawn_batch_worker`（基于 `spawn_worker` 自动按角色裁剪）：等待（未激活、启动延迟、暂停、轮间延时）时不计 `in_flight`，预排空期间不领新批次，停机后完成当前批次即退出。

- **独立 HTTP 监听支持单独请求体上限与无公网/仅 Worker 回环绑定策略（`kxed-core`、`kxed-plugins`、`kxed`）**。
  - `HttpListenerService` 新增 `with_max_body_bytes` / `max_body_bytes`，配置层新增 `server.http.listeners.<name>.max_body_bytes`（代码优先，未指定时沿用 `server.http.max_body_bytes`），允许独立监听与主端口分别设定单请求体字节上限（如主口保持 512 KiB、内部回环 `/rpc` 允许 2 MiB 且超 1 字节返回 413）。
  - `JsonRpcRouter::into_listener_service` 与 `JsonRpcPlugin` 显式调用 `with_max_body_bytes` 时自动同步到独立监听的准入上限。
  - 新增 `HttpListenerBindPolicy`（`PublicEnabled` / `AllowWhenPublicDisabled` / `WorkerOnly`）及 `HttpListenerService` / `JsonRpcPlugin` 的 `with_bind_policy`、`with_allow_when_public_disabled` 与 `with_worker_only`：支持在 `server.public.enabled = false` 或仅 `server.role = worker` 角色下不开公网主口地绑定内部回环监听，强制校验 `loopback_only` 与回环地址并纳入 `TransportPlugin` 端口冲突预检与顺序停机排空。
  - 未显式开启的独立监听在 `public_enabled = false` 时仍跳过。

- **`JsonRpcPlugin` 新增严格单请求选项、先鉴权后解析与可配置协议错误格式（`kxed-plugins`、`kxed`：`rpc-jsonrpc`）**。
  - 新增 `JsonRpcStrictSingleOptions`（默认 `DEFAULT_STRICT_MAX_ID_BYTES = 128`，支持限定非空字符串 `id`、设置 `id` 字节上限、拒绝顶层未知字段、递归拒绝任意层级重复 JSON 字段及 `with_auth_before_parse`）、`JsonRpcPlugin::with_strict_single`、`with_auth_before_parse`、`with_protocol_error_formatter` 以及 `JsonRpcProtocolErrorKind` / `JsonRpcProtocolErrorCtx` / `JsonRpcProtocolErrorFormatter`。默认配置下既有协议行为保持不变。

- **`JsonRpcClient` 支持显式 `JsonRpcId` 调用与非 2xx 结构化错误透传（`kxed-plugins`、`kxed`：`rpc-jsonrpc`、`http-client`）**。
  - 新增 `JsonRpcClient::call_with_id`、`call_raw_with_id`（支持字符串幂等号与数值 id，响应 id 仍严格核对）及 `JsonRpcClientError::HttpStatus { status, remote, body, transport }` 与访问器 `http_status()`、`error_body()`、`platform_code()`、`retry_after()`。
  - 上游返回 408/429/503 等非 2xx 并附带 JSON-RPC 错误信封或结构化 JSON 错误体时，调用方可同时获取 HTTP 状态码、`platform_code`、`Retry-After` 与底层传输错误，转 `AppErr` 仍沿用 `HttpClientError` 状态映射。

- **`JsonRpcClient` 新增严格响应校验与内部直连传输配置，`JsonRpcPlugin` 开启 `auth_before_parse` 时将鉴权提前到 `Content-Type` 检查之前（`kxed-plugins`、`kxed`：`rpc-jsonrpc`、`http-client`）**。
  - 新增 `JsonRpcStrictResponseOptions`、`JsonRpcClient::with_strict_response`（成功只认 HTTP 200，拒绝未知字段、任意层级重复字段与 `result`/`error` 并存，非 2xx JSON-RPC 错误亦严格校验 `id` 与 envelope，非 JSON-RPC 结构化错误体仍透传原状态码与 `platform_code`）、`HttpRequest::no_proxy` 与 `JsonRpcClient::with_no_proxy` / `with_redirect` / `with_direct_internal_transport`（跳过系统代理且禁止重定向，叠加底层默认单次尝试不重试与既有安全检查）。
  - 服务端开启 `with_auth_before_parse(true)` 时先执行身份校验再校验 `Content-Type`，无凭据且无媒体类型的请求返回 401 而非 415。

- **出站 HTTP 客户端与 `JsonRpcClient` 支持可选关闭底层 `reqwest` 协议级重试（`kxed-runtime`、`kxed-plugins`、`kxed`：`http-client`、`rpc-jsonrpc`）**。
  - `kxed_runtime::http_client` 新增 `ProtocolRetryPolicy`（`Default` / `Never`）与 `OutboundHttpOptions::with_protocol_retry`，`Never` 下调用 `reqwest::retry::never()` 彻底关闭 HTTP/2 `REFUSED_STREAM` / `GOAWAY` 等协议级自动重发。
  - `HttpClient` 将 `protocol_retry` 纳入 `ClientPoolKey` 独立缓存连接池并提供 `HttpRequest::protocol_retry`。
  - `JsonRpcClient` 新增 `with_protocol_retry`，且 `with_direct_internal_transport()` 默认启用 `ProtocolRetryPolicy::Never`，其余默认调用方行为保持不变。

- **`HttpClient` 请求级定制、Multipart 上传、多维出站节流门控与目标级熔断器（`kxed-plugins`、`kxed`：`http-client`）**。
  - `HttpRequest` 新增 `redirect(RedirectPolicy)`（支持 `SameOrigin`/`None`/`Limited(usize)`，默认不变）、`proxy(url)` 与 `connect_timeout(Duration)`（按 `(proxy_url, connect_timeout, redirect, public_only)` 缓存连接池，非法 URL 或与 `only_public_targets` 组合一律 fail-closed 拒绝）、可重放内存 `multipart(MultipartForm)`（`MultipartPart`）以及 `with_circuit_breaker(Arc<TargetCircuitBreaker>, target_key)`。
  - 公开 `parse_retry_after` 与 `HttpClientError::retry_after`，新增 `HttpClientError::CircuitOpen`（`FailureClass::NotExecuted`，映射 503 `http_client_circuit_unavailable` 并透传 `Retry-After`）。
  - 新增进程内多维两阶段原子出站节流门控 `OutboundPacer`（`PacerConstraint::{MinInterval, TokenBucket, SlidingWindow}`、`PacerPriority` 前台预留份额、429 单调冷却、保守 `AimdConfig` 自适应降速恢复与 `calibrate_quota` 只收紧不抬高校准）与目标级熔断器 `TargetCircuitBreaker`（`CircuitBreakerConfig`、`CircuitState`、`CircuitPermit`）。

- **出站 TCP 长连多路复用客户端与出站 UDP 请求-响应客户端（`kxed::net`）**。
  - 新增 `TcpClient`、`TcpClientSession`、`TcpSessionWriter`、`TcpClientOptions`、`TcpReconnectPolicy`、`TcpFrameCorrelator`、`TcpSubmitOutcome`、`TcpLateResponse` 与 `TcpClientError`，支持自定义 `tokio_util::codec`、滑动窗口并发限流、响应超时后 `TcpLateResponse` 宽限回包、`NotSent` / `Unknown` 精确区分、指数退避重连及建连初始化/优雅退登钩子。
  - 新增 `UdpRpcClient`、`UdpRpcCodec`、`UdpRpcOptions` 与 `UdpRpcError`，提供按关联 ID 配对的多路复用收发、可配重发策略、单次发送模式及取消/超时 RAII 等待槽自动清理。

- **多端 RPC 与 Vite 插件扩展（`kxed`：`rpc-ts`、`vite`）**。`rpc-ts` 新增多目标传输、本地与混合路由及子应用受限通道；`vite-plugin` 新增多端配置、SSR Watch 与离线校验、热更包构建及发布前安全检查。

- **`rpc-ts` 的 `wsTransport` 新增握手超时、流首帧超时、订阅重连状态与 `dispose()` 零发送守卫（`kxed-plugins`、`kxed-runtime`：`rpc-ts`）**。
  - `WsOptions` 新增 `connectTimeoutMs`、`streamFirstFrameTimeoutMs` 与 `onSubscriptionState`（沿用既有 `onClose` 不重复加断连回调），导出 `WS_CONNECT_TIMEOUT`、`WS_FIRST_FRAME_TIMEOUT`、`WsSubscriptionState` 与 `WsSubscriptionStateEvent`。
  - 单个订阅首帧超时仅取消该路 `corr`、不关闭其他订阅共用的底层连接，所有上行帧统一经 `sendFrame` 守卫保证 `dispose()` 后发送计数为 0，`autoTransport` 在握手超时时亦可回落 HTTP。
  - 同步重打包 `crates/runtime/assets/procedure/client.js` 并刷新 `rpc-ts` Golden 与 `examples/web-spa/web/src/kxed-rpc.ts`。

- **`rpc-ts` 的 `wsTransport` 订阅新增首条数据总预算与无 `seq` 流显式策略（`kxed-plugins`、`kxed-runtime`：`rpc-ts`）**。
  - 新增单次从开始连接（握手前）到收到首条 `item` 数据的总预算（`WsOptions.streamFirstItemBudgetMs` 与 `CallOptions.firstItemBudgetMs`，超时码 `WS_FIRST_ITEM_TIMEOUT`），可与 `connectTimeoutMs` / `streamFirstFrameTimeoutMs` 同时生效。
  - 新增无 `seq` 流显式策略 `WsUnsequencedStreamPolicy`（`WsOptions.unsequencedStream` 与 `CallOptions.unsequenced`，覆盖 `onTimeout`、`onDone`、`onRecoverableError`、`isRecoverableError` 与 `maxResubscribeAttempts`，新增 `WS_STREAM_CLOSED`），单条订阅超时仅取消自身且绝不关闭共享连接或重发 mutation。
  - 同步重打包 `crates/runtime/assets/procedure/client.js` 并刷新 `rpc-ts` Golden 与 `examples/web-spa/web/src/kxed-rpc.ts`。

- **CORS 按路径前缀跳过（`kxed`：`security`）**。
  - `security.cors.exempt_path_prefixes`（默认 `[]`，最多 64 项，按段边界匹配）命中的请求不经过 CORS 层，响应不带 `Vary: Origin` 与 `Access-Control-Allow-*`，带内容哈希的静态目录不再被 CDN 按 `Origin` 分裂缓存。

#### 身份、清单、授权和审计

- **大规模多站点授权清单底座与 Cedar 策略模板作用域解耦（`kxed-plugins`、`kxed`：`auth::engine`、`auth::sync`、`auth::plugin`）**。
  - **流式清单注册、独立清单存储与确认闭环**：`MESH_METHOD_REGISTER_MANIFEST` 改为基于 `MeshStream` 的分块流式协议（`RegisterManifestOpen` + `wire.rs` 分片，上限 `MAX_MANIFEST_BYTES = 8 MiB`，解除 64 KiB 单帧限制），并在同一方法名上保留旧版单帧 `call` 兼容处理器（新 Hub 可无损接收旧 Spoke 5 字段角色模板并返回旧版回执，新 Spoke 遇旧 Hub 返回 `mesh_method_not_found` 时自动回落单帧兼容 RPC，回退仅覆盖清单注册。两端都支持流式 `pull_delta` 时才可分批切换清单协议）。
  - Hub 将 `AppAuthzManifest` 从 `kxed_auth_entities` 拆出独立存储于 `StoredManifest`（SQL 表 `kxed_auth_manifests` 在 MySQL / TiDB 使用 `MEDIUMTEXT`，Redis 独立 Hash，内存独立映射），不再混入 `export_delta` 快照广播。
  - `AppAuthzManifest::digest()` 计算 SHA-256 摘要，Hub 在 `RegisterManifestAck.manifest_digest` 回执确认并提供 `MESH_METHOD_MANIFEST_STATUS` 查询（`ManifestStatusRequest` / `ManifestStatusResponse`）。
  - Spoke 新增 `manifest_status()`（`SpokeManifestStatus`）、`query_hub_manifest_status_via_mesh()`、连续失败 `warn` 升级与可选 `[auth.sync] require_manifest_registered` 就绪门控（默认 `false`，显式开启后清单未注册完成前保持插件 `not_ready`）。
  - **职责模板与站点作用域解耦（Cedar Policy Template + Template-Linked Policies）**：`RoleTemplateManifest` 新增可选 `scope_type` 与 `policy_template`。
  - `EntityStore`、`StoreDelta` 与 `AuthzDeltaSnapshot` 在 Memory / SQL（`kxed_auth_policy_templates`、`kxed_auth_template_links`） / Redis 三大后端原生支持 `StoredPolicyTemplate`（含按 `app_slug` 多应用隔离）与 `StoredTemplateLink` 的增删、级联撤销与全量/增量同步。
  - `AppRoleManifestMaterializer` 自动物化声明的 Cedar 策略模板并记录角色作用域元数据。
  - `CedarAuthorizer` 新增模板与链接严格校验编译（`ValidationMode::Strict`）与 `reload_from_store()`，支持 TPE `plan_filter` 与内存目录批量授权自动折叠单主体多站点链接，撤单站链接走增量同步毫秒级生效。

- **内存目录批量授权与 `FilterPlan` 原生内存求值（`kxed-core`：`auth`；`kxed-plugins`：`auth::engine`；`kxed-livecell`：`Viewer`）**。
  - `FilterPlan` 新增 `compile()`（`CompiledFilter`）、`matches_with`、`matches_attrs`、`matches_resource`、`filter_resources`、`filter_resource_refs` 与 `eval_batch`，将 `In` 及连续同列 `Or(Eq)` 自动归并为 `HashSet` 实现 $O(N)$ 内存过滤，缺失未受 `has` 保护的属性按 Cedar 语义 fail-closed 判拒。
  - `Authorizer` 新增 `authorize_batch(&BatchAuthzRequest)`，`CedarAuthorizer` 覆写为单次加载主体闭包 + 自动从 Schema 推导内存属性映射 + 单次 TPE `FilterPlan` 内存求值（仅在资源侧含实体层级等 TPE 不可翻译残差时回退共享闭包的批量求值）。
  - `AuthHandle`（`ctx.auth()`）新增 `filter_resources`、`filter_resource_refs`、`authorize_batch`。
  - `Viewer` 新增 `authorize_batch`、`authorize_batch_with_mappings`、`filter_items`、`filter_resources` 与 `filter_resource_refs`。

- **Hub 换实例后 Spoke 清单自动幂等重注册（`kxed-plugins`：`auth::sync`、`auth::plugin`）**。
  - `RegisterManifestAck` 补充 `authority_id` 字段，`AuthSyncSpoke` 改为按 Hub 权威实例标识跟踪清单注册状态（新增 `is_manifest_registered`、`registered_authority_id`、`mark_manifest_registered`、`ensure_manifest_registered_via_mesh`），移除 `spawn_sync_reconcile` 中常驻 `true` 的 `registered` 局部变量。
  - 检测到 Hub `authority_id` 切换时自动使旧注册失效并并发幂等地向新 Hub 重注册清单、拉回新物化增量（周期对账、失效广播与业务侧 `sync_once_via_mesh` 均可触发恢复），解决换空 Hub 库不重启 Spoke 时 Hub 丢失角色与资源清单的问题。

- **OAuth 2.1 授权服务器、OIDC 身份提供方与受保护资源**（`auth-oauth-provider`）。注册 `OAuthProviderPlugin` 后通过 `oauth_provider.enabled` 启用。配置、协议端点与验证方法见[服务端手册](crates/plugins/docs/OAUTH-PROVIDER.md)。
  - 授权码流程要求 PKCE S256。支持刷新令牌轮换、重放检测、RFC 8628 设备码、用户信息、内省与撤销。资源端由 `OAuthResourceLayer`、`OAuthResourceVerifier` 和 `OAuthBearer` 验证访问令牌。
  - OIDC Discovery 和 JWKS 支持 RS256、ES256 和双 `kid` 轮换。`SigningKeyConfig` 可读取 PEM、秘密文件或 `private_key_pem_b64`。ID Token 包含适用的 `at_hash`、`nonce`、`sid`、`acr`、`amr`、`tid`。`AuthSessionInfo` 与 `LoginOptions` 记录实际认证方式。
  - 静态客户端可从 `StaticClientConfig.client_secret_env` 读取密钥。动态客户端支持 `Confidential`、`Public`、`Device`，用 `CreateClientInput`、`UpdateClientInput` 登记信息。`StoredClientSecret` 仅持久化密钥摘要，支持轮换宽限、提前吊销与 `last_used_at`。
  - `OAuthProviderService` 支持创建、修改、停用、删除和重载客户端，轮换或吊销单个密钥，撤销指定主体或全体的授权。停用会影响授权、同意、换码、用户信息、内省和资源端验签。界面可通过 `OAuthPageRenderer` 定制。
  - `FlySsoConfig::with_session_revoked_hook` 可联动单会话退出。参照[登出与撤销](crates/plugins/docs/OAUTH-PROVIDER.md#登出与撤销)区分本地退出、后端通知和跨节点重试。
  - 内置 `MemoryOAuthProviderStore`、`SqlOAuthProviderStore`（6 张标准审计列物理表、幂等增量列/索引演进与 SeaORM 迁移）与 `RedisOAuthProviderStore`（Cluster hash tag + CAS Lua 脚本），并附带最小可运行示例 `examples/oauth-provider`。

- **OAuth 身份存储多域 `scope`、外部事务协作与 `AppCtxAuth::oauth_store()`（`kxed-plugins`：`auth-oauth`）**。
  - `OAuthIdentityStore` 新增带默认实现的 `find_by_external_in_scope` / `list_by_subject_in_scope` / `link_in_scope` / `unlink_in_scope`，`SqlOAuthIdentityStore` 与 `MemoryOAuthIdentityStore` 支持 `.with_scope(...)` / `.scoped(...)`（默认 `""` 保持单域兼容）。
  - SQL 表新增 `scope VARCHAR(128) NOT NULL DEFAULT ''` 列与唯一索引 `(scope, provider, external_sub)`、索引 `(scope, subject)`，支持存量旧表自动升级与幂等 SeaORM 迁移。
  - `SqlOAuthIdentityStore` 新增接受外部 `&impl ConnectionTrait` 的 `link_in_tx` / `unlink_in_tx`（及 `*_with_scope` 与事务内只读查询）。
  - `AppCtxAuth` 新增 `oauth_store()` 便捷入口。

- **OAuth 补全 Apple / Facebook 预设与 Telegram Mini App `initData` 验签（`kxed-plugins`：`auth-oauth`）**。
  - 新增 `OAuthProviderConfig::apple` 与 `AppleClientSecretConfig`（支持从 `.p8` P-256 私钥自动签发 ES256 `client_secret` JWT，兼容省略公钥的 Apple PKCS#8 v1）、`generate_apple_client_secret` / `parse_apple_form_post_user`。
  - `OidcClaims` 兼容字符串 `"true"` 形式的 `email_verified` 并新增 `is_private_email()`。
  - 新增 `OAuthProviderConfig::facebook`（兼容 Graph API `/me` 嵌套 `picture.data.url` 与 Facebook Limited Login OIDC）。
  - 新增 Telegram Mini App `initData`（`HMAC-SHA256("WebAppData", bot_token)`）验签函数 `verify_telegram_mini_app_init_data` 与 `verify_telegram_mini_app_data`。

- **OAuth 按次回调校验与内置防重放状态存储（`kxed-plugins`：`auth-oauth`）**。
  - `OAuthAuthorizationOptions` 新增 `redirect_uri`（`.with_redirect_uri(...)`），`OAuthProviderConfig` 新增 `allowed_redirect_origins` / `allowed_redirect_paths` 白名单，回调 URI 严格拒绝 `userinfo`、`query`、`fragment` 与路径遍历。
  - `OAuthClient` 新增 `validate_redirect_uri` 与 `exchange_code_with_redirect_uri`（保留 4 参数 `exchange_code` 兼容）。
  - 新增基于 `Cache` 的 `CacheOAuthStateStore`（`OAuthStateStore` / `OAuthStoredState`），以 `insert_with_ttl` + 原子 `compare_and_swap` 置 `USED` 墓碑防并发重放并透传可选 JSON 业务上下文。

- **无状态 SSO 测试**。
  - 启用 `testing` 和 `livecell-fly` 后，`TestApp::acting_as_sso(&claims)` 可按用户、租户和成员角色签发测试 Cookie。
  - 应用照常验签并检查吊销状态。启用 Mesh 且没有 Hub 时，测试环境须把 `fly.accounts.sso.revocation.mode` 设为 `off`。

- **SSO 租户成员角色**。新增 `Viewer::roles()` 和 `Viewer::with_roles`。无状态子站的页面、POST、上传、导出和 `RequestViewer` 可读取总台签发的当前租户成员角色（最多一个）。应用岗位需另查授权数据。有状态会话的 `roles()` 返回 `None`。

- **审计日志闭环与 `Viewer` 岗位元信息（`kxed-livecell`、`kxed-plugins`、`kxed`）**。
  - `seaorm::audit` 新增 `record_with_subject` / `record_with_subject_to` 写入 `subject_id`（保留 `record` / `record_with` 兼容）。
  - `AuditLogQuery` 新增 `exclude_subjects`、`request_id` 与跨方言（SQLite/MySQL/TiDB/PostgreSQL）JSON 下推过滤 `payload_filters`（`AuditPayloadFilter`）。
  - `AuditLogPresenter` 新增 `with_actor_resolver`（支持 `stateless_spoke` 模式按页批量解析操作者姓名并保留原始 tooltip）、`action_label_for` / `action_labels_for` / `with_action_label_resolver` / `action_display_for`（按 `(entity, action)` 解析动作文案），以及 `with_extra_column`（`AuditLogExtraColumn` / `AuditExtraColumnKind` 从 `changes` 抽文本或徽章列）。
  - `AuditLogResource` 新增 `with_presenter` 与 `request_id` 筛选（补 `zh-CN`/`en`/`hi` 三语文案）。
  - `Viewer` 新增 `app_roles` / `with_app_roles` 与 `groups` / `with_groups`，Livecell 全部异步请求入口自动从 `EntityStore` 展开 `AppRole`/`Role` 与经 `Group` 继承的岗位（过滤过期边），无 `EntityStore` 时回退解析 `claims.roles` 中的 `AppRole`。
  - 新增执行闸门提交拒绝钩子 `SubmitRejection`、`SubmitRejectionKind`（`Denied` / `Validation` / `VersionConflict`）、`SubmitRejectionHook`、`ResourceContract::on_submit_rejected` 与 `register_submit_rejection_hook`，覆盖权限闸门、表单声明式校验拦截与编辑页版本冲突，渲染期权限预检绝不触发。

- **Fly 审计操作者类型配置与按页批量鉴权（`kxed-livecell`、`kxed-plugins`：`livecell-fly`）**。
  - `FlyRecordAudit` 新增 `with_actor_type`、`with_actor_type_resolver`、`actor_type` 与 `actor`（默认仍沿用 `viewer.guard()`）。
  - `FlyAccountPlugin`、`FlyDatabaseAccountPlugin`、`FlyStatelessSpokePlugin` 与 `FlyAccounts` 新增 `with_audit_actor_type`（及 `FlyAccounts::audit_actor_type` / `record_audit`），同步驱动 `LivecellPlugin` 注入的 `FlyRecordAudit` 与内置 `kind = "denied"` 越权拒绝审计行使用统一操作者类型。
  - `ResourceContract` 新增带默认实现的 `authorize_batch(&self, viewer, ids)`，导出管线与列表页翻页均按页调用 `authorize_batch` 并执行返回长度 fail-closed 校验，消除导出万行数据的逐行 N+1 鉴权查询。

- **Fly 越权提交写入操作日志（`kxed-livecell`：`fly`，`kxed-plugins`：`livecell-fly-seaorm`）**。
  - 资源的删除、保存、新建、行内编辑、恢复、转移和自定义动作在提交时被授权拒绝，或直接打开无权查看的记录页时，写一行 `kind = denied`，记下资源、操作、记录标识、租户和真实操作者。
  - 渲染时的权限探测、表单校验失败和版本冲突不记。同一操作者对同一资源同一操作 60 秒内只写一行，其余次数记在下一行的 `suppressed`。
  - 操作审计日志页新增该类型。详见 [越权提交留痕](crates/livecell/docs/FLY.md#越权提交留痕)。

- **审计日志筛选**。Fly 支持按 `subject_id` 精确匹配和按 `created_at` 日期范围过滤。日期按查看者时区换算为 UTC 半开区间。
  - `AuditLogFilter` 增加 `subject_id`、`created_from`、`created_to`。时间字段为 RFC 3339 UTC 字符串。`AuditLogQuery` 增加后两个字段，类型为 `Option<DateTimeUtc>`。
  - 初始化时补齐新字段或使用 `..Default::default()`。自定义 `AuditLogSource` 和 `AuditLogStore` 需要应用新筛选条件。

#### 事件、投递与后台调度

- **任务索引归属**。启动时逐对核对表名和索引名，避免误把定时任务表的索引算到任务记录表上。补建或报告重名时，保留原表的索引。

- **TiDB 并发补建任务索引**。多个实例同时启动，遇到另一个实例正在建索引时，等目标表上的索引可见再校验。若并发 DDL 改变了表结构，先查目录，仍缺失时再试。

- **双进程作业示例可按默认命令启动**。[集群示例](examples/procedure-cluster/README.md)现在直接启用 `task-sqlite`，单独构建时也能用 SQLite 共享任务记录。

- **DomainEvents 只读历史对账查询 API、在线历史索引迁移与重试退避覆写（`kxed-plugins`、`kxed`：`domain-events`）**。
  - 新增 `HistoryCursor`、`OutboxHistoryQuery`、`OutboxHistoryPage`、`MAX_HISTORY_QUERY_LIMIT` 与 `DomainEvents::query_history` / `DomainEventStore::query_outbox_history`，支持按 `event_name`、状态集合、`include_dead_letter`、`[from_occurred_at_ms, to_occurred_at_ms)` 半开时间窗口、`entity_key_prefixes`（自动转义通配符防误匹配）及 `(occurred_at_ms, id)` 游标只读分页拉取历史事件。
  - 新增在线增量索引迁移 `m20261216_000001_kxed_domain_events_history_index`（自定义表名为 `m20261216_000001_<outbox>_history_index`），为存量 Outbox 表幂等补齐 `(status, event_name, occurred_at_ms, id)` 与 `(event_name, occurred_at_ms, id)` 索引（TiDB 原生在线加索引不锁表）。
  - `DomainEventsPlugin` 新增 `with_max_attempts`、`with_backoff`、`with_max_backoff`、`with_retry_policy`（仅覆写重试参数不覆盖 TOML 其他配置）。
  - `DomainEvents` 新增 `max_attempts()` 与 `config()` 只读读取，并补充 `max_backoff > 0` 与 `base_backoff <= max_backoff` 配置校验。

- **DomainEvents 订阅回调支持 `AppCtx` 注入与 SeaORM 迁移诊断/共用元表过滤（`kxed-plugins`、`kxed`：`domain-events`、`seaorm-migration`）**。
  - **DomainEvents `AppCtx` 注入**：`DomainEventsPlugin` 与 `SubscriptionRegistry` 新增 `with_subscribe_ctx` / `with_subscribe_versioned_ctx`（及 `domain-events-sql` 下的 `with_subscribe_in_tx_ctx` / `with_subscribe_versioned_in_tx_ctx`），`DomainEventDispatcher` 新增 `.with_app_ctx(AppCtx)` 并由插件启动时自动绑定，业务订阅回调可直接从 `AppCtx` 读取数据库连接或其他插件状态，无需手写 `OnceLock` 桥接。
  - **SeaORM 迁移错误诊断与共用元表插件过滤**：迁移失败日志（`CombinedMigrator`、`SerializedMigration::apply`、`migrate` 命令与启动迁移）保留具体迁移名、方向与脱敏后的 `SqlxError::Database` 原始错误码与消息（避免 TiDB 仅显示 `HY000` 并脱敏 URL 凭据）。
  - `SeaOrmPlugin` 托管已注册插件迁移名集合并新增 `SeaOrmMigrations::{plugin_migration_names, pending, app_status}` 及 `load_app_migration_models`、`app_pending_migrations`、`registered_plugin_migrations`、`is_registered_plugin_migration`，使共用迁移元表的业务 `Migrator` 与 `without_plugin_migrations()` 自动忽略带自定义前缀的官方插件迁移。

- **`Outbox` 跨进程唤醒与受管 Worker 模板、`Webhook` 分道保序/动态密钥/实时授权与通用 `Uncertain` 终态（`kxed-plugins`、`kxed`：`outbox`、`webhook`、`notify`）**。
  - `outbox` 新增跨进程 Redis Pub/Sub 唤醒器 `RedisWakeupBus` / `RedisWakeupSubscriber`（`redis` feature，独立克隆连接、断线自动重订阅补扫、故障自动降级轮询）与受管周期/唤醒循环模板 `run_managed_worker_loop` / `ManagedWorkerConfig`（自动接入 `PluginStopToken` 与 `BackgroundDrain` 预排空暂停/恢复及 `in_flight` 追踪）。
  - 将不可盲目重试的 `Uncertain` 终态上提为通用原语：`outbox` 新增 `DeliveryDisposition` 与 `format_uncertain_reason`，`notify::ChannelOutcome` 新增 `Uncertain`，`webhook::WebhookTransportError` 新增 `uncertain(...)`。
  - 三者遇 `Uncertain` 一律严禁自动重试、直接转人工核对死信。
  - `webhook` 支持按 `partition_key` 分道保序并发（前驱重试/暂缓时阻塞本道后续并经 `WebhookOutboxStore::release_claimed` 归还租约，异道照常并发；SQL 自动兼容补列 `partition_key`）、动态签名解析 `WebhookSignerResolver` 与投递前实时授权检查 `WebhookDeliveryAuthorizer`（`WebhookAuthDecision::{Allow, Revoked, Defer}`）。

- **入站 Webhook 验签/去重原语与 `JsonRpcPlugin` 灵活模式（`kxed-plugins`、`kxed`：`webhook`、`rpc-jsonrpc`）**。
  - `webhook::inbound` 新增入站验签与幂等去重原语：`InboundAuthMode::{SecretHeader, Hmac}`、`InboundWebhookCredential`（支持 `allowed_hosts` 白名单与 `Debug` 脱敏）、`InboundWebhookSecretResolver`、`InboundWebhookVerifier`、`verify_inbound_webhook` / `verify_inbound_webhook_at`、`is_constant_time_eq`、`InboundWebhookError`、`InboundDedupeStore`、`MemoryInboundDedupeStore`，以及 `webhook-sql` 下的 `SqlInboundDedupeStore`、`claim_inbound_dedupe_in_tx` 与 `inbound_dedupe_migrations`。
  - `JsonRpcPlugin` 新增灵活模式开关与钩子：`with_batch_enabled`、`with_notifications_enabled`、`with_require_object_params`、`with_authenticator`（`JsonRpcAuthenticator` / `JsonRpcCaller` / `JsonRpcAuthFailure::{HttpResponse, RpcError}`）、`with_dispatcher`（`JsonRpcDispatcher` / `JsonRpcCallCtx` / `JsonRpcDispatchResult`）与 `with_method_handler`，默认行为保持不变。

- **`BatchIngest` 本地 `DiskSpool` 后端、`BatchOutcome::Partial` 按条回执与 Live/Backfill 双速切换（`kxed-plugins`、`kxed`：`batch-ingest`）**。
  - 新增 `BatchOutcome::{AllAccepted, Partial}` 与 `BatchItemOutcome::{Accepted, Retryable, Rejected}`，并在 `BatchSink` 新增默认方法 `flush_with_outcome`（不破坏既有 `BatchSink::flush` 实现）。
  - `FlushEngine` 支持按条确认已成功条目、仅重试可重试条目并将拒收条目送入死信。
  - 新增 `BatchIngestBackendKind::DiskSpool`、`DiskSpoolPipeline`、`DiskSpoolOptions`、`DiskSpoolMode::{Jsonl, Sqlite}`、`DiskSpoolRecord`、`DiskSpoolMetricsSnapshot`、`BatchDeliveryMode::{Live, Backfill}`、`JsonlDiskSpool`、`JsonlRecoveryReport` 与（`seaorm-sqlite` 下）`SqliteDiskSpool`，支持 5ms group-commit fsync、段文件轮换与销账清理、重启恢复跳过损坏行及按积压水位自动切换 Live/Backfill 投递速率。

- **磁盘缓冲支持 JSONL 和 SQLite WAL**。按[批量写入说明](crates/plugins/docs/BATCH-INGEST.md)给管道提供持久目录与编解码器。磁盘追加不受内存水位或请求截止时间约束，重试时下游仍要去重。

- **分布式固定槽位公平分片租约池（`kxed-plugins`、`kxed`：`redis`）**。
  - 在 `kxed::plugins::redis` 新增 `SlotLeasePool`、`SlotLeaseOptions`、`SlotLease`、`SlotLeaseReleaseReason`、`SlotPoolHeartbeat`、`SlotLeaseError`、`SlotLeaseStore`、`SlotLeaseFuture`、`MemorySlotLeaseStore` 与 `RedisSlotLeaseStore`。
  - 支持固定 `0..slot_count` 槽位 `ceil(N / alive)` 公平上限、单调递增 `epoch` 护栏、本地 `local_deadline < lease_duration` 提前主动断连防双活、超额仅让出最高槽位重平衡及死节点互斥接管。

- **缓存提供互斥与冷却去重**。用 [`Cache::try_lock` 和 `run_exclusive`](crates/plugins/docs/CACHE.md)在锁有效期内限制并发。若只需暂时抑制重复触发，用 `CooldownDeduper` 或 `Cache::try_cooldown`。作用范围取决于 Local、Redis 或 SQL 后端。

- **Cron `.heartbeat()` 完整化与受管结构化周期心跳（`kxed-core`、`kxed-runtime`、`kxed`）**。
  - Cron `.heartbeat(slug)` 成功终态日志自动附带 `service` 字段（取 `AppConfig::effective_slug`，未配置时回退 `"kxed"`）。
  - `TaskCtx` 新增 `suppress_heartbeat()` / `is_heartbeat_suppressed()`，允许批处理任务在部分失败但返回 `Ok` 时抑制本次心跳输出（每次重试 attempt 自动重置）。
  - `kxed::plugin`（`kxed_core::plugin`）新增结构化心跳原语 `emit_heartbeat`、`emit_app_heartbeat`、`resolve_heartbeat_service`、`HEARTBEAT_LOG_TARGET` 与受管周期循环 `HeartbeatLoop` / `HeartbeatOutcome::{Healthy, Suppress}`，自动绑定 `PluginStopToken` 停机与 `BackgroundDrain` 预排空暂停/恢复及 `in_flight` 计数。

- **`Notify::Sms` 协议无关多通道路由、故障切换与可选回执解析（`kxed-plugins`、`kxed`：`notify`）**。
  - 新增 `SmsRouter`、`SmsAttemptTrace` 与 `SmsDispatchResult`：按 `(region, scene)` -> `(region, "*")` -> `("*", scene)` -> `default_route` 四级优先级选路，支持 `send_routed`/`send_via` 自动故障切换与尝试轨迹记录。
  - 仅在 `Rejected` 或通道未注册时切备，遇 `Accepted` 与 `Uncertain` 立即短路止损。
  - 同时为 `SmsRouter` 实现 `SmsProvider`，可直接接入 `SmsChannel::new(router)` Outbox 投递。
  - 新增可选回执扩展契约 `SmsReceiptResolver`、`SmsCapabilities`、`SmsDeliveryStatus`、`SmsReportOutcome`、`SmsDeliveryReport`、`SmsDeliveryReceipt` 与 `SmsReportFuture`，支持通过 `SmsRouter` 统一查询通道能力、主动查单（`query_report`）与解析推送回执（`parse_receipts`）。

- **通用厂商无关 SMS 底座与 Outbox 桥接（`kxed-plugins`、`kxed`：`notify`）**。
  - 新增 `SmsProvider` trait（`SmsSendFuture`、`SmsMessage`、三态 `SmsOutcome::{Accepted, Rejected, Uncertain}`、`SmsReceipt` 与 `SmsError`）与 `SmsChannel<P>` 桥接层：同步 OTP 场景直调 `SmsProvider::send` / `SmsChannel::send`，异步通知经 `SmsChannel<P>` 接入 `NotifyPlugin` Outbox（自动注入 `notify-<outbox_id>` 幂等键）。
  - `SmsOutcome::Uncertain` 与 `SmsError::Uncertain` 固定按 `FailureClass::Settled` 移入死信并支持 `on_uncertain` 回调，严禁触发 Retry 导致重复发短信。

- **通知延迟投递、批量写入、退避抖动、可靠性修复与 Fly 通知运维面板（`kxed-plugins`、`kxed-livecell`、`kxed`：`notify`、`outbox`、`livecell-fly`）**。
  - **延迟与批量投递**：`Notify` 新增 `.deliver_at(DateTimeUtc)` / `.delay(Duration)`（零 schema 变更直接写入 outbox `lease_until`）。
  - 新增 `AppCtxNotify::notify_many` / `NotifyStore::notify_many`（`NotifyMany`）支持分块 multi-row INSERT 原子批量落库。
  - **可靠性与上下文修复**：`BackoffSchedule` 新增 `.with_jitter(JitterMode)` 与确定性采样方法。
  - 修复 `Settle` 按 `(退避分组, 错误原因)` 分组写入，不再覆盖同组其他行的 `last_error`。
  - `WebPushChannel` 与 `FcmChannel` 新增 `on_invalid_subscription_with_delivery` / `on_invalid_token_with_delivery` 传入 `ChannelDelivery`（保留旧回调兼容）。
  - `NotifyStore::migrations_for(tables)` 对非默认表前缀派生唯一迁移名避免同库冲突。
  - 清理已不存在的 `notify recipient update` 文案。
  - **Fly 通知运维面板**：新增 `NotifyAdmin`、`StoreNotifyAdmin`、`NotifyChannelsResource`、`NotifyDeadLettersResource` 与自动装配的 `FlyNotifyAdminPlugin`，补齐 `zh-CN`/`en`/`hi` 三语 `fly-notify-*` 文案，支持积压统计、死信分页筛选、单条/按通道/批量重放与清理。

- **通知推送底座增强：Declarative Web Push（8030）、FCM 多目标与动态凭据路由（`kxed-plugins`、`kxed`：`notify-webpush`、`notify-fcm`）**。
  - **Web Push**：`WebPushMessage` 新增可选 `content_type`（默认 `application/octet-stream`）、`credential_key` 与 `.declarative(DeclarativeWebPushNotification)` 构造器（自动设置 `Content-Type: application/notification+json` 并输出 `{"web_push": 8030, "notification": ...}`）。
  - 新增面向 Service Worker 的 `WebPushNotification` / `WebPushNotificationAction` 构建器。
  - **FCM**：目标抽象为 `FcmTarget::{Token, Topic, Condition}`（保持既有 `{"token": "..."}` JSON 扁平反序列化兼容），`FcmMessage` 新增 `to_topic`/`to_condition`/`with_target`、`image`、`fcm_options`/`analytics_label`、`validate_only` 与 `credential_key`。
  - **同步发送与动态凭据**：`WebPushChannel` 与 `FcmChannel` 公开 `send(&ctx, message)` 同步单发原语，并新增 `WebPushCredentialResolver` / `FcmCredentialResolver` 与按 key 缓存且支持密钥热轮换的凭据/OAuth2 令牌池（缺省沿用静态默认凭据）。

- **业务状态机的多步骤流程（`kxed-plugins`、`kxed`：`state-machine`）**。在现有状态机存储与 CAS 上新增 `Flow`，用于发布、迁移等分步骤任务。
  - `FlowDefinition::builder` 声明有序步骤与 `StepEffect`（`ReadOnly`、`Idempotent`、`ExternalWrite`），`fan_out` 按发现的目标展开独立子步骤；`StateMachineHandle::flow` 绑定任意存储适配器。
  - `Flow::run` 以租约保证同一运行只有一个执行者，冲突返回 `FlowError::Busy`；只读与幂等步骤在本轮额度内自动重试，`ExternalWrite` 失败停在该步骤等待人工 `resume`，前面成功的步骤不重做；`cancel` 可立即取消或请求在当前步骤结束后停止。
  - 步骤状态、输入输出摘要、错误和时间随运行一起落库，重启后可查可续；执行者租约过期后新执行者接管，停在写操作的步骤标为结果未知等待确认。`FlowError` 映射到 `AppErr`（`flow_*`）。
  - 手册见[状态机](crates/plugins/docs/STATE-MACHINE.md#多步骤流程)，可运行示例见 [release-flow](crates/kxed/examples/release-flow/main.rs)。

#### 站点、渲染与离线访问

- **按主机名挂载站点产物（`kxed-plugins`、`kxed`：`site-mount`）**。
  - 新增 `SiteMountPlugin`、`SiteMountRegistry`、`SiteMountArtifact`、`SiteMountHtmlHook`、`SiteMountHtmlRequest`、`SiteMountConfig` 与 `AppCtxSiteMount`：运行期按主机名映射对象存储里的 `<prefix>/<version>` 站点，按 `release.json` 的 sha256 校验并按需缓存到本机磁盘。
  - 支持目录首页、`404.html`、`HEAD`、单段 `Range`（206/416）、`If-None-Match` 304、资源长缓存与 HTML `no-cache`、HTML 占位钩子、未登记主机的兜底主机，以及拒绝路径穿越。见[站点挂载](crates/plugins/docs/SITE-MOUNT.md)与[可运行示例](crates/kxed/examples/site-mount/README.md)。

- **多域名同进程根路径后台支持：按 Host 认证策略隔离、未登录/无权限分流、Livecell 多 Host 回退与登录页静态路径自动匿名登记（`kxed-web-site`、`kxed-plugins`、`kxed`）**。
  - 新增 `SiteAuthPolicy::{Default, Required, Anonymous, Passthrough}`、`SitePolicy::with_auth` 与 `Router::host_site_policy` / `hosts_site_policy`：`AuthLayer` 按前置 `SitePolicy::auth` 决定各域名与路径组的认证策略，支持公开域匿名或凭据透传、后台域强制要求登录并隔绝其他域名 `.public()` 路由（如 `GET /{code}`）的串扰，单站点默认行为保持不变。
  - `FlyAccountPlugin` 重定向中间件区分未登录与已登录无权限：浏览器 HTML GET 未携带登录态时 303 重定向至 `/account/login?return_to=...`（不附多余清 Cookie 头），已登录且会话有效但无权限仍返回 `403 Forbidden`，`SiteAuthPolicy::Passthrough` 站点与 AJAX/JSON/API 请求不被劫持。
  - `sign_in_again` 在失效 Cookie 或未登录跳转时仅接受当前站点的同 Host 相对路径（跨站 SSO 下按受信任 `Host` 与 `RequestScheme` 展开，跨站绝对 URL 或不可信 Host 一律回落到 `/`）。
  - `LivecellPlugin` 新增 `with_hosts(...)` 并支持重复调用 `with_host(...)` 绑定多个后台域名（如生产域与 `127.0.0.1`/`localhost`）。
  - 命中后台域名时未匹配 Livecell 的路径（`/admin*` 301、`/api/*` 与应用自有路由）回退主路由，并保留 `GET {endpoint}` 的 WebSocket/能力发现路由；非后台域名仍与 Livecell 隔离。
  - `LivecellPlugin::build` 自动向 `AnonymousPaths` 登记 `{endpoint}/assets`、`{endpoint}/style.css`、`{endpoint}/runtime.js`、`{endpoint}/favicon.svg`、`{endpoint}/locale` 以及方法限定的 `GET {endpoint}`（WS 升级与能力发现）和 `GET {endpoint}/stream`（SSE 探针与流，经 `AnonymousPaths::register_method_exact` 登记，与 `check_config` 一致），保证 `default_policy = required` 且无手写匿名规则时登录页与 `ingress doctor` 均可通过。
  - `POST {endpoint}`、`POST {endpoint}/stream/rebind` 与 `POST {endpoint}/upload` 仍要求认证。

- **`i18n` 路由前缀级独立多语言策略与路径语言辅助原语（`kxed-plugins`、`kxed`：`i18n`）**。
  - 新增 `RouteLocaleRule`、`I18nPlugin::with_route_locale_policy` / `with_route_locale_rule` 与 `LanguageSetup::with_route_locale_rules` / `match_route_locale`，按最长路径前缀为前后台等路由组独立配置 `SiteLocalePolicy`、协商模式、Cookie 名与 `/{locale}/...` 路径语言提取，并与请求级 `SitePolicy` 覆盖层合并。
  - 新增 `extract_path_locale` 与 `build_locale_prefix_redirect`，支持从路径首段提取受支持语言并构造附带 `Vary: Accept-Language, Cookie` 的 `302 Found` 语言前缀跳转响应。

- **`web_ssr` Debug 栈自适应执行与匿名页 `Cache-Control` 配置化（`kxed-plugins`、`kxed`：`web-ssr`）**。
  - 新增 `DEFAULT_DEBUG_STACK_LIMIT_BYTES`（1.5 MiB）与内部 8 MiB 专用栈线程单线程 Tokio 运行时：在 debug 构建（未显式覆盖 `max_stack_bytes`）或栈上限大于 1 MiB 时，自动提升栈限额并将 QuickJS 建池、编译、渲染与回收全部投递到大栈线程执行，同时保持 `WebSsrConfig::defaults()` 的 `max_stack_bytes` 为 512 KiB。
  - 新增 `WebSsrConfig::anonymous_cache_control` / `with_anonymous_cache_control`、`WebSsrPlugin::with_anonymous_cache_control` 与 `apply_cache_and_vary_headers_with_default`，在未鉴权、未写 `Set-Cookie` 且页面未显式设置 `Cache-Control` 时写入配置的匿名页默认缓存头。
  - 已鉴权、下发 Cookie 与重定向响应仍强制 `private, no-store`。

- **`client_meta` 新增 CDN 边缘地理头优先回退与 `DeviceTrafficClass` 流量细分（`kxed-plugins`、`kxed`：`client-meta`）**。
  - `client-meta-ip` 新增 `EdgeGeoOrigin::{Cloudflare, CloudFront}`、`parse_edge_geo_headers`、`resolve_ip_info_with_edge_headers`、`IpInfo::merge_fallback` 与 `AppCtxIp::ip_info_with_edge_headers`，优先采信受信任 Cloudflare/CloudFront 边缘头并按缺失字段自动回退 MMDB（自动忽略 `XX`/`T1` 占位符，默认 `IpInfo` 提取器零破坏）。
  - `client-meta-device` 新增 `DeviceTrafficClass::{Human, AdCrawler, Preview, Prefetch, Bot}`、`classify_traffic` 与 `classify_traffic_headers`，统一识别广告审核爬虫、社媒链接预览与浏览器预取流量。

- **内嵌 Web 服务端渲染（`kxed`：`web-ssr`）**。
  - 新增 `WebSsrPlugin`、`SsrContributor`、`SsrDocumentHook`、`SsrCookiePolicy` 与 `web-ssr check` 离线冒烟校验，在进程内提供白名单模块沙箱与并发、超时及内存限流。
  - 并通过 `third_party/rquickjs-sys` 符号前缀隔离与 `nsh-ssr` 共存。

- **`web-ssr check` 可带首屏数据与栈上限（`kxed-plugins`：`web-ssr`）**。
  - `--request <json>` 读入 JSON 文件里的 `url` 与 `context.plugins`，替换冒烟请求的默认 url 和空 plugins，依赖首屏数据的真实产物也能自检。
  - `--stack-limit <bytes>` 覆盖冒烟栈上限（debug 构建默认 1 MiB），对应 serve 的 `with_runtime_bounds`。
  - 两个都不传时行为不变。`smoke_check_ssr_bundle` 与 `verify_ssr_bundle_file` 新增 `SmokeOptions` 参数，原调用改为传 `SmokeOptions::default()`。

- **Web SSR 记录无人处理的 Promise rejection（`kxed-plugins`：`web-ssr`）**。渲染结束时仍没人处理的 rejection 写一条 `warn`（target `kxed::web_ssr`，带 `request_id`、`error`、`stack`），渲染结果不变；先被拒、之后才挂上处理器的不记。

- **`@kxed/vite-plugin` 构建期 PWA 预缓存清单生成与 SW 注入（`kxed-plugins`：`vite`）**。
  - Web 生产构建启用 `pwa.enabled` 时默认扫描构建产物生成 `precache-manifest.json`（含内容哈希 `version` 与 `entries`），并向自定义 `sw.js` 替换占位符或幂等前置注入 `self.__KXED_PRECACHE_MANIFEST`。
  - 支持通过 `pwa.precache` 定制 `manifestFile`、`injectSw`、`injectionPoint` 与 `exclude`，原生壳目标自动跳过。

- **PWA Manifest 完整字段与 `@kxed/solid` PWA 三件套 Hook（`kxed-web-site`、`@kxed/solid`）**。
  - `WebManifest` 补齐 `id`、`description`、`orientation`、`categories`、`shortcuts`（`ManifestShortcut`）、`screenshots`（`ManifestScreenshot`）、`prefer_related_applications`、`related_applications`（`ManifestRelatedApplication`），并默认下发 `Cache-Control: no-cache`。
  - `@kxed/solid`：`useAppUpdate` 自动监听 Service Worker 的 `updatefound` 与 `installing.statechange`（进入 `installed` 且存在 `controller` 时自动置 `sw-waiting`）并支持切前台与定时触发 `reg.update()`。
  - `UpdateBanner` 补齐 `downloading`、`error`、`storeUrl` 与 `messages` i18n 文案注入。
  - `PlatformInfo` 与 `PlatformAdapter` 补齐 `os`、`displayMode`（含 `minimal-ui`、`window-controls-overlay`、TWA）及动态 `matchMedia` 监听。
  - 新增 `usePwaInstall()` 与 `useWebPush(vapidPublicKey)`（输出扁平 `{ endpoint, p256dh, auth }` 对齐后端 `WebPushSubscription`）。

- **PWA 静态资产 CORS 豁免、`ETag`/304、动态 `RequestOrigin`、未渲染路由钩子与自动 CSP Nonce（`kxed-plugins`：`security`、`web-ssr`）**。
  - `security.cors.exempt_paths` 支持精确单文件绕过 CORS（不注入 `Vary: Origin`）。
  - 注册 `WebSsrPlugin` 时自动向 `SecurityPlugin` 声明静态子目录与 `/sw.js`、`/manifest.webmanifest` 等根静态文件豁免，根治 PWA 断网冷启动因 `Vary: Origin` 导致的缓存失效。
  - `web_ssr` 静态文件服务补齐强 `ETag` 与 `If-None-Match` 304 协商，并收紧内容哈希识别规则，避免将 `/assets/icon-192.png` 等普通连字符资源误标为 `immutable`。
  - `WebSsrPlugin` 优先从请求 `RequestOrigin` 解析动态 origin（保留配置 `origin` 作兜底），同步用于渲染上下文与同源重定向校验。
  - 新增 `SsrDocumentHook::apply_to_unrendered` 与 `WebSsrPlugin::with_unrendered_document_hook` 支持在 `unrendered_routes` 及降级壳页执行钩子。
  - 新增 `web_ssr.csp_nonce_header` / `web_ssr.csp_policy`（及 `.with_csp_nonce_header` / `.with_csp_policy`）自动将每请求 `csp_nonce` 注入 HTTP `Content-Security-Policy` 响应头并自动继承 `SecurityPlugin` 生效策略。

- **SPA 导航**。
  - 开启 `static_files.spa.navigation_accept_any` 或 `spas[].navigation_accept_any` 后，站点根和无扩展名路径的 GET、HEAD 请求可在缺少 `Accept` 或含 `*/*` 时回退到首页。
  - 默认关闭。带扩展名的路径仍要求 `text/html`，`api_prefixes` 下仍返回 404。

- **Livecell 手册补充浏览器扩展点（`kxed-livecell`）**。[LIVECELL](crates/livecell/docs/LIVECELL.md#浏览器扩展点多协议客户端与视图补丁连接) 说明 `window.Kxed.clients`（HTTP、SSE、WebSocket、WebTransport 客户端与组合入口）和 `window.Kxed.viewPatcher` 的用法与限制。

#### 原生宿主、资源分发和小游戏

- **跨端客户端底座与前端运行时（`clients/`）**。
  - 新增 `clients/core`、`clients/tauri`、`clients/webview`（含 Android `KxedSubAppOrigin` 与 iOS `WKURLSchemeHandler` 跨 Origin 隔离）、`clients/capacitor`、`clients/solid`（`@kxed/solid`）、`clients/game`（含 `RendererBackendKind` 三级渲染降级）与 `cargo xtask clients check` 门禁。

- **客户端按宿主分别接入**。[共享内核](clients/core/README.md)负责凭据、资源和更新状态。[Tauri](clients/tauri/README.md)、[WebView](clients/webview/README.md)和 [Capacitor](clients/capacitor/README.md)分别处理平台调用。Solid 的默认更新命令与 Tauri 当前命令名不同，使用 [`NativeUpdaterBridge`](clients/solid/README.md)显式接入。

- **通用客户端分发与 NSH 重构（`kxed`：`delivery`、`delivery-sql`、`nsh`）**。
  - 新增 `DeliveryPlugin`、`DeliveryHandle` 与 `/_delivery` 分发路由，统一热更清单、基座版本、扩展资源包与吊销列表。
  - `NshPlugin` 底层委托至 `DeliveryHandle` 并移除旧 `nsh/rpc.rs` 与 `nsh/crypto.rs`。

- **`delivery` 新增 Sparkle `appcast-mac.xml` 投影与确定性百分比灰度分桶（`kxed-plugins`、`kxed`：`delivery`）**。
  - 新增 `SparkleAppcastOptions`、`DeliveryManifest::to_sparkle_appcast_xml`、`DeliveryHandle::build_sparkle_appcast_xml` 与 `GET /_delivery/updates/{app_id}/{channel}/appcast-mac.xml`（带 `ETag`/304 协商与 XML 转义）。
  - 新增 `DeliveryRollout` 与 `rollout_bucket`，基于 SHA-256 `(salt, subject)` 确定性分桶支持 0-100% 渐进放量。

- **Native Shell 服务端渲染与水合**。
  - 启用 `nsh-ssr` 后，`NshPlugin::with_ssr` 可在 kxed 进程内执行 TSX，按请求返回 HTML、页面元数据和首屏数据。
  - 浏览器复用匹配的 DOM，重新测量布局并绘制 Canvas。支持 `ClientOnly` 和 `ServerOnly`，详见 [接入示例](crates/kxed/examples/nsh-ssr/README.md)。
  - 加载器返回的 `NshPage` 可用 `.status()` 以 404 或 410 渲染页面。
  - 请求先占渲染名额再运行加载器，`with_limits` 的预算覆盖加载器和渲染。

- **NSH 按路由跳过服务端渲染（`kxed`：`nsh-ssr`）**。`NshSsr::with_unrendered_routes(routes)` 列出的路由按路径段匹配，命中时直接返回未渲染的 `index.html`，不占渲染名额也不运行加载器，适合个人页和登录页。根路径 `/` 会命中全部页面，传入时返回错误。不调用时所有页面照旧渲染。

- **NSH 入口页的应用片段（`kxed`：`nsh-ssr`）**。应用根目录的 `kxed-head.html` 在构建时接在模板 `</head>` 前，`kxed-noscript.html` 换掉模板 noscript 的内容并在直出页 `#app` 之后原样输出，两者都计入构建 ID。片段含模板切分标记时构建失败。不提供时模板与直出页不变。

- **NSH 服务端渲染直出远程图片（`kxed`：`nsh-ssr`）**。`NshSsr::with_network_hosts(hosts)` 列出首屏 `<Image>` 可引用的远程主机，支持精确主机、`*.example.com` 和 `*`，列出的主机在直出 HTML 里带 `src`。名单不开放服务端 `fetch`。不调用时行为不变。

- **NSH 服务端渲染提供 `crypto` 随机数（`kxed`：`nsh-ssr`）**。服务端 QuickJS 里可以调用 `crypto.getRandomValues` 和 `crypto.randomUUID`，字节来自宿主 CSPRNG，每次渲染取 4096 字节，用完即抛错。不提供 `crypto.subtle`。不调用它们的应用输出不变。

- **游戏端 i18n 分段加载与资源包生命周期安全管理（`@kxed/game-core`、`@kxed/game-pixi`）**。
  - `@kxed/game-core` 的 `createGameI18n` 支持同语种启动词条首帧立即可用且不再阻断 `loader` 加载完整词典（改按已完整加载集合而非 `catalog.has(tag)` 判断）。
  - 新增 `prepare(locale, dir?)`（返回 `PreparedLocale`，提供 `commit()`、`isStale()` 与预加载词典快照）、`commit(prepared)`、`isLocaleLoaded(locale)` 与 `autoLoadInitial` 选项，可将词典预加载与 Pixi 语言图集并行完成后原子提交。
  - 异步加载失败保留旧词典与文档属性，并发连切按请求序号丢弃过期结果。
  - `@kxed/game-pixi` 的 `AssetBundleManager` 新增场景作用域 `createScope(label?)`（`AssetBundleScope`：`loadBundle`/`loadBundles`/`loadDeliveryPack`/`backgroundLoad`/`releaseBundle`/`releaseBundles`/`releaseAll`/`getHeldBundles`/`dispose`）、`AssetBundleCancelledError` / `isAssetBundleCancelledError`、`getRefCount`、`isLoading`、`getPendingBundles` 与 `whenIdle`。
  - 按场景持有引用计数避免误卸共用资源，场景退出或 `unloadAll` 立即取消在途请求并在底层加载完成后确定性卸载回收（含 `AssetCasPool.releasePack`），加载失败与 `loadBundles` 部分失败自动回滚不泄漏，并保留前台/后台加载优先级与多调用方进度回报。

#### 后台页面与表单

- **日期与时间选择器可以清空（`kxed-livecell`：`sdui`）**。`DatePicker`、`DateTimePicker`、`TimePicker` 新增与 `RangePicker` 同名的 `clearable()`、`clearable_if(..)` 与 `clear_label(..)`。见[日期字段](crates/livecell/docs/SDUI-FIELDS.md#日期字段)。
- **下拉筛选可以服务端搜索（`kxed-livecell`：`sdui`、`fly`）**。新增 `SelectFilter::remote_options(loader)`，与表单的 `Select::remote_options` 用同一种取数函数。见[服务端搜索的筛选项](crates/livecell/docs/SDUI-TABLES.md#服务端搜索的筛选项)。
- **列表可以查看已软删除的行（`kxed-livecell`：`fly-seaorm`）**。`SeaOrmStore::with_deleted_filter(key)` 按查询取值在未删除、已删除与全部之间切换，缺省不开启。见[审计与软删除](crates/livecell/docs/FLY.md#审计与软删除)。
- **异步账户 hook 可以画账户卡片（`kxed-livecell`、`kxed-plugins`）**。新增 `AccountPageCtx::form_card`、`AccountForm::into_card`、`AccountInput::min_length` 与 `max_length`。hook 画出的卡片带 `data-section`。见[认证表单](crates/livecell/docs/SDUI-FORMS.md#认证表单)。
- **手机框预览与固定宽侧栏（`kxed-livecell`：`sdui`）**。新增 `PhonePreview` 与 `Grid::sidebar`。见 [PhonePreview](crates/livecell/docs/SDUI-DISPLAY.md#phonepreview) 和[固定宽侧栏](crates/livecell/docs/SDUI-LAYOUT.md#固定宽侧栏)。
- **富文本字段支持 HTML 模式、正文图片和站内链接目标（`kxed-livecell`：`sdui`）**。用法见[富文本正文](crates/livecell/docs/SDUI-FIELDS.md#富文本正文)。
  - 模式：最上面一行切换「富文本 | HTML」，一次只显示一种，两边改的是同一份 HTML。不编辑时正文逐字节不变。
  - 选项：`RichText::options` 收 Jodit 的全部原生选项，`preset(RichTextPreset)` 选默认行为。`LivecellRuntime::set_rich_text_defaults(RichTextDefaults)` 登记应用级默认，页面脚本可以定义 `window.kxedRichTextSetup` 处理函数型选项。
  - 版本：`RichTextEdition` 有自带免费版 `Free`、应用自备文件的 `Pro` 与从厂商 CDN 加载的 `Cloud`。配置不完整或主版本不一致时登记失败。
  - 图片：声明 `RichText::image_url` 后，可以从按钮、粘贴和拖入插入图片，正文里存 `media:<token>`。`image_accept`、`image_max_size_bytes`、`image_upload_context` 与 `FileUpload` 的同名配置同义。
  - 转存：`RichText::import_images()` 配合 `UploadHandler::on_import(ImportRequest)`，把正文里的外部图片换成本站图片。端点是 `POST {endpoint}/upload/import`，只给本页渲染出的、可编辑且开启了转存的字段授权。自建宿主用 `LivecellRuntime::upload_authorize_import` 授权。见[转存外部图片](crates/livecell/docs/LIVECELL.md#转存外部图片)。
  - 链接目标：`RichText::link_targets(label, options)` 让链接面板多一个下拉，选中的标识写到 `link_target_attribute` 指定的属性上。
  - 样式：`content_css` 只作用在编辑区里。`TextEntry::rich_text(content_css, image_url)` 用同一份样式在详情页隔离展示，`TextEntry::content_language` 与 `content_direction` 声明正文的语言与方向。
  - 工具栏：`RichTextTool` 新增标题级别、下划线、颜色、背景色、字号、行距、对齐、表格、图片与清除格式。不调用 `toolbar` 时用 Jodit 原生工具栏。
  - `autofocus()` 在编辑器首次挂载时聚焦编辑区。
- **长字段可以分片提交（`kxed-livecell`）**。`RichText::max_bytes` 默认 512 KiB，最大 1 MiB，超过单条请求上限时由浏览器拆成多条消息，其他字段的上限不变。整页长字段在 `max_field_store_bytes` 之外另占的字节由新增的 `LivecellLimits::max_long_field_bytes` 封顶，默认 16 MiB，写全字段构造 `LivecellLimits` 的代码要补上它。恢复快照超过 `max_store_bytes` 时先去掉长字段，其他字段照常可恢复。客户端更新 `ComponentUpdate` 新增 `part: Option<UpdatePart>`，用字面量构造它的代码要补上 `part: None`。见[字段值读写合同](crates/livecell/docs/LIVECELL.md#72-字段值读写合同)。
- **浏览器可以只上传文件、不写字段（`kxed-livecell`）**。`$kxed.request.uploadOnly(field, files, options)` 走同一个上传端点，返回 `{ token, name, content_type, size }` 数组，不发字段更新。鉴权、上传上下文、进度事件与重挂后的重试照常。见[接收上传文件](crates/livecell/docs/LIVECELL.md#接收上传文件)。
- **组件可以拦住还有本地工作没结束的提交（`kxed-livecell`）**。组件在自己的状态元素上写 `data-kxed-pending`，表单提交与带 `data-livecell-validate` 的动作就不发请求，焦点移到该元素。不带校验的普通点击不受影响。富文本的图片上传与转存用它。
- **后台导航条目显示待处理数量并实时提醒（`kxed-livecell`、`kxed`：`livecell-fly`）**。注册页面后接 `.badge(PanelBadge::count(..))`，按当前管理员取数，只为侧栏里可见的条目取数。见 [Fly 菜单角标与提醒](crates/livecell/docs/FLY.md#菜单角标与提醒)。
  - 业务写入成功后 `publish` 条目的 topic，在线后台页面各自重算，集群下经 Livecell Mesh 扇出。同一页同一 topic 的信号在 `coalesce_within` 窗口（缺省 1 秒）内合并，窗口结束时只取数一次，提醒按合并后的差值只弹一次。`refresh_every` 按间隔重取兜底。
  - `alert_on_increase()` 在计数上升时弹出带「查看」链接的常驻提醒。首次进入、换页与重挂不提醒。
  - 首屏不等计数，结果经 `load_async` 补上。取数失败或超时隐藏角标，不显示成 0。
  - `NavigationBadge::dot()` 只显示状态点，`PanelBadge::dot()` 用它。角标藏在顶栏下拉、混合布局的其他业务域或收起的侧栏分组里时，入口显示同色状态点。

- **Fly 资源表单在字段变化后异步查数据（`kxed-livecell`：`fly`、`sdui`）**。覆盖 `ResourceContract::on_form_change(viewer, change, form)`，新建与编辑页在字段值真正变化后调用它，可查库或调远端服务后用 `form.set` 改同一 Repeater 条目的兄弟字段。没覆盖的资源行为不变。见[字段变化后查数据](crates/livecell/docs/FLY.md#字段变化后查数据)，示例是 `examples/full-admin` 的规格编码查库。
  - `FieldChange::sibling(name)` 取同一层的兄弟字段路径。Repeater 条目里的 `change.field()` 是按位置的路径，如 `bindings.0.promoter`。
  - 写入任一段以 `$` 开头的路径（如 `bindings.0.$member_card`）是只读展示状态。条目里的渲染闭包用 `ctx.get("$member_card")` 读取，它不进提交面，也不算未保存。
  - 钩子返回错误时，文案显示在触发的字段下方，表单保留，用户改值后再调用。同一页的事件逐条处理，连续输入时卡片显示最后一次输入的结果，旧输入改过而新输入没改的字段保留。钩子须在 `command_timeout` 内返回。

- **Fly 一等公民自定义页面契约 `PageContract` 与四大可组合积木（`kxed-livecell`、`kxed`：`livecell-fly`）**。
  - 新增 `PageContract`、`FlyPage<P>`、`PageBody`、`PageGrid`（12 列响应式栅格，`--kxed-span` 窄屏自动单列降级）与 `PageState`，以及 `Panel::fly_page` / `Panel::fly_page_at`、`Cluster::fly_page` / `Cluster::fly_page_at`，统一托管侧栏可见性、mount/event/query 实时鉴权、403/503 结果页与 `ResourcePage` 页头。
  - 新增四大正交积木并在 `kxed::plugins::livecell::fly::*` 扁平导出：`FlyForm`（含 `FlyFormRender`、`FlyFormOutcome`、`FlyFormSubmitRejection`、`DraftVersion`、乐观锁与重挂恢复、异步选项、服务端 `on_change` 与离开确认）、`PageTabs`（`PageTabItem`、URL query 同步、单维度隐藏与 `reset_query_keys`）、`PageActions`（复用 `ResourceAction::page(name)`、fail-closed 授权、Popconfirm 与 Modal 校验）与 `FlyTable`（封装 `TableState`、`PanelDefaults`、URL 同步与联动重载），辅以 `merge_schema_states`。
  - 移除旧半成品 `PageSchema` 及 `Panel::page_schema` / `Cluster::page_schema`，迁移步骤见[升级指南](docs/how-to/UPGRADING-PAGES.md#fly-自定义页面迁移从-pageschema-到-pagecontract)；完整示例见 `examples/full-admin` 的[市场规则页](examples/full-admin/src/admin/market_rules.rs)。

- **Fly 登录成功跨域跳转过渡页复用登录页卡片视觉、多语言目录与按语言系统字体栈（`kxed-utils`、`kxed-livecell`、`kxed-plugins`）**。
  - `HeadTag` 新增 `HeadTag::meta_http_equiv`，输出 `<meta http-equiv="..." content="...">` 并支持属性转义与 `upsert` 去重。
  - `cross_origin_refresh_page` 改为经 `AccountPage` 与 `Layout::static_document` 渲染居中卡片（继承宿主品牌、`PanelTheme`、亮暗配色与响应式布局），包含成功状态图标（`sdui::icons::check_circle`）、主次文案、纯 CSS 旋转加载指示（复用 `kxed-spin`）与全宽主按钮，同时保持 0 秒 `<meta http-equiv="refresh">` 无 JS 自动跳转、`Cache-Control: no-store` 与 `Referrer-Policy: same-origin` 响应头，兼容严格 CSP。
  - Fly 内置三语词典（`en.ftl`、`zh-CN.ftl`、`hi.ftl`）新增 `fly-account-redirect-title`、`fly-account-redirect-heading`、`fly-account-redirect-detail`、`fly-account-redirect-progress` 与 `fly-account-redirect-action` 供 `Words` 与应用目录覆写，保留 `lang`/`dir`（含 RTL）支持；`tokens.css` 新增按 `:root:lang(...)` 切换的操作系统自带字体栈（不引入外部字体与 CDN）。
- **后台补齐等宽、字重与面包屑写法（`kxed-livecell`：`sdui`、`fly`）**。
  - `TextInput::monospace()` 让输入文字用等宽字；表格列 `description_monospace()` 让单元格上下的说明文字用等宽字；`Code::weight(TextWeight)` 给行内代码取字重档。
  - 新建页面包屑末段只写「新建」（`fly-create-breadcrumb`），不再重复资源名；页面可覆写新增的 `LiveComponent::breadcrumb_label` 换末段文字。
  - 仪表盘页头的刷新键带刷新图标；`Query` 与 `Light` 布局的「高级筛选」入口改为带边框按钮，`Query`、`Light` 与 `Bar` 布局的入口图标统一为筛选图标。
- **Record 动作可同时批量执行，行操作上限由资源声明（`kxed-livecell`：`fly::resource`）**。
  - 新增 `ResourceAction::also_bulk()`：Record 动作同时出现在勾选后的 `ActionBar`，对每一行各调一次同名 `authorize_action` 与 `run_action`（`ActionTarget::Record`），回执提示成功与失败条数并列出失败原因。
  - 新增 `ResourceContract::row_inline_limit()`，缺省 2，决定列表每行最多平铺几个操作。

- **Fly 内页事件拒权清空视图选项（`kxed-livecell`：`LiveComponent`、`fly::panel`）**。
  - 新增页面级 `Panel::clear_on_forbidden_event()`、`Cluster::clear_on_forbidden_event()` 与组件级 `LiveComponent::should_clear_on_forbidden_event(&self) -> bool`（默认 `false`）。
  - 开启后，内页事件返回 `LiveError::forbidden` 时自动释放内层组件并将内页区改渲染为 `ResultView::forbidden`（带拒绝文案与 `data-status="403"`），同时保留原有命令拒绝回执、拒绝提示、审计与外层侧栏导航；未开启页面行为不变。

- **普通 `FormState` 新增服务端字段值变化回调（`kxed-livecell`：`sdui`、`store`、`runtime`）**。
  - `FormState` 新增 `on_change`、`on_any_change`、`watch`、`watch_any`、`clear_watchers`、`handle_event`、`apply_with`、`clear_field`、`set_field` 及 `FieldChange`/`FormChangeCtx`（提供与 `FormEffect` 对齐的 `clear`/`clear_fields`/`set`/`get`/`current`）。
  - runtime 在写入 `field_store` 前采样目标路径旧展示值，原生 `Select::live` 等改值调用提升为 `field:<path>` 更新后仅在值真正变化时按顺序触发回调。
  - 回调写回的依赖字段在当前操作结束后立即落入 `field_store` 供同消息后续操作读取，断线重连（remount）保留最新值且不重放旧变化，页面卸载、换表单或 `clear_watchers()` 立即释放旧回调。
  - 用法示例：构造时 `.on_change("game", |_, form| { form.clear("match_id"); })` 或在 `event()` 中 `self.form.apply_with(&event, ctx, |change, form| { if change.field() == "game" { form.clear("match_id"); self.results.clear(); } })`。

- **`Alert::message(kind, text)`（`kxed-livecell`：`sdui::feedback`）**。只有一段说明、没有标题的提示：不出标题行，文字常规字重、正文色，对应 Mantine 只写 children 的 Alert。`Alert::info(..)` 等写法不变，文字仍是加粗、语义色的标题。

- **`DashboardContract::columns()`（`kxed-livecell`：`fly::dashboard`）**。缺省 `None`，卡片栅格仍按最小宽度自动排布；返回列数时宽屏（64rem 起）固定为该列数，平板 2 列、手机 1 列。

- **`Panel::without_collapsible_groups()`（`kxed-livecell`：`fly`）**。侧栏导航分组默认仍可折叠；调用后分组一直展开，标题不带折叠箭头。

- **内置用户、成员与租户列表改用页码分页（`kxed-livecell`：`fly::account`）**。
  - 三张表的默认查询由游标分页改为页码分页，分页条显示「第 a-b 条，共 n 条」与页码窗口。`AccountAdmin` 新增必需方法 `list_users_page(prefix, sort, offset, limit)`、`list_members_in_tenant_page(tenant, sort, offset, limit)` 与 `list_tenants_page(sort, offset, limit)`，返回 `(本页记录, 总数)`。
  - `FlyAdmin` / `AccountAdminRef` 同名转发，`SeaOrmAccountService` 与游标列表共用同一组筛选与排序，另数一次总数。
  - 自定义 `AccountAdmin` 实现须补这三个方法。面板强制游标分页时，这三张表仍走原有游标方法。

- **新增图标 `smartphone`、`key-round`、`file-check`、`plug` 与 `gamepad`（`kxed-livecell`：`sdui::icons`）**。用 `icons::key_round()` 这样的函数、`Icon::KeyRound` 或名称取用。`gamepad` 画的是 Lucide `gamepad-2`，两个名称都能取到。
- **新增 Lucide 图标 `network` 与 `send`（`kxed-livecell`：`sdui::icons`）**。`icons::network()`（组织树）与 `icons::send()`（纸飞机），也可按名称 `"network"`、`"send"` 取用。

- **`TextEntry` 可用等宽字体（`kxed-livecell`：`sdui::infolist`）**。新增 `TextEntry::monospace()`，值走 `--kxed-font-mono` token，与 `TextColumn::monospace()` 一致，适合 ID、标识与哈希。

- **仪表盘卡片外壳可去框（`kxed-livecell`：`sdui::widgets`、`fly::dashboard`）**。
  - `WidgetChrome::bare()`（各内置 widget 与 `widget_chrome_builders!` 同名方法、Fly `TableWidget::bare()`）不画卡片边框、背景与内边距，标题与描述作为 body 上方的普通区块标题、不加分隔线，body 里的表格保留自己的边框。
  - 外壳带 `data-kxed-bare`。

- **详情页页头可按记录显示状态徽标与副标题（`kxed-livecell`：`fly::resource`）**。
  - `ResourceContract` 新增 `record_heading(record, page) -> RecordHeading`，缺省两者都没有。
  - `RecordHeading::new().status(Badge).subheading(text)` 的徽标排在标题右侧、复制标题键之前，副标题空串当作没有。
  - `ViewPage::subheading` 声明的静态副标题优先。

- **审计日志详情页的变更明细可按键名格式化值（`kxed-livecell`：`fly::ops`）**。
  - `AuditLogPresenter` 新增 `change_value_format(key, f)` 与 `change_instant_keys([..])`：前者按原始键名登记 `Fn(&Value) -> Option<String>` 回调，任意层级同名键都生效，返回 `None` 时值照原样显示，同一个键再次登记覆盖旧回调。
  - 后者声明这些键的值是时刻，按查看者的展示时区显示成 `YYYY-MM-DD HH:mm:ss`，接受 RFC 3339 字符串与 Unix 秒、毫秒整数，解析不了的值照原样显示。
  - 键名换展示名与值格式化在 `relabel_changes` 的同一次遍历里完成，原始 `changes` 不变。

- **Page 范围的资源动作可放进表格工具条（`kxed-livecell`：`fly::resource`）**。
  - 新增 `ResourceAction::in_toolbar()`，例如 `ExportAction::make().in_toolbar()`：列表页上该动作不再出现在页头，改放表格工具条右侧选项区，与列设置、刷新同排，没写尺寸时随 `toolbar_size` 取档。
  - 可见与执行照常经 `authorize_action`，导出跳转照旧带当前筛选、排序、搜索与 `with_format` 的 `format`，多个动作超过上限时同样收进「More」菜单。
  - `Table::toolbar(schema)` 的自定义控件保留并排在前面。详情与编辑页没有表格，这类自定义 Page 动作仍在页头。
  - 对 `Record`、`Bulk` 动作调用会 panic。`examples/fly-tenant` 的订单导出改放工具条。

- **`Popconfirm` 可指定面板宽度（`kxed-livecell`：`sdui::overlay`）**。新增 `Popconfirm::width("20rem")`，只放行数字加单位的 CSS 长度，设置后不再受默认最小宽度约束。

- **`Group` 可带悬停说明与最大宽度（`kxed-livecell`：`sdui::layouts`）**。新增 `Group::title(text)` 输出 `title` 属性，`Group::max_width("24rem")` 写入 `max-width`，只放行数字加单位的 CSS 长度。

- **`Image` 放行 `data:image/` 地址（`kxed-livecell`：`sdui::media`、`url`）**。
  - 新增 `url::is_safe_img_src`，`Image` 的 `src` 在 `is_safe_href` 之外放行 `data:image/`（含 SVG），其他 `data:` 仍拒绝。
  - 应用 CSP 须允许 `img-src data:`。

- **`Card` 可整张作为链接（`kxed-livecell`：`sdui::card`）**。新增 `Card::href(url)`，外层标签改为 `<a href>`，href 经 `is_safe_href` 校验，被拒时退回普通卡片；卡片内不要再放链接或按钮。

- **`MoneyValue` 可直接显示十进制字符串金额（`kxed-livecell`：`sdui::display`）**。
  - 新增 `MoneyValue::decimal(amount, code)`，`amount` 是已格式化的十进制字符串，`code` 是币种代码字符串。
  - 代码无法识别时不报错，按两位小数输出数字并在后面带上转义后的原代码。`colored()` 沿用盈为正色、亏为负色、零为中性色的 `kxed-money-*` 标记。

- **`Alert::visible_when(Condition)` 按字段值显示提示，`Condition` 新增数值比较 `gt`、`ge`、`lt`、`le`（`kxed-livecell`：`sdui::feedback`、`sdui::schema`）**。
  - 例如 `Alert::warning("权重过高").visible_when(Condition::field("weight").gt(100.0))`。
  - 服务端与浏览器同一判定：只认数值与十进制数字字符串，空串、纯空白、缺席与非数字一律不成立；服务端为假时首屏即隐藏，与 `closable()` 同用时合并为 `shown && (条件)`。

- **`Section::without_heading()` 可隐藏分节标题（`kxed-livecell`：`sdui::layouts`）**。
  - 页签内容区里与页签同名的分节不再重复标题；不渲染标题且 `description` 为空时整个 header 省掉。
  - 折叠分节的 `<summary>` 是点击目标，`collapsible()` 或 `collapsed()` 时该设置被忽略，折叠状态键仍按标题生成。

- **可搜索的单选 `SelectFilter` 有值时显示清除键，可以回到「全部」（`kxed-livecell`：`sdui::table`）**。此前 `searchable()` 单选选项里没有空项，选中后无法取消；现在非 `without_empty()` 的可搜索单选会带清除键，非草稿与草稿模式都按各自的筛选路径回写空值。

- **账户页 hook 可渲染与内置卡片同标记的表单卡片（`kxed-livecell`：`sdui::AccountForm`）**。
  - 新增 `AccountForm::render_card_to(key, hook, sink)`，在 `AccountHook` 槽位的渲染闭包里输出 `section.kxed-account-card`，内含原生 POST 表单、字段 label、required 标记与 CSRF，应用不用再手抄 `kxed-account-card`、`kxed-field` 等 class。
  - `key` 在页面内须唯一；非 `AccountHook` 槽位调用会 panic。

- **联动下拉换了上游字段后不再留着旧值（`kxed-livecell`：`sdui::fields`）**。
  - 新增 `Select::clear_when_not_in_options()`，默认关闭。开启后，已选值不在本次 `options`、`options_with` 与 `options_async` 合并出的选项里时按未选处理：单选当作空，多选去掉不在选项里的项。渲染、`required` 等校验与提交面都读过滤后的取值，Repeater 各条目按自己的上游字段分别判断。
  - 字段存储里的原值不改写，换回原上游时仍可恢复。`remote` 选项每次只加载一页，开启后不过滤。

- **Select 选项可带色点或图标，Repeater 条目间互斥与动态上限（`kxed-livecell`：`sdui::fields`）**。
  - 新增 `SelectOption::dot(Color)`、`SelectOption::icon(..)`，选中后触发键沿用同一个前缀。
  - 新增 `Select::unique_across_items()`，Repeater 里别的条目已选的值在本条面板置灰。
  - `Repeater::max_items` 改为接受常量或闭包。
  - Repeater、Builder 的复制键补上 tooltip。看图标就懂的控件不带悬停说明，只留可访问名：表头全选框、列设置里的左右移动键、条目的上下移、删除与折叠键、密码显示键、主题切换、通知铃铛、侧栏收起键、窄屏抽屉关闭键、顶栏工作台入口和时区切换键。

- **Livecell 自定义页面可渲染排版文本并改写复制键「已复制」文案（`kxed-livecell`：`sdui::display`、`sdui::actions`）**。
  - 新增公开 `TextBlock` 与 `TextWeight`（`size`、`weight`、`dimmed`、`span`、`truncate`，字号与字重走 token），并把 `CopyButton::copied()` 改名为公开的 `copied_label()`，不保留旧名。

- **`ClosureCtx` 也能 `ctx.render(组件)`（`kxed-livecell`：`sdui`）**。
  - `SchemaRender` 新增对 `&ClosureCtx` 的实现，概览 widget 的 `Widget::body` 等拿到 `ClosureCtx` 的位置可以在 `view!` 里直接写 `{ctx.render(组件)}`，与 `LiveComponent::render` 的 `RenderCtx` 写法一致，不必先拼进 `Group` 再 `render_schema`。

- **Livecell 自定义页面可直接渲染复制键、金额、空值占位与静态表（`kxed-livecell`）**。
  - 新增公开 `CopyButton`、`MoneyValue`、`EmptyValue` 与 `Table::static_rows`，`ctx.render(..)` 即可得到与表格、Infolist 一致的标记与样式，不再手写 `kxed-*` class。
  - 表格内的复制键与空值占位改为复用同一实现。

- **Cron 运维页显示可读周期、功能开关页可隐藏键名、内置文案覆盖有测试守着（`kxed-livecell`、`kxed-plugins`：`fly`、`cron_ops`、`settings`）**。
  - Cron 运维页的 Cron 列下方与详情页新增「执行周期」说明，识别每分钟、每小时第 N 分、每天 HH:MM、每周几 HH:MM 四种 5 段形态（中英印地三语，key 为 `fly-cron-every-minute` 等），其余表达式只显示原文。
  - 详情页「下次执行」由秒级时间戳改为按查看者时区格式化的日期，与列表一致。任务显示名与说明沿用 `register_crons` 给的 label、description。
  - `FeatureMeta` 新增 `hide_key` 字段与 `with_hidden_key()`，有业务名称时功能开关页不再显示原始键，键放在名称的悬停提示里（破坏性：`FeatureMeta` 增加了公开字段，直接用结构体字面量构造的代码需补 `hide_key`）。
  - 应用经 `LivecellPlugin::with_messages` 注册同名 ftl key 即可改 `fly-create-heading`、`fly-api-tokens-abilities-optional-hint`、`fly-account-back-to-panel`、`fly-users-reset-password`、`fly-operation-denied`，已加测试。

- **Fly/SDUI 交互表单增强：`Repeater` 异步选项、级联 `SelectFilter`、零占位 `FormEffect` 与 `UploadCtx`（`kxed-livecell`、`kxed-plugins`、`kxed`）**。
  - 修复 `Repeater`（`Stacked` / `Table` / `Simple`）行内 `Select::options_async` 失效问题：空表单收集阶段自动展开 Repeater 模板行并按通配路径（如 `items.*.game_id`）缓存，行内渲染从表单根 `$async_options` 命中。
  - `TableQuery` 新增保留当前分页/游标的 `take_filter` 与 `without_filter`（`clear_filter` 保持重置页码不变）。
  - `SelectFilter` 新增 `without_empty` / `without_empty_if` 控制空值清空项，并与 `FilterField` 共同新增 `options_async_with_query` 传入当前 `TableQuery`（列表筛选变化时自动级联刷新）。
  - 新增零视觉占位、严格满足 Alpine CSP 的声明式表单联动组件 `FormEffect`（`watch` / `clear` / `clear_fields` / `set` / `map_field` / `map_field_with` / `fill_fields` / `fill_fields_with` / `run_on_init` / `visible` / `hidden` / `hidden_if`），默认编辑页初载不覆盖已有值。
  - 新增服务端可信上传上下文 `UploadCtx`、`current_upload_ctx()`、`UploadHandler::new_with_ctx` 及 `FileUpload::upload_context` / `ImageUpload::upload_context`。
  - Fly 新建/编辑页自动注入 `resource` 与 `record_id`。

- **Record 动作弹窗读取所属记录（`kxed-livecell`：`fly`）**。
  - 新增 `ClosureCtx::record()`。列表行、详情页和编辑页页头的 `Record` 动作及其弹窗字段可以读到这条记录的投影，用来按记录算下拉选项或文案。
  - 以前弹窗字段只能读弹窗自己的输入，按记录算的下拉在详情页上是空的。弹窗字段的 `ctx.get` 行为不变。
  - 详见 [弹窗读取所属记录](crates/livecell/docs/FLY.md#弹窗读取所属记录)。

- **后台可以挂前端工程构建的页面（`kxed-livecell`、`kxed`：`livecell-fly`）**。实现 `FrontendPage`，用 `Panel::frontend_page` / `frontend_page_at` 或 `Cluster::frontend_page` / `frontend_page_at` 注册。页面保留侧栏、页头、登录跳转与 403，正文是同源 iframe。见[自定义前端页面](crates/livecell/docs/FLY.md#自定义前端页面)。
  - 前端产物用 `FrontendAssets::dir` 或 `FrontendAssets::embedded` 提供，在 `{页面}/__frontend/` 下按 Panel 准入、租户与 `FrontendPage::allows` 出文件，前端路由回落到 `index.html`。
  - `__frontend/__context` 返回页面地址、路由参数、查询串、语言、viewer、CSRF 令牌与 `FrontendPage::context` 的数据。`__frontend/__rpc/{name}` 用当前会话调用 Procedure，要求 `X-CSRF-Token`，失败返回 `ErrorBody`。
  - `__frontend` 下的响应带 `frame-ancestors 'self'`，外壳仍是 `'none'`。`FrontendCsp::frame_src` 声明预览 iframe 的来源，通配来源在注册时报错。示例见 `examples/fly-tenant` 的[工作台](examples/fly-tenant/src/workbench/mod.rs)。
  - `FrontendPage::is_full_screen` 返回 `true` 时 iframe 铺满视口，侧栏、顶栏与页头不显示，返回入口由前端应用提供。见[整屏页](crates/livecell/docs/FLY.md#整屏页)。
  - `__frontend/__theme.css` 与 `__frontend/__theme.js` 提供后台的 `--kxed-*` 变量、`Panel::theme` 的覆写与深浅色跟随。`FrontendRoute::assets` 改为 `FrontendRoute::file`，自行挂载前端页面路由的宿主要改调用。见[使用后台主题](crates/livecell/docs/FLY.md#使用后台主题)。

#### 列表、筛选和分页

- **列设置加「全选」「重置」，列表区限高（`kxed-livecell`：`sdui::table`）**。顶栏固定显示「已显示 N / M 列」和两个按钮，各只写一次列集合；已经全选或已经是默认列时置灰。整张表只剩一列可见时锁住它的勾选框。列表区最高 18rem，超出在区内滚动，顶栏不随列表滚动。

- **业务高级搜索表单、类型化筛选键、非 URL 短句柄与可复用多表漏斗查询（`kxed-livecell`：`sdui::table`、`fly`、`fly-seaorm`）**。
  - 新增 `AdvancedSearch`（支持 `.section(..)`、`FilterSection`、`.tabs(..)`、`SearchTabs`/`SearchTab` 及 `.modal()`/`.drawer()`/`.inline()` 三种载体）与独立摆放组件 `AdvancedSearchPanel`，通过 `FilterBar::advanced_search(..)`、`Table::advanced_search(..)` 或独立布局挂载固定业务搜索表单；多数常规列表仍使用顶部简单筛选（`FilterBar::basic`/`advanced`），仅需多维组合查询的业务列表使用 `AdvancedSearch`。
  - 新增 `DateFilter`（单日选择）、`BatchTextFilter`（多行逗号/换行批量输入，默认 `off_url`）与 `CompositeFilter::radio()`（单选切换维度）。
  - 新增前后端共享的 `const` 类型化筛选键 `FilterKey`、`DateRangeKey`（自动展开 `_from`/`_to`）、`NumberRangeKey`（自动展开 `_min`/`_max`）、`BatchKey` 与 `FilterKeySet` trait，七类内置筛选器同步提供 `for_key(...)` 构造入口，并补齐 `TableQuery` 直接读取辅助（`filter_str`、`filter_text`、`filter_bool`、`filter_i64`、`filter_u64`、`filter_f64`、`filter_strings`、`filter_batch`、`filter_date`、`filter_date_range(_in_tz)`、`filter_number_range_{i64,f64}`）。
  - 非 URL 筛选条件（`BatchTextFilter` 或单值超过 2048 字节）在 URL、翻页、排序与导出链路中自动切换为按 `viewer_scope`（`tenant + subject`）隔离、30 分钟 TTL 的短句柄 `<表>_fref`；导出遇到过期或跨用户句柄执行 fail-closed 拒绝（`fly-export-filter-expired`）。
  - 新增可跨列表复用的业务域漏斗单元 `FilterStage` 与链式收窄上下文 `FunnelCtx` / `NarrowIds`，支持 `SeaOrmStore::with_filter_stage`、`with_query_filter`、`with_async_query_filter`（均接受 `impl FilterKeySet` 自动展开区间后缀）；`FunnelOutcome::narrow` / `from_in_values_bounded` 提供保序去重、连续同列自动交集、空集短路与 `max_ids` 防爆仓（超限返三语错误键 `fly-filter-funnel-too-broad`），并公开 `fly::seaorm::filter_helpers`（`QueryFunnel`、`exists_subquery`、`not_exists_subquery`、`in_subquery`、`in_values_chunked`、`date_range_utc`、`date_range_unix_secs`、`number_range`、`eq_if_some`、`prefix_if_some`、`contains_if_some`、`require_at_most_one_group`），外层 `DataScope` 始终以 `AND` 合并。

- **列级 `record_title()`（`kxed-livecell`：`sdui::Table` 各列）**。标了它的列承接整行点击（`record_url` / `record_action`）并做窄屏卡片标题；没有列标它时仍取第一个未被 `hidden_on_narrow` 收起的列。首列是徽标、状态这类辅助列、主标识在后面时使用。

- **`Table::without_column_settings()`；内嵌关联子表显示说明文字（`kxed-livecell`：`sdui::table`、`fly`）**。
  - `without_column_settings()` 让工具条不放列设置面板。`EmbeddedRelation` 子表设了 `ListPage::subheading(..)` 就出页头显示说明，仍不出标题。

- **游标分页显示当前页码与条数范围（`kxed-livecell`：`sdui::table`）**。
  - 游标模式的分页条在上一页、下一页之间显示当前页序号，左侧写「第 a-b 条」（新文案键 `sdui-pagination-range`），仍不数总数。
  - 序号由翻页链接逐页累计，写进 `<表>_page`，经 `TableQuery::cursor_page()` 读取，只用于显示，翻页间有记录增删时是近似值。

- **行操作可指定始终收进「更多」（`kxed-livecell`：`fly::resource`）**。
  - 新增 `ResourceAction::in_more_menu()`：列表行内该动作不平铺，总在「More」菜单里，排在按个数溢出的动作之后。
  - 「More」触发键占一个平铺名额，删除的折叠阈值按全部动作计数。详情与编辑页头同样生效：标记的动作收进页头「More」，其余按名额平铺。

- **横向滚动的表格也能随页面滚动吸顶表头（`kxed-livecell`：`sdui::table`）**。
  - `Table::sticky_header()` 现在对 `scroll_x`、`min_width`、固定列与窄屏溢出的表格同样生效：表头整体贴在页面顶部，Panel 内缺省停在顶栏下沿（`--kxed-topbar-height`），`sticky_header_offset(css)` 可改写。
  - 横向滚动时表头与表体逐列对齐，固定列表头格压在交汇处，窄屏固定列退回正常流时表头照样吸顶。Panel 外默认关闭，Panel 内 48rem 以上默认开启，`max_height` 表格仍在自己的滚动区里吸顶，`stacked_on_narrow()` 转成卡片后不吸顶。
  - 页面吸顶依赖浏览器的单轴滚动容器（`@supports named-feature(single-axis-scroll-container)`），不支持的浏览器里表头随页面滚走。
  - Panel 默认吸顶也收进同一条件，不再在这类浏览器里把表头按顶栏高度下推、压住首行。

- **`TextColumn` 可用等宽字体（`kxed-livecell`：`sdui::table`）**。新增 `TextColumn::monospace()`，单元格走 `--kxed-font-mono` token，适合 ID、哈希与代码。

- **`TextFilter` 可挂校验规则（`kxed-livecell`：`sdui::table`）**。
  - 新增 `TextFilter::rule(Rule)` 与 `rules(..)`，规则经 `data-livecell-rules` 下发，筛选面板没有 form 外壳也会在输入框下显示错误。
  - 仅浏览器提示：筛选值照常回传，服务端 `TableQuery` 的筛选值不走 `Rule`，不做服务端校验。

- **SDUI & Fly 列表快捷操作与行内能力体系（`kxed-livecell`：`sdui`、`fly`）**。
  - **动作驱动列与解耦桥接**：新增 `ActionToggleColumn`、`ActionSelectColumn` 与 `BoundRowAction` / `RowActionBindings` / `Table::with_row_action_bindings` / `Table::claimed_action_names`。
  - 支持直接触发、`Popconfirm` 与 `ModalTrigger`，过滤当前值与无权项并在无可用项时降级为只读彩色徽章。
  - **行内可编辑列与表格快捷交互**：新增 `NumberInputColumn`、`CheckboxColumn`、`TextInputColumn::commit_on_change`，增强 `ToggleColumn`（状态文案与方向性 Popconfirm）与 `SelectColumn`（`options_with` 与语义色），补齐 `Table::{row_editable_if, column_editable_if, refreshable}` 及单元格 `.quick_filter()` / `.filter_link()` / `.action()` 交互优先级。
  - **表单与动作组合**：新增 `ToggleAction`（`enable_disable` / `publish_unpublish` / `pin_unpin` 预置、方向性确认与服务端按 `snapshot` 重算 `next_value`）、`ActionRecords`（支持 `TableState` 与 `ListState`）、`Modal::fill_from_record()` 与 `Repeater::item_actions(...)`。
  - **Fly 资源动作、行内通路与内嵌隔离**：`ResourceAction` 新增 `.popconfirm*`、`.toggle` / `.from_toggle` / `.configure_toggle` / `.value_field`、`.quick_edit`、`.bulk_set`、`.column_only` / `.also_in_row_actions`、`.success_notification_with` 与前后端双重校验 `.visible_if` / `.hidden_if` / `.when_field_eq` / `.when_field_in`。
  - `ActionState::table` 自动桥接列认领动作并释放行尾 `RowActions`。
  - 新增 `ResourceProcedures::{patch, reorder, inline_action}`、`ResourceContract::{inline_edit, reorder}` 与 `ListPage::with_embedded_namespace`（隔离 `fly_action:<slug>:<action>` / `fly_delete:<slug>` 并保留 `?relation=<slug>`）。
  - **内置 Fly 资源交互与 Cron 运行期控制升级（`kxed-livecell`、`kxed-runtime`、`kxed-plugins`、`kxed`）**：`QueuesResource`、`UsersResource` 与 `MembersWithRoles` 分别接入 `ActionToggleColumn` / `ActionSelectColumn` 行内切换。
  - `QueuesResource`、`DeadLettersResource` 与 `MembersWithRoles` 的行级危险/常规确认动作改用就地 `Popconfirm`。
  - `QueuesResource`、`DeadLettersResource`、`RequestsResource` 与 `AuditLogResource` 均启用 `.refreshable()`（`AuditLogResource` 同步为 `kind` / `entity` 列开放 `.quick_filter()`）。
  - 新增 `TaskService::{pause_cron, resume_cron}`、`CronScheduleInfo::paused`、`CronAdmin::{pause, resume}` 与 `CronSchedulesResource` 运行期暂停/恢复（含 `ActionToggleColumn`、`Popconfirm`、`.refreshable()`、详情状态徽章、按 `paused` 排序与 `zh-CN`/`en`/`hi` 三语 `fly-cron-*` 文案）。

- **SDUI & Fly 表格顶部过滤器体系、普通/高级筛选模式与索引安全 SQL 下推（`kxed-core`、`kxed-runtime`、`kxed-livecell`、`kxed-plugins`）**。
  - **顶部筛选器、`QueryFilter` 重构与次级高级弹窗**：新增 `TextFilter`（`Exact`/`Prefix`/`Contains`）、`NumberRangeFilter`（单行双端 `<键>_min`/`_max`，支持 `.unit()` 单位后缀）、`CompositeFilter`（单格左选维度右填值并自动清兄弟草稿）、`DateRangeFilter`（单行 `[开始] 至 [结束]` 与弹层左侧快捷预设）、`SelectFilter::searchable()`、基础/高级分层 `FilterTier`（`.advanced()`）、`FilterBar` 组合构建器与 `FiltersLayout::Bar`（顶栏常显 + 右侧高级抽屉 + 下方 Active Chips）。
  - 重构 `FiltersLayout::Query` 为 3 列左标签栅格查询卡片，合并 `Table::searchable()` 至首格（`Table::search_label`），右侧固定「查询」「重置」，底部居中原地「展开 / 收起」，992px 以下自适应 2 列、640px 以下收为抽屉。
  - 移除顶部「普通 / 高级」模式切换条及 `FilterMode`，将 `FilterBuilder` / `FilterField`（新增 `FilterField::options_async` 与 `SelectFilter` 共享 `$async_filter_options` 缓存）降级为显式 opt-in 的 `FilterBar::advanced_modal` / `Table::advanced_filter_modal` 次级居中弹窗，继续通过 URL `<表>_fc` / `<表>_fm` 往返恢复。
  - 旧 `Table::filter(..)` 与 `filters_layout(..)` 保持兼容。
  - 新增 `PanelDefaults::filters_layout` 全局设定面板列表默认筛选布局。
  - **大表索引保护与 SQL 下推**：`kxed_core::FilterOp` 与 `FilterMatch` 及 `kxed_runtime::procedure::{FilterRule, FilterValue, MAX_FILTER_RULES, MAX_FILTER_IN_VALUES}` 随 `ListInput::{filter_rules, filter_match}`（带 `serde(default, skip_serializing_if)`）进入服务端筛选链路，并由 `SeaOrmStore`、`HasMany`、`ManyToMany`、`ListSpec` 与 `MemoryRecords` 完整下推执行。
  - `DateRange` 与单日日期按半开区间 `[start, end)` 下推而不对索引列套函数。
  - `ListSpec` 新增 `search_prefix`、`filter_specs`（`FilterColumnSpec`）、`strict_index`、`assert_indexed`（编译期校验）、`allow_filter_or` 与 `with_max_filter_rules`。
  - `ColumnRule` 与 `SeaOrmStore` 新增 `indexed`、`filterable_{exact,range,prefix,contains}`、`filter_ops`、`searchable_{prefix,exact}`、`with_strict_indexed_filters`、`with_allow_filter_or` 与 `with_max_filter_conditions`，可在声明期直接拦截未建索引列、前导通配 `%...%` 与索引穿透 `OR`。

- **切换表格标签时清空筛选（`kxed-livecell`：`sdui`）**。`FilterTabs::reset_filters_on_switch()` 让切换到另一个标签时同时清空筛选、全局搜索和单列搜索，`table_defaults` 里的固定范围、排序、分组、每页条数和列设置保留；点当前标签不清空。缺省行为不变，仍保留筛选。

- **Fly 8 个内置后台资源补齐表头排序与默认排序（`kxed-livecell`：`fly`，`kxed-plugins`：`livecell-fly`、`livecell-fly-seaorm`、`seaorm`）**。
  - **操作审计与运维页**：`AuditLogResource` 默认按 `created_at DESC` 排序并开放 `created_at` 表头排序，`AuditLogSource` 新增带默认实现的 `entries_sorted`，`SeaOrmAuditLog` 与 `AuditLogQuery`（新增 `AuditLogOrder` / `AuditLogCursor`）使用 `(created_at, id)` 行值比较命中既有联合索引。
  - `DeadLettersResource` 默认按 `failed_at DESC` 排序（支持 `failed_at`、`name`）。
  - `RequestsResource` 默认按 `started_at DESC` 排序（支持 `started_at`、`elapsed_ms`、`statement_count`、`statement_elapsed_ms`）。
  - `QueuesResource` 默认按 `name ASC` 排序（支持 `name`、`paused`、`scheduled`、`queued`、`running`、`waiting`、`unfinished`）。
  - `CronSchedulesResource` 补齐 `table_defaults()`，默认按 `next_fire_at ASC`（`None` 排末尾）并支持按 `name`、`task`、`declared`、`next_fire_at` 多列稳定排序。
  - **账户管理页**：`UsersResource`（默认 `id DESC`，支持 `id`/`username`）、`TenantsResource`（默认 `id ASC`，支持 `id`/`name`）与 `MembersResource`（默认 `id DESC`，支持 `id`/`username`/`role`）均走既有索引实现双向游标排序。
  - `AccountAdmin` 新增带默认实现的 `list_users_sorted`、`list_users_by_prefix_sorted`、`list_tenants_sorted`、`list_members_in_tenant_sorted`，自定义实现零破坏兼容。

- **Fly 后台列表默认按创建时间倒序与多列排序完善（`kxed-livecell`、`kxed-core`、`kxed-runtime`、`kxed-plugins`）**。
  - `PanelDefaults::new()` 缺省启用 `created_at` 倒序，按表格 `TableCapabilities::allows_sort` 门控自动生效（未声明可排序 `created_at` 的资源安全跳过），列表导出同步继承该默认排序。
  - 新增 `PanelDefaults::without_default_sort`、`ListPage::{default_sort_asc,default_sort_desc,without_default_sort}`、`TableState::{default_sort_asc,default_sort_desc,default_sorts,without_default_sort,set_defaults}`、`TableQuery::without_default_sort`、`SeaOrmStore::{with_default_sort,with_default_sort_asc,with_default_sort_desc}` 与 `ListSpec::{default_sort,default_sort_asc,default_sort_desc,after_desc}`。
  - 默认排序感知的列头切换：点击默认排序列在正反方向间切换，点击他列循环后回到默认排序并保持干净 URL。
  - 游标分页首页不再附带多余 `<表>_cursor=`；`ProcedureRecords`、`SeaOrmStore`、`HasMany` 与 `ManyToMany` 完整传递并执行多列排序（`ListInput` 新增排序上限与去重校验，`ListSpec` 补齐主键 tie-breaker）。
  - 前端支持键盘 `Shift+Enter` 与 detached 首屏 `Shift+点击` 多列排序，并在存在未保存表单时保持离开确认拦截。
  - 排序与分页性能优化：`SeaOrmStore`/`ManyToMany` 主键 tie-breaker 方向自动跟随最后排序键，非空列游标去除 `IS NULL` 表达式排序并启用行值元组比较，`PaginationMode::Simple` 在 `SeaOrmStore`、`ManyToMany` 与 `paginate_query` 全面跳过 `COUNT(*)`，标准分页改用扁平 `SELECT COUNT(*)`。
  - `MemoryRecords` 采用 Schwartzian 预提取、零分配大小写无关比较、精确整数/RFC 3339 时间比较与 Top-K 局部排序。
  - 表头排序链接预计算基础 URL 消除重复克隆与解析；前端 `morph.updated` 缓存列宽并按帧合并固定列测量以消除强制回流。

#### 配置、运维和通用工具

- **缩短长文本预览的处理时间**。`truncate_chars_with_ellipsis` 只读取定位截断点所需的字符。标识符和 Slug 共用一次遍历，保留原有的 NFKC 规范化和分隔符规则。

- **`kxed::logging` 新增可选后台符号化 `panic_hook` 与 Prometheus textfile 原子导出（`kxed`）**。
  - 新增 `PanicReport`、`PanicHookOptions`、`PanicHookGuard`、`install_panic_hook` 与 `install_tracing_panic_hook`：业务线程 panic 时仅捕获 `Backtrace` 快速入有界队列，专用后台线程符号化并按 UTF-8 边界截断后回调上报，主线程 panic 时同步等待刷盘并默认链式调用原 hook。
  - 新增 `PrometheusMetricKind`、`PrometheusMetric`、`PrometheusSample`、`render_prometheus_text` 与 `PrometheusTextfile`：支持同名指标连续聚合渲染与同目录暂存写入、Unix 默认 `0o644` 权限设置及原子 `rename` 导出（异步与同步双接口）。

- **`object_store` 新增运行时多桶 S3 客户端池、`version_id` 读写删、图片 `VariantFit::Cover`/质量/Singleflight 与轻量魔数嗅探（`kxed-plugins`、`kxed`：`object-store`）**。
  - 新增 `S3ClientPool`（`object-store-s3`），按端点、桶名、样式与凭据指纹提供有界 LRU 缓存及按桶失效能力。
  - `ObjectStoreClient` 新增 `head_version`、`get_version` 与 `delete_version`（版本不匹配拒绝误删并返回 `NotFound`）。
  - 图片变体新增 `VariantFit::{Contain, Cover}`、`VariantSpec::with_fit`、`VariantSpec::with_quality` 与同键并发 Singleflight 合并生成（默认 `Contain` 保持既有变体路径不变）。
  - 新增零全图解码魔数与图片宽高探测原语 `sniff_media`、`probe_image_dimensions`、`classify_media_kind`、`MediaProbe` 与 `MediaKind`。

- **全框架插件自报 trace SPI 与嵌入式页面调试条（`kxed-core`、`kxed-runtime`、`kxed-livecell`、`kxed-plugins`、`kxed`：`debug-bar`）**。
  - 在 `kxed-core::debug_trace`（重导出为 `kxed::debug_trace`）新增插件自报采集接口 `TraceContributor`、`TraceRegistry`、`TracePanelDescriptor`、`TraceEntry`、`DebugTraceSession` 与统一脱敏管线 `redact`，并通过 `PluginBuild::register_trace_contributor` / `PluginRun::register_trace_contributor` 解耦各插件面板声明与上报，关闭态经原子快速路径零分配跳过。
  - 新增 `DebugBarPlugin`（`[debug_bar]` 配置节、`DebugTracingLayer`、按查看者隔离的内存环形缓冲 `DebugStore`、fail-closed 权限与签名 `HttpOnly` Cookie 激活、`/_debug/*` 端点、Shadow DOM 零内联脚本前端与 `en`/`hi`/`zh-CN` 三语文案），前端支持声明式积木渲染与 `window.KxedDebug.registerPanel` 插件自定义渲染器扩展。
  - `SeaOrmPlugin` 与 `LivecellPlugin` 率先接入自报面板：SQL 面板支持模板归一化、dev 脱敏参数、慢查询与 N+1 重复聚合预警。
  - Livecell 面板覆盖 `mount`/`event`/`render`/`diff`/`push`/`resource`，通过 `DocumentHook::BodyEnd` 按需注入调试条，并在 `runtime.js`（+143 B）与 WS/SSE 响应中联动 `X-Kxed-Debug-Id` / `debug_trace_id`。
  - `CachePlugin`、`RedisPlugin`、`SessionPlugin` 与 `AuthPlugin`（Cedar）接入各自自报面板：`cache` 统计命中率与操作耗时。
  - `redis` 覆盖命令与 Lua 脚本执行；`session` 脱敏展示入站 Cookie 名称与长度、出站 `Set-Cookie` 属性、会话存储读写与当前认证 Guard。
  - `cedar` 记录 `inspect` 与 `plan_filter` 裁决、策略命中及同三元组重复裁决预警。
  - `ProcedurePlugin`、`TaskPlugin`、`MeshPlugin`、`HttpClientPlugin`、`NotifyPlugin`、`DomainEventsPlugin`、`I18nPlugin` 与 `WebSsrPlugin` 接入各自自报面板：`business` 覆盖 Procedure / Task / Mesh 业务调用链路。
  - `http_client` 记录脱敏出站目标、状态码、重试次数与耗时；`outbox` 覆盖通知写入与领域事件入队。
  - `i18n` 记录语言协商来源并预警缺失翻译键；`web_ssr` 记录 SSR 渲染耗时、HTML 体积与降级预警，并经 `SsrDocumentHook::BodyEnd` 携带 `csp_nonce` 自动注入调试条。

- **调试条单独校验查看权限**。在非开发环境必须注册授权器或 `DebugBarPlugin::with_access_check`，打开 `allow_anonymous_in_dev` 会拒绝启动。激活、会话切换和撤权后的检查见[调试条](crates/plugins/docs/DEBUG-BAR.md)。

- **CLI 运维协议增强、`ServiceUnitExtras` 模板扩展与长连接路由导出（`kxed-core`、`kxed-cli-ops`、`kxed-plugins`、`kxed`）**。
  - `drain --resume` 新增可选 `--allow-shutting-down` 标志（默认不传时 HTTP 409 仍以退出码 69 失败以保持兼容；传 `--allow-shutting-down` 时 HTTP 409 返回退出码 0 并在输出记录中标注 `shutting_down = true`、`resumed = false`）。
  - CLI 新增全局 `--config-dir <DIR>` 与 `--env-file <PATH>` 选项（及 `ConfigLoader::env_file` 与引导环境变量 `KXED_ENV_FILE`，文件不存在时 fail-closed 报错；`setup`/`install`/`service` 保留自身写入 unit 的 `--env-file` 语义不冲突）。
  - `kxed_cli_ops::unit` 新增 `ServiceUnitExtras`（支持多 `EnvironmentFile`、`LoadCredentialEncrypted`、`ConditionPathExists`、`After`/`Wants`、`Environment`、`ExecStart` 覆写、`StandardOutput`/`StandardError`/`SyslogIdentifier`、`LimitCORE` 等）、`ServiceUnit::render_with_extras` 与 `is_plain_template_path`（允许 `%i` 与可选 `-` 前缀），保持 `ServiceUnit::render` 默认输出不变。
  - `RouteInfo` 新增 `long_lived` 标记与 `.long_lived()` 构造器（`RouteInfo::ws` 默认 `true`），`MeshPlugin` 实现 `Plugin::routes` 暴露 `/_mesh/v1`，`LivecellPlugin` 将 `{endpoint}/stream` 标为 `long_lived`，`routes --json` 新增 `long_lived_routes` 供反代自动生成长连接配置。

- **时间工具增强：IANA 业务日切分、RFC 9110 HTTP-date 与微秒级 RFC 3339 互转（`kxed-utils`）**。
  - `kxed::utils::time` 新增 `BusinessDay`（基于 IANA 时区的日期串/紧凑日期码/夏令时安全起止区间/同日判定，非法时区返回 `TimeError::InvalidTimeZone`）、`format_http_date` / `format_http_date_unix_secs` / `parse_http_date`（复用 `httpdate`），以及 `now_unix_micros_i64`、`truncate_micros`、`system_time_{to,from}_unix_{secs,micros}`、严格 `parse_rfc3339`、`format_rfc3339_utc` 与 `format_rfc3339_utc_secs`。

- **`utils-crypto` 主包透出、流式 SHA-256、有界流式解压与 `AppKeyRing` 一体化轮换加解密（`kxed-utils`、`kxed-core`、`kxed`）**。
  - `kxed` 主包新增 `utils-crypto` feature（透出 `kxed::utils::crypto`）；`kxed_utils::crypto` 新增流式 `Sha256Hasher`（支持分块 `update`、`io::Write`、`finalize` / `finalize_hex` / `finalize_reset`）。
  - `kxed_utils::codec` 新增基于 `flate2` 的防 zip-bomb 有界流式解压 `gunzip_bounded` 与 `inflate_bounded`（错误类型 `CompressionError`，拒绝超限、损坏与尾部多余字节）。
  - `AppKeyRing` 新增 `encrypt_secret` / `encrypt_secret_with_aad`、`encrypt_secret_once` / `encrypt_secret_once_with_aad`（拒绝已带 `kxed:v1:` 前缀的输入防二次加密）、`decrypt_secret` / `decrypt_secret_with_aad`（自动遍历主备密钥轮换）与 `decrypt_secret_or_plaintext` / `decrypt_secret_or_plaintext_with_aad`（兼容历史明文），并公开 `is_encrypted_secret`。

- **URL 友好 ID 编解码、反枚举混淆与规则短码（`kxed-utils`：`id`）**。在 `kxed::id` / `kxed_utils::id` 中新增对外短 ID 与混淆能力，替代暴露递增主键或原始长整数：
  - `SnowflakeId` 新增 `to_base36`/`to_base62`/`to_crockford32`/`to_base58`、`to_obfuscated_*`、`to_sqid` 与 `to_prefixed` 及对应解析方法。
  - 新增 `IdObfuscator`（2–64 位可配置 6 轮 Feistel 置换，按 key 与 namespace 隔离，消除同毫秒前导公共前缀并防顺序枚举）、`RadixCodec`（配合 `IdAlphabet` 支持 Base36、Base62、Crockford Base32 `I/L/O/-` 规范化、Base58、无易混淆字符集及定长短链码）与 `SqidCodec`/`SqidOptions`（多整数编码、keyed alphabet、最小长度、blocklist 与规范重编码校验）。
  - 新增 `PrefixedId` / `PrefixedIdCodec` / `IdFormat`（`<prefix>_<encoded>` 类型前缀标识，支持 `Display`/`FromStr`/`Serialize`/`Deserialize`）、`ShortCodeGenerator`/`ShortCodeOptions`/`random_short_code`（CSPRNG 拒绝采样生成 6–32 位无易混淆字符短码），以及 `serde_{base36,base62,crockford32,obfuscated_base36,obfuscated_base62,sqid}` 与 `serde_opt_*` 模块。

### 变更

- **`MeshScopeError` 加 `#[non_exhaustive]`（`kxed-plugins`：`mesh`），破坏性变更**。应用里对它的 `match` 要带通配分支。
- **内置删除被拒绝时原因留在弹窗里（`kxed-livecell`：`fly::resource`、`sdui::actions`）**。列表、详情与编辑页的删除遇到冲突、无权、输入不合格或结果未确认时，弹窗不关，原因写在弹窗里，不再弹通知。系统故障与记录已不存在的处理不变。所有弹窗的错误提示从标题下移到说明之后、正文之前。
- **统计卡换新样式（`kxed-livecell`：`sdui::widgets`、`web`），破坏性变更**。
  - 所有页面：新增 `Stat::badge(label, color)` 提醒标签。缺数据显示 `-`（非有限数字原来显示 `—`），声明的趋势图画虚线。
  - Fly 后台：`Stat::color` 只作用于图标块与迷你图，数值一律正文色，`trend` 不再给整张卡上色。卡片圆角 12，图标块移到右上角，涨跌变成说明行里的浅底标签，迷你图高 40、末根柱与末点用实色。`Stat::amounts` 每项一行、18px。卡宽约 200px 以下去掉图标并缩小数字，36rem 以下统计卡组排两列，长金额与多币种占整行（直接放进 `Grid` 的卡也一样），卡片最小列宽由 12rem 改为 11rem。后台之外的卡片外观不变。见[统计卡片和图表](crates/livecell/docs/SDUI-CHARTS.md#统计卡片和图表)。
- **Fly 后台的表格、分节与仪表盘部件改画灰底区块（`kxed-livecell`：`sdui::table`、`sdui::layouts`、`sdui::widgets`、`fly::resource`、`web`），破坏性变更**。见[灰底区块](crates/livecell/docs/SDUI-LAYOUT.md#灰底区块)。
  - 新样式只在 `.kxed-fly` 内生效，写在 `block.css`、`table.css`、`stat.css` 三个每页加载的文件里。后台之外单独使用的 `Table`、`Section`、`Stat` 与部件保持原来的外观、行高与留白。自定义方法见[后台外观层](crates/livecell/docs/SDUI-DESIGN.md#后台外观层)。
  - 独立表格、最外层 `Section` 与 `Tabs`、仪表盘部件和详情页关联子表的外框改为灰底、圆角 12，标题带、页签条、页脚与分页条在灰底上，正文是白面板。灰底只有一层，弹窗、抽屉、卡片和分步表单里不画。正文全是子 `Section` 或部件时，每个各是一张白面板。
  - 整页表单最多一个带标题的区块时是一块灰底容器，底栏是最下面的一条，高度同分页条；只有字段的表单也是灰底加一张白面板。有两个及以上时每个区块各是一块灰底容器，间距 16，按钮在贴底的保存栏里。分步表单、弹窗与抽屉里的表单不变。
  - 详情页只有一张关联子表时不再出页签，标题带写表格图标与关联名称，按 `role="tab"` 或 `data-kxed-relation` 查找它的测试要改；多张子表的页签排在标题带里。框架自带的详情分节（审计日志、请求记录、用户）都带图标。
  - `Section` 可以当部件用，直接放进 `Widgets`、`header_widgets` 与仪表盘；新增 `Section::icon(icon)`，部件外壳与 `TableWidget` 同样有 `icon(icon)`，图标在标题文字前。`ChartWidget` 与 `GaugeChart` 有标题时默认按图表类型带图标，`.icon(..)` 可换；放在带图标的分节里时不加默认图标。图下「查看数据」入口改用折角箭头。分节部件加载中与失败时标题带与有数据时相同。两张图并排放在一个标题下的写法见[一个标题下并排几张图](crates/livecell/docs/SDUI-CHARTS.md#一个标题下并排几张图)。
  - 图表暗色主题的网格线调亮到能看清（`--kxed-dark-4`）。饼图与环图外侧放不下扇区标签时，名称和数值改写在图例里。见[统计卡片和图表](crates/livecell/docs/SDUI-CHARTS.md#统计卡片和图表)。
  - 表格工具条固定两行：第一行标题与末尾侧操作，第二行筛选与已生效条件标签。列表页的搜索框在第二行开头，页签排在页面标题下、容器外；独立使用的表格搜索框在第一行，页签在白面板里或标题带上。`TableHook::TabsBefore`、`TabsAfter` 随页签移动，筛选标签的两个钩子移到筛选行里。筛选栏按钮顺序改为高级入口在前、「重置」在后，高级入口的默认文案改为「高级筛选」。
  - 后台里默认密度的表格数据行高 48、表头 40，左右留白 16；表头白底，汇总行白底、只加粗。36rem 以下堆叠的表格每条记录是一张白面板，列名在左、取值在右，汇总行同样排成带列名的卡片，表头的排序入口画成按钮。卡片标题（`record_title` 列）排在最上面，没有操作的行不留空行，搜索框与只剩图标的「筛选」键占一行，其余按钮另起一行。
  - 后台里多币种金额一种币种一行，合计行也是；正在排序的列名变色，能排的列一直显示双箭头，箭头画在表头格的留白里，不占列宽（紧凑密度除外）；空表的长列名折行。`MultiMoneyColumn::summarize` 有两种以上币种时，合计格的 HTML 改为每个币种一个 `.kxed-table-summary-part`，按整串文字查找「A / B」的测试要改；后台之外看起来不变。`Column` 新增公开字段 `summary_parts`。
  - 列表页的表格默认带标题「全部」加资源名，并用作表格的可访问名称；新增 `ListPage::table_heading(heading)` 改写它，传空串不显示。删除 `ListPage::header_widgets_below_filters()`：`header_summary` 与 `header_widgets` 的部件固定排在页签之后、表格容器之前，`ListPage::filters_above_widgets()` 让筛选排到部件之上。
  - 新增变量 `--kxed-block-bg`、`--kxed-block-inset`、`--kxed-block-radius`、`--kxed-block-header-height`、`--kxed-block-toolbar-height` 与 `--kxed-muted-strong`。`--kxed-table-head-bg` 等表格与指标卡变量在 `.kxed-fly` 上有后台自己的取值，后台里用 `PanelTheme::token` 改，或在应用样式里写到 `.kxed-fly` 上，只写在 `:root` 上不生效。
- **图表的图例与条形图类目名显示完整（`kxed-livecell`：`sdui::widgets`、`web`）**。图例放不下时换行，不再翻页；条形图的类目名放不下时折行或斜排截断，不再略过中间的。多占的高度加在图表下方，图表会比声明的 `height` 高；后台里一个标题下并排的图表，「查看数据」仍在面板底部对齐。要保留翻页图例，用 `option_patch` 把 `legend.type` 设为 `scroll`。见[统计卡片和图表](crates/livecell/docs/SDUI-CHARTS.md#统计卡片和图表)。
- **第三方登录与 Passkey 要注册验证器才能使用（`kxed-plugins`：`identity`），安全修复，破坏性变更**。统一身份的标准路由此前不在服务端核对第三方登录和 Passkey 的结果，挂载了标准路由且没有关掉 `credentials.oauth` 或 `credentials.passkey`（缺省都开）的应用受影响。Fly 后台自带的 Passkey 与单点登录、`without_routes()` 且没有自己调用相关服务方法的应用不受影响。新增 `OAuthVerifier` 与 `PasskeyVerifier` 接口，外部身份、公钥和计数只取自它们的结果，用 `IdentityPlugin::with_oauth_verifier` 与 `with_passkey_verifier` 注册。没有验证器时不挂载这几个端点，也不匿名放行。默认实现是 `OAuthClientVerifier`（特性 `auth-oauth`）和 `WebauthnPasskeyVerifier`（特性 `auth-passkey`）。OAuth 回调只收 `code` 与 `state`，发起 Passkey 登录不再返回账号的凭据 id，`TelegramVerifyInput::VerifiedProfile` 已删除。迁移与自查见[升级指南](docs/how-to/UPGRADING.md#第三方登录与-passkey-要注册验证器)。
- **验证码与第三方登录也要过两步验证（`kxed-plugins`：`identity`），安全修复，破坏性变更**。开了两步验证的账号用验证码、OAuth 或 Telegram 登录时，此前直接得到会话，现在与密码登录一样先返回挑战。`login_or_register_with_otp`、`complete_oauth_login`、`login_with_telegram` 的返回类型改为 `LoginOutcome`，`require_mfa_all` 也对它们生效。验证码登录不再接受未验证的手机和邮箱。迁移见[升级指南](docs/how-to/UPGRADING.md#第三方登录与-passkey-要注册验证器)。
- **删除没有读取方的身份配置项与没有调用处的钩子（`kxed-plugins`：`identity`），破坏性变更**。删除 `identity.anti_enumeration`、`identity.policy.realms.<realm>` 下的 `default_locale`、`default_timezone`、`allowed_redirect_origins`，以及 `IdentityHooks::on_user_created_in_tx`、`on_user_erased_in_tx`。`credentials.totp.required_for_roles` 非空时启动失败，按角色强制两步验证目前没有实现。迁移见[升级指南](docs/how-to/UPGRADING.md#统一身份的配置与钩子)。

- **Realm 级 `re_registration` 开始生效（`kxed-plugins`：`identity`），破坏性变更**。按被删账号所属 Realm 的规则、全局规则、`erasure.default_re_registration` 依次取值。`IdentityPolicy::re_registration_policy_for` 增加首个参数 `realm_id`。迁移见[升级指南](docs/how-to/UPGRADING.md#统一身份的配置与钩子)。

- **紧急吊销 Realm 时一并吊销 API key（`kxed-plugins`：`identity`），破坏性变更**。`emergency_revoke_realm` 与 `SqlIdentityStore::revoke_realm_all_before_in_tx` 在同一事务里把该 Realm 用户名下有效的 API key 置为已吊销，此前这些 key 仍可使用。签发途中账号被停用、改密或吊销时，`issue_api_key` 吊销刚建的 key 并返回 `conflict`（HTTP 409）。用 key 的脚本和机器账号要重新签发。返回值仍是受影响的用户数。迁移见[升级指南](docs/how-to/UPGRADING.md#紧急吊销与游客清理按-realm-生效)。

- **过期游客按 Realm 分开清理（`kxed-plugins`：`identity`），破坏性变更**。此前按 `default_realm` 的 `expire_cleanup_days` 删除全部 Realm 的游客。现在 `identity-cleanup` 遍历 `identity.policy.realms` 与 `default_realm`，各用各的天数，天数为 0 的不清理，没写进配置的 Realm 也不再清理。`IdentityStore::purge_expired_guests` 与 `SqlIdentityStore::purge_expired_guests_in_tx` 增加 `realm_id` 参数。内存后端清理游客时一并删除凭据，与 SQL 后端一致。迁移见[升级指南](docs/how-to/UPGRADING.md#紧急吊销与游客清理按-realm-生效)。

- **严格的路由授权声明检查覆盖主路由表的组、域名组与挂载路由，并真正阻止启动（`kxed`：`http`），破坏性变更**。迁移见[升级指南](docs/how-to/UPGRADING.md#路由授权声明在启动时检查)。
  - 调用 `Router::require_route_auth_decls()` 后，有 HTTP 路由缺声明、动作 ID 为空或公开理由为空时，`App::start` 与 `config check` 都失败，一条报错列出全部有问题的路由。此前只有 `Router::into_http` 会拒绝。`App::http_listener` 与插件 `register_http_listener` 的独立监听不在检查范围内。
  - `group`、`host`、`hosts`、`host_from_config`、`host_pattern` 闭包里的路由，以及 `nest_http`、`merge_http`、`map_http`、`App::http_router` 挂进来的 `CoreRouter` 路径，都进 `route_auth_decls()` 清单。域名组的路径前带域名。
  - `require_route_auth_decls()` 只在顶层 `Router` 上，写在组的闭包里编译失败。此前在组内调用没有效果。
  - 紧跟在 `group`、`host`、`ws`、`fallback` 后面的声明是启动错误，不再标到更早的路由上。`resource` 后面的声明标记这次登记的全部动作。
  - `CoreRouter` 新增 `paths()`，按字典序列出已登记的路径。

- **删除账号、签发 API key 和修改提现 PIN 要先完成近期验证（`kxed-plugins`：`identity`），破坏性变更**。标准路由 `/account/delete`、`POST /api-keys` 和账号已有 PIN 时的 `/pin/set`，在会话没有近期验证时返回 403 `recent_auth_required`，没有确认手段的游客删除账号除外。`/recent-auth/confirm` 新增 `otp_code` 与 `identity_id`，没有密码和两步验证的账号用发到本人已验证手机或邮箱的验证码确认。迁移见[升级指南](docs/how-to/UPGRADING.md#删号签发-key-与改-pin-要求近期验证)。

- **添加登录手段要先完成近期验证（`kxed-plugins`：`identity`），破坏性变更**。`/totp/begin`、`/passkey/register` 和自助的 `/identities/bind`、`/identities/unbind`、`/identities/primary`，在账号有密码、两步验证或已验证的手机、邮箱时，要求会话近期验证过，否则返回 403 `recent_auth_required`。一样都没有的账号不受影响。此前拿到会话的人可以加上自己的验证器或邮箱，再用它通过近期验证。迁移见[升级指南](docs/how-to/UPGRADING.md#删号签发-key-与改-pin-要求近期验证)。

- **未验证的手机和邮箱不能用来重置密码（`kxed-plugins`：`identity`），破坏性变更**。`/password/reset` 遇到未验证的标识返回 404，与账号不存在相同。迁移见[升级指南](docs/how-to/UPGRADING.md#删号签发-key-与改-pin-要求近期验证)。

- **提现 PIN 输错达到 `max_failures` 后开始退避（`kxed-plugins`：`identity`），破坏性变更**。`verify_withdrawal_pin` 与 `/pin/verify` 此前不限次，现在按登录的阶梯等待，期间返回 `rate_limited`（HTTP 429）。失败数与登录分开，只在本进程内累计，同时提交的请求也逐个计数。`credentials.withdrawal_pin.max_failures` 写成 `0` 时启动失败。迁移见[升级指南](docs/how-to/UPGRADING.md#删号签发-key-与改-pin-要求近期验证)。

- **基础层把标题与段落的外边距归零（`kxed-livecell`：`web`），破坏性变更**。`h1` 到 `h6`、`p`、`dl`、`dd`、`figure` 默认没有外边距。应用手写的内容（说明文字、自定义页面、富内容展示区）需要段落间距时，在自己的类上写 `margin`。

- **带 `kxed-` 类名的列表与按钮不再用浏览器默认外观（`kxed-livecell`：`web`），破坏性变更**。`ul`、`ol` 没有项目符号与缩进，`button` 没有边框与底色。自己的元素借用了 `kxed-` 类名又需要默认外观时，补 `list-style`、`padding`、`border` 与 `background`。

- **手机横屏不再自动放大字号（`kxed-livecell`：`web`）**。`text-size-adjust` 在任意视口宽度下都生效，按放大后字号做的横屏截图要重做。

- **基础样式只在 `livecell.css` 声明一份（`kxed-livecell`、`kxed-plugins`：`web`、`assets`）**。控件字体、默认焦点环、盒模型、表格边框合并、占位文字颜色，以及列表、按钮、标题和段落的归零不再由各组件样式重复。单独引用组件样式文件的页面须同时加载 `livecell.css`。用默认样式清单的页面外观不变，只有键值字段出错时输入框占位文字改为危险色。

- **布局容器的 `min-width: 0` 移到组件样式（`kxed-livecell`：`web`）**。声明从 `foundation` 层移到 `components` 层（`layouts.css` 与 `widget.css`），优先级是单个类。不分层的应用样式照旧能覆盖。

- **通知默认停留 5 秒，带动作的通知不自动消失（`kxed-livecell`：`sdui`、`web`）**。`Notification::duration` 传入短于 5 秒的时长按 5 秒，带按钮或链接的通知只能由用户关闭。按旧时长等待通知消失的用例要改。

- **复制与乐观更新的提示改了停留规则（`kxed-livecell`：`web`）**。复制成功与重连提示停留 5 秒，指针或键盘焦点停在上面时暂停；复制失败与回滚提示不再自动消失，要用户关闭。等待它们消失的用例要改成点关闭。

- **可搜索下拉按 Enter 不再选中第一个可见选项（`kxed-livecell`：`web`、`sdui`），破坏性变更**。`Select` 搜索框里要先用方向键高亮选项再按 Enter，依赖「输入后直接回车」的用例要补一次方向键。浮层收起时 Enter 保持输入框的原生行为。`Cascader` 搜索框没有高亮项且浮层打开时，Enter 不再提交外层表单。

- **密码与密钥的显示键进入 Tab 序，名称固定（`kxed-livecell`：`sdui`、`fly`），破坏性变更**。
  - Tab 从密码框先走到显示键，再到下一个控件，按 Tab 次数走表单的用例要改。
  - 可访问名固定为「显示」加字段称呼，开合状态只由 `aria-pressed` 表达。按「隐藏」名称查找的测试要改为查 `aria-pressed`。
  - `AccountInput::reveal_labels(show, hide)` 换成 `reveal_label(name)`，用默认名称时直接删掉调用。
  - 文案 `sdui-password-show` 带 `{ $label }`，覆盖过它的应用要补上。`sdui-password-hide`、`fly-account-password-show`、`fly-account-password-hide` 已删除，对应的覆盖不再生效。

- **行内按钮与折叠开关的可访问名带上条目名（`kxed-livecell`：`sdui`、`fly`），破坏性变更**。
  - 范围是 `Repeater`、`Builder`、`KeyValue`、上传列表、个人访问令牌列表，以及表格行内的上移、下移、展开行和树开合按钮。表格取这一行主列的文字，主列为空时用行主键，行选择框同样。
  - 按完整按钮名查找的测试（例如 `Remove`、`Move up`、`Clone`、`Toggle item`）要改为带条目名的名称，或按前缀匹配。
  - 覆盖过 `sdui-repeater-toggle-item`、`sdui-builder-toggle-block` 的应用要在文案里加 `{ $item }`。`sdui-clone` 与 `sdui-key-value-remove` 已删除，改覆盖 `sdui-clone-item` 与 `sdui-remove-item`。

- **必填、说明与错误接到能读出它们的元素上（`kxed-livecell`：`sdui`），破坏性变更**。
  - `CheckboxList`、多选 `ChipGroup`、多选 `ToggleButtons` 的单个勾选框不再带 `required` 与 `aria-required`，必填在整组说明里读一次。按这两个属性查找的样式或测试要改。
  - 单选 `ToggleButtons` 与 `ChipGroup` 的容器角色由 `group` 改为 `radiogroup`，按 `role="group"` 查找的要改。单选组的必填写在 `radiogroup` 上。
  - `Transfer` 与日期、时间、区间的触发按钮用仅读屏可见的说明读出必填。
  - 出错字段的 `aria-describedby` 同时列出错误与帮助文字。

- **`data-livecell-ignore` 区域里的输入不再记为有改动（`kxed-livecell`：`web`）**。其中控件的 `input`、`change` 不会让弹窗和所在表单进入未保存状态。放在这种区域里的自写组件，要通过区域外的隐藏字段上报改动。

- **整行可点的表格，没有列能承载链接时调试构建直接报错（`kxed-livecell`：`sdui`、`fly`）**。声明了 `record_url` 或 `record_action` 却没有一列能承载链接，或主列自带 `.url()` 时，调试构建渲染到有地址的行会 panic，信息里写明表名、列名与改法；发布构建行为不变。升级时去掉主列的 `.url()`，或给名称列加 `.record_title()`；列全是可编辑列或动作列的 Fly 列表让 `should_show_view_row_action()` 返回 `true`。

- **`StatWidget` 在仪表盘里默认占满整行（`kxed-livecell`：`sdui`、`fly`）**。原来默认占 1 列。单指标卡要并排时写 `.column_span(1u8)`，为统计卡组手写的 `.column_span(12)` 可以删掉。`stat_fn` 生成的卡片仍占 1 列。

- **读屏辅助带来的新增文案键（`kxed-livecell`：`sdui`、`fly`）**。自带整套语言文件的应用要补上：`sdui-tabs-errors`、`sdui-item-position`、`sdui-move-up-item`、`sdui-move-down-item`、`sdui-clone-item`、`sdui-download-item`、`sdui-table-row-control`、`sdui-upload-started`、`sdui-upload-completed`、`sdui-code-editor-leave-hint`、`sdui-richtext-source-keys`、`fly-api-tokens-revoke-item`、`sdui-time-hour`、`sdui-time-minute`、`sdui-time-second`。

- **整行可点的表格，主列外观与点行行为改了（`kxed-livecell`：`web`）**。应用无需改代码；按旧外观做的截图、走查和点行用例要重做。
  - `record_url`、`record_action` 所在的主列由链接色改为单元格文字色、中等字重（`--kxed-font-weight-medium`），悬停该行或键盘焦点在行内时出下划线。列的 `url` 仍是链接色。
  - 主列单元格渲染成行标题 `<th scope="row">`。按 `td` 选主列单元格的自定义样式或测试需要改。
  - 表里已有选中项时，点行改为切换这一行的勾选，不再跳转或执行行动作。树形表里半选的父行、收起的子行和别的页上的选中项都算。一行都没选中时照旧，链接、按钮、开关与勾选框所在格子的行为不变。
  - 主列被列设置或标签页收起后，整行链接改落到第一个能承载它的列。操作日志列表的主列改为对象列，固定显示。
  - 按住 Cmd 或 Ctrl 点行、中键点行，在新标签页打开主列链接；`record_action` 的行不受理。
  - 点不可跳转的行留下的标记由悬停底色改为浅橙色，勾选行保持选中色。

- **操作日志列表去掉行尾「查看」（`kxed-livecell`：`fly`）**。点行进详情，按「查看」链接查找的测试与走查要改。

- **Livecell 前端源码集中到 `crates/livecell/web/`（`kxed-livecell`：`web`、`assets`；`xtask`）**。TypeScript、样式、手写脚本、图标和前端测试都在这个目录，`vp run bundle` 打包并原样复制到 `crates/livecell/assets/`。脚本文件名和页面外观不变，只用公开接口的应用无需改动。
  - `assets/` 只放构建产物与第三方文件。来源重名，或文件在 `web/src/` 里找不到来源时，构建报错。`cargo xtask code-shape` 改为检查 `web/src/` 下的样式。
  - 推送改动包含 `crates/livecell/web/` 时，钩子在该目录运行 `vp check`。远端 CI 另跑前端测试，并核对重新打包的结果与仓库一致。
  - 内置浏览器插件按组件拆分，注册名随之改变：`kxed:picker-keys` 拆成 `kxed:select-keys` 与 `kxed:calendar-keys`，`kxed:custom-color-time` 拆成 `kxed:color-picker` 与 `kxed:temporal-picker`，`kxed:custom-slider-number` 拆成 `kxed:slider` 与 `kxed:number-input`。所在的脚本文件和页面行为不变。
  - 运行时与 SDK 的内部成员改为 `#` 私有，页面脚本读不到，例如 `$kxed.hooks`。`$kxed`、`$kxed.request` 与 `$kxed.fields` 不能再添加或改写属性，`window.Kxed.viewPatcher` 返回的实例不能再添加属性。
  - `$kxed` 可以直接写进 `x-data`，此前会因调用栈溢出报错。Alpine 不再代理 `$kxed`、视图补丁器和 `window.Kxed.clients` 的实例，界面要随客户端状态变化时用 `onState` 订阅。

- **远端 CI 检查客户端 npm 包和 Vite 插件产物（仓库 CI）**。`@kxed/fluent`、`@kxed/solid` 与 `@kxed/game-*` 在 CI 里构建、类型检查并跑测试。Vite 插件另检查格式、lint 和测试，并核对重新打包的结果与仓库一致。使用框架的应用无需改动。

- **内置样式写进 `@layer`，应用样式总是优先（`kxed-livecell`：`web`、`assets`；`kxed-plugins`：`settings`；`xtask`）**。迁移见[升级指南](docs/how-to/UPGRADING-STYLES.md#内置样式进入层叠层)。
  - 层顺序为 `foundation, components, patterns, shell`。页面外观不变。
  - 应用样式不进层，普通声明不论选择器权重和加载先后都优先于内置样式。`a {}`、`button {}` 这类宽选择器会改到内置组件，要限定范围。带 `!important` 时相反，内置样式里的会赢。
  - 筛选条件生效时，「高级筛选」按钮若被禁用或忙碌，会显示对应外观，此前仍是启用外观。
  - `cargo xtask code-shape` 检查每个样式文件首行的层顺序声明，并拒绝未登记的层外规则。token 与逻辑方向检查改为按整条声明判断，值换行时也能查到。

- **内置样式按组件重新分文件，删除没有组件输出的旧类（`kxed-livecell`：`web`、`assets`、`page`、`sdui`），破坏性变更**。页面外观不变。迁移见[升级指南](docs/how-to/UPGRADING-STYLES.md#内置样式文件与旧类的变更)。
  - `fly-polish.css`、`fly-enhancements.css`、`uploads.css` 不再存在，新增 `input.css`、`tag.css`、`button-variants.css`。在 `livecell.assets.local_dir` 里放了同名覆盖文件，或自己按文件名引用它们的应用要改。
  - `layouts.css` 改为每页都加载，不再由分节、分组和折叠面板按需登记。
  - `Builder` 的样式移到 `collection.css`，随字段登记。`Spoiler`、`Cascader`、`Transfer` 的样式移到 `spoiler.css`、`cascader.css`、`transfer.css`，同样随组件登记；按文件名逐个引用样式的应用要补上。
  - 外部前端页的 `__theme.css` 不再包含按钮变体与 `.kxed-link` 的颜色规则。
  - 删除 `.kxed-density-compact`、`.kxed-topbar-clock*`、`.kxed-table-cell-numeric`、`.kxed-table-cell-money`、`.kxed-table-cell-time`、`.kxed-expired`、`.kxed-expired-panel`、`data-kxed-surface-force` 与两段 `kxed-scroll-shadow-*` 关键帧。应用自己用了这些名字的，样式不再生效。
  - 选择器触发框的外框移到 `input.css`，开关文案的排布移到 `components.css`，链接颜色移到 `buttons.css`。使用默认样式清单的页面不用改。

- **组件的高度、内边距与外框可以在外层容器上用变量调整（`kxed-livecell`：`web`、`assets`），破坏性变更**。名单与默认值见[用变量调整组件](crates/livecell/docs/SDUI-DESIGN.md#用变量调整组件)，迁移见[升级指南](docs/how-to/UPGRADING-STYLES.md#组件变量改由外层赋值)。没有写过这些变量的应用外观不变。
  - 按钮 `--kxed-button-height`、`--kxed-button-font-size`，输入框 `--kxed-input-border`、`--kxed-input-bg`、`--kxed-input-min-width`，容器 `--kxed-surface-pad`、`--kxed-card-pad`、`--kxed-collapse-pad-x`、`--kxed-collapse-column-gap`、`--kxed-widgets-track`，以及徽章、`Alert`、通知和 JSON 视图的变量。
  - 表格 `--kxed-table-pad-x`、`--kxed-table-pad-y` 调单元格留白，盖过密度档，列表与带框详情列表同样读它们。`--kxed-table-border`、`--kxed-table-radius`、`--kxed-table-inner-radius`、`--kxed-table-frame-bg` 画表格外框。
  - 后台外壳 `--kxed-sidebar-width`、`--kxed-sidebar-collapsed`、`--kxed-sidebar-gap`、`--kxed-navigation-gap`、`--kxed-panel-gap`，导航图标 `--kxed-nav-icon-color`、`--kxed-nav-icon-hover`、`--kxed-nav-icon-active`，页面标题 `--kxed-page-heading-font-size`、`--kxed-page-heading-line-height`，租户切换器 `--kxed-tenant-trigger-*`。
  - 组件自己不再声明这些变量，应用样式用 `var()` 读取时要带默认值。
  - 删除 `--kxed-offline-notice-block-size`，断线条的高度改用 `--kxed-alert-block-size`。

- **栅格、列表网格与详情按所在容器的宽度分列（`kxed-livecell`：`web`、`sdui::layouts`、`sdui::infolist`），破坏性变更**。页面里看 `body`，抽屉与弹窗里看正文区，窄抽屉里的详情和卡片列表不再按窗口宽度挤成多列。迁移见[升级指南](docs/how-to/UPGRADING-STYLES.md#栅格按容器宽度分列)。
  - `body` 成为名为 `kxed` 的尺寸容器，它的 `overflow` 与背景不再传给窗口。
  - 横排详情的标签列宽度由同列最长的标签决定，上限 12rem，同列的值左缘对齐。写了 `label_width` 的详情宽度不变。
  - 交替时间线在窄抽屉里收成单栏，标签列上限 12rem。
  - 删除 `split.css`，规则在 `layout.css`。

- **字段出错的外观由错误行决定（`kxed-livecell`：`sdui::fields`、`sdui::account`、`web`），破坏性变更**。`.kxed-field` 的直接子元素里有一条没有 `hidden` 的 `.kxed-error`，控件就换成危险色。字段外壳不再输出 `kxed-field-invalid` 类。迁移见[升级指南](docs/how-to/UPGRADING-STYLES.md#字段错误态与原生控件颜色)。
  - `Repeater`、`Builder` 这类外层字段报错时，里面没有出错的字段不再一起变红。
  - `Select`、`TreeSelect` 与 `Cascader` 的占位文字出错时与文本框一样变危险色。代码编辑器出错时外框变红，代码保留语法配色。
  - 没有 kxed 类名的原生勾选框、单选框、滑块与进度条使用主题主色。
  - 应用自己写在表格单元格里的 `kxed-input`、`kxed-select`，在没有可编辑列的页面上也有外框。

- **对话框与背景滚动锁（`kxed-livecell`：`web`、`sdui::overlay`、`sdui::table`），破坏性变更**。迁移见[升级指南](docs/how-to/UPGRADING-STYLES.md#弹窗打开时锁定背景)。
  - 「离开前确认」与「改动过多」对话框改用原生 `<dialog>`。打开期间整个页面停用，包括通知上的按钮。`role="alertdialog"` 从面板移到根元素。点「离开」后对话框立即消失。
  - 背景滚动锁由样式按弹窗上的 `data-kxed-open` 判断，根元素不再写 `data-kxed-scroll-lock`。

- **查询筛选的列数与对齐（`kxed-livecell`：`sdui::table`、`web`）**。同一列的控件左缘对齐，标签列宽由内容决定，最长 7rem。容器窄于 36rem 时固定为单列，指定两列或搜索框占位较长时不再挤出窄列。改过这一区列宽的应用样式见[升级指南](docs/how-to/UPGRADING-STYLES.md#栅格按容器宽度分列)。

- **`--kxed-text` 与 `--kxed-border` 登记为颜色（`kxed-livecell`：`web`）**。脚本读取它们时直接得到当前配色下的颜色。页面里某个子树单独设置 `color-scheme` 时，这两个变量沿用根元素的配色，需要局部换档时在该子树上重新声明这两个变量。

- **组件的开合、切换与本地过滤改由浏览器组件完成（`kxed-livecell`：`sdui`、`web`）**。页面属性里只剩方法调用与只读状态，文案、选项文字和检索串写在 `data-*`。发版时已经打开的页面要刷新，见[升级指南](docs/how-to/UPGRADING-STYLES.md#组件交互与页面脚本配套)。
  - 覆盖下拉、自动完成、级联、树选择、日期时间与颜色选择、表格筛选下拉，以及页签、提示关闭、条目与分节折叠、密码显隐、配色切换、勾选列表搜索、`Spoiler`、全局搜索框、子菜单悬停、侧栏收起键与 Markdown 工具栏。
  - 新增组件 `kxedAlert`、`kxedCollectionItem`、`kxedReveal`、`kxedTabs`、`kxedThemeSwitch`、`kxedOptionFilter`、`kxedFold`。直接使用这些组件、没有面板外壳的页面会多加载 `kxed-sdui-components.js`。
  - `kxedMarkdown` 的 `insert` 改收事件对象，标记写在按钮的 `data-kxed-md-*` 上。

- **`visible_when` 在浏览器与服务端的判断统一（`kxed-livecell`：`sdui::schema`、`web`），破坏性变更**。条件以 JSON 写在 `data-kxed-when` 上，由新的 `$when` 求值，不再拼成 Alpine 表达式。每种取值的新旧结果见[升级指南](docs/how-to/UPGRADING-STYLES.md#本地显隐条件的取值规则)。
  - 只改变浏览器显隐的取值：不分大小写与首尾空白的 `true`、`on`、`yes` 算真；数组不算真，也不参与数值比较；`"0x10"` 不算数字；`filled()` 对 `[""]` 成立、对 `{}` 不成立；`eq(false)` 对 `null` 成立；数组与字符串按 `a, b` 比较。
  - 期望值是数字时按数值比较，`eq(1)` 对 `1.0` 与 `"1.0"` 成立，服务端的校验与提交面同样改变。

- **锚点浮层与通知显示期间进入浏览器顶层（`kxed-livecell`：`web`），破坏性变更**。下拉、菜单、日期面板、气泡、问号说明与通知用 `popover="manual"` 显示，不再被带 `transform` 或 `overflow` 的祖先裁切，也不受祖先层级限制，按打开先后叠放。通知在弹窗、抽屉和已打开的浮层之上，可以点击。它们不再写 `z-index`。迁移见[升级指南](docs/how-to/UPGRADING-STYLES.md#浮层与通知进入浏览器顶层)。

- **`hidden` 属性、书写方向与控件位移（`kxed-livecell`：`web`；`kxed-plugins`：`settings-fly`），破坏性变更**。迁移见[升级指南](docs/how-to/UPGRADING-STYLES.md#hidden-属性书写方向与控件位移)。
  - 带 `hidden` 的元素一律不显示，应用样式里的 `display` 压不过它。
  - 从右到左的镜像读新变量 `--kxed-dir`，它取自最近一层的 `dir` 属性。从右到左的页面里嵌一块 `dir="ltr"` 的内容时，里面的折角、阴影、抽屉与开关按从左到右显示。
  - 勾选框、单选框、开关、滑块拇指与窄屏侧栏改用 `translate`、`rotate`、`scale` 定位。
  - 删除 `--kxed-menu-line-box` 与 `--kxed-slider-direction`。
  - 根元素写了 `interpolate-size: allow-keywords`，应用里高度到 `auto` 的过渡在支持的浏览器里会播放。

- **固定的内联样式改成类（`kxed-livecell`：`sdui`、`fly`、`web`；`kxed-plugins`：`livecell-fly`）**。应用启动页、多选分组、半圆进度条、详情的行内条目、批量操作条与金额文本的固定外观写在样式文件里，应用样式可以直接覆盖。新增 `kxed_livecell::fly::APP_LAUNCHER_STYLE`。时区 cookie 脚本的地址改为 `assets/timezone-cookie.js`。迁移见[升级指南](docs/how-to/UPGRADING-STYLES.md#固定内联样式改成类)。

- **统计卡片加载骨架的高度与数值的行高一致（`kxed-livecell`：`web`）**。数值到达时卡片高度不变。

- **领域事件 Outbox 顺序承诺与边界说明调整（`kxed-plugins`：`domain-events`）**。收紧并明确文档口径：正常情况下同键按序投递，前一条晚提交时可能被后一条越过，需要严格先后的消费者须启用版本水位裁决或自行按业务版本号判断；说明存量仅含制表符、全角空格的空白键不保证顺序，以及 MySQL 同键大量积压时认领读取量会随积压增长。见[跨服务领域事件](crates/plugins/docs/DOMAIN-EVENTS.md)。

- **批量操作条换成随内容定宽的卡片（`kxed-livecell`：`sdui`、`assets`、`browser`），破坏性变更**。迁移见[升级指南](docs/how-to/UPGRADING-PAGES.md#组件缺省值与尺寸档变更)。
  - 依次为已选数量、「全选」、竖分隔线、动作与清除选择的关闭键。外壳为 `role="group"`。动作默认从 filled 36px 改为 `Default` compact-sm（26px），危险色为 `Outline`，只有图标的为 lg ActionIcon。进场与浮动条离场有 200ms 缩放过渡。浮动条在场时页面末尾让出它的高度，在弹窗与抽屉正文里改为贴正文底部。浮动条在后台主内容区内定位（居中、行首或行尾），让开侧栏当前宽度。
  - 删除 `ActionBar::sticky()`，默认就是底部浮动。
  - 新增 `ActionBarPosition::BottomStart` / `BottomEnd`、`ActionBar::without_close_button` / `close_on_escape`，`Table` 与 `List` 新增 `without_action_bar_close_button` / `action_bar_close_on_escape`（各带 `_if` 版本）。Escape 清除选择默认关闭。
- **组件缺省值、尺寸档与状态外观调整（`kxed-livecell`：`sdui`、`assets`、`browser`），破坏性变更**。迁移步骤与保持原大小的写法见[升级指南](docs/how-to/UPGRADING-PAGES.md#组件缺省值与尺寸档变更)。
  - 尺寸档：`Badge`、`Spin`、`Slider`、`Pagination`、`Avatar`、`Card`、`Progress`（含 `RingProgress`）与 `Wizard` 的缺省档改为 `Md`，并与 `Tag`、`Chip`、字段里的已选项、取色与日期时间面板、`Infolist`、`Timeline`、`FlowSteps` 一起调整各档几何。表格分页条与列表翻页固定取 `Md`。
  - 浮层与过渡：下拉列表面板（选择器、自动补全、级联、树形选择、取色、时间、Mentions、筛选多选）打开即出现，没有开合过渡。`Popover`、`Popconfirm`、`HoverCard`、菜单、日期面板与账户顶栏面板改为 150ms 淡入淡出，不再缩放或位移，`Tooltip` 为 100ms。过渡 class `kxed-motion-zoom-*` 与 `kxed-motion-slide-*` 已删除，改用 `kxed-motion-pop-*`。新增 `--kxed-duration-popover`、`--kxed-duration-drawer`。浮层外框与菜单分隔线改用 `--kxed-popover-border`。通知栈的层级高于 `Tooltip`。
  - 弹窗与抽屉：`Modal` 圆角 8px、内边距 16px、标题栏 60px，进出场为 200ms 淡入加下滑；`Drawer` 内边距 16px，开合 200ms。两者标题为常规字重，去掉边框与背景模糊。
  - 悬停浮层：`Popover`、`HoverCard` 正文为 md 字号；`Popover`、`HoverCard`、`Popconfirm` 与菜单距触发器 8px。`HoverCard` 缺省打开延时 0、关闭延时 150ms。`Tooltip` 改读 `--kxed-delay-tooltip-open`、`--kxed-delay-tooltip-close`（缺省 0），内边距、行高、箭头与间距调整。菜单禁用项加 0.6 不透明度，危险项与警告项固定用 red-6 与 orange-6。
  - 反馈：`Spin` 缺省只向读屏播报文案，删除 `Spin::silent()`，需要可见说明时调 `tip()`。加载圈一圈 1.2s，`LoadingOverlay` 不再淡入，局部加载遮罩改读 `--kxed-loading-backdrop`。`Skeleton` 缺省带呼吸动画，删除 `Skeleton::active()`，新增 `without_animation()`。`Alert` 缺省不画图标，删除 `Alert::without_icon()`，边框透明、标题加粗。通知缺省停留 5 秒、宽 440px、无边框，指针停在任意一条上时全部暂停，焦点只暂停所在的那一条，离开后按完整时长重新计。通知关闭时整条滑出并淡出，视口边缘不再留下色条，下面的通知平滑补位。`ActionBar` 与 `List` 的批量操作条缺省固定在视口底部浮动。`Affix` 缺省位置为 `FixedEnd(0)`，固定模式层级提到 overlay。
  - 操作与标识：`Badge` 的 `light` 变体不画描边，`dot` 变体的圆点与间距随高度缩放。缺省 gray 的 `Tag` 改为浅灰底黑字。`Indicator` 缺省用主色、无描边，角标圆心压在角上，取值为 0 时也显示；删除 `Indicator::with_zero()`，新增 `without_zero()`。行内代码与代码块圆角 4px、行高 1.55；`Kbd` 为 700 字重、不设最小宽。`Divider` 标签靠边时靠边一侧不画短线。`Link` 下划线用浏览器缺省偏移。`Button`、`ActionIcon` 与关闭键的悬停和按下不再过渡，忙碌时加载圈滑入淡入。
  - 输入框：`TextInput::password()` 与 `SecretInput` 缺省带显示密码键。`PinInput` 缺省接受字母与数字，服务端校验随之放宽，纯数字验证码要写 `numeric()`。`MaskInput` 的掩码占位聚焦时才显示。`TagsInput` 缺省按 Enter 或输入框失焦成标签。`Autocomplete` 聚焦即展开、失焦收起，`min_chars` 缺省 0、`limit` 缺省不限，没有匹配时收起浮层，删除文案键 `sdui-autocomplete-empty`。只读 `NumberInput` 不画步进按钮。`Mentions` 的内边距与行高同 `Textarea`，不能拖拽改高。
  - 选择与开关：`Select`、`Cascader`、`TreeSelect` 下拉最高 220px，前两者的选项内边距和字号随字段档位；悬停底色更浅，禁用选项不透明度 0.35，分组标题右侧带分隔线。可清除的 `Select` 有值时清除键在下拉箭头左侧。`Cascader` 每列固定 200px。`TreeSelect` 缺省画连接线。`Toggle` 拇指中心带圆点。禁用的 `Checkbox`、`Radio`、`Toggle` 连文字一起换禁用色。`Chip` 选中项为主色实心。表格表头全选框与行勾选框共用同一套样式，圆角从 8px 改为 4px，去掉表头独有的悬停边框色。`Slider` 的 `size` 只作用于滑块，禁用时隐藏拇指。`SegmentedControl` 相邻未选项之间有分隔线。`FileUpload` 拖入时的文字颜色调整。
  - 日期与时间：日期类输入框与日期区间筛选不再带日历或时钟图标，删除 `kxed-date-input-section`。时间面板去掉 HH/MM 列头与确认按钮，点面板外或按 Esc 关闭。月历用相邻月份的日期补满整周且可点选，周末为红色，今天不画边框，年面板只列本十年。星期标题英文改为两字母。浮层离输入框 8px。区间快捷预设不再用底色和加粗标出当前项。
  - 下拉选项：已选中的选项不再铺浅主色底、不加粗，单选、自动补全、树形选择与级联末级在行尾画勾，多选仍在行首画复选框。键盘当前项为主色实心白字，级联已展开的上级为浅灰底。`DatePicker` 选完日期缺省关闭浮层，`DateTimePicker` 不关，要保持打开写 `close_on_date_selection_if(false)`。
  - 数据展示：`Infolist` 的 `size` 控制字号与行高。`Stat` 主数值 30px、图标在内容左侧。`Avatar` 缺省灰底，不再按名字取色。`CardSection` 缺省不带内边距，`inherit_padding()` 只补左右内边距，class `kxed-card-section-inset` 改名为 `kxed-card-section-padded`。`RingProgress` 环心缺省留空，`SemiCircleProgress` 缺省线宽 6、标签固定 16px。`Spoiler` 缺省折叠高度 100px、收起态不渐隐。表格表头行与同密度的数据行等高，只有整行可点的行有悬停底色，`caption` 在表格下方。`Tree` 选中行为中性底色、无悬停底色。空状态图标 48px、标题 18px。`Image` 没给尺寸时铺满容器宽度。`Highlight` 与树搜索命中在暗色下用黑字。`Timeline` 缺省圆点为分隔线色。
  - 导航与布局：`Tabs` 删除滑动指示条 `.kxed-tab-ink`，选中页签不加粗。`Anchor` 缺省变体改为 `AnchorVariant::Filled`，链接为 16px 正文色。侧边导航项保留圆角、选中项加粗，去掉内描边，子项缩进 20px。后台侧栏、顶栏与页头为实色背景。`Fieldset` 标题 14px 常规字重并骑在外框线上。`FlowSteps`、`Wizard` 的序号圈与连线、面包屑分隔符外观调整。标题不再收紧字距，删除 `--kxed-tracking-tight`。

- **折叠面板对齐 Mantine Accordion（`kxed-livecell`：`sdui::layouts`、`assets`），破坏性变更**。迁移步骤见[升级指南](docs/how-to/UPGRADING.md#框架一致性与行为语义变更)。
  - 缺省同一时刻只展开一个面板。`Collapse::accordion()` 已删除，要同时展开多个时写 `.multiple()`。
  - 缺省外观从 `Surface::Auto` 改为 `Surface::Plain`，没有外框。`Card`、`Filled` 与新增的 `Surface::Separated` 对应 Mantine 的 contained、filled 与 separated。对 `Surface` 做穷尽匹配的代码要补 `Separated` 分支。
  - 标题行改为 16px 常规字重、上下内边距 12px，展开的面板按外观铺底；箭头是 Lucide chevron-down，在标题行末端，展开时旋转 180 度。新增 `CollapsePanel::icon` 放标题左侧图标。
  - 焦点在标题上时，上下方向键在同一组内移动并循环，Home 与 End 跳首尾。
  - 类名变化：箭头是 `.kxed-collapse-chevron`，`.kxed-collapse-icon` 改指标题左侧图标，`.kxed-collapse-accordion` 已删除。
  - Repeater、Builder 条目与弹窗里的折叠组各自互斥、各记开合，状态路径在组名后多一段条目或弹窗作用域。
  - 整页表单里，直接放在表单中的缺省外观面板内字段总与其它字段左缘同列；带框与 `Filled` 外观只在表单含带框分节、字段组或页签时对齐。按旧外观做的截图要重做。
- **账户卡片改两列，字段说明收进问号（`kxed-livecell`：`sdui::account`；`kxed-plugins`：`livecell::fly`）**。账户页里两个及以上字段的表单宽屏两列、窄屏一列，字段数为奇数时首个字段占整行（改密即「当前密码」整行、两个新密码同行），单字段表单仍是单列，API 令牌页的名称与有效期同样改两列并补上必填星号。新增 `AccountInput::tooltip`，账户页改密的密码要求与重新生成恢复码的说明改用它。注册页与首次设密页仍用 `helper` 一直显示。
- **功能开关页开关靠右（`kxed-plugins`：`settings`）**。名称与说明在左、开关在右，开关尺寸与表单 `Toggle` 相同，分组标题下加 1px 分隔线。按旧位置做的截图和走查要重做。

- **条目的上移、下移到头时禁用而不是隐藏（`kxed-livecell`：`sdui::fields`）**。`Repeater`、`Builder`、`KeyValue` 与 `FileUpload` 有两条及以上时，每条都带两个键，首条的上移与末条的下移是禁用态，各行按钮列位一致。按 `aria-label` 数这两个键的用例要重数。

- **Livecell / SDUI / Fly 统一动作、Schema 插槽、字段联动与页面组合（`kxed-livecell`、`kxed-macros`、`kxed-plugins`、`kxed-spreadsheet`）**。逐项替换对照见[升级指南](docs/how-to/UPGRADING-PAGES.md#livecell--sdui--fly-统一组合与契约升级)。
  - **统一 Action**：删除丢弃闭包的 `OperationAction::resource_action(&self)` 与孤立 `$operation.<name>.confirm` 路径，改为无损 `into_action()` / `From<OperationAction<I>> for ResourceAction`；`ResourceContract::actions(&self)` 改为实例方法；`OperationAction` / `ResourceAction` 实现 `SchemaComponent` 可直接嵌入字段与分区插槽并自动收集；`PageActions` 与 `FlyTable::actions` 原生支持自包含执行；Bulk 两步预览强制校验目标绑定；新增 `OperationTargetCtx` 与 `authorize_target(...)` 分离渲染期目标可见性判断与提交期带已校验表单数据的 `authorize(...)`。
  - **统一 Schema 组合与清晰可见性/校验语义**：新增 `SchemaSlot` / `IntoSchemaSlot<M>` 统一接入 8 个字段/条目插槽与 `Section::{header, header_actions, footer}`、`CollapsePanel::{content, extra}`、`Drawer::{header_actions, footer}`、`Modal::footer`、`Table::{toolbar, header, footer}`（默认 HTML 转义并在收集模式穿透）；删除 `hint_action.rs`、`Field::after_label_component`、`Section::heading_suffix`；容器 `visible_when` / `body_visible_when` 统一向子字段传播（隐藏即不校验不提交，`.saved(true)` 显式保留；纯视觉折叠用 `collapsed()`）；`ResourceContract` 删除 8 个拆分表单/校验/脱水方法，统一为 `FormScope` + `form_for` / `validator_for` / `dehydrator_for`。
  - **字段自声明联动与精准局部 `local_choices`**：删除 `FormChangeHandler` 与 `ResourceContract::form_change()`；所有字段新增 `.depends_on` / `.after_state_updated` / `.after_state_updated_async`（原生支持 Repeater `row_scope` 与 `*_sibling*`）；`Select` 新增带表单上下文的 `remote` / `remote_options` / `options_async_with`；事件期通过 `event_seq` / `field_seq` 拦截乱序异步响应；仅给某字段挂服务端联动时，无关的本地选择字段（如 `currency`）继续留在 `lc-local`；编辑页与新建页无状态 `options_async` 保持与记录查询并发加载。
  - **标准页逐块替换、自定义页工作台与详情就近投影**：`ResourcePage` 新增 `summary`/`sidebar`/`footer`/`header` 控制，`ResourceContract` 新增 `list_slots`/`view_slots`/`create_slots`/`edit_slots` 并删除 `render_hook` 与破坏性整壳 `.page(ResourcePage)`；新增 `PageWorkbench` + `RefreshPlan` 托管自定义页部件事件与拓扑序去重刷新；`default_record_value` 自动收集 `detail()` 中条目与 `Entry::needs_fields` / `Schema::needs_fields` / `SchemaComponent::projected_fields()` 声明的字段进入白名单投影，保留真实 `0`/`false`/`""`。

- **应用装配、插件存储默认值与行为语义统一（`kxed-core`、`kxed-runtime`、`kxed-plugins`、`kxed-spreadsheet`、`kxed-utils`、`kxed`、`@kxed/solid`）**。逐项迁移见[框架一致性与行为语义变更](docs/how-to/UPGRADING.md#框架一致性与行为语义变更)。
  - **表前缀与 `AppStorageDefaults`**：`Cache`、`Notify`、`Settings`、`Rollups`、`DomainEvents` 统一复用 `AppStorageDefaults` 与 `prefixed_table_name`（统一自动补 `_` 并一致拒绝空串），优先级统一为「逐表指定 > 插件显式前缀 > 配置项 > `AppStorageDefaults` > 组件默认」；`SettingsPlugin::with_table_prefix` / `with_audit_table_prefix` 统一为链式 `-> Self` 延迟校验。
  - **Identity 与 SeaORM 存储选择**：`IdentityPlugin::default()` 改为跟随 `identity.backend`，显式 `with_memory()` / `with_sql()` 与配置冲突时在预检和启动期直接报错；`build_sql_store` 严格遵守 `database.auto_migrate`，消除 `auto_migrate=off` 建表与双套表。
  - **Notify 批量原子性与显式逐条入口**：删除 `NotifyStoreBackend::insert_notification_batches` 的非原子默认循环，未实现原子批量的自定义后端写前拒绝；新增显式非原子入口 `NotifyMany::send_individually()`。
  - **DomainEvents 订阅模式**：默认 `SubscriptionMode::EveryEvent` 逐条投递，不再因 `entity_key` 水位静默跳过重试事件；按实体取最新状态须显式声明 `.latest_per_entity()` 或 `subscribe_versioned*`，回执与统计保留丢弃原因与水位。
  - **事务后端一致**：`StateMachine`、`DomainEvents` 与 `Search` 的事务写入严格绑定已选 SQL 存储与表前缀，对非 SQL 句柄传入 SQL 事务在写前返回 `Unsupported`。
  - **Spreadsheet 异步导入模式**：`execute_streaming_import` 严格按 `AsyncImportRequest.mode` 执行提交与回滚，忽略冲突的 `ImportOptions.mode`。
  - **Resident 错误分类与 Task/Cron 策略**：处理器执行后出站应答解码失败改报 `ResidentCallError::ReplyUndeliverable`（`Indeterminate`，`may_have_executed() == true`）并在解码后统计指标；`TaskSpec` 唯一键与互斥策略由统一提交策略解析作用于直接/批量/`.then`/`.catch`/定时触发，内存模式在注册前拒绝声明互斥或唯一键的定时计划。
  - **错误码、时间分桶与客户端/SSR 契约**：`CallFailure` 新增 `error_code(&self) -> &str` 保留动态业务错误码（`code()` 继续作低基数指标分类）；`floor_bucket_secs` 对非整秒 `Duration` 返回 `None`（新增 `floor_bucket_ms` / `floor_bucket_nanos`）；`@kxed/solid` 的 `createSsrDehydrationStore` 仅保留单一作用域键；Vite 与 `WebSsrPlugin` 共享 `server/build-id` 入口清单契约；`InspectPlugin` 默认旁路采集不再向 HTML 注入 DebugBar 脚本。

- **表单默认宽屏两列、窄屏一列（`kxed-livecell`：`sdui`、`fly`）**。
  - 资源表单、`render_form`、动作弹窗与抽屉里直接放字段的容器，放得下两个 18rem 的列时排两列。详情、`Infolist`、账户页、筛选、行内编辑与表单外的 `Schema` 不变。
  - 新增 `Schema::columns(n)`：整张改单列写 `columns(1)`。单个字段占整行用 `column_span_full()`，长内容字段改回半宽用 `column_span(1)`。
  - `Textarea`、`RichText`、`CodeEditor`、`Markdown`、`FileUpload`、`ImageUpload`、`KeyValue`、`Repeater`、`Builder`、`CheckboxList`、`Transfer` 与 `Mentions` 占整行，在声明了列数的 `Grid`、分节和字段组里没写跨列时同样占整行。跳转占位按同一规则画，`FusedGroup` 与折叠面板标题不再画成两列并排。
  - 弹窗与抽屉正文里直接放的多个字段之间新增 16px 行距。
  - `Placeholder` 按普通字段占一格，长说明要自己加 `column_span_full()`。

- **表格默认筛选排布改为顶部筛选栏，主行改动即生效（`kxed-livecell`：`sdui::table`、`fly`）**。
  - `FiltersLayout` 与 `PanelDefaults` 的缺省值由 `Panel` 改为 `Bar`。要折叠面板时写 `filters_layout(FiltersLayout::Panel)` 或 `FilterBar::panel()`。
  - `Bar` 主行不再渲染「查询」。单选、三态、日期与日期范围一选就查，文本按回车或失焦提交，批量文本失焦提交。
  - `Bar` 主行与 `Panel` 里的多选（含可搜索多选）在下拉收起时整组提交一次；数值区间在回车或焦点离开整组时两端一次提交。
  - 「重置」保留；高级抽屉与高级搜索仍攒草稿，点抽屉底部的提交键生效。`BarFilter` 同此。
  - `CustomFilter` 在 `Bar` 主行与 `Panel` 里不用给字段声明回传，change 即生效。
  - 复合条件格里某一维直接写入值后，同组其他维度的旧条件退出查询。「重置」同时改写 field store 里的即时筛选值与搜索词，重挂回放不再带回旧条件。
  - 按「查询」按钮驱动 `Bar` 主行的测试要改成改值或回车。

- **手机宽度上 `Bar` 筛选收进一个底部抽屉（`kxed-livecell`：`sdui::table`）**。用法见[筛选器](crates/livecell/docs/SDUI-TABLES.md#筛选器)。
  - 36rem 以下栏里只常显搜索框和带已生效条数的「筛选」键。基础与高级筛选在同一个抽屉里，改完点「查询」一次生效并收起；宽屏主行仍选完即生效。
  - 新增 `TableFilter::has_draft`，返回 `false` 的筛选器窄屏留在栏里。`CustomFilter::make` 属于这种，要进抽屉改用 `CustomFilter::bound`。
  - `Table::stacked_on_narrow()` 的表格转成卡片后不显示列设置。
  - `Query` 查询卡的列数改在卡片宽度 62rem 与 36rem 处切换（原为 62rem 与 40rem），36 到 40rem 的卡片从一列变为两列。

- **嵌入式子表默认只占工具条一行（`kxed-livecell`：`fly::resource`、`sdui::table`）**。
  - 详情页页签里的列表把新建、回收站切换和全部 `Page` 动作并成一组放在表格工具条右侧，不用写 `in_toolbar()`，超过 3 个时收进「More」。页头只在有说明时渲染。用 `PageSlots` 覆写了 `header`、`actions` 或整块替换 `content` 的列表，默认动作仍在页头。独立列表页不变。

- **表格的列设置默认只在用得上时出现（`kxed-livecell`：`sdui::table`）**。有 `hidden_by_default()` 列、写了 `reorderable_columns()` 或 `pinnable_columns()`、数据列超过 8 列，或地址里已带 `<表>_cols` 时才放，独立列表、子表和自定义页都按这一条。总要放就写新增的 `Table::with_column_settings()`。见[工具栏和列](crates/livecell/docs/SDUI-TABLES.md#工具栏和列)。

- **表格多选写明范围是本页，选中时停用单行操作（`kxed-livecell`：`sdui::table`）**。
  - 缺省文案改为「已选本页 n 项」「全选本页 n 项」，表头全选框的可访问名称改为「全选本页」。新增键 `sdui-table-selected-page`、`sdui-table-select-page`、`sdui-table-select-page-count`；覆盖过 `sdui-select-all`、`sdui-action-bar-selected` 来改 `Table` 文案的应用改覆盖新键。`List` 与 `CheckboxList` 不变。
  - 有选中行时每一行的行操作区整组 `inert`，`ToggleColumn`、`CheckboxColumn`、`ActionToggleColumn`、`SelectColumn`、`TextInputColumn` 与 `NumberInputColumn` 禁用，`ActionSelectColumn` 降级为只读徽章，清除选择后恢复。行选择框与进详情不受影响。

- **有记录入口的表格整行可点（`kxed-livecell`：`sdui::table`、`browser`）**。用法见[工具栏和列](crates/livecell/docs/SDUI-TABLES.md#工具栏和列)。
  - 声明了 `record_url` 或 `record_action` 的行，此前只有标题列的链接文字能点，其余格子点了只高亮。现在点行内任意非交互区域都触发这个链接。按钮和别的链接不受影响；选择格、展开格、操作格与带开关、输入框、下拉的格子整格不跳转。DOM 里仍只有标题列一个链接，它多了 `data-kxed-row-link` 属性。
  - 这些行点单元格不再聚焦单元格和高亮整行。没有记录入口的表保留这两种行为，但不再显示手型指针。

- **没有注册 `App::report_errors` 时，后台失败也写 `error` 日志（`kxed-core`、`kxed-runtime`、`kxed-plugins`）**。字段与脱敏范围见[没有注册回调时的日志](docs/reference/ERROR-REPORTING.md#没有注册回调时的日志)。
  - 任务结算为 `failed`、`dead` 或 `lost` 时写一条 `Task failed`，带 `task_id`、`name`、`status`、`code` 与 `error`。此前只计指标，日志里没有记录。注册了回调的应用不写这条。
  - 事件订阅函数返回 `Err`、任务接管次数用尽、认证观察者 panic 与缓存后台刷新 panic 的日志由 `warn` 改为 `error`。按 `error` 级别告警的应用会开始收到它们。

- **语言页签不再翻转整块面板，只有填写的内容按该语言排版（`kxed-livecell`：`sdui`）**。`LocalizedTabs` 的乌尔都语、阿拉伯语页签里，标签、提示、分栏与工具栏现在跟随后台页面的语言。`TextInput`（`type="text"`）、`Textarea` 与 `MarkdownEditor` 的输入框自己写上 `lang` 与 `dir`，`RichText` 编辑区不变。依赖面板 `dir` 的应用样式改为匹配输入框。

- **HTTP 层改为自有实现，移除 axum（`kxed`、`kxed-core`、`kxed-plugins`）**。逐项迁移见[升级指南](docs/how-to/UPGRADING.md#从-axum-迁移到-kxedhttp)。
  - 删除 `kxed::axum` 与 `kxed::tower_http`，没有兼容别名。请求、响应、提取器、中间件、SSE 与 WebSocket 类型改从 `kxed::http` 导入，插件和库用 `kxed_core::http`。工具链最低版本升到 Rust 1.101.0。
  - `App::axum_router` 改为 `App::http_router`。`Router` 的 `from_axum`、`into_axum`、`map_axum`、`merge_axum`、`nest_axum` 改为同名的 `*_http`，`MethodRoute` 的三个转换方法改为 `from_core`、`into_core`、`map_core`。
  - `layer` 只接收 `kxed::http::middleware::Middleware`，不再接收 `tower::Layer`。`Session::inner` 返回 `tower_sessions_core::Session`。
  - 路由合并冲突的报错前缀改为 `conflicting http router:`。Procedure 路径参数不是合法 UTF-8 时，错误码由 `invalid_request_path` 改为 `invalid_path`。
  - 同时启用 `redis-tls` 与 `redis-tls-ring` 时改用 aws-lc-rs。

- **领域事件中继认领时跳过已投递的旧索引键（`kxed-plugins`：`domain-events-sql`）**。认领与死信清扫加上到期时间下界，每个实例每 2 分钟仍全量扫一次。写入时间早于下界的事件与租约最多晚 2 分钟加一次轮询间隔被取到，投递顺序不变。直接构造 `SqlLeaseTable` 的代码要补 `next_attempt_from` 字段，不用下界时填 `None`。自建外发表可用 `kxed::plugins::outbox::DueScanWindow`（`outbox-sql`）取得同样的下界。

- **小游戏文案改用 Fluent（`@kxed/game-core@0.0.19-alpha.7`、`@kxed/game-web@0.0.19-alpha.2`）**。`createGameI18n` 的 `messages` 换成 `resources`，`loader` 返回 FTL，`{score}` 写成 `{ $score }`。`GameShell` 的 `kxed.shell.*` 键改为 `kxed-shell-*`。迁移步骤见[前端包接口替换](docs/how-to/UPGRADING.md#前端包接口替换)。
- **Fly 后台浅色页面底色改为 gray-0，去掉页头和表单底栏的横线（`kxed-livecell`：`fly`、`sdui`）**。
  - `--kxed-canvas` 浅色取值由白色改为 `--kxed-gray-0`，`--kxed-surface` 仍是白色，深色不变。`Panel`、`PageLayout`、账户页与登录页的底色随之变化，白色卡片在浅灰页面上更容易分辨。
  - 页头下方不再画通栏分割线，也不再留对应的下内边距。表单底栏上方不再画分隔线，只有分步表单与贴底的保存栏有。
- **通知默认在右上角、顶栏下方，位置可以配置（`kxed-livecell`：`sdui::notification`）**。
  - 新增 `NotificationPosition`，上下各有行首、居中、行尾三个取值。`NotificationTheme::position(..)` 改整个应用的默认位置，`Notification::position(..)` 只改一条。
  - 没有顶栏的页面（如登录页）贴视口顶，RTL 时在左上角。窄屏铺满一行，从所在的上边或下边滑入。右上角的通知会短暂盖住页头右侧的操作键。
  - 每个位置各渲染一个 `.kxed-notifications`，用 `data-position` 区分，默认位置的排在最前。按这个 class 取元素的脚本要加上位置。
- **侧栏收起键移到侧栏底部（`kxed-livecell`：`sdui`）**。桌面在侧栏最底部显示「收起侧边栏」，图标和文字与菜单项对齐，贴底固定，不随菜单滚动。收起后只留图标，不带悬停说明。桌面顶栏不再显示三线键，窄屏仍用它开合抽屉。`fixed_sidebar()` 与顶部导航布局没有收起键。用 `.kxed-panel-toggle` 在桌面折叠侧栏的脚本改点 `.kxed-panel-sidebar-collapse button`。
- **Fly 应用切换器的选择器不再带 `.kxed-fly` 前缀（`kxed-livecell`：`fly`）**。`app-switcher.css` 里的规则权重各降一级，外观不变。自定义样式用一个类就能改写切换器；原先靠同样的前缀压过框架规则的写法仍然生效。
- **Livecell 组件层 token 搬到 `tokens-components.css`（`kxed-livecell`）**。名字和取值不变。自己拼样式清单的应用要把 `tokens-components.css` 加在 `tokens.css` 之后、`motion.css` 之前。
- **Livecell 删掉没有读者的 token 和没有渲染方的 SVG 图表样式（`kxed-livecell`）**。删除 `--kxed-ease-in-back`、`--kxed-motion-from-scale-y`、`--kxed-gauge-ink`、`--kxed-gauge-axis`、`--kxed-gauge-linecap`、`--kxed-gauge-value-weight`、`--kxed-icon-size-xl`、`--kxed-role-border` 和 `--kxed-role-soft`。`widget.css` 里 `.kxed-chart-svg`、`.kxed-chart-grid`、`.kxed-chart-axis`、`.kxed-chart-series`、`.kxed-chart-legend*` 和 `data-series` 序列色规则一并删除，图表卡片的样式只读 `chart.css`。自定义颜色不再需要补 `--kxed-role-border`、`--kxed-role-soft`。

#### 服务角色、授权和停机

- **`server.shutdown.timeout` 与 `server.shutdown.task_drain` 支持自定义停机排空窗口（`kxed`、`kxed-runtime`）**。
  - 新增 `server.shutdown.timeout`（默认 `12s`，范围 `1s..=300s`）与 `server.shutdown.task_drain`（默认 `3s`，范围 `0s..=300s`），同步将 `server.shutdown.drain_delay` 上限放宽至 `120s`、`server.shutdown.http_drain` 与 `server.shutdown.connection_drain` 上限放宽至 `300s`；默认预算保持不变。
  - `PluginManager`、`MailboxPlugin` 任务屏障、`TaskPlugin` 排空预算与 `residents.call_timeout + residents.deactivate_timeout` 的停机窗口约束按生效的 `server.shutdown.timeout` 联动（调短时 Resident 仍按 `12s` 基线校对，不误伤默认配置）。

- **可信代理 CIDR 上限升至 1024 并改用有序区间二分查找（`kxed-utils`、`kxed-plugins`、`kxed`：`security`）**。
  - `security.trusted_proxy.cidrs` 上限由 `64` 放宽至 `1024`，默认行为不变。
  - `kxed_utils::net::CidrSet` 构建时按 IPv4/IPv6 排序并合并重叠或相邻区间，热路径判定改为 `O(log n)` 二分查找，并同步复用于 HTTP 客户端来源与 `SecurityPlugin` 代理剥离路径。

- **后台批次加入任务预排空**。通过 `PluginRun::background_drain()` 或 `AppCtxAccess::background_drain()` 获取 `BackgroundDrain`。每批调用 `try_enter_batch()` 并持有 `BackgroundBatchGuard`，暂停时等待 `wait_resumed()`。领域事件的 outbox 转发已接入。
  - `POST /drain/tasks` 暂停接新批次，`GET /drain/tasks` 的 `in_flight` 包含持有守卫的批次。
  - 取消发布时使用 `DELETE /drain/tasks` 或 `POST /drain/tasks/resume`。恢复后取得新令牌，进程已进入停机阶段时返回 409。见[排空与恢复](docs/how-to/OPERATIONS.md#任务排空与恢复)。

- **`role = "web"` 接收 Mesh 领域事件（`kxed-plugins`：`domain-events-mesh`）**。`DomainEventsPlugin` 在非命令进程都安装 Mesh 入站处理，web 角色可收 `MESH_TOPIC_EVENT` 与重放请求，outbox relay 仍只在有后台 worker 的角色运行。

- **授权同步快照改走 Mesh 流（`kxed-plugins`：`auth-sync`；`kxed`：`auth-sync`）**。
  - `auth.sync.pull_delta` 从单次调用改为流方法，若一端仍用单次调用，Hub 与所有 Spoke 必须一起升级。
  - 新 Spoke 连旧 Hub 会报 `mesh_method_not_found`，旧 Spoke 连新 Hub 拉不到快照。
  - 升级前后用 Hub 与 Spoke 的 revision 核对是否同步完成。

- **Fly 角色配置**。账户菜单默认显示存储的角色名，应用可用 `with_role_labels` 指定显示名。多租户管理页不再给首位成员自动写入 `admin`。需要创建租户的应用请在租户资源上调用 `with_initial_role`。未配置或角色名无效时，已获授权的用户只能查看租户列表和详情。存量成员不变。

- **操作日志按表格上的写法筛选（`kxed-livecell`：`fly`；主包启用 `livecell-fly` 并按需选择数据库驱动）**。
  - 对象筛选可以填列表里显示的对象名，按内置文案和 `AuditLogPresenter` 登记的展示名反查成原始名，忽略大小写。
  - 操作者筛选可以填表格显示的 `类型:id`，同时约束类型与 id，裸 id 照旧可用。`AuditLogFilter::entity`、`actor_id` 换成 `entities: Vec<String>`、`actors: Vec<AuditActorMatch>`，`AuditLogQuery::subject`、`actor_id` 换成 `subjects: Vec<String>`、`actors: Vec<AuditLogActor>`，都按「命中任一」、空表示不限。
  - 自己实现 `AuditLogSource` 或构造这两个结构的代码需要跟着改。

#### 站点、缓存与前端依赖

- **内存排行榜复用已算出的名次**。分数或成员改变后按需重算。新建榜单时将榜名计入容量，超出上限的首次写入会被拒绝。权重统计和索引开销见[缓存手册](crates/plugins/docs/CACHE.md)。

- **SPA 缓存**。将单站点和多站点的 `assets_prefix` 改为 `immutable = ["<prefix>/**"]`。默认值为 `["assets/**"]`。匹配的文件缓存一年。规则命中首页时，配置预检和启动都会失败。

- **Web SSR 渲染失败时浏览器拿到 SPA 壳（`kxed-plugins`：`web-ssr`）**。
  - 浏览器导航（`Accept` 含 `text/html`）渲染失败时，响应体由 JSON 错误信封改为未渲染的 `index.html`，由客户端接手渲染。
  - 状态码仍是原来的 `500` / `503` / `504`，带 `Cache-Control: no-store`，并写一条 `warn`。
  - `fetch` 和探活等非导航请求照旧拿到错误信封。

- **Web SSR 名额满时排队（`kxed-plugins`：`web-ssr`）**。
  - 并发名额满后不再立即 `503`，而是在本次渲染预算内排队，排到预算耗尽回 `504`；排队人数超过新配置 `max_queued`（默认 `max_concurrency` 的 4 倍，builder 为 `with_max_queued`）才回 `503`。
  - 要恢复满额立即 `503`，把 `max_queued` 设为 `0`。

- **前端跨端底座与示例全面升级并强制使用 SolidJS v2（`clients/solid`、`clients/game`、`web-ssr-solid`、`xtask`）**。
  - `@kxed/solid`、`clients/solid/templates/solid-app`、`@kxed/game-{core,pixi,web}` 与 `crates/kxed/examples/web-ssr-solid/web` 全部升级至 `solid-js@^2.0.5`、`@solidjs/web@^2.0.5`、`@solidjs/vite-plugin@^3.0.1`、`vite@^8.4.4` 与 `vitest@^5.1.2`，移除所有 Solid 1.x 子路径与兼容垫片。
  - `createRpcQuery` 改为 Solid 2.0 异步衍生信号并移除 `loading()`/`error()`，调用方统一改用 `<Loading>`、`<Errored>` 与 `isPending`。
  - SSR 入口改用 `await renderToStream(..., { nonce })`、`generateHydrationScript({ nonce })` 与新增的 `createSsrHostTransport`，单次缓存 `canonicalJson` 并去除 `WebSsrPlugin` 场景下重复的 JS 脱水序列化。
  - `@kxed/solid` 聚焦收拢为 kxed 框架核心能力（移除与框架无关的通用 `Money`/`StateMachine`/`VirtualList`/`OverlayModal`/`createI18n`）并采用 `es-toolkit` 与 `safe-stable-stringify` 替代手写工具。
  - `cargo xtask code-shape` 新增 `solid_v2` 规则强制校验全仓库仅使用 SolidJS v2。

- **`@kxed/game-pixi` 的 `PixiStageManager.destroy()` 只销毁通过 `ownTexture()` 登记的纹理**（`0.0.19-alpha.6`）。切换场景后，其他舞台还在使用的资源包纹理、图集底图和 Pixi 缓存保持可用。异步初始化期间销毁也遵循同一规则。
  - `AssetBundleManager` 在包加载后登记纹理与来源，引用归零卸载时解除登记。用 `ownTexture()` 登记离屏动态纹理，`preserveTextures` 可排除已登记但要留给别处的纹理。舞台销毁后再调 `ownTexture()` 会立即销毁传入的纹理。
  - 销毁选项只剩 `removeView` 与 `preserveTextures`。`texturePolicy`、构造期 `textureDestroyPolicy`、`StageTextureDestroyPolicy` 和 `destroy(boolean)` 已删除，不再有销毁全部纹理的策略，要销毁的纹理逐个 `ownTexture()` 登记。迁移见[升级指南](docs/how-to/UPGRADING.md#前端包接口替换)。
  - 同一资源地址出现在第二个资源包时，`registerBundle` 和 `registerDeliveryPack` 抛错。

- **前端包的破坏性接口调整**。逐项迁移见[升级指南](docs/how-to/UPGRADING.md#前端包接口替换)。
  - `@kxed/game-pixi` 删除 `restoreGsapTickerOnDestroy`。默认 GSAP 驱动按舞台计数，最后一个舞台销毁时恢复全局 ticker。
  - `@kxed/game-core` 的 `AudioBackendAdapter.setMasterGain` 与 `setTrackGain` 变为必选，`AudioPlayRequest.volume` 只含调用方音量，主音量、静音和分轨增益由后端相乘。
  - `@kxed/solid` 的子应用宿主只把子应用传来的 `idempotency-key` 请求头交给 `executeSubRpc` 和 `streamSubRpc`，其他请求头丢弃。
  - `rpc-ts` 客户端删除 `WsUnsequencedStreamPolicy.resubscribeDelayMs`，重订间隔改由 `WsOptions.reconnect` 设置。`WsSubscriptionStateEvent` 新增必填 `id`。`ssrTransport` 的 `consumeOnce` 默认为 `true`。
  - `@kxed/capacitor` 的 OTA 更新只从验过签的 `latest.json` 原始字节解析清单，`fetchLatestJson` 返回 `Uint8Array`。`fetchAssetManifest` 换成 `fetchBundle`，整包 SHA-256 与 `package.sha256` 不符时以 `bundle_sha256_mismatch` 拒绝。`UpdaterEngineOptions` 新增必填 `unpackBundle`，删除 `AssetManifest` 类型。
  - `@kxed/capacitor` 与原生端（`clients/core`、Android、iOS）的 OTA 吊销表只在 `revocations.json` 对原始字节验签通过后使用。`app_id` 不符或序号回退都拒绝且不推进已记录的序号，验签通过过一次之后吊销表缺失才拒绝。`OtaUpdaterStateMachine` 的 `appId` 必填，别的应用的吊销表以 `revocation_app_mismatch` 拒绝。`DeliveryPlatformAsset` 和 `DeliveryPatchAsset` 的 `sizeBytes` 改名为 `size_bytes`。
  - 原生端 `installPack` 只接收 `packId`，由原生端下载 `pack.json`、验签、查吊销后按签名里的 `url`、`size` 和 `sha256` 下载整包。Rust `install_pack_zip` 改为接收 `pack.json` 原始字节和签名。`check_and_stage`、`stage_incremental`、`apply_revocations` 改为接收 `Option<SignedRevocations>`，`apply_revocations` 返回 `AppliedRevocations`。Rust `PackManifest` 按 camelCase 序列化，新增 `release_key_id`。
  - Livecell 的 `MountedPage` 新增公开字段 `viewer_scope`，手写结构体字面量的调用方要补字段。
  - 没有 `data-livecell-value` 的原生 `<select multiple>` 现在提交全部选中值的数组，没有选中时是空数组。以前只提交第一个选中值的字符串。
  - 服务端 `RevocationList` 和 `NshRevocationList` 删除 `signature` 字段，SQL 建表不再含 `signature` 列，已有数据库里残留的列会被忽略。`revocations.json.sig` 一律由服务端签名密钥对响应体字节签名，未配置密钥时返回 404。
  - `@kxed/capacitor` 用 `revocations.json.sig` 验证吊销表后才使用。`fetchRevocations` 返回 `{ bytes, signature } | null`，签名不符以 `invalid_revocation_signature` 拒绝，见过吊销表后缺失以 `revocation_list_missing` 拒绝。`RevocationList` 改用服务端的 snake_case 字段，`assertPackNotRevoked` 增加按 `revoked_packs` 吊销。

#### 后台页面、操作和导航

- **`ResourceContract` 异步方法的返回类型写成 `impl ResourceReply<T>`（`kxed-livecell`：`fly`）**。`ResourceReply<T>` 等价于 `Future<Output = Result<T, ResourceError>> + Send`，实现方照常写 `async fn`，无需改动。直接调用默认实现并要求 `Send` 的代码同样成立。
- **表单把 `$` 开头的路径段当作展示状态（`kxed-livecell`：`sdui`）**。`FormState::current`、提交面与未保存判定不再包含服务端写进条目或对象内部、任一段以 `$` 开头的键，装载值里原有的同名键保留。浏览器写入这类路径时 `FormState::handle_event` 不再认领，也不触发变化回调。

- **Livecell 页面直接返回视图**。
  - `LiveComponent::render` 返回 `impl RenderSsr`。普通组件可以返回 `impl View`，在父模板中组合。
  - `ctx.render`、`ctx.render_ref`、`ResourcePage::render`、`render_form` 和 `render_json` 返回可渲染值。
  - `ActionChrome::content(ctx)` 也可以直接嵌入父模板。原有接收 `sink` 的页面写法和组件的 `render(sink)` 已移除。
  - 动态扩展点继续共享输出缓冲区和资源清单。`RenderSink::capture` 可在保留资源和事件路径时临时收集子树 HTML。

- **Fly 列表标签**。将覆写的 `ResourceContract::filter_tabs` 改成 `async fn`，用 `Ok(..)` 返回 `FilterTabs`。授权后可以按用户查库生成标签。首次读取失败显示整页错误，写入后刷新失败保留旧标签并通知。无效的标签键回退到默认标签。

- **详情页头按钮改描边，内置删除总在「More」里（`kxed-livecell`：`fly`、`sdui::menu`）**。
  - 详情页的「编辑」从实心主色改为描边（`Variant::Default`）。内置删除不再平铺在页头，固定收进「More」菜单的分隔线之后，页头没有其他动作时也如此，与行内 `fold_delete` 一致。
  - 菜单里 `Color::Warning` 的项（如暂停、停用）显示橙色，此前只有 `Color::Danger` 上色。

- **Fly 表单页铺满内容区，删除表单限宽（`kxed-livecell`：`fly`、`sdui::panel`）**。新建、编辑、设置、转移等表单页和 API Token 页不再限宽 `56rem` 居中，与列表、详情同宽，不论 `ContentWidth` 取哪一档。删除 CSS 变量 `--kxed-fly-form-width` 与 `Layout::narrow_forms()`（含 sdui `PanelLayout` / `AppLayout` / `PageLayout` 同名方法），调用方删掉这个调用即可。
- **区块标题去掉分隔线，区块里的表格自带外框（`kxed-livecell`：`sdui::widgets`、`fly`）**。Widget 标题为 600 字重，标题下不再画通栏分隔线。区块、`Section` 和详情里的表格，以及 `TableWidget`，都带 1px 圆角外框，此前只有列表页独立表格和 `bare()` 区块里的表格有外框。
- **详情代码块与 JSON 块加边框、语言标签与复制键（`kxed-livecell`：`sdui::infolist`、`sdui::json_view`）**。`CodeEntry` 与 `JsonEntry` 画在 1px 描边圆角纸面里，顶行左端显示语言（`CodeEntry::syntax(..)` 的值，JSON 固定为 `JSON`），右端是整块复制键。两者的复制键改为缺省开启，不要时写 `copyable_if(false)`。
- **下拉框箭头改为单个向下箭头，空值显示成占位色（`kxed-livecell`：`sdui::fields`、`sdui::table`）**。`Select`、`TreeSelect`、筛选下拉与每页条数下拉的右侧箭头由上下双箭头改为 Lucide `chevron-down`。筛选下拉选中空值项（「全部」）时文字用占位色。
- **文件上传改为虚线拖放框（`kxed-livecell`：`sdui::fields`）**。`FileUpload` 与图片上传的选择区画成虚线框，里面依次是上传图标、浏览器的文件状态文字与图片尺寸提示，原生「选择文件」按钮隐藏，点击与拖放仍落在 file input 上。
- **详情复制键缩小并与首行文字对齐（`kxed-livecell`：`sdui::infolist`）**。条目复制图标改为 12px，键的中线与值首行文字的中线重合。
- **功能开关页每项改为子卡片（`kxed-plugins`：`settings`）**。每个开关画成描边子卡片，底栏左侧是生效态徽标与说明，右侧是范围覆写与「恢复默认放量」。删除「放量与生效态」标签及其文案键 `features-status-label`。
- **行内「更多」与「列设置」改为图标键，操作列显示表头（`kxed-livecell`：`fly::resource`、`sdui::table`）**。行内「更多」只显示横向三点（subtle sm ActionIcon），表格工具条的列设置入口只显示分栏图标（新增 `icons::columns_3()`，名称 `columns-3`）；两者只保留可访问名、不带悬停说明，页头「更多」仍是文字键。按可见文字查找这两个按钮的测试要改用可访问名。操作列表头不再只对读屏可见，直接显示 `row_actions_label`（缺省「操作」）。
- **行内状态下拉显示药丸底色（`kxed-livecell`：`sdui::table`）**。`ActionSelectColumn` 的触发键由 subtle 改为 light 变体，与只读降级徽章同形。
- **整页表单的按钮靠右，多区块表单用贴底的保存栏（`kxed-livecell`：`sdui`、`fly`、`web`），破坏性变更**。见[新建与编辑页](crates/livecell/docs/FLY-DESIGN.md#新建与编辑页)。
  - 取消在左、主按钮在最右，DOM 顺序相同，`extra_actions` 排在两者之间。分步表单仍靠左、提交在前。
  - 表单里有两个及以上带标题的区块，或有 `Repeater::section_items()` 时，按钮排在贴住内容区底部的通栏里，有未保存的修改时按钮左边写明，保存失败的提示条紧贴在栏上方。滚到底、键盘聚焦或报错定位时，字段都停在栏的上方，不会被盖住。表单下面还有表格等内容，或旁边有侧栏时，按钮改在最后一个区块底部的灰底里。
  - 这类表单带 `data-kxed-blocks`，错误提示与 `.kxed-resource-form-actions` 外面多一层 `.kxed-resource-form-footer`，`FormHook::ActionsBefore` 的内容排在这一层之前。按 `.kxed-resource-form > .kxed-alert` 这类直接子元素查找的样式与测试要改。
- **页签条固定一行（`kxed-livecell`：`sdui`、`fly`、`web`）**。放不下时横向滚动，不再换行；当前页签和方向键走到的页签自动滚进可见范围。表格面板里的页签条也支持方向键与 Home、End。
- **`NumberInput::without_controls()` 与日期范围连接词改色（`kxed-livecell`：`sdui::fields`）**。新增 `without_controls()` 去掉加减键，同 Mantine `hideControls`，缺省仍显示。日期范围的「至」改为常规字重与占位色。
- **分页禁用键保留白底与描边（`kxed-livecell`：`sdui::pagination`）**。上一页、下一页禁用时只把不透明度降到 0.4，不再换成灰底。
- **筛选栏字段不足一行时按钮靠右（`kxed-livecell`：`sdui::table`）**。字段保持 20rem 定宽靠左，重置按钮留在右侧，不再紧跟最后一个字段。
- **统计卡下钻箭头改为向右箭头，文字链可带图标（`kxed-livecell`：`sdui::widgets`、`sdui::actions`）**。可点的 `Stat` 标签后的 `>` 换成 Lucide `arrow-right`。文字链 `Link` 的 `.icon(..)` 图标比正文小一档、与文字同行居中。

- **Fly 审计日志列表与详情重排（`kxed-livecell`：`fly::ops`；`kxed-plugins`：审计存储）**。
  - 列表默认列改为：记录时间（精确到秒）、类型徽章、对象 / 记录标识（上行记录显示名，下行对象类型）、动作徽章、操作者与「查看」；租户列默认收起，可在列设置里勾选。
  - 工具条新增搜索框，「类型」单选（默认「实际操作」，排除 `authz_decision`）、「动作」多选与「记录时间」区间。搜索按表名包含或记录标识完全相等匹配，`%`、`_` 按字面处理。对象、记录标识、操作者与请求编号筛选收进高级筛选，URL 参数照常有效。
  - 详情标题为「对象 · 动作」加类型徽章，副标题「日志 ID」；「审计日志」卡片三列横排，请求编号等宽可复制；「变更明细」卡片可折叠，列出已脱敏字段与 `changes` JSON。类型与动作徽章在列表与详情同一套颜色。
  - `AuditLogFilter` 与 `AuditLogQuery` 新增 `search`、`actions` 字段，不带 `..Default::default()` 的结构体字面量须补字段；自定义存储忽略这两个字段时搜索与动作筛选不生效。删除 `AuditLogResource::with_multi_tenant`。

- **功能开关页改为分组卡片（`kxed-plugins`：`settings`）**。
  - `FeatureMeta` 新增 `category` 字段与 `with_category(..)`，`FeatureSummary` 同步带出 `category`。
  - 同一分类的开关归入一张卡片，没设分类的归入末尾「其他」组。每个开关左侧是开关控件（点击即全局强制开启或关闭），取代原来的「全局开启 / 全局关闭」按钮。
  - 下方「放量与生效态」行显示状态徽章（默认全量开启绿、全量关闭灰、按比例放量蓝、强制开启蓝、强制关闭橙）与说明，「恢复默认放量」在跟随默认时禁用，可用时先弹确认。
  - 范围覆写入口保留在这一行。删除文案键 `features-enable-global`、`features-disable-global` 与 `features-col-*`。

- **统计卡组均分整行（`kxed-livecell`：`sdui::widgets`）**。`.kxed-stat-grid` 由 `auto-fill` 改为 `auto-fit`：卡片数少于可放列数时拉宽填满，宽内容区的 4 张 KPI 卡不再只占左半边。

- **应用启动器入口改用宫格图标，侧栏应用切换器改用上下箭头（`kxed-livecell`：`sdui::panel`、`fly::panel`）**。顶栏、窄屏抽屉与切换器面板里去应用启动器的入口从主页图标换成 `grid`；切换器触发键末尾的 CSS 画的下箭头换成 Lucide `chevrons-up-down`，展开时不再旋转。

- **内置用户详情：状态与两步验证按值上色，ID 等宽，风险动作改描边（`kxed-livecell`：`fly::account`）**。详情正文的状态条目「正常」绿、「已停用」红（成员页同一条目同步），两步验证开启为绿；字段顺序为用户名、显示名、ID，ID 等宽并可复制；停用、启用、撤销会话、重置两步验证与删除从实心改为同色描边按钮，颜色仍按风险等级。

- **内置用户管理三页按记录呈现状态，行内链接改灰色按钮（`kxed-livecell`：`fly::account`、`fly::resource`）**。
  - 用户列表把显示名放到用户名下方作灰色副行，表头写「用户名 / 显示名」；状态列从 `ActionToggleColumn` 开关改成只读徽标（正常绿、已停用红），启用与停用回到行内「更多」和详情页头。
  - 详情页标题旁显示状态徽标、标题下显示显示名，正文是「用户概览」一张卡，条目横排、宽屏三列；新建表单的用户名与显示名带「例如：」占位文字。
  - `ResourceContract::row_links()` 的链接在行内与「查看」同为灰色 subtle 按钮，不再是蓝色文字链接，「以此用户身份」随之变化。

- **Fly「更多」下拉触发键带向下箭头（`kxed-livecell`：`fly`）**。资源页页头与表格行内的「更多」按钮在文字后显示 chevron，表明点开是下拉菜单；菜单项与行为不变。

- **Fly 登录页不再显示本地开发提示条（`kxed-plugins`：`livecell::fly`）**。启用 `fly.accounts.dev_login` 时登录页照旧预填用户名与密码，表单上方不再出现警告提示；i18n 键 `fly-account-dev-login-banner` 已删除。

- **登录表单的「记住我」靠行尾对齐（`kxed-livecell`：`sdui::account`）**。原生账户表单里 `name="remember"` 的勾选项排到表单行尾，RTL 下自动镜像到行首；勾选框与文字的顺序、点击区域、键盘与读屏行为不变，其他勾选项仍靠行首。用到 Fly 登录页的下游不需要改写法。

- **Fly 顶栏「应用启动器」改名「工作台」（`kxed-livecell`：`fly`、`sdui`）**。
  - 这个入口只链到 Hub 根地址，不是应用列表；顶栏按钮、窄屏抽屉底部入口与应用切换器底部链接的图标由 9 点网格改为主页图标，文案由「应用启动器」改为「工作台」（en `Workspace`）。
  - i18n 键 `fly-app-launcher`、`fly-app-launcher-open` 改名为 `fly-workspace`、`fly-workspace-open`，覆盖了旧键的应用改用新键。
  - `Layout::app_launcher(url, label)` 传入的 `label` 照旧优先。
  - 表格筛选文档新增布局选用规则：筛选条件超过 3 个或查询大表用 `FiltersLayout::Query`，其余用默认的 `FiltersLayout::Bar`。

- **`Action` 的 Modal 关着时不再预渲染面板（`kxed-livecell`：`sdui::actions`、`store`）**。
  - 弹窗只渲染开合隐藏 input 与遮罩外壳；打开时把 `$ui:modal:<action key>` 记为打开并立即回传，服务端整页重绘只给这一个弹窗渲染面板，关闭后面板随下一次重绘卸下。
  - 表格每行的行内动作弹窗因此不再各带一整套面板：foundation `/shipments` 表格区域由 502 个节点、73682 字节降到 425 个节点、66863 字节。
  - 新增 store 保留前缀 `$ui:`：这类写入只落地并重绘，不作为字段更新交给组件 `event`，关闭弹窗写入的 `false` 除外。
  - 面板取回前显示加载圈，遮罩照常拦截。面板不再带 `x-ref="kxedModalPanel"`，`kxedDisclosure` 新增 `path` 选项。
  - `slide_over()` 形态与页面帮助弹窗仍预渲染。

- **Livecell 层 2 收尾：页头帮助与行内开关的 Modal 打开后焦点落首个输入、下拉空态与搜索词、高级筛选按钮间距（`kxed-livecell`：`sdui`）**。
  - `PanelLayout` 页头帮助弹窗与表格行内开关的确认弹窗点击表达式由 `show('panel')` 改为 `show('entry')`，与 `Action` 的 Modal 一致。
  - 没有任何选项的 `Select` 展开后显示「暂无选项」而不是空面板（本地搜索的 `Select` 仍显示「无匹配选项」）。
  - 本地过滤的 `Select` 收起时清掉搜索词，重开从全部选项开始（远程搜索的词由服务端保管，不动）。
  - 高级筛选的「添加条件」与「清空条件」之间留 `--kxed-space-2` 间距。

- **列表行操作去掉重复的「查看」并按新规则折叠，分节说明收进问号，页签标出出错字段（`kxed-livecell`：`fly::resource`、`sdui`、browser runtime）**。
  - 整行已能点进详情，行尾不再放「查看」；`should_show_view_row_action()` 返回 `true` 时才加上。
  - 行操作按「编辑、Record 动作、删除」排列，全部不超过 `row_inline_limit()` 个时都平铺，否则平铺前几个、其余进「更多」，「更多」里只剩一项可见时直接平铺；「更多」按普通、橙色、红色排序，删除在最后。移除 `ListPage::row_action_layout` 与 `RowActionLayout`。
  - `Section::description(..)` 默认画成标题后的问号 tooltip，与字段 `tooltip` 同一个图标和气泡；`.description_inline()` 保留标题下的说明文字。
  - 页签面板里有出错字段时，页签标题带红色计数；服务端校验失败且错误都在未选中的局部页签里时，自动切到第一个出错的页签再聚焦字段。
- **可搜索单选 `Select` 改为在触发输入框里搜索（`kxed-livecell`：`sdui::fields`）**。照 Mantine Select searchable，触发器本身就是 `role="combobox"` 输入框：点击或按 Tab 进入即展开、打字即过滤，浮层里不再有第二个搜索框；回车选中第一个可见项，Esc 收起，已选项标签显示在输入框的占位上，失焦或选中后搜索词清空。表单与筛选栏里的可搜索单选同时生效；可搜索多选仍在浮层里搜索。
- **页头的删除与 `in_more_menu()` 动作始终收在「更多」里（`kxed-livecell`：`fly::resource`、`fly::parts`）**。详情页、编辑页与 `PageActions` 的页头和工具条一致，菜单里只有一项也不平铺，例如只有「编辑」和删除的详情页显示「编辑」与「更多」。列表行尾不变，只剩一项时仍直接平铺。
- **行里已有「更多」时内置删除只收进菜单底部，下拉浮层统一限高（`kxed-livecell`：`fly::resource`、`sdui::fields`）**。有 `.in_more_menu()` 动作时，内置删除不再同时平铺在行尾和「更多」里，只在菜单分隔线下出现一次；「更多」里除删除外没有别的项时照旧平铺。单选、多选、可搜索与筛选栏的下拉选项列表按 `--kxed-dropdown-max-height` 限高，超出在浮层内滚动。
- **单行筛选栏主行的控件用字段标题当占位（`kxed-livecell`：`sdui::table`）**。标签只给读屏器后，文本、数字区间、日期、批量文本的占位改为字段标题，下拉与三态未选时显示标题而不是「全部」，日期区间两端都空时只显示标题。筛选器自带的 `.placeholder(..)` 挪到这一格的悬停提示。抽屉和其他排布不变。
- **可清除 `Select` 的清除键点了能清空值，并占箭头的槽位（`kxed-livecell`：`sdui::fields`）**。清除键和多选标签的移除键不再拦住 click 冒泡，runtime 能收到并派发清空事件；触发器跳过来自这两个键的点击，清空时不会展开浮层。清除键贴右、垂直居中，和箭头在同一位置。
- **单行筛选栏并入工具条，高级搜索默认右侧抽屉，详情页头主动作实心（`kxed-livecell`：`sdui::table`、`fly::resource`）**。
  - `FiltersLayout::Bar` 的筛选栏并进工具条，去掉卡片边框，字段标签只给读屏器。没有基础筛选时栏里只放高级入口，不出「重置」。「重置 / 高级搜索」紧跟最后一个字段，同一行有位置就不单独掉行。
  - 内置审计日志页的「动作」筛选收进高级筛选，工具条主行只留类型和记录时间。
  - `AdvancedSearch` 默认呈现从居中弹窗改为右侧抽屉，要弹窗写 `.modal()`。`Bar` 下同时有 `.advanced(..)` 筛选和 `.advanced_search(..)` 时并成一个入口、一个面板，`.advanced(..)` 的字段排在业务表单前面。
  - 详情页头第一个平铺的 `Color::Primary` 动作（没写变体时）画成实心按钮，其余保持描边。
- **资源动作气泡确认的确认键跟随动作颜色，开关动作不再吞掉 `.popconfirm`（`kxed-livecell`：`fly::resource`）**。
  - `ResourceAction::popconfirm` 不写 `.confirm_color(..)` 时，确认键从恒为红色改为跟随动作颜色：Warning、Success、Danger 照搬，其余用 Primary。
  - 同时写了 `.toggle(..)` 与 `.popconfirm(..)` 的动作，开关本身没写确认时，`ActionToggleColumn` 改为先弹这个气泡确认，不再直接提交。

#### 表格、弹窗和表单默认行为

- **远程下拉打开页面时就取第一页（`kxed-livecell`：`fly`）**。`Select::remote`、`Select::remote_options` 以及 `Transfer`、`Cascader` 的 remote 原先只在搜索时调用，现在 Fly 表单打开时带已选值调用一次，慢查询会拖慢打开速度。取不到时只记日志，页面照常打开。约定见[远程选项](crates/livecell/docs/SDUI-FIELDS.md#远程选项)。
  - 静态、异步与远程选项按值去重，后面的来源覆盖标签。空串不再作为已选值传给取数函数。
  - 字段联动钩子与按过程名取选项返回的 `LiveError` 保留错误种类，页面只显示公开文案，带来源的原文只进日志。
  - 新增 `From<FieldHookError> for fly::ResourceError`。
- **`RichText` 的编辑器从 Trix 换成 Jodit，不再过滤 HTML（破坏性，`kxed-livecell`：`sdui`）**。迁移步骤见[RichText 字段迁移](docs/how-to/UPGRADING-PAGES.md#richtext-字段迁移从文档-json-到-html)。
  - 取值仍是 HTML 字符串，框架只限制长度，规则的 key 是 `rich_text`。正文来源不可信时由应用处理。
  - `RichTextTool::Heading` 拆成 `Heading2` 与 `Heading3`。删除 `RichTextTool::symbol_key` 与 `Dehydrate.sanitize_html`。独立函数 `sanitize_html` 不变。
  - 删除 `0.0.19-alpha` 公开的 `RichText::link_label`、`unlink_label`、`url_label` 与 `url_placeholder`，链接面板改用 Jodit 原生界面。
  - 跟随主干的应用另外要删掉文档 JSON 的接口：`RichTextDoc`、`RichTextRules`、`RichTextError`、`RichTextErrorKind`、`RichTextToolGroup`、`RichTextTool::DEFAULT`，以及 `RichText` 的 `link_protocols`、`image_verify_token` 与 `image_unverified_tokens`。
  - `sdui-richtext-*` 界面文案的 key 整体更换。自己覆盖文案目录的应用按 `zh-CN.ftl` 对齐。
  - DOM 不再有 `trix-editor` 与 `data-trix-*`，编辑区由 Jodit 建在 `.kxed-rich-text-content` 里。
  - 脚本从 `kxed-sdui-components.js` 拆到按需加载的 `kxed-richtext.js`，只有渲染了富文本字段或正文的页面加载。vendor 目录删除 Trix 与 DOMPurify，新增 Jodit、Ace 与 js-beautify。
  - `Infolist::from_schema` 派生的条目对 `RichText` 字段显示 HTML 源文本，要显式声明 `TextEntry::rich_text`。
- **删除后台列表通用条件构造器（`FilterBuilder`），改为应用按业务声明 `AdvancedSearch`（`kxed-livecell`、`kxed-core`）**。
  - 删除 `FilterBuilder`、`FilterField`、`FilterFieldKind`、`FilterCondition`、`MAX_FILTER_RULES`、`FilterBar::{builder, advanced_modal}`、`Table::{filter_builder, advanced_filter_modal}`、`QueryFilter::{builder, advanced_modal}`、`BarFilter::builder`、`TableQuery::{conditions, filter_match, ...}`、`TableCapabilities` 旧构造器白名单方法、`SeaOrmStore::{with_allow_filter_or, with_max_filter_conditions}`、`ColumnRule::filter_ops`、`ColumnFilterOps` 及 `kxed_core::FilterOp::i18n_key`；从 `livecell::sdui` 移出 `FilterOp`/`FilterMatch` 重导出（`kxed_core::{FilterOp, FilterMatch}` 仍保留给 `procedure::ListInput`）。
  - 旧书签中的 `<表>_fc` 与 `<表>_fm` URL 参数将被静默忽略并在下一次翻页、排序或查询时自动从地址栏清除；不保留兼容开关或别名。详情见 ADVANCED-FILTER-REWORK.md 与 [SDUI-TABLES.md](crates/livecell/docs/SDUI-TABLES.md)。

- **简单分页显示「第 a-b 条」（`kxed-livecell`：`sdui::table`）**。`PaginationMode::Simple` 的分页条在上一页、当前页、下一页左侧写本页范围，与游标分页同一文案键 `sdui-pagination-range`，仍不数总数。

- **表格工具条与表头外观对齐设计（`kxed-livecell`：`sdui::table`）**。
  - 工具条与查询卡（`FiltersLayout::Query`）的搜索框左侧加放大镜图标；浮层筛选（`FiltersLayout::Light`）的触发键改为常规字重，下拉箭头换成 Lucide `chevron-down`。
  - 可排序列未排序时双箭头只在悬停或键盘聚焦时出现（触屏仍常显），右对齐列的排序箭头改放在标签右侧；行操作列的表头文字（`row_actions_label`）只对读屏可见。

- **默认空值占位从「-」改为「—」（`kxed-livecell`：`sdui`、`fly::ops`）**。
  - 表格空单元格、详情条目、`EmptyValue`、`KeyValues` 空值、`NumberFormatter` 与 `format_number` 的非有限数、审计日志列表与详情的空值都改用破折号「—」，与负号区分开。
  - 显式 `.placeholder(..)` 的不受影响。

- **表格横向滚动阴影只由一处写入（`kxed-livecell`：`sdui::table`）**。
  - 固定列的边缘阴影统一读滚动区上的 `data-shadow-start` 与 `data-shadow-end`，由 `kxedScrollShadow()` 按溢出和滚动位置维护。外观不变。
  - 删除 `data-kxed-scroll-end`。自定义样式读它的，改读 `data-shadow-end`；没有固定列的表格不再写任何阴影属性。

- **没写排布的 `FilterBar` 跟随宿主默认（`kxed-livecell`：`sdui::table`、`fly`）**。
  - `FilterBar::new()` 不再固定为显式 `Bar`：没调 `.bar()`、`.query()`、`.light()`、`.panel()` 或 `.layout(..)` 时，Fly 列表页按 `PanelDefaults::filters_layout` 排布（缺省 `Bar`），Fly 之外的表格是 `Bar`；显式选了排布的照旧优先。

- **Livecell 浮层定位改用 `@floating-ui/dom`（`kxed-livecell`：浏览器运行时）**。
  - Tooltip、Select 与日期等选择器、Menu、子菜单、Disclosure、表格列设置与筛选面板、提及、应用切换器共用的 JS 定位从自写计算换成 Floating UI 1.8.0 的 `computePosition` 与 `autoUpdate`（`offset`、`flip`、`shift`、`size`、`arrow`），方向、对齐、贴边留白 8px、朝上不压住 sticky 顶栏、与触发器等宽、放不下时限高出滚动条等行为不变。
  - 带箭头的说明面板改为渲染真实的 `<span class="kxed-tooltip-arrow">` 子元素，由 `arrow` 中间件定位（离面板边至少 5px），不再写 `data-kxed-arrow` 属性与 `--kxed-arrow-x` 变量。
  - `kxed-form-widgets.js`、`kxed-sdui-components.js`、`kxed-ui-extras.js` 各增加约 12 KB 未压缩字节，S22 运行时脚本预算随之从 226,000 B 调到 239,000 B。
  - `computeFloatingPosition` 与 `FloatingLayoutInput`、`FloatingLayoutResult`、`FloatingRect` 类型删除。
  - `positionFloating` 改为返回 `Promise<boolean>`。`overlay.css`、`menu.css`、`panel-topnav.css`、`panel-navigation.css`、`table-view.css` 里的 CSS anchor positioning（`anchor-name`、`position-area`、`position-try-fallbacks`、`position-visibility`）与不支持时的窄屏贴底退路一并删除，浮层打开后一律由 Floating UI 定位。
  - 顶栏入口列表无论浏览器都按 `overflow-x: clip` 裁掉 runtime 量宽前的溢出，不再折行。

- **字段问号提示改为上方居中并带箭头（`kxed-livecell`：`sdui`）**。
  - `.tooltip()` 的问号说明在问号上方居中并带箭头，与问号相隔 7px。
  - 贴视口左右边时面板水平平移，箭头仍对准问号；上方放不下时翻到下方，箭头随之换到上沿。箭头尺寸来自新 token `--kxed-tooltip-arrow-size`。
  - 其他 Tooltip 缺省在上方、无箭头。

- **表单必填星号移到 label 左侧（`kxed-livecell`：`sdui`、`fly`）**。字段 label、Repeater 表格表头、账户原生表单与 Fly API Token 表单的必填星号统一显示成「* 组织名称」。与 Mantine 默认的右侧星号不同，全局生效，不提供配置项。

- **Panel 里的表格默认吸顶表头，`max_height` 表格的固定列表头格不再被盖住（`kxed-livecell`：`sdui::table`）**。
  - Panel 内所有表格在 48rem 以上默认把表头吸在顶栏下沿，横向滚动与带固定操作列的表格不再需要显式调用 `sticky_header()`。
  - Panel 外与窄屏仍按 `sticky_header()` 开启，`max_height` 表格仍在自己的滚动区里吸顶。
  - 设了 `max_height` 的表格横向滚动时，起始侧固定列的表头格会被滑过的普通表头格盖住，现在固定列表头格恢复在普通表头格之上。

- **Livecell 二次确认按风险等级选用组件，内置删除与清除改用 Modal 确认（`kxed-livecell`：`fly`）**。
  - 可轻易撤销的低风险操作用 `Popconfirm`，破坏性、不可撤销或需要填内容的操作用 Modal 确认，规则写在 SDUI-LAYOUT.md「二次确认的选用」。
  - 列表行、详情与编辑页头的删除，以及死信「清除」的行内确认由气泡改为 Modal，确认键仍是危险色。
  - `PageHeader::delete` 的类型随之由 `Popconfirm` 改为 `Action`。重放、暂停与恢复、移出成员保持气泡。

- **Livecell 二次确认按风险等级选用组件，内置删除与清除改用 Modal 确认（`kxed-livecell`：`fly`）**。
  - 可轻易撤销的低风险操作用 `Popconfirm`，破坏性、不可撤销或需要填内容的操作用 Modal 确认，规则写在 SDUI-LAYOUT.md「操作按钮的颜色与二次确认」。
  - 列表行、详情与编辑页头的删除，以及死信「清除」的行内确认由气泡改为 Modal，确认键仍是危险色。
  - `PageHeader::delete` 的类型随之由 `Popconfirm` 改为 `Action`。重放、暂停与恢复、移出成员保持气泡。

- **表格列设置默认列出全部数据列，`toggleable()` 删除，`toggleable_hidden()` 改名（`kxed-livecell`：`sdui::table`）**。选择列与操作列不在列设置里。`<表>_cols` 存在时是完整的可见集合，未列入的非常显列收起；只带部分列的旧链接会让其余列随之收起，重新勾选后生效。

  | | 旧用法 | 新用法 |
  | --- | --- | --- |
  | 列可在列设置里切换 | `.toggleable()` | 不用写，默认如此 |
  | 默认收起 | `.toggleable_hidden()` | `.hidden_by_default()` |
  | 必须常显、不可取消 | 不标 `toggleable` | `.always_visible()` |

- **Livecell 菜单、弹窗、确认气泡与通知的交互与外观调整（`kxed-livecell`、`kxed-plugins`：`sdui`、`fly`）**。
  - 点击打开菜单时焦点落在面板、不预选首项，键盘打开落在当前项，悬停与焦点只在 `:focus-visible` 时有底色。
  - 菜单项打开弹窗时菜单立即收起、弹窗关闭后焦点回菜单按钮，打开确认气泡时菜单面板隐藏、气泡固定在该项正下方并随气泡一起收起（Esc 一次）。
  - `Action` 的 Modal 打开时焦点落在第一个输入或按钮，点遮罩默认关闭（含表单，已改动时拦截）。
  - `Popconfirm` 按钮与 Modal 页脚同档并设最小宽度；用户管理页停用、撤销会话与重置两步验证改用警示色，新增 `AccountForm::warning()`，「以此用户身份」确认页用它。
  - `show('panel')` 改为 `show('entry')`、`Popconfirm::placement` 在菜单项里不再生效。

- **Livecell Checkbox、Radio、Switch 补齐五档并改 token 命名（`kxed-livecell`：`sdui`、`table`）**。
  - 方框 xs 到 xl 为 16/20/24/30/36px，圆角固定 4px，Radio 圆点 6/8/10/14/16px。
  - Switch 轨道 32×16、38×20、46×24、56×30、72×36，拇指 12/14/18/22/28px、边距 2/2.5/3/3/3.5px，关闭轨道改 gray-3（暗色 dark-5），禁用态轨道取 disabled 底色、拇指 gray-0（暗色 dark-3），表格行内开关禁用态同此。
  - 选项文字与 label 行高随档（等于方框边长）。`CheckboxList` 的「全选」改为 subtle、xs 档 Button。
  - 表格行内开关固定 38×20 不变。token 改名：`--kxed-check-size-sm/md/lg`（16/20/24px）-> `--kxed-check-size-xs/sm/md`，`--kxed-switch-width-sm/md/lg`（32/38/46px）-> `--kxed-switch-width-xs/sm/md`，另增 `-lg`、`-xl`、`--kxed-radio-dot-*`、`--kxed-switch-thumb-*`、`--kxed-switch-pad-*`。

- **Livecell Select、MultiSelect、TagsInput 与 ColorPicker 的几何按五档调整（`kxed-livecell`：`sdui`）**。
  - 下拉右侧箭头列宽改为控件高减 2px，占位文字取 `--kxed-placeholder`；多选 `Select` 与 `TagsInput` 的上下内边距取多行档、标签与输入框间距按档 6/8/10/12px，最小高等于档位高，换行后随内容增高。
  - `ColorPicker` 的色块改为圆形、边长按档 16/18/22/28/36px，文本框改用正文字体。
  - 只读 `Select` 可聚焦、带 `aria-readonly`，不展开浮层。

- **Livecell NumberInput、PinInput 与 CodeEditor 的几何按五档调整（`kxed-livecell`：`sdui`）**。
  - `NumberInput` 步进列宽 xs 到 xl 为 17/24/27/31/34px，箭头 10/14/16/18/20px，去掉两键间的分隔线，`suffix` 移到步进列左侧。
  - `PinInput` 格间距由 8px 改 12px，空格默认显示 `○`，聚焦格隐藏占位符。`CodeEditor` 字号取输入字号减 2px，行高 1.55，内边距随档。

- **Livecell 日期一族的输入框改为按钮（`kxed-livecell`：`sdui`、`table`）**。
  - `DatePicker`、`DateTimePicker`、`TimePicker`、`RangePicker` 与表格的 `DateRangeFilter` 整个输入框是 `<button class="kxed-date-input">`，点击、Enter 或 Space 打开浮层，不能键入。
  - 按钮里显示格式化文字，真实值在隐藏载体 `{name}-value` 里提交。右侧图标区画日历或时钟图标，宽 `calc(var(--kxed-input-height) - 2px)`、取 `--kxed-muted`、不接指针。
  - `DateTimePicker` 的显示文字按服务端时间显示规则写成 `2026-09-05 14:30`。
  - 月历的日、月、年格子、区间月历与时间面板每一列只有一个 `tabindex="0"` 停靠格（已选、今天、第一个可用），方向键移动停靠格，Esc 关闭后焦点回到按钮。
  - 只读的按钮外观不变、打不开浮层；禁用沿用字段外壳的禁用外观。

- **Livecell 下拉与日历浮层（`kxed-livecell`：`sdui`、`table`、`browser`）**。
  - `Select` 新增 `clearable()`，有值且可编辑时才显示清除键；没有 `clearable()` 就没有清空入口，选项列表里不再有「未选择」空项（破坏性：原来的空值选项与「可选、可搜索单选与多选自带清除键」的行为取消，要清空须显式 `clearable()`）。
  - 筛选栏、分页等轻量下拉的触发键由 `<button>` 改为与表单 `Select` 相同的 `div role="combobox" tabindex="0"`，带 `aria-label`。
  - 表格 `ActionSelectColumn` 的可编辑触发键由 light 改为 subtle，带「列名: 当前值」的 `aria-label`，只读徽章仍是 light。
  - `Menu` 新增 `aria_label()`。日、区间月历的今天（UTC 日历日）带 `data-today="true"`，画 1px 边框。
  - 高级筛选弹窗用 `inset` 加 auto 外边距居中、不再常驻 `transform`，里面的下拉与日历不再被弹窗下沿裁切。
  - 朝上展开的浮层按顶栏下沿限高，不盖住顶栏。

  | 旧用法或旧外观 | 新 | 保留旧行为 |
  | --- | --- | --- |
  | 日期输入框可键入 ISO 值，聚焦即展开浮层 | 输入框是按钮，点击、Enter 或 Space 才展开，不能键入 | 无；要键入的场景用 `TextInput` 加 `date` 规则 |
  | 输入框旁的独立日历键 `.kxed-date-trigger`、`ElementKind::DATE_TRIGGER` | 删除，图标画在输入框右侧图标区 | 无 |
  | `DatePicker::calendar_open_label`（及文案键 `sdui-calendar-open`） | 删除，按钮的名字取字段标签 | 无 |
  | `RangePicker::start_label`/`end_label`、`DateRangeFilter::labels`（及文案键 `sdui-range-start`、`sdui-range-end`、`sdui-date-from`、`sdui-date-to`） | 删除，起止两端只是按钮里的文字，空的一端显示 `start_placeholder`/`end_placeholder` | 无 |
  | `DateTimePicker` 显示 `2026-09-05T14:30` | 显示 `2026-09-05 14:30`，提交值不变 | 无 |
  | 按 `input.kxed-input`、`input[data-kxed-range-part]` 的 `id` 找日期控件 | 按钮 `id` 取字段名，值在 `#{name}-value`（`data-kxed-carrier`）里；区间两端的 `data-kxed-range-part` 成为隐藏状态框 | 改选择器 |

- **Livecell 密码显示键统一为一个部件（`kxed-livecell`：`sdui`）**。
  - SDUI 的 `revealable` 与账户页 `AccountInput` 共用同一个 subtle gray 正方形 ActionIcon，边长按字段档位 xs 到 xl 为 22/26/28/32/40px，图标 16/20/22/24/28px，放在输入框外框以内的 section 里居中，无底色。
  - 显示键在 Tab 序里，排在密码框之后。
  - 鼠标点击后焦点留在输入框。输入框禁用时不再渲染显示键。删除 `ElementKind::PASSWORD_REVEAL`、`.kxed-password-reveal`、`.kxed-password-toggle` 与 `.kxed-affix > .kxed-button` 规则。

- **Livecell 危险色动作在 default 位置改取 outline（`kxed-livecell`：`sdui`、`fly`）**。
  - 页头与批量操作条这类默认 `Default` 的位置上，写了 `Color::Danger` 却没写变体的动作改画 red outline，以前是不带颜色的中性按钮。
  - 危险动作只认 `Color::Danger`，框架不按动作名推断。

  | 旧外观 | 新外观 | 要保持旧外观 |
  | --- | --- | --- |
  | 页头、`ActionBar` 里只写 `.color(Color::Danger)` 的动作：灰色 default | red outline | 显式写 `.variant_default()` |

- **Livecell 字段外壳照 Mantine Input.Wrapper（`kxed-livecell`：`sdui`、`fly`）**。
  - 字段的说明文字（`helper_text`）从输入框下方挪到 label 与输入框之间，顺序为 label、说明、输入框、错误。
  - 勾选类字段的说明仍跟在 label 后。表单 label 字号随字段档位（xs 到 xl 为 12/14/16/18/20px），行高 1.55。
  - 说明与错误比档位字号小 2px，行高 1.2，分别与输入框隔 5px，label 行与下一行隔 4px。表格工具条、筛选栏与空态里的 `.kxed-label` 不变。
  - 必填星号与错误文字在暗色下改用 red-8。错误态的输入文字、placeholder 与前后缀也换成错误色。
  - 前后缀（`prefix`、`suffix`）不再是带浅灰底的附加块，改画在外框以内：无底色、dimmed 色、内容居中，最小宽为控件高度减 2px，长文本按内容撑宽、不截断，相邻一侧的输入内边距归零。
  - 输入框类禁用时边框不再变色，改为 opacity 0.6。删去与默认边框同值的悬停边框规则。

  | 旧外观 | 新外观 | 要保持旧外观 |
  | --- | --- | --- |
  | 只读的输入框、TagsInput、PinInput、KeyValue 行、代码与 Markdown 编辑器、富文本、选择器触发器：gray-1 底色 | 与可编辑相同，只隐藏插入光标 | 锁定字段需要看得出来时改用 `disabled` |

- **Livecell `Textarea::autosize()` 随内容增高，新增 `min_rows` 与 `max_rows`（`kxed-livecell`：`sdui`）**。
  - `autosize()` 以前只输出属性、高度不变；现在用 CSS `field-sizing: content` 随内容增高，不跑测量脚本，`min_rows`、`max_rows` 限定上下限，超过上限出现滚动条，开了 autosize 时 `rows` 不生效。
  - Textarea 的上下内边距按档位 xs 到 xl 为 4.5/5.5/7/9.5/13px，行高 1.55，不再能拖拽改大小。

- **Livecell 失焦校验不再要求字段输入过（`kxed-livecell`：`browser`）**。字段聚焦过再失焦就按 `data-livecell-rules` 判，Tab 扫过空的必填字段会立即报错；以前只有输入过的字段才在失焦时判，新建页跳过空字段不报错、编辑页清空已有值才报错，两页表现不一致。

#### 主题、按钮与组件外观

- **最低浏览器版本（`kxed-livecell`：样式）**。最低支持 Chrome 129、Safari 18.4、Firefox 133，Edge 同 Chrome。更低版本的浏览器可能出现弹出层错位或样式失效。请确认你的用户浏览器不低于这组版本。见[浏览器要求](crates/livecell/docs/LIVECELL.md#浏览器要求)。

- **Livecell 响应式断点改用 Mantine 默认值（`kxed-livecell`：样式、浏览器 runtime）**。断点由 30、40、48、64rem 改为 Mantine 的 36、48、62、75rem，媒体查询与栅格容器查询共用，一律写 `(width < N)` 或 `(width >= N)`。`cargo xtask code-shape` 会拒绝旧写法和五档（36、48、62、75、88rem）之外的取值。
  - 窄屏布局（表格堆叠成卡片、筛选抽屉、通知滑入方向、`hidden_on_narrow()`）的分界从 640px 改到 576px。账号页窄屏分界从 832px 改到 768px。导航收进抽屉仍在 768px。
  - 栅格 `_sm`、`_md`、`_lg` 与 Mantine 的同名档位对齐：`_sm` 从 480px 起改为 768px 起，`_md` 从 768px 起改为 992px 起，`_lg` 从 1024px 起改为 1200px 起。视口模式与容器查询模式取值相同。API 名与 CSS 变量名不变。
  - 视口正好等于断点宽度时，窄屏规则与宽屏规则不再同时命中。查询抽屉的 `media` 参数同步为 `(width < 36rem)`。

- **Livecell 静态面统一去阴影，只靠边框区分（`kxed-livecell`：样式）**。
  - Card 与 `data-kxed-surface` 外框、Widget、仪表盘筛选栏、查询筛选区、列表卡片、Fly 列表页表格外框、分步表单纸面、账号页的工作区卡片与表单卡片、登录页面板不再画阴影，它们本来就有 1px 边框，外观上只是少了一层投影。
  - `Card::hoverable()` 的悬停反馈由抬升阴影改为边框加深。菜单、下拉、弹窗、抽屉、通知、提示、全局搜索与移动端滑出层等浮在内容上方的层，以及滑块圆钮、分段选中块、表格固定列边缘阴影和聚焦环不变。

- **Livecell 全局样式基线（`kxed-livecell`：资源 `livecell.css`）**。
  - 所有元素与伪元素统一 `box-sizing: border-box`；`input`、`button`、`textarea`、`select` 跟随页面字体（`font: inherit`），`button` 与 `select` 不做大小写变换。
  - 窄屏下阻止浏览器自行放大字号。`raw_html` 里没写 class 的元素同样按这套基线排版。

- **Livecell 内置动作按风险定按钮颜色（`kxed-livecell`、`kxed-plugins`：`fly`、`cron_ops`、`notify_ops`）**。
  - 不可恢复用 `Color::Danger`，可恢复的状态切换或立即触发外部动作用 `Color::Warning`，普通确认用主色，查看类用中性色，不用成功绿表示动作。
  - 内置动作改为 Warning 的有：死信与通知死信的「重放」（行内与批量，此前中性或默认）、队列与 Cron 的「恢复」、Cron 的「立即执行」、用户管理的「启用」、成员的「移出」（此前 Danger）、回收站的「恢复」（行内与批量，此前中性）。
  - 规则与确认组件合并在 SDUI-LAYOUT.md「操作按钮的颜色与二次确认」。

- **Livecell 按钮的变体与颜色改为 Mantine Button 的写法（`kxed-livecell`：`sdui`、`fly`）**。
  - `Variant` 改为 `Default`、`Filled`、`Light`、`Outline`、`Subtle`、`Transparent`、`White`，默认 `Filled`。
  - `Color` 默认 `Primary`；两者互相独立，`Default` 变体下颜色不参与。按钮类控件（`Button`、`Action`、`Menu`、`Popconfirm`、`Popover`、`ActionGroup`、`ToggleAction`，以及画成按钮的 `Link`）什么都不写时是主色实心按钮。
  - 新增变体简写 `.variant_default()`、`.transparent()`、`.white()`。
  - `.primary()`、`.danger()`、`.warning()` 只设颜色。类名统一为 `kxed-button-<variant>`，按钮按下不再加深底色，禁用态边框透明。
  - 确认弹窗与 Popconfirm 的确认按钮不再在触发按钮为中性时改用主色，直接继承触发按钮的颜色（默认即主色）。
  - 框架生成的界面在需要中性外观的位置显式指定变体：取消、返回、重试、刷新、筛选与回收站切换用 `Default`，行内删除、工具栏图标键与「更多」菜单用灰色 `Subtle`，新建与编辑入口用 `Filled`。
  - 调用方显式写的变体与尺寸总是照画，框架不再改写：页头「至多一个实心主按钮」的自动降级已删除，带确认的页头动作也不再按颜色改成描边。
  - 没写变体或尺寸的按钮类控件按所在位置取默认，对应 Mantine 用 theme 或 context 换组件 defaultProps 的做法：解析顺序是调用方显式值、位置默认、`Filled` / `Md`。
  - 位置有两个，不分控件类型，也不分 SDUI 与 Fly：页头动作区（`PageHeader`、`PageLayout` 页头、`ResourcePage`）默认 `Default`。
  - 表格行内（`Table::row_actions`、`ActionSet::row`、Fly 资源行内操作）默认小号 `Subtle`（颜色照调用方，没写是主色）。
  - 位置由渲染它的容器写进 `ClosureCtx`（新增 `PositionDefault::TABLE_ROW` / `PAGE_HEADER` 与 `ClosureCtx::at_position`、`without_position`、`position`）。
  - Popconfirm、Modal、Drawer、Popover 面板与下拉菜单面板不继承触发按钮所在的位置。
  - 下拉菜单项不是按钮，不再带 `kxed-button-<variant>` 类与尺寸属性（`ActionChrome::menu_item`）。
  - `ActionChrome` 的 `variant` 与 `size` 因此改为 `Option`。
  - `Default` 变体不显示颜色，所以只写了 `.color(Color::Danger)` 的资源动作在页头是中性按钮、在行内是红色 subtle。
  - 要在页头显示颜色就显式写变体，例如 `.variant(Variant::Filled).color(Color::Danger)`。

  | 旧写法 | 新写法 |
  | --- | --- |
  | 未指定变体与颜色的按钮（中性外观） | 默认变为主色实心；要中性外观写 `.variant_default()`。表格行内与页头动作区里的按钮按位置取默认，见上 |
  | `.outlined()` / `Variant::Outlined` | `.outline()` / `Variant::Outline`；没设颜色的旧描边按钮是中性外观，改写 `.variant_default()` |
  | `.ghost()` / `Variant::Ghost` | `.subtle()` / `Variant::Subtle`；没设颜色的旧 ghost 按钮是正文色，改写 `.subtle().color(Color::Gray)` |
  | `Color::Default` 用在按钮上 | `.variant_default()`；与 `.outlined()` 合用时同样只写 `.variant_default()` |
  | `Color::Default` 用在徽章、状态色、时间线等非按钮处 | `Color::Gray` |
  | 手写 class `kxed-color-default` | `kxed-button-default`（按钮）或 `kxed-color-gray`（非按钮） |
  | 手写 class `kxed-button-outlined` / `kxed-button-ghost` | `kxed-button-outline` / `kxed-button-subtle`；不带颜色 class 时分别改为 `kxed-button-default` / `kxed-button-subtle kxed-color-gray` |
  | 不带变体与颜色 class 的手写 `kxed-button` | 现在按主色实心画；要中性外观加 `kxed-button-default` |
  | `ResourceAction` 的 `configure(|a| a.color(Color::Danger))`，要在页头显示红色 | `configure(|a| a.variant(Variant::Filled).color(Color::Danger))`；不写变体时页头中性、行内红色 subtle |
  | 直接赋值 `chrome.variant = Closure::value(v)` / `chrome.size = Closure::value(s)` | `Closure::value(Some(v))` / `Closure::value(Some(s))`；读实际值用 `chrome.resolved_variant(ctx)` / `resolved_size(ctx)` |

- **Livecell 主题取值改为 Mantine 9.9.1 默认主题（`kxed-livecell`：`sdui`）**。
  - `tokens.css` 的色板、语义色、表面色、圆角、字号、行高、标题和阴影改取 Mantine 的值，亮暗两套都按 Mantine 的变体规则取档：实心亮 6 暗 8、悬停亮 7 暗 9、浅底亮 1/2 暗 9 档混黑、浅底文字亮 9 暗 0、文字与描边亮 6 暗 4。
  - 默认圆角从 6px 改为 8px（`--kxed-radius` 指向 `md`），圆角档改为 2/4/8/16/32px 并恢复 `--kxed-radius-lg`，`Radius::Lg` 改指它。
  - 字号 `lg`/`xl` 改为 18/20px，标题改为 `--kxed-font-size-h1` 到 `h6`（34 到 14px）。
  - 新增 `--kxed-font-weight-bold`、`--kxed-spacing-xs` 到 `xl`、正文基础字号 `--kxed-font-size-body` 与 `--kxed-line-height-body`（16px / 1.55）。
  - 表格、导航、标签页、菜单项与输入类控件各自取 14px，不随正文变大。实心按钮在所有颜色上都配白字，黄绿与黄不再用深色字。
  - 字体栈去掉开头的 Inter，只用系统字体。`PanelTheme::primary` 按同一套规则派生，自定义颜色按 Mantine 对非主题色的处理。
  - 删除：`--kxed-focus-ring-shadow`、`--kxed-danger-ring-shadow`（输入聚焦只换边框色，不再有光晕）、`--kxed-elevated-highlight`（暗色浮层不再有顶部高光）、`--kxed-role-active`，以及命名色的 `--kxed-tone-text`、`--kxed-tone-fill*`。
  - 不再设对比度下限，配色以默认主题取值为准：次要文字、占位符、禁用文字与状态色的实心、浅底、描边不保证 4.5:1；浏览器门禁的 axe 不再检查 color-contrast。
  - 字重改为三档 `--kxed-font-weight-regular` 400、`medium` 600、`bold` 700：`medium` 从 500 改为 600，删除 `--kxed-font-weight-semibold`。按钮、label、名称列、选中页签等读 `medium` 的地方随之从 500 变为 600。

  | 旧写法 | 新写法 |
  | --- | --- |
  | `var(--kxed-font-weight-semibold)` | `var(--kxed-font-weight-medium)`（同为 600） |
  | `var(--kxed-font-weight-medium)` 要保持 500 | 没有 500 档；要细一档写 `var(--kxed-font-weight-regular)` |

- **Livecell `Size` 档名改为 Mantine 的 xs 到 xl，默认档改为 `Sm`（`kxed-livecell`：`sdui`、`fly`）**。
  - 档名整体下移一档，同名档的几何因此变了；按钮与输入类高度为 30/36/42/50/60px，新增 `Lg`、`Xl` 与按钮专用的 `CompactXs` 到 `CompactXl`（高 22/26/30/34/40px）。
  - 按钮左右内边距改为 14/18/22/26/32px，输入框左右内边距改为高度的 1/3。`Lg`、`Xl` 暂时只有按钮、输入类、SegmentedControl 与 Skeleton 有专属几何，其余组件回落到 `Md`。
  - 表格行内动作的位置默认改为 `CompactXs`。

  | 旧写法 | 新写法（外观不变） |
  | --- | --- |
  | `Size::Xs`（24px） | 已删除；按钮改 `Size::CompactXs`（22px），其余控件改 `Size::Xs`（30px） |
  | `Size::Sm` | `Size::Xs` |
  | `Size::Md`（默认）或不写 | `Size::Sm`（默认）或不写 |
  | `Size::Lg` | `Size::Md` |
  | `data-kxed-size="sm"` / `"lg"` | `"xs"` / `"md"`；旧 `"xs"` 按钮改 `"compact-xs"` |
  | `--kxed-control-height-sm/md/lg` | `--kxed-control-height-xs/sm/md`；`--kxed-control-height-compact` 改 `-compact-xs`，旧 `-xs`（24px）改 `--kxed-hit-min` |
  | `--kxed-button-px-*`、`--kxed-input-px-*` | 同样下移一档 |

- **Livecell 关闭键统一为 `sdui::close_button`，外观照 Mantine CloseButton（`kxed-livecell`：`sdui`、`browser`）**。
  - 新增 `close_button(label, Size, CloseVariant, extra)` 与 `CloseVariant::{Subtle, Transparent}`。
  - Modal、Drawer、通知、Alert、页签、Transfer、表格筛选、输入框清除键、已选项移除键与 runtime 自建通知都改用它，TS 侧共用 `dom/close-button.ts`。
  - 尺寸 xs 到 xl 为 18/22/28/34/44px，默认 md；叉号占按钮 70%；文字色亮 gray-7 暗 dark-1，`Subtle` 悬停底亮 gray-0 暗 dark-6，`Transparent` 无悬停底。
  - 禁用时不透明度 0.6。输入框清除键随字段档位，圆角改为默认圆角。runtime 自建通知（命令失败、复制、回滚、草稿恢复、重连）的关闭键原来没画出叉号，现已修复。
  - 新增 `--kxed-icon-button-lg`、`-xl`。

  | 旧写法 | 新写法 |
  | --- | --- |
  | `sdui::close_icon()` | 已删除；关闭键改用 `sdui::close_button(...)` |
  | `ElementKind::MODAL_CLOSE`、`NOTIFICATION_CLOSE` 含 `kxed-close-button` | 只含定位类，`kxed-close-button` 由 `close_button` 写出 |
  | 输入框内已选项的 `.kxed-tag-close` 可 Tab 聚焦 | `tabindex="-1"` 加 `aria-hidden`，键盘用 Backspace 删除；独立 `Tag` 的移除键仍可聚焦 |
  | `*-close`、`*-clear`、`*-remove` 各自的尺寸与配色 | 只保留定位，外观由 `.kxed-close-button` 给出 |

- **Livecell Rating 尺寸与状态照 Mantine（`kxed-livecell`：`sdui`）**。
  - 星的边长 xs 到 xl 为 14/18/20/28/32px，默认 sm；星间距为 0；悬停的那颗放大 1.1 倍。
  - 禁用只禁交互，不换颜色。星与清除键改为内联 SVG（新增 `icons::star()`），不再用 CSS mask。
  - 清除键仍需 `.allow_clear()` 开启。`allow_half()` 的半星不再是一颗缩小的星，改照 Mantine 的 fractions 把同一颗星裁成两半：起始一半取 n - 0.5，结束一半取 n；只读态的半颗星同样按一半裁切。

  | 旧写法 | 新写法 |
  | --- | --- |
  | `--kxed-rating-size-md`、`--kxed-rating-size-lg` | `--kxed-rating-size-xs` 到 `--kxed-rating-size-xl` |
  | 禁用时星换 disabled 色 | 颜色不变，整体 `pointer-events: none` |

- **新增 Livecell `Burger`，Panel 顶栏的抽屉开关改用它（`kxed-livecell`：`sdui`）**。
  - `Burger::make(aria_label)` 是三线菜单键，`opened()` / `opened_if(..)` 时中线消失、上下两线转成 X，线宽 xs 到 xl 为 12/18/24/34/42px，默认 md，点击区是线宽加 10px，无底色与悬停底，线色亮色为黑、暗色为白，开合过渡 300ms ease。
  - Panel 顶栏在窄屏用 Burger sm 档（28px）开合抽屉，X 形与 `aria-expanded` 绑同一个状态。
  - `ElementKind::PANEL_TOGGLE_ICON` 已删除。

- **Livecell 下拉触发器右侧改为上下箭头图标（`kxed-livecell`：`sdui`）**。
  - `Select`、`TreeSelect`、表格筛选下拉与 key-value 的键下拉不再用 CSS 画实心三角，改在右侧渲染 `.kxed-combobox-chevron`（新增 `icons::chevrons_up_down()`），边长 xs 到 xl 为 14/18/20/24/28px，灰色，字段出错时变为 danger 色。
  - 右侧留出一个控件高的位置，可清空且已有值时清除键显示在箭头左侧。key-value 的原生 `<select>` 外面多了一层 `.kxed-native-select`。

- **Livecell `Group` 改为 Mantine Group，新增 `Stack`（`kxed-livecell`：`sdui`）**。
  - `Group` 现在把子组件横排：默认换行、竖向居中、间距 16px，可用 `gap(Size)`、`justify(FlexJustify)`、`align(FlexAlign)`、`nowrap()`、`grow()` 调整。
  - 原来竖排、字段间距 16px 的 `Group` 改用 `Stack::make()`，外观不变。
  - `Stack` 同样支持 `gap`、`justify`、`align`。间距档照 Mantine `theme.spacing`：xs 10、sm 12、md 16、lg 20、xl 32px。

  | 旧写法 | 新写法 |
  | --- | --- |
  | `Group::make().schema(..)`（竖排字段） | `Stack::make().schema(..)` |

- **新增 Livecell `ActionIcon`，图标触发器画成它（`kxed-livecell`：`sdui`、`fly`）**。
  - `ActionIcon::make(label, icon)` 照 Mantine ActionIcon：默认 `Filled`、主色、md 档，边长 xs 到 xl 为 18/22/28/34/44px。
  - `label` 只写进 `aria-label`。产物是画成 ActionIcon 的 `Button`，变体、颜色、禁用、忙碌、tooltip、badge 都与按钮同一套，按下下移 1px。
  - 菜单项虽借用按钮 class，但不再吃按钮的悬停色与按下位移，悬停底色为亮色 gray-1、暗色 dark-4（新增 `--kxed-menu-item-hover`，账户菜单同用）。
  - `Action`、`Menu`、`Popconfirm`、`Popover`、`ToggleAction`、`ActionGroup`、`Link` 等触发器写 `hidden_label()` 时画成同一个 ActionIcon。
  - 新增 `Size::InputXs` 到 `InputXl`（30/36/42/50/60px，只有 ActionIcon 认，其余组件当默认档，关闭键取同名常规档）与 `Size::regular()`。
  - `PositionDefault` 新增 `icon_size`，表格行内为 `Sm`、页头为 `InputSm`。
  - 图标边长 xs、sm 为 14px，md、input-xs、input-sm 为 16px，其余为 20px。
  - Fly 顶栏通知铃取 `InputSm`，外观不变。顶栏图标按钮的方形特例已删除。

  | 旧写法 | 新写法 |
  | --- | --- |
  | `Button::make(label).hidden_label().icon(icon)` | `ActionIcon::make(label, icon)`；`Button` 不再有 `hidden_label()` / `hidden_label_if(..)` |
  | 图标触发器 `.size(Size::Xs)`（30px 方块） | `.size(Size::InputXs)`；`Size::Xs` 在 ActionIcon 上是 18px |
  | 不在位置上的图标触发器（36px 方块） | 默认 md 28px，要 36px 写 `.size(Size::InputSm)` |
  | `ElementKind::ACTION_ICON`、`.kxed-action-icon`（按钮里包图标的 span） | `ElementKind::BUTTON_SECTION`、`.kxed-button-section`；`ACTION_ICON` 与 `.kxed-action-icon` 改指 ActionIcon 根元素 |
  | 自定义 action 的 `hidden_label()` 来自 `action_chrome_builders!` | 另写 `action_hidden_label_builders!(Type)`；`action_builders!` 已包含 |

- **Livecell 按钮加载态、图标 section 与行内档位照 Mantine Button（`kxed-livecell`：`sdui`）**。
  - 忙碌超过 `--kxed-delay-busy` 后，按钮的文字与图标变透明、宽度不变，正中叠一个加载圈：Button 边长为按钮高度的 1/1.8，ActionIcon 为方块边长的 0.55，环宽为边长的 1/8，颜色取按钮文字色，转一圈 1.2s（减少动态效果时 2.4s）。
  - 按钮上另加一层亮色白、暗色黑的 15% 遮罩（新增 `--kxed-loading-overlay`、`--kxed-loop-loader`）。
  - 加载圈不再挤在文字前面。带图标的一侧内边距收到 2/3，图标与文字间距为 `--kxed-spacing-xs`（10px）。
  - 图标 span 带 `data-position="start"` 或 `"end"`。表格行内按钮与 SDUI 自带的行内控件（上移、下移等）不再由 `tables.css` 改写高度、内边距与字号，统一取位置默认的 compact-xs 档（22px），行内控件写出 `data-kxed-size="compact-xs"`。
  - Fly 列表行内的删除键改为 subtle 红色，确认气泡里的确认键仍为实心红。

- **Livecell 复制键的可访问名带上复制对象，行内开关改为 sm 档，金额输入改为左对齐（`kxed-livecell`：`sdui`）**。
  - 表单字段、Infolist entry 与表格复制列的复制键 `aria-label` 从「Copy」改为「Copy: 字段名」（列表里是列名），同页多个复制键读屏能分清。
  - 带输入外框的字段，复制键从输入框外面挪进外框以内的右侧 section（排在 `suffix` 之后），边长随字段档位，与密码显示键共用 `--kxed-section-action-size-*` 与 `--kxed-section-action-glyph-*`（原 `--kxed-reveal-size-*`、`--kxed-reveal-glyph-*`）。
  - `ActionToggleColumn` 的开关从 32×16 改为 38×20，与表单里的 Switch 同档。
  - `MoneyInput` 的输入文字改为左对齐，与 `NumberInput` 一致，仍用等宽数字。
  - 表格里的金额列照旧右对齐。`NumberInput::integer()` 输出 `inputmode="numeric"`，手机上弹纯数字键盘。

- **Livecell 复制键统一为一个部件（`kxed-livecell`：`sdui`、`browser`、`fly`）**。
  - `Code` 块、表格复制列、Infolist entry、表单字段、`JsonView` 与 Fly 详情页标题的复制键都画成 subtle 灰色 ActionIcon（复制图标），不带悬停说明。
  - 表格单元格为 sm（22px），`JsonView` 为 xs，其余为 md。复制成功后图标换成勾、颜色换成 teal，1 秒后复原，同时弹出「已复制」通知。
  - `copy_label` 现在是可访问名，不再是按钮上的可见文字。复制键外层不再有 `kxed-action-tooltip` 容器，针对它写的样式改选 `[data-kxed-copy-button]`。
  - 新增 i18n key `sdui-copied`。

  | 旧写法 | 新写法 |
  | --- | --- |
  | `ElementKind::COPY_BUTTON`、`ElementKind::INFOLIST_COPY` | 已删除，没有替代常量 |
  | `.kxed-copy-button`、`.kxed-field-copy`、`.kxed-infolist-copy` | `[data-kxed-copy-button]` |
  | Fly 详情页复制键的 `data-kxed-copy` | 已删除，只保留 `data-livecell-copy` |

- **Livecell 条目按钮与表格工具条入口改用 Button 和 ActionIcon（`kxed-livecell`：`sdui`）**。
  - Repeater、Builder、KeyValue、FileUpload 的上移、下移、复制、折叠改为 subtle 灰色 ActionIcon，删除改为 subtle 红色 ActionIcon，上传条目的下载改为 subtle 灰色图标键，原来的文字只留作可访问名。
  - 这些图标键比所在字段高一档（字段默认 sm 时为 md 28px，md 字段为 lg 34px）。
  - 「添加条目」「添加块类型」改为 default 变体 Button，档位随所在字段（字段 `.size(Size::Md)` 时添加键也是 md 档），宽度随文字，不再撑满整行。
  - 同一条目的操作键、Builder 的类型键、表格列设置里的左移右移与固定方式键各自合成一组（`.kxed-button-group`）：组内间距为 0，首尾只留外侧圆角，相邻描边拼成 1px。
  - Builder 类型键放不下时在类型行内横向滚动，不撑破所在容器与页面。列设置的左移、右移、固定左、固定右、取消固定改为只有图标的 subtle 灰色 ActionIcon（文字进可访问名与悬停说明）。
  - 生效的固定方式画成 light 主色，列未固定时「取消固定」禁用。表格工具条的「筛选」与「列设置」入口画成 default 变体 Button，仍是 `<details>/<summary>`，键盘行为不变。

  | 旧写法 | 新写法 |
  | --- | --- |
  | `.kxed-repeater-add`、`-remove`、`-toggle`，`.kxed-builder-toggle` | `.kxed-button` 或 `.kxed-action-icon` |
  | `.kxed-key-value-reorder`、`-add`、`-delete`，`.kxed-file-action`、`.kxed-file-delete` | `.kxed-button` 或 `.kxed-action-icon` |
  | `ElementKind::REPEATER_ADD`、`REPEATER_REMOVE`、`REPEATER_TOGGLE`、`BUILDER_TOGGLE`、`KEY_VALUE_REORDER`、`KEY_VALUE_ADD`、`KEY_VALUE_DELETE`、`FILE_ACTION` | 已删除 |

- **Livecell 按下反馈照 Mantine 的全局 active 类（`kxed-livecell`：`sdui`）**。
  - 只有按钮、关闭键、图标键与分页控件按下时下移 1px，分页的当前页也下移；按下不再换底色，保持 hover 色。
  - 页签、分段、Chip、ToggleButtons、日历格与导航、日期与 LightFilter 触发器、用户菜单与租户切换触发器、表头排序、Spoiler 不再下移。
  - 菜单项、选项、树行、导航项、Transfer 行、折叠面板标题与数字输入步进键不再叠底色。`--kxed-press-tint` 已删除。

#### 维护和检查方式

- **按改动选择服务测试时不再漏掉特殊路径**。`cargo xtask services rounds --affected` 可以识别中文和换行文件名，跨目录改名时同时检查原目录和新目录。

- **提交和推送只检查改动范围**。[提交钩子](.githooks/pre-commit)按暂存的 `Cargo.toml` 选择 edition，分批检查暂存文件。推送到 `main` 和其他分支时，只检查变动的 Rust 文件格式和直接改动包的编译结果。全仓 `ci-fast` 交给远端 CI，本地可手动复现。

- **纯文档推送只做严格文档检查**。[推送钩子](tools/xtask/README.md#推送前快检)逐个检查待推提交。纯文档检查使用单独的构建缓存。多个工作区共用同一个 `xtask` 时，工具从调用目录定位仓库，避免误查其他检出。

- **advisory 门禁只拦漏洞、unsound 与 yanked**。unmaintained 公告照常打印但不再让 `cargo xtask gate` 失败：chrono 与 pin-utils 经 cedar-policy-core、async-imap 等必选依赖进入锁文件，上游没有替代版本；审计仍不带任何 ignore。

- **`cargo xtask code-shape` 不再限制样式文件的行数，断点检查覆盖容器查询（`xtask`）**。断点的写法与取值检查同时管 `@media` 与 `@container`，条件换行时也能查到。其他代码文件仍最多 350 行。

- **配置目录支持从可执行文件旁加载**。默认先读工作目录的 `config/`，找不到再查可执行文件旁的同名目录。显式指定 `--config-dir` 或 `KXED_CONFIG_DIR` 后，目录缺失会报错。部署前按[配置参考](docs/reference/CONFIGURATION.md)用启动时的同一组参数预检。

- **邮件按协议划分配置**。升级时将旧 `mail` 发信字段移到 `mail.smtp`，`mail_imap` 与 `mail_pop3` 改为 `mail.imap` 和 `mail.pop3`。三个协议统一注册 `MailPlugin`，更新环境变量中的段名。示例见[邮件接入](crates/plugins/docs/MAIL.md#配置)。

- **文档按使用任务重新组织**。从[文档首页](docs/README.md)选择教程、操作、参考、原理或维护入口。[能力索引](docs/reference/CAPABILITIES.md)列出主包的全部 Cargo 特性和对应手册。[设计资料](docs/design/README.md)区分已实现接口和宿主职责。新增[独立监听](docs/guide/32-jsonrpc-listener.md)、[事务清理](docs/guide/33-transaction-timeout.md)和[表单写入](docs/guide/34-fly-records.md)三个可执行教程。

### 修复

- **雪花节点编号支持按部署作业与实例注入（`kxed-utils`：`id`）**。未显式调用 `init_node_id` 时优先读取 `KXED_SNOWFLAKE_NODE_ID_BASE` 与 `KXED_SNOWFLAKE_NODE_ID_OFFSET`，节点编号取两者之和；未配置时才回退到主机名与进程 ID 的哈希。此前同节点上主机名相同、PID 都为 1 的多个容器会推导出同一节点编号，同毫秒生成的雪花 ID 会相撞。见[统一 64 位时间有序数字 ID](crates/utils/README.md#统一-64-位时间有序数字-id-snowflakeid)。
- **大型异步 Future 体积压至 8 KB 以下并启用 8 KB 门禁（`kxed`、`kxed-runtime`、`kxed-livecell`、`kxed-plugins`）**。拆分异步状态机热路径与互斥分支并按需 `Box::pin`，将跨 `.await` 的大栈数组缓冲改为堆分配，避免深调用栈下的栈拷贝开销与栈溢出风险。工作区默认启用 `clippy::large_futures`（`future-size-threshold = 8192`），`manifest-check` 校验各成员包继承工作区 lints，`code-shape` 禁止静默 `allow(clippy::large_futures)` 绕过。
- **抽屉形态的动作弹窗会加载异步选项（`kxed-livecell`：`sdui`、`fly`）**。`Modal::slide_over()` 里的 `options_async`、`options_async_with` 与远程选项第一页此前一直是空的，编辑时已选值也显示不出名称。抽屉的开合现在与居中弹窗同用 `$ui:modal:<key>` 并立即回传，打开时取数、重挂后重取、提交成功后由服务端收起都走同一条路径。编辑后取消再打开，抽屉不再带着取消掉的输入。按 `$drawer.action-<key>` 读写开合的测试与脚本改用 `modal_open_field(key)`。见[确认弹窗](crates/livecell/docs/SDUI-FORMS.md#确认弹窗)。
- **详情条目上下居中（`kxed-livecell`：`web`）**。取值此前固定至少 26px 高，文字贴着上沿，单行条目在白面板里偏上。现在按一行字高排，行距仍是 12px，详情页因此略微变紧。
- **表格行的悬停底色改为浅蓝（`kxed-livecell`：`web`）**。此前的浅灰与表格外面的灰底区块几乎一样。悬停、选中、选中且悬停现在是依次加深的三档主色，明暗两种配色都成立。按旧颜色做的截图要重做。见[交互状态](crates/livecell/docs/SDUI-DESIGN.md#交互状态)。
- **分节和部件里的表格，列设置与动作并进标题带（`kxed-livecell`：`web`）**。正文只有一张表、工具条又只有动作或列设置时，不再单独占一行。例外情形见[灰底区块](crates/livecell/docs/SDUI-LAYOUT.md#灰底区块)。
- **关联子表的副标题与页签、表头左对齐（`kxed-livecell`：`web`）**。`EmbeddedRelation::configured` 里写了 `ListPage::subheading` 时，说明此前贴着灰底左边、下面空出一截，现在是标题带下面的一行，上下各留 8px。
- **标题下有说明时，右侧内容上下居中（`kxed-livecell`：`sdui`、`web`）**。部件的 `extra` 与写了 `description_inline()` 的 `Section` 的 `header_actions` 此前只与标题那行对齐，现在对着标题与说明两行居中；部件太窄时 `extra` 换到说明下面。部件同时有说明与右侧内容时，标题和说明外面多一层 `.kxed-widget-titles`。
- **点选分段控件后滑块不再偏上（`kxed-livecell`：`sdui`）**。此前第一次点击 `SegmentedControl`，选项整体上移 3px，滑块贴住底槽顶边，刷新页面才恢复。选项里的 radio 类名由 `kxed-segmented` 改为 `kxed-segmented-input`。
- **没有标题与搜索的表格，筛选和操作排在同一行（`kxed-livecell`：`sdui`、`web`）**。此前动作与列设置独占第一行，左边整行空着，详情页的关联子表最明显。现在筛选在左、操作在右，键盘与读屏顺序同步改为先筛选后操作；手机上不变。见[筛选器](crates/livecell/docs/SDUI-TABLES.md#筛选器)。
- **仪表盘筛选分几行写时有行距（`kxed-livecell`：`web`）**。`filters_schema` 顶层放多个 `Grid` 或字段时，行距与同一个 `Grid` 里的字段相同，此前下一行的标签贴着上一行的输入框。
- **功能开关页改用后台的灰底区块（`kxed-plugins`：`settings`）**。每个分类是一块灰底区块，每个开关是其中一张白面板，不再卡片套卡片，范围覆写展开区改用分隔线。样式类 `kxed-features-group-title`、`kxed-features-list` 已删除。
- **等宽列的说明文字用正文字体（`kxed-livecell`：`web`）**。`TextColumn::monospace()` 只作用于主值；要让说明文字也等宽用 `description_monospace()`。
- **操作日志授权记录的对比表显示对象姓名（`kxed-livecell`：`fly`）**。复用记录标识的解析结果，不增加查询；`audit_change_view` 多收一个 `names` 参数。
- **带问号的字段标签不再高 1px（`kxed-livecell`：`web`）**。两列表单里，同一行一列有问号说明、一列没有时，两个输入框现在对齐。
- **带日期筛选的列表导出表头正确了（`kxed-livecell`：`fly`）**。此前前几列的表头写成日历的星期，其余退回字段名。现在表头直接取可见列的 `label`，并与单元格一样防公式注入。见[导出与导入](crates/livecell/docs/FLY.md#导出与导入)。
- **统计卡里的金额不再从数字中间断开（`kxed-livecell`：`sdui`、`web`）**。把多币种金额拼成一串传给 `Stat::make` 时，窄卡片会把 `12.500000` 拆到两行。改用 `Stat::amounts(label, parts)`：每项整段不拆、项间换行，放不下时缩小字号，读屏按列表项逐个读出。`Stat::make` 的长网址折行不变。见 [SDUI-CHARTS](crates/livecell/docs/SDUI-CHARTS.md)。
- **多币种金额不再粘在一起（`kxed-livecell`：`sdui`、`web`）**。`MultiMoneyColumn` 与 `MultiMoneyEntry` 的各币种此前首尾相连，`stacked()` 也不换行。现在按间距分隔、放不下时整个币种换行，`stacked()` 每个币种一行，读屏按列表项逐个读出。见[账本的小数位](crates/livecell/docs/SDUI-DISPLAY.md#账本的小数位)。
- **导出的金额不再是最小单位（`kxed-livecell`：`fly`、`sdui`）**。`MoneyColumn` 此前导出 `12000`，`MultiMoneyColumn` 导出 `{"INR":12000}`，法币金额会被看大 100 倍。现在按主单位导出 `120.00` 和 `INR 120.00`，不带千分位。按旧文件自行换算的脚本要去掉换算。自定义列可用 `TableColumn::export_text()` 改写导出取值。见[导出与导入](crates/livecell/docs/FLY.md#导出与导入)。
- **文件还在上传时不再能提交（`kxed-livecell`：`sdui`、`web`）**。`FileUpload`、`ImageUpload` 上传中显示「正在上传」状态行，表单提交、带校验的动作与向导换步等上传结束，焦点移到这一行；上传中不接第二批选择。自定义换步按钮写 `data-kxed-await-upload`。见[上传中不提交](crates/livecell/docs/SDUI-FIELDS.md#上传中不提交)。
- **并发写授权数据不再撞版本号（`kxed-plugins`：`auth`）**。`SqlEntityStore` 的版本号改由 `sync_state` 里的计数行分配，此前两个并发事务可能拿到同一个号，读方按版本号拉增量时会漏掉一笔。不需要迁移。见[管理授权数据](crates/plugins/docs/AUTHZ.md#管理授权数据)。
- **远程下拉的已选标签不再变成编号（`kxed-livecell`：`web`）**。纯本地字段勾选后直接搜索或翻页，请求现在带上当前已选值，取数函数的 `query.selected` 能读到它，不在本次结果里的已选项保留名称。
- **动作弹窗里 `options_async` 的下拉打开后有选项了（`kxed-livecell`：`fly`）**。弹窗打开此前没有交给组件 `event()`，取数从不发生。现在打开与关闭都会交给 `event()`，自定义组件会多收到一次 `field:$ui:modal:<key>` 为 `true` 的更新。断线重挂时仍开着的弹窗重新取数。详情页主题页签里子表的动作弹窗，打开与字段改动现在能送到子表。
- **筛选变化后图表不再变成灰色占位（`kxed-livecell`：`web`）**。服务端只下发变化区域时，浏览器此前没有跳过 `data-livecell-ignore` 节点，列表页表头、仪表盘和自定义页里的图表与其他 `JsIsland` 控件会被清空，刷新整页才恢复。流式列表已有的项和还没送达的隐藏字段值也会丢。现在区域更新与整页更新保留同样的内容。
- **图表的「查看数据」展开后不再盖住下面的内容（`kxed-livecell`：`web`）**。数据表留在文档流里往下推，点别处或按 Esc 不会收起。
- **漏斗图的阶段标签不再压字（`kxed-livecell`：`sdui`）**。标签此前画在图形里，数值小的阶段放不下。现在阶段名与数值在图形左侧排成一列，窄容器里也完整显示。
- **筛选停在默认值时不再算「已筛选」（`kxed-livecell`：`sdui`、`fly`）**。`table_defaults()` 给筛选声明默认值后，空表此前一直显示「没有匹配的记录」，资源的 `empty_description` 用不上，默认值还显示成已生效条件标签。现在只有与默认值不同的取值才算。「清除筛选」、单个标签的清除键和 `clear_filters_url` / `clear_all_filters_url` 改为回到默认值，此前会把默认值一起清掉。要看默认范围之外的数据，在筛选控件里改选。
- **第三方登录接管未验证邮箱的账号时，撤销它的全部凭据（`kxed-plugins`：`identity`）**。此前只撤销密码和会话，账号里原有的两步验证、Passkey 和 API key 仍然有效。
- **来源会话失效后，它签发的换票不能再用（`kxed-plugins`：`identity`）**。`exchange_session_ticket` 与 `/session/exchange` 此前不查来源会话，登出或紧急吊销前签的票据在有效期内仍能换出新会话。现在返回 `invalid_login_challenge`（HTTP 401）。
- **恢复账号时逐条检查再注册策略（`kxed-plugins`：`identity`）**。同一标识先后在几个 Realm 删除过时，`reopen_erased_account` 此前只看第一条记录。现在任一被删账号的策略是 `Forbid` 就返回 `identity_retired`。
- **近期验证记录过期后释放内存（`kxed-plugins`：`identity`）**。此前每个确认过的会话都留下一条记录，直到进程退出。
- **恢复码与动态码在账户退避期内不再核对（`kxed-plugins`：`identity`）**。`verify_totp_or_recovery_for_user` 此前只记失败、不查退避，近期验证、停用两步验证和两步验证登录可以不限次试码。现在限次期间返回 429。开了两步验证的账号，密码验对不再清零失败数，动态码或恢复码验对才清零，重新登录也不能多试。
- **点关闭按钮关页签后焦点落到相邻页签（`kxed-livecell`：`web`）**。
- **菜单与树的长文字折行，最窄列宽按实际宽度保存，重置后立刻输入不再拼接旧词（`kxed-livecell`：`web`）**。
- **列设置的重置连列宽一起恢复，声明宽度的列可拖窄，无列设置的表不保存列宽（`kxed-livecell`：`web`）**。
- **提示框与各类浮层里的长串折行，不再溢出或被裁（`kxed-livecell`：`web`）**。
- **可搜索下拉的方向键不再走到刚被过滤掉的选项（`kxed-livecell`：`web`）**。过滤隐藏选项在下一帧写入样式前，导航判断同步跳过已标记待隐藏的选项与分组。
- **日期时间点选后立即回显与高亮，本地值跟随后续改值与取消（`kxed-livecell`：`web`）**。点选日期后触发按钮立即回显并更新选中语义，选时刻、按 Esc 还原、局部更新与提交前均从控件读回最新值，不再回弹旧值或归零时刻。
- **筛选重置后搜索框清空，下拉与日期区间清空后回到占位文字（`kxed-livecell`：`web`）**。
- **焦点所在的元素被更新换掉、删掉或停用后，焦点不再丢失（`kxed-livecell`：`web`）**。焦点交给接替的控件、相邻条目的同一控件或所在区域的标题；行内动作的弹窗与抽屉关闭时同样处理。
- **站内换页后焦点移到新页面标题并播报页面标题（`kxed-livecell`：`web`）**。只改查询串的排序、翻页与筛选留在原处。依赖换页后焦点仍在导航链接上的用例要改。
- **只读字段可聚焦、读屏读得到值（`kxed-livecell`：`sdui`、`web`）**。只读不再用 `disabled` 表达，键盘与点击改不了值；只读时 `CheckboxList` 的全选键隐藏。只读的必填勾选框、单选与开关只带 `aria-required`，不带原生 `required`，浏览器不会因为用户改不了的空值拦下提交。
- **品牌位、可关闭页签与小按钮的读屏名称和点击区（`kxed-livecell`：`sdui`、`web`）**。`Brand` 的名称隐藏时改用隐藏文字，不再写 `aria-label`，logo 里的文字计入可访问名。有可关闭页签的 `Tabs`，`role="tablist"` 移到页签条之后的 `.kxed-sr-only` 元素上；`.kxed-tab-list` 不再带这个角色，按它查找的样式或测试要改。`Select` 清除键（`xs`、`sm`）与 `JsonView` 复制键放大到 24px，图标大小不变。
- **按 Esc 关不掉弹窗或抽屉时给出提示（`kxed-livecell`：`sdui`、`web`）**。有未保存改动或设了不许 Esc 关闭时，通知区显示原因；自带语言文件的应用补 `livecell-escape-blocked-unsaved`、`livecell-escape-blocked-locked`。
- **版本回滚确认改用表单确认弹窗（`kxed-livecell`：`fly`）**。对话框与确认键有名称，打开后焦点进弹窗，Esc 或取消后归还。
- **日期、时间与区间选择器能用读屏和键盘完成（`kxed-livecell`：`sdui`、`web`）**。触发按钮读出字段名与当前值，浮层是有名称的对话框，日历是 `grid` 且日期名称完整，时间列是有名称的 `listbox` 并在打开时获得焦点，按 Esc 收起后焦点回到触发按钮、已选的值保留。区间只选了起点就收起时还原。样式或测试按日期按钮的 `aria-selected` 匹配的，改匹配单元格。
- **资源列表的表格有了名称，账户页令牌吊销键带令牌名（`kxed-livecell`：`sdui`、`fly`，`kxed-plugins`）**。没有 `caption` 时表格与滚动区取页头标题。
- **近期验证输错密码计入账户退避（`kxed-plugins`：`identity`）**。`POST /api/auth/recent-auth/confirm` 原先不计失败次数，现在与改密入口一致，触发限次时返回 429。
- **账户登录退避告警可以触发（`kxed-plugins`：`identity`）**。新增指标 `kxed_identity_login_limit_saturation_total{limit="account"}`；查询无人导出指标的 `KxedFlyLoginLimitSaturated` 改为 `KxedIdentityLoginLimitSaturated`，按告警名配置的路由与静默要同步改。
- **旧 Fly 账户用默认选项迁移后可以按用户名登录（`kxed-plugins`：`identity`）**。`LegacyFlyMigrateOptions::default()` 的 `scope_key` 由 `default` 改为默认用户名规则的 `global`；用户名规则固定为 `default` 范围的应用要显式写 `scope_key`。
- **关闭公开注册或开启邀请制后，运维命令仍能开户（`kxed-plugins`：`identity`）**。`IdentityCliOps` 的 `bootstrap_admin` 和 `import_user` 改走 `register_by_admin`。
- **旧 Fly 账户迁移中途失败后重跑不再报已迁移（`kxed-plugins`：`identity`）**。MySQL 与 TiDB 上备份表里有账户、新用户表缺失或一个都没收到时，`migrate_legacy_fly` 返回错误。
- **批量写入刷批或排空超时且仍有未交付记录时，转成 `AppErr` 返回 500 并按结果不明处理（`kxed-plugins`：`batch-ingest`）**。此前调试构建在转换时 panic，release 构建返回 503，会被当成可安全重试。错误码仍是 `batch_ingest_timeout`，响应文案改为通用内部错误；按 503 自动重试或匹配原文案的调用方要跟着改。
- **上传的自定义地址以 `/upload` 开头时不再被加上 Livecell 端点前缀（`kxed-livecell`：`web`）**。`upload_url`、`presign_url` 和接口返回的 `complete_url` 原样请求，只有框架内置的上传端点拼前缀。
- **仪表盘筛选字段回写后按新值重取（`kxed-livecell`：`fly`）**。此前浏览器逐字段回写 `$dashboard_filters.<key>` 按未知事件拒绝，`.live()` 筛选项改动后卡片不更新。非 `.live()` 字段的回写只记入筛选值，点「筛选」时取数一次。
- **仪表盘与自定义页面在弹窗打开时延后的刷新，关闭后补上（`kxed-livecell`：`fly`）**。
- **布尔列对字符串 `"1"`、`"0"` 等取值，页面与导出显示一致（`kxed-livecell`：`sdui`、`fly`）**。`TableColumn` 新增带默认实现的 `state_key()`。
- **账户网页对受保护账户返回 409（`kxed-plugins`：`livecell-fly`）**。此前返回 500。
- **调试工具清单列出 `inspect_panels`（`kxed-plugins`：`inspect`）**。
- **布局容器放进网格时，里面的宽表格不再把整页撑宽（`kxed-livecell`：`web`）**。`Stack`、`Group`、分节与分组正文、向导等容器都适用。
- **整行可点的表格，首列不能承载链接时不再整行点不动（`kxed-livecell`：`sdui`、`fly`）**。首列是可编辑列、动作列、快捷筛选列或关了 `record_link` 时，整行链接改落到下一个能承载它的列。
- **折叠的侧栏里，收起分组露出的条目可以点击（`kxed-livecell`：`web`）**。图标栏与固定折叠的侧栏里这些条目不再带 `inert`，看不见的分组头按钮同时退出 Tab 序。
- **全局搜索结果面板在焦点用 Tab 移出搜索框后收起（`kxed-livecell`：`web`）**。
- **点击页内目录 `Anchor` 后焦点移到目标章节（`kxed-livecell`：`web`）**。不可聚焦的目标会补 `tabindex="-1"`。
- **下拉与输入法的键盘问题（`kxed-livecell`：`web`、`sdui`）**。
  - 可搜索的 `Select`（含多选与可搜索筛选）展开后焦点一直留在搜索框，方向键只移动当前项，选项不再占 Tab 停靠点；Tab 离开即收起，Esc 先收起、再清掉留下的远程搜索词。「加载更多」移进列表成为末项。用例里断言选项获得焦点、按 `searchbox` 角色找多选搜索框的要改。
  - 收起才提交的多选筛选与 `Autocomplete` 用 Tab 或点击离开时，焦点不再被拉回控件。
  - `Autocomplete`、`Cascader`、`Mentions` 继续打字时清除高亮，服务端换掉选项后不沿用旧高亮。
  - 输入法组字期间的回车不再选中下拉选项或生成标签，Safari 结束组字的那次回车也一样。
  - `Cascader` 的读屏名称能分辨哪项有下级、哪项已展开，子列以上级选项命名。
- **向导、页签与浮层的读屏和键盘问题（`kxed-livecell`：`web`、`sdui`）**。
  - 可关闭页签的关闭按钮对读屏可见，并移出 `tablist`；键盘除 Delete 外支持 Backspace。页签上的错误数写进页签的可访问名。
  - 向导换步后焦点移到新步骤面板，上一步与下一步按钮不再原位互换。
  - 非 ASCII 标题生成的浮层与菜单 id 追加原文哈希，字数相同的中文标题不再重复。
- **字段的读屏和焦点问题（`kxed-livecell`：`web`、`sdui`）**。
  - `Select`、`TreeSelect` 的必填、帮助文字、问号说明和错误接到可聚焦的触发器上，`Slider` 的说明与错误接到滑块手柄上。
  - `Repeater` 的条目成为以条目名命名的分组。
  - 日期区间选完起点后读屏提示选择结束日期，范围预览跟随键盘焦点。
  - 出错的下拉、日期、只读输入和已生效的轻筛选键在键盘聚焦时显示焦点环。
- **上传与通知的读屏播报（`kxed-livecell`：`web`、`sdui`）**。
  - 上传在开始与完成时播报文件名，进度条以文件名为可访问名，图片方块的百分比不再反复播报。
  - 新增通知时读屏不再重念已有的通知。
- **结果变化统一播报（`kxed-livecell`：`web`、`sdui`）**。表格排序、条数与翻页，下拉与全局搜索的结果条数和无结果，已选条数，重排与树节点移动的结果，`Transfer` 移动的条数，上传开始、完成与失败，提交校验的错误条数都经同一个播报区念出；组件各自的 `aria-live` 与 `role="status"` 已撤掉，按这些属性或 `data-kxed-copy-live` 查找的测试要改。自带整套语言文件的应用要补 `livecell-announce-*`。
  - 连续回滚时，离场中的旧提示不再让重复提示残留。
- **级联选择与取色器可以只用键盘操作（`kxed-livecell`：`web`、`sdui`）**。`Cascader` 左右键换层级（右键只展开不选中），上下键在列内移动。`ColorPicker` 的饱和度面板改为带当前值的滑块，预设色块改为一个 Tab 停靠点的列表框、用方向键移动，按 `aria-pressed` 查找色块的用例改用 `aria-selected`。
- **代码编辑器与富文本源码模式可以用键盘离开（`kxed-livecell`：`web`、`sdui`）**。
  - `RichText` 的 HTML 源码模式里，Tab 停在代码框上，Enter 进入编辑，Esc 退出后 Tab 离开。按旧按键顺序写的用例要改。
  - `CodeEditor` 在弹窗里第一次按 Esc 只放行下一次 Tab，不再关掉弹窗；有缩进的行上 Esc 后 Shift+Tab 也能离开；只读时不拦截 Tab。
  - `RichText` 的工具栏整体占一个 Tab 停靠点，方向键与 Home、End 在内部移动；正文里按 Esc 后下一次 Tab 离开编辑器；图片清单可以填替代文字（新增文案键 `sdui-richtext-image-alt`）。按旧按键顺序写的用例要改。
  - 可编辑的 `CodeEditor` 在控件下方显示离开方式（`.kxed-code-editor-hint`），截图基线要更新。
- **弹窗或抽屉里的富文本只切到 HTML 源码模式、内容没改时，按 Esc 或点遮罩直接关闭（`kxed-livecell`：`web`）**。

- **Fly 列表页里进不了详情页和编辑页的行，资源表格声明的 `record_url` 生效，不再被空地址盖掉（`kxed-livecell`：`fly`）**。只给 `List` 权限的详情子表因此能整行跳到关联对象，占位形状也用资源表格自己声明的。
- **账户会话表与 API 令牌表的行没有去处，悬停不再变色（`kxed-livecell`：`web`）**。
- **`Code::block(..).copyable()` 的复制键与首行文字中线对齐，不再偏低 3px（`kxed-livecell`：`web`）**。
- **详情页可复制条目与没有语言标签的 `CodeEntry`，复制键与首行文字中线对齐（`kxed-livecell`：`web`）**。
- **`code`、`kbd`、`samp`、`pre` 默认用主题等宽字体 `--kxed-font-mono`，代码块里的文字不再落回浏览器默认字体（`kxed-livecell`：`web`）**。
- **点关闭或到时关闭的通知重新播放离场动画并从页面移除，不再立刻消失后残留隐藏节点（`kxed-livecell`：`web`）**。
- **弹窗或抽屉里有未保存的改动时，按 Escape 不再直接关掉并丢掉改动，改为与点遮罩一样抖动提示（`kxed-livecell`：`web`）**。
- **弹窗里只搜索过下拉或表格、只开关过内层弹窗，或带着没改过的富文本时，点遮罩不再被当成有改动而拦下（`kxed-livecell`：`web`）**。
- **窄屏里富文本图片清单的长文件名不再把整页撑出横向滚动、把删除按钮挤出卡片（`kxed-livecell`：`web`）**。
- **下拉与选择器里不含空格的长选项不再撑出横向滚动条（`kxed-livecell`：`web`）**。
- **横排详情里图片条目的标签不再沉到图片底部（`kxed-livecell`：`web`）**。
- **窄屏顶栏不再因为面包屑稍长就把右侧按钮挤到第二行（`kxed-livecell`：`web`）**。
- **默认深色或浅色的后台不再变回跟随系统（`kxed-livecell`：`page`、`web`）**。`PanelTheme::default_mode` 设成深色或浅色时，没有选过配色的用户此前先看到默认配色，脚本加载后又变成系统的配色。迁移见[升级指南](docs/how-to/UPGRADING-STYLES.md#默认配色与首屏主题脚本)。
  - 跟随系统时，登录页与结果页的 `data-kxed-theme` 是 `system`，页面开着时系统切换深浅色会跟着变。
  - 切换配色时整页一次换完，不再向页面注入 `<style>`。

- **弹窗打开时背景真正停用（`kxed-livecell`：`web`、`sdui::overlay`、`sdui::table`、`sdui::panel`、`fly`）**。
  - 筛选弹窗、筛选抽屉、窄屏查询面板、保存前确认框、帮助弹窗与窄屏侧栏打开时，背景不能聚焦、不能点击、不能滚动，关闭后恢复。原本就停用的内容保持停用。
  - 弹窗里的气泡收起后，外层弹窗不再失去背景锁定与 Escape。叠着几层弹窗时，按一次 Escape 只关最上一层。
  - 帮助弹窗居中显示，此前排在页头里。
  - 页面上有收起的帮助弹窗、抽屉或筛选面板时，全局搜索的 Ctrl+K 与 ⌘K 照常可用。应用自己写的模态浮层要挡住这个快捷键，改用内置弹窗组件或原生 `<dialog>`，见[升级指南](docs/how-to/UPGRADING-STYLES.md#弹窗打开时锁定背景)。
  - 页面上有收起的弹窗或抽屉时，按 Escape 能清掉表格的单元格焦点标记与行高亮。

- **向导与穿梭框按所在容器的宽度换排（`kxed-livecell`：`web`）**。放进窄弹窗或窄抽屉时改成竖排，此前按窗口宽度判断。

- **高级筛选的分组标题显示为中等字重（`kxed-livecell`：`web`）**。此前按常规字重显示。

- **图表与热力图只按 `data-kxed-theme` 与系统配色判断深浅（`kxed-livecell`：`web`）**。`<html class="dark">` 不再算深色，迁移见[升级指南](docs/how-to/UPGRADING-STYLES.md#默认配色与首屏主题脚本)。

- **`max_height` 表格与分组表头（`kxed-livecell`：`sdui::table`、`web`）**。
  - 设了 `max_height` 的表格改为整个表头吸顶，双行表头不再依赖脚本量高度。`stacked_on_narrow()` 的表格在 36rem 以下转成卡片后，滚动区里的排序链接条也不吸顶。
  - 分组表头的底色改为不透明，吸顶时不再透出滚过去的行。
  - 手机上固定列的列宽手柄回到自己的表头格边。

- **行内编辑与半选（`kxed-livecell`：`sdui::table`、`sdui::fields`、`web`）**。带前后缀的行内数字框聚焦时显示主色边框。`Transfer` 的全选框在部分选中时显示横线，此前页面上没有表格时看不出半选。

- **`CodeEditor` 改为外壳滚动（`kxed-livecell`：`sdui::fields`、`web`）**。带行号且代码较长时，外框不再被行号撑高，滚动后行号、代码与光标保持在同一行；横向滚动时行号固定在起始侧。PageUp 与 PageDown 按可见高度移动光标。迁移见[升级指南](docs/how-to/UPGRADING-STYLES.md#ratingcodeeditor-与吸顶表头的结构)。

- **`Rating` 按分值从低到高输出选项（`kxed-livecell`：`sdui::fields`、`web`）**。清除键排在最前，右方向键与下方向键加分，读屏从低分读起。星星折行时首行从低分排起。迁移见[升级指南](docs/how-to/UPGRADING-STYLES.md#ratingcodeeditor-与吸顶表头的结构)。

- **岛屿与图表显示加载中和失败状态（`kxed-livecell`：`sdui::widgets`、`web`）**。驱动挂载前显示占位。驱动缺失、脚本加载失败、挂载或更新抛错时，岛屿位置显示本地化的错误提示，页面其他部分不受影响，同时派发 `livecell:error`。驱动异步失败时调用 `ctx.fail(error)`。新增类型 `KxedChartPayload`、`KxedHeatmapPayload`。见[客户端岛屿](crates/livecell/docs/LIVECELL-COMPONENT.md#105-客户端岛屿-jsisland-与-registerisland)。

- **时间线与横排详情的对齐（`kxed-livecell`：`web`）**。时间线的标签长短不一，或末尾有「进行中」项时，圆点与轴线保持在一条竖线上。横排详情的 `Card`、`Filled` 外观里，同一排条目高度不同时，标签格的底色与分隔线撑满整格。

- **热力图的 `showControls: false`（`kxed-livecell`：`web`）**。设置为不显示控件时，控件条现在会隐藏，图表随之变矮。

- **从右到左页面与手机视口（`kxed-livecell`：`web`、`sdui::fields`）**。窄屏堆叠成卡片的表格不再残留固定列阴影，多选分组说明的间距换到行首侧。登录、验证等简单页在手机地址栏展开时不再高出可视区，吸顶的页内目录也不再超出。

- **`vite plugin` 导出的 `kxed-vite.ts` 与插件源码一致（`kxed-plugins`：`vite`）**。内嵌的文件此前没有包含最新源码。现在 `server/build-id` 清单会写入 `entry`。启用 SSR 或要求 SSR 检查时，找不到入口产物会让构建报错，此前是静默跳过。已经导出过 `kxed-vite.ts` 的工程要重新运行 `vite plugin` 命令。

- **Solid 应用模板和 Capacitor 示例可以用 npm 安装（`clients/solid`、`clients/capacitor`）**。两者此前用 `workspace:*` 声明依赖，npm 装不上。
  - 模板改为依赖 npm 上的 `@kxed/solid`，Vite 插件从 `vite plugin` 命令导出的 `kxed-vite.ts` 导入，安装依赖前先导出它。步骤见 [`@kxed/solid` 说明](clients/solid/README.md)。
  - 模板的服务端产物现在打进全部 npm 依赖，Web SSR 沙箱只能解析少数内置模块。照旧模板建的工程要在 `vite.config.ts` 里加上 `ssr.noExternal: true` 与 `ssr.target: 'webworker'`。
  - Capacitor 示例经 `file:` 引用本地桥接包，安装前先构建桥接包。步骤见 [Capacitor 说明](clients/capacitor/README.md)。

- **`createRpcQuery` 的 SSR 脱水数据不会再被读第二次（`@kxed/solid@0.0.19-alpha.3`）**。此前同名查询重新挂载时，可能再次拿到服务端渲染时的旧结果。`SsrDehydrationStore` 的 `get`、`set`、`consume`、`delete` 去掉了第二个参数 `legacyCallKey`，`snapshot()` 的结果不再带 `calls`。直接调用这些方法或读 `calls` 的代码要改。`initialCalls` 和页面里已有的 `calls` 数据照常读取。

- **Fly 面板流撤权检查、角标合并窗口防死锁、`BoundPage` 全透传与表格列设置自动隐藏（`kxed-livecell`：`fly`、`sdui::table`）**。
  - 面板与版本流撤权及角标防死锁：修复 `PanelPage` 与版本面板流式更新期间撤权检查绕过问题，确保撤销权限后立即停止后续流推送；修复导航角标与站内通知合并窗口下的死锁风险；`BoundPage` 补齐流订阅与 topic 消息全透传。
  - 表格列设置按需显示：移除「超过 8 列强制显示列设置」的硬阈值，全部列默认显示且未开启列排序/固定、地址未带 `<表>_cols` 时自动隐藏列设置按钮，需强制保留时使用 `Table::with_column_settings()`。

- **SDUI 全站六路组件样式、布局、RTL、无障碍修复与正交能力补齐（`kxed-livecell`：`sdui`、`assets`）**。
  - 布局与卡片容器（`Section`、`Card`、`Collapse`、`Wizard`、`Fieldset`）：`Card`/`CardSection` 省略空头尾并补齐显隐条件与列跨度；`Collapse` 修复 `separated` 根外观冲突与空 `extra` 槽位；`Section` 与 `Fieldset` 跳过空头槽位与空 `legend`；`Wizard` 补齐 `surface(...)`、显隐条件与步骤列数；`surface.css` 扩充嵌套 `auto` 容器降级范围。
  - 详情页与只读展示（`Infolist`、`JsonView`、`Markdown`、`Timeline`）：`Infolist` 新增 `hint(...)` 并修复 `hidden_label` 槽位保留与可复制值行排版；`Markdown` 补齐代码块键盘滚动与表格横向滚动包裹；`Code` 复制按钮透传语种、`Tag` 关闭按钮带入标签文本，补齐 `Timeline`、RTL 与无障碍细节。
  - 重型交互表单控件（`Repeater`、`KeyValue`、`Slider`、`CheckboxList` 及选择器/上传样式）：`Repeater` 表格模式无行动作时省略操作列；`Slider` 修复刻度标签渲染，没有调用 `fill_track()` 的滑块不再画填充条（自己写标记时在根元素上加 `kxed-slider-filled`）；修复 `KeyValue`、`CheckboxList` 及选择器、标签输入、时间选择、上传与图片墙样式。
  - 表格、筛选与分页（`Table`、`Pagination`）：修复分组行、行控件、筛选弹窗/抽屉状态与数值区间筛选的字段级 `aria-label`，同步修复表格工具栏、筛选栏与分页样式和无障碍。
  - 操作、菜单、弹窗与反馈（`Modal`、`SlideOver`、`Menu`、`Drawer`）：`SlideOver` 透传图标、页脚钩子与弹窗路径并固定校验错误区；`Drawer` 补齐 `icon(...)`；修复 `HoverCard`、菜单溢出、按钮加载态与通知反馈样式及无障碍。
  - 导航、仪表盘、树、列表、媒体、版本对比与资源页：修复子导航、页头、语种与主题切换、图表驱动、`Tree`、`List`、`Avatar`/`Image` 及版本对比分栏/统一视图的样式与读屏无障碍缺口。

- **TiDB 会话预设与事务登记在受限变量账号下可用（`kxed-plugins`：`seaorm`）**。TiDB Cloud 普通账号没有 `RESTRICTED_VARIABLES_ADMIN`，设置或读取 `tidb_pessimistic_txn_fair_locking` 返回 `1227`。会话预设改为分开设置隔离级别与公平锁，公平锁返回 `1193` 或 `1227` 时只预设并校验 `READ COMMITTED`，该池按无公平锁状态登记；事务登记遇到 `1227` 与 `1193` 一样退回基础查询并缓存降级，不再把错误抛给调用方。

- **写句柄兜底清理、Spool 失败清理与任务/指标释放竞态修复（`kxed-plugins`、`kxed-runtime`、`kxed`：`object-store`、`batch-ingest`、`search-typesense`、`task`、`logging`）**。对象存储毒化写句柄在释放时兜底清理并修正非幂等写超时分类；JSONL 磁盘 Spool 压缩写入失败时自动清理残留 `.jsonl.tmp`；Typesense 批写按输入连续段顺序执行并直接写入单缓冲 JSONL；任务放弃领取时一并有界释放跳过租约，指标文本文件改用原子替换消除并发写竞态。

- **S3 超时与重试层级预算、出站 HTTP 零克隆直发与有界抖动退避（`kxed-core`、`kxed-plugins`：`object-store`、`http-client`、`search`）**。修正 S3 单次请求超时与内置重试的层级预算，防止单次超时提前截断重试；出站 HTTP 单次请求零克隆直发并改用有界抖动指数退避；搜索批写重试耗尽不再二分拆批并修复 `search-typesense` 独立编译；`CallRetry` 升级为带抖动有界指数退避并消除 `retry_idempotent` 中间 `Value` 分配。

- **热路径锁竞争、渲染与 Diff 分配及有序集合复杂度优化（`kxed-runtime`、`kxed-view-core`、`kxed-livecell`、`kxed-plugins`：`event`、`cache`、`sdui`）**。降低事件路由与分组提交热路径锁竞争；`kxed-view-core` 消除 keyed diff 双重子树遍历与热点堆分配；`kxed-livecell` 消除页面渲染双缓冲、增量 Diff 冗余分配与 `O(N^2)` 锚点查找；缓存有序集合改用顺序统计 B+ 树并按需采样热路径调试计时。

- **流式有界并发、背压保护与阻塞卸载（`kxed-runtime`、`kxed-spreadsheet`、`kxed-plugins`、`kxed-core`：`presence`、`batch-ingest`、`livecell`、`web-ssr`、`metrics`）**。Presence 快照改为按对端节点独立流水线有界并发发送；异步 XLSX 写入与封包卸载至阻塞线程池，CSV 改为按块扫描；`HistogramSlot` 样本缓冲加上界并即时归约到滚动摘要；JSONL 磁盘 Spool 重启恢复改为流式逐行读取；Livecell 流式帧通道与 WebSSR 大栈执行器补充上界与背压保护。

- **已登录后输错密码或验证码也计入账户失败次数（`kxed-plugins`：`identity`、`livecell-fly`）**。此前改密、确认当前密码和启用两步验证输错不计数，停用两步验证也不会因为输错多次而等待，可以一直试。
  - 升级后，这些操作与登录共用一份计数。连续错 5 次后先停 2 秒，每再错一次加倍，最长 300 秒。等待期内填对也会被拒，后台返回 429 和「尝试次数过多，请稍后再试」。验对后清零。
  - 在后台连续输错的人，同一段时间内也不能重新登录。
  - 标准路由的改密与确认启用两步验证同样返回 429 `rate_limited`，带剩余等待秒数的 `Retry-After`。客户端要处理这个状态。见[账户退避](crates/livecell/docs/FLY.md#数据表与密码安全参数)。
- **`Panel::register` 核对 Resource 的 `actions` 槽位（`kxed-livecell`：`fly`）**。`ResourceProcedures::actions` 指向的 procedure 不存在、不是 mutation 或是流式时，注册返回 `MountError::ProcedureMismatch`，与其他槽位一致。此前名字写错要等用户点了动作才报错。把 query 填进这个槽位的应用升级后启动失败，改成 mutation。见[数据方法交给 procedure](crates/livecell/docs/FLY.md#数据方法交给-procedure)。
- **保存确认后内容不再被静默丢掉（`kxed-livecell`：`fly`）**。浏览器随确认事件重发的未变字段、远程选项搜索此前会清掉 `EditPage` 与 `CreatePage` 的待确认内容，点确认后弹窗关闭却没有写入。现在只有字段值真的变了才作废待确认内容。确认到达时没有待确认内容，`EditPage`、`CreatePage` 与 `FlyForm::confirm_save_and_reload` 在表单错误处提示重新提交（文案键 `fly-confirm-expired`）。
- **功能开关页关闭态的开关轨道可见（`kxed-livecell`、`kxed-plugins`：`settings`）**。`--kxed-switch-off` 改在全局 token 定义，功能开关页由按钮承载的开关取到与表单 Switch 相同的关闭态底色，此前轨道透明、只剩白色滑块。
- **弹窗打开时不再自动弹出字段的问号说明（`kxed-livecell`：`browser`）**。弹窗、抽屉与侧栏的初始焦点跳过问号按钮，落到第一个控件。问号按钮仍能用 Tab 到达，聚焦时照常显示说明。
- **高级搜索打开与关闭时有过渡（`kxed-livecell`：`sdui::table`）**。居中弹窗淡入淡出并缩放，抽屉形态滑入滑出。此前两种形态都直接出现和消失。
- **按 Tab 能进出富文本正文，弹窗里还能停在折叠标题与嵌入页面上（`kxed-livecell`：`web`、`sdui`）**。此前普通页面和弹窗、抽屉、浮层都跳过富文本正文，后三者还跳过折叠标题和嵌入页面，键盘到不了。
  - 富文本正文在两种预设下都占一站，按 Tab 到下一个控件，按 Shift+Tab 退回前面的控件。列表缩进与表格换格仍由编辑器处理。只读的正文可以进入，便于选中复制；禁用的正文不占站。
  - 弹窗里同名单选组只占一站，组内用方向键移动。
  - 弹窗里 `tabindex="-1"` 的元素、禁用的 `fieldset` 与 `inert` 区域里的控件、收起的分节里的控件都不占站。富文本工具栏按钮因此不再逐个停靠，与普通页面一致；日历这类用方向键移动的组件只停在当前一格。
  - 弹窗的初始焦点有两处变化：第一个控件是单选组时落在选中项，是可编辑区时落在可编辑区里。折叠标题和嵌入页面不作初始焦点，弹窗以收起的分节开头时，焦点落到第一个看得见的控件。
- **弹窗与抽屉打开期间更新页面不再打断输入（`kxed-livecell`：`web`）**。在支持 `moveBefore()` 的浏览器（Chrome 与 Edge 133、Firefox 144 起）上，服务端更新经过打开的弹窗时，输入框的焦点与选区一直保留，不再多触发 `focusout` 与 `focus`。其他浏览器行为不变，仍在更新后补回焦点。
  - 正在编辑的富文本不再被重建，文字、焦点与滚动位置保留。
  - 弹窗里正聚焦但没改过的字段，在更新送来新值时保留原值，与普通页面上的字段一致。其他浏览器仍换成服务端的值。
- **数值列可以不计入选中合计（`kxed-livecell`：`sdui::table`、`browser`）**。列写 `.extra_attribute("data-numeric", "false")` 后，勾选行时不再对它求和，用于排序号、权重这类列。
- **后台首屏异步加载按查看者时区取数（`kxed-livecell`：`fly`、`live`）**。此前 `load_async` 里的 `ViewerTimezone::current()` 回落到 UTC，仪表盘首屏按 UTC 切天，点一次刷新或筛选才变成查看者时区。现在后台加载沿用登记时的时区、`PanelDefaults` 与 `current_procedures()`，组件流沿用时区与 `PanelDefaults`。推送消息、流元素与只读查询交给内层页面时也在同一作用域里。
- **应用切换器不再把别的应用显示成当前应用（`kxed-livecell`：`fly`）**。清单里没有登记当前应用时，切换器显示面板自己的品牌名和 logo，此前显示清单第一项的名字和图标。
- **离开空的必填字段时不再丢掉这次点击（`kxed-livecell`：`browser`）**。从空的必填字段直接点下方的下拉或按钮，错误行在按下鼠标时就插入，把目标顶开，第一次点击没有反应。现在等点击完成再显示错误，键盘离开时照常立即显示。
- **`Cluster` 首个页签不再与其他页签同时高亮（`kxed-livecell`：`fly`）**。首个页签挂在根地址 `/` 时，打开别的页签它也带着选中下划线，现在只亮当前页签。页签页的面包屑末段改用页签名，不再与所属菜单重复；覆写 `breadcrumb_label` 的页面不变。
- **两张表都有选中行时批量操作条不再重叠（`kxed-livecell`：`sdui`、`browser`）**。同一位置的浮动条往上堆叠，页面末尾按条数让位。只有一条时位置不变。不支持 CSS 锚点定位的浏览器仍会重叠。
- **鼠标拖选单元格文字后按键不再出现整表焦点框（`kxed-livecell`：`browser`）**。用 Tab 进入表格滚动区时照常显示焦点环。API Token 列表与 `CodeEntry` 代码块的横向滚动区同样处理。
- **暗色主题下禁用的按钮、图标按钮与分页键看得出轮廓（`kxed-livecell`：`assets`）**。此前底色与卡片相同，只剩文字。亮色外观不变。
- **账户页导航的选中项与侧栏一致（`kxed-livecell`：`assets`）**。条目为 8px 圆角，选中项加粗。
- **图片字段的替换键换成左右互换箭头（`kxed-livecell`：`sdui::fields`、`sdui::icons`）**。此前用刷新图标，要靠悬停说明才看得懂。现在去掉悬停说明，可访问名不变。新增内置图标 `icons::arrow_left_right()`，名称为 `arrow-left-right`。
- **版本对比栏的互换键换成左右互换箭头（`kxed-livecell`：`sdui::versioning`）**。此前用刷新图标，容易当成重新加载。可访问名与动作不变。

- **动态 gRPC 强制字段编号基线校验与已删编号保留（`kxed-plugins`：`rpc-grpc`）**。`GrpcProceduresPlugin` 不再仅按字段名字母序隐式分配 Protobuf 字段号：默认要求通过 `.with_field_numbers_json(...)` 传入检入仓库的字段编号基线（缺失或基线不兼容时在 `check_config` 与 `build` 明确报错阻断，框架不隐式写盘），已有字段沿用旧号、已删编号自动并入 `reserved` 永不复用、新增字段从 `max + 1` 追加；提供 `export_field_numbers_json` / `.field_numbers_json()` 导出基线，仅同步替换或测试场景可显式调用 `.with_ephemeral_field_numbers()` 跳过基线校验。见[动态 gRPC](crates/plugins/docs/RPC-GRPC.md)。

- **事务内逐条通知按收件人 savepoint 隔离并透传外层失败结果（`kxed-plugins`：`notify`）**。`NotifyMany::send_individually` 在 SQL 事务内为每个收件人独立开启嵌套事务（`SAVEPOINT`），失败者站内信与待投递记录全部回滚零残留、成功者与外层业务写入不受影响，不支持事务内单收件人隔离的后端写前拒绝该组合；存在任意失败项时返回外层 `NotifyError::BatchFailed { outcomes }`，保留逐人结果。

- **批量写入 JSONL 正常停机去重与内存/磁盘死信有界退避重试（`kxed-plugins`：`batch-ingest`）**。JSONL 磁盘管道正常停机排空后安全删除已全结清活动段或原子压缩保留未结清项，重启不再重投已确认记录且强杀不丢；内存管道启用 `require_sink` 时保留死信失败项并计入容量受背压约束，仅退避重试死信不重调已 `Fatal` 的主写入，`flush`/`shutdown` 超时返回 `BatchIngestError::UndeliveredDeadlineExceeded` 并给出未交付数量；磁盘管道进程内区分等待死信与等待主写入，按有界退避仅重试死信。

- **汇总核对超限判定、重建待办保留、分版本完成标记与事实流多方言解码校验（`kxed-plugins`：`rollups`）**。`CheckReport` 与 `DayCheckDiff` 显式记录 `skipped_oversize_slices`，存在未核对切片时 `is_clean()` 返回 `false`；按天重建遇到超限切片时保留待办游标且单次有界退出；按口径版本与工作范围隔离 `DoneDays` 完成标记，避免旧版重扫跳过新版重建；事实流按声明类型支持布尔与常见整数、解码失败明确报错指明列名，按数据库方言生成文本转换与字节序排序（修复 MySQL/TiDB `CAST AS TEXT` 1064 语法错），生成与接收共用 256 字节游标校验，并修正 `ROLLUPS.md` 事实分页默认 200、上限 1000 说明。

- **SQL 任务幂等与唯一键顺序、任务链幂等摘要与批量确认回查文档（`kxed-runtime`：`task`）**。SQL 接纳改为先核幂等键（命中原样返回零写入、异内容报 `IdempotencyConflict` 零副作用）再对真正新请求执行唯一键处置，修复 MySQL/TiDB/SQLite 下重试与事务旧快照/冲突提交分支误取消原任务的问题；幂等摘要纳入整条任务链（`then`/`catch` 业务内容、顺序与分支，忽略追踪 ID 等无关字段，无链记录保持字节兼容）；同步明确 `submit_all` 的 `CommitUnknown` 回查承诺（优先给出无键候选号，查不到不等于未执行，不得据此直接重发）。

- **Redis 运行中任务取消延迟释放互斥键与并发名额（`kxed-runtime`：`task-redis`）**。取消处于活跃租约中的任务时可先写取消终态，但保留互斥键与全局并发名额至原持有者按任务实例与领取代次确认退出或租约到期再释放；排队中或已过期任务取消时仍立即释放。

- **持久事件逐条接纳混合失败优先级修复（`kxed-runtime`：`event`）**。`submit_each` 在无明确成功且存在 `CommitUnknown` 等确认未知错误时一律保留 `Indeterminate`（`may_have_executed=true`），不再被排在前面的 `NotExecuted` 过载错误遮盖，未声明幂等的自动重试不再重复执行；全部拒收才报 `NotExecuted`，已有明确成功时保留部分接纳名单。

- **MCP 批量预演约束与 JSON-RPC 纯通知批拒绝错误透传（`kxed-plugins`：`rpc-mcp`、`rpc-jsonrpc`）**。MCP `execute_tools` 顶层 `dry_run=true` 约束整批（条目省略一律预演，任意条目显式 `false` 写前整批拒绝零写入），顶层 `expected_version`/`idempotency_key`/`arguments` 与 `calls` 混用整批拒绝，同步更新公开 schema 与文档；JSON-RPC 客户端纯通知批收到服务端明确拒绝响应体时按 `JsonRpcClientError::Remote` 返回，不再误报全部 `Notified`。

- **表格 1904 日期制、切表与半行回滚、空页续翻、导出审计、表头消歧与回执附列隔离（`kxed-spreadsheet`）**。XLSX 读取按工作簿自身 1900/1904 日期制换算；切表失败保留原列映射与表集合不留空表，XLSX 写行失败整行零残留；CSV/XLSX/异步分页导出遇空页按游标续翻、游标停滞或成环报错；导出响应流完整读完才记一次成功，提前释放、读失败与 CSV 首分页失败均记一次失败；通用导入表头按精确字段名 → 唯一归一化字段名 → 唯一标题/别名消歧，歧义整份拒绝并指明表头；错误回执改用保留前缀附列并在导入时自动忽略，已有同名列不重复加。

- **注册期 SQLite 探测超时释放后重探、流程接管外部写入防护与嵌套设置解析失败拒写（`kxed-plugins`：`seaorm`、`state-machine`、`settings`）**。注入连接在注册期探测为 `Indeterminate` 时不锁死结论，连接释放后在预检/启动重新探测并保留 fail-closed 语义；流程驱动在待执行落库前同步步骤副作用类型，租约接管结果未知步骤时新旧任一方为 `ExternalWrite` 则停在人工处理不自动重做；设置组嵌套对象解析失败时读取照旧默认并告警，保存拒绝覆盖写入并报出失败键名（`SettingsError::NestedDecodeFailed`）。

- **修正导入按行受限列对同表其他字段条件与校验的影响（`kxed-livecell`：`fly`）**。逐行判定可写列时在移除受限列后对剩余列重新求值直至收敛，并处理自引用震荡；常规情况下本行未采用的列等同于文件里没有该列，不再影响其他字段的取值、条件与校验，仅在回执中列出。剩余限制：当某字段的只读条件引用自身（依据自身输入反复切换可写状态）时，仍可能连带丢弃同一行受它影响的其他列，并在回执中一并列为未采用，请核对导入回执（可省略该自锁列或按条件分文件导入）。

- **动作两步预览确认框始终列出每个目标的记录标识（`kxed-livecell`：`fly`）**。`also_bulk` 批量预览在多条记录返回相同摘要且无明细时，以及单行与原生批量预览返回确认摘要时，确认框均完整列出受影响数量与每个目标的记录标识，避免不同选区呈现相同确认文案。

- **SQLite 内存库判定合并连接选项与实库文件探测并按 fail-closed 处理探测失败（`kxed-plugins`：`seaorm-sqlite`）**。`connection_locality`、`is_connection_process_local`、连接启动判定与配置预检先通过连接选项识别内存库（无需等待空闲连接），连接选项无法判断时再查询 `pragma_database_list` 检查主库 `file` 是否为空（配置 URL 预检以只读且不建文件方式探活），拦截常规与 `sqlite:%3Amemory%3A`、`sqlite://%3Amemory%3A` 等编码变体注入各 SQL 存储或 `SeaOrmPlugin` 主库；当唯一连接被占满、连接池已关闭或探测超时/失败导致无法确认是否为进程本地内存库时，多进程预检与启动按 fail-closed 报错拒绝（说明无法确认并提示 `fabric.allow_process_local` 显式放行写法），不再将探测失败视作共享数据库放行；文件库 SQLite 与共享 MySQL 照常放行。

- **统一 TypeScript RPC HTTP 传输非成功响应读体与自定义取消错误处理（`kxed-plugins`、`kxed-runtime`：`rpc-ts`）**。非成功 HTTP 响应读体期间区分主动取消、网络断流与非法 JSON：主动取消（含成功与非成功响应的自定义原因取消）统一抛保留 `cause` 的 `AbortError`，断流与非法 JSON 保留 HTTP 状态码与原始 `cause` 并区分断连与协议错误，完整错误响应照旧；同步刷新生成客户端与页面脚本产物。

- **移除批量写入 Redis Streams 停机时的主动归还动作（`kxed-plugins`：`batch-ingest-redis`）**。退役实例收到迟到的读取或认领回包时不再执行 `XCLAIM ... IDLE JUSTID` 主动归还，避免覆盖已接手实例的 PEL 所有者与空闲计时；已读到但未处理的消息留在待处理列表（PEL）中，待 `batch_ingest.redis_claim_idle_timeout` 到期后由其他实例经 `XAUTOCLAIM` 接管。见[批量写入](crates/plugins/docs/BATCH-INGEST.md)。

- **统一 TypeScript RPC 客户端三阶段主动取消的 `AbortError` 与 `cause` 语义（`kxed-plugins`、`kxed-runtime`：`rpc-ts`）**。`abortReason` 在发送前、连接中与发送后三个阶段均统一抛出 `AbortError`，并将自定义取消原因保留到 `cause`；发送后在途取消继续保留 `requestSent` 与 `indeterminate` 元信息且不自动重发；同步刷新生成客户端与页面脚本产物。

- **Fly 导入表头消歧与按行受限列处理（`kxed-livecell`：`fly`）**。导入列映射改为按「精确字段名 → 唯一归一化字段名 → 唯一标签」顺序匹配，存在重名标签、大小写歧义或与受限字段同名冲突时在写入第一行前整份拒绝并指明表头；每行按实际数据求值字段可见性与可编辑性，受限列的上传值不予采用并在回执写明，同时保留服务端默认值与既有未知列忽略行为。

- **Repeater 与 Builder 逐层投影与脱水过滤（`kxed-livecell`：`sdui`、`fly`）**。基础表单与编辑页专有表单中的 `Repeater`、`Builder` 均按条目声明逐层递归过滤，仅保留必要条目身份（`id` 与 Builder `kind`），敏感与密码旧值不再进入首屏 HTML、快照、同步、错误、保存响应与重挂，未声明子键不再进入 `update` 回调；同步补充 `ResourceContract::update` 在整对象写回时由服务端与原记录合并的文档与示例。

- **工作台混合表单事件归属路由（`kxed-livecell`：`fly`）**。`PageWorkbench` 在分发字段更新与远程选项事件前先按明确作用域与已声明字段判定归属表单，再仅调用一次现有联动入口，修复无作用域默认表单注册在前时吞掉带作用域表单联动事件的问题，同时保留默认表单合法的顶层嵌套路径且与注册和渲染顺序无关。

- **停机排空预算、Redis 停领交接与临时存储拒收（`kxed`、`kxed-runtime`、`kxed-plugins`：`task`、`batch-ingest-redis`）**。`MailboxPlugin` barrier 与 `TaskPlugin::drain` 共享自停机摘流起计算的剩余排空预算，不再重复计满额排空窗口并保留独立清理时间；Redis Streams 批量消费在跨等待点后复查停领状态，停领时通过 `CLIENT UNBLOCK` 解除服务端阻塞读，挂起读取竞态拿到的消息不处理、不 `XACK` 并推进 PEL 空闲时间供其他实例接手；仅在已进入不可恢复停机且后端为无法交接的临时存储（纯内存或内存 SQLite）时拒绝新任务提交并返回可重试错误（HTTP 503），持久后端照常接收且 HTTP 照常服务。

- **多进程 SQL 存储内存库检查（`kxed-plugins`、`kxed-ledger`：`seaorm`、`domain-events-sql`、`identity-sql`、`webhook-sql`、`delivery-sql`、`ledger-sql`）**。统一按已建立连接与 `SeaOrmPlugin` 主库的实际共享性判定进程内状态，多进程或拆分角色拓扑下同步拦截绑定内存 SQLite 的框架 SQL 存储（DomainEvents、Identity、Webhook、Delivery、Nsh、Ledger、OAuthProvider、Cache）与内存主库配置，同时继续允许 SQLite 文件库与显式 `fabric.allow_process_local` 放行。

- **领域事件 Outbox 同键认领加固（`kxed-plugins`：`domain-events-sql`、`seaorm`）**。兼容存量与滚动期空 `partition_key` 按 `entity_key` → `event_id` 回退参与同键判断并保留 255 字符 `entity_key` 上限；按完整列与顺序 `(status, partition_key, id)` 核对排序索引且不自动删除同名错列索引；改用两阶段按去重键查询最早阻塞位置与安全主键水位，减少热点键重复查询（MySQL 上同键大积压时单轮读取量仍随积压增长）；服务启动期自动迁移不再为存量表建该索引，须先执行显式 `migrate up`。完整顺序承诺与边界见[跨服务领域事件](crates/plugins/docs/DOMAIN-EVENTS.md)。

- **Fly 两步预览确认收紧（`kxed-livecell`：`fly`）**。声明 `.with_preview()` 的动作在预览返回 `None` 时不再直接执行，统一进入确认框并标明无预览详情、确认前零写；`also_bulk` 多行合并预览完整保留全部目标摘要、明细与受影响数量，与最终执行集合保持一致。
- **收紧对象存储按版本读写删校验并禁止退回当前对象与「先查后删」（`kxed-plugins`：`object-store`）**。收紧 `ObjectStoreClient::head_version`、`get_version` 与 `delete_version` 语义：后端不支持版本或未确认返回元数据版本号与请求一致时明确返回 `NotSupported`，不再退回当前对象或返回当前字节；`delete_version` 彻底移除「先查后删」，仅通过原生 `VersionedDeleter`（`ObjectStoreClient::with_version_deleter`）按指定版本原子删除，不支持原生按版本删除的后端直接返回 `NotSupported` 且不再误删当前对象；不带版本的普通 `head`、`get`、`delete` 行为不变。

- **旧结构缓存重算改为条件替换，不再覆盖并发写入的新值（`kxed-plugins`：`cache`）**。修复 `Cache::get_or_compute_json` 在读到无法解码的旧结构并重算后无条件覆盖同一键、导致计算期间其他实例写入的新值被旧结果盖掉或已删除键被复活的问题；改为复用 `compare_and_swap` 仅替换本次读到的旧值，计算期间已被并发覆盖时保留并返回新值，被删除时不回写，保留 TTL 与后端故障降级行为。

- **SeaORM 批量插入按数据库实际写入行数累计返回（`kxed-plugins`：`seaorm`）**。修复 `seaorm::batch::insert_many_chunked` 按输入批次长度累加返回值、导致表定义忽略冲突（如 `ON CONFLICT IGNORE`）时把被忽略行计入成功数的问题；改为累加 `exec_without_returning` 返回的实际写入行数，保持公开签名、冲突策略与调用方事务边界不变。
- **统一 TCP、UDP 与 REST 对省略入参与显式 `null` 的处理（`kxed`、`kxed-runtime`：`procedure`、`tcp`、`udp`）**。TCP 与 UDP procedure 适配器复用 `FrameInput` 区分省略 `input` 与显式 `null`，省略输入时与 HTTP 一致按对象默认值补齐 `{}`、显式 `null` 仍返回 `400 invalid_json`；同步收紧 REST 路由输入组装，避免显式 `null` 在无参或路径参数路由上被当作空体。

- **按传输能力在执行处理器前拒绝 UDP 流式 procedure（`kxed`、`kxed-runtime`：`procedure`、`udp`）**。`Capabilities::UDP` 改为 `server_push: false`，UDP procedure 适配器在执行业务处理器前按能力拒绝流式调用（返回 `400 procedure_not_supported_on_transport`，处理器零执行），现有单值、鉴权、错误隐藏、普通 UDP 数据报推送与其他流式适配器不受影响。

- **修复 TypeScript RPC 客户端单值流协议错误、在途取消 `AbortError` 与 HTTP 读体/JSON 统一错误处理（`kxed-plugins`、`kxed-runtime`：`rpc-ts`）**。WebSocket 单值调用收到第二条 `item` 帧立即返回流式预期协议错误并取消当前调用而不影响同连接其他调用；WebSocket 请求发出后主动取消统一抛带送达不确定元信息的 `AbortError` 且不自动重发；HTTP 客户端读体断流与非法 JSON 统一包装为保留 `cause` 的 `RpcError`（区分断连与非法响应），同时保留主动取消 `AbortError`、业务错误与 204/null 合法空响应。

- **修复 Fly 编辑页投影丢失同父级嵌套新字段导致整对象保存清掉旧值的问题（`kxed-livecell`：`fly`）**。`ResourceContract::edit_record_value` 默认实现改为按 `form_for(FormScope::Edit).field_names()` 逐路径补齐 `record_value` 中缺失的声明叶子字段，避免与基础表单共享父对象时漏回填编辑专有子字段并在整对象保存时覆写丢失，同时保持未声明与敏感字段排除以及 `record_value` 显式覆写、空值与脱敏优先。

- **修复 Fly CSV 导入丢失 `Import` 场景字段与点分路径字段的问题（`kxed-livecell`：`fly`）**。导入上传页、模板下载、表头映射、校验与提交统一复用 `form_for(FormScope::Import)` 的可写字段清单并按点分路径写入嵌套对象；排除只读、禁用、隐藏、不保存、敏感及不可表示路径列，拒绝路径冲突、重复映射列以及提交面无法保留的非空列，避免静默丢列后创建不完整记录。

- **工作台托管表单自动调度字段自声明联动与远程选项搜索（`kxed-livecell`：`fly`）**。修复 `PageWorkbench` 分发字段更新事件时未调用 `FlyForm::handle_schema_event`，导致托管表单上声明的 `after_state_updated`、`after_state_updated_async`、`depends_on` 级联刷新与 `Select::remote_options` 搜索不触发的问题；与标准资源页统一复用同一 schema 事件入口，保持作用域隔离、单次触发与既有事件顺序。

- **同名 SSR 扩展覆盖时同步更新回填开关（`kxed-plugins`：`web-ssr`）**。修复多个 `SsrContributor` 写入同一 `namespace` 时，后者仅覆盖服务端上下文数据却未同步更新 `hydrate` 开关，导致后续标记 `hydrate = false` 的数据仍被写入 `#__KXED_DATA__` 的问题；保留按 `priority` 升序（同优先级按注册顺序）后写覆盖，同时让 `hydrate` 开关跟随最终写入者更新。

- **收到 `SIGTERM` 摘流起不可逆停止新任务与插件消费领取，并抵扣排空时间（`kxed`、`kxed-runtime`、`kxed-plugins`）**。修复收到 `SIGTERM` 进入摘流段（含 `server.shutdown.drain_delay = 0`）后仍继续领取新任务与插件消费批次的问题；信号到达即在同一状态转换内摘除 `/readyz` 并不可逆触发 `TaskService::begin_shutdown_drain()` 与 `BackgroundDrain::enter_shutdown()`，锁定管理端恢复接口（返回 409）且杜绝并发恢复重新开门，`RedisStreamPipeline` 接入 `BackgroundDrain` 并在排空/停机时停止建组、`XAUTOCLAIM` 与 `XREADGROUP`，业务 HTTP 照常服务到摘流结束且在途工作保持续租，`TaskPlugin::drain` 自动抵扣自信号起已排空时长不重复计。

- **任务预排空暂停期间调度器不再空转占满单核（`kxed-runtime`：`task`）**。修复任务预排空暂停或关闭外部准入期间，调度器仍将无法推进的过期 Cron 重宣告、停摆检测心跳与到期计划纳入 `select!` 定时器导致 CPU 空转占满单核的问题；暂停时仅保留仍可推进的时间源，恢复领取后重算心跳起点并按原 misfire 语义补跑。

- **生产 `all` 拓扑强制显式声明 `server.multi_process`，注入的内存/本机后端不再绕过本地数据面守卫（`kxed`、`kxed-plugins`、`kxed-ledger`、`kxed-runtime`）**。生产环境（`KXED_ENV=production` / `prod`）以 `server.role = "all"` 且无 Fabric 组网运行时，要求显式设置 `server.multi_process`（`true` 或 `false`），省略时在 `config check` 与启动期报错并给出填写指引（开发与测试环境保持默认）；同时将通过 `with_store` 显式注入的进程内内存或本机目录存储（`DomainEvents`、`Identity`、`Webhook`、`Delivery`、`Nsh`、`ReliablePush`、`Ledger`）统一纳入 `ProcessTopology` 本地数据面守卫，不再绕过检查。

- **改善领域事件 Outbox 常规同键事件的认领顺序，并消除 MySQL 百万已送历史行主索引扫描（`kxed-plugins`：`domain-events`、`domain-events-sql`）**。改善同一常规顺序键在正常情况下的多实例并发认领与首条失败退避等待表现（前一条晚提交时仍可能被后一条越过，严格先后须按业务版本号判断）；新增 `kxed_domain_outbox_partition (status, partition_key, id)` 在线迁移索引与缺索引 fail-closed 检查，支持同键连续多条批量认领与退避交还租约，候选查询改为 `ORDER BY o.id + 0 LIMIT ?` 避免 MySQL 8.4 沿主键扫描百万已送历史行，并在[跨服务领域事件](crates/plugins/docs/DOMAIN-EVENTS.md)明确顺序承诺与边界、死信放行及先迁移后滚动升级要求。

- **同页多张 `FlyForm` 跨节点重挂后各自保留版本与草稿保护（`kxed-livecell`：`fly`）**。修复同页多张带乐观锁版本列的 `FlyForm` 跨节点重挂时，`MountCtx` 恢复上下文与 `RenderCtx` 恢复签章槽位被首张表单独占导致后续表单丢失版本校验、将旧草稿携带新版本提交的问题；改为按表单作用域独立签发、验证并单次消费绑定作用域的恢复证明，与表单注册顺序和渲染顺序无关。

- **`also_bulk` 动作多行预览不再误执行写操作，标准列表页与独立表行为统一（`kxed-livecell`：`fly`）**。修复 `ActionScope::Record` 动作搭配 `.also_bulk()` 开启两步预览（`.with_preview()` 或 `OperationAction::preview()`）时，独立表（`FlyTable`）多行预览误直接执行写处理器、标准列表页（`ListPage`）多行预览因目标类型不匹配而失败的问题；统一按阶段隔离预览与执行，批量栏改为逐行只读预览并汇总确认摘要及逐行 `confirm_token`，确认后再逐行授权执行并在执行或部分失败后作废旧预览态。

- **暗色下看不清的几处配色（`kxed-livecell`：`assets`）**。禁用的 Switch 轨道、下拉与级联里已展开和悬停的选项、禁用的 Chip 与卡片底色分不开，灰色圆点徽标和选项前的灰色圆点看不见。现在这几处在暗色下单独提亮，色阶色的圆点统一取 6 档，亮色不变。

- **点击表格单元格不再留下焦点框（`kxed-livecell`：`assets`）**。点单元格留白（例如勾选框旁）后整格出现主色描边和底色。指针点击仍然聚焦单元格，描边与底色只在键盘操作时显示。

- **批量条的气泡确认与菜单不再被表头盖住（`kxed-livecell`：`assets`）**。行数少时，吸底批量条向上弹出的 `Popconfirm` 和「更多」菜单被吸顶表头遮住。吸底条的层级现在高于表头，仍低于顶栏与固定列里展开的行菜单。

- **批量动作有跳过或失败时收起确认弹窗（`kxed-livecell`：`fly`）**。批量动作返回错误后，弹窗的打开状态没有清掉，重新勾选任意一行它会自己弹出来。现在动作执行过就关闭弹窗并刷新列表，结果用通知显示，填过的内容留到下次打开。
  - 带 `BulkReport` 且逐条列出失败记录时，失败的行保持勾选，其余情况清空。
  - 错误用 `on_field` 指向弹窗里的字段时视为没有执行，弹窗和勾选都保留。原来勾选会被清空，弹窗随之消失。
  - `FlyTable::actions` 的批量动作失败后同样关闭弹窗并刷新表格。它的任何动作成功后都清空勾选，包括行动作，与列表页一致。
  - 回执里只有一条失败、带着自己的原因且没有未尝试记录时，通知写成功数与失败数，不再写「后续 0 条未尝试」。
  - 该返回什么见[批量动作的返回值](crates/livecell/docs/FLY.md#批量动作的返回值)。

- **Repeater 排布与表单跳转占位（`kxed-livecell`：`assets`、`browser`）**。「新增」按钮取自然宽度，不再拉满整行。没有任何按钮的单行卡片不再留一条空按钮栏。表格布局的行按钮与输入框同一条中线，窄屏放不下时只有表格横向滚动，不再把输入框压到读不出值。表单页的跳转占位与实页同列位、同纵向起点，混合表单、`Grid` 里放分组的表单、`plain` 与 `compact` 分节、`Fieldset`、`Grid` 里只有 Repeater 条目或收起的 `Collapse` 面板才带分组的表单、窄屏的步骤条和折行的编辑页页头都一样。编辑页页头是否折行按固定按钮宽估算，按钮文字很长时可能差一行。
- **整页表单底栏与字段左缘对齐（`kxed-livecell`：`assets`）**。顶层有带框分节或页签的表单，底栏按钮从字段那一列排起，不再退到页面内容边。分节全是 `compact()` 时，裸字段与底栏按 compact 的内边距缩进。

- **框架核心正确性、取消回收与交付检查修复（`kxed-ledger`、`kxed-core`、`kxed-runtime`、`kxed-plugins`、`kxed`、`@kxed/capacitor`、`@kxed/rpc-client`）**。
  - **Ledger 待提交可见性（F01）**：分片内拆分已确认与待确认引擎，落盘回执前读请求只见已确认余额、重复请求共享等待回执不再提前返回 `Exists`，等待时不持提交器锁，失败唤醒全部等待者并隔离失败分片。
  - **BatchIngest SQLite 原子入队（F02）**：`enqueue_many` 放入单一事务，确认回滚后才报 `NotExecuted`（结果不明报 `BackendIndeterminate`），`flush()` 向上传播积压查询错误。
  - **Consensus 批量幂等去重（F03）**：单节点与三节点 Raft 在 `propose_batch` 与日志应用阶段逐项推进去重窗口，保持容量 0/1/2/10000 语义与副本确定性一致。
  - **HTTP 响应编码错误传播（F04）**：`Json`/`Form`/响应头构造失败打标并在 `(StatusCode, R)` 等外层组合器传播 500，不再返回 HTTP 201 配 500 正文。
  - **App/Plugin 预检与生效配置一致（F08/F09）**：`check_config` 与 `start` 共享 `provided_capabilities`、内置 `ProcedurePlugin`、框架保留状态与 builder 覆盖后的 `ResolvedAppConfig`。
  - **Redis 本地备用总线作用域（F13）**：同一 `AppCtx` 多次 `broadcast_or_local()` 共享应用级本地总线，不同应用间保持隔离。
  - **Delivery 制品不可变保护（F15）**：存储层与发布/上传入口原子拒绝同名不同内容覆盖（`DeliveryError::AssetConflict` / HTTP 409），撤销新构建回选旧清单后摘要严格匹配。
  - **TCP 取消窗口回收与 HTTP 半开探测归还（F16/F17）**：TCP 连接接管请求四态生命周期，外层取消按同宽限规则回收窗口并吸收迟到回包；HTTP Client 解耦半开探测名额归还与上游失败计数，`TooLarge`/取消/早退不再锁死半开状态。
  - **Cache SQLite `SortedSet` 集合级 TTL（F32）**：新增与累加成员在同一事务内继承集合期限，与内存后端一致。
  - **前端传输取消与混合重连、SSR 语言协商、特性导出与交付检查（F18/F19/F22/F24/F28–F31）**：Capacitor 传输每次异步等待后重检 `AbortSignal`；`hybridTransport` 保留 `noAutoReconnect`；Web SSR 共用完整 `RequestLanguage` 协商（含 `?locale=`）；补齐 `identity-*`/`dns`/`web-ssr`/`domain-events` 特性导出与测试声明；对齐 Dockerfile 1.101.0、`deploy/compose/smoke.sh` 严格错误传播与精确 JSON 数值比较、`crates/view/README.md` 测试命令及 `clients/Cargo.lock`。
- **折叠里的字段出错时自动展开（`kxed-livecell`：`sdui`）**。此前服务端返回的错误字段如果都在收起的可折叠分节、`Collapse` 面板、Repeater 或 Builder 条目里，页面不展开也不聚焦，看上去像提交没有反应。现在一次提交后，所有含错误的收起区块都由外到内展开，焦点落在第一个出错字段。手风琴只能开一个面板，展开其中第一个有错误的。错误都在未选中的局部页签里时才切页签。上传未完成时的定位同样会展开。`disabled` 的 `Collapse` 面板保持原样，改为定位下一个错误。`live()` 的 `Collapse` 因此展开时只暂存开合，随下一批次提交。开合还没送到服务端时（含手动开合可折叠分节与面板），重绘保留浏览器里的状态。同一路径随后有显式更新时，丢掉暂存的旧值。
- **`extra_attribute` 写 `style` 或 `class` 不再顶掉框架的值（`kxed-livecell`：`sdui`）**。此前字段或详情条目同时写 `column_span_full()` 与 `extra_attribute("style", ..)` 时跨列失效，写 `class` 时组件自己的类名整个被换掉；表格列与操作同样如此。现在两者合并，框架的值在前。自定义字段可用新增的 `AttrBagExt::extra` 与 `AttrBagExt::base_style` 得到同样的合并。见[样式与资产](crates/livecell/docs/SDUI.md#样式与资产)。
- **同一个字段摆了两份草稿控件时，提交用户改过的那一份（`kxed-livecell`：`sdui::table`、`browser`）**。基础筛选与高级搜索声明同一个键（或同页另放一个同键的 `AdvancedSearchPanel`）时，此前只读页面上靠前的那份，在高级搜索里填的值被旧值顶掉。`Bar` 抽屉与面板也不再为表单已声明的键另放一份基础控件。
- **多选筛选选两项以上不再查不到数据（`kxed-livecell`：`sdui::table`）**。`SelectFilter::multiple` 的键在 `with_defaults` 里没有数组默认值时，此前从地址 `f_<键>=a,b` 读回的是一整个字符串，`MemoryRecords` 与 `SeaOrmStore` 都按单个值去比，结果为空，控件也显示成没选。现在多选键一律读成数组，只选一项时也是单元素数组。自己读 `query.filter(..)` 的数据源改用 `TableQuery::filter_strings`。自定义多选筛选器覆写新增的 `TableFilter::multi_keys`，手写 `TableCapabilities` 的用 `multi_filters`。
- **`MemoryRecords` 的布尔与数字列能按三态和下拉筛选（`kxed-livecell`：`sdui::table`）**。此前没给类型化默认值时，拿字符串 `"true"`、`"1"` 与记录里的布尔、数字直接比，`TernaryFilter` 选「是」「否」都是 0 条。现在按记录的类型解读，`_ne` 后缀同样，与 `SeaOrmStore` 一致。
- **表格与筛选的排布和焦点（`kxed-livecell`：`sdui::table`、`browser`）**。
  - `Table::stacked_on_narrow()` 在 36rem 以下：表格标题不再竖排成一行两个字；没有排序列时卡片上方不再留空条；悬停、高亮与选中填整张卡片，不再逐格成块。
  - 宽屏开关列的滑块与状态文字同其他单元格对齐。
  - 选中、悬停与高亮的底色画在整行上，单元格透明，非整数缩放时列边不再有竖线，固定列与同行同色。应用样式按单元格改这些底色的，改为在 `.kxed-table-row` 上设 `--kxed-table-row-bg`。空态、错误与加载行悬停不变色。窄屏卡片同时高亮又选中时，与宽屏一样显示高亮色。
  - 多选与可搜索下拉未选时的占位文字按占位色显示，页面上没有树控件时此前是正文色。
  - 悬停说明贴着横向滚动区右缘时不再撑出滚动条、挤动表格。
  - 日期区间应用、弹层里提交后换页，焦点回到打开弹层的按钮，不再落到页面根。
- **表格选中合计不再把开关列算进去（`kxed-livecell`：`sdui::table`）**。此前行里任何打勾的框都算选中，带开关列的表格什么都没勾也显示「已选 N 行」。现在只认行选择框与 `aria-selected` 行；合计条只显示各数值列合计，已选行数由批量操作条显示。

- **局部更新之后，浏览器不再停在旧画面（`kxed-livecell`）**。用 `ctx.patch`、`ctx.morph` 或 `realtime` 改过页面的一块后，如果下一次整页渲染与更早那次相同，服务端此前会认为没有变化，浏览器一直显示局部更新的内容。例如卡片先打开再关闭，页面仍显示打开。现在局部更新送达后的下一次整页渲染固定带完整页面，返回错误或校验失败时也一样。
  - `LiveTest::html()` 在每条命令返回后都是最新的整页内容，包括期间由推送触发的渲染。应用测试断言画面时用它或 `assert_see`，不要在 `effects()` 里找整页 `Effect::Morph`：画面没变时回执不带更新，有变化时通常只带局部补丁。

- **新实例的首个请求不再承担加密随机源的初始化（`kxed-runtime`、`kxed`）**。aws-lc 第一次取随机数要同步初始化熵源，本机约 20 毫秒，此前由就绪后首个用到它的请求或 TLS 握手占住异步线程。启用了 aws-lc 的特性（如 `tls`、`http-client`、`redis-tls`、`task-redis-tls`、`object-store`、`aws-sigv4`、`nsh`）时，应用改在就绪前放到阻塞线程上做完。运维命令进程不做，未启用 aws-lc 的应用不受影响。
- **IMAP `IDLE` 不再漏掉推送，短窗口也不再误报建连超时（`kxed-plugins`：`mail-imap`）**。服务端在 `+` 应答之前，或等待到时后、`DONE` 应答之前推来的新邮件与变更，以前被丢弃，`ImapClient::idle` 要等满窗口才返回 `Timeout`，现在返回 `MailboxChanged`。`idle` 的 `timeout` 只管等推送的时长，建连改为只按 `connect_timeout` 与调用方总期限，窗口比建连短时不再返回建连超时。
- **没有 TiFlash 的 TiDB 上并发迁移不再偶发报 8028（`kxed-plugins`：`seaorm`）**。`ensure_tiflash_replica` 靠 1105 报错识别「没有 TiFlash 节点」并跳过。同一时刻全库有别的结构变化时，TiDB 会把这条报错改成 8028，迁移随之失败。现在遇到 8028 会重发这条 `ALTER TABLE ... SET TIFLASH REPLICA`，最多执行 5 次，仍是 8028 就照常返回错误。其他语句不受影响。
- **Web SSR 嵌入式 JS 引擎升级至 `rquickjs 0.15.0` 修复 RUSTSEC-2026-0709（`kxed-plugins`：`web-ssr`）**。`rquickjs` 与带符号前缀补丁的 `third_party/rquickjs-sys` 升至 `0.15.0`（修复 `quickjs-ng` 的 `Map/Set.prototype.clear`、`FinalizationRegistry.prototype.unregister`、generator prologue、多闭包变量与空参数作用域 `eval` 及超长 substring atom 堆溢出六类内存安全漏洞），配套将上游 `llrt` 主干 17 个子包合并为 `third_party/llrt`（`kxed-llrt`），保留仅启用 `crypto-ring` 与 `quickjs-jit-sys` 的符号隔离。
- **HTML 白名单清洗换掉被上游撤回的 `ammonia` 4.2.5（`kxed-livecell`：`sdui`）**。升到 4.2.7。上游修复了 `srcset`、`cite` 等网址属性漏清洗，以及大量错位表格内容让解析耗时按平方增长的问题。框架白名单不含这些网址属性，清洗结果不变。
- **从右到左的语言里两个数字并排不再颠倒（`kxed-i18n`、`@kxed/fluent@0.0.19-alpha.3`）**。乌尔都语、阿拉伯语等文案的 `{ $left }/{ $max }` 此前把 `3/5` 显示成 `5/3`。现在只含数字与分隔符的变量不再插入方向隔离符，文字、带正负号或单位的变量照旧隔离。
- **标题列取值为空的行仍能点进详情（`kxed-livecell`：`sdui`、`fly`）**。`TextColumn` 作标题列且取值为空时，此前只出占位文字、不带行链接，这一行点不进详情。
  - 现在展示列与 `JsonColumn` 作标题列时，空值都显示淡色占位并保留 `record_url` 或 `record_action`，读屏读作「打开这一行：主键」。没有图标的 `IconColumn` 取值（例如「否」）改出该取值的叫法作链接。标题列自己设了 `.url()` 且地址有效时，空值保留的是这条链接，没有行链接的表也一样。非标题列和有取值的行不变。
  - 空值占位的链接或动作按钮铺满整个标题格，点格内空白处同样打开这一行，键盘焦点框画在格子内沿，窄屏卡片一致。此前只有占位符号那几个像素能点。占位文字、列宽与行高不变。
  - 窄屏卡片里选择框让出标题的点击区。带行选择且首列固定的表格，选择框此前落在卡片左上角、所在格盖住标题，现在回到右上角。
  - 自定义列在 `cell` 开头调用 `PreparedColumn::render_empty_link(text, sink)` 得到同样的行为。
- **富文本编辑器跟随后台明暗主题，在隐藏的页签和折叠区里建好后高度正确（`kxed-livecell`：`sdui`）**。
  - 深色后台里工具栏与状态栏的四角和底部此前露浅色。现在外壳、下拉、弹层、对话框、输入框、查找框与 HTML 代码框（Jodit 默认的 Ace 主题）都取后台主题变量，应用另选的 Ace 主题与正文样式不受影响。
  - 字段在切换过去之前就建好时，编辑区此前只有一两百像素高，下面露出一块空白。现在高度由布局分配，显示时再让编辑器按实际尺寸重算。
  - 工具栏吸顶时停在后台页头下面，不再被盖住；手机宽度下，空编辑器的占位文字对齐正文区。
  - 配色拆到 `richtext-theme.css`，随 `RichText` 字段自动加载。
- **富文本编辑器的界面方向、中文文案与滚动（`kxed-livecell`：`sdui`）**。
  - 从右到左的语言页签里，此前整个编辑器界面跟着镜像。现在切换行、工具栏、弹层与字数跟随后台语言的方向，正文与占位文字仍按内容语言。HTML 代码框始终从左到右，控制台不再报 `rtl` 与 `rtlText` 拼写警告。
  - 后台是简体中文时，图片、链接等弹层和代码框查找栏里剩下的英文都有译文。应用可以用 `options` 的 `i18n` 覆盖。
  - `height` 为 `auto` 且设了 `maxHeight`，或 `auto` 高度下全屏时，正文可以滚动。
  - 预览对话框里的正文占满宽度，不再偏向一边，窄屏不横向溢出。
  - 离开编辑页时，每个编辑器不再向控制台报一条 `TypeError`。
- **公网目标过滤覆盖重定向到的 IP 字面量（`kxed-plugins`：`http-client`）**。`only_public_targets()` 或 `http_client.only_public_targets` 配合 `RedirectPolicy::Limited` 时，此前只判断首个地址里的 IP 字面量，上游用 3xx 跳到内网 IP 会被跟随并拿到回包。现在每一跳都判断，被拒时返回与首个地址相同的 `PrivateTarget` 或 `PrivateUpstream`，不重试。其他重定向策略和没有打开过滤的请求行为不变。见[重定向与 SSRF](crates/plugins/docs/HTTP-CLIENT.md#重定向与-ssrf)。
- **弹窗提交时按所属记录校验字段（`kxed-livecell`：`fly`）**。`Record` 动作的弹窗渲染时能读 `ctx.record()`，提交时却读不到：`visible` 依赖记录的字段会被当成隐藏，填的值被丢掉，必填与格式校验也一起跳过，页面不报错。现在提交时读页面加载时存在服务端的同一条记录，`modal_schema`、`quick_edit` 与 procedure 动作一致。服务端没有这条记录就按无权限拒绝，不执行动作。升级后这些字段的校验开始生效，值也会传到 `run_action`，按[升级指南](docs/how-to/UPGRADING-PAGES.md#弹窗字段开始按记录校验)逐个走一遍。
- **页头的 Record 动作文字读所属记录（`kxed-livecell`：`fly`）**。详情页和编辑页页头的动作，`label`、`color`、`popconfirm`、`disabled` 与弹窗标题里的 `ctx.get` 此前读页面 state，取不到记录字段，同一写法在列表行却正常。现在页头平铺、「更多」菜单与列表行取到同样的值，`ctx.record()` 也都可用。弹窗里的字段仍读自己的输入。
- **越权提交的审计不再记完整的令牌哈希（`kxed-livecell`：`fly`）**。记录键是令牌哈希时，`kind = denied` 的 `ids` 与 `subject_id` 此前原样写入。现在 40 位以上的十六进制和 43 位以上的 Base64 哈希只留前 12 个字符加 `…`；UUID、ULID 与数字 ID 不变。已有记录不回填。
- **清理已完结的登出投递（`kxed-plugins`：`auth-oauth-provider`）**。`oauth-provider-cleanup` 此前不删登出投递，SQL 与内存存储里的记录只增不减。现在送达或最终失败满 7 天后删除，待投递的保留。Redis 存储靠键过期，不受影响。
- **撤销关系的审计带上被撤销的上级（`kxed-plugins`：`auth-sql`、`auth-redis`）**。SQL 与 Redis 两种实体存储写 `edge_revoked` 时，`before` 此前为空，看不出撤销的是哪个角色或组。现在写入 `{ child, parent }`，与内存存储一致；已有记录不回填。
- **命令进程不再读设置表来同步身份策略（`kxed-plugins`：`identity`）**。应用在自己的插件里调用 `sync_runtime_overrides_from_settings` 时，空库首次 `migrate up` 会先读还没建的设置表并记一条 42S02。现在命令进程调用它直接返回。
- **内建过程的宽整数计数与时间戳声明上界（`kxed-core`、`kxed-runtime`、`kxed-plugins`）**。分页元数据、队列计数、请求记录计数与 `session.current.expires_at_unix_secs` 的 `u64` 字段加上 JS 安全上限 `2^53 - 1`，启动时不再为 `ops.*` 与 `session.current` 报宽整数告警；值仍是数字。
- **WebSsr 启动校验与运行时初始化移出异步线程（`kxed-plugins`：`web_ssr`）**。`web_ssr` 目录校验与 JS 运行时初始化改走阻塞线程，启动阶段不再触发慢 poll。
- **按域名分发的请求在日志与指标里带真实路由（`kxed-core`、`kxed-plugins`、`kxed`）**。`LivecellPlugin::with_hosts` 与 `Router::host` 下的请求，访问日志、慢请求日志、慢 poll 日志与耗时直方图的 `route` 此前一律是 `unmatched`，现在是内层匹配到的路由模板。按 `route="unmatched"` 写的看板与告警要核对。
- **静态账户页的 `TimeDisplay` 在浏览器换算时区（`kxed-livecell`：`sdui`）**。静态文档不加载核心 runtime，此前 `TimeDisplay` 的正文停在 UTC。现在 `kxed-ui-extras.js` 在页面解析完仍没有 runtime 时自行换算一次。
- **Web 进程之间互拨不再告警刷屏（`kxed-plugins`：`mesh`）**。部署拆角色后各 `web` 进程按 `[peers.*]` 互相拨出是正常拓扑，此前每次被拒与让步重拨都记 `warn`（`mutual dialing detected`）并每 30 秒兜底重拨。现在 Hello 能力位新增 `CAP_WORKERS_DIAL`（`web` 角色、配置了 `peers` 且没有开启 `mesh.listen_in_worker` 的进程带上），双方都带时只记 `debug`；真正的多余互拨仍按每 peer 每小时一条 `warn`。让步拨号器改为等该实例健康入站会话注销后再重试。见 [Mesh](crates/plugins/docs/MESH.md)。
- **连接归还检查超时的错误说明更清楚（`kxed-plugins`：`seaorm`）**。`after_release` 超时文案改为说明服务端可能仍在执行调用方已放弃的语句，行为与关闭连接不变。
- **后台任务缺失告警按真实积压判断（`kxed-plugins`：`auth-oauth-provider`）**。`server.role = "web"` 进程不再在启动时无条件提示跳过两项后台循环，改为按清理周期检查登出投递与过期记录积压，确有积压才记录 `warn`；与 `worker` 共享存储时不报。见 [OAuth Provider](crates/plugins/docs/OAUTH-PROVIDER.md)。
- **业务限流器 Redis 不可用记带原因的合并告警（`kxed-plugins`：`security`）**。`RateLimiter` 因超时或报错返回 503 时记录 `rate_limiter_unavailable`，60 秒内合并成一条，见 [请求安全](crates/plugins/docs/HTTP-SECURITY.md)。
- **Fly 仪表盘卡片加载超时日志带卡片名与耗时（`kxed-livecell`：`fly::dashboard`）**。每张超时卡片按 `dashboard`、`widget`、`index`、`elapsed_ms` 与 `timed_out_in` 记合并 `warn`，见 [Fly](crates/livecell/docs/FLY.md)。
- **慢 poll 日志带上处理函数名与耗时（`kxed-core`、`kxed-runtime`、`kxed-plugins`、`kxed`）**。`kxed_handler_slow_polls_total` 对应的 `warn` 新增 `handler` 字段：插件任务与生命周期阶段写 `<插件>/<任务或阶段>`，HTTP 写路由模板，其余写任务、事件、常驻实体或命令的名字。限频按 `handler` 分开；说明见 [配置参考](docs/reference/CONFIGURATION.md)。
- **授权引擎 Cedar 编译不再占异步线程（`kxed-plugins`：`auth`）**。启动装配、从存储重载与同步 Spoke 热重载改走 `spawn_blocking`（同步 `reload_policies*` 仍在调用线程编译），见 [授权](crates/plugins/docs/AUTH.md)。
- **后台导出写出与列表相同的状态文字（`kxed-livecell`：`fly::resource`）**。
  - `BadgeColumn`、`BooleanColumn`、`IconColumn` 与 `ActionSelectColumn` 登记的取值叫法此前只用于页面，CSV 与 XLSX 写出 `active`、`true` 这类原值。现在按请求语言写出叫法。没登记的取值和由 `format_state_using` 逐行算出的文字仍导出原值。自定义列实现 `TableColumn::state_labels()` 即可。
  - 按原值解析导出文件的程序要改为读取接口，或改认新的文字。
- **事务开启与提交失败记下数据库错误号（`kxed-plugins`：`seaorm`）**。此前提交失败归为 `database_busy`、`database_connection_lost` 或约束冲突时不写日志，归为 `database_failed` 时只有 SQLSTATE，事后分不清是哪种错误。现在记 `database transaction begin failed` / `database transaction commit failed`，字段与级别见 [事务与冲突重试](crates/plugins/docs/SEAORM.md#事务与冲突重试)。错误归类和重放条件不变；TiDB 错误报文含非 UTF-8 字节时仍归为 `database_connection_lost`，见 [数据库错误](crates/plugins/docs/SEAORM.md#数据库错误)。
- **可搜索单选 `Select` 选中后浮层保持收起（`kxed-livecell`）**。原先触发输入框一获得焦点就展开，选中或按 Esc 后脚本把焦点还给它，浮层随即又弹开，盖住下面的按钮。现在点击、按 Tab 进入、打字或按向下键才展开，脚本放回的焦点不展开；弹窗打开时自动聚焦到它也不再展开。
- **可搜索 `Select` 没有选项时显示空态，不再弹出空白浮层（`kxed-livecell`）**。原先开了本地搜索就不渲染「没有选项」提示，未输入搜索词时浮层只剩一条空框。现在没有选项时一律显示 `EmptyState` 的 `simple` 形态，加载中与还有下一页时不显示。

- **授权失效广播跳过总台本机 `local_slug`（`kxed-plugins`：`auth-sync`、`mesh`）**。`MeshClient` 新增 `local_slug()` 返回本机服务 `slug`；`AuthSyncHub::broadcast_invalidation` 组装目标对端集合时排除本机 `local_slug`，避免总台将自身清单落库到 `kxed_auth_manifests` 后每次广播都触发 `mesh peer <hub> is offline` 告警，同时完整保留本机清单记录与对所有真实 Spoke 的广播语义。

- **CloudFront 租户与托管证书 XML 列表改为按 `<member>` 读写（`kxed-plugins`、`kxed`：`cloudfront`）**。`CreateDistributionTenant` / `UpdateDistributionTenant` 的 `Domains`、`Parameters` 请求以及 `DistributionTenant`（含 `ListDistributionTenants` 摘要）的 `Domains`、`Parameters` 和 `GetManagedCertificateDetails` 的 `ValidationTokenDetails` 响应在 AWS REST-XML 模型中均未指定自定义元素名、使用默认 `<member>`；原先按 `<DomainItem>`、`<DomainResult>`、`<Parameter>`、`<ValidationTokenDetail>` 读写会导致 `get_tenant` 读回空域名与空参数，继而 `modify_tenant` 提交空 `Domains` 被 CloudFront 拒绝（400 证书 SAN 不匹配）。现统一改为按 `<member>` 序列化与解析，保留 `Tags.Items`（`<Tag>`）、`DistributionTenantList`（`<DistributionTenantSummary>`）、`DnsConfigurationList`（`<DnsConfiguration>`）与 `Paths.Items`（`<Path>`）的显式元素名。

- **框架表注释补齐在 MySQL / TiDB 上不再删建已有索引，并合并表与列注释为单条元数据 DDL（`kxed-plugins`：`seaorm`）**。
  - 原先 `seaorm::sql::comments::ensure` 为存量表补索引注释时执行 `DROP INDEX` + `ADD INDEX`，且逐列发独立 `ALTER TABLE MODIFY COLUMN`。MySQL 与 TiDB 均不支持原地修改索引注释，在 TiDB 上 `ADD INDEX` 触发全表回填长 DDL，导致部署期 `db session check` 等启动探测超时、期间索引短暂缺失并触发并发 `1091`，且中途失败后重跑会静默跳过已丢失的索引。
  - 现将单张表的表注释与需变更的列注释合并为一条纯元数据 `ALTER TABLE`（全部一致时 0 条 DDL）；已有索引原样保留、绝不删建；若声明索引缺失（含旧版中途打断删丢的场景），则按列存在性检查后幂等 `CREATE [UNIQUE] INDEX ... COMMENT '...'` 补建并容错并发 `1061`。同时补齐授权引擎、Passkey 与审计日志建表/补建索引语句的 MySQL / TiDB 索引注释，新建表一步到位带齐全部中文注释。
  - **升级注意**：未执行过 `8f11fae93` / `18b3f1a96` / `a51e48486` 的应用直接升级即可安全收敛。**已在生产跑过上述版本且期间出现过超时或 `1091` 报错的应用**（特别是审计日志表 `kxed_audit_log`），须先执行 `SHOW INDEX FROM <表名>` 核查框架内部表索引是否完整；启用了启动探测的表在升级后会自动补建缺失索引（大表建议提前在维护窗口补建，避免探活超时），仅走迁移且 `seaql_migrations` 已记录 `m20261220_*_comments` 的纯迁移表若缺索引须手工补建或清除对应迁移记录后重跑迁移。见 [表与索引注释](crates/plugins/docs/SEAORM.md#表与索引注释)。

- **汇总引擎在 TiDB 上改用事务内读取 TSO 并修正物理时钟解码（`kxed-plugins`、`kxed`：`rollups`）**。`SnapshotBackend::physical_now` 原先在 autocommit 连接上执行 `SELECT (@@tidb_current_ts >> 18) AS ts_ms`，TiDB 事务外返回 `0` 且无符号位运算结果导致 `i64` 解码返回 `RollupError::Storage`。现改为在普通事务内执行 `SELECT CAST((@@tidb_current_ts >> 18) AS SIGNED) AS ts_ms` 并显式提交或回滚释放连接，同时拒绝 0、负值或溢出时间戳，防止错误时钟推进或回退汇总窗口。

- **汇总引擎读取打标补上回看窗口（`kxed-plugins`、`kxed`：`rollups`）**。引擎原先按 `[上次水位线, 本次水位线)` 读取待重算标记，业务事务在水位线之前打标、在该刻度快照之后才提交时，下一刻度读不到这条标记，汇总最长滞后再等每晚重扫。新增 `rollups.mark_lookback`（默认 `2m`，范围 `0s..=1h`），读取下界改为 `上次水位线 - mark_lookback`；回看窗口内重复读到的切片会再重算一次，结果不变。见 [增量预聚合](crates/plugins/docs/ROLLUPS.md#只靠打标的来源)。

- **Fly SSO 只作用在后台主机（`kxed-plugins`：`livecell-fly`、`auth`）**。`LivecellPlugin::with_hosts` 限定后台主机后，SSO 的 CSP `form-action` 追加、`/account/*` 路由、登录跳转与账户 Cookie 原先会出现在所有主机上，C 端站点的 CSP 带上总台域名，`/account/login` 303 到总台。现在只在后台主机生效：其他主机保留应用自己的 CSP，`/account/login` 交给应用路由或返回 404，未登录导航返回 401。
- **Livecell `command_timeout` 大于 `server.http.handler_timeout` 时预检与启动拒绝（`kxed-plugins`、`kxed-core`、`kxed`：`livecell`）**。HTTP 命令、上传与首屏挂载在 `command_timeout + 100ms` 内收尾，handler 时限更短时浏览器先收到 504，而服务端命令可能已提交。`LivecellPlugin` 在 `config check` 与启动期校验 `server.http.handler_timeout >= command_timeout + 100ms`，宿主经框架状态 `HttpHandlerTimeout` 注入生效值。见 [超时层次](crates/plugins/docs/LIVECELL-HOST.md#超时层次)。
- **Web SSR 渲染失败带异常类型、message 与 JS 堆栈（`kxed-plugins`：`web-ssr`）**。渲染脚本抛错、Promise 拒绝或模块求值失败时，`WebSsrError::Runtime` 文本与 `kxed::web_ssr` 的 `error` 日志都保留 `name`、`message`、`stack` 与 `cause` 链；`throw {}`、`throw "str"` 和跨 realm 错误对象不再退化成空文本。读取 `location`、`navigator`、`history` 等沙箱缺失的浏览器全局时，`ReferenceError` 后附诊断提示；`typeof window` / `typeof document` 仍为 `"undefined"`。`console.*` 转发 Error 对象时展开堆栈。见 [Web SSR 沙箱与诊断](crates/plugins/docs/WEB-SSR.md#浏览器全局)。
- **站点挂载与 Livecell 按主机分发可同时注册（`kxed-core`、`kxed-plugins`）**。同一应用注册 `LivecellPlugin::with_hosts` 与 `SiteMountPlugin` 时启动报「Cannot merge two `Router`s that both have a fallback」，结果与注册顺序有关。新增 `PluginRun::http_fallback_route`，站点挂载改为主路由最内层兜底：后台主机先走 Livecell，其他主机按注册表出页，应用路由仍优先。
#### HTTP 协议层

- **兜底错误页的卡片在浏览器扩展往 body 插节点后跳到视口上部（`kxed`：`protocol::http`）**。400 到 5xx 与维护页的 body 网格改为按内容高度排行再整体居中，插进来的空节点不再分走剩余高度；没有扩展时版式不变。

#### 展示组件

- **统计卡里的长串在卡内折行（`kxed-livecell`：`sdui`）**。数值、说明、对比文字或页脚里放长网址这类不含空格的长串时，卡片原先被撑宽，页面出现横向滚动。

- **`Image` 设置 `dimensions` 与 `ImageFit::Contain` 时被原图固有尺寸撑破轨道并裁切（`kxed-livecell`：`sdui`）**。
  - 原先 `.kxed-image` 作为 `inline-grid` 未锁定行列轨道且写入固定像素高度，极高图（如 `390×844`）或极宽图会将隐式轨道撑大，使 `img.kxed-image-img` 超出容器高度并被 `overflow: hidden` 裁切；同时自定义 `fallback`（如 `Alert::warning`）受 `max-width: 3rem` 挤压，且带定位的 fallback 可能在 `contain` 留白处露出。
  - 现在 `dimensions(w, h)` 输出 `width`、`max-height`、`aspect-ratio` 与 `data-kxed-sized`，配合 `media.css` 将定尺寸框内的图片和占位锁在容器边界内：极高、极宽、正方图在 `ImageFit::Contain` 下完整居中缩放不裁切，窄容器内按比例等比收缩，图片可见时实底盖住占位，加载失败隐藏图片后自定义 `fallback` 正常居中显示；`Cover`、`Fill` 等其他 `ImageFit` 行为不变。

#### 表格与后台筛选

- **服务端回写不再把已显示的页签面板重新隐藏，页面不再跳回顶部（`kxed-livecell`：browser runtime）**。`Tabs` 面板、弹层等带 `x-cloak` 的元素由 Alpine 初始化后去掉该属性，服务端 HTML 每次仍带着。morph 原先把 `x-cloak` 补回去，元素整块隐藏到 Alpine 再次清掉为止，期间只要有代码量尺寸，文档就变矮，滚动位置被收回 0，典型场景是非 `persist` 页签里的 `.live()` 字段输入后页面跳顶。现在 morph 不再给文档里已清掉 `x-cloak` 的元素补回该属性，新插入的节点照常带着它等 Alpine 初始化。

- **Fly 列表勾选列、「全选」「重置」后列设置不再收起（`kxed-livecell`：browser runtime）**。列集合写进地址会换页，runtime 换页前记下展开着的列设置与筛选面板，换页后按字段路径重新展开、不重播展开动画，焦点回到刚点的勾选框。
- **只开合弹层、或选回同一个值时不再回传服务端（`kxed-livecell`：`sdui::table`、`sdui::actions`、`fly::resource`）**。
  - 筛选抽屉、`Bar` 的高级抽屉与业务高级搜索弹窗的开合和通用 `Drawer` 一致，只暂存在浏览器，随「查询」「搜索」这类真实请求送达。`Bar` 的高级抽屉在宽屏也按模态处理，Esc 可关、Tab 不出抽屉。
  - 行内与页面动作弹窗没改过表单就取消时只在浏览器收起，关闭随下一次动作批次送达，期间的重绘不会让它再弹出来；改过再取消（含已回传的 live 字段）照旧回传，服务端丢掉草稿。
  - 每页条数、筛选下拉与行内可编辑下拉选回当前值只收起下拉。行内编辑在服务端也比较新旧值，同值不写库、不提示「已保存」。
  - Fly 列表收到不改行的字段回写（例如开合状态）时，不再重新授权整页行。
- 修复详情页更新密钥后暂时读不到记录时仍显示旧密钥的问题。从新建页返回列表时，优先显示本次结果。表单提交前暂时查不到页面权限时，保留当前操作弹窗和输入。
- 修复在较长的列表或窄屏上签发密钥后，提示成功却看不到一次性密钥卡片的问题。
- 修复菜单刚展开时点击操作，确认气泡可能跑到屏幕外的问题。
- 修复再次打开 Fly 操作弹窗时首次输入失效的问题。提交时权限检查暂时出错，弹窗保留输入，方便重试。
- 修复 Fly 资源动作提交成功后旧弹窗再次打开、沿用上次输入的问题。成功时只重置当前弹窗，失败时保留输入。

- **XLSX 整数与错误回执行号**。无法无损写入数字单元格的整数保留完整十进制文本。JSON 大整数和自定义回执行号不再丢位或变成负数。导入时，超出 `i64` 范围的浮点数会触发字段错误。

- **筛选校验失败（批量超限、非法数字、非法日期、区间倒置）按页面语言与筛选控件显示名本地化渲染（`kxed-livecell`：`sdui`、`fly`）**。
  - 原先 `FilterValueError` 转成 `ResourceError` / `RecordError` 时直接落为英文 `Display` 文本（如 `filter employee_nos has 501 items, exceeding limit 500`），中文后台表体直接显示英文原文。
  - 现在在 SDUI 内置目录新增 `sdui-filter-error-too-many-items`、`sdui-filter-error-invalid-number`、`sdui-filter-error-invalid-date` 与 `sdui-filter-error-invalid-range` 四条词条（覆盖 `zh-CN`、`en`、`hi`），并在 `ResourceError` / `RecordError` 间无损保留结构化 `FilterValueError`；表体错误态按筛选键（含区间基名、`AdvancedSearch` 与 `CompositeFilter` 子筛选项）查找控件显示名并按页面语言输出本地化提示。

- **非 URL 筛选快照（`<表>_fref`）过期、切槽位或跨用户时，列表与导出默认 fail-closed（`kxed-livecell`：`sdui`、`fly`）**。
  - 原先只有 Fly 通用导出路由检查 `TableState::has_missing_filter_ref()`，列表翻页或重挂时缺少快照会静默丢失 `BatchTextFilter` 等非 URL 条件并返回未筛选全量数据，列表页导出按钮也会生成不带 `fref` 的导出链接。
  - 现在 `TableState::read_query_string` 与 `TableState::load` 在 `missing_filter_ref` 为真时直接置为永久错误 `sdui-record-error-filter-expired`（清空快照与选择集、跳过数据源取数，并在表体提供重置筛选链接）；`ListPage` 同步跳过页头统计汇总并在导出动作入口拒绝 `fly-export-filter-expired`。用户重置或重新提交筛选后立即清除过期标记并恢复正常查询。

#### 授权、身份与集群恢复

- 修复身份事件转发到 `PluginEventBus` 失败时没有任何日志的问题。现在记一条带 `event_type` 的 error 日志。投递仍在提交后的后台任务里进行，进程退出时可能丢事件。
- 修复 `IdentityRoutes` 重新生成恢复码时误收恢复码的问题。现在只接受验证器的 6 位动态码，沿用登录的限次和防重放检查。限次时调试构建也能正常返回 429。
- 修复 `OAuthClient::exchange_code` 与 `exchange_code_with_redirect_uri` 返回的 future 不是 `Send` 的问题，现在可以直接在 `tokio::spawn` 和 axum handler 里换 token。
- 修复在同一登录的不同标签页同时新建或轮换密钥时，一页可能取走另一页结果的问题。整页重载也只展示本次提交的结果。
- 修复无状态单点登录后无法在 Fly 后台一次性查看新密钥的问题。页面和表单恢复按已校验的登录会话区分设备。新增 `SecretRevealStore::can_reveal`，支持应用在写入前检查能否展示密钥。

- **WebSocket 页面导航的栈占用**。命令只在外层固定一次，两层授权缓存共用同一份引用。导航完成或中途取消时，命令仍在两层缓存有效期间释放。

- **第三方账号绑定**。升级旧身份表时先补 `scope`，再更新绑定和主体索引。上次升级停在加列之后，重启也能恢复。同一外部身份可分别绑定到不同域，旧记录仍归空域。

- **不同账户并发登录**。MySQL 默认隔离级别下，多个新账户同时登录可能争用同一段索引间隙，导致插入死锁。登录现在先锁定所属账户，再按会话主键处理到期、替换和淘汰。

- **Resident 冷激活不会重复发放围栏令牌**。当系统时间超出令牌能表示的范围，或已发放最大值时，新激活会返回 `Unavailable` 并释放预留容量。已有实例继续使用原令牌。

- **流式权限复查按应用隔离**。两个应用即便使用相同的身份和记录也各自复查。最后一条流关闭时释放这组状态。慢读者恢复后，已完成的旧结果不会跨过下一次复查时间。见[资源限制](docs/reference/LIMITS.md)。

- **加密 Cookie 在登录轮换后遇到 5xx 仍能送达**。第二个 guard 登录后，即使后续业务失败或请求超时，浏览器仍能拿到已保存的新 Cookie，两个身份继续在线。普通失败请求仍保留 Flash。

- **加密 Cookie 后端登录后可继续使用长连接。** 使用 `session.backend = "cookie"` 时，长连接按握手时的 Cookie 绑定和有效期复查认证记录。退出后连接失效。同一个 Cookie 先后登录两个守卫时，轮换会话 ID 会保留先登录的身份。

- **总台换库重建后，子站重新识别授权来源**。Hub 将 `authority_id` 持久化到内存、SQL 或 Redis 存储，SQL 为存量 `kxed_auth_sync_state` 补列。Spoke 同时比较来源和 `revision`。换来源时即使修订号相同或更低也会先取全量快照再原子替换。同一来源拒绝倒退。旧镜像首次收到来源标识时先记录，保留现有数据。

- **SSO 吊销校验的发起请求被取消后，该用户持续 503 直到重启（`kxed-plugins`：Fly 无状态 SSO）**。
  - Spoke 合并同一票据并发校验时，发起请求要等 Hub 返回后才清理进行中条目。客户端断开取消了发起请求后，条目残留，此后同一票据的校验立即拿到兜底结论，`fail_closed` 下就是持续的 `authentication_unavailable` 503。
  - 现在发起方被取消时也会清理条目，正在等待的请求接手重新向 Hub 校验。

- **Spoke 重启后持旧 SSO Cookie 的员工被拒 403（`kxed-plugins`：`auth-sync`、`livecell-fly`）**。
  - Spoke 启动后先用旧 Cookie 访问时，无状态 SSO 会在本地写入票据角色边；随后落地的 Hub 全量快照整表替换本地边，把它一起删掉，同一张 Cookie 又命中去重缓存不再重写，员工要重新登录才恢复。
  - 现在全量快照应用后，Spoke 按进程内缓存把未过期的 SSO 角色边重写回去。

- **`stateless_spoke` 操作审计日志页报未注册及中文后台表格兜底错误显示英文（`kxed-plugins`：`livecell-fly-seaorm`，`kxed-livecell`：`sdui`）**。
  - `FlyAccountPlugin::stateless_spoke` 挂载 `SeaOrmPlugin` 时，启动顺序不再漏排 `SeaOrmPlugin` 且自动安装默认 `SeaOrmAuditLog` 与 `AuditLogStore`（无 `SeaOrmPlugin` 的纯零库 Spoke 保持零 `ProcessLocalSurface`）。
  - `ops.audit_log.*` 与 `FlyPanels::audit_log()` 对齐，在未显式注入 `AuditLogSource` 时依次回退 `AuditLogStore` 与 `DatabaseConnection`（配合可选 `AuditTables`）。
  - `record_failure` 对框架默认文案或空串的 `Unconfirmed`、`Unavailable` 与 `Forbidden` 绑定内置多语言键 `sdui-record-error-unconfirmed`、`sdui-record-error-unavailable` 与 `sdui-record-error-forbidden`（支持 `zh-CN`、`en`、`hi` 及应用 `.ftl` 覆写，保留业务自定义文案），不再在中文后台直接输出硬编码英文文案。

- **授权快照超过 64 KiB 时 Spoke 一直拿不到权限（`kxed-plugins`：`auth-sync`）**。
  - Hub 的快照原先装在一个 Mesh 回复帧里，员工、组织和岗位多了以后超过 `max_frame_bytes`，回复被写端丢弃，Spoke 每轮都等到超时，非超管员工在 Spoke 应用里一直 403，日志只有 `debug`。
  - 现在快照按单帧上限切块经 Mesh 流发送，Spoke 核对总字节数后整体应用，中途断流不会应用半份快照。
  - 定期核对连续失败两次写 `warn`，恢复后写 `info`。

- **Mesh 回复超过单帧上限时调用方干等到超时（`kxed-plugins`：`mesh`）**。
  - 发送方原先只检查压缩后的线缆大小，接收方按解压后大小拒收；回复则完全不检查，超限后被写端静默丢弃。
  - 现在收发双方按同一规则判断：压缩前序列化大小加 18 字节封套预留不超过 `max_frame_bytes`。
  - 超限的调用、通知和流条目在本端直接返回 `FrameTooLarge`；超限的回复改为 `Remote { code: "mesh_reply_too_large", status: 413 }` 并写 `warn`，连接保持可用。
  - 新增 `MeshStream::max_item_bytes` 和 `MeshStreamSender::max_item_bytes`，返回单个流条目可用的最大字节数。

- **停机收尾为后续插件保留清理时间**。进入关闭阶段的保底预算为 `min(总预算, 3s)`，轮到每个插件时至少留 `min(总预算, 500ms)`。前序插件超时后，Redis 仍有清理机会。Transport 会为连接收尾预留时间。
  - Task、Mailbox 及相关存储在完成取消或释放租约后，对规定的超时记录 WARN 并继续停机。其他错误仍可导致停机失败。用[带流量的停机演练](docs/maintainers/RELIABILITY.md#停机滚动发布与新旧版本混跑)检查实际退出时间和重启后的持久记录。

- **集群测试冻结节点（`kxed`：`testing`）**。
  - 在 Linux 上，`TestCluster::stop` 和 xtask 可靠性场景冻结节点前改用 `F_GETLK` 检查节点是否持有共享 SQLite 的写锁，不再读 `/proc/locks`。
  - 并行测试频繁加锁、放锁时，`/proc/locks` 会漏掉条目，偶尔会冻住正持写锁的节点，让其余节点的写入一直卡住。

- **授权同步保留子站本地策略（`kxed`：`auth-sync`）**。子站收到总台的全量快照后，`[auth]` 段 `policies_dir` 目录与 `with_policies` 写的本地策略继续生效，总台策略叠加在上面，不再只剩总台策略。两边 `@id` 重复时这次同步编译失败，保持旧快照。

- **无状态 SSO 退出与总台失联**。
  - 子站通过 `kxed.sso.end_session` 结束票据所属的总台会话。没有 Mesh、总台失联或票据缺少会话 ID 时，只清除子站会话和 Cookie，显示提示及总台链接（`fly-account-hub-session-still-active`、`fly-account-go-to-hub`）。
  - `fail_closed` 下无法确认吊销状态时，要求登录的页面返回 503 `authentication_unavailable`，保留 Cookie，避免重复跳转。
  - `login_url` 使用 `{host}` 或 `{scheme}` 时，子站 CSP 的 `form-action` 按当前请求展开总台来源。

#### 浏览器、游戏与渲染

- **云端读写失败不再让小游戏玩家丢进度（`@kxed/game-core@0.0.19-alpha.10`：`bridge.storage`）**。
  - 原先云端读取失败与没有存档都返回 `null`，下一次 `set` 会把云端进度盖掉。现在读取失败过的键在重新读到之前只写本地，重新读到后以云端为准，云端没有时才补推。`get` 用法不变，新增 `load(key)` 返回 `found`、`missing` 或 `unavailable`，用来提示玩家重试。
  - 宿主返回 `{ ok: false }` 按失败处理。`set`、`remove`、`clear` 改为返回是否已同步到云端，新增 `flush()` 补推全部待同步内容。自己实现 `GameStorageAdapter` 的代码要补上 `load`、`flush` 与返回值。
  - 在别的设备上删除的存档不再从本地副本里重新出现。没传上去的本地进度仍会保留并补推。用法见[云端存档](clients/game/core/README.md#云端存档)。
- **iOS 中断音频后可重新解锁**（`@kxed/game-core@0.0.19-alpha.3`）。`AudioBackendAdapter` 可提供 `resume`、`isUnlocked` 和 `subscribeInterruption`。`AudioController` 收到 `notifyInterrupted()` 或恢复失败时回到 `locked`，重新等待有效手势。`dispose()` 清除手势、中断和可见性订阅，迟到的结果不会重新挂载监听器。

- **首次音频解锁悬挂时可以用新手势重新尝试**（`@kxed/game-core@0.0.19-alpha.4`）。`unlock({ restartIfPending: true })` 忽略旧尝试的迟到结果。`bindGestureUnlock` 和 `gestureUnlock` 支持配置 `pointerTriggers`、`capture`、`requireTrusted`、`dedupeWindowMs` 和 `now`。默认鼠标按下时触发，触屏和笔抬起时触发。同一次冒泡或兼容事件只处理一次。

- **同一手势只触发一次解锁**（`@kxed/game-core@0.0.19-alpha.5`）。托管的 `keydown` 忽略长按重复事件。主动解锁时把原生事件、同一 `Touch`、含 `nativeEvent` 的包装事件或自定义字符串、符号标识传给 `AudioUnlockOptions.gesture`。主动与托管处理顺序不同也能去重，下一次独立手势仍可重试。

- **`ViewportAdapter.resize` 后的尺寸和坐标映射一致**（`@kxed/game-pixi@0.0.19-alpha.4`）。Bun 默认条件和 SSR 环境中也会更新布局并同步绑定容器。`layout()`、`applyTo()`、`bindContainer()` 和屏幕反投影使用同一组新尺寸。

- **`@kxed/game-pixi` 在严格 CSP（无 `unsafe-eval`）下自动引入 `pixi.js/unsafe-eval`（`clients/game/pixi`）**。
  - `stage.ts` 入口自动引入 `pixi.js/unsafe-eval` 并将 `package.json` 的 `sideEffects` 收紧为 `["./dist/stage.js"]`，避免打包器 tree-shake 丢弃该补丁，同时保持其余模块可 tree-shake，防止无 `unsafe-eval` 宿主中 PixiJS 8 渲染白屏。

- **`PixiStageManager` 切换画质分辨率时高分屏画布缩小（`clients/game/pixi`）**。
  - PixiJS 8 的 `renderer.width` 与 `renderer.height` 已是逻辑 CSS 尺寸，`applyResolution` 之前又除以 `renderer.resolution` 再调用 `renderer.resize`，在 DPR=2 设备触发画质降级或 `low_memory` 时会把画布缩为原面积的 1/4。
  - 现在直接以 `renderer.width` 与 `renderer.height` 调用 `renderer.resize`。

- **站点根 404 与首屏 403 等结果页补上请求编号与复制键（`kxed-plugins`：Livecell 结果页）**。此前只有 Fly 面板内的 404 显示编号，根 404、首屏拒权与其他首屏失败页的响应头虽有 `x-request-id`，页面上却没有。现在结果页在请求有编号时显示它和复制键，编号与响应头一致；没有编号的路径照常不显示。

- **Web SSR 给匿名访客下发会话 Cookie 并禁止缓存（`kxed-plugins`：`web-ssr`）**。
  - 直出时每次都取 CSRF 令牌，会话里没有令牌就新建并写入会话，匿名访客每个直出页都拿到会话 `Set-Cookie`，页面被强制成 `private, no-store`。
  - 现在只读会话里已有的令牌，只有站点 CSRF 策略为 `SynchronizerToken` 时才新建。
  - 默认按 Origin 与 Fetch Metadata 判定 CSRF 的站点，匿名直出页不再下发 Cookie。

- **`ClientOnly` 把子组件创建两遍（`clients/solid`）**。`ClientOnly` 读了两次 `props.children`，Solid 2 下每读一次就重新创建一遍子组件，Google 登录回跳页这类挂载即执行副作用的子组件会跑两次（授权码处理两次、提示条弹两条）。现在只读一次。

- **Web SSR 里 `clearTimeout(undefined)` 抛错导致渲染卡死（`kxed-plugins`：`web-ssr`）**。
  - `clearTimeout`、`clearInterval`、`clearImmediate` 显式收到 `undefined` 或 `null` 时会抛类型转换错误。
  - `onCleanup(() => clearInterval(ticker))` 这类写法在 ticker 没启动时抛错，错误落在框架内部的 promise 回调里没人接，`render` 永不返回，请求等到预算耗尽回 `504` 且没有日志。
  - 现在三个函数与浏览器一致，非法 id 一律空操作。

- **NSH Web 静态托管的缓存头（`kxed`：`nsh`）**。
  - 只有文件名或目录名带内容哈希的产物（如 `nsh.3ba3676485.wasm`、`browser.51da39d2f0/`）返回一年 `immutable`，`sw.js`、`manifest.webmanifest` 等固定名改为 `no-cache`，发版后浏览器不再一直用旧的 Service Worker。

- **`rpc-ts` 客户端的重连与续传更稳（`crates/plugins/assets/rpc-ts/client`，文档见 [RPC-TS](crates/plugins/docs/RPC-TS.md#websocket-订阅超时与重连)）**。
  - `autoTransport` 只在 WebSocket 建连失败或握手超时时回落 HTTP。调用帧发出后断连，错误直接抛给调用方，不重发。
  - 订阅与 query 流遇到 503 `unavailable` 和 `rpc_ws_connect_timeout` 时按退避重连，mutation 仍报错。所有续传和重订共用 `WsOptions.reconnect` 的指数退避（默认 500 毫秒起、10 秒封顶，收到数据清零）。
  - 可靠订阅续传带主题 `epoch`：WebSocket 发 `resume_epoch`，HTTP 的 `Last-Event-ID` 为 `<epoch>:<seq>`。`maxResubscribeAttempts` 按累计次数计，收到数据不清零。
  - 首帧超时与首条数据预算只作用于还没交付过数据的订阅。WebSocket 订阅首次建连失败一律抛出。调用方提前结束订阅时发送取消帧。重订等待期间传输被释放或终局关闭时，订阅抛出该错误。
  - mutation 和没有过程描述的调用不按无序号策略重订，超时不当作正常结束。
  - 页面脚本 `$kxed.rpc` 经 WebSocket 的 `await` 调用能拿到一元调用的值。`/_rpc/ws` 的调用帧可带 `ack_open: true`，服务端在流开始推送前回一帧 `open`，页面脚本据此让无序号订阅断线后按退避自动重订。mutation 和一元调用不重发，调用帧已发出而 `open` 帧还没到时断线，不重订。不带 `ack_open` 的客户端行为不变。协议见 [SPEC](docs/reference/SPEC.md)。
  - `fetchTransport` 和 `nshTransport` 把过程名编码成单个路径段。SSE 解析支持 CRLF 行尾。`./app rpc ts` 只把运行时的类型名作为保留名。

- **`@kxed/solid` 的子应用宿主与查询修复（`clients/solid`）**。
  - 宿主对 `call`、`stream` 和 `capability` 使用同一套 ACL 与高危能力确认，`onConfirmCapability(name, payload)` 对 `call`、`stream` 收到的 `payload` 是 `input`。不符合过程名字符集的调用名返回 403 `subapp_permission_denied`。
  - `createRpcQuery` 的 SSR 脱水数据只消费一次，重新挂载的同名查询重新请求。多个组件同时挂载同名同参查询时，只有第一个命中脱水数据。
  - `createRpcStream` 输入变化重新订阅时清空旧条目。子应用 port 客户端销毁时结束等待中的流读取。
  - `Connection` 新增 `reconnect.probeTimeoutMs`（默认 10000）限制单次探测。`useWebPush` 没有注册 Service Worker 时订阅直接报错。`useAppUpdate` 在 `sessionStorage` 不可用时不再因预加载错误自动刷新。

- **Vite 插件的后端进程更稳（`crates/plugins/assets/vite-plugin`）**。后端二进制无法执行时给出错误提示，不再让开发服务器崩溃。停止或重启与进行中的启动竞态时不遗留后端进程。项目位于名为 `target` 的目录下时，文件监听不再忽略所有改动。

- **Livecell 浏览器 runtime 的重挂、重连与控件修复（`kxed-livecell`：`browser`）**。
  - 原生 `<select multiple>` 的取值在字段存储、事件负载和脏值比较里统一为全部选中值的数组，服务端回推数组时多项都会选中，取值约定只在 `dom/field-value.ts` 维护一份。
  - 有命令经 HTTP 在途时，SSE 重连遇到 revision 冲突只停推送，POST 结算后按当时的 revision 重开推送。WebTransport 从未连上时回落到 SSE。SSE 连接 45 秒没有任何数据（含心跳）就中止并重连。
  - 重挂期间，在途命令提示操作结果未确认，排队命令提示操作未发出（新增 `command-unsent` 提示，字段 `title`、`message`），都不自动重放。迟到的重挂信号不再把进行中的重挂命令判为失败。命令期限改用单调时钟。
  - 页面离开（`pagehide`）后才应用到的页面过期、认证失效和 revision 冲突回执，不再弹出过期提示、整页重载或重挂。页面因过期或认证失效关闭后，Alpine 晚到也不再建立推送连接。
  - 表单草稿只保存用户改过的字段，用 hidden 控件存值的组件（如自定义 Select）仍全部保存。验证码（`autocomplete="one-time-code"`）和银行卡（`cc-*`）字段不保存。
  - 已登录页面的根节点新增 `data-livecell-viewer`，是访问者身份的带密钥哈希，密钥由 `app.key` 派生，匿名访问和可缓存首屏不输出。会话过期时暂存的草稿只回填给同一登录身份，换账号后丢弃。多标签栏的本地记录按登录身份分开保存，读回地址时只接受同源的站内路径。集群各节点的 `app.key` 要一致，轮换后已有的草稿和标签栏记录对不上。
  - 上传途中页面变了（导航或重挂）时，已传完的文件不写进新页面的字段，剩下的文件不再发送，旧页面回 Gone 时不在新页面重试，`upload.failed` 照常触发。中止的上传可能留下无人引用的对象，等存储回收。
  - passkey 编解码改用浏览器原生 `parseCreationOptionsFromJSON`、`parseRequestOptionsFromJSON` 和 `toJSON()`，要求 Chrome 129、Firefox 119、Safari 18.4。更低版本隐藏 passkey 入口，应用要保留其他登录方式。
  - `KxedViewPatcher` 不再按实例追踪输入法组合态，根节点不在 `document` 内时组合态不受保护。
  - morph 不清除也不覆盖日期范围的选择阶段、当前显示月份和单元格焦点标记。服务端改了初始月份时，已挂载的选择器不跟随。combobox 面板关闭后不恢复高亮项。
  - 表格单元格键盘处理只在焦点位于该表格内时生效。选中统计内容不变时不重写 aria-live 区域。标签栏在标签数据不变时不重建。
  - `<object data>` 与 SVG 动画元素的 `values`、`to`、`from` 按 URL 规则校验。passkey 成功跳转只允许 http、https 和相对路径。`HttpClient` 的 CSRF 头只发给同源地址。
  - 热力图透明度滑条不被数据更新重置，RTL 下按指针位置和左右键方向取值。树和应用切换器的左右方向键在 RTL 下反转。
  - 倒计时每个新截止时间归零都触发完成动作，通知停留时间按真实时间计算。代码编辑器按 Esc 后，下一次 Tab 离开编辑器。
  - 窄屏侧栏展开时的 Tab 焦点循环与抽屉、对话框一致：侧栏里没有可聚焦元素时也拦下 Tab，焦点不会落到侧栏后面的页面。

- **`@kxed/game-core` 与 `@kxed/game-pixi` 的生命周期修复**。
  - 帧时钟的监听器抛错后仍排下一帧，画质采样使用钳制后的帧间隔。游戏桥切换账号后，在途的会话票据请求返回时不写入新账号的缓存。`loadingFinished` 不再等待加载进度上报。
  - 存档云端写入失败的键记入待同步，下次读写同一个键时以本地值为准补推，删除和清空同理，不在后台自动重试。音频 `unlock()` 被新手势、重新上锁或 `dispose()` 取代时返回 `false`。
  - 语言包回落链逐段去掉子标签，同一语言包的并发请求合并，初始加载失败时 `ready()` 为 `true`，插值只取自有属性。带四位脚本子标签的语言按脚本判断方向和字体，`pa-Arab` 为从右到左并用阿拉伯文字体，`ur-Latn` 为从左到右。
  - 被中断后回到前台，`resume()` 成功时音频状态回到 `unlocked` 并摘掉手势监听。聚焦按钮上按 Enter 或空格，`keydown` 与随后合成的 `click` 视为同一手势。手势监听默认在捕获阶段，`GestureUnlockOptions.capture` 默认值改为 `true`，内层 `stopPropagation()` 不再挡住解锁。`GestureUnlockEvent` 新增可选的 `key`。
  - `stage.destroy()` 中途抛错时仍销毁自有纹理并释放 Solid root。资源包加载失败且没有持有者时，回收已进入后端缓存的资产。同一作用域重叠的 `loadBundles` 部分失败时，不取消另一次在途调用共用的包。后台回收的卸载失败用 `reportError` 上报，同批卸载后的回调失败不让其余资源包跳过 `releasePack`。

- **`@kxed/capacitor` 的更新与子应用修复（`clients/capacitor`）**。写入 CAS 和槽位之前拒绝不安全的条目路径（`unsafe_asset_path`）和含 `sw.js` 的整包。`compareSemver` 按 SemVer 2.0 比较预发布段。`$kxedSubApp.call` 默认 30 秒超时（`callTimeoutMs`），等待期间响应 `signal`，`openFromPack` 打开失败时移除 RPC 监听。`buildSubAppBootstrapScript` 与 Android、iOS 原生端注入的脚本行为一致，`openFromPack` 接受 `callTimeoutMs`。
  - 原生更新插件的 `baseUrl` 必须是 https（回环地址除外），下载有大小上限，状态写盘失败直接报错。`asset-manifest.json` 列出却不在整包里的文件直接报错。iOS 下载整包的 URL 不再丢失 channel 路径段。按分包 id 和按签发密钥的吊销在原生端生效。
  - 主清单 `latest.json` 的 `package` 新增 `releaseKeyId`，取自发布时的 `release_key_id`。吊销表的客户端校验步骤见 [Delivery](crates/plugins/docs/DELIVERY.md#客户端如何校验吊销表)。

#### 列表、排序与分页

- **多选筛选的弹层与触发器都按列表框交互**。展开时优先聚焦已选项，方向键、Home 和 End 移动焦点，空格切换当前项。保留复选框的原生勾选状态与提交格式。

- **树表半选的父行显示横杠。** 选中部分子行时，父行的勾选框与表头使用同一半选标记。选满或清空子行后，父行分别恢复对勾或空框。

- **Light 筛选布局没有 `advanced_filter_modal` 的入口（`kxed-livecell`：`FiltersLayout::Light`、`LightFilter`）**。规则构造器的弹窗入口此前只在查询卡里渲染，Light 下挂了也用不到；现在排在筛选标签之后，与查询卡同一个弹窗。

- **列表行「更多」菜单的分隔线插在带确认的橙色项前（`kxed-livecell`：`sdui::Menu`）**。
  - 菜单此前把确认键为红色（`Popconfirm` 缺省）的项都当成危险项，带确认的普通或橙色操作前也会插分隔线。
  - 现在只看菜单项自己的颜色，与页头「更多」一致：普通、橙色、分隔线、红色。只设了 `confirm_color(Color::Danger)` 而项本身没标红的 `Popconfirm` 不再自动带分隔线。

- **表格比内容宽时操作列落在中段（`kxed-livecell`：`sdui::Table`）**。
  - 多出的宽度此前也按比例分给操作列，按钮从操作列左缘排起；没声明宽度或按内容定宽（`fixed_actions("max-content")`，Fly 资源列表的缺省）的操作列现在收到按钮所需宽度，操作贴着表格右缘。
  - `fixed_actions` 的关键字不再写成单元格内联 `width`。

- **Light 筛选布局忽略高级筛选与默认范围（`kxed-livecell`：`FiltersLayout::Light`、`LightFilter`）**。
  - `.advanced()` 的筛选此前全部平铺成一行，现在收进行末「展开」键（与查询卡共用开合状态），已生效的照常露出。
  - 去掉空项的 `SelectFilter` 不选时，标签上用弱化色显示占位写明的默认范围，例如审计日志的「类型：实际操作」。
  - 新增 `TableFilter::idle_summary` 缺省方法。审计日志搜索占位改为「搜索表名或完整记录标识」，不再写搜不到的对象名。

- **表格可复制单元格的文字与复制键对齐（`kxed-livecell`：`assets`）**。`TextColumn::copyable()` 的单元格里，复制键原先按基线对齐，落在键底边，邮箱等文字因此与同行其他单元格错开约 1px，复制键也偏离文字中线。现在复制键与文字共用同一中线，文字与同行对齐，行高不变。

- **Livecell 顶层列表的 403 页出口写「返回首页」（`kxed-livecell`：`fly`）**。顶层列表无权时，结果页与表格内的出口原先写「返回上一级」，实际跳转目标是面板首页，文案与去向不符；现在改为「返回首页」，目标不变。关联页列表与内嵌列表的上一级是父记录页，仍显示「返回上一级」。

- **Livecell 表格多选筛选的触发键与其他下拉语义一致（`kxed-livecell`：`sdui`）**。
  - `SelectFilter::multiple()` 的触发键原是只有 `aria-label` 的 `<button>`，现在和 Select 字段一样是 `div[role=combobox]`，带 `aria-haspopup="listbox"`、`aria-expanded`、`aria-controls`（指向弹层），并支持 Enter、Space、向下键展开。

- **Livecell 表格列宽拖动柄、用户菜单与语言切换触发键通过 axe 检查（`kxed-livecell`：`sdui`、`browser`）**。
  - 可聚焦的列宽拖动柄挂载时按实际列宽补上 `aria-valuenow`；用户菜单触发键在显示名可见时不再另设 `aria-label`，可访问名由显示名给出。
  - 语言切换触发键的可访问名以可见的语言代码开头（如 `EN Language: English`）。

- **Livecell Markdown 工具栏与代码编辑器的 Tab 缩进可用 Ctrl/Cmd+Z 撤销（`kxed-livecell`：`browser`）**。两处改为经 `execCommand` 写入，改动进入浏览器撤销栈，`input` 事件仍只触发一次。
- **Livecell 表格搜索框输入后换页不再丢焦点（`kxed-livecell`：`browser`）**。搜索触发换页、整根 DOM 被替换时，浏览器按 `data-livecell-model` 路径把焦点和光标还给新页里的同名输入框，继续按 Tab 不再从页面顶部重新开始。

- **Livecell 表头空白处可排序、窄屏详情单列、列设置未展开时 Esc 不抢焦点、状态点徽标暗色底、紧凑表字号（`kxed-livecell`：`sdui`、`browser`）**。
  - 可排序表头的整个格子都是排序热区，键盘仍只停在链接上。`column_span(2)` 的条目在 40rem 以下不再撑出第二列。
  - 列设置与筛选面板的 Esc 处理漏了 `[open]` 过滤，没展开时按 Esc 也会把焦点拉到摘要，现在只在展开时生效。
  - 带复制键的单行代码块不再比复制键矮。状态点徽标在暗色下的底色与描边改为 `--kxed-dark-5`，亮色描边取 `--kxed-gray-4`。
  - `data-density="compact"` 只收紧行距，字号不再降到 xs，与同页信息列表同为 sm。

- **Livecell 表格数值列表头对齐、列设置面板勾选后保持展开、详情复制键紧跟值、页面滚动吸顶表头（`kxed-livecell`：`sdui`、`browser`）**。
  - 带列宽拖拽柄的表头右侧多留了 6px 内边距，右对齐的数值列表头文字比数字右缘偏左 6px，现在表头与单元格内边距一致。
  - 表格工具条的列设置与筛选面板在勾选后重绘时不再被收起；Infolist 带复制键的长值在自己这一列内折行，复制键不再掉到下一行。
  - 新增 `Table::sticky_header()` 与 `sticky_header_offset(css)`，表格不在自己的滚动区里时表头随页面滚动吸顶，偏移对应 Mantine 的 `stickyHeaderOffset`。

- **Livecell 筛选抽屉、高级筛选弹窗、主导航侧栏与顶栏下拉的焦点与 Esc（`kxed-livecell`：`sdui`、`browser`）**。
  - 窄屏 `kxed-query-filter` 抽屉以前按 Esc 关不掉（面板是 `role="search"`，不被当作对话框），打开时焦点落在容器上。
  - 窄屏主导航侧栏在焦点留在 `body` 时 Esc 与 Tab 都不响应，打开瞬间侧栏仍是 `visibility: hidden` 时焦点还会丢给隐藏元素。
  - 高级筛选弹窗点「移除条件」后焦点掉到 `body`，Esc 失效，Tab 还能跑到遮罩下的页面。现在这些浮层的 Esc 与 Tab 监听挂在 `window` 上，焦点在 `body` 时 Esc 照常关闭、Tab 拉回浮层。
  - 移除条件后焦点落到同位置的移除键或「添加条件」键；`kxedDrawer` 打开时焦点进入第一个可见的可聚焦元素（标题栏关闭键除外，`[data-autofocus]` 优先），不再落在面板容器上（破坏性：`Drawer` 打开后的初始焦点由面板容器改为第一个控件）。
  - 应用切换器与 `kxedMenu` 共用同一份「同时只开一个」登记，顶栏四个面板互切时被顶掉的面板立即隐藏，不再与新面板叠着播约 100ms 的离场过渡。

- **Livecell 表格、分页、页签与仪表盘表的显示修正（`kxed-livecell`：`sdui`、`fly`、`browser`）**。
  - 表格行高一致（首行不再矮 1px），默认 `middle` 密度的行距改为纵 7px、横 10px。
  - 行悬停用 `--kxed-default-hover` 满色；点击高亮行改为中性灰底，不再像批量选中。
  - 无记录时表格收回容器宽度，空态居中且没有横向滚动条，筛选无结果时筛选条上的「清除筛选」隐藏，只留空态里那一个。
  - 简单分页显示当前页码，游标分页翻到第 2 页以后「上一页」可用（数据源不给上一页游标时回到首页）。
  - 页签链接去掉下划线、文字与计数间留 8px，页签条用细滚动条且页签不再收缩；窄屏卡片里的长文本与徽标折行，表头收成一排排序链接。
  - 快捷筛选链接平时与正文同色、不再有虚线下划线，且不占每行的 Tab 停靠点；悬停提示的外层改块级，单元格省略号恢复。
  - 列宽拖动柄成为带名称、可聚焦的 separator，左右方向键调宽（Shift 加大步长）；行内开关与可编辑控件的可访问名改为「列名: 行标题」。
  - 空值占位只是淡色文本，不再包进链接与复制键；仪表盘 `TableWidget` 表头与单元格同向对齐、窄屏堆叠成卡片、保留 `extra` 与 `footer`，列新增 `TableWidgetColumn::copyable()`。
  - `RepeatableEntry::table()` 的表格路径渲染复制键。破坏性：空值占位统一为 ASCII `-`（`EmptyValue`、`display::render_empty`、布尔列、分组标题、键值条目与审计页原为 `—`，文本列空值原为纯文本 `-`、现在是 `kxed-cell-empty` 淡色 span）。
  - 快捷筛选链接的虚线下划线样式移除；`WidgetChrome` 实现 `Clone`。

- **Livecell Panel 外壳与查询筛选卡片的层 4 缺陷（`kxed-livecell`：`sdui`、`browser`、`assets`）**。
  - 查询筛选卡片：筛选项标签不再被 4rem 固定宽度截断（最窄 4rem、最宽 7rem，超出换行）。
  - 展开前后「查询」「重置」保持同一行、同一尺寸，卡片内边距不再跳变；筛选项不足三个时按钮紧跟最后一格。
  - 搜索框占位较长时该格占两列；挂了 `FilterBuilder` 就自动渲染「高级筛选」入口，不再要求同时调用 `advanced_modal`（`.builder()` 不再被静默忽略）。
  - `NumberRangeFilter` 输入改为 `type="number"`，步长默认整数，起止值颠倒时两个输入写 `aria-invalid="true"`（破坏性：输入框由 `type="text"` 改为 `type="number"`）。
  - 「展开 / 收起」改成卡片下方的无边框按钮，不再骑在边框上；「重置」同时把排序恢复成默认排序（破坏性：`TableState::reset_filters` 以前保留 `sort`）。
  - 应用切换器：焦点移出面板时自动收起；多列网格里上下键落到上下相邻的卡片，左右键按顺序移动；搜索框占位文字与放大镜的间距收紧。
  - 顶栏：面包屑为空且品牌位在桌面隐藏时不再留一条空分隔线；应用启动器键在所有宽度统一为 `--kxed-control-height-sm`（以前窄屏或粗指针设备为 `--kxed-touch-target`）。
  - 用户菜单：触发键写 `aria-label`；「退出登录」与其余项一样左对齐。
  - 时区与主题菜单：选项改为 `role="menuitemradio"` 并写 `aria-checked`，当前项带对勾（破坏性：选项的 `role` 由 `menuitem` 改为 `menuitemradio`，当前项标记由 `aria-current` 改为 `aria-checked`；Menu 的键盘漫游与点击收起同步识别 `menuitemradio`）。
  - 内置默认时区标签统一不带 UTC 偏移（破坏性：`Asia/Shanghai (UTC+8)` 改为 `Asia/Shanghai`）。
  - 其他：应用启动器与侧栏入口里写死的 `→` 改用 `arrow_right` 图标；`.kxed-stat-grid` 由 `auto-fit` 改为 `auto-fill`，卡片少时不再被拉宽；资源编辑页与详情页在 403 等错误态下，页签标题改用错误状态标题（如「无权访问」）。

- **Livecell 表格滚动区与空列表（`kxed-livecell`：`sdui`、`fly`）**。
  - 横向滚动条改为细条并随主题换色，原先是 15 至 17px 的亮色系统粗条。Tab 键聚焦到被末端固定列盖住的控件时，滚动区会自动滚开，焦点不再停在固定列下面。
  - Fly 资源列表没有任何记录时不再整页换成空态：页签、搜索与筛选、表头和页头「新建」照常渲染，表体显示「还没有记录」，筛选为空仍显示「无匹配」并给清除筛选。
  - 表中不再放第二个新建按钮（破坏性：原先首次使用空态里的新建按钮去掉）。结果为空时表头保留操作列，列集合与有数据时一致。

- **Livecell 只有固定条目的 Repeater 点「添加条目」加出空条目（`kxed-livecell`：`sdui`）**。
  - 只用 `items` 或 `items_with` 声明条目、没有条目模板的 `Repeater` 以前仍显示「添加条目」，点了加出一条没有字段的空条目。
  - 现在没有 `schema`、`table`、`simple` 模板也没有 `add_action` 时不渲染添加键。

- **`SeaOrmStore` 筛选与精确搜索补齐布尔及数字字符串回退转换并固化 `LIKE` 转义测试（`kxed-livecell`：`fly`）**。
  - `SeaOrmStore::typed_filter_value` 在 `ActiveModel::from_json` 失败且输入为字符串时，将 `"true"`/`"false"`（不区分大小写）回退为 `Value::Bool`、数字串回退为 `Value::Number`，并统一接管平铺筛选、结构化 `FilterCondition`（`Eq`/`Ne`/`In`/`NotIn`/比较/`Between`）与 `SearchMatchMode::Exact` 搜索，保留字符串列原始文本与可空列 `null` 语义。
  - 修复 `TernaryFilter` 与 `SelectFilter` 对 `bool` 及数值列筛选报 `fly-error-field-type` 的问题，并补齐多后端 `LIKE ... ESCAPE '\\'` SQL 与 SQLite 通配符字面量回归测试。

- **表格标签栏没有样式（`kxed-livecell`）**。
  - `fly-enhancements.css` 里的标签栏样式写的是 `.kxed-filter-tab*`，表格实际输出 `.kxed-table-tab*`，所以标签显示成连在一起的裸链接。
  - 现在选择器改为 `.kxed-table-tab*`：标签之间有间距，当前标签带下划线（只认 `aria-selected`），角标显示为徽标，悬停和键盘焦点可见，窄屏横向滚动。

- **筛选与列设置面板开合时被表格盖住（`kxed-livecell`）**。淡入淡出原先加在 `::details-content` 上，透明度小于 1 时面板的 `z-index` 不生效，动画期间面板压在表格下面，结束才跳到上面。现在淡入淡出移到面板自身，整个动画期间面板都在表格上面。

- **日期区间筛选的预设链接挤成一串（`kxed-livecell`：`sdui`）**。`DateRangeFilter` 上方的「今日」「昨日」「近 7 天」等预设以前没有样式，彼此没有间距。现在按胶囊排开、窄屏换行，当前生效的预设高亮。

- **表格面板筛选里的文本框与日期区间不生效（`kxed-livecell`：`sdui`；`kxed`：`livecell-fly`）**。
  - `Panel` 排布没有提交按钮，操作日志页的对象、记录标识、操作者筛选和 `DateRangeFilter` 的起止日期以前改了也不回传，表格不刷新。
  - 现在它们按 change（回车或失焦）回传；三个文本框回显已生效的值，包括直接打开带筛选参数的地址，删空后回车即去掉该筛选。
  - 即时回传的日期字段在月历上选日改走 `field:` 更新，表格能收到。

- **Livecell 表格与列表**。基础表格按密度设置表头和单元格间距。搜索框与筛选入口、全选框与行复选框分别同色。空状态、读取失败和无权限提示在窄屏上也占满一行。列宽拖拽区不再撑出横向滚动条。`Descriptions` 的紧凑和中等间距设置生效，`List` 和 `Descriptions` 无需额外加载表格视图样式。

- **示例后台翻页**。`full-admin` 的客户、商品和盘点列表在处理筛选后保留请求的页码，第二页能显示下一批记录。

- **Fly 导出与页头统计跟随列表标签（`kxed-livecell`：`fly`）**。
  - 导出先按 viewer 调 `filter_tabs` 解出地址里的标签，再按当前标签的附加筛选取数，停在某个标签上导出不再导出全部范围。
  - 取不到标签时导出失败。`header_summary` 与 `header_widgets` 收到的查询也并入标签的附加筛选。
  - 新增公开的 `TableState::source_query`。

#### 表单、校验和上传

- **可搜索下拉的远程结果返回后面板不再自己收起（`kxed-livecell`：`sdui`、browser runtime）**。服务端原先把搜索词写进面板的 `x-data`，结果回写时属性值变化，组件整个重建，面板关闭，要再点一次才看到结果。现在 `x-data` 固定为 `kxedPicker()`，初始搜索词从搜索框的 `value` 读取，输入后面板保持展开、焦点留在搜索框。

- **一次动作带的字段更新超过单条消息上限时自动拆分**。以前改过的非 live 字段合计超过单条请求上限或 128 项，提交会被「提交内容过大」拦下。现在浏览器把字段更新拆成几条消息依次发送，最后一条带动作，任何一条失败动作都不再发出。单个更新自己装不进一条消息时仍然拦下。多语言页签里的多个长文本字段因此可以一次保存。

- **服务端在同一次动作里改写刚送达的字段后，页面跟着变**。组件用 `EventCtx::write_field` 把本条消息送来的字段改回上次渲染的值时，增量结果为空，浏览器会留着用户刚输入的内容。现在这种回执按整页同步，控件显示服务端的值。改写该字段的上层或下层路径同样处理。

- **抽屉里的非 live 字段随底部按钮的动作提交**。`Drawer` 打开后整块移进页面末端的 Portal，原先底部按钮找不到提交范围，键入的值没有发给服务端，回执后输入框还会被清空。现在 `.kxed-drawer` 自带 `data-livecell-validate-scope`，动作批次与客户端必填校验都只看抽屉里的字段，与 `Modal` 一致。

- **树组件取消勾选时保留禁用父节点和上层的选择**。搜索多个子节点时只遍历一次共有的祖先路径，勾选联动按树的先后顺序向下传递，再从下到上汇总。

- **禁用的附件示例可以下载原件**。[组件页](examples/livecell-foundation/README.md#表单与文件)的 `contract.pdf` 从示例自带文件读取，大小与下载内容一致。

- **修正 XLSX 工作表重名与超长名称**。普通导出和 Fly 导出统一按 31 个 UTF-16 代码单元截断名称，为重名后缀留出空间。重复导出上千个同名工作表也会继续使用新名称。

- **还原字段错误时保留消息顺序**。同一字段混用普通消息和规则错误时，`AppErr::from_error_body` 按 `fields` 中的顺序还原消息，保留 `violations` 的规则顺序。两处都出现的相同消息按较多的一边计数。

- **搜索框同时出现两个清除键（`kxed-livecell`：资源 `livecell.css`）**。
  - 浏览器给 `type="search"` 自画的清除键与 kxed 自带的清除键并存；kxed 输入框现在统一去掉浏览器自带的搜索清除键与装饰、数字框加减键（Firefox 同样改成纯文本外观），以及 Edge 密码框的显示密码键与清除键。
  - 浏览器回归新增 `native-input-sweep`，扫描 foundation 全部页面，逐个比对带 `kxed-` class 的 search、password 输入框行尾与 `type="text"` 一致，并拦截不带 class 的新增裸 `<input>`。

- **仪表盘全局筛选的 `Select::options_async` 选项一直为空（`kxed-livecell`：`fly::dashboard`）**。
  - `DashboardContract::filters_schema` 里的异步选项原先只有资源表单页会加载，仪表盘现在在 mount 时也按当前 viewer 预取并注入筛选栏，加载失败时页面按错误挂载。

- **Livecell 账户页只读分组（登录标识、恢复码）标题与内容之间留出间距（`kxed-livecell`：`assets`）**。`.kxed-account-group` 与表单分组同样按网格排，标题与内容间距、标题字号与表单分组一致。

- **Livecell 弹窗里的 Select 在服务端回写后不再显示为空（`kxed-livecell`：`browser`）**。
  - 打开的 Modal 与 Drawer 会移进 body 末端的 Portal，field store 原先只在 page 根里找控件。
  - 服务端回写弹窗的其他部分后（如选「自定义」后多出一个天数输入框），弹窗字段的 `$get` 读成 `undefined`，同一弹窗里所有 Select 的触发键被清成占位文字或空白，hidden input 里的值其实还在。
  - 现在 field store 同时扫描 Portal 里的控件。

- **Livecell 表单弹窗回写后仍拦遮罩、morph 换 Alpine 组件时整节点替换（`kxed-livecell`：`browser`）**。
  - 弹窗与抽屉每次打开时记下表单快照，点遮罩改为与快照比较；服务端确认改值后 morph 清掉脏标记、把 `defaultValue` 同步成新值，也不再放行误触关闭。
  - 提交成功或取消后下次打开重新取快照。morph 在同一位置遇到 `x-data` 组件名不同（如高级筛选切字段，值控件在 `kxedPicker()` 与文本框 `{}` 之间互换）时整节点替换，不再复用旧组件的元素，旧组件的 `$watch` 不会在新作用域里求值报错。

- **Livecell 表单开关与同排输入框对齐、混合表单裸字段缩进、编辑页面包屑取记录名（`kxed-livecell`：`sdui`、`fly`）**。
  - 多列 `Grid` 里的 `Toggle`、`Checkbox` 沉到格底并撑到输入框高度，控件行与输入框垂直居中，不再错位 7px。
  - Section 外的裸字段在混合表单里按 Section 内边距缩进，左右缘与分节内字段对齐；从详情进入的编辑页，面包屑详情一段改显示记录名，记录取不回时仍是「{资源} 详情」。
  - `LiveComponent` 新增带默认实现的 `parent_label`，既有实现无需改动。

- **Livecell 日历的「今天」按展示时区算（`kxed-livecell`：`sdui`、`browser`）**。
  - 日期与区间选择器原先按 UTC 日历日标「今天」，在 UTC 以东的时区，当地已过零点时会标成前一天。
  - 现在面板里设了查看者时区就按它算，服务端在日历面板上写 `data-kxed-today-zone`。
  - 面板之外没有查看者时区，浏览器在首屏和每次 morph 后按本地时区改标，与页面上其他时间的换算一致。
  - 没有已选日期时，Tab 停靠点随之落在今天。每个日格新增 `data-kxed-day="YYYY-MM-DD"`。

- **表单「未保存」标记漏报与误报（`kxed-livecell`：`sdui`、`store`、`browser`）**。
  - Select、多选、日期、Repeater、KeyValue、TagsInput、Builder 与 FileUpload 这些走 `$field.*` 的改值动作以前不通知组件，表单改了也不标未保存，离开时不提示。
  - 现在它们落地后以 `field:<path>` 更新转发给组件，`apply_field_operation` 对这类调用返回 `Written`。
  - 另一方面，标记以前一旦置上就不撤销，把值改回原样仍提示未保存；现在按值判定，触碰过的字段全部回到装载值时标记撤销，浏览器端的离开守卫同样按控件的初始值判定。
  - `FormState::apply` 改为 `apply(&event, ctx.fields())`，调用方补上第二个参数。
  - 翻页、`$field.next`、`$field.prev` 与向导步骤只移动视图位置，不计入未保存。

- **上传撞上 revision 冲突要手动重传（`kxed-livecell`；`kxed`：`livecell`）**。
  - 上传期间有命令推进了页面 revision 时，上传以前回 409 失败，用户只能再选一次文件。现在服务端对这种冲突回 409 `revision_conflict`。
  - 浏览器等页面 revision 更新后，对该文件自动重传一次；直传时只重做冲突的那一步。`UploadRaced` 等其他 409 仍不重传。
  - HTTP 命令与转发路径的 revision 409 响应体也带上这个 `error` code。

- **Livecell 表单**。输入框、选择器和编辑器共用边框色。下拉框展开后，即使焦点移到搜索框，外框仍显示聚焦或校验失败状态。

- **Livecell 表单保留单选值**。带独立键的单选项在其他字段更新时保留当前选择。

- **单图字段换图后仍显示旧图（`kxed-livecell`：`sdui::fields`）**。旧文件的描述符带 `url` 时，上传成功后名称和大小换成新文件，图片和提交的 `url` 却还是旧的。现在单文件字段写回时带 `url: null`，旧地址不再保留。自己用 `$kxed.request.update` 写回上传结果的控件也要带上 `url: null`。

- **跳转占位与列表页、表单页、详情页对不上（`kxed-livecell`：`sdui::table`、`sdui::panel`、`fly::resource`）**。
  - Fly 的 Resource 在注册时按 `table_for`、`create_form`、`edit_form` 与 `detail` 的声明推出四个页面的占位：分节、栏数、跨列、页签、字段高度、筛选排布、列数、勾选列和图片列都与真实页面一致。进入新建、编辑、详情和返回列表的链接都带上目标页自己的形状，应用不用改代码。
  - 列表有筛选标签时，在 `ResourceContract` 上实现 `has_filter_tabs()` 并返回 `true`，占位才画页签条。
  - 注册时会用空记录调用一次 `detail()`。它 panic 时写一条 warn，详情链接改用通用详情形状。
  - 破坏性变化：`RouteSkeleton` 新增 `Shape` 变体，不再实现 `Copy`，`token()` 改为借用 `&self`。按值重复使用的地方加 `.clone()`，穷尽匹配要补上新变体。`Table::route_skeleton()` 一律返回 `Shape`。token `--kxed-skeleton-form-width` 已删除。

- **行内开关与同行文字对齐**。`ActionToggleColumn` 不带文字标签时，开关比同行文字偏高，现在与文字居中对齐。

- **上传被拒的原因**。上传处理器用 `LiveError::invalid` 拒绝文件（422）时，上传控件显示处理器给出的文案，不再只显示「上传失败」。其余失败仍显示通用文案。

- **表单控件**。手机上半星评分不再撑宽页面。深色主题下，只读分段控件的底色与可编辑状态区分开来。

- **日期展示**。同时启用 Fly 和 SDUI 时，面板外的 `viewer_time_zone()` 继续采用浏览器时区，面板内显式设置的 UTC 仍然生效。

#### 页面、组件与重连

- **关闭页签后焦点停在另一个页签的关闭键上（`kxed-livecell`：`browser`）**。点关闭按钮现在先把焦点交给所属页签，再发关闭请求。浏览器本地切换的页签条关掉末尾的选中页签时改选前一个，不再没有面板被选中。

- **Capacitor 传输与 rpc-ts client 把同一个错误映射成不同的 `RpcError`（`@kxed/capacitor`）**。
  - 原生插件抛出的错误，Capacitor 不解析 `message` 里的 JSON，认不出时一律报成断连错误，rpc-ts 则报 status 0 的 `rpc_failed`。
  - 现在 `toRpcError` 与 rpc-ts 一致：认不出的错误返回 status 0 的 `rpc_failed`，不再冒充断连。靠断连错误码判断原生错误的调用方要改查 `status === 0`。

- **手写 HTML 的定点更新与浏览器使用同一套槽位编号**。`data-kx-s` 支持属性名大小写和等号两侧的空白。相似属性名与属性值内的同名文字不会占用槽位。遇到无法用数字补丁表示的文本或元素编号时，页面回退到完整更新。

- **WebSocket 握手完成后、发帧前断线会返回 `rpc_disconnected`**。终局关闭码仍保留原错误。传入已取消的信号时，调用会直接结束，即使传输已释放也不会留下未处理的拒绝。

- **跨服务续订沿用上游游标**。通过内置 `rpc.remote` 重连可靠订阅时，SSE 和 WebSocket 都能补收漏掉的事件，随后继续接收上游消息。本机同名主题不再混入。见[转发规则](docs/reference/SPEC.md)。

- **远程流能识别以 CR 结尾的空行**。`RpcRouter` 读取上游 SSE 时支持混用 CR、LF 和 CRLF。即使 CR 和 LF 分属两个网络包，也只算一次换行。流开头的 UTF-8 BOM 不影响首条消息。

- **订阅重连时保留可靠事件的代际和序号**。SSE 代理先收齐完整帧再解码，不再为普通流添加游标。TypeScript 客户端在 SSE 和 WebSocket 重连时都带上已收到的游标，遇到 `topic_lagged` 会清除旧游标，见[续传说明](crates/plugins/docs/RPC-TS.md#可靠订阅如何续传)。

- **全选和清除选择后正确显示已选行**。普通表格和树表按服务端本次确认的结果更新复选框。上一次选择的迟到回执不会覆盖新勾选，未确认的其他表单内容仍会保留。

- **固定列数的仪表盘里卡片跨度失效（`kxed-livecell`：`sdui::Dashboard`、`DashboardContract::columns`）**。
  - 声明了列数后栅格换成普通 `kxed-grid`，卡片的 `span(..)` 被忽略，跨满整行的表格卡只占一列被截断。
  - 现在仍是卡片栅格，跨度按当前断点的列数封顶，`span(12)` 的表格卡占满一行。

- **详情里空值的徽章条目画成空灰药丸（`kxed-livecell`：`sdui::infolist`）**。`TextEntry::badge()` 等条目取值为空时只显示占位「—」，不再套药丸；占位设成空串时 `<dd>` 留空。与表格列的空值规则一致。

- **可复制代码块内容短时复制键盖住末尾（`kxed-livecell`：`sdui::display`）**。`Code::block(..).copyable()` 收缩到内容宽时，浮在行尾的复制键压在最后几个字符上；代码块现在给复制键留出行尾内边距，复制键也随书写方向放在行尾。

- **侧栏页尾传裸文本时桌面宽度整块不显示（`kxed-livecell`：`sdui::panel`）**。
  - `sidebar_footer(SchemaNode::view("..."))` 渲染出的裸文本不算元素，CSS 判断「页尾只有启动器链接」时把它连同页尾一起藏掉。
  - 下游页尾内容现在包在 `.kxed-panel-sidebar-footer-content` 里，桌面宽度与窄屏抽屉都显示，启动器链接位置不变。

- **点菜单项时被点项闪一下禁用灰与禁止光标，菜单不淡出直接消失（`kxed-livecell`：`assets`、`browser`）**。
  - 点击后 runtime 立即给菜单项写的忙碌 `aria-disabled` 不再套用菜单禁用样式，往返超过忙碌延时才显示加载态，与按钮一致。
  - 服务端重绘时 morph 保留 Alpine 进出场正在挂着的 `x-transition` class，菜单照常淡出收起。

- **点菜单项后菜单面板在收起前跳到页面下方（`kxed-livecell`：`browser`）**。
  - 点菜单项触发的服务端重绘会删掉 runtime 写入的浮层定位属性（`data-kxed-floating` 等），却留着内联坐标，面板退回 CSS 锚点定位后把坐标叠在锚点区域上，收起动画里闪到触发键下方几百像素处。
  - morph 现在保留这组只由 runtime 写入的定位属性，面板留在原位收起。

- **Livecell 侧栏导航区被压矮时自己滚动，当前项滚进导航区可视范围（`kxed-livecell`：`assets`、`browser`）**。
  - 视口很矮时（如高 130px），侧栏导航区 `.kxed-panel-sidebar-body` 被压到比内容矮，内容溢出到导航区之外，由整个侧栏一起滚动：当前项虽在屏内，却落在导航区自己的范围之外，有页尾时还会压在页尾上。
  - 现在导航区自己滚动，页头页尾留在原位；加载、窗口缩矮与站内导航后只滚导航区把当前项滚进可视范围，整页不滚。

- **Livecell 侧栏当前项在窗口缩矮或站内导航后也会滚进可视区（`kxed-livecell`：`browser`）**。侧栏只在初始化时把当前项滚进可视区。页面加载后窗口变矮、或站内导航换了当前项，当前项就停在侧栏可视区之外。现在侧栏高度变化与 `aria-current` 变化时都会重新对齐。

- **Livecell 页面重挂时打开的弹窗里未提交的输入不再丢失（`kxed-livecell`：`browser`）**。重挂（重连、后退恢复）抓取表单状态时，除 page 根外也扫描被移进 body 末端 Portal 的打开态 Modal 与 Drawer，弹窗里的脏值与页面字段一起回放。

- **Livecell 错误结果页显示请求编号并带复制键、根 404 的编号一键全选（`kxed-livecell`：`fly`、`sdui`；`kxed-plugins`：`livecell`；主包内置 HTTP）**。
  - `Viewer` 新增 `request_id()`，由 `kxed-plugins` 的 Livecell 在构造 `Viewer` 时写入当次请求的 `x-request-id`：首屏是 HTTP 请求的编号，HTTP 命令是该命令请求的编号，WebSocket 是握手请求的编号，都能在请求日志里查到。
  - `ResultView` 新增 `request_id()`，Fly 面板内的 404、403 与资源页读取失败结果页在副文本下显示「请求编号：xxx」与复制键，文案走 `sdui-result-request-id`（en、zh-CN、hi）。
  - 根路径默认错误页的编号保持纯 HTML 无脚本（严格 CSP 下内联脚本会被拦），改为长编号自动换行、点击即全选。

- **Livecell Panel 外壳的一批细节（`kxed-livecell`：`runtime`、`browser`、`sdui`、`assets`）**。
  - 事件重渲染改用挂载时 `Viewer` 里的请求主机、协议与 CSRF 令牌补齐命令请求里缺的部分，页面原地更新后顶栏的应用启动器、分隔线与退出表单不再消失（应用启动器地址含 `{host}` 时原先展开失败）。
  - 加载后侧栏当前项在可视区外时只滚动侧栏自己使其可见；应用切换器打开时把当前应用滚进面板滚动区。`FiltersLayout::Query` 的表格带 `.refreshable()` 时，刷新键并入查询表单的操作行，不再单占工具条一行。
  - 查询区文本输入的高度不再超出外框内沿，与日期区间触发键等高。未保存确认弹窗新增右上角关闭键，行为同 Esc。
  - 搜索提交后 store 里写回的 `null` 草稿在后退重挂回放时不再把搜索框清空，URL 里已生效的搜索词保持显示。

- **Livecell 折叠分区箭头、统计卡热区、语言页签方向、后退确认、搜索清除键与布尔默认色（`kxed-livecell`：`sdui`、`browser`）**。
  - 可折叠 `Section` 的标题行改为 border-box，不再超出分区，箭头右缘与正文右缘对齐。
  - 带 `url` 的 `Stat` 整卡可点（链接的 `::after` 只做热区，「›」箭头改为标签后的 Lucide chevron-right），390 宽下与不带链接的统计卡等高，旧的窄屏 `min-height` 撑高规则删除。
  - `LocalizedTabs` 的每个语言面板按语言代码写 `dir`（乌尔都语、阿拉伯语为 `rtl`，非法 BCP 47 代码不写）。
  - 带 `data-livecell-confirm-leave` 的表单有未保存修改时，浏览器后退或前进先弹同一个离开确认，取消后历史恢复。
  - Query 布局搜索格在已生效搜索词非空时显示清除键（只去掉搜索词、保留其他条件）；未设 `label` 的表格筛选器可访问名由原始 key 改为首字母大写的可读名（`entity_type` -> `Entity type`）。
  - 破坏性：`BooleanEntry` 的 `false_color` 默认值由 `Color::Danger` 改为 `Color::Gray`，与 `BooleanColumn` 一致，需要红色的调用方显式 `.false_color(Color::Danger)`。

- **Livecell 折叠分区展开后正文宽 0（`kxed-livecell`：`sdui`）**。`Section::collapsible()` 的标题 `<summary>` 带着分组标题的浮动样式，展开后正文被挤到浮动旁边、宽度变成 0，字段挤出卡片右缘、标签逐字竖排。现在标题不再浮动，正文占满分区宽度。

- **Livecell 切换亮暗主题时闪出中间色（`kxed-livecell`：`browser`）**。
  - 按钮、导航项为悬停声明的颜色过渡会在切换配色时跟着跑 100 多毫秒，和瞬间切换的底色不同步。现在手动切换、`$theme.toggle` 与跟随系统配色变化时，照 Mantine 的 `disableTransition` 临时注入 `transition: none`，10ms 后移除，切换一帧到位，悬停过渡不受影响。
  - 页面若输出 `<meta name="csp-nonce">`，注入的样式带上该 nonce。

- **Livecell 状态恢复文档（`kxed-livecell`）**。补充说明：`livecell.recovery.enabled` 的默认值 `auto` 只在集群下开启，单进程部署重启后页面会整页重载一次，表单草稿会暂存。要在重启后无刷新恢复页面，需设 `true`。行为不变。

- **Livecell 菜单**。用鼠标或键盘切换同级菜单时，前一个菜单立即收起。

- **Livecell 组件加载与表单提交**。直接打开表单和站内切页都会加载可见控件需要的脚本。掩码、PIN 和日期范围的同步脚本未就绪时，页面保留输入并阻止提交，脚本恢复后可原地重试。通知、跨节点推送和补丁回放也携带相应的资源。

- **Livecell 浏览器接口**。公开上传接口可在没有上传控件的页面按需加载。切页时重新读取推送模式，独立登录页可以启动通行密钥认证。复制请求编号失败时保留可选中的编号。

- **Livecell 脚本体积**。级联选择、自动完成与标签输入可单独使用基础表单脚本。构建时复用高频字符串，保留浏览器和插件接口的属性名。S22 按表单实际加载的框架脚本总量验收。

- **WebSocket 导航**。每个连接只在建立时将会话任务放到堆上，避免调试构建中连续授权因线程栈不足而失败。相邻导航命令仍分别加载授权实体。

- **Livecell 重挂**。原页面渲染区丢失 ID 时可以找回唯一目标并保留草稿。缺少页面替换、目标冲突或页面已切换时，浏览器拒绝采纳新凭据。

- **组件缓存**。并发更新或重置依赖时，`ComponentCache` 会检查已记录的依赖版本，避免返回早于调用方已读版本的结果。

- **行事件派发**。短整数行的事件编号不再受登记顺序影响。进程内已发现的指纹碰撞返回 `Ambiguous`。跨进程派发须由宿主核对事件所属的页面代次，并恢复可信的原页 `EventRegistry`。

- **RTL 下角标与几处内边距位置不对（`kxed-livecell`：样式）**。`Indicator` 的角标 `top-end`、`bottom-end` 等位置现在随书写方向落在 start 或 end 角。应用切换器的搜索框和文件夹缩进、后台向导操作条的内边距、统计块图标、时区切换器文字和代码编辑器行号栏，也改为跟随书写方向。LTR 下外观不变。

#### 后台操作、账户和审计

- **前端工程构建的后台页面换版后不再混用旧脚本（`kxed-livecell`、`kxed-plugins`：`livecell-fly`）**。
  - `__frontend/` 下除 `index.html` 外的文件此前缓存 1 小时。脚本之间按固定文件名互相引用时，换版后新脚本会加载到旧脚本，页面打不开。
  - 现在全部文件带 `ETag` 与 `Cache-Control: no-cache`，浏览器每次使用前核对。内容没变返回 304，变了返回新内容，准入检查照常先执行。
  - `FrontendFile` 去掉 `cache_control` 字段。见[前端可用的地址](crates/livecell/docs/FLY.md#前端可用的地址)。

- **表单顶层 `Tabs` 双层边框修复（`kxed-livecell`：`assets/admin.css`、`assets/resource.css`）**。
  - 宽屏与窄屏两处裸字段表单纸面规则补排除顶层 `.kxed-tabs`，并纳入 `.kxed-tabs, .kxed-tab-panel` 的 `min-width: 0`、顶层相邻区块 24px 间距与纯 Tabs 混合表单裸字段对齐。
  - 顶层 `Tabs` 表单现在由 `Tabs` 自身承载单层卡片外框，内嵌 `Section`、`Fieldset`、`LocalizedTabs` 及详情页 `Section > Tabs > Infolist` 均保持自动降级，纯裸字段表单仍保留外层纸面框。

- **Fly 账户登录**。MySQL 和 TiDB 上首次写入登录限流桶时使用合法的冲突处理语句。重复初始化保留累计失败次数，正常登录不再因语法错误返回 `Unavailable`。

- **审计详情保留重名字段的值**。展示名与同层另一个键冲突时，相关字段回退到原名。其他层级的翻译和按原键登记的值格式化仍然生效。

- **修正单点登录资料页的姓名和账号。** 子站从登录票据读取资料时，姓名栏显示用户的显示名，账号栏显示邮箱。没有邮箱时，账号栏显示用户 ID。

- **详情、编辑页头按记录字段可见的动作被藏起（`kxed-livecell`：`fly::resource` 页头）**。
  - 页头先用记录裁决 `visible`，渲染时又在页面上下文里重算一次，`ctx.get(..)` 读不到记录字段，已放行的动作被藏起。
  - `in_more_menu` 的动作全被藏起且资源不支持删除时整个「More」都不出。现在页头控件沿用按记录裁决的结果。

- **功能开关页的开关画成 36×36 圆形按钮（`kxed-plugins`：`settings` Fly 页）**。开关由按钮承载，按钮自带的 `min-height` 把轨道撑成正方形；开关样式现在清掉最小高度，恢复 36×20 的胶囊开关。

- **被拒的提交写审计日志时报审计表不存在（`kxed-plugins`：`FlyDatabaseAccountPlugin`）**。
  - 越权提交总会写一行 `kind = denied`，但 `kxed_audit_log` 表此前只在开了 `with_audit_log()` 或 `with_export_audit()` 时才由插件迁移建出。
  - 应用接了自己的 `Authorizer`（如 `examples/fly-tenant`）又没手动加 `audit::history_migrations()` 时，表不存在，每次拒绝只留一条 warn、审计行丢失。
  - 现在默认 SQL 审计存储无条件发布审计表迁移（沿用 `with_audit_tables` 的表名），已有应用的迁移按名去重，不会重复建表。
  - 用 `with_audit_log_store` 注入自定义存储且没开认证与导出审计时不建。`migrate list` 会多出三条审计迁移。

- **新建页无权时的提示不再写「查看或修改」（`kxed-livecell`：`fly::resource`）**。新建页的 403 改用新的内置文案 `fly-operation-denied-create`（中英印地三语），应用经 `with_messages` 注册同名 key 即可改写。

- **Livecell Fly 页头开关动作、错误页标题与文案、窄屏面包屑、审计详情徽标色、令牌页「全选」（`kxed-livecell`：`fly`、`sdui`）**。
  - 声明 `.column_only()` 的开关动作不再进详情与编辑页头（弹窗与确认动作仍保留）；面板内 404 与 403 结论页标题改为 `h1`。
  - 资源页读取失败的结果页只显示固定文案，后端原文改记 `kxed::livecell` 的 warn 日志（旧：显示后端报错原文）。
  - 390 宽面包屑保留直接上级与当前项并隐藏中间层级，当前项按 `--kxed-breadcrumb-current-max` 限宽并显示省略号。
  - 审计日志详情的类型与动作徽标与列表共用同一份颜色映射；令牌页「全选」改为 subtle、compact-xs 档的按钮。
  - `sdui-offline` 可被应用 ftl 覆盖并加了测试。

- **Fly 操作审计日志不再露出原始机器值（`kxed-livecell`：`fly`，`kxed-plugins`：`livecell-fly`）**。
  - 列表的类型、对象与动作列去掉显示原始键的悬停提示，已登记的展示名不再被 `entity`、`authz_change` 这类键盖住。
  - 「记录标识」为空时显示空值占位。类型筛选去掉表示「全部」的空项，不选时占位显示「实际操作（默认）」，与服务端的默认范围一致。
  - `AuditLogPresenter` 新增 `change_key_labels`，详情页「变更明细」里登记过的键名（任意层级）改用展示名，值和原始 `changes` 不变。

- **Fly 中文标题与提示在英文名前补空格（`kxed-livecell`：`fly`）**。
  - 内置中文文案把资源名、记录名或搜索范围直接拼在汉字后面，名字以拉丁字母或数字开头时会挤在一起，例如「新建API 令牌」。
  - 现在这种名字前留一个空格，例如「新建 API 令牌」「编辑 2026 年报」；中文名照旧紧贴，例如「新建订单」。
  - 涉及新建、编辑、导入、删除确认、回收站、返回、搜索占位与增删改通知。每个文本参数 `<名>` 附带一个 `<名>_gap` 参数，值是一个空格或空串。
  - 应用覆盖这些 key 时可以在模板里引用它，例如 `新建{ $resource_gap }{ $resource }`。

- **Livecell 详情、编辑页头与错误页（`kxed-livecell`：`sdui`、`fly`）**。
  - 中文编辑页标题在「编辑」与记录名之间补空格；页签里的关联列表不再带自己的同名 H1，页头只留动作（新增 `ResourcePage::embedded()`）。
  - 详情信息列表的代码块条目横跨两列并可用键盘聚焦滚动，图片限高并按比例收进盒内（无固有尺寸的 SVG 同样不溢出），行内带复制键或徽标的条目与纯文字条目等高。
  - 页头标题区与动作按钮同高，没有主按钮的页面标题和分隔线不再上移，CJK 标题只在空格与标点处折行。
  - 资源表单的提交区吸在视口底边；403、404 与记录无效结果页的唯一出口统一为主按钮，页内结果块不再用整页高度撑出纵向滚动条。

- **登录页、错误页与账户页继承 Panel `Brand` 时丢失品牌样式（`kxed-plugins`：`livecell-fly`）**。
  - 没调 `with_account_brand` 的应用，品牌位是先渲染成字符串再塞进页面，`Brand` 登记的 `panel-brand.css` 随之丢掉：SVG logo 写 `width="100%"` 会撑满整张卡片，品牌名显示成浏览器默认的蓝色下划线链接。
  - 现在品牌位连同它登记的样式一起预渲染，页面渲染时一并带上；显式 `with_account_brand` 的组件同样保留样式。
  - 应用切换器图标 `.kxed-fly-app-icon` 补上对内部 `img`、`svg` 的 `max-width` 与 `max-height` 约束。

- **Fly 动作失败只提示一次**。带弹窗的单条或页面动作失败时，错误只显示在弹窗里，不再同时弹出内容相同的通知。没有弹窗、错误字段不在弹窗里或批量动作失败时仍弹通知。

- **无状态子应用的操作日志**。账户服务没有管理面时，操作日志页直接显示操作者 ID，不再每次刷新都记一条接线错误日志。

- **租户示例邀请接口**。邀请成员与成员页共用示例应用的授权规则。运维租户的同名角色不能通过业务邀请接口添加成员。

- **多租户顶栏**。窄屏上工具区空间不足时整体换行，展开搜索或未读数清零后仍能看到导航、品牌标志和所有操作按钮。

- **成员命令**。显式传入 `--manager-role` 时，`fly member update` 和 `remove` 的预演与实际执行现在都会在写入前检查是否仍有成员持有指定角色。`--force` 只跳过交互确认。

- **返回后台**。账户页、退出模拟后的返回链接、已登录时打开注册页以及切换租户都使用同一份租户首页配置。有效的站内返回地址仍然优先。

- **运维登录**。Fly 账户插件可以为指定租户单独配置默认登录首页。示例中的运维人员直接进入用户管理页，明确指定的站内返回地址仍优先，订单访问权限保持不变。

- **账户列表**。成员页和用户页允许长用户名换行，手机上仍能看清本人标记。

- **Fly 成员管理**。`MembersResource::with_role_options` 让新增与修改共用角色选项和服务端校验。示例按当前租户和实际成员关系恢复管理页，模拟登录排除本人和运维租户成员。

- **Fly 账户与通知**。模拟登录后仍可选中唯一租户。通知抽屉移到浮层后保留排版，点「全部已读」仍能用 Escape 关闭。

- **Fly 示例登录页**。未登录用户可以加载主题脚本和样式。命令接口继续要求登录，未注册的静态文件返回 404。

#### 平台构建和依赖

- **SQL 插件索引**。迁移核对目标表，避免把其他表的同名索引当作已建成。状态机幂等键会检查完整的唯一约束。缓存、通知和领域事件回退时保留无关索引。SQLite 和 PostgreSQL 的索引辅助函数会区分临时表与持久表。第三方身份表在 SQLite 上只升级主库中的表，遇到同名临时表或升级失败时保留原唯一约束。PostgreSQL 按实际列名区分大小写不同的 `scope` 列。

- **Webhook 租约接管**。SQL 投递队列按本轮领取的租约结算。其他轮次接管后，迟到的响应不能覆盖新结果，旧批次也不能归还新租约。自定义存储可以沿用 `WebhookOutboxStore::delivery_batch` 的默认实现。见[重试和恢复](crates/plugins/docs/WEBHOOK.md#重试死信和恢复)。

- **任务幂等键**。MySQL 和 TiDB 的两个实例同时提交同一任务时都能取回原 ID。业务事务开始后键被其他任务接管时，重复提交会返回新任务的 ID，内容不同时仍返回 `IdempotencyConflict`。重复提交与大批新任务并发写入时，读回占用者只锁定命中的那一行，不再与并发插入互相等待。批次因死锁回滚时，触发失败的那条接纳也会单独重做。

- **SQL 任务存储**。克隆存储后改用另一组表名，并发接纳和交还租约仍写入各自的表。失效租约不能再释放其他执行者的互斥键或全局并发名额，任务 ID 复用时也按实例区分。领取请求延迟到租约过期并被重新领取后，不能再取得或覆盖互斥键与全局并发名额。后台轮询结果不再占用前台查询的预留许可。

- **MySQL 与 TiDB 任务停机**。调度器可以一次交还多条已领取、还没开始执行的任务租约，减少停机时的数据库往返。若有租约已过期或换了持有者，先回滚再逐条核对结果。TiDB 的接纳、领取和结算方式不变。

- **根任务接管与封口**。MySQL 和 TiDB 上，写入子任务的进程等到根任务行锁后会重新检查租约和任务图。旧进程不能再越过已提交的接管或封口写入子任务。进度查询仍按同一快照读取。

- **插件存储迁移**。认证、会话、状态机、缓存、可靠推送、Webhook 和搜索同步按表名和索引名检查已有表。MySQL 和 TiDB 会补建缺失的索引，其他表上的同名索引不会让检查误报成功。

- **多进程领取子任务**。MySQL 和 TiDB 在锁定任务图后重新读取当前的子任务关联和租约，避免把正在追加的子任务误判为数据损坏，导致本进程长时间跳过整张图。

- **并发提交相同任务**。在 MySQL 和 TiDB 上，事务取得唯一键后按当前状态核对持有者。同一个键在阻挡期内返回同一个任务 ID，不会因为读到旧快照而误报 `Unavailable`。

- **MySQL 和 TiDB 探测中断后，下一笔事务能正常开始**。`DatabaseConnection::ping` 取得连接后被取消或失败时，连接池直接丢弃该连接。正常探测仍复用原连接。见[连接池说明](crates/plugins/docs/SEAORM.md)。

- **TiFlash 副本数报文中的两项计数都要完整**。TiDB 返回 1105 且计数夹杂字母、小数点或空白时，`ensure_tiflash_replica` 将原错误交给调用方。

- **任务库启动时会按实际表名补建缺失的索引**。PostgreSQL 用专用连接在线补建，启动超时后服务端继续执行。再次启动会重建失败留下的无效索引，保留正在进行的人工构建。PostgreSQL 只删除目标表所在 schema 中的失效索引。启动时核对幂等索引的唯一性、键列和条件，不符时返回 `SchemaMismatch` 并保留原索引。表名前缀含大写字母时，PostgreSQL 的读写与补建沿用建表时的小写名称。MySQL 和 TiDB 也会补建已有表缺少的任务和计划索引。见[存储说明](crates/runtime/docs/TASK-STORAGE.md)。

- **SQLite 命名内存库在任务连接池中共享表结构**。使用 `sqlite:events?mode=memory` 时，换一条连接仍可读到迁移创建的表。匿名内存库在不同池之间保持隔离。

- **FCM 和 Web Push 按同一个键解析和清除凭据缓存**。键的首尾有空白时，`invalidate_credential` 也能清掉对应条目，其他租户的缓存保持不变。

- **NSH 只启用 SQL 时也能编译**。`kxed-plugins` 仅启用 `nsh-sql` 且不指定数据库驱动时，SeaORM 和迁移模块现在使用一致的 SQL 类型。选择具体数据库的方式不变。

- **批量写入可以独立编译**。`batch-ingest` 已启用本地积压文件需要的 `tokio/fs`，应用无需再补 Tokio 特性。见[批量写入](crates/plugins/docs/BATCH-INGEST.md)。

- **MCP 可以独立编译**。启用 `rpc-mcp` 就会引入并发查询依赖。只为编译 MCP 而开启的 `outbox` 可以移除，见[快速接入](crates/plugins/docs/RPC-MCP.md#快速接入)。

- **Windows 目标编译失败（`kxed`：`assembly::transport::systemd`）**。非 unix 分支的 `LISTEN_FDS` 起始描述符缺少整数类型，`x86_64-pc-windows-msvc` 下 `kxed` 编译报 E0689；现在与 unix 分支同为 `i32`。

- **业务库和任务库可分别选择 SQLite**。`seaorm-sqlite` 提供业务数据访问，持久任务使用 SQLite 时另选 `task-sqlite`。只启用任务 Redis 后端的项目也能独立编译。依赖清单见[存储和计算](docs/reference/CAPABILITIES.md#存储和计算)。

- **`kxed_loom` 构建失败（`kxed-core`：`debug_trace`）**。调试会话计数器是进程级 static，loom 原子没有 const 构造；计数器改用 std 原子，loom 模型照常编译运行。

- **curve25519-dalek 升到 5.1.0**，修复 RUSTSEC-2026-0620（AVX-512 后端标量乘法错误），经 `ed25519-dalek` 进入客户端 OTA 签名校验。

- **依赖安全通告升级（`kxed-plugins`、全仓）**：
  - 升级 `lettre` 至 `0.11.26`（修复 `RUSTSEC-2026-0665` 至 `RUSTSEC-2026-0669`）、`serde_json` 至 `1.0.157`（修复 `RUSTSEC-2026-0649`、`RUSTSEC-2026-0650`、`RUSTSEC-2026-0659`）及 `serde` 至 `1.0.230`（替换已撤回版本），同步更新根与 `fuzz/` 锁文件。

## [0.0.19-alpha]

本次 `0.0.19-alpha` 预发布版本更新内容待补充。

## [0.0.18-alpha]

### 修复

- **`SecurityPlugin` 与 `MeshPlugin` 同端口 WebSocket Origin 精确豁免及反代 `allow_ips` 加固（`kxed-plugins`：`security`、`mesh`）**：
  - `CorsConfig` 新增 `security.cors.websocket_origin_exempt_paths`（默认 `[]`，最多 64 项非根规范路径），同时 `MeshPlugin` 启用时自动向 `SecurityPlugin` 注册 `mesh.path`（默认 `/_mesh/v1`）精确豁免；同端口部署下无 `Origin` 的 Mesh 拨号正常握手，浏览器 WebSocket 继续受 `enforce_websocket_origin = true` 保护，豁免匹配同时核对规范化路径与保留 ASCII 转义的线缆路径，拦截路径穿越、百分号编码、尾斜杠与前缀混淆绕过。
  - `MeshConfig::validate` 收紧 `mesh.path` 为非根规范路径；`MeshPlugin` 入站 `allow_ips` 统一经 `ClientIp::from_extensions` 取值并在匹配前规整 IPv4-mapped IPv6，确保反向代理后复用 `security.trusted_proxy` 校验结果且忽略不可信对端伪造转发头。

## [0.0.17-alpha]

### 修复

- **核心不变量边界修复（`kxed-plugins`、`kxed-runtime`）**：
  - **OTP 锁定后防绕过重发冷却（`otp`）**：`decide_verify` 在尝试次数耗尽且仍处于重发冷却期时立即作废验证码并保留冷却记录至冷却结束，杜绝通过连续输错触发删除记录来绕过重发冷却。
  - **Raft `commit_index` 单调性保护（`consensus`）**：`AppendEntries` 处理推进 `commit_index` 时确保新值严格大于当前 `commit_index`，消除在乱序或短日志批次回放下的提交位点回退风险。
  - **Resident `FenceSource` 边界防自触发（`kxed-runtime`）**：`observe_at` 改为校验后继值 `fence + 1` 不溢出（拒绝 `u64::MAX`）且仍在 `MAX_FENCE_LEAD_SECS` 领先上限内，防止接受边界前任 fence 后本机下次发放立即自触发 runaway 或破坏严格递增不变量。
  - **Fabric `ReplayWindow` 窗口与零容量防护（`kxed-runtime`）**：`Entry::record` 忽略超出滑动窗口的陈旧 counter 以避免移位越界，`ReplayWindow` 在 `capacity == 0` 时直接返回避免空容量写入。
- **可靠推送 Redis 快照回放同代缺号检测（`kxed-plugins`：`reliable-push-redis`）**：
  - `replay_from_snapshot` 补齐首项未紧接 `after + 1`、中间跳号以及返回条数未满上限却未追平 `highest` 的尾部缺号检测，任一缺号均立即返回 `lagged = true`，与 Memory/SQL 后端严格连续性语义保持一致。
- **依赖安全通告升级（`kxed-plugins`、`kxed-runtime`）**：
  - 升级 `calamine` 至 `0.39.0`（修复 `RUSTSEC-2026-0628`）、`snow` 至 `0.10.3`（修复 `RUSTSEC-2026-0626`）及 `pin-project-lite` 至 `0.2.19`（替换已撤回版本），同步更新根、`fuzz/` 与 `desktop/` 锁文件。

### 变更

- **热路径性能优化（`kxed-plugins`、`kxed-runtime`、`kxed-duration`、`kxed-livecell`）**：
  - 内存搜索（`search`）引入倒排索引与高效分词匹配，本地缓存有序集合（`cache`）优化区间与排行操作，Cron 触发调度器改用位图跳跃计算下次触发时间，`kxed-duration` 与 `kxed-livecell` HTML 转义路径减少热路径分配；新增 `micro_hotpaths` 基准套件（`benchmark/`）。
- **跨包代码去重与属性/不变量测试覆盖（全仓）**：
  - 合并 `kxed-plugins`、`kxed-runtime` 与 `kxed-livecell` 中重复的同步原语、日志限频、HTTP RPC 协议校验、有界字节编解码与数字格式化实现；补充跨包 `proptest` 属性测试及 OTP / Raft / FenceSource / ReplayWindow / Presence 等隐式不变量模型检验用例。

## [0.0.16-alpha]

### 新增

- **`MeshPlugin` 外网组网安全与性能增强（`kxed-plugins`、`kxed`：`mesh`）**：
  - **真实 `wss://` TLS 拨号、私有 CA 与 `require_tls` 策略**：出站拨号显式基于 `rustls::crypto::ring::default_provider()` 与 `webpki-roots` 实现 `wss://` TLS 升级（不抢占全局 provider），支持 `tls_ca_pem` 自定义根证书、`dial_timeout`（默认 `"5s"`）与 `TCP_NODELAY`；`require_tls = true` 时校验拒绝 `ws://` 出站 URL 且入站强制要求经 TLS 或可信代理协商后的 HTTPS 请求（否则返回 `426`）。
  - **握手防重放、出站身份核验与可选 E2E AEAD 加密**：新增有界 Nonce 防重放窗口（125 秒 TTL 覆盖完整 `±60s` 时钟偏差窗、容量上限 16,384，重放拒绝并记入 `kxed_mesh_handshakes_total{result="replayed"}`）；出站握手严格校验对端 `HelloFrame.app_slug` 与本地 `peers.<slug>` 一致；新增 `e2e_encryption`（默认 `false`），基于双方 PSK（兼容双密钥轮转）与 `(client_nonce, server_nonce)` 派生双向独立 ChaCha20-Poly1305 会话密钥并按严格递增 counter 加密业务帧（明文帧 fail-closed 拒绝）。
  - **入站防护、自适应压缩、多连接池化与 RTT 感知选路**：新增 `allow_ips`（IPv4/IPv6 与 CIDR 白名单）、`handshake_timeout`（默认 `"5s"`）、`max_connections`（默认 `256`）、`compression_threshold_bytes`（默认 `1024`，Deflate 先压缩后加密并防压缩炸弹）、`MeshPeerConfig::connections`（默认 `1`，范围 `1..=16`，配 Equal Jitter 指数退避）以及心跳 EWMA RTT 测量（暴露 `MeshPeerInfo::rtt_ms` 与 `kxed_mesh_rtt_seconds` 直方图，`MeshRegistry::select` 综合在途数与 RTT 选路）。

### 修复

- **TypeScript 客户端游标恢复、终局关闭与 Golden 同步（`kxed-plugins`、`kxed-runtime`、`examples/web-spa`）**：
  - `fetchTransport` 在 HTTP 503 `topic_lagged` 清空游标重连时按大小写不敏感移除合并后请求头中的 `Last-Event-ID`，避免全局 `fetchTransport({ headers })` 将旧游标重新带回；未描述客户端在首个带游标请求即返回 HTTP 503 `topic_lagged` 时也能识别为订阅游标过期并自动清游标重连拉取最新快照。
  - `wsTransport` 收到终局关闭码 `4002`（`session_replaced`）、`4001`（`unauthorized`）或 `1008`（`policy_violation`）后立即关闭通道并向活跃订阅与调用抛出明确 `RpcError`，不再自动重连或触发顶号互抢循环。
  - 重新打包内嵌客户端 `crates/runtime/assets/procedure/client.js`，同步更新 `rpc-ts` 插件 Golden 基准与 `examples/web-spa/web/src/kxed-rpc.ts`。
- **官网无障碍、SPA 表单与 Tauri 文档修正（`examples/site`、`examples/web-spa`、`desktop`）**：
  - 官网同页锚点跳转（`anchors.js`）在滚动至可聚焦目标（如带 `tabindex="-1"` 的 `#main`）后调用 `focus({ preventScroll: true })`，确保点击「跳至正文」后下一次 Tab 直接进入正文。
  - `examples/web-spa` 改为仅在新建任务成功后清空标题草稿，提交失败时保留用户输入。
  - `desktop/README.md` 补齐 `rpc-ts` feature 与 `./app rpc ts --target desktop` 的必需描述及输出路径参数。
- **可靠推送主题代际、SQL 命名空间隔离与同代严格连续性（`kxed-runtime`、`kxed-plugins`、`kxed`：`reliable-push`、`reliable-push-redis`、`reliable-push-sql`）**：
  - 为 Memory、Redis/Valkey（同槽位 `epoch` 键）与 SQL（`kxed_reliable_push_topics.epoch` 列，旧表自动 `ALTER TABLE` 补列）三后端统一引入主题代际 `epoch`；SSE `id:` 发出 `<epoch>:<seq>`，`Last-Event-ID` 同时兼容 `<epoch>:<seq>` 与旧版纯数字 `<seq>`，WS/TCP 订阅帧新增可选 `resume_epoch` 与下行 `epoch` 字段。代际不匹配时即使新主题序号追平或超过旧游标也立即返回 `topic_lagged`，消除重建掩盖换代风险。
  - `SqlPush` 接入 `AppConfig::namespace("kxed")`（与 `RedisPush` 按 `app.slug` 隔离对齐），防止同库不同应用串序号与串回放，同应用多副本继续共享命名空间。
  - `SqlPush::replay` 增加一致快照上限（`seq <= latest`）与同代严格连续性校验，任意单条过期或缺失导致的缺号均立即返回空事件列表与 `lagged = true`，绝不静默跳号。
  - 官网插件目录 `examples/site/config/nav.toml` 为 `reliable-push` 补齐 `"reliable-push-sql"` 搜索词，并在 `RELIABLE-PUSH.md` 明确 Redis 按主题闲置续期 TTL 与 Memory/SQL 按单条记录过期 TTL 的语义差异。
- **`RedisIamStore` 存量旧键平滑兼容与自动迁移（`kxed-plugins`：`mesh-iam-redis`）**：
  - 保留 `v0.0.14-alpha` 遗留键格式（`<prefix>:grants:<user_id>:<tenant_id>` 与 `<prefix>:user_tenants:<user_id>`）的读路径双读合并（新键优先）、写路径单调升版本迁移并清理旧字段，以及 `revoke_grant` / `revoke_user_all` 对新旧键与旧索引的完整清理；`revoke_user_all` 在达到循环轮数上限仍有残留租户时改为返回 `IamError::Unavailable` 而非静默成功。
- **`OtpStore::transact` 移除非原子默认方法体（`kxed-plugins`：`otp`）**：
  - 移除 `OtpStore::transact` 的非原子读后写/删默认实现，改为编译期必需实现的 trait 方法，杜绝自定义存储适配器因漏覆写而在并发验证下双花。
- **持久事件预检拒绝内存 SQLite（`kxed`、`kxed-runtime`）**：
  - `durable_event::check_configured` 复用 Task 存储的内存判据，在 `config check` 与 `App::start` 阶段同步拒绝 `sqlite::memory:`、`sqlite:file::memory:` 及 `mode=memory` 等内存 SQLite 承载 `#[on(E, durable)]` 订阅，避免发布 200 但重启后未执行持久事件丢失。
- **OTLP 指标桥接对齐 `service.namespace` 与文档收口（`kxed`、`kxed-core`、`kxed-plugins`）**：
  - OTLP 指标桥接从 SDK `Resource` 同步提取并注入 `service.namespace`，与 traces/logs/SDK metrics 保持同一 Resource 维度；
  - 修正 `crates/plugins/docs/README.md` 与 `batch_ingest` 模块文档中残余的「停机零丢数排空」表述为「停机有界排空」，并在账户快速接入示例旁补充 `database.url` 与 `app.key` 前置说明；
  - 在 `crates/core/src/crypto/README.md` 补充多节点滚动混跑密钥轮换预装阶段（旧节点先在 `app.previous_keys` 预装新密钥，再切新节点主密钥）。

## [0.0.15-alpha]

### 新增

- **可靠推送可配置 `ttl` 与 SQL 后端（`kxed-plugins`、`kxed`：`reliable-push`、`reliable-push-sql`）**：
  - `ReliablePushConfig` 新增 `ttl: Duration`（默认 `"24h"`，支持标准时长文本，要求 `ttl > 0`），并将 `backend` 升级为 `ReliablePushBackendKind`（支持 `memory`、`database` 别名 `sql`、`redis` 别名 `valkey`）；`MemoryPush`、`RedisPush`（Lua `EXPIRE` 至少 1 秒）与 `SqlPush` 统一按 `ttl` 过期清理，不再返回陈旧事件。
  - 新增 `reliable-push-sql` feature（`kxed` 主包同步转发并登记至 `./app about`），提供 `SqlPush` 与 `reliable_push_migrations()`（建表 `kxed_reliable_push_topics` / `kxed_reliable_push_events`，兼容 SQLite / PostgreSQL / MySQL / TiDB，事务原子递增序号与 `retention`/`ttl` 裁剪），`ReliablePushPlugin` 启动自动建表并按 `DatabaseConfig::is_process_local()` 准确上报 `ProcessLocalSurface::ReliablePush`。
- **Presence 轻量「有人看才发」查询助手（`kxed-runtime`、`kxed`）**：
  - 在 `AppCtxPresence` 新增 `has_topic_subscribers_local(topic)`（O(1) 判断本进程是否存在连接或 `TopicSubscription` 订阅）、`has_topic_presence(topic)` 与 `topic_presence_count(topic)`（同步在 `PresenceRuntime` / `PresenceService` 暴露），零跨进程请求直读本机同步副本，便于「有人看才查库发广播」短路优化与房间在线人数展示。
- **`CloseReason::Replaced` 顶号断开区分（`kxed-core`、`kxed-runtime`、`kxed`）**：
  - `CloseReason` 新增 `Replaced` 变体，映射 WebSocket 关闭码 `4002` 与原因 `"session_replaced"`，支持单实例与跨实例 `SyncFrame::Disconnect` 编解码与透传。
  - `presence.single_connection = true` 触发的旧连接抢占下线改为发送 `CloseReason::Replaced`（`4002 session_replaced`），与违规封禁 `CloseReason::PolicyViolation`（`1008 policy_violation`）和令牌失效 `CloseReason::Unauthorized`（`4001 unauthorized`）清晰区分。

### 修复

- **可靠推送 `resume_from > latest` 重置保护（`kxed-plugins`：`reliable-push`）**：`MemoryPush`、`RedisPush` 与 `SqlPush` 在客户端游标 `resume_from` 大于服务端最新序号 `latest`（含主题重建或重启归零 `latest == 0 && resume_from > 0`）时返回 `lagged: true`（触发 503 `topic_lagged` 引导客户端重拉全量快照），不再静默返回空补发列表。
- **Mesh IAM Redis/Valkey 原子 Lua 提交、Cluster 同槽位与跨站导航失效（`kxed-plugins`：`mesh-iam`、`mesh-iam-redis`，`kxed`：`cluster-backends`）**：
  - `RedisIamStore` 的 `grants` Hash 与 `user_tenants` Set 键统一增加带转义的同槽位 `{user:<escaped>}` Cluster hash tag，并将 `upsert_grant`（读取版本、单调递增 `next_version`、`HSET` 与 `SADD`）、`revoke_grant`（`HDEL` 与空 Hash 时 `SREM`）及 `revoke_user_all`（按单用户同槽位原子清理 `grants` 与 `user_tenants`）全部改为原子 Lua 脚本，消除并发写入下的版本号回退、索引分裂与 Cluster `CROSSSLOT` 错误。
  - `MeshIamHub::grant` 与 `MeshIamHub::revoke` 在非通配授权变更时向全部已注册在线子站扇出 `(user_id, tenant_id)` 失效通知，确保跨站侧栏缓存的 `accessible_apps` 导航列表毫秒级同步更新。
  - 将 `mesh-iam-redis` 纳入主包 `kxed` 的 `cluster-backends` 汇总 feature。
- **OTP 一次性消费乐观原子提交防双花（`kxed-plugins`：`otp`）**：
  - `CacheOtpStore::transact` 在分布式锁内读取原记录字节，写回与删除分别改用 `Cache::compare_and_swap` 与 `Cache::remove_if_equal` 校验原值未变化，冲突时返回 `OtpError::Busy`，彻底消除锁租约过期后的双重消费与旧记录覆写竞态；同步在 `OtpStore::transact` 文档与 `OTP.md` 中明确自定义存储必须覆写 `transact` 提供原子读-改-写保证。
- **Batch Ingest 文档口径修正（`kxed-plugins`：`batch-ingest`）**：
  - 修正 `BATCH-INGEST.md` 中内存管道停机排空超时可能中止 worker 与 Redis Streams 采用 Lua 硬上限拒绝整批（而非 `MAXLEN ~` 近似裁剪）的说明，与代码实现保持一致。
- **OTLP Resource 自动注入 `service.instance.id`（`kxed`：`otel`）**：OTLP 指标桥接与 SDK Resource 统一注入 `service.instance.id`（优先取 `OTEL_RESOURCE_ATTRIBUTES` 中的 `service.instance.id`，未配置时使用进程级稳定 UUID v4），确保多副本同名进程满足 OpenTelemetry Single Writer 规范，避免指标落入同一时间序列；同步更新 `deploy/observability/README.md`。
- **`routes` / `routes --json` 与实际暴露面对齐（`kxed`）**：管理端路由清单补齐 `GET, POST /drain/tasks`；当 `server.public.enabled = false`（如纯 background worker 角色）时不再列出未对外暴露的业务 HTTP/WS/mount 路由。
- **集群 `fabric.placement.expected_nodes` 上限预检对齐（`kxed-runtime`）**：收紧 `expected_nodes` 配置校验上限为 `<= 32`，与运行时 32 节点硬上限保持一致，`config check` 与启动预检提前拦截超限配置。
- **`server.addr_file` 退出清理与二次 SIGTERM 停机合同对齐（`kxed`）**：`Running` 持有 `server.addr_file` 守卫，在正常 `shutdown`、Drop 或启动中止回滚时自动删除本进程写入的地址文件（不误删被其他进程覆盖的文件）；摘流缓冲期（`drain_delay`）内收到第二次停机信号时按 `SPEC.md` 合同立即清理地址文件并以非零退出码终止。
- **持久事件缺少 Task 存储前置到 `config check`（`kxed`）**：当二进制注册了 `#[on(E, durable)]` 订阅者但 Task 仍为内存存储且未通过 `App::task_store` 注入后端时，在 `config check` 与启动预检阶段即报错列出受影响的 durable 订阅者与所需持久化 Task 存储，避免启动后首次 `ctx.emit` 才返回 500 `event_durable_storage_required`。
- **`app.previous_keys` 旧版弱密钥轮换兼容（`kxed-core`）**：保持当前主密钥 `app.key` 严格拒绝重复字节与占位词等弱密钥，同时对仅用于解密旧密文与历史验签的 `app.previous_keys` 放开弱密钥拦截（仍校验标准 base64 编码与 64 字节最小长度，命中时限频输出一条告警提示完成重加密后移除），保障 `v0.0.10-alpha` 等旧版本升级时按文档零停机轮换。
- **前端客户端、SDK、官网目录与无障碍修复（`kxed-plugins`、`kxed-livecell`、`packages/game-framework-web`、`examples/site`、`examples/web-spa`、`desktop`）**：
  - `rpc-ts` 客户端在 HTTP SSE 503 JSON `topic_lagged` 响应下自动清空 `Last-Event-ID` 游标并恢复订阅拉取快照，同步刷新 `examples/web-spa/web/src/kxed-rpc.ts`；
  - 官网 `nav.toml` 与 `crates/plugins/README.md` 补齐全部 39 个公开插件（含 `mesh` / `mesh-iam-*`、`auth-redis`、`cache-sql`、`reliable-push-sql`）；修复 `desktop/README.md` Tauri 接入示例；
  - `packages/game-framework-web` 补齐 ESM `.js` 导出扩展名兼容 TypeScript `NodeNext`；SPA 实时推送改为局部更新保留任务草稿与焦点；官网补齐「跳至正文」无障碍链接；Livecell 弹窗 Escape 关闭后恢复触发元素焦点，中文后台密码显示/隐藏按钮完成本地化。

## [0.0.14-alpha]

### 新增

- **`MeshPlugin` IAM Hub 延迟装配（`kxed-plugins`、`kxed`：`mesh-iam-sql`、`mesh-iam-redis`）**：
  - 新增 `MeshPlugin::with_iam_hub_sql()` 与 `MeshPlugin::with_iam_hub_redis()`，在 `Plugin::start()` 阶段自动从容器获取 `SeaOrmPlugin` 的 `DatabaseConnection`（并调用 `SqlIamStore::migrate` 幂等建表）或 `RedisPlugin` 的 `RedisPool`（按 `app.slug` 命名空间隔离），无需在 `App::new()` 同步阶段提前持有数据库连接或连接池，单行即可从 `MeshIamHub::in_memory()` 切换为 SQL 或 Redis / Valkey 持久化存储。

## [0.0.13-alpha]

### 新增

- **跨应用统一身份与 RBAC 扩展（`kxed`、`kxed-plugins`：`mesh-iam`、`mesh-iam-sql`、`mesh-iam-redis`）**：
  - 在 `MeshPlugin` 之上新增独立可选 `mesh::iam` 子模块：包含 `MeshIamHub`（自动注册 `iam.register_app` / `iam.resolve_access` / `iam.list_apps` RPC 并在授权/撤销/封号写库后通过 `broadcast_all("iam.invalidate")` 毫秒级向在线子站扇出缓存失效通知）、`MeshIamSpoke`（本地 Moka 缓存、启动/重连自动注册 `AppManifest` 与权限字典、监听 `iam.invalidate` 精准驱逐）、`AppCtxMeshIam`（`ctx.iam_hub()`、`ctx.iam_spoke()`、`ctx.resolve_mesh_access()`）及核心契约 `PermissionSpec`、`AppManifest`、`AppGrant`（含 `WILDCARD_APP_SLUG = "*"` 全局超管）、`AccessibleApp`、`ResolvedAccess`、`IamInvalidation` 与 `IamError`（`#[non_exhaustive]`）。
  - 提供 `IamStore` 存储抽象与三类实现：默认零依赖 `MemoryIamStore`、`mesh-iam-sql` 下的 `SqlIamStore` + `iam_migrations()`（建表 `kxed_mesh_iam_apps` 与 `kxed_mesh_iam_grants`，兼容 SQLite/PostgreSQL/MySQL），以及 `mesh-iam-redis` 下原生兼容 Redis 与 Valkey 的 `RedisIamStore`（支持 `app.slug` 命名空间隔离与 `user_tenants` 索引零 `KEYS *` 批量清理）。
- **SQL 缓存后端与全仓 `valkey` / `sql` 配置别名（`kxed-plugins`、`kxed`）**：
  - 新增 `cache-sql` feature（`kxed` 主包同步转发），提供 `SqlCacheStore` 与 `cache_migrations()`，复用 `SeaOrmPlugin` 支持 SQLite / PostgreSQL / MySQL（涵盖 KV、TTL、原子 `increment`、`insert_if_absent`、`compare_and_swap`、分布式锁 `try_lock`/`renew`/`release`、`invalidate_all` 代次失效与 `SortedSet`），`OtpPlugin` 与 `DeviceLeasePlugin` 复用 `Cache` 时天然支持 SQL 后端。
  - `CacheBackendKind` 新增 `Database` 变体；全仓插件后端配置枚举（`CacheBackendKind`、`SessionBackendKind`、`RateLimitBackendKind`、`StateMachineBackendKind`、`BatchIngestBackendKind`、`ReliablePushConfig`、`LedgerBackendKind`、`SearchEngineKind`）统一支持 `valkey`（映射到 `Redis`）与 `sql` / `database` 别名。
- **`AuthPlugin` Redis / Valkey 认证存储后端（`kxed-plugins`：`auth-redis`，`kxed`：`auth-redis` / `cluster-backends`）**：
  - 新增 `RedisAuthStore`，基于 `RedisPlugin` / `fred` 连接池完整实现 `AuthStore` 契约，原生兼容 Redis 与 Valkey（单机、哨兵与 Cluster 拓扑），按 `key_prefix`（默认取 `auth.redis_key_prefix` 或 `app.slug` / `kxed`）与守卫 `namespace` 两级隔离键空间。
  - 按主体维护带松弛 TTL 的辅助 Set 索引并自动清理过期成员（绝不使用 `KEYS *`），使用单键分布式锁串行化同主体签发/替换/撤销，并用单键 CAS 保证活动续期与 Cookie 改绑的并发安全。
  - 新增 `AuthBackendKind`（支持 `redis` 别名 `valkey`、`database` 别名 `sql`）、`AuthPlugin::with_redis` / `AuthGuard::with_redis` 与 `AuthPlugin::with_backend` / `AuthGuard::with_backend` 自动装配入口，并将 `auth-redis` 纳入 `cluster-backends`。

### 修复

- **多应用共享 Redis/Valkey 限流键隔离（`kxed-plugins`：`security-redis`）**：`SharedLimits` 与 `RateLimiter` 共享计数后端改为经 `AppConfig::redis_prefix("security:rate:")` 派生键前缀，配置 `app.slug` 后自动按应用隔离限流计数，未配置时保持 `kxed:security:rate:` 向后兼容。
- **可靠推送 Redis/Valkey Cluster `CROSSSLOT` 修复（`kxed-plugins`：`reliable-push-redis`）**：`RedisPush` 的 `seq_key` 与 `log_key` 统一增加带转义的同槽位 `{topic:<escaped>}` Cluster hash tag，避免多键 Lua 脚本在 Cluster 拓扑下触发 `CROSSSLOT`。
- **`kxed` facade feature 转发与 `settings-fly` 组合编译修复（`kxed`）**：补齐 `auth-sql`、`session-sql`、`state-machine-sql` 与 `settings-fly` 转发及对应 `Sql*Store`/`SettingsPage` 导出守卫，修复仅开 `settings` + `livecell-fly` 时的导出缺口与 `session` feature 缺失 `dep:percent-encoding` 的编译问题；同步补全内置 `./app about` 的 `FEATURES` 清单。
- **攒批写入多实例进程内预检（`kxed-core`、`kxed-plugins`：`batch-ingest`）**：新增 `ProcessLocalSurface::BatchIngest`（`"batch_ingest"`），`BatchIngestPlugin` 在选用 `memory` 后端时接入集群启动预检。

## [0.0.12-alpha]

### 新增

- **纯 Rust 后量子密码扩展与跨生态密码工具箱（`kxed-utils`、`kxed`）**：
  - 新增可选特性 `crypto-pq`（主包 `utils-crypto-pq`，纳入 `utils-all`），基于零 C 工具链依赖的 `fips203` / `fips204` 提供 NIST FIPS 203 `ML-KEM-768`（`MlKem768KeyPair` 等）、一键后量子信封 `pq_seal` / `pq_open`（ML-KEM-768 + BLAKE3 KDF + AES-256-GCM，带版本号、随机 Nonce 与敏感材料 `Zeroize`）以及 NIST FIPS 204 `ML-DSA-65`（`MlDsa65KeyPair` 等，支持带上下文签验）。
  - `kxed-utils`（`crypto` feature）新增 Laravel `Crypt` 字节级兼容（`LaravelCipher` / `LaravelCrypt`，支持 CBC Encrypt-then-MAC、GCM 与历史密钥轮换）、Python `Fernet`（`Fernet`，含 TTL 校验）、现代 AEAD（`aes128_gcm_*`、`chacha20_poly1305_*`、`xchacha20_poly1305_*`）、`SHA-384/512` / `HMAC-SHA384/512` / `HKDF-SHA512` 及显式 `legacy_` 前缀的遗留 `SHA-1` / `MD5` 互操作函数。
  - 收紧 `crypto-rsa` 安全护栏：`RsaPublicKey` 与 `RsaPrivateKey` 在生成及 PEM/DER 解析入口统一拒绝 `< 2048` 位弱密钥（返回 `CipherError::KeyTooWeak`），并在 `SECURITY.md` 补充全栈密码学清单（CBOM）与后量子迁移指引。
- **TLS 混合后量子密钥交换治理、握手可观测性与应用加密敏捷性（`kxed`、`kxed-core`）**：
  - `server.tls` 新增可选配置 `key_exchange_policy`（`hybrid_preferred` 默认 / `hybrid_only` / `classic`）：`hybrid_preferred` 在 `tls`（`aws-lc-rs`）下优先协商 `X25519MLKEM768` 并保留经典 ECDHE 回退；`hybrid_only` 强制 TLS 1.3 混合后量子密钥交换（在 `tls-ring` 构建或 `min_version = "1.2"` 时 fail-closed）；`classic` 仅保留经典 ECDHE。
  - 新增 Prometheus 指标 `kxed_tls_handshakes_total{protocol,version,key_exchange}`（`key_exchange` 取 `"hybrid_pq"` 或 `"classic"`），按实际协商的 TLS 版本与密钥交换组精确计数。
  - `config check` 在启用 `server.tls.enabled = true` 但构建于 `tls-ring`、`key_exchange_policy = "classic"` 或允许 TLS 1.2 时，输出非阻断后量子就绪提示（`hints`）。
  - `Crypto` 新增 `needs_reencrypt(&self, token: &str) -> bool` 辅助检测非当前加密版本或旧主密钥密文，便于业务读取后无感重加密迁移；`AppKey` 及密钥派生/解码缓冲全面接入 `zeroize` / `ZeroizeOnDrop` 内存清零。

## [0.0.11-alpha]

### 新增

- **新手首次跑通与预检诊断增强（`kxed-core`、`kxed`、`kxed-plugins`）**：
  - 内置 CLI `setup` 新增 `--keygen` 参数，安全生成 64 字节真随机 Base64 密钥并输出可直接追加至 `.env` 的 `KXED__APP__KEY=...`（与 `--startup` 互斥）。
  - 明文 HTTP（无 TLS 且非 `ForwardedHeaders` 反向代理）下启用 `session.cookie.secure = true` 或 `livecell.session_cookie.secure = true` 时，在 `config check` 的 `hints` 与 `debug` 构建启动日志中输出可操作提示，指导本地 HTTP 在 `config/environments/local/` 关闭 `secure` 或走 HTTPS，同时严格维持生产 fail-closed 默认值。
  - `PluginCapability` 新增静态 `HINT: Option<CapabilityHint>`，官方插件能力（`SessionCapability`、`DatabaseCapability`、`AuthCapability`、`RedisCapability` 等）在触发 `PluginError::MissingCapability` 时直接给出应注册的插件构造方式与对应 Cargo feature；服务启动日志 `kxed ready` 补充可点击的 `http_url` 与 `management_url`，未配置 `server.management.bind` 时管理路由告警附上 `KXED__SERVER__MANAGEMENT__BIND` 示例。
- **`doctor` 根因透明化与弱密钥拦截（`kxed-core`、`kxed-runtime`、`kxed-plugins`：`seaorm-*`、`kxed`）**：
  - `ErrorCause::summary` 与 `SeaOrmPlugin` 连接/健康检查失败保留脱敏后的结构化根因（如 `connection refused`、`authentication failed`、`database does not exist`、`timed out`，严禁泄露密码或连接串）；`./app doctor` 表格与 `--json` 直接展示可读根因及 `remediation` 修复建议，并在插件启动阶段失败时附带 `config_check` 静态配置预检摘要，避免后续检查全标 `UNKNOWN` 无从下手。
  - `AppKey::from_base64`（覆盖 `app.key`、`app.previous_keys`、`session.cookie.protection.key` 等）与 `fabric.psk` / `fabric.psk_accept` 新增全同字节、1..=4 字节短周期重复、单调递增及明显占位符模式校验，并在报错中直接附上密钥生成命令（`<app> setup --keygen` / `openssl rand`）。
- **过程宏诊断降噪与卫生修复（`kxed-macros`、`kxed-core`、`kxed-runtime`、`kxed-livecell`、`kxed`）**：
  - 将 `#[subscription]` 与 `#[query]` / `#[mutation]` 执行位置（`dispatch` / `task` / `resident`）的 `const assert!` 替换为 `#[diagnostic::on_unimplemented]` 专用 wfcheck trait（`SubscriptionOutput`、`PositionedOutput`，配合 `quote_spanned!`），在返回类型位置直接报出单点诊断，消除 200+ 行级联报错瀑布。
  - 为 `Resident`、`Procedure`、`ProcedureBind`、`PluginSet`、`ConfigSection`、`IntoRow`、`IntoClosure`、`IntoSchema`、`ResourceContract` 与 `LiveComponent` 补齐中文 `#[diagnostic::on_unimplemented]` 提示。
  - 修复 `#[derive(SettingsGroup)]` 改用 `parse_nested_meta` 精确解析 `#[serde(...)]` 属性（消除 `#[serde(default = "skip_default")]` 误杀），补齐 `r#` raw identifier `.unraw()` 与 `where` 子句拒绝校验；将 `#[dispatch]` 内部生成项收进局部作用域与 `const _: () = { ... };` 并全路径限定标准库类型，避免同名大小写冲突与 prelude 遮蔽。
- **HTTP 零配置浏览器默认 HTML 错误协商与 Livecell `FirstScreen` 闭环（`kxed-core`、`kxed`、`kxed-livecell`、`kxed-plugins`）**：
  - 未注册自定义 `HttpStage::ErrorPages` 时，对浏览器导航请求（`GET`/`HEAD`、`Accept` 明确偏好 `text/html` 且非 `/_rpc`/`/api`/`/_livecell`/运维路径）自动将非 HTML 4xx/5xx 响应（含维护 503、限流 429、超时 504、panic 500 与默认 404）渲染为统一样式的自包含明暗自适应 HTML 兜底页；API/XHR/JSON 请求保持原始 `AppErr` 结构零破坏。
  - `ResultView` 新增 `status_code(...)` 与 `full_page()`，`ResultStatus::Warning` 补充浏览器单色插画并支持 429/503 状态码胶囊与整页居中；Livecell `FirstScreen` 为 429/500/503/504 及根路径 `/` 无出口场景补原生刷新按钮，并经 `Layout::extra_head_tags()` 继承 `with_head` 注入的 favicon/meta。
- **TOTP 本地 SVG 二维码与确认重试状态保留、原生账户页一致化（`kxed-livecell`、`kxed-plugins`）**：
  - Fly TOTP 绑定页新增纯 Rust 零外部请求本地 SVG QR 码渲染；`totp-confirm` 输错一次性验证码后从会话保留态完整重绘二维码、`secret`、`uri` 与 `recovery_codes`，不再丢失登记信息。
  - 移除 `AccountPage::document` 的 `<body style="margin:0">` 内联样式迁入 `account-page.css` / `account-form.css`；`AccountInput` 补齐 `.helper(...)` 与密码字段可访问显隐切换（`.revealable()` / `.reveal_labels(...)` 及 `theme.js` 零内联脚本委托）。
- **Modal 独立滚动区、表单校验聚焦、快捷键作用域守卫与读屏/导航闭环（`kxed-livecell`）**：
  - `.kxed-modal-panel` 改为 `max-height` 弹性列布局（头尾固定、`.kxed-modal-body` 独立 `overflow-y: auto`）。
  - `affordances.ts` `shortcut()` 新增可编辑控件守卫（`input`/`textarea`/`select`/`[contenteditable]`/`trix-editor`）与顶层可见模态框作用域守卫。
  - Modal 自动输出 `data-livecell-validate-scope` 与 `data-livecell-validate`；`TreeSelect`/`PinInput`/`MaskInput`/`RichText` 补齐 `data-livecell-invalid-for` 与 `trix-editor` 焦点选择器；`ClientValidation` 监听 `livecell:validation` 自动滚动并聚焦首个 `[aria-invalid="true"]` 控件；`ui-state.ts` 补齐 `change` 脏监听。
  - 清理 `Layout::document` 与 `PanelLayout` 的双层嵌套 `<main>` 并新增跳过导航链接（`.kxed-sr-only-focusable` -> `#kxed-main-content`）；`Layout::with_base_path` 与 `PanelLayout::base_path` 输出 `data-livecell-base`，使 `nav-fallback.ts` 直接放行面板外原站链接。

### 修复

- **Livecell 暗色主题 WCAG 1.4.11 非文本对比度与状态区分（`kxed-livecell`）**：
  - 提升暗色 `--kxed-border`（`dark-2`，相对 `--kxed-surface` >= 3.5:1）、`--kxed-ring`（`blue-4`，>= 5.4:1）与文本框焦点光晕（`--kxed-focus-ring-shadow`），区分 `--kxed-disabled`（`dark-8`）与 `--kxed-surface`（`dark-6`），并加深暗色 `--kxed-shadow-*` 与表格固定列阴影。
  - 新增语义 `--kxed-tooltip-bg` / `--kxed-tooltip-fg` 修复 `Slider` 浮标暗色隐身问题；将 12 组图表序列暗色档位提亮至 `-4` 满足 `>= 3:1`；提升暗色 `--kxed-danger-text` / `--kxed-red-text` / `--kxed-pink-text` 至 `-3` 档位并校准 `.kxed-color-dark` 按钮暗色按压方向。
- **Modal / Drawer 统一模态栈与 Topbar 堆叠隔离（`kxed-livecell`）**：
  - 浏览器运行时新增 `ModalStack` 与 `body` 末端 `[data-kxed-portal]` 容器，打开态 SDUI `Drawer` / `Modal` 自动移入 Portal 脱离 `.kxed-panel-topbar`（`z-index: 50`）等祖先堆叠上下文封顶，并在 `Alpine.morph` 前后自动归位与恢复，统一维护背景 `[data-livecell-page]` 与下层弹窗的 `inert`、递进 `z-index` 与栈顶 `Escape` 响应；修复窄屏 `.kxed-query-filter` 与遮罩同 `z-index` 冲突。
- **Livecell 语言 Cookie 命名空间对齐与 RTL 布局修复（`kxed-livecell`、`kxed-plugins`：`livecell`）**：
  - `LivecellRuntime` 与 `livecell/locale.rs` 自动对齐 `I18nConfig.cookie_name` / `AppConfig::cookie_name("locale")`（`<slug>_locale`），读取时兼容回退 `kxed_locale`，写入使用生效命名空间 Cookie。
  - 将通知栈/色条/进出场位移、Switch 轨道拇指、Stat 图标、原生/自定义 Select 与 TreeSelect 下拉箭头、Tabs 滑动 ink 与方向键、Picker 视口翻转全部逻辑化修复 RTL 错位。
- **Livecell 首屏资产提速与缓存协商（`kxed-livecell`、`kxed-plugins`：`livecell`）**：
  - `Layout::document` 在默认未覆盖核心样式场景下折叠 18 份核心 CSS 为单份带内容哈希的 `style.css`（附 `data-kxed-bundle` 供前端去重）；同步前置脚本 `theme.js` 排在 `<link rel="stylesheet">` 之前输出防 FOUC，并补全 `ThemeSwitch` 全三档 `x-cloak`。
  - `/runtime.js` 与 `/style.css` 响应生成 `ETag` 并支持 `If-None-Match` -> `304 Not Modified`；`KxedAssetRegistry.install` 改为 `Promise.all` 并行预加载动态样式表并保持插入顺序。

## [0.0.10-alpha]

### 新增

- **Fly 后台平台化三件套：多应用切换器、`FeaturesPage` 与只读操作审计日志页（`kxed-livecell`、`kxed-plugins`：`livecell-fly`、`livecell-fly-seaorm`、`features`）**：
  - 侧栏多应用切换器：`kxed-livecell::fly` 新增 `AppLink` 与 `Panel::with_apps`，配合 `FlySsoConfig` 在侧栏顶部渲染应用切换下拉菜单，跨应用链接走浏览器整页跳转（不挂 `data-livecell-navigate`），非法 URL scheme 自动降级不可点击，未配置时零 DOM 变化。
  - `FeaturesPlugin` 内置 Fly 开关管理页：在 `features` + `livecell-fly` 组合下提供 `FeaturesPage` 与 `Features::list()`（未开 `livecell-fly` 时零额外依赖），对齐 `SettingsPage` 的 `Operators` 运维门禁，支持在线查看已声明功能开关与默认放量、按全局或范围覆写开关值，并自动绑定当前运维账号为审计 `Actor` 联动 `FeaturesPlugin::with_audit_log()` 记入 `kxed_audit_log`。
  - Fly 只读操作审计日志页：`kxed-livecell::fly::ops` 新增 `AuditLogSource`、`AuditLogFilter`、`AuditLogRecord` 与只读 `ops::AuditLogResource`，`kxed-plugins` 提供 `ops.audit_log.*` procedure 与 `SeaOrmAuditLog`（由 `FlyAccountPlugin::seaorm` 自动注入 `AppState` 并在 `FlyPanels::audit_log()` 暴露），直接读取已有 `kxed_audit_log` 表支持按 `kind` / `entity` / `actor_id` 筛选游标分页与脱敏字段摘要展示。
- **多语言前端词库导出、`i18n check` CI 门禁与开发态热重载（`kxed-i18n`、`kxed-plugins`：`i18n`）**：
  - `Catalog` 与 `I18n` 新增 `export_prefix(locale, prefix)`（及 `I18n::export_prefix_for(locale_tag, prefix)`），按回退链补全缺失语种并仅导出无外部 `$var` 变量的纯静态格式化文案，供前端 JS 安全消费且不污染缺 key / 格式化错误指标；`Catalog` 新增 `replace_from` 支持原子替换底层静态词库快照。
  - `kxed-i18n` 新增纯函数完整性校验器 `check_catalog_integrity` 与 `I18nIntegrityReport`（含 `SyntaxIssue`、`LocaleKeyIssue`、`PlaceholderMismatch`），全面检查 `.ftl` 语法错误、重复 key 以及相对默认语种的缺 key、多余 key、空值与 `{$var}` 占位符变量集一致性；`I18nPlugin` 内置离线 CLI 命令 `./app i18n check [--dir <DIR>] [--json]`，发现问题时以非零退出码直卡 CI。
  - `I18nConfig` 新增可选 `i18n.auto_reload`（默认 `false`），开启时基于 OS 原生文件事件驱动（`notify`）监听 `i18n.dir` 与 `[i18n.sites.*].dir` 的 `.ftl` 变更并防抖原子热重载，语法错误仅记录 `warn` 并保留上一份有效词库。
- **静态资源内容指纹、`asset_url()` 与轻量 PWA 辅助（`kxed-core`、`kxed`、`kxed-plugins`：`templates`）**：
  - 新增 `kxed_core::AssetManifest` / `kxed::http::AssetManifest`；`static-files` 启动自动扫描挂载目录生成 8 位 `blake3` 指纹表并注入 `AppState`，请求命中 `?h=<8hex>` 时对 2xx/304 下发 `Cache-Control: public, max-age=31536000, immutable`。
  - `TemplatesPlugin` 新增 `with_asset_manifest` 与模板内建函数 `asset_url(path)`；同时配置 `EmbeddedTemplates` 与磁盘 `templates.dir` 时，开启 `templates.auto_reload = true` 且磁盘目录存在时开发态优先读磁盘、生产态自动回退嵌入式模板。
  - 新增 `kxed::http::pwa` 模块（`WebManifest`、`ManifestIcon`、`service_worker_response`），支持 `application/manifest+json; charset=utf-8`、弱 `ETag` 与 304 协商。

### 修复

- 清理全仓 `crates/` 下 26 处 `Atomic::fetch_update` 废弃告警，统一替换为兼容 MSRV 的 `compare_exchange_weak` CAS 循环，实现零 deprecated warning 编译。

## [0.0.9-alpha]

### 新增
- **Fly 跨应用统一登录态 / SSO（`kxed-plugins`：`livecell-fly`、`session`）**：
  - 新增 `FlySsoConfig`（挂载在 `[fly.accounts.sso]`，支持 `FlyAccountPlugin::with_sso` 与 `FlyDatabaseAccountPlugin::with_sso`），提供 `enabled`、`cookie_name`、`cookie_domain`（兼容 `.example.com` 与 host-only）、`session_namespace`、`login_url`、`allowed_redirect_hosts` 与 `shared_key`。
  - `SessionPlugin` 与 `SqlSessionStore::with_namespace`、`RedisSessionStore` 及 AEAD Cookie-Session 协同支持跨不同 `app.slug` / `app.key` 的多应用登录态漫游；子站未登录自动 302 跳转至 `login_url` 并附带白名单校验后的 `next`，恶意外部 `next` 返回 `400 Bad Request`；未启用时 100% 零破坏。
- **Livecell `data-livecell-navigate` 跳出面板自动降级（`kxed-livecell`：`browser` / `assets/runtime.js`）**：
  - 当 `[data-livecell-page]` 声明 `data-livecell-base` 面板根前缀时，目标 `pathname` 越界直接放行浏览器整页跳转；当 `navigate` 收到非 Livecell 片段响应（普通 SSR HTML、XML/Sitemap、缺少 Livecell 标记的 JSON 或路由 `not_found`）时自动降级调用 `window.location.assign(targetHref)`，不再静默吞错。
- **多语言与图片 Sitemap 扩展、SecurityPlugin 本地/HTTP 调试优化与显式语种翻译接口（`kxed`、`kxed-plugins`：`security`、`kxed-i18n`）**：
  - `kxed::http::sitemap` 新增 `SitemapImage`（`loc`/`title`/`caption`/`geo_location`/`license`）与 `SitemapUrl::image`/`images`/`alternates`，按需动态拼装 `xmlns:xhtml` 与 `xmlns:image` 四种命名空间组合并精确计入 50 MiB 分片预算；`SitemapWriter` 与 `SitemapIndexWriter` 新增 `.with_stylesheet(href)` 注入 XSL 样式表；`SitemapWriter::push_localized_cluster` 一键输出整组互链 `<url>` 及完整 `xhtml:link`（含 `x-default`）。
  - `SecurityPlugin` 实现 RFC 6797 协议感知 HSTS（默认仅在真实 TLS 或受信任代理 `X-Forwarded-Proto: https` 响应下发，新增 `security.headers.hsts_on_http` 默认 `false` 供显式开启）；新增 `CspPreset`（`Strict`/`Ssr`/`Miniapp`）、配置项 `security.headers.csp_preset` 与 `SecurityPlugin::with_csp_preset(...)`，显式 `content_security_policy` 优先，未配置保持 `Strict` 零破坏。
  - `kxed_i18n::I18n` 新增 `t_for(locale, key)` 与 `t_for_with(locale, key, args)`，按字符串 BCP 47 标签自动解析并安全回退默认语种，方便 Webhook、多语种 Sitemap 与后台任务直接调用。
- **多 kxed 应用内网双向对等互联插件（`kxed`、`kxed-plugins`：`mesh`）**：
  - 新增 `MeshPlugin`、`MeshCapability`、`AppCtxMesh`（`ctx.mesh()`）、`MeshClient`、`MeshPeerClient`、`MeshStream`（含 `MeshStreamSender` / `MeshStreamReceiver`）、`MeshConfig` / `MeshPeerConfig`、`MeshCaller`、`MeshDirection`、`MeshPeerInfo`、`MeshBroadcastReport` / `MeshBroadcastFailure` 与 `MeshError`。
  - 在默认 `/_mesh/v1`（子协议 `kxed-mesh-v1`）单条全双工对称多路复用 WebSocket 上同时承载同步 RPC（`with_call_handler` / `call`，带超时与 drop 取消传播）、异步通知与确认（`with_notify_handler` / `notify` / `notify_ack`）、全实例扇出（`broadcast_all`）与信用背压双向实时流（`with_stream_handler` / `open_stream`），建链后正反向完全对等。
  - 内置 `blake3` keyed-MAC 双向握手、60 秒时钟窗口、`allow_peers` 白名单与 `previous_psks` 无停机密钥轮转；联动 `Plugin::begin_drain` 广播 `Drain` 控制帧实现滚动排水切流，并在断线时按 `reconnect_backoff` 轮询指数退避重连。
- **多 Host 路由与多套 I18n / 模板分层隔离（`kxed-core`、`kxed`、`kxed-plugins`）**：
  - `kxed-core` / `kxed::http` / `kxed::prelude` 新增 `SiteTemplatePolicy`（`namespace`、`error_pages`、`is_empty`、`merge_overlay`），扩展 `SiteLocalePolicy.catalog` 与 `SitePolicy` 链式方法 `with_template_namespace`、`with_error_pages_dir`、`with_locale_catalog`（支持 Host 与路径前缀策略叠加），并新增 `AppCtx::site_policy()`。
  - `templates` 插件新增 `SiteTemplatesConfig`（`[templates.sites.<namespace>]` 的 `dir`、`error_pages`、`fallback_to_default`）与 `TemplatesPlugin::with_site_dir` / `with_site_embedded` / `with_site_fallback`，新增 `Templates::render_for_site` / `render_block_for_site`（常规渲染自动感知请求 `SitePolicy.template.namespace`，兼容 `templates-autoreload`），`HttpStage::ErrorPages` 支持按站点品牌错误页目录逐级回退，请求上下文中间件前置至 `HostDispatch` 之前覆盖全部域名路由树。
  - `i18n` 插件新增 `SiteI18nConfig`（`[i18n.sites.<catalog>]`）、`I18nPlugin::with_site_dir` / `with_site_catalog`、`SiteI18n` 与 `AppCtxI18n::site_i18n` / `i18n_for_site`，扩展 `LanguageSetup::with_site_catalogs` / `site_catalog` 与 `RequestLanguage::catalog_name`；`RequestLanguage`、模板内建 `t()` 与 `SiteI18n` 共用按 `[locale, fallback, en]` 站点优先交错回退全局词库及 `i18n-db` 动态覆盖的查词策略。
  - `I18nConfig` 新增可选 `cookie_name`（未配置时自动按 `app.slug` 派生 `<slug>_locale`，解析请求时未命中自动兼容回退旧 `kxed_locale`）；`RequestLanguage` 新增协议感知的 `switch_cookie_auto(&self, tag)`，按当前请求是否 HTTPS 自动设置 `Secure` 属性。
- **多实例长任务滚动预排空与协作交还原语（`kxed-runtime`、`kxed`）**：
  - `TaskCtx` 新增 `is_draining()`、`drain_token()` 与 `yield_for_handoff(&checkpoint)`：与业务 `TaskHandle::cancel()` 严格解耦，在优雅停机或任务预排空时保存检查点并返回 `503 task_handoff_draining`，调度器随即零延迟释放租约退回 `Queued`，供其他存活实例秒级续跑且不消耗业务 `attempt` 重试次数（连续交还达 `MAX_HANDOFFS` 后回落 `RetryPolicy`）。
  - `TaskService` 新增 `begin_task_drain()`、`is_task_draining()`、`in_flight_tasks()`、`task_drain_status()` 与状态快照 `kxed_runtime::task::TaskDrainStatus`，内网管理端口（`server.management.bind`）同步暴露 `GET /drain/tasks` 与 `POST /drain/tasks` 支持两阶段滚动预排空。
- **全框架统一应用级前缀与 Cookie 管理（`kxed-core`、`kxed-i18n`、`kxed`、`kxed-plugins`）**：
  - `AppConfig` 新增 `app.name`（trim 后 1..=128 字节）与 `app.slug`（1..=32 字节 `[a-z0-9_]`，首尾非 `_`）并纳入 `cluster_consistent`；新增 `slugify_app_name`（纯 ASCII 规范化、中英混合与纯非 ASCII 拼 8 位 blake3 哈希防同域碰撞）、`is_valid_app_slug`、`format_cookie_name`（保持 `__Host-`/`__Secure-` 置顶）、`format_prefixed_name`、`MAX_APP_NAME_BYTES`、`MAX_APP_SLUG_BYTES`，以及 `AppConfig::effective_slug`/`cookie_prefix`/`cookie_name`/`namespace`/`prefixed_key`/`redis_prefix`。
  - `Cookies` 新增 `prefix`、`prefixed_name` 与 `scoped() -> ScopedCookies`（自动拼接应用前缀且不破坏既有明文/签名/加密方法）；`kxed-i18n` 新增 `cookie_locale_named` / `locale_set_cookie_named`，`LanguageSetup` 新增 `with_cookie_name` / `cookie_name`。
  - 统一将默认 Cookie 名（Session `<slug>_session`、i18n `<slug>_locale`、维护绕过 `<slug>_maintenance`）与默认 Redis/Task 存储命名空间（`tasks.storage.namespace`、`session` Redis 前缀、`cache.redis.prefix`、`otp.key_prefix`、`state_machine.redis_key_prefix`、`reliable_push.key_prefix`、`batch_ingest.redis_key_prefix`）接入 `app.effective_slug()`，显式配置优先、未配置保持原默认值 100% 向后兼容。
- **AEAD 加密无服务端 Cookie-Session 后端（`kxed-plugins`：`session`）**：
  - `SessionBackendKind` 新增 `Cookie`（`session.backend = "cookie"`）：复用 `Crypto`（AES-256-GCM）加密载荷，域隔离前缀与 Cookie 名 AAD 绑定，强制校验 `exp` 并支持 `app.previous_keys` / `session.cookie.protection.previous_keys` 平滑轮换重加密。
  - 启动期强制校验密钥存在并拒绝显式 `plaintext`/`signed`；`max_record_bytes` 默认收窄为 `2048`（显式上限 `2800`）并实施 3800 字节密文与 4096 字节 `Set-Cookie` 硬护栏；`SessionError` 升级为 `#[non_exhaustive]` 并新增 `RecordTooLarge`（500 `session_record_too_large`）与 `Unsupported`（500 `session_unsupported`），未修改 GET 零 `Set-Cookie`、5xx 保 Flash。

### 变更
- 官网新增可运行的 REST / RPC 对照演示和独立插件目录。教程按任务查找，快速上手共用同一路线，案例按可体验的成果展示。修复首次搜索容易收起、多租户演示入口和部分旧文档地址。
- 官网首页首屏展示同一可执行文件如何部署到单实例和集群，紧接可运行的请求演示，并统一下方各章间距。

## [0.0.8-alpha]

### 新增

- **SEO / AIO / GEO 原语与 CSR SPA 首屏 `<head>` 注入（`kxed-core`、`kxed`）**：
  - `kxed::http` 新增 `accepts_markdown` 内容协商判定、`HeadPreload`、扩展 `OpenGraph`（`image_alt`/`image_width`/`image_height`/`published_time`/`modified_time`），以及 `PageHead` 的 `markdown_alternate`、`preload` 与 `json_ld_breadcrumbs` / `json_ld_article`（`ArticleJsonLd`） / `json_ld_faq` / `json_ld_software`（`SoftwareJsonLd`）辅助方法。
  - 新增 `kxed::http::seo` 模块：`RobotsTxt`（含 `AI_TRAINING_BOTS` / `AI_SEARCH_BOTS` 预设）、`LlmsTxt` / `LlmsSection` / `LlmsLink` / `strip_html_comments`、`EtaggedMarkdown` / `llms_response`（blake3 弱 `ETag` 与 `If-None-Match` 304）、`XRobotsTag` 中间件，以及 `SpaHeadInjector` / `SpaInjection` / `inject_spa_html`（替换 `<!--kxed:head-->` 与 `<!--kxed:state-->` 并安全转义初始态）。
- **PHP/Blade 风格多语言模板 SSR 与官方插件桥接（`kxed-plugins`：`templates`）**：
  - 自动注入请求级 `kxed` 只读上下文（`kxed.path`、`kxed.locale` / `kxed.dir` / `kxed.is_rtl` / `kxed.locales`、脱敏 `kxed.user`、只读 `kxed.csrf_token` / `kxed.flash` / `kxed.old`）与内建函数 `t()`（兼容 `i18n-db` 动态覆盖）、`csrf_field()`、`route()`、`is_authenticated()`、`has_role()`、`has_permission()`、`can()`、`feature_enabled()`，并提供 `TemplatesPlugin::with_request_context` 通用扩展点。
  - 新增 `EmbeddedTemplates` / `TemplatesPlugin::with_embedded*` 单二进制嵌入式模板、`TemplateFormErrors` 表单校验错误聚合助手，以及 `AppCtxTemplates::render_template_block` / `Templates::render_block` 局部块刷新。
- **官网 SEO 与 GEO 标杆落地（`examples/site`）**：
  - `/robots.txt` 与 `/llms.txt` / `/llms-full.txt` 接入 `RobotsTxt`、`LlmsTxt` 与 `EtaggedMarkdown`（带 blake3 `ETag` / 304）；`/sitemap.xml` 为全部页面附带稳定 `<lastmod>`。
  - 新增单篇文档 `Accept: text/markdown` 内容协商与 `/docs/.../*.md` 镜像直出（剥离内部注释并带 `Vary: Accept`、`Link: <canonical>; rel="canonical"` 与 `ETag`）；首页、文档页、FAQ 页与 404 页接入 `PageHead` 输出对应 JSON-LD、`<link rel="alternate" type="text/markdown">` 与 `noindex, follow`。

## [0.0.7-alpha]

### 新增

- **邮箱完整客户端与多账号/XOAUTH2 支持（`kxed`、`kxed-plugins`：`mail`、`mail-imap`、`mail-pop3`）**：
  - 扩展 `mail` 支持 `MailAuth`（`None`/`Password`/`OAuth2`）、`MailAuthMechanism::Xoauth2` 与运行时动态多账号 `MailAccountConfig` / `Mailer::connect(&account)`。
  - 新增按需隔离特性 `mail-imap`（IMAP4rev1：IMAPS/STARTTLS、`LOGIN`/`XOAUTH2`、邮箱列举、增量 `UID` 拉取与 `UIDVALIDITY` 变更检测、`RFC822.SIZE` 防炸弹预检、标记/移动/删除、`IDLE` 推送与 `ImapFake`）与 `mail-pop3`（POP3：POP3S/STLS、`USER/PASS`/`AUTH XOAUTH2`、`STAT`/`LIST`/`UIDL`/`TOP`/`RETR`/`DELE`/`RSET`、`UIDL` 增量拉取与 `Pop3Fake`），全链路走 `rustls + ring`（零 OpenSSL / `native-tls` 依赖）。
  - 新增共享入站解析模块 `mail::inbound`（`InboundMail`、`InboundAttachment`、`InboundInlineAsset`、`InboundMailLimits`），支持常见字符集转 UTF-8 与 `object-store` 附件直存。

## [0.0.6-alpha]

### 新增

- **多 SPA 路由托管与伪静态回退（`kxed`、`vite-plugin`）**：`static_files` 新增 `spas` 多 SPA 路由配置与 `clean_urls` / 扩展名伪静态回退；`vite-plugin` 支持非根 `base` 子路径多 SPA 开发代理并同步补充官网与教程说明。
- **构建产物清理命令（`xtask`）**：优化工作区 Rust 调试信息配置并新增 `cargo xtask target-gc` 清理陈旧构建产物。

### 修复

- **Procedure 跨传输与客户端一致性（`kxed-runtime`、`kxed-plugins`）**：
  - 将鉴权、暴露面、角色权限、`recent_auth` 与限流准入统一提前至输入反序列化之前（覆盖 REST、`/_rpc`、WS、JSON-RPC、MCP 与 gRPC 共享入口）。
  - WebSocket、TCP、JSON-RPC、gRPC 与 MCP 统一强制 `rpc.min_api_version` 426 门禁。
  - HTTP REST GET 与 `POST /_rpc/{name}` 可靠订阅支持 `Last-Event-ID` 断线续订与空重放游标去重；内建 JS/TS 客户端同步解析 SSE `id:` 并在重连时大小写无关地覆盖 `Last-Event-ID` 请求头。
  - 区分省略入参与显式 JSON `null`，对全可选 / `#[serde(default)]` 结构体入参跨传输一致补齐默认值；TS/浏览器客户端对 `undefined` 发送真正空体或省略 WS `input` 字段。
  - `GrpcProceduresPlugin` 合并 `allOf`（`Found<E> + Input`）并为 `WithId` 绑定 `id` 及可省略非 repeated 字段启用 `proto3_optional` 存在性，保留非 `Option` 零值、64 位整数与 `Option<Vec<T>>` 缺席 `None`。
  - MCP 平铺模式保留可读文本并在 `structuredContent.error` 输出结构化错误码/字段违例/重试提示；治理模式批量 `execute_tools` 保留每个任务签名首个隐式条目的 legacy `Idempotency-Key` 并为同签名后续隐式条目派生独立键；修正 `RPC-JSONRPC.md` 二次确认请求头为 `X-Password-Confirmation`。
  - TypeScript、Java 与 PHP 生成客户端均导出 `idempotent` 元数据；Java（`CallOptions` 重载）与 PHP（可选 `$headers` 参数）支持逐次透传请求头。
- **Livecell SDUI 与 Fly 通用资源一致性（`kxed-livecell`、`spreadsheet`）**：
  - `NumberInput`、`TextInput`、`Slider` 与 `DatePicker` 声明的范围/长度/步长/禁用日期约束同步接入服务端 `Validator` 与客户端提交校验，并保持控件可达 clamp 边界一致。
  - `EditPage` 保存成功后清理 `field_store` 并以服务端完整回读记录更新基准，持久化成功但回读失败时清空草稿与未保存标记、阻止误再写并提供显式只读刷新路径；乐观锁编辑页重挂保留草稿并校验原始版本凭据。
  - `ListPage` 批量动作报错后刷新列表、清除选择与恢复快照；新增 `ResourceError::with_bulk_report`、`SeaOrmStore::bulk` 显式报告路径（保留原 `StoreError::Database` 形态）与 `"$kxed_bulk_report": true` 显式回执协议；接入 `ListPage` 表格行内编辑（复用表单校验、脱水、嵌套路径与列表快照乐观锁，拒绝只读/脱水排除字段）。
  - CSV / XLSX 导入继承 `ResourceContract::blank_form()` 默认值，模板结合 `blank_form()` 上下文输出静态与条件必填标记；记录级与操作级 `ResourceErrorKind::Denied` 首屏统一返回 HTTP 403。
- **配置、StaticFiles 与授权边界一致性（`kxed-core`、`kxed`、`kxed-plugins`）**：
  - `serve` 在 `KXED_LOG_FORMAT` / `RUST_LOG` 无效时退出 78，与 `config check` / `config show` 一致。
  - `ConfigLoader::with_section_default` 在 `config show --all` 与 `cluster_consistent` 指纹中一致生效；`config show` 展示 `App` 单值 Builder 覆盖并修正 `App::ws_bind` 注释键名。
  - `static_files` Multi-SPA 遇异常 `Host` 返回 400 且复用 `kxed_core::accepts_html` 判定 HTML 协商；`AuthorizationConfig::is_public_path` 对齐 `AuthorizationService::is_public_path` 编码路径校验并明确纯路径 API 的 `GET` 边界。

## [0.0.5-alpha]

### 前后端集成、Procedure 工具链与通用游戏框架

- **Vite 集成插件与静态 SPA 同源托管（`kxed`、`kxed-plugins`、`examples/web-spa`）**：新增 `crates/plugins/assets/vite-plugin` 与 `./app vite plugin` 命令，自动代理后端路由、实时监听变更并重新生成客户端；`static_files` 新增 `spa` 同源托管选项，配套新增 `examples/web-spa` 前后端分离示例（覆盖 Cookie 会话、WS 订阅与同源托管）。
- **离线 `rpc describe` 与 `rpc ts` 增强（`kxed-runtime`、`rpc-ts`）**：新增离线 `rpc describe` 子命令，无需启动进程即可导出契约描述；`rpc ts` 支持通过 `-` 输出到标准输出，并新增 `--int64` 选项控制 64 位整数在 TypeScript 中的类型映射。
- **`draw` 可插拔熵源（`draw`）**：为 `kxed::plugins::draw` 新增可插拔 `EntropySource` 抽象，允许在默认 CSPRNG 之外注入确定性或外部硬件/链上熵源。
- **通用前端游戏框架（`packages/game-framework-{core,pixi,web}`）**：新增面向 Web 与跨平台游戏的 3 个独立 npm 包并发布至 GitHub Packages：`@stringke/game-framework-core`（SolidJS 响应式游戏核心原语）、`@stringke/game-framework-pixi`（PixiJS 8 / Spine 4.2 / GSAP 2D 渲染与动画框架）与 `@stringke/game-framework-web`（SolidJS 通用游戏 WebUI 外壳、舞台桥接、浮层与 HUD 组件）。

## [0.0.4-alpha]

### 核心协议、多站点策略与底座健壮性

- **前置多站点策略与泛域名路由（`kxed-core`、`kxed`、`session`、`security`）**：新增 `SitePolicy` 前置请求策略（含 `SiteSessionPolicy`、`SiteSessionCookieOverride`、`SiteSameSite`、`SiteSecurityPolicy`、`SiteCsrfPolicy`、`SiteLocalePolicy`）、`RawRequestUri` 未解码原始 URI 提取器与 `HostCaptures` 主机参数提取器；`Router` 新增 `hosts`、`host_pattern` 泛域名匹配与 `host_redirect`；`SessionPlugin` 支持 `Partitioned`（CHIPS）Cookie 属性、`Stateless` 零 Cookie 无状态模式及按 Host 覆写；`SecurityPlugin` 支持按 Host 追加 CSP `frame-ancestors` 及 iframe 同步器令牌 CSRF 模式。
- **底座健壮性与性能修复**：`spreadsheet` 改为真流式分批读写消除整表入内存瓶颈；`rollups` 与 `cache` 补齐分布式写锁后台续租与 TiDB 会话快照复位护栏；`seaorm` 新增 `FoundOf<E, C>` / `FoundWithTrashedOf<E, C>` 具名数据库连接绑定；`batch-ingest-redis` 改用原子 Lua 批入队并补齐 `DeadLetterPolicy` 死信分类策略；`device` 支持 64 MiB 规则流式热重载与 16 分片 LRU 缓存；`rpc-jsonrpc` 批量请求派生确定性子幂等键；`livecell::document` 新增结构化 `HeadTag` 彻底清理 HTML 字符串反解析。

### 认证解耦、独立 OTP 缓存插件与第三方登录

- **`AuthPlugin` / `Fly` 账户体系解耦（`auth`、`livecell-fly`）**：`AuthPlugin` 默认不再强绑 `kxed_users` 内建密码表，仅在显式 `.with_accounts()` 或挂载 `AccountApiPlugin` 时暴露密码登录与账户接口；`RecentAuth` 升级为凭证无关通用重认证原语；新增身份无关三维防撞库 `AuthRateLimiter`；`Fly` 管理后台登录与账户契约全面支持无密码与外部身份登录。
- **独立通用一次性验证码插件（`otp`）**：新增独立于认证的 `OtpPlugin` / `OtpService`（`ctx.otp()?`），默认基于 `CachePlugin` 实现 `CacheOtpStore` 并开放 `OtpStore` 扩展契约，支持纯数字、大小写字母数字、自定义字符集与长度、高熵 URL 令牌五种 `OtpFormat`，采用 CSPRNG 拒绝采样、域隔离加盐 SHA-256 摘要、冷却限频、错误锁定与并发防双花。
- **OAuth2 / OIDC 与第三方身份绑定（`auth-oauth`）**：新增 `OAuthClient`（授权码流 + PKCE + `state`/`nonce` 防重放）、基于 `ArcSwap` 的单飞 `JwksCache`、移动端 ID Token 直换、Telegram Login Widget 验签与 `OAuthIdentityStore` / `SqlOAuthIdentityStore`（严防未验证邮箱自动合并接管与解绑最后一个登录因子自锁）。

### 国际化全链路、SEO 整页缓存与对象存储/推送扩展

- **国际化全链路与动态翻译覆盖（`i18n`、`i18n-db`、`seaorm`、`livecell`）**：为 `Locale` 补齐 `TextDirection`（LTR/RTL）并全链路同步至 Livecell 页面、错误页与浏览器端 `locale.ts`（同步修复 Bidi 隔离）；`Router` 新增 `localized_routes` 与 `localized_root_redirect` 路径语言前缀路由；新增 `i18n-db` 动态翻译覆盖表（`DynamicTranslations` + `OverlayCatalog` + `ArcSwap` 热切换与跨节点广播）；SeaORM 新增泛型多语言列 `Translatable<T>`。
- **SEO 元信息、防投毒整页缓存与流式 Sitemap（`kxed-core`、`cache-http`、`templates`、`livecell`、`kxed`）**：新增跨模板与 Livecell 共享的 `PageHead`（OpenGraph、TwitterCard、多语言 `hreflang` 与防注入 `json_ld`）；新增 `cache-http` 防投毒匿名整页响应缓存中间件 `ResponseCacheLayer`（单飞防击穿 + ETag 304）与 Livecell `cacheable_page`；新增流式自动分片 `kxed::http::sitemap::{SitemapWriter, SitemapIndexWriter}`。
- **对象存储 Multipart 透传与 TUS 1.0 断点续传（`object-store`、`object-store-tus`）**：`ObjectStoreClient` 开放 `multipart_store()`、`is_read_only()` 与 `SignedUrlOptions`；新增 `object-store-tus` 实现 TUS 1.0.0 断点续传服务端（`OPTIONS`/`POST`/`HEAD`/`PATCH`/`DELETE`、`creation`/`termination`/`checksum`、`CacheTusSessionStore` 分布式锁与乐观锁、小文件自动单次 `put` 退化及 `sweep_expired` 孤儿清理）。
- **通知投递结局扩展与 Web Push / FCM 通道（`notify`、`notify-webpush`、`notify-fcm`）**：`NotifyChannel::deliver_outcome` 新增 `ChannelOutcome::{Delivered, Dropped, RetryAfter}`，使失效订阅与设备令牌自动丢弃不进死信并支持上游 `Retry-After` 精确退避；新增纯 `ring` 实现的 `WebPushChannel`（RFC 8292 ES256 VAPID + RFC 8291 `aes128gcm` + 公网防 SSRF）与 `FcmChannel`（FCM HTTP v1 + RS256 Service Account `ArcSwap` 单飞令牌缓存）。

### Livecell 全自定义表单控件与官网体验改进

- **SDUI 全自定义表单控件（`kxed-livecell`）**：全仓消除依赖浏览器原生弹窗/样式的表单输入控件，将 `Select`（含表单、分页、表格筛选、可编辑列与 Fly Token 有效期）、`DatePicker`、`DateTimePicker`、`TimePicker`、`RangePicker`、`ColorPicker`、`Slider` 与 `NumberInput` 统一升级为风格一致的自研自定义浮层与交互控件。
- **手机号掩码输入与组件展厅体验修复（`kxed-livecell`、`examples/site`）**：修复手机号 `MaskInput` 掩码模板导致无法输入数字的缺陷并优化掩码退格交互；修复官网 `/components#<id>` 锚点直达、左栏高亮、分类筛选自动展开及卡片 `overflow` 裁切弹出浮层的问题。

## [0.0.3-alpha]

### Layer 0 通用工具库与核心协议增强

- **独立工具与纯算法包（`kxed-utils`）**：新增 Layer 0 零运行时依赖 crate 并经 `kxed::utils` 重导出，默认 `default = []`，内置编解码（`codec`）、时间分桶（`time`）、文本清洗与公式注入防护（`text`）、排序/去重/分批（`algo`）、指数退避与抖动（`retry`）、CIDR 与私网地址判定（`net`）及敏感字段脱敏（`redact`）；压缩、对称/哈希密码学、RSA、ULID/UUIDv7 与图算法分别通过 `utils-compression`、`utils-crypto`、`utils-crypto-rsa`、`utils-id`、`utils-algo-graph` 及 `utils-all` 按需开启，工作区同步收敛为 13-Crate 6 层拓扑。
- **域名隔离路由树（`Router::host` / `Router::host_from_config`）**：支持按规范化 `Host` 头与 HTTP/2 `:authority` 隔离不同域名路由树，命中已注册 Host 的请求绝不回退默认路由树，并在 `./app routes` 中展示对应 Host 绑定列。
- **Livecell `JsIsland` 桥接与新内联图表（`kxed-livecell`）**：新增 `JsIsland` 生命周期桥接组件与 `window.$kxed.registerIsland` 严格 CSP 前端挂载接口，支持无缝托管外部可视化或画布组件；`ChartWidget` 新增纯服务端 SVG 漏斗图（`ChartKind::Funnel`）与二维热力图（`ChartKind::Heatmap`）。
- **Fly 管理后台个人 API Token 自助页（`livecell-fly`）**：在后台个人中心内置白名单 ability 校验、一次性明文展示、防模拟登录越权与 `kxed_audit_log` 审计联动的个人 API Token 自助签发与吊销页面。

### 新增官方插件与高吞吐原语

- **SeaORM 强类型增量预聚合引擎（`rollups`）**：提供 `RollupKey`、`RollupSlice`、`RollupMeasures` 派生宏与双账本迁移，在 TiDB（`AS OF TIMESTAMP`）、PostgreSQL / MySQL（`REPEATABLE READ READ ONLY`）与 SQLite 一致只读快照内重算变更切片并按逐格 Diff 写入净变化行，在单一全局水位线 `ReportCutoff` 原子发布；内置多实例防脑裂写锁、抗压拆批与 3 次连崩熔断、跨服务增量事实流 `FactFeed` / `SinceCursor`、6 条运维命令（`rollups status/run/check/worker run/refresh/crash reset`）及配套可实跑教程 [增量预聚合](docs/guide/30-rollups.md)。
- **CSV / XLSX 全链路导入导出（`spreadsheet` / `spreadsheet-xlsx`）**：基于纯 Rust 零 C 依赖方案（`calamine` 与 `rust_xlsxwriter`）提供统一 `TabularSchema` 驱动的标准模板导出、表头别名映射、公式注入防护、Zip Bomb 预检、`AllOrNothing` / `PartialCommit` 事务落库、可修改重传错误行回执、游标分页流式导出、SeaORM 强类型导入、异步大表编排及 Fly 管理后台可插拔导出/导入集成。
- **SMTP 邮件与通知通道（`mail`）**：基于 `lettre`（仅启用 rustls `ring`，无 OpenSSL 与 `aws-lc-rs` 依赖）提供 `MailPlugin`、`Mailer`、单测替身 `MailFake`、`object-store` 附件流式拉取及 `NotifyPlugin` 的 `SmtpChannel`。
- **JSON-RPC 2.0 双向桥接与 MCP 后台治理模式（`rpc-jsonrpc` / `rpc-mcp`）**：为 `#[query]` 与 `#[mutation]` 扩展 `group`、`risk`、`dry_run` 属性及 `ctx.is_dry_run()`、`ctx.expected_version()`；新增 `JsonRpcPlugin` 与 `JsonRpcClient` 双向桥接；为 `McpPlugin::with_governance_mode()` 增加 `search_tools` / `execute_tools` 两步发现、高风险 dry-run 预览与 SeaORM `#[lock_version]` 乐观锁冲突结构化提示。
- **客户端设备识别与规则热更新（`device` / `device-update`）**：提供零新增外部 crate 的 User-Agent 与 Client Hints 解析、国产机型与 WebView 识别、LRU 缓存以及 SHA-256 校验原子热更新。
- **高吞吐通用攒批管道（`batch-ingest` / `batch-ingest-redis`）**：提供按条数、字节与时间三触发刷新、Reject / Wait 双背压策略、Poisoned 毒丸二分隔离、优雅停机零丢数排空以及已并入 `cluster-backends` 的 Redis Streams 集群后端。

## [0.0.2-alpha]

### 架构与依赖收敛

- **12-Crate 极简包结构**：将工作区从 50 个可发布 crate 收敛为 6 层 12 个核心发布包（`kxed-chitchat`、`kxed-fred`、`kxed-sea-orm`、`kxed-duration`、`kxed-i18n`、`kxed-sea-orm-migration`、`kxed-macros`、`kxed-core`、`kxed-livecell`、`kxed-runtime`、`kxed-plugins`、`kxed`），大幅简化发布拓扑与依赖管理。
- **全量 Feature 按需隔离**：`kxed-runtime`（6 大运行时能力）、`kxed-livecell`（engine / SDUI / Fly）、`kxed-macros`（含 `seaorm` 与 `settings` 宏）与 `kxed-plugins`（30 个官方插件）均默认 `default = []`，全部可选模块专属依赖严格以 `optional = true` 与 `dep:` 绑定，未启用的插件与能力不参与编译也不拉取第三方依赖。
- **对外 API 与 Feature 完全兼容**：业务应用经由顶层 `kxed` crate 引入的公开模块路径（如 `kxed::plugins::*`、`kxed::prelude::*`）与全部 Cargo feature 名称保持不变，零迁移成本。

## [0.0.1-alpha]

kxed 首个公开开源与 crates.io Alpha 预发布版本：写一份 Rust 业务代码，构建成一个独立二进制，既可零外部依赖单机启动，也可原样运行多个进程组成对等集群。完整文档见 [文档索引](docs/README.md)。

### 核心运行时与双模 Procedure 契约

- **应用宿主与插件生命周期（`kxed`、`kxed-core`）**：提供统一入口 `#[kxed::main]`、`App` 构建器、`ConfigRepository` 分层配置仓库与 `Plugin` 拓扑生命周期（`declare -> build -> start -> ready -> begin_drain -> drain -> shutdown`），支持有界协程与阻塞工作池、优雅排空及 `/healthz`、`/readyz`、`/metrics` 运维探针。
- **双模 Procedure 契约引擎（`kxed-runtime`）**：用 `#[query]`、`#[mutation]`、`#[subscription]` 声明强类型业务函数，统一经过固定 8 步安全流水线（认证、角色/权限、参数校验、`Found<E>` 对象级授权、限流、近期密码确认、幂等键与业务执行），同时暴露标准 REST 路由、`POST /_rpc/{name}`（含 SSE 流）与 `/_rpc/ws` 单连接多路复用长连接（支持并发调用、`cancel` 取消与连接内凭据轮换）。
- **零样板参数校验与统一错误模型**：`kxed::prelude::Validate` 内置 `#[garde(..)]` 字段校验派生（未标规则字段默认放行，无需额外引入 `garde` 依赖）；`AppErr`、`ErrorBody`、`error_code!` 与 `#[derive(CallFailure)]` 在全部传输层提供一致的 JSON 错误载荷、字段违例明细与重试分类（`NotExecuted`、`Indeterminate`、`Settled`）。
- **实时流与可靠订阅补发（`kxed-plugins`）**：`#[subscription]` 支持 `snapshot` 首帧快照、`topic` 类型化事件合成以及 `ordered`、`lossy`、`reliable` 三档投递语义；配合 `ReliablePushPlugin`（内存或 Redis 后端）实现按单调序号 `resume_from` / `Last-Event-ID` 断线无损补发。

### 多协议路由与跨语言客户端生态

- **原生多协议监听**：内置 HTTP/1、HTTP/2、证书热重载 TLS、全双工 `Ws` 与 `Socket::relay` 透传通道、带自定义分帧器的业务 `TcpService`、防反射放大的业务 `UdpService`（含 CBOR Procedure 适配器）、流式 `Multipart` 文件魔数校验上传，以及常量时间 HMAC 验签的 `VerifiedWebhook`（支持 Stripe、GitHub、Standard Webhooks、SharedToken 与默认格式）。
- **OpenAPI 3.1 与 AsyncAPI 3 自动导出（`kxed-plugins`）**：自动从对外 Procedure 生成 `/openapi.json`（同时覆盖 REST 路由与 `/_rpc`）与 `/asyncapi.json` 实时频道规范，支持合入手写原生路由并挂载离线同源 Scalar 在线调试页。
- **多语言类型化客户端生成（`rpc-ts`、`rpc-java`、`rpc-php`）**：内建 CLI 生成零依赖 TypeScript 客户端 `kxed-rpc.ts`（含 `fetchTransport`、`wsTransport`、`autoTransport` 与 `tauriTransport`）、单文件 Java 21 客户端（基于 Record、Sealed Interface 与虚拟线程 `Flow.Publisher`）及 PHP 8.2 PSR-18 客户端。
- **动态 gRPC 与 AI MCP 桥接（`rpc-grpc`、`rpc-mcp`）**：`GrpcProceduresPlugin` 根据契约 Schema 动态构建 Protobuf 描述符并在 `POST /kxed.rpc.Kxed/{Method}` 提供标准 gRPC 服务；`McpPlugin` 在 `POST /mcp` 将对外查询与写契约自动暴露为 Streamable HTTP Model Context Protocol（MCP）工具服务。

### 持久队列、领域事件、有状态实体与 Fabric 集群

- **持久 Task 与 Cron 调度（`kxed-runtime`）**：支持 `NormalTask`、`MapTask` 分片与 `MapReduceTask` 流式归约，内置延时触发、日历 `CronSchedule`、业务 SQL 事务同提交 `.within(&txn)`、阶段检查点 `checkpoint`、退避重试、任务串联（`.then` / `.catch`）、死信队列及全集群唯一键/互斥键/速率控制，提供 SQLite、PostgreSQL、MySQL、TiDB 与 Redis/Valkey 存储后端。
- **领域事件、远程派发与在线定位（`kxed-runtime` `event` / `presence`）**：`#[event]` 与 `#[on]` 支持本机单次、`every_process` 全节点广播与 `durable` 持久任务投递；`#[dispatch]` 支持将重计算函数透明派发至工作节点并取回强类型结果；Presence 维护全集群在线用户路由表、房间成员汇总及跨节点 `push` 单播与 `broadcast` 广播。
- **全集群单实例有状态实体（`kxed-runtime`）**：`#[resident]` 与 `#[handles]` 按业务 ID 在集群内定位唯一内存实例串行处理消息，内置 Rendezvous Hashing（HRW）放置、多数派接管门控、`resident_roster` 预热及单调递增存储 `fence()` 防脑裂令牌。
- **零配置加密组网（`kxed-runtime`）**：单集群支持最多 32 个活进程对等互联，提供 `Noise_NNpsk0` 握手、AES-256-GCM 传输加密、支持不停机轮换的 `fabric.psk` / `psk_accept`，以及静态 `seeds`、局域网加密组播（`multicast`）与共享数据库/Redis 控制表（`storage`）三种自动发现模式，并在启动期自动拦截未声明的进程内数据面。

### 数据存储、安全防线与官方插件体系

- **关系数据库与企业级实体宏（`kxed-plugins`）**：管理主从读写分离与具名连接池、分布式锁串行迁移、冲突自动重放事务、`Found<E>` 安全模型绑定、`ListSpec` 分页白名单、`Encrypted<T>` 字段级加密与对象存储附件列；提供 `#[kxed::audit]`（9 个审计与软删除列、只追加 `kxed_audit_log` 变更历史）、`#[kxed::tenant]`（编译期强制租户隔离）与 `#[kxed::lock_version]`（乐观锁）。
- **认证、RBAC 授权、会话与 Web 防护（`auth`、`authz`、`session`、`security`）**：提供服务端可吊销 Token/Cookie 会话、内建账户与 TOTP 两步验证表、无状态 JWT、有界并发 Argon2id 密码哈希升级、多租户路径与 Procedure 级 RBAC、SHA-256 摘要落库会话（含 Flash 与并发会话锁），以及 Host 白名单、HTTPS 跳转、CORS、无状态 CSRF、WebSocket Origin、可信代理 IP 还原与内存/Redis 限流。
- **缓存、检索、通知、对象存储与业务工具插件**：内置 Moka/Redis 统一 `Cache`（含标签失效、互斥锁与排行榜 `SortedSet`）、`RedisPlugin` 连接池、多后端全文检索与 Outbox 同步 `SearchPlugin`（支持关系库、Elasticsearch、OpenSearch、ClickHouse、Meilisearch、Typesense 与只读 Lake）、同事务站内信与多通道 `NotifyPlugin`、S3/本地 `ObjectStorePlugin`（流式分片、Range 下载、签名 URL、缩略图变体与双盘镜像）、防 SSRF 出站 `HttpClientPlugin`（含单测替身 `HttpFake`）、Fluent + ICU4X 多语言 `I18nPlugin`、MiniJinja `TemplatesPlugin`、动态功能开关 `FeaturesPlugin`、乐观锁运行期设置 `SettingsPlugin`、单账号多端排他租约 `DeviceLeasePlugin`、本地 MMDB 地理查询与热更新 `IpPlugin` 以及密码学公平洗牌与 Commit-Reveal 抽签库 `kxed-plugins`。
- **持久化状态机、复式账本与分布式共识（`kxed-plugins` `state-machine` / `ledger` / `consensus`）**：提供面向订单与审批流的声明式持久化状态机 `StateMachinePlugin`（支持守卫、后置回调、乐观锁 CAS、幂等重放与内存/SQL/Redis 适配器及外部 SQL 事务协同）、面向金融与虚拟币结算的 Sans-I/O 复式账本 `LedgerPlugin`（含 `LedgerEngine`、`SessionLedger`、`GroupCommitter` 与内存/WAL/SQL 后端），以及可插拔的 Raft 复制状态机与共识插件 `ConsensusPlugin`（含 `RaftEngine`、`StandaloneEngine`、`FileWalLogStore`、`TcpConsensusTransport`、ReadIndex 线性一致读与内置 `KvStateMachine`）。

### 服务端驱动界面（Livecell / SDUI / Fly）与桌面端

- **Livecell 实时组件引擎与 SDUI 组件库（`kxed-livecell`）**：纯服务端 Rust 编写响应式交互页面，内置增量 DOM Morph、本地乐观字段更新、浏览器与服务端同源校验规则、`visible_when` 条件显隐、双主题 CSS 令牌、方向键无障碍浮层导航、表单、URL 同步数据表格、内联 SVG 图表及跨节点透明转发与断线快照重挂，内置 `en`、`zh-CN`、`hi` 多语文案。
- **Fly 企业级管理后台（`kxed-livecell`）与桌面端桥接（`kxed-tauri`）**：声明式 `Panel` 与 `ResourceContract` 开箱生成列表、新建、详情、编辑四页、关联子表、批量事务操作、并发仪表盘、多租户切换、模拟登录及队列/死信/请求记录运维页；`kxed-tauri` 为 Tauri 2 桌面应用提供内嵌/混合/远程三模式 IPC 路由与系统钥匙串凭据托管。

### CLI 运维、AI 自省、集成测试与部署资产

- **内建运维命令与 AI 自省诊断（`InspectPlugin`）**：应用二进制自带 `routes`、`rpc`、`config check`、`down`/`up`、`task`、`cron`、`migrate`、`auth`、`fly` 等全套 CLI 子命令；`./app ai create` 与 `./app ai describe --json` 导出定制开发规则与全量契约图谱，`InspectPlugin` 在运维端口提供最近请求环形缓冲、脱敏慢 SQL 统计与 `POST /inspect/mcp` 实时诊断。
- **零外部端口测试工具与生产编排模板**：`kxed::testing` 提供 `TestApp`、`PluginHarness`、虚拟时钟 `TestClock`、`LiveTest` 与 `LiveBrowser` 端到端测试驱动；仓库配套 28 篇可执行渐进式教程、23 个完整示例工程（含 `examples/consensus-ledger` 与 当时的官网源码），以及 Docker Compose、EC2 systemd、Kubernetes Kustomize 与 Prometheus + Grafana 可观测性生产部署模板。
