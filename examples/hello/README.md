# 启动第一个 HTTP 服务

用 `curl` 请求首页、存活探针和就绪探针。无需数据库。

从空目录写出同类服务见[第一个应用](../../docs/guide/01-start.md)。

## 启动

在仓库根目录启动，保持终端运行。

```bash
cargo run --locked -p kxed-example-hello
```

## 验证

在另一个终端依次请求三个地址。

```bash
curl --fail http://127.0.0.1:8080/
curl --fail --silent http://127.0.0.1:8080/healthz; echo
curl --fail --silent http://127.0.0.1:8080/readyz; echo
```

预期依次收到以下三行。如果 `/readyz` 暂时返回 503，等待服务完成启动再试。

```console
hello from kxed
ok
ready
```

`/` 由示例的 `get` 路由返回文本。`/healthz` 检查进程存活，`/readyz` 检查是否可以接收流量。按 Ctrl+C 停止服务。8080 已占用时可以只改当前进程的绑定地址。

```bash
KXED__SERVER__HTTP__BIND=127.0.0.1:18080 cargo run --locked -p kxed-example-hello
```

把验证命令中的端口一并改成 18080。若收到其他服务的首页，先核对启动日志和请求端口，避免把旧进程的探针响应当成本次结果。

## 下一步

继续尝试 [HTTP 请求、上传与 SSE](../http-features/README.md)，或用 [RPC 客户端](../rpc-clients/README.md)对照多种接口。所有示例见[示例索引](../README.md)。

## 源码

[Cargo.toml](Cargo.toml) · [src/main.rs](src/main.rs)
