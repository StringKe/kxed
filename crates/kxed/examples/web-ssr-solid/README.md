# 用 SolidJS 2 验证服务端渲染、水合和离线缓存

`WebSsrPlugin` 在进程内用 QuickJS-NG 执行 SolidJS 的 `renderToStream`，浏览器接管后可保存笔记、切换主题或通过沙箱子应用读取概览。笔记保存在服务进程内，重启后恢复示例数据。

## 构建前端产物

使用 Node.js 22.12 以上和 npm。示例从仓库中的 [`@kxed/solid`](../../../../clients/solid/README.md) 读取 `dist`，首次检出需要先构建该包。在仓库根目录依次执行，后续 Rust 命令也使用这个目录。

```sh
web=crates/kxed/examples/web-ssr-solid/web
npm ci --prefix clients/solid
npm run build --prefix clients/solid
npm ci --prefix "$web"
npm run typecheck --prefix "$web"
npm run build --prefix "$web"
```

构建脚本依次生成两套文件，再用 [write-build-id.mjs](web/scripts/write-build-id.mjs) 生成校验清单。

- `dist/web/` 是唯一对外提供静态访问的目录。
- `dist/server/ssr.js` 和 `dist/server/build-id` 由宿主加载。若哈希不匹配，重新构建整套产物。`WEB_SSR_DIR` 应指向同时含 `server/` 与 `web/` 的 `dist` 目录。

## 离线冒烟检查与运行

先静态检查服务端包中的受限导入，再在沙箱中执行一次离线渲染。命令成功时打印 SHA-256、输出字节数和耗时。

```sh
cargo run --locked -p kxed --features web-ssr --example web-ssr-solid -- \
  web-ssr check crates/kxed/examples/web-ssr-solid/web/dist/server/ssr.js
```

需要检查指定页面时，可在命令末尾加 `--request request.json --stack-limit 1048576`。这个字节数与示例调试服务设置的 1 MiB 栈一致。`request.json` 只覆盖绝对地址 `url` 和 `context.plugins`，例如下列内容。

```json
{"url":"http://127.0.0.1:8911/notes/42","context":{"plugins":{"siteDemo":{"badge":"offline check"}}}}
```

插件初始数据和请求 Cookie 各自独立。验证主题 Cookie 仍需启动服务。示例 Service Worker 激活时会清理同源下不属于当前缓存版本的缓存。为避免影响其他开发应用，以下示例使用单独的本机端口。

```sh
KXED__SERVER__HTTP__BIND=127.0.0.1:8911 \
  cargo run --locked -p kxed --features web-ssr --example web-ssr-solid
```

打开[示例首页](http://127.0.0.1:8911/)。省略监听变量时服务默认使用 `127.0.0.1:8080`。对外地址与监听地址不同时，设置 `WEB_SSR_ORIGIN` 指向浏览器使用的来源。

## 验证页面

| 操作 | 预期结果 |
| --- | --- |
| 检查首页 HTML，再保存一条笔记 | 首屏已包含渲染结果、`html[data-theme]`、水合脚本和 `#__KXED_DATA__`。保存成功后重新查询 `demo.overview`，新笔记和总数可见 |
| 切换深色主题并刷新 | `demo.set_theme` 写入 `theme` Cookie。刷新后的初始 HTML 已带 `data-theme="dark"`。SSR 只接收允许的 `theme` 和 `locale` Cookie |
| 打开 `/settings-spa` | 返回未渲染的 `index.html`，响应包含 `Cache-Control: no-cache` |
| 访问 `/legacy-home`、`/gone`、`/missing` | 分别重定向到 `/`、返回自定义 410 页面和 404 页面 |
| 通过底部沙箱 `iframe` 请求概览，再尝试保存 | `MessageChannel` 允许 `demo.overview`。宿主拒绝 `demo.save_note` 并通过消息返回 403 `subapp_permission_denied`，笔记数量不变 |

`/manifest.webmanifest`、`/sw.js` 和 `/icon.svg` 由 Rust 路由提供。[Service Worker](web/public/sw.js) 只处理同源 GET。`/assets/` 优先读缓存，页面导航优先访问网络，成功且不含 `no-store` 的文档可作为离线回退。`/_rpc/` 下的 GET 需要网络，离线时返回 503。POST 写入不经过该缓存逻辑。

开发时可设置 `WEB_SSR_DEV_VITE=1`，让插件监听 `dist/server/ssr.js` 变化并注入 `/@vite/client`。该开关不负责运行 Vite，需自行提供客户端脚本，并在修改服务端代码后更新构建产物。

[服务端入口](main.rs) · [SolidJS 页面](web/src/app.tsx) · [SSR 模块文档](../../../plugins/docs/WEB-SSR.md)
