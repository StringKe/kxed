# Livecell 组件运行时

> 属于 [kxed](https://crates.io/crates/kxed) 全栈 Rust 后端框架生态：[官网](https://kxed.dev) | [在线文档](https://kxed.dev/docs) | [源码仓库](https://github.com/StringKe/kxed) | [主包 crates.io](https://crates.io/crates/kxed)

`kxed-livecell` 是服务端驱动界面（Server-Driven UI）的组件运行时：页面结构与交互逻辑用 Rust 编写，浏览器回传事件并按增量 DOM morph 局部更新页面。在 `kxed` 主包中启用 `livecell` feature 后，直接从 `kxed::plugins::livecell` 导入本运行时的全部公开类型与宿主插件 `LivecellPlugin`。

## 快速上手

业务应用推荐启用主包 `kxed = { version = "0.0.1-alpha", features = ["livecell"] }`（见[仓库 README 快速开始](../../../README.md#快速开始)）。单独依赖底层运行时 crate 时在 `Cargo.toml` 中声明：

```toml
[dependencies]
kxed-livecell = "0.0.1-alpha"
```

- 默认无必选 feature；启用 `testing` feature 额外导出真浏览器端到端测试驱动 `LiveBrowser`。
- 在完整 `kxed` 应用中，启用 `livecell` feature 即可通过 `kxed::plugins::livecell` 一并获得运行时与 HTTP / WebSocket 接入。

<!-- 不编译：本 README 未挂入 lib.rs doctest，组件测试的完整可编译写法见 docs/LIVECELL.md -->
```rust,ignore
use kxed_livecell::elements::{HtmlButton, HtmlP, HtmlSection, ToHtml};
use kxed_livecell::{ComponentEvent, EventCtx, Html, LiveComponent, LiveError, LiveResult, LivecellRuntime, RenderCtx, Viewer};

#[derive(Default)]
struct Counter(u32);

impl LiveComponent for Counter {
    async fn event(&mut self, event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        match event.target.as_str() {
            "inc" => Ok(self.0 += 1),
            other => Err(LiveError::not_found(format!("unknown event {other}"))),
        }
    }

    fn render(&self, _ctx: RenderCtx<'_>) -> Html {
        HtmlSection::new()
            .child(HtmlP::new().child(Html::text(&format!("Count: {}", self.0))))
            .child(HtmlButton::new().r#type("button").data("livecell-click", "inc").child(Html::text("+1")))
            .to_html()
    }
}

let runtime = LivecellRuntime::default();
runtime.page("/", Counter::default)?;
let mut page = runtime.test("/", Viewer::anonymous()).await?;
```

## 核心入口

| 核心入口 | 职责 |
| --- | --- |
| `LivecellRuntime`、`LivecellLimits` | 页面路由登记、挂载、事件分派、跨进程重挂与容量限额校验（`with_limits`） |
| `LiveComponent`、`MountCtx`、`EventCtx`、`RenderCtx` | 组件生命周期回调、字段错误回传、通知投递与同步渲染上下文 |
| `Html`、`elements`、`html!`、`Layout`、`style!`、`script!` | 类型化 HTML 构建、首屏文档组装与内容哈希去重的静态资产登记 |
| `Catalog`、`Text`、`Language` | Fluent（FTL）多语言目录构建、编译期语法校验与页面级语言回退解析 |
| `LiveTest`、`LiveBrowser` | 进程内无浏览器组件测试驱动（支持 `component_name` 类型定位与 `interaction_summary` 字段动作摘要），以及 `testing` feature 下的 Chrome 端到端测试驱动 |

关键分层与多语言约定：

- **上下游分工**：本 crate 只提供组件生命周期、字段存储与浏览器通信协议，不依赖 `kxed-core` 或 `kxed-fabric`；通用表单字段与表格由 [SDUI](../sdui/README.md) 提供，管理后台骨架与 CRUD 由 [Fly](../fly/README.md) 提供，进程级接线由 [`kxed-plugin-livecell`](../plugin/README.md) 负责。
- **多语言解析**：界面文案使用 Fluent（FTL）写入 `Catalog`，语法错误或重复 key 在构建期直接报错。页面语言在 `mount` 时协商一次并随页面保存，渲染期用 `RenderCtx::t` 读取，缺失时按「默认语言 -> 英文 -> key 原文」回退；声明期静态文案使用 `Text::msg(key)` 延迟到渲染时解析。

## 文档与示例

- [Livecell 运行时合同](docs/LIVECELL.md)：生命周期、事件、wire 协议、morph、静态资产、安全边界与多进程恢复。
- [宿主插件接入](../plugin/README.md)：HTTP / WebSocket 路由、身份复核与跨节点转发接线。
- [浏览器与自定义组件指南](../sdui/docs/LIVECELL-COMPONENT.md)：通过 `window.$kxed` 注册插件、hook、directive 与 effect。
- [基础示例](../../../examples/livecell-foundation/README.md) 与 [集群示例](../../../examples/livecell-cluster/README.md)：单机交互页面与多节点故障自动重挂。

## 浏览器构建与本地验证

浏览器侧源码位于 `browser/index.ts`，打包输出为 `assets/runtime.js` 及 source map 并内嵌进 Rust 二进制。在本目录执行前端检查与打包：

```bash
vp check
vp exec tsc --noEmit
vp test
vp run bundle
test -z "$(git status --porcelain --untracked-files=all -- assets/)"
```

- **打包边界**：`package.json` 保持私有，不发布独立 npm 包或类型声明；第三方脚本统一通过页面全局对象 `window.$kxed` 扩展，禁止加载第二份 runtime。
- **加载顺序**：Alpine 采用 CSP 构建，与 Morph 同为 [vendor IIFE](assets/vendor/README.md)，按「Morph -> runtime -> 第三方 before_alpine 脚本 -> Alpine」顺序加载。runtime 在 `alpine:init` 事件中注册 magic、`browser/components/` 下的组件并挂载 `window.$kxed`。
- **真机浏览器单测**：`vp test` 在 `script-src 'self'` 页面中启动本机 Chrome（可通过 `KXED_BROWSER_CHROME` 指定路径）加载真实 vendor 与打包产物。

运行 Rust 单元与集成测试（完整仓库门禁见 [贡献指南](../../../CONTRIBUTING.md)）：

```bash
cargo test --locked -p kxed-livecell
```
