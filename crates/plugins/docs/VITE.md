# 生成 Vite 插件

[官方插件](README.md) · [Vite 单页示例](../../../examples/web-spa/README.md)

主包的 `vite` 特性包含 `rpc-ts`。先用离线命令生成前端插件，再把它加入 Vite 配置。开发时可代理后端、同步 [TypeScript 客户端](RPC-TS.md)。构建时可选择 SSR 校验、PWA 预缓存和热更新打包。Rust 应用无需为生成命令注册插件。

## 生成插件

在 Rust 项目中启用 feature，假设前端目录为 `web/`。

```toml
[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", branch = "main", features = ["vite"] }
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
| `spawn`（默认） | 构建并启动后端，等 `/readyz` 就绪。构建失败时保留旧进程。后端二进制无法执行时给出错误提示，不会让开发服务器崩溃。停止或重启与进行中的启动竞态时，不遗留后端进程 |
| `attach` | 连接 `backend.target` 或读取 `backend.addrFile`，适合已有服务。`vite preview` 也使用此模式 |
| `off` | 不启动、不代理，只同步类型，适合 Tauri / Capacitor / 自研 WebView |

### 多端目标、SSR、热更新打包与 PWA

以下参数传给前端的 `kxed()` 函数。SSR、交付打包和 PWA 默认都关闭。选项定义和默认值见 [Vite 配置源码](../assets/vite-plugin/src/options.ts)。

| 目标 | 选择 |
| --- | --- |
| 客户端类型 | `types.target` 默认 `web`，还支持 `tauri`、`capacitor`、`webview`、`nsh`。本地描述文件用 `types.localDescribe`，兼容旧的 `desktop` 目标和同名字段 |
| 文件监听 | 项目位于名为 `target` 的目录下时仍监听改动，只忽略项目内的 Rust 构建输出 |
| 获取过程描述 | `types.source` 默认 `cli`，也可选 `http`。CI 可打开 `types.check` 检查已生成文件 |
| 调试服务端渲染 | 开启 `ssr.enabled`，增量重建 `dist/server/ssr.js`，刷新 `build-id`，由 [Web SSR](WEB-SSR.md) 加载 |
| 核对 SSR 产物 | 构建时检查禁止导入的模块。`ssr.check` 默认 `true`，配置了 `ssr.checkCommand` 或 `backend.bin` 时再做完整校验。前者优先，后者执行 `web-ssr check`。设为 `'static'` 或 `false` 时只检查导入 |

#### 构建热更新包与分包

以下示例在前端配置对象 `delivery` 的 `packs` 属性里列出分包。每项提供独立的 `id` 和源目录 `dir`。Rust 服务端的 `delivery.toml`负责提供[已发布内容的下载与签名](DELIVERY.md)。

```ts
import { defineConfig } from 'vite'
import { kxed } from './kxed-vite'

export default defineConfig({
  build: { outDir: 'dist/web' },
  plugins: [kxed({
    delivery: {
      enabled: true,
      version: '1.2.0',
      build: 12,
      minRuntime: '1.0.0',
      packs: [{ id: 'help', dir: 'packs/help', entry: 'index.html' }],
    },
  })],
})
```

构建结束后先检查 `dist/web/asset-manifest.json`，再核对 `dist/delivery/bundle.kxpkg.zip` 和 `bundle.json`。默认打包时排除 `sw.js`。上例还会生成 `dist/delivery/packs/help/` 下的 `pack.kxpkg.zip` 与 `pack.json`。产物需要另行发布，构建不会写入服务端的发布记录。

#### PWA 与发布检查

从 `virtual:kxed-pwa` 导入 `swAllowed` 和 `registerServiceWorker()`。开发服务器不注册 Service Worker。原生壳目标 `tauri`、`capacitor`、`webview` 和 `desktop` 也会禁用注册，避免浏览器缓存与原生更新机制冲突。

Web 构建开启 `pwa.enabled` 后，预缓存默认跟随开启。可用 `pwa.precache` 配置排除文件、输出文件名与注入点。默认生成 `precache-manifest.json`，向自定义 `sw.js` 注入 `self.__KXED_PRECACHE_MANIFEST`。

`tauri`、`desktop` 和 `capacitor` 目标在构建时自动检查默认位置的宿主配置文件。`webview` 和 Web 目标没有默认文件，要检查时在 `safety.configPaths` 列出路径。列出路径后，构建只检查这些文件。配置里出现 `devUrl`、`server.url`、`cleartext: true`、`dev_origin` 或 `csp: null` 时，构建失败。原生壳目标还会检查产物里的 `sw.js` 和直接注册 Service Worker 的代码。参见[构建与模式测试](../assets/vite-plugin/e2e/safety-and-modes.test.ts)。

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
