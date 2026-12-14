# 生成 Vite 插件

本地开发时，用 Vite 代理后端并同步 [TypeScript 客户端](RPC-TS.md)。主包的 `vite` feature 包含 `rpc-ts`。命令离线运行，无需向 `App` 注册插件。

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
| `off` | 不启动、不代理，只同步类型，适合 Tauri |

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
