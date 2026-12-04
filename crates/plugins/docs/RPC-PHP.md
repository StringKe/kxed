# PHP 客户端生成

> 属于 [kxed](https://crates.io/crates/kxed) 全栈 Rust 后端框架生态：[官网](https://kxed.dev) | [在线文档](https://kxed.dev/docs) | [源码仓库](https://github.com/StringKe/kxed) | [主包 crates.io](https://crates.io/crates/kxed)

为应用注册 `./app rpc php` 命令行生成器，从后端契约描述文件生成单文件 PHP 8.2+ 类型化客户端（遵循标准 PSR-18 `psr/http-client` 与 PSR-17 `psr/http-factory`，不绑定特定 HTTP 库）。本特性仅注册 CLI 子命令，无需在 `App` 上调用 `.plugin(..)`。

## 快速接入

### 第 1 步：开启特性并生成 `.php` 源文件

在后端 `Cargo.toml` 开启主包 `kxed` 的 `rpc-php` 特性（或独立依赖 `kxed-plugins = { version = "0.0.16-alpha", features = ["rpc-php"] }`）：

```toml
[dependencies]
kxed = { version = "0.0.16-alpha", features = ["rpc-php"] }
```

导出契约描述并指定 PHP 命名空间生成客户端文件（`--check` 用于门禁校验生成物是否同步）：

```bash
cargo run -- rpc describe > server.json
cargo run -- rpc php --namespace 'App\Rpc' server.json src/Rpc/KxedRpc.php
cargo run -- rpc php --check --namespace 'App\Rpc' server.json src/Rpc/KxedRpc.php
```

PHP 工程要求 **PHP 8.2+** 并安装任意 PSR-18 / PSR-17 实现（如 Guzzle）。因单个生成文件内包含客户端与全部 DTO 类，请在 `composer.json` 的 `autoload.files` 中引入（或直接 `require_once`）。

### 第 2 步：在 PHP 代码中调用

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

## 类型映射与流式注意事项

- **只读属性类与枚举映射**：结构体生成为 `final class`，构造器使用 `public readonly` 命名参数（必填字段在前，可空/可选字段默认 `null` 在后），自带 `fromArray` 与 `toArray`；字符串枚举生成为 PHP 8.1+ `backed enum`；带标签联合生成为抽象基类加分支子类；带 `Found<E>` 的输入自动合并为含 `id` 的单一输入类（若两个 Rust 类型名仅大小写不同或撞上 PHP 保留字如 `List`/`Int`，可在 Rust 侧标 `#[schema(as = ..)]` 改名）。
- **生成器流式迭代（`Generator`）**：流式契约与 `#[subscription]` 返回 PHP `Generator`，直接用 `foreach` 逐帧消费，提前 `break` 自动关闭底层连接（使用 Guzzle 时请传入 `['stream' => true]` 以启用边到边流式读取，否则会等整段响应结束才产出）。
- **结构化异常、元数据与逐次请求头**：错误抛出 `RpcException`（含 `status`、`errorCode`、`fields`、`violations`）；超过 64 位有符号 `PHP_INT_MAX` 的超大 `u64` 请在 Rust 侧使用 `String` 传输防转浮点丢精度。生成的 `KxedRpc::PROCEDURES` 常量保留 `idempotent` 标记；每个方法末尾提供向后兼容的可选参数 `array $headers = []`，可逐次透传 `Idempotency-Key`、`X-Password-Confirmation` 等请求头，并自动携带 `X-Kxed-Api` 版本头。
