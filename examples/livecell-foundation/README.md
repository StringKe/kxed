# livecell-foundation

单实例零前端构建工具链下，系统化演示 Livecell、SDUI 与 Fly 的全套服务端驱动界面能力：涵盖实时表单校验、URL 同步数据表、树形拖拽重排、SVG 趋势图、富文本与代码编辑器、浮层防裁切以及 Fly CRUD 四页。

## 核心看点

- [页面](src/pages/mod.rs)的 `LiveComponent::render` 直接返回 `view!`，用 `{chrome::nav_bar("/")}` 和 `{form::page_a(ctx, name)}` 组合导航与表单。[表单](src/pages/form.rs)用 `ctx.render(country_schema())` 或 `ctx.render_ref(&avatar)` 传递当前页面的字段值和校验结果。
- **实时校验与提交同源**：表单通过 `Schema::bind` 直接绑定后端 procedure，字段级 `.live()` 即时反馈与最终提交共用一套校验规则，全程运行在 `script-src 'self'` 严格 CSP 下，见 [SDUI 校验与提交面](../../crates/livecell/docs/SDUI.md#校验与提交面)。
- **复杂表格与树形交互**：内置查询参数与浏览器地址栏双向同步，支持多列排序、三态筛选、分组汇总、父子半选联动树形表以及行拖拽持久化重排，见 [SDUI 组件](../../crates/livecell/docs/SDUI.md)。
- **服务端推送局部刷新**：严格分离异步 `mount` 加载与同步 `render` 快照，`ClockPlugin` 每 2 秒向 `public:clock` 推送时间并做局部 DOM morph，见 [Livecell 运行时合同](../../crates/livecell/docs/LIVECELL.md)。
- **双模式安全上传与后台任务**：同时演示内存文件魔数嗅探上传（`UploadHandler`）与三段式签名 URL 直传（`FileUpload::direct()`），并在 Fly 便签页经 `LivecellAppCtx` 提交持久导出任务，见 [Fly 应用层](../../crates/livecell/docs/FLY.md)。

| 代表路由 | 演示能力重点 |
| --- | --- |
| `/`、`/a`、`/b` | `.live()` 即时校验、禁用字段防篡改剔除、双模式上传、实时时钟流推送与 `ExportNotes` 后台任务提交 |
| `/users`、`/plan` | 地址栏状态同步数据表、分组与汇总行、父子联动勾选树形表及拖拽上下重排 |
| `/detail`、`/editors` | `Infolist` 嵌套只读详情、服务端 SVG 统计图，以及按需加载静态资产的 Trix、Prism 与 Markdown 编辑器 |
| `/components`、`/widgets`、`/overlays`、`/sizes` | 评分、验证码、日历、Repeater、快捷键、页签、滚动容器浮层防裁切与四档尺寸矩阵 |
| `/panel`、`/notes` | 独立 `PanelLayout` 动态导航裁剪，以及 Fly `Panel` 一键生成的便签增删改查四页与批量动作 |

## 本地运行

示例使用内存集合与内存 SQLite，无需 Node.js 或外部数据库，在仓库根目录启动并监听 `127.0.0.1:18082`：

```bash
cargo run --locked -p kxed-example-livecell-foundation
```

## 验证请求

在新标签页直接打开 `http://127.0.0.1:18082/b`，点击「Ping」。通知应显示「from B」并在约 5 秒后消失。重新打开该地址后直接点「Page A」，页面应在同一文档内完成切换。两条路径都能检验首次加载组件脚本的行为。

浏览器打开 `http://127.0.0.1:18082/` 即可逐页交互体验。也可在终端用 `curl` 核对内置静态运行时、首屏 32 位单实例 page token 与表格 URL 查询参数挂载：

```bash
curl --fail --silent --output /dev/null http://127.0.0.1:18082/_livecell/runtime.js
curl --fail --silent --output /dev/null http://127.0.0.1:18082/_livecell/style.css
curl --fail --silent http://127.0.0.1:18082/ | grep -o 'data-livecell-page="[0-9a-f]\{32\}"'
curl --fail --silent 'http://127.0.0.1:18082/users?users_sort=name&users_dir=desc&users_page=2&users_f_role=admin' \
  | grep -o 'data-livecell-page="[0-9a-f]\{32\}"'
```

运行组件单测与真实 Chrome 端到端回归套件（多实例集群与自定义控件扩展见 [livecell-cluster](../livecell-cluster/README.md) 与 [livecell-custom-field](../livecell-custom-field/README.md)）：

```bash
cargo test --locked -p kxed-example-livecell-foundation
cargo xtask gate --only browser-regression
```

## 关键源码

| 文件 | 职责 |
| --- | --- |
| [src/main.rs](src/main.rs)、[src/clock.rs](src/clock.rs) | 组装 `SecurityPlugin`、`LivecellPlugin`、直传模拟存储与每 2 秒广播的 `ClockPlugin` |
| [src/upload.rs](src/upload.rs)、[src/direct_storage/mod.rs](src/direct_storage/mod.rs) | 带容量淘汰的文件魔数内存 `UploadHandler` 与进程内签名 URL 直传端点 |
| [src/pages/contact.rs](src/pages/contact.rs)、[src/pages/form.rs](src/pages/form.rs) | `Schema::bind` 绑定 `contact.save` mutation 与首屏交互表单 |
| [src/pages/users.rs](src/pages/users.rs)、[src/pages/plan.rs](src/pages/plan.rs) | URL 同步数据表、树形父子联动勾选与行拖拽重排 |
| [src/pages/detail/mod.rs](src/pages/detail/mod.rs)、[src/pages/editors.rs](src/pages/editors.rs) | `Infolist` 下钻详情、内联 SVG 趋势图与三类富文本/代码编辑器 |
| [src/pages/components.rs](src/pages/components.rs)、[src/pages/locked.rs](src/pages/locked.rs) | 复合选择器、只读与禁用锁定保护、多状态卡片与独立分页 |
| [src/pages/overlays.rs](src/pages/overlays.rs)、[src/pages/widgets/mod.rs](src/pages/widgets/mod.rs)、[src/pages/sizes.rs](src/pages/sizes.rs) | 浮层防裁切、Alpine CSP 小部件与 `xs` 至 `lg` 尺寸对齐页 |
| [src/admin/mod.rs](src/admin/mod.rs)、[src/notes/mod.rs](src/notes/mod.rs)、[src/notes/export.rs](src/notes/export.rs) | Fly `Panel` 便签四页、行级与批量动作，以及 `ExportNotes` 后台任务 |
