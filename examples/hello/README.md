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
curl --fail http://127.0.0.1:8080/healthz
curl --fail http://127.0.0.1:8080/readyz
```

## 预期输出

第一条返回 `src/main.rs` 里那条路由的文本，后两条以 200 结束：

```text
hello from kxed
```

## 关键代码

- [src/main.rs](src/main.rs)：注册 `GET /` 并运行 App。

## 部署

增加进程只改配置，不改代码。绑定非回环地址之前，先看 [打包自有应用](../../deploy/README.md#打包自有应用) 与 [扩容前后对照](../../docs/SCALING.md#扩容前后对照)：前者说明 hello 这类没有 cookie 会话的应用怎样设 management 端口与 `server.http.allow_without_security`，后者逐项列出多进程要改的配置。

## 相关教程

- [起点](../../docs/guide/01-start.md)
- [配置](../../docs/guide/08-config.md)
