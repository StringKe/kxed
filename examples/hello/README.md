# hello

演示最小的 kxed HTTP 服务，帮助你用十几行代码零配置跑通第一条业务路由与生产级健康探针。

## 核心看点

- 使用 `App::new().routes(..).run()` 完成最短应用装配，无需任何配置文件或环境变量，入门分步说明见 [第一个应用](../../docs/guide/01-start.md)。
- 自动挂载 `/healthz`（存活探针）与 `/readyz`（就绪探针），可直接对接容器编排与负载均衡健康检查。
- 业务 handler 与进程拓扑解耦，后续扩容为多实例无需修改路由代码，上线前接入安全策略的步骤见 [打包自有应用](../../deploy/README.md#打包自有应用) 与 [扩容前后对照](../../docs/SCALING.md#扩容前后对照)。

## 本地运行

在仓库根目录启动进程，默认监听 `127.0.0.1:8080`：

```bash
cargo run --locked -p kxed-example-hello
```

## 验证请求

另开终端依次请求业务入口与两条内置探针：

```bash
curl --fail http://127.0.0.1:8080/
curl --fail --silent http://127.0.0.1:8080/healthz; echo
curl --fail --silent http://127.0.0.1:8080/readyz; echo
```

预期依次输出：

```console
hello from kxed
ok
ready
```

## 关键源码

| 文件 | 职责 |
| --- | --- |
| [Cargo.toml](Cargo.toml) | 最小 `kxed` facade 依赖声明 |
| [src/main.rs](src/main.rs) | 注册 `GET /` 处理函数并启动 `App` |
