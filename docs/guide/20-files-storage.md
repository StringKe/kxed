# 文件上传、静态资源与对象存储

托管静态文件，用表单上传文件，再从本地对象存储下载并核对内容。

## 配置上传、静态目录与对象存储

新建 `Cargo.toml`。

```toml
[package]
name = "guide-files-storage"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.101.0"

[dependencies]
kxed = { version = "0.0.19-alpha", features = ["multipart", "static-files", "object-store"] }
```

新建 `config/static_files.toml`，把相对工作目录的 `public` 文件夹挂载到 `/assets` 前缀。

```toml
[[mounts]]
route = "/assets"
dir = "public"
```

新建 `config/object_store.toml`，用本机目录存储上传对象。

```toml
[local]
root = "storage/app"
```

## 编写流式上传与安全下载接口

新建 `src/files.rs`。上传时边读边检查大小，按内容识别文件类型。服务端生成对象键，下载时再按编号读取对象。

```rust
use kxed::axum::http::HeaderMap;
use kxed::axum::response::Response;
use kxed::http::extract::{FileRule, FormPart, Multipart};
use kxed::plugins::object_store::ObjectPath;
use kxed::prelude::*;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Default)]
pub(crate) struct FileIds(AtomicU64);

#[derive(Serialize)]
pub(crate) struct StoredItem {
    id: u64,
    title: Option<String>,
    file_name: String,
    mime: &'static str,
    size: u64,
}

/// 边读 HTTP 上传流边写入对象存储，避免整文件常驻内存。
pub(crate) async fn upload(ctx: AppCtx, mut form: Multipart) -> Result<(StatusCode, Json<StoredItem>), AppErr> {
    let rule = FileRule::new()
        .max_bytes(64 * 1024)
        .max_fields(4)
        .mime(&["image/png", "image/jpeg", "application/pdf", "text/plain"]);
    let stores = ctx.object_store()?;
    let mut title = None;
    let mut stored_item = None;
    while let Some(part) = form.next_part(&rule).await? {
        match part {
            FormPart::Text { name, value } if name == "title" => title = Some(value),
            FormPart::Text { .. } => {}
            FormPart::File(file) => {
                let id = ctx.require_state::<FileIds>()?.0.fetch_add(1, Ordering::Relaxed) + 1;
                let file_name = file.file_name().to_owned();
                let key = ObjectPath::from(format!("uploads/{id}"));
                let stored = file.store(&stores, &key).await?;
                stored_item = Some(StoredItem {
                    id,
                    title: None,
                    file_name,
                    mime: stored.mime,
                    size: stored.size,
                });
            }
        }
    }
    let mut item = stored_item.ok_or_else(|| AppErr::bad_request("file is required"))?;
    item.title = title;
    Ok((StatusCode::CREATED, Json(item)))
}

/// 以附件形式流式下载对象，自动附加 nosniff、sandbox 与 Range 断点续传支持。
pub(crate) async fn download(ctx: AppCtx, Path(id): Path<u64>, headers: HeaderMap) -> Result<Response, AppErr> {
    let key = ObjectPath::from(format!("uploads/{id}"));
    Ok(ctx.object_store()?.download(&key, &format!("file-{id}.txt"), &headers).await?)
}
```

新建 `src/main.rs`，注册 `ObjectStorePlugin::new()` 并挂载上传与下载路由。

```rust
mod files;

use kxed::plugins::object_store::ObjectStorePlugin;
use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .provide(files::FileIds::default())
        .plugin(ObjectStorePlugin::new())
        .routes(|router| {
            router
                .route("/uploads", post(files::upload))
                .route("/downloads/{id}", get(files::download));
        })
        .run()
        .await
}
```

## 验证

在独立的练习目录里运行命令。下面会写入 `public/app.css` 和存储目录，使用新进程且未上传过文件时，第一个编号是 `1`。

```bash exec
mkdir -p public storage/app
printf 'body { margin: 0; }\n' > public/app.css
```

```bash run
cargo run
```

另开终端读取样式文件，再上传、下载并检查响应头。

