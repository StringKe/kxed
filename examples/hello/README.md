# Hello

最小的 kxed HTTP backend，给第一次接触框架的读者：一个 binary、一条路由，零环境变量启动。

## 演示的能力

- `App::new().routes(..).run()` 的最短写法，见 [起点](../../docs/guide/01-start.md)
- 框架自带的 `/healthz` 与 `/readyz` 运维端点

## 怎么跑

```bash
cargo run --locked -p kxed-example-hello
```

进程监听 `127.0.0.1:8080`，不需要外部服务。另开一个终端：

```bash
curl --fail http://127.0.0.1:8080/
curl --fail --silent http://127.0.0.1:8080/healthz; echo
curl --fail --silent http://127.0.0.1:8080/readyz; echo
```

## 预期输出

第一条返回 `src/main.rs` 里那条路由的文本，后两条返回 200 与固定的响应体；两个运维端点的响应体不带换行，所以命令后接 `echo`：

```text
hello from kxed
ok
ready
```

## 关键代码

- [src/main.rs](src/main.rs)：注册 `GET /` 并运行 App。

## 部署

增加进程时 handler 不用改，要改的是配置与 Cargo feature（跨主机的 Task 存储要打开 `task-postgres` 等 feature）。业务端口离开回环时要么注册 `SecurityPlugin`，要么在不带 cookie 会话、已有其他 CSRF 措施时显式设 `server.http.allow_without_security = true`，hello 不改代码，走后一条。绑定非回环地址之前，先看 [打包自有应用](../../deploy/README.md#打包自有应用) 与 [扩容前后对照](../../docs/SCALING.md#扩容前后对照)：前者给出这两条路径与 management 端口的设法，后者逐项列出多进程要改的配置与代码。

## 相关教程

- [起点](../../docs/guide/01-start.md)
- [配置](../../docs/guide/08-config.md)
