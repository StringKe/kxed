# 对象存储

> 属于 [kxed](https://crates.io/crates/kxed) 全栈 Rust 后端框架生态：[官网](https://kxed.dev) | [在线文档](https://kxed.dev/docs) | [源码仓库](https://github.com/StringKe/kxed) | [主包 crates.io](https://crates.io/crates/kxed)

提供统一的 `ObjectStoreClient` 文件存储客户端：开发环境一行配置写入本机目录，生产环境无缝切换至 AWS S3、MinIO、Cloudflare R2 或 RustFS 等兼容存储，内置 Multipart 流式直传、安全下载与内联预览、签名 URL、大文件分段读写、缩略图变体、多盘路由与双盘同步镜像。实战用法见 [文件上传与对象存储教程](../../../docs/guide/20-files-storage.md)。

## 快速接入

在 `Cargo.toml` 开启主包 `kxed` 的对象存储与文件上传特性（Livecell 上传组件开启 `livecell-object-store` 时自动包含；独立组装可依赖 `kxed-plugins = { version = "0.0.19-alpha", features = ["object-store", "object-store-multipart"] }`）：

```toml
[dependencies]
kxed = { version = "0.0.19-alpha", features = [
    "object-store",
    "multipart",
] }
```

在应用配置文件中指定存储位置（本地开发配 `[object_store.local]`，上线改配 `[object_store.s3]`，业务代码一行不改）：

```toml
[object_store.local]
root = "storage/app"
```

在应用中注册 `ObjectStorePlugin::new()`，即可完成文件上传保存与安全下发：

<!-- 不编译：应用侧经 kxed 主包接入示例 -->
```rust,ignore
use kxed::http::HeaderMap;
use kxed::plugins::object_store::{FilePartStore, ObjectPath, ObjectStorePlugin};
use kxed::prelude::*;

async fn upload_avatar(ctx: AppCtx, mut form: Multipart) -> Result<String, AppErr> {
    let who = ctx.require_identity().await?;
    let rule = FileRule::new().max_bytes(5 << 20).mime(&["image/png", "image/jpeg"]).max_fields(1);
    while let Some(part) = form.next_part(&rule).await? {
        if let FormPart::File(file) = part {
            let key = ObjectPath::from(format!("avatars/{}", who.subject()));
            let stored = file.store(&ctx.object_store()?, &key).await?;
            return Ok(stored.mime);
        }
    }
    Err(AppErr::bad_request("file is required"))
}

async fn download_invoice(ctx: AppCtx, headers: HeaderMap) -> Result<kxed::http::Response, AppErr> {
    let path = ObjectPath::from("invoices/2026-10.pdf");
    Ok(ctx.object_store()?.download(&path, "发票-2026-10.pdf", &headers).await?)
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .plugin(ObjectStorePlugin::new())
        .routes(|router| {
            router.route("/api/avatar", post(upload_avatar));
            router.route("/api/invoice", get(download_invoice));
        })
        .run()
        .await
}
```

## 用法

通过 `ctx.object_store()?` 获取默认存储客户端（具名存储调 `ctx.object_store_of("name")?`）。对象路径统一使用 `ObjectPath::from("dir/name")` 构造（自动将 `.` 与 `..` 段安全编码，杜绝目录穿越）：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_core::{AppCtx, AppErr};
use kxed_plugins::object_store::{AppCtxObjectStore, ObjectPath};

async fn avatar(ctx: AppCtx) -> Result<Vec<u8>, AppErr> {
    let bytes = ctx.object_store()?.get(&ObjectPath::from("avatars/ada.png")).await?;
    Ok(bytes.to_vec())
}
```

- **基础小对象操作**：`get`、`put`、`delete`、`head`（取元数据）、`get_range`、`exists`、`copy` 与 `rename`（S3 单次复制上限 5 GiB）。`get` 与 `put` 将完整内容放入内存并在单次 `timeout` 内传完，适合几兆以内的头像或小附件；大文件请用下方的流式上传、分段读写或签名 URL。
- **字典序分页列举 `list(prefix, after, limit)`**：按路径段前缀递归列出字典序排在 `after` 之后的一页 `ObjectPage { objects, next }`（每页上限 `MAX_LIST_PAGE` 即 1000 条，`next` 为 `None` 表示列完）：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_plugins::object_store::{ObjectPath, ObjectStoreClient, ObjectStoreError};

async fn report_keys(stores: &ObjectStoreClient) -> Result<Vec<String>, ObjectStoreError> {
    let prefix = ObjectPath::from("reports");
    let (mut keys, mut after) = (Vec::new(), None);
    loop {
        let page = stores.list(Some(&prefix), after.as_ref(), 100).await?;
        keys.extend(page.objects.iter().map(|meta| meta.location.to_string()));
        match page.next {
            Some(next) => after = Some(next),
            None => return Ok(keys),
        }
    }
}
```

### 保存上传的文件

同时开启 `object-store` 与 `multipart` 后，`FilePart::store(&stores, &path)` 边读取 HTTP 上传流边写入存储（不足 8 MiB 单次原子 PUT，8 MiB 及以上自动按 8 MiB 分片并发上传、峰值驻留 <= 40 MiB，中途报错或断连自动后台 abort 清理分片），返回包含内容实测 `mime` 与字节数的 `StoredFile`：

<!-- 不编译：doctest 默认未开启 multipart 特性 -->
```rust,ignore
use kxed_core::{AppCtx, AppErr, FileRule, FormPart, Multipart};
use kxed_plugins::object_store::{AppCtxObjectStore, FilePartStore, ObjectPath};

async fn avatar(ctx: AppCtx, mut form: Multipart) -> Result<String, AppErr> {
    let rule = FileRule::new().max_bytes(5 << 20).mime(&["image/png", "image/jpeg"]).max_fields(1);
    let stores = ctx.object_store()?;
    while let Some(part) = form.next_part(&rule).await? {
        if let FormPart::File(file) = part {
            let stored = file.store(&stores, &ObjectPath::from("avatars/42")).await?;
            return Ok(format!("{} {}", stored.mime, stored.size));
        }
    }
    Err(AppErr::bad_request("file is required"))
}
```

上传安全基线：对象 `path` 必须由服务端按业务主键或随机 ID 生成，切勿拼接客户端自报文件名；接收超 2 MiB 文件需同步调大 `server.http.max_body_bytes` 与 `security.max_body_bytes`，开放大文件上传前应要求登录并配合 [Security 限流](SECURITY.md#来源-key-与限流)；生产 S3 Bucket 须配置 `AbortIncompleteMultipartUpload` 生命周期规则兜底回收进程崩溃残留分片。

### 下载与内联显示

`download(path, filename, &headers)` 与 `inline(path, content_type, &headers)` 按 8 MiB 分段流式输出响应，原生支持 HTTP 单段 `Range`（206 断点续传与音视频拖动，越界返 416）与 `ETag`，并强制附加 `X-Content-Type-Options: nosniff` 与 `Content-Security-Policy: sandbox` 隔离脚本执行：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use axum::http::HeaderMap;
use kxed_core::{AppCtx, AppErr};
use kxed_plugins::object_store::{AppCtxObjectStore, ObjectPath};

async fn invoice(ctx: AppCtx, headers: HeaderMap) -> Result<axum::response::Response, AppErr> {
    let stores = ctx.object_store()?;
    let path = ObjectPath::from("invoices/2026-10.pdf");
    Ok(stores.download(&path, "发票 2026-10.pdf", &headers).await?)
}
```

- **严格内联 MIME 白名单**：`inline` 仅对安全的位图（PNG/JPEG/GIF/WebP/AVIF）、PDF 与常见音视频格式输出 `Content-Disposition: inline`（请传入上传时按文件头实测落库的 `StoredFile::mime`）；遇到 HTML、SVG、XML 或纯文本等潜在跨站脚本载体时，自动降级为 `application/octet-stream` 附件下载。

### 签名 URL

大文件下载、高并发音视频分发或浏览器大文件直传时，调用 `signed_url(method, path, expires_in)` 签发短时预签名链接，让浏览器直接与 S3 交互而不占用应用带宽与连接槽位（仅 S3 存储支持，本地目录与内存存储无签名器，返回 500 `object_store_failed`）：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_core::{AppCtx, AppErr};
use kxed_plugins::object_store::object_store::signer::Method;
use kxed_plugins::object_store::{AppCtxObjectStore, ObjectPath};
use std::time::Duration;

async fn export_link(ctx: AppCtx) -> Result<String, AppErr> {
    let path = ObjectPath::from("exports/2026-10.csv");
    let url = ctx.object_store()?.signed_url(Method::GET, &path, Duration::from_secs(600)).await?;
    Ok(url.to_string())
}
```

### 图片变体

调用 `variant(path, &spec)` 可为存储中的原图（支持 PNG、JPEG、GIF 首帧与 WebP，自动按 EXIF 转正，保持长宽比缩小不放大）按需生成缩略图并缓存至 `<path>.variants/<spec>`（已存在则直接返回 key，不重复解码）：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use axum::http::HeaderMap;
use kxed_core::{AppCtx, AppErr};
use kxed_plugins::object_store::{AppCtxObjectStore, ObjectPath, VariantSpec};

async fn avatar_thumbnail(ctx: AppCtx, headers: HeaderMap) -> Result<axum::response::Response, AppErr> {
    let stores = ctx.object_store()?;
    let spec = VariantSpec::webp(200, 200);
    let key = stores.variant(&ObjectPath::from("avatars/42"), &spec).await?;
    Ok(stores.inline(&key, spec.mime(), &headers).await?)
}
```

恶意压缩炸弹防线：解码前严格核查原图 <= 32 MiB、单边 <= 16,384 像素、总像素 <= 4,000 万且纳入进程读缓冲总额度管控，超限或损坏图片返回 422 `object_store_invalid_image`；删除原图时记得一并清理对应的 `.variants` 路径。

### 分段读写

后台任务流式搬运或归档超大对象时，使用 `stores.reader(from)`（首段 256 KiB 低延迟，随后倍增至 8 MiB 并发预取且校验 ETag 一致）与 `stores.writer(to)`（或已知大小上限的 `writer_bounded(to, max)`）：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_plugins::object_store::{ObjectPath, ObjectStoreClient, ObjectStoreError};

async fn archive(stores: &ObjectStoreClient, from: &ObjectPath, to: &ObjectPath) -> Result<(), ObjectStoreError> {
    let mut reader = stores.reader(from).await?;
    let mut writer = stores.writer(to).await?;
    loop {
        let step = match reader.next_chunk().await {
            Ok(Some(chunk)) => writer.write(chunk).await,
            Ok(None) => break,
            Err(error) => Err(error),
        };
        if let Err(error) = step {
            writer.abort().await?;
            return Err(error);
        }
    }
    writer.finish().await?;
    Ok(())
}
```

全进程并发流式读写的内存占用分别由 `object_store.read_buffer_bytes` 与 `write_buffer_bytes`（默认各 256 MiB）硬性封顶，额度耗尽等待超时返回 503 `object_store_busy`，杜绝并发大文件将进程 OOM。

### 具名存储

需要同时操作多个存储桶或区分公开/归档盘时，配置 `object_store.disks.<name>` 并通过 `ctx.object_store_of("archive")?` 获取（可选设 `prefix` 挂载子前缀、设 `read_only = true` 禁止写入，或设 `object_store.default = "<name>"` 指向默认盘）：

```toml
[object_store.s3]
bucket = "media"

[object_store.disks.archive]
prefix = "archive"
read_only = true

[object_store.disks.archive.s3]
bucket = "media"
```

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_core::{AppCtx, AppErr};
use kxed_plugins::object_store::{AppCtxObjectStore, ObjectPath};

async fn archived(ctx: AppCtx) -> Result<Vec<u8>, AppErr> {
    let bytes = ctx.object_store_of("archive")?.get(&ObjectPath::from("2025/ledger.csv")).await?;
    Ok(bytes.to_vec())
}
```

### 镜像

在具名盘上配置 `mirror_to = "<backup_disk>"` 后，所有经客户端写入与删除的操作（`put`、`delete`、`copy`、`rename`、`writer`、`FilePart::store`、`variant`）先写主盘，成功后自动同步写入镜像盘（读取始终只走主盘；直传签名 URL 不经本进程，不触发镜像）：

```toml
[object_store.disks.media]
mirror_to = "media_backup"
mirror_policy = "fail"

[object_store.disks.media.s3]
bucket = "media"

[object_store.disks.media_backup.s3]
bucket = "media-backup"
```

镜像盘遇到网络超时或 5xx 时自动退避重试 3 次（100ms/200ms/400ms）；仍失败时递增指标 `kxed_object_store_mirror_failure_total{disk}`，并按 `mirror_policy` 处置：`fail`（默认）返回 500 `object_store_mirror_failed`，`warn` 仅记告警日志并返回主盘写入成功。

### TUS 1.0 断点续传

开启 `object-store-tus` feature 后，可使用 `TusService` 在任意路由前缀挂载标准 TUS 1.0.0 断点续传端点（支持 `OPTIONS`、`POST`、`HEAD`、`PATCH`、`DELETE` 及 `creation`、`termination`、`checksum` 扩展）：

- 通过 `TusConfig` 限定单文件上限、单次 `PATCH` 上限、分片大小（不低于 `MIN_PART_SIZE_BYTES = 5 MiB`，兼容 S3/R2 约束）与会话生命周期；`TusHooks` 负责上传前的鉴权与目标对象键计算及完成后的业务落库回调。
- 默认会话存储 `CacheTusSessionStore` 复用 `CachePlugin` 分布式锁与乐观锁防止同一上传会话并发写乱序；小文件自动退化为单次 `put`，大文件经 `ObjectStoreClient::multipart_store()` 跨请求流式拼接；可定时调用 `TusService::sweep_expired` 清理超时孤儿分片并返回 `TusSweepReport`。

### 本机目录与内存存储

- **本机目录（`object_store.local.root`）**：开发环境免装对象存储容器即可完整运行，每次写入均执行 `fsync` 落盘。
- **单测内存存储（`ObjectStorePlugin::memory()`）**：在集成测试中替换 `ObjectStorePlugin::new()`，为主存储与所有具名盘创建纯内存实例，无需接触磁盘或网络（自定义云厂商适配器也可通过 `ObjectStorePlugin::with_stores` 注入）。

## Config

| key | default | contract |
| --- | --- | --- |
| `object_store.s3.bucket` | 无 | S3 模式下必填；集群内必须一致 |
| `object_store.s3.region` | `us-east-1` | 非空区域名；集群内必须一致 |
| `object_store.s3.endpoint` | 空 | 为空使用 AWS 官方端点，MinIO/R2 等兼容服务填完整 URL；集群内必须一致 |
| `object_store.s3.access_key_id`、`object_store.s3.secret_access_key` | 空 | 访问密钥（`SecretString` 自动脱敏） |
| `object_store.s3.allow_http` | `false` | 本地测试连接明文 `http://` 端点时必须显式设为 `true` |
| `object_store.s3.virtual_hosted_style` | `false` | 是否启用虚拟主机风格域名寻址 |
| `object_store.s3.timeout` | `10s` | 单次请求（小对象整读整写或大对象单个 8 MiB 分片）超时上限，范围 `1s..=300s` |
| `object_store.local.root` | 空 | 非空时切换为本机目录后端（与 `object_store.s3` 互斥，单次操作超时固定 10s） |
| `object_store.disks.<name>.s3.*`、`object_store.disks.<name>.local.root` | 无 | 具名存储盘配置（名称仅含 `a-z`、`0-9`、`_`，两段二选一） |
| `object_store.disks.<name>.prefix` | 空 | 该盘下所有对象自动附加的键前缀；各进程必须取同一值（见集群一致键） |
| `object_store.disks.<name>.read_only` | `false` | 设为 `true` 时一切写入返 500 `object_store_write_forbidden`；各进程必须取同一值 |
| `object_store.disks.<name>.mirror_to` | 空 | 同步双写的目标具名盘（目标须存在、可写且不级联）；集群内必须一致 |
| `object_store.disks.<name>.mirror_policy` | `fail` | 镜像写失败策略：`fail` 或 `warn`（仅配了 `mirror_to` 时可写）；各进程必须取同一值 |
| `object_store.default` | 空 | 将默认存储指向某个具名盘（此时不配顶层 `s3` / `local`）；集群内必须一致 |
| `object_store.read_buffer_bytes` | `268435456` | 进程内未消费分段读缓冲总上限（默认 256 MiB，范围 1 MiB..=4 GiB） |
| `object_store.write_buffer_bytes` | `268435456` | 进程内并发分片上传写缓冲总上限（默认 256 MiB，范围 1 MiB..=4 GiB） |

## 多实例与错误码速查

### 多实例

S3 后端天然支持多实例无状态共享，`config check` 会自动计算并核对上述 [集群一致键](../../../docs/CONFIGURATION.md#集群一致键) 的指纹。`local.root` 本机目录与 `memory()` 属于进程内数据面 `object_store`：开启了 `fabric.discovery.mode` 或配置了 `fabric.seeds` 启动集群时，除非确认挂载了共享网络文件系统并在 `fabric.allow_process_local` 显式列出 `object_store`，否则预检与启动直接拦截报错。

### 错误状态码映射

| 错误情形 | HTTP 状态码与错误码 | 重试分类 |
| --- | --- | --- |
| 对象或复制源不存在 | 404 `object_store_not_found` | `Settled` |
| 上传文件超出 `FileRule::max_bytes` / 图片损坏或尺寸超限 | 413 `file_too_large` / 422 `object_store_invalid_image` | `Settled` |
| 存储网络故障、超时、5xx 或磁盘满 / 读写缓冲额度耗尽 | 503 `object_store_unavailable` / 503 `object_store_busy` | `NotExecuted` |
| 分片上传最终合并请求发出后超时，无法确认是否已生效 | 504 `object_store_commit_unknown` | `Indeterminate` |
| 写只读盘 / 镜像盘写入失败（`fail` 策略） / 本地无权限等其他错误 | 500 `object_store_write_forbidden` / `object_store_mirror_failed` / `object_store_failed` | `Settled` |
