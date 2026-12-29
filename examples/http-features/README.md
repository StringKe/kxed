# 验证 SSE、上传与模板渲染

先用 HTTP 订阅事件、上传文件并检查模板转义。测试 TLS 时再生成本地证书。

写法见[路由与测试教程](../../docs/guide/18-http.md)，规则见 [HTTP 手册](../../docs/reference/HTTP.md)和[表单上传手册](../../docs/reference/UPLOADS.md)。

## 启动

在仓库根目录启动。程序自动加载示例的配置、翻译、模板和静态资源。

```bash
cargo run --locked -p kxed-example-http-features
```

先完成下面的 HTTP 验证。测试 TLS 和 HTTP/2 时停止 HTTP 服务，在临时目录生成本机证书并重启。

```bash
tls_dir="$(mktemp -d)"
printf '证书目录 %s\n' "$tls_dir"
openssl req -x509 -newkey rsa:2048 -nodes -days 7 -subj '/CN=localhost' \
  -addext 'subjectAltName=DNS:localhost' -keyout "$tls_dir/localhost.key" -out "$tls_dir/localhost.crt"
KXED__SERVER__TLS__ENABLED=true \
KXED__SERVER__TLS__CERT_PATH="$tls_dir/localhost.crt" \
KXED__SERVER__TLS__KEY_PATH="$tls_dir/localhost.key" \
KXED__SERVER__HTTP__H2__H2C=false \
  cargo run --locked -p kxed-example-http-features
```

在另一个终端将 `tls_dir` 设为上面打印的目录，使用支持 HTTP/2 的 curl。`curl --cacert "$tls_dir/localhost.crt" --http2 -i https://localhost:8080/greeting` 应显示 `HTTP/2 200`。启用 TLS 后同一端口只接收 HTTPS。停服后可以清理临时证书和私钥。

## 验证

使用默认 HTTP 服务。在一个终端订阅房间，等响应头出现后再从另一个终端发公告。

```bash
curl --show-error --silent --include --no-buffer http://127.0.0.1:8080/rooms/lobby/events
```

发布接口返回收到广播的连接数。若返回 0，检查订阅连接和房间名后再发一次。收到包含 `room`、`text` 的事件后，在订阅终端按 Ctrl+C 关闭连接。

```bash
curl --fail -X POST -H 'content-type: application/json' \
  -d '{"text":"maintenance at noon"}' http://127.0.0.1:8080/rooms/lobby/announce; echo

curl --silent -H 'accept-language: zh-CN' http://127.0.0.1:8080/greeting; echo
curl --silent -H 'accept-language: zh-CN' -H 'content-type: application/json' \
  -d '{"username":"al","age":20}' http://127.0.0.1:8080/signup; echo

curl --fail -F title=report -F file=@examples/http-features/README.md http://127.0.0.1:8080/uploads; echo
curl --silent -F file=@examples/http-features/public/index.html http://127.0.0.1:8080/uploads; echo
curl --fail --head http://127.0.0.1:8080/assets/index.html
curl --silent 'http://127.0.0.1:8080/welcome?name=%3Cb%3EAda%3C%2Fb%3E'
```

- 过短用户名得到中文 422 提示。语言选择还受 `kxed_locale` Cookie 影响。
- 上传成功后返回每个字段的名称、文件名、类型和字节数。示例按块计数，不保存文件。最多 8 个字段，单项上限 64 KiB，整个请求还受 `server.http.max_body_bytes` 限制。
- 允许 PNG、JPEG、PDF 和纯文本。Markdown 按纯文本通过，HTML 返回 422 `file_type`。超过文件大小限制返回 413，格式错误返回 400 `invalid_multipart`。
- 模板把 `<b>` 转义成 `&lt;b&gt;`。

```bash
cargo test --locked -p kxed-example-http-features
```

## 源码

| 要看什么 | 文件 |
| --- | --- |
| 启动与页面 | [main.rs](src/main.rs) · [greeting.rs](src/greeting.rs) · [welcome.rs](src/welcome.rs) |
| 流式响应、注册和上传 | [feed.rs](src/feed.rs) · [signup.rs](src/signup.rs) · [uploads.rs](src/uploads.rs) |
| 测试 | [tests/mod.rs](src/tests/mod.rs) |
