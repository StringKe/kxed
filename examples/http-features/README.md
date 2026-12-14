# 验证 SSE、上传与模板渲染

先用 HTTP 订阅事件、上传文件并检查模板转义。测试 TLS 时再生成本地证书。

## 启动

在仓库根目录启动。程序自动加载示例的配置、翻译、模板和静态资源。

```bash
cargo run --locked -p kxed-example-http-features
```

若要验证 TLS 和 HTTP/2，先停止 HTTP 服务，再用自签证书启动。

```bash
openssl req -x509 -newkey rsa:2048 -nodes -days 7 -subj '/CN=localhost' \
  -addext 'subjectAltName=DNS:localhost' -keyout /tmp/kxed-tls.key -out /tmp/kxed-tls.crt
KXED__SERVER__TLS__ENABLED=true \
KXED__SERVER__TLS__CERT_PATH=/tmp/kxed-tls.crt \
KXED__SERVER__TLS__KEY_PATH=/tmp/kxed-tls.key \
KXED__SERVER__HTTP__H2__H2C=false \
  cargo run --locked -p kxed-example-http-features
```

## 验证

以下请求使用默认 HTTP 服务。

```bash
curl --silent --no-buffer http://127.0.0.1:8080/rooms/lobby/events &
sleep 0.2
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

SSE 连接应收到 JSON 帧，过短用户名得到中文 422 提示。Markdown 上传成功，HTML 返回 422 `file_type`。模板把 `<b>` 转义成 `&lt;b&gt;`。

```bash
cargo test --locked -p kxed-example-http-features
```

## 源码

| 要看什么 | 文件 |
| --- | --- |
| 启动与页面 | [main.rs](src/main.rs) · [greeting.rs](src/greeting.rs) · [welcome.rs](src/welcome.rs) |
| 流式响应、注册和上传 | [feed.rs](src/feed.rs) · [signup.rs](src/signup.rs) · [uploads.rs](src/uploads.rs) |
| 测试 | [tests/mod.rs](src/tests/mod.rs) |
