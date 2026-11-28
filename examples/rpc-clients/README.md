# rpc-clients

围绕订单接口演示「一份后端契约，多端零手写对接」，同一组 procedure 自动暴露 REST 路由、`/_rpc` 调用面、OpenAPI / AsyncAPI 文档并生成 TypeScript、Java 与 PHP 强类型客户端。

## 核心看点

- 四个公开 procedure 覆盖单笔读取（`orders.get`）、带 `201 Created` 的创建（`orders.create`）、返回 409 业务错误码的取消（`orders.cancel`）以及 SSE / WebSocket 流式推送（`orders.ticks`），完整规范见 [Procedure 参考](../../docs/PROCEDURE.md)。
- 请求参数用 `kxed::prelude::Validate` 声明长度与数值区间，不合规输入自动返回 422 与按字段归组的 `fields`。
- `OpenApiPlugin` 将 REST 路径与 `/_rpc` 端点同步投影为 `/openapi.json` 与 `/asyncapi.json`，见 [kxed-plugin-openapi](../../plugins/openapi/README.md#procedure)。
- 内建命令 `rpc describe` 导出机器可读契约，`rpc ts`、`rpc java` 与 `rpc php` 直接生成各语言 SDK，见 [kxed-plugin-rpc-ts](../../plugins/rpc-ts/README.md)、[kxed-plugin-rpc-java](../../plugins/rpc-java/README.md) 与 [kxed-plugin-rpc-php](../../plugins/rpc-php/README.md)。

| Procedure 名 | REST 投影 | `/_rpc` 入口 | 行为说明 |
| --- | --- | --- | --- |
| `orders.get` | `GET /orders/{id}` | `POST /_rpc/orders.get` | 按订单号读取详情，校验 `id >= 1` |
| `orders.create` | `POST /orders` | `POST /_rpc/orders.create` | 创建订单（REST 返回 `201`），校验 `sku` 长度与 `qty` 范围 |
| `orders.cancel` | `POST /orders/cancel` | `POST /_rpc/orders.cancel` | 模拟已发货不可取消，固定返回 409 `order_shipped` |
| `orders.ticks` | `GET /orders/ticks?count=3` | `POST /_rpc/orders.ticks`、`/_rpc/ws` | 依次流式推送 `1..=count` 条 `Tick` 事件后正常闭合 |

## 本地运行

在仓库根目录启动服务端，默认监听 `127.0.0.1:8080`：

```bash
cargo run --locked -p kxed-example-rpc-clients
```

导出契约 JSON 并生成 TypeScript 客户端文件（无需先启动 HTTP 服务）：

```bash
cargo run --quiet --locked -p kxed-example-rpc-clients -- rpc describe > /tmp/rpc-describe.json
cargo run --locked -p kxed-example-rpc-clients -- rpc ts /tmp/rpc-describe.json /tmp/kxed-rpc.ts
```

## 验证请求

另开终端对比调用 REST 路由与 `/_rpc` 端点：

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

预期 `POST /orders` 返回 `HTTP/1.1 201 Created`，`orders.cancel` 返回 `{"error":"order_shipped","message":"the order has shipped"}`，`orders/ticks` 连续打印 3 帧 SSE `item` 事件。若本机已安装 JDK 21、PHP 8.2 与 Composer，可一键跑通跨语言客户端联调门禁：

```bash
cargo xtask gate --only rpc-targets
```

## 关键源码

| 文件 | 职责 |
| --- | --- |
| [Cargo.toml](Cargo.toml) | 启用 `rpc-ts`、`rpc-java`、`rpc-php` 与 `openapi` feature |
| [src/main.rs](src/main.rs) | 定义四个订单 procedure、输入校验规则与 `OpenApiPlugin` 挂载 |
| [clients/java/Sample.java](clients/java/Sample.java) | 调用生成的 Java `KxedRpc` 核对正常返回、422 校验错误、409 业务码与流订阅 |
| [clients/php/sample.php](clients/php/sample.php) | 调用生成的 PHP `KxedRpc`（基于 Guzzle）核对同一套调用与异常分支 |
