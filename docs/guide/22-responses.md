# 响应进阶

本篇让 JSON 响应带 ETag，客户端拿着上次的 ETag 再来取时，数据没变就回 304，不再传一遍 body。

## 写代码

新建 `Cargo.toml`：

```toml
[package]
name = "guide-responses"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git" }
```

`src/main.rs`：

```rust
use kxed::http::Etagged;
use kxed::prelude::*;

#[derive(Serialize)]
struct Price {
    sku: String,
    cents: u64,
}

async fn price(Path(sku): Path<String>) -> Etagged<Price> {
    Etagged(Price { sku, cents: 1999 })
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .routes(|router| {
            router.get("/prices/{sku}", price);
        })
        .run()
        .await
}
```

`Etagged(value)` 与 `Json(value)` 一样把值序列化成 JSON，另外按序列化后的 body 算出弱 ETag 写进响应头。

## 验证

```bash exec
url=http://127.0.0.1:8080/prices/tea
tag=$(curl --silent --include "$url" | tr -d '\r' | sed -n 's/^[Ee][Tt]ag: //p')
echo "$tag" | cut -c1-3
curl --silent --output /dev/null --write-out '%{http_code}\n' "$url"
curl --silent --output /dev/null --write-out '%{http_code}\n' --header "If-None-Match: $tag" "$url"
curl --silent --output /dev/null --write-out '%{http_code}\n' --head --header "If-None-Match: $tag" "$url"
curl --silent --output /dev/null --write-out '%{http_code}\n' --header 'If-None-Match: W/"stale"' "$url"
```

预期输出：

```text output
W/"
200
304
304
200
```

## ETag 与 304

ETag 是序列化后 body 的 blake3 摘要，带 `W/` 前缀，表示语义相同即可复用，压缩前后共用同一个值。同一份数据得到同一个 ETag，多个进程算出的也相同，负载均衡换了进程照样命中。

GET 与 HEAD 请求的 `If-None-Match` 列出这个值（逐项比较，`W/` 前缀不参与比较，`*` 匹配任何值）时，框架把响应改成 304：不带 body，保留 `ETag`、`Vary`、`Cache-Control` 与 `Set-Cookie` 等头，去掉 `Content-Type` 与 `Content-Length`。不命中时照常 200。其他方法不做这项判定，带 `If-None-Match` 的 POST 照常执行并返回 200。

handler 仍然每次执行并序列化，304 省的是传输与客户端解析，不省查库。数据有版本列或修改时刻时，可以自己比较请求头 `If-None-Match` 并直接返回 `StatusCode::NOT_MODIFIED`，连查询也省掉；handler 手写的 `ETag` 头框架不做比较。

## 参考

- [SPEC 第 1.1 节](../SPEC.md#11-能力边界)：动态响应 ETag 的合同
- [HTTP 路由](02-http.md)：handler 的返回值与 `Json`