```bash exec
curl --fail --silent http://127.0.0.1:8080/assets/app.css
curl --fail --silent -F title=styles -F file=@public/app.css http://127.0.0.1:8080/uploads; echo
curl --fail --silent http://127.0.0.1:8080/downloads/1
curl --silent --include http://127.0.0.1:8080/downloads/1 | tr -d '\r' | grep -i -E '^(content-disposition|x-content-type-options):' | sort
curl --silent --output /dev/null --write-out '%{http_code}\n' http://127.0.0.1:8080/downloads/999
```

预期输出如下。

```text output
body { margin: 0; }
{"id":1,"title":"styles","file_name":"app.css","mime":"text/plain","size":20}
body { margin: 0; }
content-disposition: attachment; filename="file-1.txt"; filename*=UTF-8''file%2D1%2Etxt
x-content-type-options: nosniff
404
```

同一段 CSS 出现两次。第一次直接来自静态目录，第二次从对象存储的 `uploads/1` 读出。上传响应里的 `file_name` 保留了客户端文件名，`mime` 则来自内容识别。这个样例是 20 字节的纯文本，最后一个换行也计入大小。

下载端显式指定了 `file-1.txt`。用 `attachment` 和 `nosniff` 检查浏览器收到的下载方式。要验证断点续传，可给下载请求加 `-i -H 'Range: bytes=0-3'`，应返回 206，正文为 `body`。读一个不存在的对象才会得到最后一行的 404。

若重复运行上传命令，沿用同一进程时编号会继续增加。下载路径要改用新响应中的 `id`，否则即使原文相同，也可能读到上一次上传的对象。

## 文件上传与对象存储生产要点

- `max_bytes(64 * 1024)` 限制每个字段，`max_fields(4)` 限制整张表单的字段数量，标题也计入。文件类型限制只作用于文件。见[上传规则](../../crates/core/src/handler/multipart/rule.rs)。
- 示例遇到文件就写入，最后只返回最后一个文件的元数据。接口若只收一个文件，应检查字段名和数量，并处理后续字段校验失败时已经写入的对象。
- 进程重启后计数器从头开始，本地目录里的文件仍在。实际应用应分配跨实例、跨重启不重复的对象键，保存对象归属，按用户权限检查下载请求。
- 多实例使用共享存储，见 [S3 与多存储桶](../../crates/plugins/docs/OBJECT-STORE.md)。
- 测试时用 `ObjectStorePlugin::memory()` 隔离文件读写。

## 选择上传方式

普通表单上传经过应用，可在写入前后做权限和内容检查。公开静态目录与上传对象目录分开，私有文件只从受保护的下载入口返回。

网络容易中断时，可用 `object-store-tus` 挂载 `TusService`。先从服务端读取已接收的偏移量，再续传剩余字节。浏览器按 S3 预签名地址直传会绕开应用的文件校验和镜像逻辑，业务应在确认对象内容后再发布下载入口。

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 上传几兆文件直接返回 `413` | 超出全局 `server.http.max_body_bytes`（默认 2 MiB）或 `FileRule::max_bytes` | 先确认拒绝请求的层级。按业务允许的文件大小配置 `FileRule`，请求体预算还要容纳表单边界和其他字段 |
| 启动提示 `static_files.mounts` 目录不存在 | 配置的静态目录相对当前工作目录不存在 | 启动前创建 `public/` 目录，或在与 `config/` 同级的工程根目录启动 |
| 多实例集群启动拦截 `object_store` | 集群模式下仍配置了单机 `object_store.local.root` | 生产集群切换为 `object_store.s3.*`；确有共享网络盘时再写入 `fabric.allow_process_local` |
| 本地测试调用 `signed_url` 失败 | 本地盘和内存盘不支持预签名，返回 500 `object_store_failed` | 本地开发用 `download` 代理。要测试预签名链接，选用 S3 后端 |

继续阅读 [object-store README](../../crates/plugins/docs/OBJECT-STORE.md)、[multipart README](../../crates/core/src/handler/multipart/README.md)、[多语言、模板与缓存](21-i18n-templates.md)。
