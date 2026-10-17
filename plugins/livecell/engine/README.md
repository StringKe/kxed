# kxed-livecell

`kxed-livecell` 是 Server-Driven UI 的组件 runtime。页面结构与交互由 Rust 定义，浏览器回传事件并更新 HTML。crate 提供生命周期、类型化 HTML、字段存储、wire protocol、morph、通知和内嵌资产，不依赖 `kxed-core`、facade 或 Fabric。

## 使用

```toml
[dependencies]
kxed-livecell = { git = "https://github.com/StringKe/kxed.git" }
```

kxed 还没有发布到 crates.io，依赖写成 git 依赖，见[仓库 README 快速开始](../../../README.md#快速开始)。

应用可把 `LivecellRuntime` 与 `Layout` 接入自己的 transport，也可启用 kxed 的 `livecell` feature，注册 `LivecellPlugin`。自定义限额通过 `LivecellRuntime::with_limits` 或 `LivecellPlugin::with_limits` 校验。

HTML 元素从 `kxed_livecell::elements` 导入。字段与布局由 [SDUI](../sdui/README.md) 提供，Resource 与 CRUD 由独立的 [Fly](../fly/README.md) 提供。

界面文案用 Fluent（FTL）写进 `Catalog`，语法错误或重复定义在构建时失败。locale 在 mount 时协商一次并随 page 保存，render 中用 `RenderCtx::t` 取文案，查不到时依次回退到默认语言、英文与 key 本身；组件声明期就要给出的文案用 `Text::msg` 存 key，渲染时按 page 的语言解析。

## 文档与示例

- [runtime 合同](../../../docs/LIVECELL.md)：生命周期、事件、协议、morph、资产、安全和多进程恢复。
- [host adapter](../plugin/README.md)：HTTP/WebSocket、身份和 mesh 接线。
- [基础示例](../../../examples/livecell-foundation/README.md)：可运行的页面与交互。
- [集群示例](../../../examples/livecell-cluster/README.md)：Pinned 转发、共享上传和 owner 故障后的重挂。
- [浏览器扩展指南](../../../docs/LIVECELL-COMPONENT.md)：通过 `window.$kxed` 注册插件、hook、directive 与 effect。

## 浏览器构建

在本目录执行：

```bash
vp check
vp exec tsc --noEmit
vp test
vp run bundle
test -z "$(git status --porcelain --untracked-files=all -- assets/)"
```

唯一入口为 `browser/index.ts`，一次 `vp pack` 生成 `assets/runtime.js` 和 source map，供 Rust 内嵌。`package.json` 保持 private，不发布 npm SDK 或类型声明。第三方通过页面里的 `window.$kxed` 接入，不加载第二份 runtime。

Alpine 使用 CSP 构建，Alpine 与 Morph 都是 [vendor IIFE](assets/vendor/README.md)，按 Morph -> runtime -> 第三方 before_alpine 脚本 -> Alpine 的顺序加载，不进入 runtime bundle。runtime 在 `alpine:init` 时注册 magic、`browser/components/` 下的 Alpine.data 组件并赋值 `window.$kxed`。资产目录同时包含 vendor、`theme.js` 与主题 CSS，pack 不清空该目录。

`vp test` 里的 `alpine-csp`、`components-*` 与 `affordances` 用例用本机 Chrome（`KXED_BROWSER_CHROME` 可指定路径）在 `script-src 'self'` 的页面上加载真实 vendor 与从源码打包的 runtime。

## Rust 验证

```bash
cargo test --locked -p kxed-livecell
```

完整仓库验证见 [贡献指南](../../../CONTRIBUTING.md)。
