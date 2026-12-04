# Vite 集成插件

> 属于 [kxed](https://crates.io/crates/kxed) 全栈 Rust 后端框架生态：[官网](https://kxed.dev) | [在线文档](https://kxed.dev/docs) | [源码仓库](https://github.com/StringKe/kxed) | [主包 crates.io](https://crates.io/crates/kxed)

为应用注册离线命令 `./app vite plugin`，输出与当前二进制版本绑定的单文件 Vite 集成插件 `kxed-vite.ts`。本特性不实现 `Plugin`，不链接 `/_rpc` 运行时，也无需在 `App` 上调用 `.plugin(..)`。

## 快速接入

### 第 1 步：开启特性

在后端 `Cargo.toml` 开启主包 `kxed` 的 `vite` 特性（隐含 `rpc-ts`）：

```toml
[dependencies]
kxed = { version = "0.0.14-alpha", features = ["vite"] }
```

### 第 2 步：输出或校验插件文件

```bash
cargo run -- vite plugin web/kxed-vite.ts
cargo run -- vite plugin --check web/kxed-vite.ts
cargo run -- vite plugin --rev
```

- `<out.ts>`：同目录临时文件加 `rename` 原子写入单文件插件；传入 `-` 时输出到标准输出。
- `--check <out.ts>`：逐字节比对已有文件与内嵌产物，一致返回成功，不一致以非零状态退出且不改盘（不可与 `-` 同用）。
- `--rev`：打印内嵌的 `KXED_PLUGIN_REV` 版本标识并退出，供插件运行期校验版本漂移。

### 第 3 步：在 `vite.config.ts` 中启用

```ts
import { defineConfig } from 'vite'
import { kxed } from './kxed-vite'

export default defineConfig({
  plugins: [kxed()],
})
```

### 子路径多 SPA 开发

插件支持非根同源绝对路径 `base`（例如 `base: '/admin/'`、`base: '/games/wingo/'`），可直接配合后端 `static_files.spas` 多 SPA 子路径部署进行本地联调：

```ts
import { defineConfig } from 'vite'
import { kxed } from './kxed-vite'

export default defineConfig({
  base: '/games/wingo/',
  plugins: [kxed()],
})
```

- 同源代理前缀 `proxy.prefixes`（默认 `['/_rpc']`）固定挂载在根路径 `/_rpc`，子路径页面内的 `fetch('/_rpc/...')` 与 `wsTransport('/_rpc/ws')` 无需额外改写。
- 启动预检仅允许以 `/` 开头且非 `//` 的同源绝对路径 `base`，相对路径（如 `./`）或带协议头的地址会被拒绝。
