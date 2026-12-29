# 开发和发布 Vite 单页应用

这个任务板在浏览器里渲染。开发时 Vite 启动 Rust 服务并代理接口，构建后由后端同源托管静态文件。要对照服务器生成首屏、浏览器接管和 PWA，请运行主包里的 [web-ssr-solid](../../crates/kxed/examples/web-ssr-solid/README.md)。

写法见 [Vite 与 SPA 托管教程](../../docs/guide/31-frontend-vite.md)和 [Vite 手册](../../crates/plugins/docs/VITE.md)。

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

### 验证登录、写入和推送

1. 在两个标签页打开同一个 Vite 地址。未登录时可以看任务列表和事件流。直接新建任务，应收到未登录提示，列表不增加记录。
2. 在一个标签页输入演示用户名并登录。`/api/login` 只校验去掉首尾空格后的用户名长度（1 到 32 个字符）。这个示例用它演示同源 Cookie 会话，不能用于实际账号验证。
3. 新建任务，对照另一页的事件流。切换完成状态，确认两页显示相同的任务 ID 和状态。刷新后应能重新读取服务端当前列表。
4. 退出后再次尝试写入，应被拒绝。重启后端会重建内存任务板。

状态查询与事件订阅允许匿名，创建与切换需要登录。见[服务端过程](src/procedures.rs)、[会话路由](src/auth_routes.rs)、[客户端传输选择](web/src/rpc.ts)和[订阅处理](web/src/main.ts)。如果页面可用但事件不更新，先检查 `/_rpc/ws` 是否经过[开发代理](web/vite.config.ts)，再检查两页是否都已订阅。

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

先停止开发服务器，避免占用同一个后端端口。通过 `KXED__STATIC_FILES__SPA__DIR`（或 `KXED_ENV=production`）启动后端同源托管 SPA。

```bash
KXED__STATIC_FILES__SPA__DIR="$PWD/examples/web-spa/web/dist" \
  cargo run --locked -p kxed-example-web-spa
```

启动后可访问 [首页](http://127.0.0.1:8080/) 与[深链接](http://127.0.0.1:8080/about)。用不同的 `Accept` 和路径核对回退边界。

```bash
curl --silent --show-error --dump-header - --output /dev/null -H 'Accept: text/html' http://127.0.0.1:8080/about
curl --silent --show-error --dump-header - --output /dev/null -H 'Accept: text/html' http://127.0.0.1:8080/assets/missing.js
curl --silent --show-error --dump-header - --output /dev/null -H 'Accept: application/json' http://127.0.0.1:8080/api/nope
```

- HTML 页面（`/`、`/about`）返回 `200`、`Cache-Control: no-cache`、`Vary: Accept` 与默认 SPA CSP。
- 哈希静态资源（`/assets/<hash>.js`、`/assets/<hash>.css`）返回 `public, max-age=31536000, immutable`。
- 缺失静态资源（如 `/assets/missing.js`）与未知接口路径（如 `/_rpc/nope`、`/api/nope`）严格返回 `404`（非 HTML）。

> [!NOTE]
> 本机 HTTP 测试 Cookie 登录时可以临时设 `KXED__SESSION__COOKIE__SECURE=false`。生产 HTTPS 保持 `session.cookie.secure = true`。
