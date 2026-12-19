# 用渲染库调用 QuickJS 模板

只用渲染库编译一次模板，再连续渲染英文与印地语两个页面。不注册 HTTP 插件，也不起服务。

## 运行

在仓库根目录执行：

```sh
cargo run --locked -p kxed --features web-ssr --example ssr-render
```

输出两行整页 HTML，`<html lang>` 分别为 `en` 与 `hi`，标题按语言变化。第二次运行输出相同。

## 要点

- `SsrRenderer::new(SsrRenderConfig)` 预热 Worker 池，`compile` 返回可克隆的 `SsrTemplate`。
- `SsrTemplate::render(KxedSsrRequest)` 返回 `KxedSsrResult`，请求上下文沿用 web-ssr，模板内容放 `context.plugins` 的对应命名空间。
- 每次渲染使用独立 `AsyncContext`，模板不能依赖跨次变量，也调不到任何 Procedure。
- 并发、排队、超时和内存上限都在 `SsrRenderConfig` 上设置，默认值与错误含义见 [WEB-SSR.md](../../../plugins/docs/WEB-SSR.md)。
