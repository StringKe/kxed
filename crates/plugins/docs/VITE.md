# 生成 Vite 插件

本地开发时，用 Vite 代理后端、同步 [TypeScript 客户端](RPC-TS.md)，并协调 Web SSR、PWA 开关、热更新打包与发布防呆预检。主包的 `vite` feature 包含 `rpc-ts`。命令离线运行，无需向 `App` 注册插件。

## 生成插件

在 Rust 项目中启用 feature，假设前端目录为 `web/`。

```toml
[dependencies]
kxed = { version = "0.0.19-alpha", features = ["vite"] }
```

```bash
cargo run -- vite plugin web/kxed-vite.ts
cargo run -- vite plugin --check web/kxed-vite.ts
cargo run -- vite plugin --rev
```

| 参数 | 结果 |
| --- | --- |
| 输出路径 | 原子写入指定文件，如 [kxed-vite.ts](../../../examples/web-spa/web/kxed-vite.ts)。改传 `-` 将源码写到 stdout |
| `--check` 加输出路径 | 逐字节比较，不写入。文件缺失或不同则失败，去掉 `--check` 重新生成 |
| `--rev` | 只打印 `KXED_PLUGIN_REV`。不能附加路径或 `--check` |

## 在 Vite 中启用

在同目录的 [vite.config.ts](../../../examples/web-spa/web/vite.config.ts) 中导入生成的插件。从 Vite 提供的地址打开页面。若代理返回 403，先确认浏览器没有直连后端。

```ts
import { defineConfig } from 'vite'
import { kxed } from './kxed-vite'

export default defineConfig({
  plugins: [kxed()],
})
```

| `backend.mode` | 进程与代理 |
| --- | --- |
| `spawn`（默认） | 构建并启动后端，等 `/readyz` 就绪。构建失败时保留旧进程 |
| `attach` | 连接 `backend.target` 或读取 `backend.addrFile`，适合已有服务。`vite preview` 也使用此模式 |
| `off` | 不启动、不代理，只同步类型，适合 Tauri / Capacitor / 自研 WebView |

### 多端目标、SSR、热更新打包与 PWA

`kxed()` 支持以下扩展配置项（保留 `types.target: 'desktop'` 与 `types.desktop` 向后兼容别名）：

- **`types.target` 与 `types.localDescribe`**：支持 `'web' | 'tauri' | 'capacitor' | 'webview' | 'nsh'`（以及兼容别名 `'desktop'`）；`localDescribe` 指定本地/宿主描述 JSON（保留 `desktop` 别名）。
- **`ssr`**：不再在 `build.ssr` 时跳过插件。开发期启用 `ssr: { enabled: true }` 会拉起 `vite build --ssr --watch` 增量重建 `dist/server/ssr.js` 并刷新 `dist/server/build-id` 联动 `WebSsrPlugin` 热重载；构建期自动扫描禁止导入（`node:fs` / `node:net` / `node:child_process` 等），写入 `build-id`，并可调用 `backend.bin web-ssr check`（或 `ssr.checkCommand`）执行离线 QuickJS 冒烟校验。
- **`delivery`**：客户端构建结束后生成 `dist/web/asset-manifest.json`，自动剔除 `sw.js` 并打包标准化归档 `dist/delivery/bundle.kxpkg.zip` 与 `bundle.json`，同时支持按 `delivery.packs` 生成 `dist/delivery/packs/<id>/pack.kxpkg.zip` 与 `pack.json`。
- **`pwa`**：通过虚拟模块 `virtual:kxed-pwa` 导出 `swAllowed` 与 `registerServiceWorker()`；在 `vite dev` 以及 `tauri` / `capacitor` / `webview` / `desktop` 目标下自动禁用 SW 注册并在 dev 时返回自注销脚本，避免开发缓存或原生 A/B 槽热更新冲突。Web 生产构建期按 `pwa.precache`（默认随 `pwa.enabled` 开启）自动生成 `precache-manifest.json`，并向自定义 `sw.js` 替换或前置注入 `self.__KXED_PRECACHE_MANIFEST`。
- **发布防呆预检（`safety`）**：release 构建禁止宿主配置出现 `devUrl`、`server.url`、`cleartext: true`、`dev_origin` 或 `csp: null`，并禁止原生壳产物携带 `sw.js` 或 `serviceWorker.register(...)`。

### 子路径多 SPA 开发

匹配 `static_files.spas` 时，`base` 用同源绝对路径，如 `/admin/`。相对路径、`//` 前缀和带协议的 URL 会被预检拒绝。

```ts
import { defineConfig } from 'vite'
import { kxed } from './kxed-vite'

export default defineConfig({
  base: '/games/wingo/',
  plugins: [kxed()],
})
```

默认 `proxy.prefixes` 仍为 `['/_rpc']`。子页面直接用 `fetch('/_rpc/...')` 和 `wsTransport('/_rpc/ws')`，不要加 `base` 前缀。见 [Vite 教程](../../../docs/guide/31-frontend-vite.md)。
