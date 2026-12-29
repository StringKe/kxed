# 接收带签名的发货 Webhook

在本机接收订单 42 的发货回调，核对时间戳、签名和订单正文。

写法见[签名链接与 Webhook 教程](../../docs/guide/23-signing-webhooks.md)，规则见 [Webhook 手册](../../crates/plugins/docs/WEBHOOK.md)。

## 启动

在仓库根目录启动。示例显式设置 `webhooks.subscriber.secret` 作为共享演示密钥，接收端使用相同的值。默认 Kxed 格式允许从 `app.key` 派生签名密钥。对接真实订阅方时应单独分配共享密钥。两种来源都缺失时预检失败。

```bash
KXED__WEBHOOKS__SUBSCRIBER__SECRET=local-test-secret cargo run --locked -p kxed-example-webhook
```

下面的 `[webhook_delivery]` 配置由示例的 [DeliveryConfig](src/delivery.rs) 读取。在该段写入下表中的短字段，或者通过对应环境变量覆盖。该示例用 Task 和 HTTP 客户端发出回调，未注册用于应用更新的 [DeliveryPlugin](../../crates/plugins/docs/DELIVERY.md)。两者的字段不能混用。

| 字段 | 环境变量 | 默认值 | 约束 |
| --- | --- | --- | --- |
| `url` | `KXED__WEBHOOK_DELIVERY__URL` | `http://127.0.0.1:9000/hooks/orders` | 以 `http://` 或 `https://` 开头 |
| `max_attempts` | `KXED__WEBHOOK_DELIVERY__MAX_ATTEMPTS` | 10 | 包含首次投递，范围 1 到 16 |
| `backoff_ms` | `KXED__WEBHOOK_DELIVERY__BACKOFF_MS` | 500 | 首次退避毫秒数，范围 1 到 60000，后续翻倍 |

## 验证

第二个终端用 Python 3 启动本机接收端。它只处理一次请求，先核对时间戳和原始字节的 HMAC，再解析订单。成功返回 204，验签失败返回 401。

```bash
python3 - <<'PY'
from http.server import BaseHTTPRequestHandler, HTTPServer
import hmac, json, time

class Receiver(BaseHTTPRequestHandler):
    def do_POST(self):
        body = self.rfile.read(int(self.headers["Content-Length"]))
        ts = self.headers.get("Kxed-Timestamp", "")
        sig = self.headers.get("Kxed-Signature", "")
        signed = ts.encode() + b"." + body
        expected = "sha256=" + hmac.digest(b"local-test-secret", signed, "sha256").hex()
        fresh = ts.isdecimal() and abs(time.time() - int(ts)) <= 300
        if not fresh or not hmac.compare_digest(sig, expected):
            self.send_error(401)
            return
        print(json.loads(body))
        self.send_response(204)
        self.end_headers()
HTTPServer(("127.0.0.1", 9000), Receiver).handle_request()
PY
```

第三个终端触发发货。

```bash
curl --fail -i -X POST http://127.0.0.1:8080/orders/42/shipped
```

发货接口返回 202 表示事件已接收。到接收端查看 `{"id":"order-shipped-42","type":"order.shipped","order":42}`。任务以 `order-shipped-42` 去重，重试时保持同一个 ID 并重新签名。要再跑一遍，重启接收端并换一个订单号。

每次请求超时 5 秒。连接中断、超时、408、429 和 5xx 按退避策略重试。其他不可恢复错误或尝试次数耗尽后进入死信。401 时检查两端的密钥和时钟，再重新投递。生产接收端应按事件 ID 去重。若回调地址由外部输入提供，使用 `.only_public_targets()` 限制内网访问。

测试覆盖验签、篡改、503 恢复和 410 进入死信。

```bash
cargo test --locked -p kxed-example-webhook
```

## 源码

[src/main.rs](src/main.rs) · [src/orders.rs](src/orders.rs) · [src/delivery.rs](src/delivery.rs) · [src/tests/mod.rs](src/tests/mod.rs) · [src/tests/delivery.rs](src/tests/delivery.rs)
