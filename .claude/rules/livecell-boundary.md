---
paths:
  - "crates/livecell/**"
  - "crates/plugins/src/livecell/**"
  - "examples/livecell-foundation/**"
  - "examples/livecell-cluster/**"
  - "examples/livecell-custom-field/**"
  - "examples/fly-tenant/**"
  - "examples/full-admin/**"
  - "examples/identity-staff-oidc/**"
  - "crates/kxed/tests/integration/livecell*"
description: kxed-livecell 渲染时机、授权边界、多进程一致与样式约束
---
按[界面参考](../references/livecell.md)选择组件、表格、后台和传输手册。生命周期见 [Livecell](../../crates/livecell/docs/LIVECELL.md)，构建方法见[包说明](../../crates/livecell/README.md)。

- `render` 保持同步，异步取数放在 `mount`/`event`/`info`/只读 `query`；一次性副作用只在 `MountReason::Initial` 执行。
- Resource 为显式契约；写操作经 service 执行并基于可信 `Viewer` 强制租户与行级授权（隐藏控件不替代授权）。Fly 内置账户登录使用用户名、密码与可选 TOTP，不实现邮件自助重置或邮件 MFA。
- N>1 缺 `InstalledLivecellMesh` 时 `LivecellPlugin::build` 须 fail-closed；`UploadHandler` 与 `livecell.assets.local_dir` 须全集群共享或一致。处理[跨节点上传](../../crates/livecell/docs/LIVECELL.md#读取上传上下文)时要考虑本机没有页面上下文的情况。
- 仅用普通 CSS、语义 class 或 `style!`，禁止原子类 CSS 框架与 PostCSS；SDUI 保持产品无关，Fly 遵循 `crates/livecell/docs/FLY-DESIGN.md`（区分加载/空态/错误/拒权，不填虚构数据）。
- browser runtime（`runtime.js`）保持单入口单 bundle，按需加载的脚本在 `crates/livecell/web/build/bundles.ts` 的 `BUNDLES` 里各登记一个入口；模板表达式限于 Alpine CSP 子集；样式与脚本只改 `crates/livecell/web/src/`，`assets/` 由构建生成、不手改；构建与验证在 `crates/livecell/web` 下运行 `vp run bundle`、`vp check`、`vp test`。
- Fly 后台能力遵循「即时生效、系统自做、按可逆性与影响面定摩擦、统一心智模型」原则：资源写操作优先通过 `audit_entity()` 开启自动审计并挂通用修改记录子表；行内开关/下拉与动作确认保持单一事实源；表单高危保存用 `FormConfirm`，批量/高危预演用 `ResourceAction::with_preview()`；无注册项的系统页默认隐藏导航。
