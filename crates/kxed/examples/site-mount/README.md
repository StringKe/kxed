# 按主机名挂载站点产物

示例启动时把两版静态站点写进本机目录型对象存储，再按 `Host: demo.localhost` 从对象存储按需拉取并缓存。页面里的 `<!--ws:state-->` 由 HTML 钩子替换，`/switch/{version}` 路由在运行期切换版本。

## 运行示例

在仓库根目录执行以下命令。示例把对象与缓存放在 `target/site-mount-demo/`，监听地址沿用 `KXED__SERVER__HTTP__BIND`，缺省为 `127.0.0.1:8080`。

```sh
cargo run --locked -p kxed --features site-mount --example site-mount
```

保留服务进程，另开终端发送请求。使用 `--resolve` 让 `curl` 直接连接本机端口并带上对应主机名。

```sh
curl --resolve demo.localhost:8080:127.0.0.1 http://demo.localhost:8080/
curl --resolve demo.localhost:8080:127.0.0.1 http://demo.localhost:8080/assets/app-1a2b3c.js
curl --resolve demo.localhost:8080:127.0.0.1 http://demo.localhost:8080/missing
curl -i http://127.0.0.1:8080/switch/v2
curl --resolve demo.localhost:8080:127.0.0.1 http://demo.localhost:8080/
```

## 观察结果

| 请求 | 预期结果 |
| --- | --- |
| 首次访问首页 | 200 `text/html`，占位符替换成「主机 demo.localhost，路径 /」；`Cache-Control` 为 `no-cache` 并带 sha256 ETag |
| 请求脚本资源 | 200 `text/javascript`，`Cache-Control` 为 `public, max-age=31536000, immutable`，支持 `Range` 和 `HEAD` |
| 请求 `/missing` | 404，响应体来自站点的 `404.html` |
| `POST /switch/v2` 后再次访问首页 | 204 后首页立即显示「版本二」，不需要重启进程或重新构建对象存储 |
| 把 `Host` 改成未登记的主机名 | 404 错误响应 |

[入口源码](main.rs) · [站点挂载手册](../../../plugins/docs/SITE-MOUNT.md)
