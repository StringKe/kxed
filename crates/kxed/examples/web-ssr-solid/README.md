# 验证 Web SSR（嵌入式 QuickJS-NG + SolidJS 2 + PWA + 沙箱子应用）

本示例展示 `WebSsrPlugin` 的完整服务端渲染（SolidJS 2.0 `renderToStream` + `<Loading>`/`<Errored>`）、客户端水合、主题 Cookie 零闪屏、PWA 清单与 Service Worker 分级缓存，以及沙箱 `iframe` 子应用桥接。

## 构建前端产物

需要 Node.js 22+ 与 npm。在仓库根目录执行：

```sh
cd crates/kxed/examples/web-ssr-solid/web
npm install
npm run typecheck
npm run build
```

构建产物落在 `crates/kxed/examples/web-ssr-solid/web/dist/`：

- `dist/web/`：仅此目录对外提供静态访问
- `dist/server/` 下的 `ssr.js` 与 `build-id`：仅在进程内 QuickJS-NG 沙箱加载与启动核验

## 离线冒烟检查与运行

```sh
# 1. 构建期离线 QuickJS 冒烟检查（静态拦截 node:fs/net/child_process 等黑名单导入 + 沙箱空路由渲染）
cargo run -p kxed --features web-ssr --example web-ssr-solid -- web-ssr check crates/kxed/examples/web-ssr-solid/web/dist/server/ssr.js

# 2. 启动示例服务（默认监听 127.0.0.1:8080）
cargo run -p kxed --features web-ssr --example web-ssr-solid
```

启动后打开 `http://127.0.0.1:8080/` 验证：

- 首屏 HTML 已带完整 SolidJS 2 渲染结果（含 CSP nonce 水合脚本）、`html[data-theme]` 与由宿主自动注入的 `#__KXED_DATA__` 脱水数据；
- 切换主题写入 `theme` Cookie 后刷新页面，`<html data-theme="dark">` 在首屏阶段直接生效，无白屏闪屏；
- `/manifest.webmanifest` 与 `/sw.js` 由 `kxed::http::pwa` 下发，`/` 路由命中 SSR，`/settings-spa` 返回未渲染 `index.html`（`Cache-Control: no-cache`）；
- `/legacy-home` 返回同源 `302 -> /`，`/gone` 返回自定义 `410` 页，未知路径返回 `404`；
- 页面底部沙箱 `iframe` 可经受限 `MessageChannel` 调用 `demo.overview`，越权调用 `demo.save_note` 会被宿主拦截并返回 `403`。

开发期如需热重载 `ssr.js` 并自动注入 `/@vite/client`，可设置 `WEB_SSR_DEV_VITE=1`。

[服务端入口](main.rs) · [SolidJS 页面](web/src/app.tsx) · [SSR 模块文档](../../../plugins/docs/WEB-SSR.md)
