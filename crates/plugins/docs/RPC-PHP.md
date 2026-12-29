# 生成 PHP 客户端

[官方插件](README.md)

`rpc php` 生成一个包含客户端与所有数据类的文件。项目需要 PHP 8.2+、PSR-18 HTTP 客户端，以及支持 PSR-17 的请求和流工厂。

## 生成并加载

在服务端启用 `rpc-php`，从应用项目目录导出接口描述。

```toml
[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", branch = "main", features = ["rpc-php"] }
```

```bash
cargo run -- rpc describe > server.json
cargo run -- rpc php --namespace 'App\Rpc' server.json src/Rpc/KxedRpc.php
cargo run -- rpc php --check --namespace 'App\Rpc' server.json src/Rpc/KxedRpc.php
```

上例生成 `App\Rpc\KxedRpc`。`--namespace` 指定命名空间，输出文件名决定类名。在 `composer.json` 的 `autoload.files` 中列出 `src/Rpc/KxedRpc.php`，或用 `require_once` 加载。

CI 中先导出最新 `server.json`，再执行 `--check`。若文件不同，命令以非零状态退出且不写文件。重新运行生成命令即可更新。

## 调用和处理错误

下面使用 Guzzle。示例中的数据类来自订单接口，需按项目命名空间导入。构造函数接收服务根地址，客户端会附加 `/_rpc/<过程名>`。最后一个参数为令牌闭包，每次请求时执行。闭包返回 `null` 时省略 Bearer 头。

```php
$http = new GuzzleHttp\Client(['stream' => true]);
$factory = new GuzzleHttp\Psr7\HttpFactory();
$rpc = new KxedRpc($http, $factory, $factory, 'https://api.example.com', fn () => $session->token());

$order = $rpc->ordersCreate(new CreateOrder(sku: 'A-1', qty: 2));
try {
    $rpc->ordersCancel(new OrdersCancelInput(id: $order->id));
} catch (RpcException $e) {
    $e->is('order_shipped') ? flash($e->getMessage()) : $form->setErrors($e->fields);
}

foreach ($rpc->ordersFeed(new Feed(shopId: 7)) as $change) {
    render($change->order);
}
```

| 场景 | 处理方式 |
| --- | --- |
| 方法抛出 `RpcException` | 根据 `status` 和 `errorCode` 选择处理方式。表单错误读取 `fields` 和 `violations` |
| 逐条读取订阅 | 流式调用返回 `Generator`。使用 `foreach` 迭代，确保启用 Guzzle 的 `stream` 选项，否则可能等到响应结束才读到数据 |
| 提前结束读取 | 退出循环并释放生成器引用，让底层连接关闭 |
| 设置单次请求头 | 方法末尾传 `array $headers = []`，可放 `Idempotency-Key` 或 `X-Password-Confirmation`。客户端自动发送 `X-Kxed-Api` |

### 单次请求与断线恢复

```php
$headers = ['Idempotency-Key' => $requestId];
$rpc->ordersCancel(new OrdersCancelInput(id: $order->id), $headers);
```

- 同一业务操作重试时复用原来的 `$requestId`。用 `KxedRpc::PROCEDURES` 核对方法的 `idempotent` 标记。传入的头可覆盖默认值，不要直接转发未经筛选的入站请求头。
- PSR-18 客户端抛出传输异常时，`RpcException` 的 `status` 为 0，`errorCode` 为「rpc_disconnected」。另检查 `failureClass`、`retryAfter` 和 `details`。写入结果不明确时先核对业务状态。
- 流式方法在迭代时才开始执行。把 `foreach` 放在异常处理范围内，连接在 `done` 帧之前结束会报断线。重订时避免重复处理已经消费的项目。见 [PHP 运行时](../src/rpc/codegen/php/runtime.php)。

## 类型映射与流式注意事项

| Rust 类型 | 生成结果 |
| --- | --- |
| 结构体 | `final class`，含 `fromArray` 和 `toArray`。构造参数为 `public readonly`，必填在前，可选或可空字段默认 `null` |
| 字符串枚举 | `backed enum` |
| 带标签的联合 | 抽象基类及各分支子类 |
| `Found<E>` 与其他参数 | 合并为带 `id` 的输入类 |

类型名只差大小写或与 `List`、`Int` 等保留字冲突时，用 Rust 的 `#[schema(as = ..)]` 改名。`u64` 可能超过 `PHP_INT_MAX` 时，服务端改用 `String` 传输，避免转成浮点数丢失精度。
