# http-features

HTTP 层的八项可选能力放在一个应用里：Server-Sent Events 推送、multipart 上传、静态文件挂载、进程内 TLS、HTTP/2、按 `Accept-Language` 返回的多语言文案、字段错误随语言变化的声明式请求校验，以及 MiniJinja 服务端模板。每项能力的合同见 [SPEC 第 5.1 节](../../docs/SPEC.md#51-http)，配置键见 [配置参考](../../docs/CONFIGURATION.md)。

## 依赖

`Cargo.toml` 在 facade 上选入七个 feature，并直接依赖同版本的 `garde`（它的 derive 展开引用 `::garde`）：

| feature | 打开的能力 |
| --- | --- |
| `multipart` | handler 参数 `kxed::http::extract::Multipart` |
| `static-files` | `static_files.mounts[]` 配置挂载 |
| `tls` | `server.tls.*` 进程内 TLS，加密实现是 aws-lc-rs；要用 ring 时换成 `tls-ring` |
| `http2` | `server.http.h2.*` |
| `i18n` | `I18nPlugin` 与 handler 参数 `RequestLanguage`（`kxed::plugins::i18n`），不需要 Livecell，见 [plugins/i18n](../../plugins/i18n/README.md) |
| `validate` | handler 参数 `kxed::http::extract::Valid<Json<T>>`；装了 `I18nPlugin` 时字段错误按 `validation-<rule>` 查目录（下划线换成连字符，例如 `validation-length-min`）；`field-<field>` 是字段显示名，`validation-<rule>--<field>` 只改一个字段的文案，见 [校验文案](../../plugins/i18n/README.md#校验文案) |
| `templates` | `TemplatesPlugin` 与 `AppCtxTemplates::render_template`（`kxed::plugins::templates`），见 [plugins/templates](../../plugins/templates/README.md) |

SSE（`kxed::http::sse`）不需要 feature。feature 没编入却在配置里打开对应能力时，启动失败。

## 运行

配置目录是当前目录下的 `config/`，静态文件目录 `public` 也按当前目录解析，所以在示例目录里启动：

```bash
cd examples/http-features
cargo run --locked
```

`config/server.toml` 打开 HTTP/2 与明文 h2c，`config/static_files.toml` 把 `public/` 挂到 `/assets`，`config/i18n.toml` 从 `locales/<语言>/main.ftl` 加载英文与简体中文文案，`config/templates.toml` 从 `templates/` 加载模板；模板目录同样按当前目录解析，目录不存在时启动与 `config check` 预检都失败。

## 路由

| 路由 | 能力 | 代码 |
| --- | --- | --- |
| `GET /greeting` | 多语言：按 `kxed_locale` cookie 与 `Accept-Language` 协商，返回 `locale` 与文案 | `src/greeting.rs` 的 `greeting` |
| `POST /locale` | 切换语言：请求体是语言标签，只接受 `i18n.supported` 里的语言，返回 204 并写 `kxed_locale` cookie，其他语言返回 422 | `src/greeting.rs` 的 `switch_locale` |
| `GET /rooms/{room}` | 多语言错误：不存在的房间返回 404，`error` 固定为 `room_not_found`，`message` 随语言变化 | `src/greeting.rs` 的 `room` |
| `POST /signup` | 请求校验：`username` 3 到 16 个字符、`age` 不小于 13，失败返回 422，`fields` 文案随语言变化，`violations` 带规则 code 与参数 | `src/signup.rs` |
| `GET /rooms/{room}/events` | SSE：订阅 topic `rooms.{room}`（`App::channel` 登记了放行规则），每条 broadcast 发成一帧 `data`；每条流占一个来源名额，同一来源超过 `server.connections.max_per_source` 时返回 429 `source_busy` | `src/feed.rs` 的 `events` |
| `POST /rooms/{room}/announce` | 向 topic 广播一条 `Announcement`，返回 202 | `src/feed.rs` 的 `announce` |
| `POST /uploads` | multipart：`next_part` 按 `FileRule` 限制大小、个数与按内容判定的类型，文件按块读取，返回每个 part 的名称、文件名、类型与字节数 | `src/uploads.rs` |
| `GET /assets/...` | 静态文件：带强 ETag 与 `Cache-Control`，支持条件请求 | `config/static_files.toml` |
| `GET /welcome?name=..` | 服务端模板：渲染 `templates/welcome.html`，`.html` 模板自动 HTML 转义，响应 `text/html; charset=utf-8`；缺 `name` 时是 `guest` | `src/welcome.rs` |

## 验证

另开一个终端，先订阅房间，再发一条公告：

```bash
curl --silent --no-buffer http://127.0.0.1:8080/rooms/lobby/events &
curl --fail -H 'content-type: application/json' -d '{"text":"maintenance at noon"}' http://127.0.0.1:8080/rooms/lobby/announce
```

订阅端收到一帧，`data` 与 WebSocket 客户端收到的 JSON 相同：

```text
data: {"kind":"Announcement","body":{"room":"lobby","text":"maintenance at noon"},"topic":"rooms.lobby"}
```

多语言文案与错误：

```bash
curl --silent -H 'accept-language: zh-CN,zh;q=0.9' http://127.0.0.1:8080/greeting; echo
curl --silent -H 'accept-language: zh-CN' http://127.0.0.1:8080/rooms/attic; echo
```

第一条返回 `{"locale":"zh-CN","text":"你好"}`，第二条返回 404 与 `{"error":"room_not_found","message":"房间 attic 不存在"}`。请求头换成不支持的语言时回到 `i18n.default_locale`；带 `kxed_locale=en` cookie 时 cookie 优先于请求头。

切换语言后，cookie 让后续请求忽略请求头里的语言：

```bash
curl --silent --cookie-jar /tmp/kxed-locale.txt -d zh-CN http://127.0.0.1:8080/locale
curl --silent --cookie /tmp/kxed-locale.txt -H 'accept-language: en' http://127.0.0.1:8080/greeting; echo
```

第二条返回 `{"locale":"zh-CN","text":"你好"}`。

请求校验的字段错误：

```bash
curl --silent -H 'accept-language: zh-CN' -H 'content-type: application/json' -d '{"username":"al","age":20}' http://127.0.0.1:8080/signup; echo
```

返回 422 与 `{"error":"validation_failed","fields":{"username":["至少 3 个字符"]},"message":"request validation failed","violations":[{"field":"username","message":"至少 3 个字符","params":{"min":"3"},"rule":"length_min"}]}`。客户端按 `violations[].rule` 判断，文案在 `locales/<语言>/main.ftl` 的 `validation-length-min` 等 key 里；目录里没有对应 key 的规则取 `kxed-plugin-i18n` 内置的 `en` 或 `zh-CN` 文案，见 [校验文案](../../plugins/i18n/README.md#校验文案)。

上传、静态文件与 h2c：

```bash
curl --fail -F title=report -F file=@README.md http://127.0.0.1:8080/uploads; echo
curl --silent -F file=@public/index.html http://127.0.0.1:8080/uploads; echo
curl --fail --head http://127.0.0.1:8080/assets/index.html
curl --silent --http2-prior-knowledge --output /dev/null --write-out '%{http_version}\n' http://127.0.0.1:8080/
```

服务端模板：

```bash
curl --silent 'http://127.0.0.1:8080/welcome?name=%3Cb%3EAda%3C%2Fb%3E'
```

返回的 HTML 里是 `Welcome, &lt;b&gt;Ada&lt;&#x2f;b&gt;` 与 `2 rooms are open: lobby, kitchen`，查询参数里的标签被转义，不会变成页面结构。

`/uploads` 用 `Multipart::next_part` 按 `FileRule` 读取：文件类型按内容判定，上传 `index.html` 判为 `text/html`，不在白名单（PNG、JPEG、PDF、纯文本），返回 422 `validation_failed`，`violations[0].rule` 是 `file_type`。单个 part 超过 64 KiB 或 part 超过 8 个时返回 413，code 分别是 `file_too_large` 与 `too_many_fields`。整个请求体超过 `server.http.max_body_bytes`（默认 2 MiB）时，框架返回 413 并关闭连接。

## TLS

本机用自签证书试 TLS：

```bash
openssl req -x509 -newkey rsa:2048 -nodes -days 7 -subj '/CN=localhost' \
  -addext 'subjectAltName=DNS:localhost' -keyout /tmp/kxed-tls.key -out /tmp/kxed-tls.crt
KXED__SERVER__TLS__ENABLED=true \
KXED__SERVER__TLS__CERT_PATH=/tmp/kxed-tls.crt \
KXED__SERVER__TLS__KEY_PATH=/tmp/kxed-tls.key \
KXED__SERVER__HTTP__H2__H2C=false \
  cargo run --locked
curl --cacert /tmp/kxed-tls.crt --write-out '%{http_version}\n' https://localhost:8080/
```

打开 TLS 后 HTTP 端口只接受 TLS，HTTP/2 按 ALPN 协商，最后一条命令输出 `http-features` 与 `2`。证书按 `server.tls.reload_interval`（默认 30s）轮询文件内容热加载，只有新连接使用新证书。management 端口始终明文。

## 测试

```bash
cargo test --locked -p kxed-example-http-features
```

`src/tests/` 用真实进程证明：静态文件经 h2c prior knowledge 以 HTTP/2 返回并带 ETag，HTTP/1 请求照常；JSON handler 按 `Accept-Language` 返回中文或回到英文，cookie 优先于请求头，`POST /locale` 只写可协商集合里的语言且写下的 cookie 在下一次请求生效，404 错误的 `message` 随语言变化而 `error` 不变；`POST /signup` 的 422 按语言渲染 `fields`，`violations` 的规则 code 与参数不变；公告经 SSE 到达订阅端；multipart 逐字段计数，超限字段返回 413；`/welcome` 以 `text/html` 返回转义后的模板输出；TLS 用 rcgen 生成的自签证书启动，客户端经 ALPN 拿到 HTTP/2，明文请求被拒。
