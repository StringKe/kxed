# Fly 设计规范

Fly 的视觉取值来自 Mantine 8 默认主题的色阶、阴影与圆角，页面方法论来自 Ant Design spec。颜色、色阶、阴影、圆角、边框、hover、焦点环、深浅色切换与配色按 Mantine；布局、字阶、间距、动效、交互、反馈与文案按 Ant Design。两者不混用：Fly 不使用 Ant Design 的任何色值、阴影值或圆角值。

Fly 面向 Panel、Dashboard、Manager 和 Admin 等企业后台。设计服务于查找信息、判断状态、录入数据和完成业务操作。计划管理、审批、调度等具体业务由应用定义，Fly 提供一致的页面结构和操作规则。

本规范约束 Fly 的默认页面、后台主题和官方 Fly 示例。SDUI 是类似 Flux UI 的通用组件库，可以脱离 Fly 用于不同产品；它提供组合和定制能力，不强制采用 Fly 的后台设计。功能与安全合同见 [Fly](FLY.md)，通用组件 API 见 [SDUI](SDUI.md)，token 清单见 [Livecell 主题 token](LIVECELL.md#主题-token)。设计规范描述页面应遵守的行为，具体 revision 的验证结果放在 [验收记录](verification/README.md)。

## 依据与分层

视觉依据是 Mantine 8 默认主题，色板、阴影与圆角取值已经落在 `plugins/livecell/engine/assets/tokens.css` 与 `color.css`。实心色与文字色不用 Mantine 固定的 primaryShade，而是在同一色阶里取满足 WCAG AA 对比度的最浅一档，明暗两种方案取同一档；成功与警告按 Mantine autoContrast 配深色字。Fly 的 `ADMIN_STYLE` 只引用这些 `--kxed-*` token，不写字面色值、阴影值或圆角值。

方法论依据是 Ant Design [docs/spec 全目录](https://github.com/ant-design/ant-design/tree/2835f19ded08f5171a8316880df01aa943fb0968/docs/spec)，固定到 commit `2835f19ded08f5171a8316880df01aa943fb0968`。该目录有 42 个主题，源码通过 `gh api repos/ant-design/ant-design/contents/docs/spec/<name>.zh-CN.md` 读取，主题与 Fly 要求的对照见本文末尾。Ant 文档里的色板、阴影参数、6px 圆角和示意图配色只用来理解用法，不进入 Fly 的取值。研究文档里的模块数量和业务示例用于判断场景，不作为强制要求。

| 层 | 设计职责 |
| --- | --- |
| Livecell | 事件派发、焦点和输入状态保护、页面更新、连接与恢复状态；持有 Mantine 取值的基础 token |
| SDUI | 通用字段、按钮、表格、反馈、布局、导航、样式槽位和无障碍语义；不依赖 Fly，不包含后台应用规则 |
| Fly | 基于 SDUI 的 Panel 组织、Resource 页面模板、CRUD 与关联流程、操作授权、账户和租户流程，以及本规范的后台结构样式 |
| 应用 service | 业务规则、数据范围、事务、幂等、真实统计和操作结果 |

Fly 保持独立 crate。规范不要求引入 React、Mantine、Ant Design 组件库或 AntV。样式使用普通 CSS、语义 class 和主题 token，不引入 Tailwind、utility CSS framework 或 PostCSS。

## 设计价值观

Fly 采用 Ant Design 的四条设计价值观，用它们判断页面取舍。

- 自然：按用户角色、业务对象和操作目标组织功能。页面结构沿用后台用户熟悉的导航、列表、详情和表单模板，减少学习成本。
- 确定：相同操作具有相同名称、位置、样式、权限和反馈。能复用模板就不另造结构，能不加的元素不加。隐藏入口不代替服务端授权。
- 意义：每个页面围绕一个任务目标，每次操作都有即时、明确的结果。首屏呈现当前任务所需信息，不添加装饰性指标、无意义卡片或重复说明。
- 生长：高频操作直接可见，低频操作放入次级区域。复杂能力按任务需要展开，新功能的入口可被发现，熟练用户的操作效率不受影响。

## 全局视觉

视觉项取 Mantine 色阶与默认值，通过 token 引用；实心色与文字色的档位按上一节的对比度规则选取。

| 项目 | 规则 | token |
| --- | --- | --- |
| 主色 | Mantine blue；实心 blue-8、hover blue-9、前景白色，light 背景取 blue-6 的 10%（dark 15%），文字 light blue-9、dark blue-3 | `--kxed-primary` 及 `-hover`、`-fg`、`-light`、`-light-hover`、`-text`、`-outline-hover` |
| 语义色 | 错误 red-8、信息 cyan-9，前景白色；成功 green-6、警告 orange-6，前景 gray-9；light 背景与 hover 透明度规则同主色 | `--kxed-{success,warning,danger,info}*` |
| 中性色 | 白底黑字；控件与浮层边框 gray-4；卡片、查询区、表单分组与详情纸面的外框以及分隔线 gray-3；次要文字 gray-6；dark 方案用 dark 色阶 | `--kxed-body`、`--kxed-surface`、`--kxed-text`、`--kxed-muted`、`--kxed-border`、`--kxed-divider` |
| 按钮外观 | filled、light、outline、subtle 与 default 五种 variant；SDUI 缺省是中性的 `Color::Default`，Fly 只给页头主入口与表单提交显式取主色，取消、表头与工具栏操作保持中性 | `.kxed-color-*` 的 `--kxed-role-*` |
| 圆角 | 控件与浮层 sm 4px；卡片、查询区、表单分组、折叠面板、详情纸面与模态框 md 8px | `--kxed-radius`、`--kxed-radius-md` |
| 阴影 | 查询区、表单分组与详情纸面不加阴影，卡片取 xs；浮层与弹出面板取 md，模态框取 xl | `--kxed-shadow-xs..xl` |
| 焦点 | 非文本控件是主色 2px 实线 outline、偏移 2px，菜单项、页签、树行与导航项这类会裁切的容器里向内偏移；文本输入只把外框换成主色，不叠 outline；明暗两档都可见 | `--kxed-focus-outline`、`--kxed-focus-offset`、`--kxed-focus-offset-inset` |
| 深浅色 | 同一套语义 token 经 `light-dark()` 切换，`data-kxed-theme` 可强制指定 | `color-scheme` |

排版与空间取 Ant Design 方法论。

| 项目 | 规则 |
| --- | --- |
| 字体 | 系统 sans-serif 字体栈；正文 14px、行高 22px；小屏输入至少 16px，避免浏览器缩放 |
| 字阶 | Fly 后台页只用四档：页面标题 20px、区块标题 16px、正文 14px、辅助 12px |
| 字重 | 正文 400，强调 500，标题 600；不用大面积粗体代替信息分组 |
| 间距 | 8px 网格：紧密关联 4px，控件间 8px，同组区块 16px，区块之间与页面区域之间 24px |
| 对比 | 正文与背景按 WCAG 2.x 检查对比度；状态不只靠颜色表达，还要有文字或图标 |
| 图标 | 同一图标家族与视觉尺寸；纯图标按钮必须有可访问名称与 tooltip；侧栏折叠后每个条目显示导航条目的图标（`ResourceContract::icon`、`DashboardContract::icon` 或 `Panel::page` 的 `Label::icon`）或标题首字，悬停与聚焦时由 SDUI Tooltip 给出名称 |
| 图形资产 | 只在帮助理解状态或业务时使用，风格一致、授权清晰，不生成填充版面的插图 |

数字使用等宽数字字形。金额、百分比和同类数值按小数位与单位统一展示，数值列右对齐；列表的 `NumberColumn` 与详情的 `NumberEntry` 用同一个 `currency`，同一笔金额在两处是同一个字符串。缺失数据使用一致的占位文本或明确原因，不显示为 0。日期、时间和金额的时区、精度与单位由应用明确，不能由浏览器猜测业务含义。时区按两类分开：记录某件事发生的时刻（取数时间、操作时间）带时区存成机器值，按查看者的时区显示，仪表盘页脚的更新时间、`DateColumn::viewer_time_zone` 与 `TimelineItem::viewer_time_zone` 都是服务端写 UTC、浏览器按本地时区改写；业务日期（账期、营业日、截止日）属于某个业务时区，由应用按那个时区写成文本，不交给浏览器换算。

Fly 的 `ADMIN_STYLE` 在 `.kxed-fly` 内只规定后台结构：工作区底色、字阶、section 内边距、表单页宽度、详情纸面与单表单账户页的排版。SDUI 的默认外观和其他消费者不受影响。

## Panel 与导航

桌面布局采用 Ant 的左右布局适配方案：侧栏固定，顶部工具区固定，右侧工作区随窗口伸缩。设计参考宽度是 1440px，同时适配 1280px、1366px 和 1920px。Fly 的内容区取 `ContentWidth::Wide`，页面不依赖某个固定屏幕宽度。窄屏收起侧栏，保留可访问的展开按钮、遮罩关闭和键盘退出。顶栏里的面包屑在任何宽度下都不换行，当前页过长时省略，顶栏保持 56px。48rem 以下顶栏至多两行：第一行是展开按钮、面包屑、铃铛与账户菜单；第二行是全局搜索框与收成图标的主题切换。顶栏控件同为 md 档高度，搜索框有自己的边框。主内容可收缩，长表格在自身容器内滚动。

侧栏按业务对象和任务组织，通常不超过三层。条目名是业务对象的名词，与页面标题、面包屑同一个名字，不加「管理」「列表」这类后缀：「用户」「成员」「订单」，不写「用户管理」。当前页面与父分组状态清晰。全局账户、租户和帮助位于全局工具区，页面的新增、保存、导出等操作留在页面内。品牌链接指向明确入口，链接名称描述目的地。

全局搜索框在顶栏右侧，排在应用条目与账户菜单之前。结果按业务对象分组，组名与侧栏条目同名，每条链到详情页；无权的对象整组不出现，不提示「还有若干条无权查看」。搜索词不够长时提示继续输入，没有匹配时说明没有结果，一组读取失败时只在该组写出失败与重试建议，其余组照常可选。上下键选择、回车打开、Escape 收起，焦点留在输入框。

通知中心是全局搜索右侧的铃铛图标按钮，与其他图标按钮同宽：未读数是叠在铃铛右上角的实心角标，读不到时不写数字，不显示成 0；可访问名与悬停说明写出「通知」与未读条数。点开是右侧 Drawer，焦点进入面板，Escape 与遮罩关闭后焦点回到铃铛。列表新的在前，时间写在每条的标题上方，标题与正文占满圆点右侧的整列；未读条目除主色圆点外另有「未读」字样与「标为已读」，有目标页时给「查看」，两者与表格行操作一样是同一行的 sm 档主色 subtle 按钮，「查看」在前；底部的「全部标为已读」在没有未读时变为不可用而不移除，按下它的焦点因此留在 Drawer 里。取数中、没有通知、读取失败与列表分开呈现，读取失败给出重试，标记失败用 danger 通知说明并保留列表。

页面只保留一个主标题。标题说明当前对象或任务，副标题只补充必要信息。面包屑位于顶栏，反映当前页在信息架构中的位置，只有一层时不显示。详情、编辑与新建页不在侧栏里，Fly 在面包屑末尾补上当前页标题，所属列表那一段就是返回路径；有面包屑时页头不再放返回按钮。层级过深时折叠中间段，面包屑不能撑宽页面。

列表进入详情再返回时保留筛选、排序、分页或游标，以及滚动位置：Fly 把列表此刻的地址记在子页地址的 `return_to` 上，保存后回列表、删除、取消、出错页的返回与面包屑的列表段都回到这个地址，深链接没有它时回到不带查询的列表；runtime 回到刚离开的地址时恢复离开时的滚动位置。从详情进入编辑时，取消与面包屑先回到这条记录的详情，详情再带着同一个 `return_to` 回列表，面包屑是「列表 / 详情 / 编辑」三段；删除后记录不在了，直接回列表。深链接必须能重建页面状态。导航切换、页面更新和错误反馈保留合理的焦点位置，不把用户送回文档开头。

## 页面模板

所有 Resource 页面共用同一个页头：左侧是标题与副标题，右侧是按钮区，两者按标题行居中对齐，下方用一条通栏分割线与页体隔开。页头与页体间距 24px。

按钮区遵守 Ant 的按钮顺序：推荐操作在最左，是阅读的起点；其余操作随后；存在风险的操作在最后；折叠菜单 `More` 始终在最右。一个按钮区最多一个主按钮。按钮区、结果页与空态操作区里的导航链接用 `Link::button()` 画成按钮，主入口是带语义色的 filled，其余是 default variant，同一操作区不混出文字链。

### 列表页

列表页用于查看、筛选和处理大量条目，并下钻到详情。Fly 采用 Ant 的单列查询表格模板：自上而下是页头、查询与筛选、表格工具栏、结果和分页。新建按钮是页头右侧的主按钮。过滤条件很多且横向空间充裕时，应用可以改用双栏布局，把筛选放进侧栏。

查询条件、排序、列选择、密度等视图操作与业务写入操作分组。工具栏的排列顺序是业务操作、视图控制、其他操作，溢出的操作从右向左折叠。

文本列左对齐，数值列右对齐，状态、时间和操作尽量保持一行。长内容允许换行或省略后查看完整内容，不截断唯一识别信息。可排序列明确当前方向。点击标题或整行进入详情；详情需要分享或信息量超过一屏时使用独立页。

批量操作只在存在选择时出现，明确当前选择数量和范围，执行前对每条记录重新授权。删除需要就地二次确认；只有实现了真实撤销时才能直接删除并提供撤销。

行内操作不撑高表格行：Fly 的行操作、「更多」触发按钮与 SDUI 表格自带的行内控件都是 22px（`--kxed-control-height-compact`）的 subtle 按钮，即 SDUI 的 `ghost()` variant，不用描边、实心或文字链。动作保留各自色相，每行最多平铺 3 个；删除是 `Color::Danger` 的 subtle 按钮，排在最后，用贴着触发位置的气泡确认（Popconfirm），打开后焦点落在取消；放不下的收进「更多」，它与页头的「更多」是同一个 Menu 组件。批量删除用 Modal 确认。toast 只报告行操作、批量操作与后台任务的结果，3 秒后自动消失；需要用户决定下一步的后台结果用常驻通知。

标准分页显示页码与可信总数，结果不超过一页时省略无效翻页按钮。游标分页只显示可用的前后方向和每页数量，不伪造总数、页码或末页。更改查询条件时重置分页边界。加载、首次使用为空、筛选后为空和读取失败必须区分。

### 新建与编辑页

表单页帮助用户明确当前任务、准确理解每个字段的含义和生效后果。Fly 默认采用 Ant 的基础表单：一个区域内从上到下单列排布，表单限宽 45rem，标签、输入与提交区落在同一条视线上。

相关字段按业务语义分组。字段少于 7 项时不分组；7 到 15 项用区域内标题分组；内容超过两屏时用带标题的 section 分组；线性流程用分步表单。只有短而相关的字段才并列成一行，一个区域内不使用多列表单。标签位置保持一致，多语言默认采用顶部标签。必填、选填、单位、限制和示例在操作前可发现。同一类数据在同一表单里使用同一种控件。placeholder 不重复标签，不写「请输入姓名」这类无信息的提示。

提交区跟随表单内容，位于最后一个字段下方，与字段左缘对齐，用分割线与字段隔开。主按钮在前，取消在后。只有表单复杂到拆成多张卡片时，才考虑固定在页脚的提交区。

输入控件按数据与选择规模确定。少量互斥选项用 radio，更多选项用 select 或搜索选择。立即生效的 switch 和等待提交的 checkbox 必须让用户能区分。设置类页面每页只选一种生效方式：即时生效或提交生效。密码与验证码使用正确的 autocomplete，密码不回显、不进入可恢复页面快照。

校验错误只显示在字段下方，同时保留允许恢复的输入，不再另弹 toast。不属于某个字段的服务错误显示在提交区上方的常驻 Alert 里，说明如何重试或修正，下次提交时清除。提交期间按钮保持原样并拦下重复提交，往返较慢时才出现忙碌指示，成功后给出结果或导航。取消与返回不会静默提交。离开有未保存改动的新建或编辑页时用确认对话框提示一次，主按钮是「留在此页」，Esc 等于留下；关页签与刷新由浏览器原生提示，只读页面不加确认。

### 详情页

详情页展示一个对象的完整信息，用于浏览，也允许对该对象发起编辑等操作。Fly 默认采用 Ant 的基础详情：信息平铺在一张带边框的纸面上，不做无必要的隐藏或折叠。相关条目的分组由应用在 `infolist` 里声明的 section 表达。编辑是页头的主按钮，删除默认关闭，打开后排在按钮区末尾。

信息量大、相关性弱时，按 Ant 的复杂布局拆分：通栏分割线分出多个部分，一张卡片放一个主题，页签只用于对象信息最顶层的组织，例如按版本、意图或阶段。关联列表保留父记录上下文，新增、编辑、关联与解除关联不能丢失父记录地址和权限范围。删除目标与仅解除关联使用不同的名称和反馈。

简单修改可在当前页面或局部弹层完成，复杂编辑进入可深链接的编辑页。敏感字段根据查看权限投影，不用 CSS 隐藏代替数据裁剪。

### 仪表盘与工作台

先确定角色和任务，再选择概览、监控、分析或明细页面。面向决策者的页面以描述型指标为主，面向执行者的页面提供更多分析和下钻。结论与最重要的指标放在顶部或左上方。先概览，再聚焦筛选，最后按需查看明细。

工作台是应用的主页，优先显示待办、常用入口和与当前工作相关的数据，按使用频次布置，首屏呈现最常用的内容。新用户尚无数据时，工作台介绍用途并引导开始工作。

模块数量取决于业务，不为凑满示例数量填充卡片。一张卡片放一个主题，强相关数据可放在同一卡片内用通栏分割线区隔。高度概括的数据用指标卡加数值，比图表更直接。每项指标明确时间范围、更新时间、单位和必要的分母或来源。无数据、读取失败、过期数据与真实的 0 必须区分：状态按卡片交代，一块卡片取数失败时其余卡片照常显示读数，更新时间与过期标记写在卡片页脚，写法见 [SDUI 只读详情与仪表盘](SDUI.md#只读详情与仪表盘)。

趋势用时间序列图，类别比较用比较图，比例、分布和流程按各自语义选图。坐标、范围、图例和 tooltip 不误导，必要时同时提供表格或文字摘要。筛选与下钻传递真实查询条件。禁止用随机数冒充应用运行数据。

### 账户、租户与管理设置

登录与两步验证采用 Ant 的登录模板：页面只有一个任务，标题下直接是表单，提交按钮占满宽度，不在标题与表单之间加分隔线。账户页采用设置模板：资料、密码、TOTP、租户和退出各自成组，每组有自己的标题和提交按钮。租户组的标题下写当前租户，每个可进入的租户一个切换按钮，组内不再画分隔线；租户多到给出搜索框时，搜索框紧跟当前租户、排在切换按钮之前，搜索没有匹配时标题、当前租户、空态说明与「Clear search」照常显示；没有别的租户也没有搜索时当前租户写在退出所在的「Session」组里。普通保存与安全操作不共用含糊的按钮。修改密码、启用与关闭 TOTP 和退出有明确结果：这些操作都结束当前会话，转到的登录页用成功提示写明做了什么、接下来怎么登录，只显示一次；失效身份不能继续访问旧页面或旧连接。

租户切换显示当前租户和允许进入的租户：顶栏切换器高亮当前租户，悬停与键盘焦点的底色不作用于当前租户和不可用的租户；切换确认页写出当前租户与目标租户，「返回」回到打开切换器时所在的页面。切换完成后进入新上下文，不保留前一租户的记录、选择或表单。身份校验与数据隔离仍由服务端完成。认证合同限于用户名、密码和可选 TOTP，不引入邮件流程。

### 结果页与异常页

结果页是较重的反馈，只用于流程结束、需要用户明确确认结果或信息量较大的场景；轻量反馈使用消息、警告提示或通知。结果标题采用「对象 + 动作 + 结果」或「动作 + 结果」，引导操作不超过 2 项。Fly 资源页的失败结果页标题都是名词短语状态（「记录不存在」「无权访问」「请求无效」「加载失败」），建议与原因写在说明文字里。

403、404 和读取失败使用异常页，说明原因并给出安全出路：无权访问提供允许访问的返回路径，页面不存在提供返回或导航，读取失败提供重试。异常页保留 Panel 导航，不把用户困在错误里；浏览器整页打开就被拒的首屏还没有经过授权的导航可显示，用同一外观的无导航结果页，出口按钮回到允许访问的首页，路径写的是别的租户时主操作是去账户页切换租户，未登录时主操作是带着本页地址去登录，登录后回到这一页。

## 动作、反馈和状态

同一操作组最多一个主要动作。次要操作使用 default variant 或轻量样式。并列判断如批准与拒绝可采用同等强调。危险操作与常用操作保持距离，以明确动词命名。只有实现了真实撤销时才能承诺撤销；不可撤销操作使用贴近触发位置的确认，阻断对话框只用于必须作出决定的情况。确认标题只有一种句式「动词 + 这个 + 对象？」，不加「确定」「吗」：「删除这个订单？」「停用这个用户？」「把这个成员移出租户？」，没有具体对象时写「执行这个操作？」；后果写在说明里，如「删除后无法恢复。」。文案模板里插入的对象名与记录名前后不加空格：「编辑{ $record }」「新建{ $resource }」。

| 状态 | 呈现与恢复 |
| --- | --- |
| 首次使用或尚无记录 | 说明该区域的用途；有权限时提供对应的新建动作，没有新建权限时说明里不提新增。新建动作只放在空态里，页头这时不出新建键，同一屏只有一个主操作；有记录或筛选为空时新建键回到页头 |
| 筛选结果为空 | 说明没有匹配结果，提供清除或调整筛选 |
| 工作已完成 | 呈现完成状态，不强行添加新建或重试 |
| 权限不足 | 隐去受保护内容，提供允许访问的返回路径（列表里的无权行同样带回上一级，列表就在根路径时去账户页）；不用空列表伪装 |
| 页面不存在 | 说明目标不可用，提供安全返回或导航 |
| 读取失败 | 保留安全的上下文，显示重试入口；不输出 SQL、密钥或内部堆栈 |
| 正在加载或提交 | 保持布局稳定，标记忙碌区域；不把旧数据当成已更新数据 |
| 长任务 | 展示真实进度或阶段；只有服务支持取消时提供取消操作 |
| 保存成功 | 页面结果本身清晰时不重复弹通知；需要确认时使用简短的状态反馈 |
| 后台任务完成或失败 | 使用可追踪的通知或任务记录，不强制打断当前输入 |
| 提交没有得到服务器确认 | 保留输入，说明修改可能没有保存，提供重试；不当成成功，也不清空表单 |
| 连接中断或会话失效 | 明确说明状态与恢复入口；身份失效后停止派发受保护操作 |

Panel 骨架落实后两行：视口底部有一条覆盖式的断线提示条（SDUI `OfflineNotice`），不占文档流，只在实时连接断开超过 1 s 到重连成功之间显示，说明正在自动重连、实时更新暂停，长时间没有恢复时刷新页面；命令超过首段期限仍没有结论时，runtime 在通知栈里（桌面在右上角，40rem 以下在底部，不盖住顶栏）先显示「仍在等待服务器响应」，超时、断线或服务器出错而没有结论时换成 danger 通知，带重试与关闭，文案随页面语言。两者的显隐与文案规则见 [LIVECELL 第 7 节](LIVECELL.md#7-页面和状态生命周期)。

错误信息与相关字段或操作建立可访问关联。动态状态使用合适的 live region，避免重复朗读。单个操作的错误不清空整个表单，权限失效则必须清除受保护的数据。

## 交互质量

所有操作可用键盘完成，焦点顺序与视觉顺序一致。焦点样式在明暗主题下可见。对话框管理初始焦点、焦点约束和关闭后的焦点返回；关闭弹层不丢弃需要用户确认的输入。表格使用语义表头，排序、选择和分页按钮有明确名称和状态。

操作尽量在原处完成：简单编辑用弹层或行内，确认用贴近触发位置的气泡，不为小操作跳页。操作入口在需要时可发现，hover 与焦点态给出可点击的提示。每次输入和点击都有即时反馈。

动效只解释展开、收起、添加、删除和状态变化，时长取 `--kxed-duration-*`，曲线取 `--kxed-ease-*`，遵守 `prefers-reduced-motion`。禁止入场编排、无业务含义的闪烁、强制轮播和伪造进度。异步更新不能突然改变列宽、滚动位置或正在编辑的字段。

文案从用户角度出发，使用具体对象和动作，名称在导航、标题、按钮、校验和结果中一致，操作名称与目标页面标题一致。按钮使用动词。错误说明如何继续，用「无法完成」而不是指责用户。标签、标题、输入框下的提示和表格里的单句省略句号，谨慎使用感叹号。避免无意义欢迎语、夸张成功反馈和框架实现术语。框架、协议、数据库和节点信息只出现在确实需要它们的运维页面。

## 来源覆盖

以下各表覆盖 Ant Design spec 的全部 42 个主题，按官网目录分组。链接指向固定的源码版本，同一主题的英文文档用于交叉阅读。色彩、阴影与暗黑模式三页只采纳用法原则，取值来自 Mantine。

### Ant Design

| 主题 | Fly 对应要求 |
| --- | --- |
| [介绍](https://github.com/ant-design/ant-design/blob/2835f19ded08f5171a8316880df01aa943fb0968/docs/spec/introduce.zh-CN.md) | 企业后台的模块化方案与复用；设计资源的阅读入口 |
| [设计价值观](https://github.com/ant-design/ant-design/blob/2835f19ded08f5171a8316880df01aa943fb0968/docs/spec/values.zh-CN.md) | 自然、确定、意义、生长四条取舍标准 |
| [实践案例](https://github.com/ant-design/ant-design/blob/2835f19ded08f5171a8316880df01aa943fb0968/docs/spec/cases.zh-CN.md) | 以 Ant Design Pro 这类中后台为参照判断页面模板 |

### 全局样式

| 主题 | Fly 对应要求 |
| --- | --- |
| [色彩](https://github.com/ant-design/ant-design/blob/2835f19ded08f5171a8316880df01aa943fb0968/docs/spec/colors.zh-CN.md) | 只采纳用法原则：品牌色用于关键行动点与重要高亮，功能色在产品内保持一致，中性色承担文字、背景、边框与分割线，色彩使用保持克制。取值来自 Mantine |
| [布局](https://github.com/ant-design/ant-design/blob/2835f19ded08f5171a8316880df01aa943fb0968/docs/spec/layout.zh-CN.md) | 1440 参考宽度、左右布局适配、8px 网格与常用间距 |
| [字体](https://github.com/ant-design/ant-design/blob/2835f19ded08f5171a8316880df01aa943fb0968/docs/spec/font.zh-CN.md) | 14/22 正文、有限字阶、400/500/600 字重 |
| [图标](https://github.com/ant-design/ant-design/blob/2835f19ded08f5171a8316880df01aa943fb0968/docs/spec/icon.zh-CN.md) | 同一家族与尺寸，图标按钮有名称与 tooltip |
| [暗黑模式](https://github.com/ant-design/ant-design/blob/2835f19ded08f5171a8316880df01aa943fb0968/docs/spec/dark.zh-CN.md) | 只采纳用法原则：暗色下避免强对比，信息层级与浅色一致。色阶取 Mantine dark 方案 |
| [阴影](https://github.com/ant-design/ant-design/blob/2835f19ded08f5171a8316880df01aa943fb0968/docs/spec/shadow.zh-CN.md) | 只采纳用法原则：阴影表达层级，贴地表面无阴影，悬停、跟随展开的面板、独立对话框逐级升高。取值来自 Mantine shadow xs 到 xl |

### 设计模式

| 主题 | Fly 对应要求 |
| --- | --- |
| [概览](https://github.com/ant-design/ant-design/blob/2835f19ded08f5171a8316880df01aa943fb0968/docs/spec/overview.zh-CN.md) | 功能示例、模板、组件与通用概念的分工；Fly 的 Resource 页面即模板层 |
| [反馈](https://github.com/ant-design/ant-design/blob/2835f19ded08f5171a8316880df01aa943fb0968/docs/spec/feedback.zh-CN.md) | 提示、过程与结果三类反馈的组件选择 |
| [导航](https://github.com/ant-design/ant-design/blob/2835f19ded08f5171a8316880df01aa943fb0968/docs/spec/navigation.zh-CN.md) | 侧栏菜单、面包屑、页签、步骤条与分页器 |
| [数据录入](https://github.com/ant-design/ant-design/blob/2835f19ded08f5171a8316880df01aa943fb0968/docs/spec/data-entry.zh-CN.md) | 按数据与选择规模选控件，校验就近呈现 |
| [数据展示](https://github.com/ant-design/ant-design/blob/2835f19ded08f5171a8316880df01aa943fb0968/docs/spec/data-display.zh-CN.md) | 描述列表、表格、标签等展示组件的选择 |
| [数据格式](https://github.com/ant-design/ant-design/blob/2835f19ded08f5171a8316880df01aa943fb0968/docs/spec/data-format.zh-CN.md) | 数值、金额、日期与缺失值的统一格式 |
| [文案](https://github.com/ant-design/ant-design/blob/2835f19ded08f5171a8316880df01aa943fb0968/docs/spec/copywriting.zh-CN.md) | 用户视角、表述一致、重要信息在前、标点与语气 |
| [按钮](https://github.com/ant-design/ant-design/blob/2835f19ded08f5171a8316880df01aa943fb0968/docs/spec/buttons.zh-CN.md) | 按钮区位置、主次、顺序、溢出折叠与动词文案 |
| [数据列表](https://github.com/ant-design/ant-design/blob/2835f19ded08f5171a8316880df01aa943fb0968/docs/spec/data-list.zh-CN.md) | 查询、筛选、分页、下钻、批量、新建、删除与列表工具栏 |
| [亲密性](https://github.com/ant-design/ant-design/blob/2835f19ded08f5171a8316880df01aa943fb0968/docs/spec/proximity.zh-CN.md) | 相关内容靠近、无关内容拉开，间距表达分组 |
| [对齐](https://github.com/ant-design/ant-design/blob/2835f19ded08f5171a8316880df01aa943fb0968/docs/spec/alignment.zh-CN.md) | 标签、字段、提交区与数值列的对齐 |
| [对比](https://github.com/ant-design/ant-design/blob/2835f19ded08f5171a8316880df01aa943fb0968/docs/spec/contrast.zh-CN.md) | 主次操作与标题层级的对比 |
| [重复](https://github.com/ant-design/ant-design/blob/2835f19ded08f5171a8316880df01aa943fb0968/docs/spec/repetition.zh-CN.md) | 同类元素重复同一形式，页面模板一致 |
| [直截了当](https://github.com/ant-design/ant-design/blob/2835f19ded08f5171a8316880df01aa943fb0968/docs/spec/direct.zh-CN.md) | 能直接编辑的内容就地编辑，详情平铺不做无谓折叠 |
| [足不出户](https://github.com/ant-design/ant-design/blob/2835f19ded08f5171a8316880df01aa943fb0968/docs/spec/stay.zh-CN.md) | 小操作用弹层与气泡确认，不跳页 |
| [简化交互](https://github.com/ant-design/ant-design/blob/2835f19ded08f5171a8316880df01aa943fb0968/docs/spec/lightweight.zh-CN.md) | 低频操作收进菜单，hover 与焦点时再显露 |
| [提供邀请](https://github.com/ant-design/ant-design/blob/2835f19ded08f5171a8316880df01aa943fb0968/docs/spec/invitation.zh-CN.md) | 可操作之处有可发现的入口与状态提示 |
| [巧用过渡](https://github.com/ant-design/ant-design/blob/2835f19ded08f5171a8316880df01aa943fb0968/docs/spec/transition.zh-CN.md) | 过渡只解释添加、删除、展开与状态变化 |
| [即时反应](https://github.com/ant-design/ant-design/blob/2835f19ded08f5171a8316880df01aa943fb0968/docs/spec/reaction.zh-CN.md) | 每次输入与点击都有即时反馈 |
| [数据可视化页](https://github.com/ant-design/ant-design/blob/2835f19ded08f5171a8316880df01aa943fb0968/docs/spec/visualization-page.zh-CN.md) | 概览、监控、分析与明细模板；重点在左上，一卡一主题 |
| [详情页](https://github.com/ant-design/ant-design/blob/2835f19ded08f5171a8316880df01aa943fb0968/docs/spec/detail-page.zh-CN.md) | 基础详情平铺、分割线分组、复杂信息分卡片与页签 |

### 设计模式（探索）

| 主题 | Fly 对应要求 |
| --- | --- |
| [概览](https://github.com/ant-design/ant-design/blob/2835f19ded08f5171a8316880df01aa943fb0968/docs/spec/research-overview.zh-CN.md) | 探索中的模式按场景选用，不当作固定数量要求 |
| [表单页](https://github.com/ant-design/ant-design/blob/2835f19ded08f5171a8316880df01aa943fb0968/docs/spec/research-form.zh-CN.md) | 单列基础表单、分组阈值、分步表单、设置与登录模板 |
| [工作台](https://github.com/ant-design/ant-design/blob/2835f19ded08f5171a8316880df01aa943fb0968/docs/spec/research-workbench.zh-CN.md) | 待办、常用入口、按频次布置与新手引导 |
| [列表页](https://github.com/ant-design/ant-design/blob/2835f19ded08f5171a8316880df01aa943fb0968/docs/spec/research-list.zh-CN.md) | 单列查询表格、双栏筛选、易扫读与可寻性 |
| [结果页](https://github.com/ant-design/ant-design/blob/2835f19ded08f5171a8316880df01aa943fb0968/docs/spec/research-result.zh-CN.md) | 结果页慎用、标题结构、引导操作不超过 2 项 |
| [异常页](https://github.com/ant-design/ant-design/blob/2835f19ded08f5171a8316880df01aa943fb0968/docs/spec/research-exception.zh-CN.md) | 403、404、读取失败的说明与出路 |
| [导航](https://github.com/ant-design/ant-design/blob/2835f19ded08f5171a8316880df01aa943fb0968/docs/spec/research-navigation.zh-CN.md) | 全局导航、页头、下钻与返回；面包屑与返回按钮不并用 |
| [消息与反馈](https://github.com/ant-design/ant-design/blob/2835f19ded08f5171a8316880df01aa943fb0968/docs/spec/research-message-and-feedback.zh-CN.md) | 成功与失败在原地或跳转时的反馈方式，后台操作的通知 |
| [空状态](https://github.com/ant-design/ant-design/blob/2835f19ded08f5171a8316880df01aa943fb0968/docs/spec/research-empty.zh-CN.md) | 新手引导、完成或清空、无数据三类空态 |

### 可视化、动效与图形化

| 主题 | Fly 对应要求 |
| --- | --- |
| [可视化](https://github.com/ant-design/ant-design/blob/2835f19ded08f5171a8316880df01aa943fb0968/docs/spec/visual.zh-CN.md) | 按时间、比较、分布、流程、占比选图；轴、图例、标签与 tooltip 不误导 |
| [动效](https://github.com/ant-design/ant-design/blob/2835f19ded08f5171a8316880df01aa943fb0968/docs/spec/motion.zh-CN.md) | 自然、高效、克制；时长与曲线取 token |
| [图形化](https://github.com/ant-design/ant-design/blob/2835f19ded08f5171a8316880df01aa943fb0968/docs/spec/illustration.zh-CN.md) | 插画只用于帮助理解状态或业务，风格一致；不采用其配色 |
