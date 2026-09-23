---
type: rules
name: livecell-boundary
description: kxed-livecell 的依赖边界、同步 render 与取数时机、Resource 与租户边界、多进程与资产边界、样式禁令和 browser runtime 产物合同
priority: high
applyTo:
  - "plugins/livecell/**"
  - "examples/livecell-foundation/**"
  - "examples/livecell-cluster/**"
  - "crates/kxed/tests/livecell*.rs"
---

`kxed-livecell`、`kxed-livecell-sdui`、`kxed-livecell-fly` 与 `kxed-plugin-livecell` 组成 Server-Driven UI (SDUI) framework。四者是独立 crate，都不依赖 facade 或 Fabric。UI 结构、内容和行为由服务端 Rust 定义，浏览器只做 morph 与事件回传。

基础分层是 `kxed-livecell` <- `kxed-livecell-sdui` <- `kxed-livecell-fly`。runtime 层拥有 component lifecycle、类型化 HTML、wire protocol、字段值存储、资产解析与 browser runtime；SDUI 拥有字段、布局、动作、表格、详情、仪表盘、通知、面板骨架和主题槽位；Fly 拥有 Resource 契约、CRUD 页面与 service 调用。`kxed-plugin-livecell` 是 host adapter，依赖 `kxed-core` 与 runtime，可选 SDUI，不反向依赖 Fly；它拥有 HTTP/WebSocket 接线、`LivecellMesh` SPI 与跨节点转发。facade 的 `livecell-fly` 隐含 `livecell-sdui`，后者隐含 `livecell`。组件树不直接执行 SQL，写操作在 handler 中经 service 完成。

`render` 是同步的，异步取数只能在 `mount` 与 event 里做：导航可见树、表格记录与详情数据都要预先算好再交给渲染。`MountReason::Initial` 才是业务首次进入，`Navigate` 与 `Remount` 下不重做一次性副作用。

Resource 是显式契约，不从模型元数据推断表单与表格。Fly 的 `access` 在每次 mount、event 与列表取数时检查权限；数据操作接收可信 `Viewer`，service 在每条查询、总数与写入中表达租户和行级条件。隐藏控件不能替代服务端授权。认证是用户名加密码加可选 TOTP，不做邮件，密码重置、邮箱验证、更换邮箱与邮件 MFA 都不实现。

page 状态在持有进程内存中；facade 注入 `InstalledLivecellMesh`，plugin 据此做 Pinned tag 转发与 store 快照重挂。N>1 进程缺注入时 `LivecellPlugin::build` fail-closed，不静默退化成单进程。N>1 部署下 UploadHandler 必须写全集群可读共享存储，`livecell.assets.local_dir` 指向的本地覆盖目录内容也必须全集群一致。

样式使用普通 CSS 文件、语义 class 或组件内 `style!`，禁止 Tailwind CSS、utility CSS framework 和 PostCSS。

browser runtime 属于 `kxed-livecell`。唯一入口是 `engine/browser/index.ts`，一次 `vp pack` 只产出 `assets/runtime.js` 与 source map 两件，没有第二套 bundle，也不发布类型声明：不生成 `api.d.ts`，pack 不设 `globalName` 与 `clean`，package 保持 `private` 且没有 `files`、`types`、`exports`。接入点是页面里的 `window.$kxed`，第三方用普通脚本注册插件。Alpine 与 Morph 必须按 Morph -> Alpine core -> runtime 的顺序以仓库内 vendor IIFE 加载，不进 bundle；schema 层的编辑器依赖同样 vendor 后按字段挂载。其他 browser 依赖按成熟度和维护状态选择；在 `plugins/livecell/engine` 下用 `vp run bundle`、`vp check`、`vp test`。

运行时合同见 `docs/LIVECELL.md`，基础组件见 `docs/SDUI.md`，应用层见 `docs/FLY.md`，完整教程见 `docs/FLY-GUIDE.md`。`livecell` reference 只维护阅读入口，不复制这些合同。
