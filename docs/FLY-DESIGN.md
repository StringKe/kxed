# Fly 设计规范

Fly 面向 Panel、Dashboard、Manager 和 Admin 等企业后台。设计首先服务于查找信息、判断状态、录入数据和完成业务操作。计划管理、审批、调度等具体业务由应用定义，Fly 提供一致的页面结构和操作规则。

本规范约束 Fly 的默认页面、后台主题和官方 Fly 示例。SDUI 是类似 Flux UI 的通用组件库，可以脱离 Fly 用于不同产品；它提供组合和定制能力，不强制采用 Fly 的后台设计。功能与安全合同见 [Fly](FLY.md)，通用组件 API 见 [SDUI](SDUI.md)。设计规范描述页面应遵守的行为，具体 revision 的验证结果放在 [验收记录](verification/README.md)。

## 依据与分层

参考范围为 Ant Design [docs/spec 全目录](https://github.com/ant-design/ant-design/tree/230af2a36430609a5164569522bfd0065dd0c059/docs/spec)，固定到 commit `230af2a36430609a5164569522bfd0065dd0c059`。该目录包含 42 个主题、84 份中英文文档。源码通过 `gh api` 读取，主题索引见本文末尾。

采用其中企业后台的信息组织、视觉层级和交互原则。研究文档、案例和示意图用于判断场景，不作为强制模块数量或业务模型。中英文的历史示例存在数值差异时，以本文明确的 token 和行为为准。默认主色依据 colors 文档的 `#1677ff`，不沿用旧图标示例中的品牌色。

| 层 | 设计职责 |
| --- | --- |
| Livecell | 事件派发、焦点和输入状态保护、页面更新、连接与恢复状态 |
| SDUI | 通用字段、按钮、表格、反馈、布局、导航、样式槽位和无障碍语义；不依赖 Fly，不包含后台应用规则 |
| Fly | 基于 SDUI 的 Panel 组织、Resource 页面、CRUD 与关联流程、操作授权、账户和租户流程，以及本规范的后台主题和组合规则 |
| 应用 service | 业务规则、数据范围、事务、幂等、真实统计和操作结果 |

Fly 保持独立 crate。视觉规范不要求引入 React、Ant Design 组件库或 AntV。样式继续使用普通 CSS、语义 class 和主题 token，不引入 Tailwind、utility CSS framework 或 PostCSS。

## 设计原则

- 自然：按用户角色、业务对象和操作目标组织功能，采用后台常见的导航与输入方式。
- 确定：相同操作具有相同名称、位置、样式、权限和反馈。隐藏入口不代替服务端授权。
- 有效：首屏呈现当前任务所需信息，每个区域有明确用途，不添加装饰性指标、无意义卡片或重复说明。
- 渐进：高频操作直接可见，低频操作放入次级区域。复杂能力按任务需要展开，保留熟练用户的操作效率。

## 全局视觉

| 项目 | 默认规则 |
| --- | --- |
| 字体 | 使用系统 sans-serif 字体栈，正文 14px、行高 22px；小屏输入至少 16px，避免浏览器输入缩放 |
| 字号 | 正文、辅助信息、区块标题、页面标题形成有限层级；页面内通常使用 3 至 5 档 |
| 字重 | 正文 400，强调 500，标题 600；不用大面积粗体代替信息分组 |
| 间距 | 以 8px 为主步进；紧密关联内容可用 4px；常用区块间距 16px 和 24px |
| 颜色 | 主色 `#1677ff`；成功、警告、错误使用稳定的语义颜色；文字、边框和背景使用中性色 |
| 对比 | 正文与背景对比目标 ≥ 7:1；辅助文字 ≥ 4.5:1；焦点与操作边界可辨，不仅靠颜色表示状态 |
| 圆角 | 默认控件 6px，保持同类组件一致；不把所有区域做成悬浮卡片 |
| 阴影 | 普通表面无阴影。弹出面板与阻断对话框共用阴影样式。对话框使用遮罩，并位于普通弹出面板上层 |
| 暗色 | 使用同一套语义 token 调整背景、文字、边框和状态色，保留相同信息层级 |
| 图标 | 使用一致的图标家族和视觉尺寸；图标按钮必须有可访问名称，必要时提供 tooltip |
| 图形资产 | 只在有助于理解状态或业务时使用；保持风格一致和授权清晰，不生成填充版面的插图 |

数字使用等宽数字字形。金额、百分比和同类数值按小数位与单位统一展示，数值列右对齐。缺失数据采用一致的占位文本或明确原因，不显示为 0。日期、时间和金额的时区、精度与单位由应用明确，不能由浏览器自行猜测业务含义。

Fly 的 `ADMIN_STYLE` 在 `.kxed-fly` 内提供后台主题。品牌色保留 `#1677ff`，文字链接与实心按钮采用更深的 `#0958d9`，以满足小字号的对比要求；暗色使用对应的浅色前景。Fly 的 Panel 和账户流程应用此主题，SDUI 的默认外观和其他消费者不受影响。

## Panel 与导航

桌面布局使用稳定的侧栏、顶部工具区和可伸缩主内容区。1440px 可作为设计参考宽度，同时适配 1280px、1366px 和 1920px；页面不能依赖某个固定屏幕宽度。窄屏收起侧栏，保留可访问的展开按钮、遮罩关闭和键盘退出。主内容可收缩，长表格在自身容器内滚动。

侧栏按业务对象和任务组织，通常控制在三层以内。当前页面与父分组状态清晰。全局账户、租户和帮助位于全局工具区，页面的新增、保存、导出等操作留在页面内。品牌链接指向明确入口，链接名称描述目的地。

页面只保留一个主标题。标题说明当前对象或任务，副标题只补充必要信息。面包屑用于表达有价值的层级，不重复只有一个层级的侧栏名称；详情和编辑页应提供明确的返回路径。层级过深时折叠中间段，不能让面包屑撑宽页面。

列表进入详情再返回时应保留筛选、排序、分页或游标以及适用的滚动位置。深链接必须能重建页面状态。导航切换、页面更新和错误反馈保留合理的焦点位置，不能把用户送回文档开头。

## 页面模式

### Manager 与 Resource 列表

页面顺序为标题与主要动作、查询条件、表格工具、结果和分页。查询条件、排序、列选择、密度等视图操作与业务写入操作分组。常用动作直接呈现，低频动作收进更多菜单。

文本列左对齐，数值列右对齐，状态、时间和动作尽量保持一行。长内容允许换行或省略后查看完整内容，不截断唯一识别信息。可排序列明确当前方向。批量操作仅在存在选择时显示，明确当前选择数量和范围，执行前对每条记录重新授权。

标准分页可以显示页码与可信总数，结果不超过一页时省略无效翻页按钮。游标分页只显示可用的前后方向和每页数量，不伪造总数、页码或末页。更改查询条件时重置分页边界。加载、空结果和读取失败必须区分。

### 新建与编辑

默认单列表单，相关字段按业务语义分组。只有短而相关的字段才并列，不能为压缩页面把长标签和输入挤在多列。标签位置保持一致，多语言默认采用顶部标签。必填、选填、单位、限制和示例在操作前可发现。

输入控件按数据与选择规模确定。少量互斥选项适合 radio，更多选项使用 select 或搜索选择。立即生效的 switch 和等待提交的 checkbox 必须让用户能区分。密码与验证码使用正确的 autocomplete，密码不回显、不进入可恢复页面快照。

校验错误就近显示在字段旁，同时保留允许恢复的输入。服务错误显示在当前操作区域，说明如何重试或修正，不只弹出短暂 toast。提交期间显示忙碌状态并防止重复提交，成功后给出结果或导航。取消与返回不会静默提交。离开未保存表单时按真实的丢失风险提示，不为只读页面添加确认。

### 详情与关联管理

优先使用平铺的标题、状态、关键属性和相关记录。数据多且主题独立时再采用 tabs。关联列表保留父记录上下文，新增、编辑、关联与解除关联不能丢失父记录地址和权限范围。删除目标与仅解除关联必须使用不同的名称和反馈。

详情页操作按用户目标排序。简单修改可在当前页面或局部弹层完成，复杂编辑进入可深链接的编辑页。跨页后保留返回上下文。敏感字段根据查看权限投影，不用 CSS 隐藏代替数据裁剪。

### Dashboard 与工作台

先确定角色和任务，再选择概览、监控或分析页面。工作台优先显示待办、常用入口和与当前工作相关的数据。Dashboard 先展示关键概览，再提供筛选和下钻；重要指标位于上方或主要阅读位置。

模块数量取决于业务，不能为了满足示例中的数量填充卡片。一个区域围绕一个主题，强相关数据放在一起。每项指标明确时间范围、更新时间、单位和必要的分母或来源。无数据、读取失败、过期数据与真实的 0 必须区分。

趋势使用时间序列图，类别比较使用合适的比较图，比例、分布和关系按各自语义选图。坐标、范围、图例和 tooltip 不误导；必要时同时提供表格或文字摘要。筛选与下钻传递真实查询条件。禁止示例随机数冒充应用运行数据。

### 账户、租户与管理设置

登录、二次验证、个人资料、密码、TOTP 和租户选择按独立任务分组。普通保存与安全操作不共用含糊的按钮。修改密码、关闭 TOTP 和退出等操作有明确结果，失效身份不能继续访问旧页面或旧连接。

租户切换显示当前租户和允许进入的租户。切换完成后进入新上下文，不能保留前一租户的记录、选择或表单。身份校验与数据隔离仍由服务端完成。认证合同限于用户名、密码和可选 TOTP，不引入邮件流程。

## 动作、反馈和状态

同一操作组最多一个主要动作。次要操作使用默认或轻量样式。并列判断如批准与拒绝可采用同等强调。危险操作与常用操作保持可辨距离，以明确动词命名。只有实现了真实撤销时才能承诺撤销；不可撤销操作采用贴近上下文的确认，阻断对话框只用于必须作出决定的情况。

| 状态 | 呈现与恢复 |
| --- | --- |
| 首次使用或尚无记录 | 说明该区域的用途；有权限时提供对应的新建动作 |
| 筛选结果为空 | 说明没有匹配结果，提供清除或调整筛选 |
| 工作已完成 | 呈现完成状态，不强行添加新建或重试 |
| 权限不足 | 隐去受保护内容，提供允许访问的返回路径；不用空列表伪装 |
| 页面不存在 | 说明目标不可用，提供安全返回或导航 |
| 读取失败 | 保留安全的上下文，显示重试入口；不输出 SQL、密钥或内部堆栈 |
| 正在加载或提交 | 保持布局稳定，标记忙碌区域；不能把旧数据当成已更新数据 |
| 长任务 | 展示真实进度或阶段；只有服务支持取消时提供取消操作 |
| 保存成功 | 页面结果本身清晰时不重复弹通知；需要确认时使用简短的状态反馈 |
| 后台任务完成或失败 | 使用可追踪的通知或任务记录，不强制打断当前输入 |
| 连接中断或会话失效 | 明确说明状态与恢复入口；身份失效后停止派发受保护操作 |

错误信息与相关字段或操作建立可访问关联。动态状态使用合适的 live region，避免重复朗读。单个操作的错误不清空整个表单，权限失效则必须清除受保护的数据。

## 交互质量

所有操作可用键盘完成，焦点顺序与视觉顺序一致。焦点样式在明暗主题下可见。对话框管理初始焦点、焦点约束和关闭后的焦点返回；关闭弹层不丢弃需要用户确认的输入。表格使用语义表头，排序、选择和分页按钮有明确名称和状态。

动画只解释展开、收起、添加、删除和状态变化。采用短过渡，保留操作连续性，遵守 `prefers-reduced-motion`。禁止入场编排、无业务含义的闪烁、强制轮播和伪造进度。异步更新不能突然改变列宽、滚动位置或正在编辑的字段。

文案使用具体对象和动作，名称在导航、标题、按钮、校验和结果中一致。避免重复标签的 placeholder、无意义欢迎语、夸张成功反馈和框架实现术语。框架、协议、数据库和节点信息只出现在确实需要它们的运维页面。

## 来源覆盖

以下分组覆盖参考目录的全部 42 个主题。链接指向本规范采用的固定源码版本，同一主题的英文文档用于交叉阅读。

| Ant Design 主题 | Fly 对应要求 |
| --- | --- |
| [introduce](https://github.com/ant-design/ant-design/blob/230af2a36430609a5164569522bfd0065dd0c059/docs/spec/introduce.zh-CN.md)、[values](https://github.com/ant-design/ant-design/blob/230af2a36430609a5164569522bfd0065dd0c059/docs/spec/values.zh-CN.md)、[overview](https://github.com/ant-design/ant-design/blob/230af2a36430609a5164569522bfd0065dd0c059/docs/spec/overview.zh-CN.md)、[cases](https://github.com/ant-design/ant-design/blob/230af2a36430609a5164569522bfd0065dd0c059/docs/spec/cases.zh-CN.md) | 企业后台任务、确定性、组件复用与场景选择 |
| [alignment](https://github.com/ant-design/ant-design/blob/230af2a36430609a5164569522bfd0065dd0c059/docs/spec/alignment.zh-CN.md)、[proximity](https://github.com/ant-design/ant-design/blob/230af2a36430609a5164569522bfd0065dd0c059/docs/spec/proximity.zh-CN.md)、[contrast](https://github.com/ant-design/ant-design/blob/230af2a36430609a5164569522bfd0065dd0c059/docs/spec/contrast.zh-CN.md)、[repetition](https://github.com/ant-design/ant-design/blob/230af2a36430609a5164569522bfd0065dd0c059/docs/spec/repetition.zh-CN.md) | 对齐、关联分组、主次与一致性 |
| [layout](https://github.com/ant-design/ant-design/blob/230af2a36430609a5164569522bfd0065dd0c059/docs/spec/layout.zh-CN.md)、[font](https://github.com/ant-design/ant-design/blob/230af2a36430609a5164569522bfd0065dd0c059/docs/spec/font.zh-CN.md)、[colors](https://github.com/ant-design/ant-design/blob/230af2a36430609a5164569522bfd0065dd0c059/docs/spec/colors.zh-CN.md)、[dark](https://github.com/ant-design/ant-design/blob/230af2a36430609a5164569522bfd0065dd0c059/docs/spec/dark.zh-CN.md) | 自适应布局、文字层级、语义 token 与暗色 |
| [icon](https://github.com/ant-design/ant-design/blob/230af2a36430609a5164569522bfd0065dd0c059/docs/spec/icon.zh-CN.md)、[illustration](https://github.com/ant-design/ant-design/blob/230af2a36430609a5164569522bfd0065dd0c059/docs/spec/illustration.zh-CN.md)、[shadow](https://github.com/ant-design/ant-design/blob/230af2a36430609a5164569522bfd0065dd0c059/docs/spec/shadow.zh-CN.md) | 图标一致性、有用途的图形、真实层级 |
| [navigation](https://github.com/ant-design/ant-design/blob/230af2a36430609a5164569522bfd0065dd0c059/docs/spec/navigation.zh-CN.md)、[research-navigation](https://github.com/ant-design/ant-design/blob/230af2a36430609a5164569522bfd0065dd0c059/docs/spec/research-navigation.zh-CN.md) | Panel 侧栏、全局工具、面包屑与返回上下文 |
| [buttons](https://github.com/ant-design/ant-design/blob/230af2a36430609a5164569522bfd0065dd0c059/docs/spec/buttons.zh-CN.md)、[direct](https://github.com/ant-design/ant-design/blob/230af2a36430609a5164569522bfd0065dd0c059/docs/spec/direct.zh-CN.md)、[invitation](https://github.com/ant-design/ant-design/blob/230af2a36430609a5164569522bfd0065dd0c059/docs/spec/invitation.zh-CN.md)、[lightweight](https://github.com/ant-design/ant-design/blob/230af2a36430609a5164569522bfd0065dd0c059/docs/spec/lightweight.zh-CN.md) | 操作主次、直接编辑、可发现入口与渐进披露 |
| [data-entry](https://github.com/ant-design/ant-design/blob/230af2a36430609a5164569522bfd0065dd0c059/docs/spec/data-entry.zh-CN.md)、[research-form](https://github.com/ant-design/ant-design/blob/230af2a36430609a5164569522bfd0065dd0c059/docs/spec/research-form.zh-CN.md) | 字段选择、表单组织、校验和提交 |
| [data-display](https://github.com/ant-design/ant-design/blob/230af2a36430609a5164569522bfd0065dd0c059/docs/spec/data-display.zh-CN.md)、[data-format](https://github.com/ant-design/ant-design/blob/230af2a36430609a5164569522bfd0065dd0c059/docs/spec/data-format.zh-CN.md)、[data-list](https://github.com/ant-design/ant-design/blob/230af2a36430609a5164569522bfd0065dd0c059/docs/spec/data-list.zh-CN.md)、[research-list](https://github.com/ant-design/ant-design/blob/230af2a36430609a5164569522bfd0065dd0c059/docs/spec/research-list.zh-CN.md) | 信息展示、格式、列表操作与两种分页 |
| [detail-page](https://github.com/ant-design/ant-design/blob/230af2a36430609a5164569522bfd0065dd0c059/docs/spec/detail-page.zh-CN.md)、[stay](https://github.com/ant-design/ant-design/blob/230af2a36430609a5164569522bfd0065dd0c059/docs/spec/stay.zh-CN.md) | 详情、关联与原处完成操作 |
| [visual](https://github.com/ant-design/ant-design/blob/230af2a36430609a5164569522bfd0065dd0c059/docs/spec/visual.zh-CN.md)、[visualization-page](https://github.com/ant-design/ant-design/blob/230af2a36430609a5164569522bfd0065dd0c059/docs/spec/visualization-page.zh-CN.md)、[research-workbench](https://github.com/ant-design/ant-design/blob/230af2a36430609a5164569522bfd0065dd0c059/docs/spec/research-workbench.zh-CN.md) | 角色工作台、指标、图表与下钻 |
| [feedback](https://github.com/ant-design/ant-design/blob/230af2a36430609a5164569522bfd0065dd0c059/docs/spec/feedback.zh-CN.md)、[reaction](https://github.com/ant-design/ant-design/blob/230af2a36430609a5164569522bfd0065dd0c059/docs/spec/reaction.zh-CN.md)、[research-message-and-feedback](https://github.com/ant-design/ant-design/blob/230af2a36430609a5164569522bfd0065dd0c059/docs/spec/research-message-and-feedback.zh-CN.md) | 操作前、中、后的反馈与通知选择 |
| [research-empty](https://github.com/ant-design/ant-design/blob/230af2a36430609a5164569522bfd0065dd0c059/docs/spec/research-empty.zh-CN.md)、[research-exception](https://github.com/ant-design/ant-design/blob/230af2a36430609a5164569522bfd0065dd0c059/docs/spec/research-exception.zh-CN.md)、[research-result](https://github.com/ant-design/ant-design/blob/230af2a36430609a5164569522bfd0065dd0c059/docs/spec/research-result.zh-CN.md)、[research-overview](https://github.com/ant-design/ant-design/blob/230af2a36430609a5164569522bfd0065dd0c059/docs/spec/research-overview.zh-CN.md) | 空态、异常、操作结果和模式适用范围 |
| [motion](https://github.com/ant-design/ant-design/blob/230af2a36430609a5164569522bfd0065dd0c059/docs/spec/motion.zh-CN.md)、[transition](https://github.com/ant-design/ant-design/blob/230af2a36430609a5164569522bfd0065dd0c059/docs/spec/transition.zh-CN.md)、[copywriting](https://github.com/ant-design/ant-design/blob/230af2a36430609a5164569522bfd0065dd0c059/docs/spec/copywriting.zh-CN.md) | 连续性、减少动态效果和具体文案 |
