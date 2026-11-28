# http-features

在一个 Web 应用内集中演示 HTTP 层八项常用特性，展示实时事件流、安全文件上传、多语言本地化、模板渲染与传输层加密的开箱即用组合方式。

## 核心看点

- 同一组房间通知 procedure 同时暴露标准 REST / SSE 路由（`GET /rooms/{room}/events`、`POST /rooms/{room}/announce`）与 `/_rpc` 端点。
- `I18nPlugin` 与 `RequestLanguage` 按 `kxed_locale` cookie、`Accept-Language` 顺序协商语言，配合 `Valid<Json<Signup>>` 返回本地化字段报错与稳定规则码，见 [crates/plugins/src/i18n](../../crates/plugins/docs/I18N.md) 与 [校验文案](../../crates/plugins/docs/I18N.md#校验文案)。
- `Multipart::next_part` 结合 `FileRule` 流式限制字段数、单文件体积（64 KiB）并按文件魔数识别真实 MIME 类型，拦截伪造扩展名文件。
- `static_files.mounts[]` 提供带强 ETag 与 `Cache-Control` 的静态资源，`TemplatesPlugin` 渲染自动 HTML 转义的 MiniJinja 页面，见 [crates/plugins/src/templates](../../crates/plugins/docs/TEMPLATES.md)。
- 支持配置开启明文或加密 HTTP/2 以及证书定时热加载的进程内 TLS，协议合同见 [SPEC 第 5.1 节](../../docs/SPEC.md#51-http)。

| Facade feature | 启用的能力 |
| --- | --- |
| `multipart` | `kxed::http::extract::Multipart` 流式提取器与 `FileRule` 文件头嗅探校验 |
| `static-files` | `static_files.mounts[]` 静态目录服务与条件缓存头 |
| `tls` | `server.tls.*` 进程内 TLS（aws-lc-rs 后端；需要 ring 时改用 `tls-ring`） |
| `http2` | `server.http.h2.*` HTTP/2 与明文 `h2c` 支持 |
| `i18n` | `I18nPlugin`、`RequestLanguage` 与声明式校验多语文案 |
| `templates` | `TemplatesPlugin` 与 `AppCtxTemplates::render_template` |

## 本地运行

进程自动定位目录内的 `config/`、`locales/`、`templates/` 与 `public/`，在仓库根目录一键运行并监听 `127.0.0.1:8080`：

```bash
cargo run --locked -p kxed-example-http-features
```

如需验证进程内 TLS 与 ALPN HTTP/2，生成一张本地自签证书并覆盖环境变量启动：

```bash
openssl req -x509 -newkey rsa:2048 -nodes -days 7 -subj '/CN=localhost' \
  -addext 'subjectAltName=DNS:localhost' -keyout /tmp/kxed-tls.key -out /tmp/kxed-tls.crt
KXED__SERVER__TLS__ENABLED=true \
KXED__SERVER__TLS__CERT_PATH=/tmp/kxed-tls.crt \
KXED__SERVER__TLS__KEY_PATH=/tmp/kxed-tls.key \
KXED__SERVER__HTTP__H2__H2C=false \
  cargo run --locked -p kxed-example-http-features
```

## 验证请求

在默认明文模式下另开终端，依次验证 SSE 房间广播、多语言协商与校验、流式上传白名单、静态缓存头及模板防注入：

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

预期可见：广播向后台 SSE 连接推出 JSON 帧并返回送达数；过短用户名返回中文 422 字段提示；Markdown 上传成功而 HTML 文件因不在白名单返回 422 `file_type`；模板中的 `<b>` 标签被安全转义为 `&lt;b&gt;`。完整自动化测试运行：

```bash
cargo test --locked -p kxed-example-http-features
```

## 关键源码

| 文件 | 职责 |
| --- | --- |
| [src/main.rs](src/main.rs) | 绑定示例配置与资源目录，注册 `I18nPlugin`、`TemplatesPlugin` 与全部路由 |
| [src/feed.rs](src/feed.rs) | `rooms.watch`（SSE 订阅）与 `rooms.announce`（广播）procedure 及 REST 投影 |
| [src/greeting.rs](src/greeting.rs) | 语言协商问候语、`POST /locale` 写 cookie 与多语言 404 错误响应 |
| [src/signup.rs](src/signup.rs) | `Valid<Json<Signup>>` 输入规则与本地化 422 错误输出 |
| [src/uploads.rs](src/uploads.rs) | `Multipart::next_part` 流式读取、大小限制与文件魔数白名单校验 |
| [src/welcome.rs](src/welcome.rs) | MiniJinja 渲染 `templates/welcome.html` 与查询参数 HTML 转义 |
| [src/tests/mod.rs](src/tests/mod.rs) | 覆盖 h2c、TLS ALPN、SSE、上传、多语言与模板的集成测试 |
