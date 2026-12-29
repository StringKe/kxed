# 生成客户端并对照 REST 与 RPC 响应

导出接口定义并生成 TypeScript 客户端。用同一组订单请求核对创建、取消和订阅结果。

接口写法见 [Procedure 教程](../../docs/guide/02-procedures.md)，客户端生成见 [TypeScript 客户端手册](../../crates/plugins/docs/RPC-TS.md)。

## 启动

在仓库根目录启动，监听 `127.0.0.1:8080`。

```bash
cargo run --locked -p kxed-example-rpc-clients
```

另开终端离线导出 JSON，再从这份描述生成 TypeScript。重复生成前可用 `--check` 检查文件与接口是否一致。

```bash
out="$(mktemp -d)"
cargo run --quiet --locked -p kxed-example-rpc-clients -- rpc describe > "$out/rpc-describe.json"
cargo run --locked -p kxed-example-rpc-clients -- rpc ts "$out/rpc-describe.json" "$out/kxed-rpc.ts"
cargo run --locked -p kxed-example-rpc-clients -- rpc ts --check "$out/rpc-describe.json" "$out/kxed-rpc.ts"
```

## 验证

对照 REST 和 `/_rpc` 的响应。示例直接构造订单。创建操作固定返回编号 7 并回显输入，查询操作对任意正整数编号都返回 `A-1` 和数量 2。要查看持久化订单，见[店铺后台](../full-admin/README.md)。

```bash
curl --fail --silent http://127.0.0.1:8080/orders/7; echo
curl --fail --silent -i -X POST -H 'content-type: application/json' \
  -d '{"sku":"A-1","qty":2}' http://127.0.0.1:8080/orders | head -n 1
curl --fail --silent -X POST -H 'content-type: application/json' \
  -d '{"sku":"A-1","qty":2}' http://127.0.0.1:8080/_rpc/orders.create; echo
curl --silent -i -X POST -H 'content-type: application/json' \
  -d '{"sku":"A-1","qty":0}' http://127.0.0.1:8080/orders; echo
curl --silent -i -X POST -H 'content-type: application/json' \
  -d '{"count":1}' http://127.0.0.1:8080/orders/cancel; echo
curl --fail --silent -N 'http://127.0.0.1:8080/orders/ticks?count=3'
```

- `POST /orders` 成功时返回 201。`sku` 长度限 1 到 32 个字符，`qty` 范围是 1 到 99。数量为 0 时返回 422，查看 `fields` 中的字段提示。
- 取消接口接收 `count`，范围是 1 到 10。通过校验后固定返回 409 和 `order_shipped`。
- 订阅使用相同的 `count` 范围。请求 3 次时，应看到 `n` 从 1 到 3 的 SSE `item` 事件，随后流结束。也可以通过 `POST /_rpc/orders.ticks` 或 `/_rpc/ws` 订阅。

运行中的服务还提供 `/openapi.json` 和 `/asyncapi.json`。浏览器生成文件的使用方式见 [Vite 示例](../web-spa/README.md)和 [TypeScript 客户端](../../crates/plugins/docs/RPC-TS.md)。

安装 JDK 21、PHP 8.2 与 Composer 后可运行多语言客户端测试。

```bash
cargo xtask gate --only rpc-targets
```

## 源码

[Cargo.toml](Cargo.toml) · [src/main.rs](src/main.rs) · [clients/java/Sample.java](clients/java/Sample.java) · [clients/php/sample.php](clients/php/sample.php)
