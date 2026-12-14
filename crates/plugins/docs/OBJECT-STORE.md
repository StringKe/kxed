# 文件上传与对象存储

`ObjectStoreClient` 可写入本机目录或兼容 S3 的存储。HTTP 表单上传还需 `multipart`。见[文件上传教程](../../../docs/guide/20-files-storage.md)。

## 快速接入

```toml
[dependencies]
kxed = { version = "0.0.19-alpha", features = [
    "object-store",
    "multipart",
] }
```

本地开发设 `object_store.local.root`。改用 S3 时，移除 `[object_store.local]`，填写 [S3 配置](#配置)。

```toml
[object_store.local]
root = "storage/app"
```

注册 `ObjectStorePlugin`。示例假设已接入身份认证。上传和下载都按当前用户定位头像。

<!-- 不编译：应用侧经 kxed 主包接入示例 -->
```rust,ignore
use kxed::axum::{http::HeaderMap, response::Response};
use kxed::http::extract::{FileRule, FormPart, Multipart};
use kxed::plugins::object_store::{FilePartStore, ObjectPath, ObjectStorePlugin};
use kxed::prelude::*;

async fn upload_avatar(ctx: AppCtx, mut form: Multipart) -> Result<String, AppErr> {
    let who = ctx.require_identity().await?;
    let rule = FileRule::new().max_bytes(5 << 20).mime(&["image/png", "image/jpeg"]).max_fields(1);
    while let Some(part) = form.next_part(&rule).await? {
        if let FormPart::File(file) = part {
            let key = ObjectPath::from(format!("avatars/{}", who.subject()));
            let stores = ctx.object_store()?;
            let stored = file.store(&stores, &key).await?;
            return Ok(stored.mime.to_owned());
        }
    }
    Err(AppErr::bad_request("file is required"))
}

async fn download_avatar(ctx: AppCtx, headers: HeaderMap) -> Result<Response, AppErr> {
    let who = ctx.require_identity().await?;
    let path = ObjectPath::from(format!("avatars/{}", who.subject()));
    Ok(ctx.object_store()?.download(&path, "avatar", &headers).await?)
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .plugin(ObjectStorePlugin::new())
        .routes(|router| {
            router.route("/api/avatar", post(upload_avatar));
            router.route("/api/avatar", get(download_avatar));
        })
        .run()
        .await
}
```

登录后向 `POST /api/avatar` 提交单张小于 2 MiB 的 PNG 图片，预期返回 `image/png`，再用相同身份请求 `GET /api/avatar`，应下载到同一张图片。

## 用法

用 `ctx.object_store()?` 取默认盘，`ctx.object_store_of("name")?` 取具名盘。用 `ObjectPath::from("dir/name")` 构造键，`.` 和 `..` 路径段会被编码。

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_core::{AppCtx, AppErr};
use kxed_plugins::object_store::{AppCtxObjectStore, ObjectPath};

async fn avatar(ctx: AppCtx) -> Result<Vec<u8>, AppErr> {
    let bytes = ctx.object_store()?.get(&ObjectPath::from("avatars/ada.png")).await?;
    Ok(bytes.to_vec())
}
```

| 任务 | 方法 | 限制 |
| --- | --- | --- |
| 读写小文件 | `get`、`put` | 全量入内存，需在一次 `timeout` 内完成。大文件用[分段读写](#分段读写) |
| 读取元数据或片段 | `head`、`exists`、`get_range` | 仅按需读取 |
| 复制、改名或删除 | `copy`、`rename`、`delete` | S3 单次复制不超过 5 GiB |

`list(prefix, after, limit)` 按路径段前缀递归列举，按字典序返回 `after` 之后的一页。每页最多 1,000 条（`MAX_LIST_PAGE`）。将 `ObjectPage.next` 传给下一页，直到它为 `None`。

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

1. 启用 `object-store` 和 `multipart`。限制上传者身份并[配置限流](SECURITY.md#来源-key-与限流)。超过 2 MiB 时同时调大 `server.http.max_body_bytes` 和 `security.max_body_bytes`，为表单边界留出空间。
2. 按业务主键或随机 ID 生成对象路径。不要拼接客户端文件名。
3. 用 `FilePart::store(&stores, &path)` 写入，保存返回的 `StoredFile.mime` 和 `size`，分别为实测类型和字节数。

不足 8 MiB 时只发一次 PUT。达到 8 MiB 后按 8 MiB 并发分片，单次上传驻留最多 40 MiB。中断时后台清理分片。S3 桶还要设 `AbortIncompleteMultipartUpload` 生命周期规则，回收进程崩溃后的残片。

### 下载与内联显示

下载用 `download(path, filename, &headers)`，预览用 `inline(path, content_type, &headers)`。两者按 8 MiB 分段，支持 ETag 和单段 `Range`。范围有效返回 206，越界返回 416。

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

预览传入已保存的 `StoredFile.mime`。PNG、JPEG、GIF、WebP、AVIF、PDF 和常见音视频可内联。HTML、SVG、XML 和纯文本等改为 `application/octet-stream` 附件。两种方式都设置 `X-Content-Type-Options: nosniff` 和 `Content-Security-Policy: sandbox`。

### 签名 URL

让浏览器直传或直接下载时，用 `signed_url(method, path, expires_in)` 签发短期链接。仅 S3 支持，本地和内存盘返回 500 `object_store_failed`。直传不会触发[镜像](#镜像)。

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

用 `variant(path, &spec)` 缩小 PNG、JPEG、GIF 首帧或 WebP。图片按 EXIF 转正、等比缩小，不放大。命中 `<path>.variants/<spec>` 缓存时直接返回键。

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

解码前检查图片大小（最多 32 MiB）、单边长度（最多 16,384 像素）和总像素（最多 4,000 万）。解码受进程读缓冲预算限制。超限或文件损坏返回 422 `object_store_invalid_image`。删除原图时一并清理 `.variants`。

### 分段读写

搬运大文件用 `reader(from)` 和 `writer(to)`。已知大小上限时用 `writer_bounded(to, max)`。首次读取 256 KiB，随后倍增至 8 MiB，并发预取时校验 ETag。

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

等待缓冲额度超时会返回 503 `object_store_busy`。检查并发数和 `object_store.read_buffer_bytes`、`object_store.write_buffer_bytes`，默认各 256 MiB。

### 具名存储

在 `object_store.disks.<name>` 声明每个盘，用 `default` 指定默认盘。下面用 `ctx.object_store_of("archive")?` 访问归档盘。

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

在主盘指定 `mirror_to`。`put`、`delete`、`copy`、`rename`、`writer`、`FilePart::store` 和 `variant` 先改主盘，再同步镜像。读取只走主盘。

```toml
[object_store.disks.media]
mirror_to = "media_backup"
mirror_policy = "fail"

[object_store.disks.media.s3]
bucket = "media"

[object_store.disks.media_backup.s3]
bucket = "media-backup"
```

镜像超时或返回 5xx 时依次等待 100、200、400 ms，各重试一次。仍失败会增加 `kxed_object_store_mirror_failure_total{disk}`。**主盘变更已生效**。

| `mirror_policy` | 镜像最终失败时 |
| --- | --- |
| `fail`（默认） | 返回 500 `object_store_mirror_failed` |
| `warn` | 记告警，向调用方返回主盘成功结果 |

### TUS 1.0 断点续传

1. 开启 `object-store-tus`，在上传路由挂载 `TusService`。默认 `CacheTusSessionStore` 依赖 `CachePlugin`，用分布式锁与乐观锁控制同一会话的并发写入。
2. 在 `TusConfig` 设置单文件和单次 `PATCH` 上限、会话期限、分片大小。每片至少 5 MiB（`MIN_PART_SIZE_BYTES`）。
3. 在 `TusHooks` 鉴权、计算对象键，完成后写业务记录。小文件一次 `put`，大文件由 `multipart_store()` 跨请求组装。
4. 定期调用 `TusService::sweep_expired` 清理过期分片，检查 `TusSweepReport`。

支持 `OPTIONS`、`POST`、`HEAD`、`PATCH`、`DELETE` 及 `creation`、`termination`、`checksum` 扩展。

### 本机目录与内存存储

- `object_store.local.root` 指向本机目录，每次写入执行 `fsync`。
- 集成测试用 `ObjectStorePlugin::memory()` 将默认盘和具名盘切到内存。自定义适配器用 `ObjectStorePlugin::with_stores` 注入。

## 配置

| 键 | 默认 | 含义 |
| --- | --- | --- |
| `object_store.s3.bucket` | 无 | S3 必填 |
| `object_store.s3.region` | `us-east-1` | 区域名不能为空 |
| `object_store.s3.endpoint` | 空 | 默认 AWS 端点，MinIO、R2 等填完整 URL |
| `object_store.s3.access_key_id`、`object_store.s3.secret_access_key` | 空 | 访问密钥（`SecretString` 自动脱敏） |
| `object_store.s3.allow_http` | `false` | 本地测试连接明文 `http://` 端点时必须显式设为 `true` |
| `object_store.s3.virtual_hosted_style` | `false` | 是否启用虚拟主机风格域名寻址 |
| `object_store.s3.timeout` | `10s` | 单个请求或分片的超时，`1s..=300s` |
| `object_store.local.root` | 空 | 与 `object_store.s3` 互斥，单次操作超时固定 10s |
| `object_store.disks.<name>.s3.*`、`object_store.disks.<name>.local.root` | 无 | 两者选一，盘名仅含 `a-z`、`0-9`、`_` |
| `object_store.disks.<name>.prefix` | 空 | 盘内对象键前缀 |
| `object_store.disks.<name>.read_only` | `false` | 开启后写入返回 500 `object_store_write_forbidden` |
| `object_store.disks.<name>.mirror_to` | 空 | 目标盘须存在、可写且不再配置镜像 |
| `object_store.disks.<name>.mirror_policy` | `fail` | 仅设置 `mirror_to` 时可选 `fail` 或 `warn` |
| `object_store.default` | 空 | 指向具名盘，此时省略顶层的 `s3` 和 `local` |
| `object_store.read_buffer_bytes` | `268435456` | 进程分段读缓冲上限，1 MiB 至 4 GiB |
| `object_store.write_buffer_bytes` | `268435456` | 进程分片写缓冲上限，1 MiB 至 4 GiB |

## 多实例与错误码速查

### 多实例

集群使用共享 S3。各实例保持桶、区域、端点、默认盘、前缀、只读和镜像配置一致，用 `config check` 核对[集群一致键](../../../docs/reference/CONFIGURATION.md#集群一致键)。

启用 `fabric.discovery.mode` 或设置 `fabric.seeds` 后，默认拒绝本地和内存盘。确认本机目录挂载共享文件系统后，可将 `object_store` 加入 `fabric.allow_process_local`。内存盘始终无法跨进程共享。

### 错误状态码映射

| 错误情形 | HTTP 状态码与错误码 | 重试分类 |
| --- | --- | --- |
| 对象或复制源不存在 | 404 `object_store_not_found` | `Settled` |
| 上传文件超出 `FileRule::max_bytes` / 图片损坏或尺寸超限 | 413 `file_too_large` / 422 `object_store_invalid_image` | `Settled` |
| 存储网络故障、超时、5xx 或磁盘满 / 读写缓冲额度耗尽 | 503 `object_store_unavailable` / 503 `object_store_busy` | `NotExecuted` |
| 分片上传最终合并请求发出后超时，无法确认是否已生效 | 504 `object_store_commit_unknown` | `Indeterminate` |
| 写只读盘 / 镜像盘写入失败（`fail` 策略） / 本地无权限等其他错误 | 500 `object_store_write_forbidden` / `object_store_mirror_failed` / `object_store_failed` | `Settled` |
