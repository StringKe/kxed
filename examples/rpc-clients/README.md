# 生成客户端并对照 REST 与 RPC 响应

导出接口定义并生成 TypeScript 客户端。用同一组订单请求核对创建、取消和订阅结果。

## 启动

在仓库根目录启动，监听 `127.0.0.1:8080`。

```bash
cargo run --locked -p kxed-example-rpc-clients
```

另开终端离线导出 JSON 并生成 TypeScript 文件。

```bash
cargo run --quiet --locked -p kxed-example-rpc-clients -- rpc describe > /tmp/rpc-describe.json
cargo run --locked -p kxed-example-rpc-clients -- rpc ts /tmp/rpc-describe.json /tmp/kxed-rpc.ts
```

## 验证

对照 REST 和 `/_rpc` 的响应。

```bash
curl --fail --silent http://127.0.0.1:8080/orders/7; echo
curl --fail --silent -i -X POST -H 'content-type: application/json' \
  -d '{"sku":"A-1","qty":2}' http://127.0.0.1:8080/orders | head -n 1
curl --fail --silent -X POST -H 'content-type: application/json' \
  -d '{"sku":"A-1","qty":2}' http://127.0.0.1:8080/_rpc/orders.create; echo
curl --silent -X POST -H 'content-type: application/json' \
  -d '{"count":1}' http://127.0.0.1:8080/orders/cancel; echo
curl --fail --silent -N 'http://127.0.0.1:8080/orders/ticks?count=3'
```

- `POST /orders` 应返回 201。
- 取消已发货订单应返回 `order_shipped`。
- `/orders/ticks` 应连续输出 3 帧 SSE `item` 事件。

安装 JDK 21、PHP 8.2 与 Composer 后可运行多语言客户端测试。

```bash
cargo xtask gate --only rpc-targets
```

## 源码

[Cargo.toml](Cargo.toml) · [src/main.rs](src/main.rs) · [clients/java/Sample.java](clients/java/Sample.java) · [clients/php/sample.php](clients/php/sample.php)
