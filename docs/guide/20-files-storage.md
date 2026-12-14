# 文件上传、静态资源与对象存储

托管静态文件，用表单上传文件，再从本地对象存储下载并核对内容。

## 配置上传、静态目录与对象存储

新建 `Cargo.toml`。

```toml
[package]
name = "guide-files-storage"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.98.1"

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

新建 `src/files.rs`。上传前检查大小和文件头，由服务端分配对象键。下载时分段读取并返回文件。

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

准备静态目录和存储目录，然后启动服务。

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

应看到原文、`attachment` 和 `nosniff`。不存在的对象返回 `404`。

## 文件上传与对象存储生产要点

- 用 `FileRule` 同时校验文件大小和类型。对象键由服务端生成，禁止直接拼接上传文件名。
- 多实例使用共享存储，见 [S3 与多存储桶](../../crates/plugins/docs/OBJECT-STORE.md)。
- 测试时用 `ObjectStorePlugin::memory()` 隔离文件读写。

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 上传几兆文件直接返回 `413` | 超出全局 `server.http.max_body_bytes`（默认 2 MiB）或 `FileRule::max_bytes` | 同步调大 `server.http.max_body_bytes`（开启 `SecurityPlugin` 时含 `security.max_body_bytes`）与 `FileRule` |
| 启动提示 `static_files.mounts` 目录不存在 | 配置的静态目录相对当前工作目录不存在 | 启动前创建 `public/` 目录，或在与 `config/` 同级的工程根目录启动 |
| 多实例集群启动拦截 `object_store` | 集群模式下仍配置了单机 `object_store.local.root` | 生产集群切换为 `object_store.s3.*`；确有共享网络盘时再写入 `fabric.allow_process_local` |
| 本地测试对 `download` 或 `signed_url` 报错 | `local` / `memory` 存储不支持 `signed_url`（返 `500` `object_store_failed`） | 预签名链接仅在 S3 后端可用，本地开发改用服务端 `download` 代理或本地 MinIO |

继续阅读 [object-store README](../../crates/plugins/docs/OBJECT-STORE.md)、[multipart README](../../crates/core/src/handler/multipart/README.md)、[多语言、模板与缓存](21-i18n-templates.md)。
