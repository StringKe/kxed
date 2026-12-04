# 文件上传、静态资源与对象存储

本篇搭建带类型嗅探的流式文件上传、本地静态目录挂载以及基于 `ObjectStorePlugin` 的对象读写与安全下载接口。开发环境写入本地目录，上线改配置即可切换至 S3 兼容存储。

## 配置上传、静态目录与对象存储

工程基础见 [第一个应用](01-start.md) 与 [HTTP 路由](18-http.md)。

第 1 步，新建 `Cargo.toml`，启用文件上传、静态资源与对象存储特性：

```toml
[package]
name = "guide-files-storage"
version = "0.0.17-alpha"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { version = "0.0.17-alpha", features = ["multipart", "static-files", "object-store"] }
```

第 2 步，新建 `config/static_files.toml`，把相对工作目录的 `public` 文件夹挂载到 `/assets` 前缀：

```toml
[[mounts]]
route = "/assets"
dir = "public"
```

第 3 步，新建 `config/object_store.toml`，开发阶段使用本机目录后端持久化上传对象（线上改为 `[s3]` 段即可，业务代码零改动）：

```toml
[local]
root = "storage/app"
```

## 编写流式上传与安全下载接口

第 4 步，新建 `src/files.rs`。上传接口用 `FileRule` 校验文件大小与魔数类型，并由服务端分配递增对象键、调用 `file.store` 边读边写入对象存储；下载接口用 `download` 流式回传并附加安全响应头：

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

第 5 步，注册 `ObjectStorePlugin::new()` 并挂载上传与下载路由，写 `src/main.rs`：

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

先准备静态文件目录与本地对象存储根目录，再启动服务：

```bash exec
mkdir -p public storage/app
printf 'body { margin: 0; }\n' > public/app.css
```

```bash run
cargo run
```

依次验证静态资源读取、Multipart 流式上传写入对象存储、以及下载内容与安全响应头：

```bash exec
curl --fail --silent http://127.0.0.1:8080/assets/app.css
curl --fail --silent -F title=styles -F file=@public/app.css http://127.0.0.1:8080/uploads; echo
curl --fail --silent http://127.0.0.1:8080/downloads/1
curl --silent --include http://127.0.0.1:8080/downloads/1 | tr -d '\r' | grep -i -E '^(content-disposition|x-content-type-options):' | sort
curl --silent --output /dev/null --write-out '%{http_code}\n' http://127.0.0.1:8080/downloads/999
```

预期输出：

```text output
body { margin: 0; }
{"id":1,"title":"styles","file_name":"app.css","mime":"text/plain","size":20}
body { margin: 0; }
content-disposition: attachment; filename="file-1.txt"; filename*=UTF-8''file%2D1%2Etxt
x-content-type-options: nosniff
404
```

- 第 1 行读取静态目录 `public/app.css`。
- 第 2 行将上传内容流式落盘至 `storage/app/uploads/1`，返回实测类型 `text/plain` 与 20 字节大小。
- 后 4 行验证 `download` 读出完整原文、强制附加 `attachment` 与 `nosniff` 响应头，访问不存在的对象键返回 `404`。

## 文件上传与对象存储生产要点

| 能力 | 推荐写法 | 生产边界 |
| --- | --- | --- |
| 上传大小与类型校验 | `FileRule::new().max_bytes(..).mime(&[..])` | 整包同时受 `server.http.max_body_bytes`（默认 2 MiB）限制；按文件头魔数嗅探（SVG 不归入 `image/*`） |
| 大文件流式写入 | `file.store(&stores, &key).await?` | 小于 8 MiB 单次原子 PUT，8 MiB 及以上自动分片并发上传，中断自动清理残留分片 |
| 对象键与下载防护 | 服务端生成主键 `ObjectPath::from(..)` + `download` / `inline` | 绝不拼接客户端原始文件名；`inline` 仅放行安全位图、PDF 与音视频，HTML/SVG 强制降级附件 |
| 静态目录与多实例 | `static_files.mounts` + S3 后端 | 静态资源随镜像一致打包；多实例集群下对象存储必须改用 `object_store.s3.*`（本地目录会被启动护栏拦截） |

- **切换 S3 与多存储桶**：线上在 `config/object_store.toml` 改为 `[s3]`（配置 `bucket`、`region` 与可选 `endpoint`）即可对接 AWS S3、MinIO 或 Cloudflare R2；配置 `object_store.disks.<name>.*` 后通过 `ctx.object_store_of("archive")?` 访问多个存储桶，大文件直传可用 `signed_url`（详见 [object-store README](../../crates/plugins/docs/OBJECT-STORE.md)）。
- **单测隔离**：自动化测试中可用 `ObjectStorePlugin::memory()` 替换 `ObjectStorePlugin::new()`，不接触本地磁盘或网络即可测试上传下载逻辑。

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 上传几兆文件直接返回 `413` | 超出全局 `server.http.max_body_bytes`（默认 2 MiB）或 `FileRule::max_bytes` | 同步调大 `server.http.max_body_bytes`（开启 `SecurityPlugin` 时含 `security.max_body_bytes`）与 `FileRule` |
| 启动提示 `static_files.mounts` 目录不存在 | 配置的静态目录相对当前工作目录不存在 | 启动前创建 `public/` 目录，或在与 `config/` 同级的工程根目录启动 |
| 多实例集群启动拦截 `object_store` | 集群模式下仍配置了单机 `object_store.local.root` | 生产集群切换为 `object_store.s3.*`；确有共享网络盘时再写入 `fabric.allow_process_local` |
| 本地测试对 `download` 或 `signed_url` 报错 | `local` / `memory` 存储不支持 `signed_url`（返 `500` `object_store_failed`） | 预签名链接仅在 S3 后端可用，本地开发改用服务端 `download` 代理或本地 MinIO |

## 参考

- [object-store README](../../crates/plugins/docs/OBJECT-STORE.md)：S3 配置、多盘镜像、图片缩略图变体与大对象分段读写
- [multipart README](../../crates/core/src/handler/multipart/README.md)：流式表单解析、MIME 魔数与错误码
- [多语言、模板与缓存](21-i18n-templates.md)：Fluent 翻译、MiniJinja 模板渲染、缓存与原生 SSE
