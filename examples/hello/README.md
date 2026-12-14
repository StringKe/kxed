# 启动第一个 HTTP 服务

用 `curl` 请求首页、存活探针和就绪探针。无需数据库。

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

## 源码

[Cargo.toml](Cargo.toml) · [src/main.rs](src/main.rs)
