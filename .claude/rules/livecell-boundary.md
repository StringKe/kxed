---
paths:
  - "plugins/livecell/**"
  - "examples/livecell-foundation/**"
  - "examples/livecell-cluster/**"
  - "crates/kxed/tests/integration/livecell*"
description: kxed-livecell 的依赖边界、同步 render 与取数时机、Resource 与租户边界、多进程与资产边界、样式禁令和 browser runtime 产物合同
---
`kxed-livecell`、`kxed-livecell-sdui`、`kxed-livecell-fly` 与 `kxed-plugin-livecell` 组成 Server-Driven UI (SDUI) framework。四者是独立 crate，都不依赖 facade 或 Fabric。UI 结构、内容和行为由服务端 Rust 定义，浏览器只做 morph 与事件回传。

基础分层是 `kxed-livecell` <- `kxed-livecell-sdui` <- `kxed-livecell-fly`。runtime 层拥有 component lifecycle、类型化 HTML、wire protocol、字段值存储、资产解析与 browser runtime；SDUI 拥有字段、布局、动作、表格、详情、仪表盘、通知、面板骨架和主题槽位；Fly 拥有 Panel、Resource、CRUD、账户 service 契约与后台主题。`kxed-plugin-livecell` 是 host adapter，依赖 `kxed-core` 与 runtime，可选 SDUI 与 Fly；它拥有 HTTP/WebSocket、账户流程接线、`LivecellMesh` SPI 与跨节点转发。Fly 不依赖 host adapter。facade 的 `livecell-fly` 隐含 `livecell-sdui` 与 `auth-session`，SDUI 隐含 `livecell`。组件树不直接执行 SQL，写操作在 handler 中经 service 完成。

`render` 是同步的，异步取数在 `mount`、`event`、`info` 与只读 `query` 中完成：导航可见树、表格记录与详情数据都要预先算好再交给渲染。`MountReason::Initial` 才是业务首次进入，`Navigate` 与 `Remount` 下不重做一次性副作用。

Resource 是显式契约，不从模型元数据推断表单与表格。Fly 的 `access` 在每次 mount、event 与列表取数时检查权限；数据操作接收可信 `Viewer`，service 在每条查询、总数与写入中表达租户和行级条件。隐藏控件不能替代服务端授权。认证是用户名加密码加可选 TOTP，不做邮件，经邮件的自助密码重置、邮箱验证、更换邮箱与邮件 MFA 都不实现；忘记密码由运维用 `fly user password` 命令重置。

`FlyAccountPlugin` 注册登录、账户、租户和 TOTP 路由，复用 `AuthPlugin` 的可撤销 token/session 与 `SessionPlugin` 的 cookie 存储。`FlyAccounts` 实现账户 validator 与 PanelAccess。`AccountService` 拥有密码哈希、限流、成员资格、凭据版本与一次性代码的持久化。认证记录绑定 `Viewer`，WebSocket 和 Panel 操作重新验证；多实例的 store 由应用选为共享数据源。具体撤销合同见 `plugins/auth/docs/AUTH.md`。

page 状态在持有进程内存中；facade 注入 `InstalledLivecellMesh`，plugin 据此做 Pinned tag 转发与 store 快照重挂。N>1 进程缺注入时 `LivecellPlugin::build` fail-closed，不静默退化成单进程。N>1 部署下 UploadHandler 必须写全集群可读共享存储，`livecell.assets.local_dir` 指向的本地覆盖目录内容也必须全集群一致。

样式使用普通 CSS 文件、语义 class 或组件内 `style!`，禁止原子类 CSS 框架（utility CSS framework）和 PostCSS。

SDUI 是面向通用 Web 产品的组件库，可脱离 Fly 独立用于不同产品。Fly 是基于 SDUI 的应用层，面向 Panel、Dashboard、Manager 和 Admin。Fly 页面与后台主题遵守 `plugins/livecell/fly/docs/FLY-DESIGN.md` 覆盖的全部 42 个后台设计主题；这些应用规则不进入 SDUI 默认样式。SDUI 只提供可复用结构、样式接口、事件和无障碍行为。Fly 导航、表格、表单、详情、账户和仪表盘必须区分加载、空态、错误与权限拒绝，保持操作主次与返回上下文，不使用虚构指标或装饰性内容填充页面。

browser runtime 属于 `kxed-livecell`。唯一入口是 `plugins/livecell/engine/browser/index.ts`，一次 `vp pack` 只产出 `plugins/livecell/engine/assets/runtime.js` 与 source map 两件，没有第二套 bundle，也不发布类型声明：不生成 `api.d.ts`，pack 不设 `globalName` 与 `clean`，package 保持 `private` 且没有 `files`、`types`、`exports`。接入点是页面里的 `window.$kxed`，它与 magic、`Alpine.data` 组件都在 `alpine:init` 时注册，第三方 before_alpine 脚本顶层不能读 `window.$kxed`。页面脚本按 `plugins/livecell/engine/assets/theme.js`（同步首屏主题）-> Morph -> runtime -> 第三方 before_alpine -> Alpine CSP 构建的顺序加载，Morph 与 Alpine CSP 构建是仓库内 vendor IIFE，不进 bundle；模板表达式只用 Alpine CSP 子集；schema 层的编辑器依赖同样 vendor 后按字段挂载。其他 browser 依赖按成熟度和维护状态选择；在 `plugins/livecell/engine` 下用 `vp run bundle`、`vp check`、`vp test`。

运行时合同见 `plugins/livecell/engine/docs/LIVECELL.md`，基础组件见 `plugins/livecell/sdui/docs/SDUI.md`，应用层见 `plugins/livecell/fly/docs/FLY.md`，完整教程见 `plugins/livecell/fly/docs/FLY-GUIDE.md`。`livecell` reference 只维护阅读入口，不复制这些合同。
