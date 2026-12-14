# 接收带签名的发货 Webhook

在本机接收订单 42 的发货回调，核对时间戳、签名和订单正文。

## 启动

用本机演示密钥启动服务。对接真实订阅方时单独分配签名密钥，避免复用 `app.key`。

```bash
KXED__WEBHOOKS__SUBSCRIBER__SECRET=local-test-secret cargo run --locked -p kxed-example-webhook
```

| 配置键 | 默认值 | 说明 |
| --- | --- | --- |
| `webhooks.subscriber.secret` | 必填（无默认） | 共享签名密钥（环境变量 `KXED__WEBHOOKS__SUBSCRIBER__SECRET`） |
| `delivery.url` | `http://127.0.0.1:9000/hooks/orders` | 订阅方回调接收地址 |
| `delivery.max_attempts` | `10` | 最大投递次数（1..=16），耗尽后进入 `kxed-tasks.sqlite` 死信表 |
| `delivery.backoff_ms` | `500` | 首次退避毫秒数（1..=60000），后续每次翻倍 |

## 验证

第二个终端用 Python 3 启动本机接收端。收到一次请求后，返回 204 并退出。

```bash
python3 - <<'PY'
from http.server import BaseHTTPRequestHandler, HTTPServer
class Receiver(BaseHTTPRequestHandler):
    def do_POST(self):
        print(self.headers)
        print(self.rfile.read(int(self.headers["Content-Length"])).decode())
        self.send_response(204)
        self.end_headers()
HTTPServer(("127.0.0.1", 9000), Receiver).handle_request()
PY
```

第三个终端触发发货。

```bash
curl --fail -X POST http://127.0.0.1:8080/orders/42/shipped
```

检查接收端的 `kxed-timestamp`、`kxed-signature` 和订单 JSON。408、429、5xx 会重试，其他不可恢复的错误进入死信。处理外部输入的回调地址时，使用 `.only_public_targets()` 限制内网访问。

测试覆盖验签、篡改、503 恢复和 410 进入死信。

```bash
cargo test --locked -p kxed-example-webhook
```

## 源码

[src/main.rs](src/main.rs) · [src/orders.rs](src/orders.rs) · [src/delivery.rs](src/delivery.rs) · [src/tests/mod.rs](src/tests/mod.rs) · [src/tests/delivery.rs](src/tests/delivery.rs)
