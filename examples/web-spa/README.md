# 开发和发布 Vite 单页应用

开发时让 Vite 启动 Rust 服务并代理接口。构建后由后端托管静态文件，验证刷新深链接仍能显示页面。

## 开发启动

以下命令都在仓库根目录执行。先用 npm 按锁文件安装前端依赖。

```bash
npm ci --prefix examples/web-spa/web
```

启动 Vite 开发服务器。

```bash
npm --prefix examples/web-spa/web run dev
```

打开 Vite 打印的地址，登录并尝试订阅。插件负责启动后端、同步 `web/src/kxed-rpc.ts` 并代理 `/_rpc`、`/_rpc/ws` 和 `/api`。退出 Vite 时后端一同停止。

## 检查前端类型和接口定义

检查前端 TypeScript 类型。

```bash
npm --prefix examples/web-spa/web run typecheck
```

使用后端二进制校验单文件插件与生成客户端是否与当前版本一致（在仓库根目录执行）。

```bash
cargo build --locked -p kxed-example-web-spa
./target/debug/kxed-example-web-spa vite plugin --check examples/web-spa/web/kxed-vite.ts
./target/debug/kxed-example-web-spa rpc describe | ./target/debug/kxed-example-web-spa rpc ts --check - examples/web-spa/web/src/kxed-rpc.ts
```

需要重新生成时去掉 `--check` 即可。

## 验证生产构建和同源托管

构建前端静态产物到 `examples/web-spa/web/dist`。

```bash
npm --prefix examples/web-spa/web run build
```

通过 `KXED__STATIC_FILES__SPA__DIR`（或 `KXED_ENV=production`）启动后端同源托管 SPA。

```bash
KXED__STATIC_FILES__SPA__DIR=examples/web-spa/web/dist \
  cargo run --locked -p kxed-example-web-spa
```

启动后可访问 `http://127.0.0.1:8080/` 与深链接 `http://127.0.0.1:8080/about`。

- HTML 页面（`/`、`/about`）返回 `200`、`Cache-Control: no-cache`、`Vary: Accept` 与默认 SPA CSP。
- 哈希静态资源（`/assets/<hash>.js`、`/assets/<hash>.css`）返回 `public, max-age=31536000, immutable`。
- 缺失静态资源（如 `/assets/missing.js`）与未知接口路径（如 `/_rpc/nope`、`/api/nope`）严格返回 `404`（非 HTML）。

> [!NOTE]
> 本机 HTTP 测试 Cookie 登录时可以临时设 `KXED__SESSION__COOKIE__SECURE=false`。生产 HTTPS 保持 `session.cookie.secure = true`。
