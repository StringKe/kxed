# web-spa：kxed + Vite 前后端分离与同源 SPA 托管示例

本示例演示在**不放宽任何后端安全配置**（`security.cors.allow_origins = []`、开启 CSRF、开启 WebSocket Origin 校验）的前提下，使用 `@kxed/vite-plugin`（由二进制命令 `./app vite plugin` 生成的单文件 `web/kxed-vite.ts`）与 `static_files.spa` 完成开发联调与生产同源托管。

## 演示内容

- **匿名查询**（`board.status`）：读取当前会话状态与任务板列表。
- **同源 Cookie 会话**（`POST /api/login`、`POST /api/logout`）：通过 `SessionPlugin` + `AuthPlugin::with_sessions()` 建立与撤销 HTTP-only 会话 Cookie，dev 代理与生产 SPA 托管下均保持同源。
- **鉴权写入**（`board.create`、`board.toggle`）：未登录调用返回 401，登录后创建或切换任务并广播变更。
- **实时订阅**（`board.events`）：经同源 `/_rpc/ws` 推送任务创建与切换事件。
- **客户端深链接路由**：支持 `/` 与 `/about`，生产模式下由 `static_files.spa` 回退 `index.html` 并附带默认 SPA CSP（无 `unsafe-inline`）。

## 1. 开发启动（一条命令）

先在前端目录安装依赖（只需一次）：

```bash
cd examples/web-spa/web
npm install
```

在 `examples/web-spa/web` 目录启动 Vite 开发服务器：

```bash
npm run dev
```

`vite.config.ts` 中的 `kxed()` 插件会自动执行以下流程：

1. 编译并启动 `kxed-example-web-spa` 后端（绑定本机回环随机端口）。
2. 执行离线的 `rpc describe | rpc ts` 同步生成 `web/src/kxed-rpc.ts`。
3. 同源代理 `/_rpc`（含 `/_rpc/ws`）与 `/api`，保持 `Host` 与 `Origin` 原样。
4. 监听 `examples/web-spa/src` 与 `examples/web-spa/config`，代码变更自动重编重启并同步契约，退出 Vite 时自动回收后端进程。

## 2. 类型校验与契约同步检查

检查前端 TypeScript 类型：

```bash
cd examples/web-spa/web
npm run typecheck
```

使用后端二进制校验单文件插件与生成客户端是否与当前版本一致（在仓库根目录执行）：

```bash
cargo build --locked -p kxed-example-web-spa
./target/debug/kxed-example-web-spa vite plugin --check examples/web-spa/web/kxed-vite.ts
./target/debug/kxed-example-web-spa rpc describe | ./target/debug/kxed-example-web-spa rpc ts --check - examples/web-spa/web/src/kxed-rpc.ts
```

需要重新生成时去掉 `--check` 即可。

## 3. 生产构建与 `static_files.spa` 同源托管

构建前端静态产物到 `examples/web-spa/web/dist`：

```bash
cd examples/web-spa/web
npm run build
```

回到仓库根目录，通过 `KXED__STATIC_FILES__SPA__DIR`（或 `KXED_ENV=production`）启动后端同源托管 SPA：

```bash
KXED__STATIC_FILES__SPA__DIR=examples/web-spa/web/dist \
  cargo run --locked -p kxed-example-web-spa
```

启动后可访问 `http://127.0.0.1:8080/` 与深链接 `http://127.0.0.1:8080/about`：

- HTML 页面（`/`、`/about`）返回 `200`、`Cache-Control: no-cache`、`Vary: Accept` 与默认 SPA CSP。
- 哈希静态资源（`/assets/<hash>.js`、`/assets/<hash>.css`）返回 `public, max-age=31536000, immutable`。
- 缺失静态资源（如 `/assets/missing.js`）与未知接口路径（如 `/_rpc/nope`、`/api/nope`）严格返回 `404`（非 HTML）。

> [!NOTE]
> 本机无 TLS 的 `http://127.0.0.1:8080` 验证 Cookie 登录时，可在开发态（默认 `KXED_ENV=development`）运行，或临时附加 `KXED__SESSION__COOKIE__SECURE=false`。生产 HTTPS 环境下请保持 `session.cookie.secure = true`（默认）。
