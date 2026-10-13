# kxed-plugin-object-store

`kxed-plugin-object-store` 是官方 S3 兼容对象存储 plugin：按 `object_store.s3.*` 连接 AWS S3、MinIO、R2、RustFS 等存储，start 时把 `ObjectStores` 放进 AppState，每个请求都有超时上限。本机开发与测试可以换成进程内存存储，见[本机开发与测试](#本机开发与测试)。

```toml
[dependencies]
kxed-core = { git = "https://github.com/StringKe/kxed.git" }
kxed-plugin-object-store = { git = "https://github.com/StringKe/kxed.git" }
```

kxed 还没有发布到 crates.io，依赖写成 git 依赖，写法见[仓库 README 快速开始](../../README.md#快速开始)。

应用可以直接把 `ObjectStorePlugin::new()` 注册到 `kxed-core` lifecycle，也可以启用 `kxed` 的 `object-store` feature 后使用 `kxed::plugins::object_store`。`livecell-object-store` feature 隐含 `object-store`，让 Livecell 上传复用同一连接，见 [Livecell plugin](../livecell/plugin/README.md)。

## 用法

handler 引入 `AppCtxObjectStore` 后调用 `ctx.object_stores()` 取 `ObjectStores`，再用 `get`、`put`、`delete` 读写，`head` 取元数据，`get_range` 读一段字节；未注册 plugin 时返回 500，code `state_missing`。

```rust
use kxed_core::{AppCtx, AppErr};
use kxed_plugin_object_store::object_store::path::Path;
use kxed_plugin_object_store::AppCtxObjectStore;

async fn avatar(ctx: AppCtx) -> Result<Vec<u8>, AppErr> {
    let bytes = ctx.object_stores()?.get(&Path::from("avatars/ada.png")).await?;
    Ok(bytes.to_vec())
}
```

`get` 与 `put` 把整个对象放在内存里，一次请求要在 `object_store.s3.timeout` 内传完，适合头像、附件这类小对象。S3 客户端的超时覆盖一次请求从连接到读完 body，所以大对象按下面两种方式处理。

### 签名 URL

`signed_url(method, path, expires_in)` 签出限时 URL，浏览器或下游服务在有效期内直接向存储发请求，内容不经过本进程，也不受 `timeout` 约束。`Method::GET` 用于下载，`Method::PUT` 让客户端直传。`ObjectStorePlugin::new()` 建的 S3 句柄能签名；`ObjectStores::new` 接入的自建存储没有签名器，除非再调用 `with_signer`，否则返回 `ObjectStoreError::Unsigned`（500 `object_store_error`）。URL 本身就是授权，持有者在有效期内都能用，有效期按一次下载所需设短，S3 上限是 7 天。

```rust
use kxed_core::{AppCtx, AppErr};
use kxed_plugin_object_store::object_store::path::Path;
use kxed_plugin_object_store::object_store::signer::Method;
use kxed_plugin_object_store::AppCtxObjectStore;
use std::time::Duration;

async fn export_link(ctx: AppCtx) -> Result<String, AppErr> {
    let path = Path::from("exports/2026-10.csv");
    let stores = ctx.object_stores()?;
    let url = stores.signed_url(Method::GET, &path, Duration::from_secs(600)).await?;
    Ok(url.to_string())
}
```

### 分段读写

`reader(path)` 先取元数据，之后每次 `next_chunk()` 发一个 range 请求，默认每段 8 MiB，可用 `with_chunk_size` 调整。每段单独受 `timeout` 约束，内存占用以段为上限。每段请求都带打开时的 ETag，对象在读的途中被改写时返回 `Precondition` 错误，不会拼出新旧混合的内容。

`writer(path)` 开始一次分片上传，`write` 按 8 MiB 一片上传，最多 4 片同时在途，`finish` 合并后对象才可见。中途出错时调用 `abort` 清理已上传的分片。`finish` 超时或进程退出会在存储里留下未完成的分片，bucket 应配置 `AbortIncompleteMultipartUpload` 生命周期规则回收。

```rust
use kxed_plugin_object_store::object_store::path::Path;
use kxed_plugin_object_store::{ObjectStoreError, ObjectStores};

async fn archive(stores: &ObjectStores, from: &Path, to: &Path) -> Result<(), ObjectStoreError> {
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

其他操作（列举、复制、条件写）经 `store()` 取底层 `ObjectStore`，并用 `bounded` 套上同一个超时。

依赖对象存储的 plugin 用 `require_capability::<ObjectStoreCapability>()` 排在本 plugin 之后。`ObjectStorePlugin::stores(stores)` 使用调用方构造的存储，不读 `object_store.s3.*`。

### 保存上传的文件

打开本 crate 的 `multipart` feature（facade 同时开 `object-store` 与 `multipart` 时自动带上），`Multipart::next_part` 取到的 `FilePart` 就多一个 `store(&stores, &path)`：边读边写进对象存储，返回 `StoredFile`（`path`、`size`、按内容判定的 `mime`、`e_tag`、`version`）。

<!-- 不编译：README 的 doctest 用默认 feature，没有 Multipart；同一示例在 FilePartStore::store 的 rustdoc 上编译 -->
```rust,ignore
use kxed_core::{AppCtx, AppErr, FileRule, FormPart, Multipart};
use kxed_plugin_object_store::object_store::path::Path;
use kxed_plugin_object_store::{AppCtxObjectStore, FilePartStore};

async fn avatar(ctx: AppCtx, mut form: Multipart) -> Result<String, AppErr> {
    let rule = FileRule::new().max_bytes(5 << 20).mime(&["image/png", "image/jpeg"]).max_fields(1);
    let stores = ctx.object_stores()?;
    while let Some(part) = form.next_part(&rule).await? {
        if let FormPart::File(file) = part {
            let stored = file.store(&stores, &Path::from("avatars/42")).await?;
            return Ok(format!("{} {}", stored.mime, stored.size));
        }
    }
    Err(AppErr::bad_request("file is required"))
}
```

`path` 是完整的对象 key，由服务端生成（用户 id、记录 id 或随机值），同名对象被覆盖。`file_name()` 是客户端填的，不要拼进 key。对象上不写 `Content-Type`：把 `stored.mime` 与 key 一起落库，下发时按它设置响应头，并遵守 [`SECURITY.md`](../../SECURITY.md) 的下载规则。

| 文件大小 | 写法 | 中途失败后存储里的状态 |
| --- | --- | --- |
| 不足 8 MiB | 读完后一次 PUT，对象原子出现 | 什么都没有 |
| 8 MiB 及以上 | 分片上传，8 MiB 一片，最多 4 片在途，读完后合并 | 已上传的分片被 abort，对象不出现 |

内存占用以 5 个分片（40 MiB）为上限，与文件大小无关。文件大小由 `FileRule::max_bytes` 与请求体总量 `server.http.max_body_bytes` 限制，对象存储这一侧不再设上限；`max_body_bytes` 默认 2 MiB，接收更大的文件要先调大它。

| 情况 | 结果 |
| --- | --- |
| 超出 `max_bytes` | 413 `file_too_large`，返回前 abort |
| 请求体读到一半出错 | 400 `invalid_body`，返回前 abort |
| 客户端断开，handler 被取消 | 没有响应；分片上传由后台任务 abort |
| 存储超时或 5xx | 503 `object_store_unavailable`，返回前 abort |
| 合并（`finish`）超时，或进程在上传途中退出 | 分片留在存储里，等 bucket 的 `AbortIncompleteMultipartUpload` 生命周期规则回收 |

abort 自身失败只写一条 warn，不改变返回给客户端的错误。一个请求带多个文件时逐个 `store`，前面已写好的对象不会因后面的文件失败而撤销，需要整体成败的业务自己删除已写的 key。

### 本机开发与测试

`ObjectStorePlugin::memory()` 把对象放在进程内存里（`object_store` 的 `InMemory`），不读 `object_store.s3.*`，本机开发和集成测试不必起 MinIO 或 RustFS 容器。handler 代码不变，按配置或命令行参数在 main 里二选一注册：

```rust
use kxed_plugin_object_store::ObjectStorePlugin;

fn object_store_plugin(local_dev: bool) -> ObjectStorePlugin {
    if local_dev {
        ObjectStorePlugin::memory()
    } else {
        ObjectStorePlugin::new()
    }
}
```

内存存储的对象随进程退出消失，多进程之间不共享，`signed_url` 返回 `ObjectStoreError::Unsigned`；只用于单进程开发与测试，部署用 `ObjectStorePlugin::new()`。它是进程内数据面 `object_store`：带 `fabric.seeds` 启动的进程里 build 与 `config check` 预检都失败，除非 `fabric.allow_process_local` 列出 `object_store`；运行期才加入集群时写一次 warn。要把对象写到本机目录时，应用直接依赖与本 plugin 同版本的 `object_store`（当前 0.14，见仓库根 `Cargo.toml`）并打开它的 `fs` feature，用 `LocalFileSystem::new_with_prefix(dir)?` 构造后经 `ObjectStores::new(Arc::new(..))` 传给 `stores`；本 plugin 只编入 `aws` feature，不自带本地目录后端。版本不同时 Cargo 解析出两份 crate，`Arc<dyn ObjectStore>` 类型对不上，编译失败。本地目录后端没有签名器，`signed_url` 返回 `ObjectStoreError::Unsigned`。

```toml
[dependencies]
object_store = { version = "0.14", default-features = false, features = ["fs"] }
```

存储超时返回 `ObjectStoreError::TimedOut`，`is_unavailable()` 把超时与存储 5xx 归为暂不可用，`is_not_found()` 判定对象不存在。`ObjectStoreError` 实现 `CallFailure` 与到 `AppErr` 的转换：暂不可用 503 `object_store_unavailable`，对象不存在 404 `object_store_not_found`，其余 500 `object_store_error`，响应文本固定，存储原文只进日志。ready 时 plugin 对存储做一次有界的根目录列举，失败则启动回滚。

## Config

| key | default | contract |
| --- | --- | --- |
| `object_store.s3.bucket` | 无 | 必填，缺失或为空时 `config check` 预检（注册了 `ObjectStorePlugin::new()` 实例时）与 build 都失败；集群内必须一致 |
| `object_store.s3.region` | `us-east-1` | 非空；集群内必须一致 |
| `object_store.s3.endpoint` | 空 | 空串走 AWS 官方端点；兼容存储写完整 URL；集群内必须一致 |
| `object_store.s3.access_key_id`、`object_store.s3.secret_access_key` | 空 | `SecretString`，Debug 与报错脱敏 |
| `object_store.s3.allow_http` | `false` | 允许 `http://` 端点，只用于本地测试存储；`endpoint` 以 `http://` 开头时必须设为 `true`，否则 section 校验报 `endpoint uses http:// but allow_http is false`，预检与 build 同样失败 |
| `object_store.s3.virtual_hosted_style` | `false` | 使用 virtual-hosted 风格寻址 |
| `object_store.s3.timeout` | `10s` | `1s..=300s`；单次存储请求上限，含客户端重试与读完 body；`get`、`put` 的整个对象与分段读写的每一段都要在这个上限内传完 |

环境变量按 `KXED__OBJECT_STORE__S3__BUCKET` 这样的双下划线分层。

## 多进程

每个进程各自连接同一个存储，对象存在存储里，不在进程内。多进程部署里 `bucket`、`region` 与 `endpoint` 必须一致，由配置的集群一致性校验保证。需要全集群可读的上传、导出文件放在这里，不要写本机目录。

`FilePart::store` 不在进程里留状态：进行中的上传只存在于接收该请求的进程，读到的内容直接进存储，写好的对象任何进程都能读。同一个 key 被两个进程同时写时后完成的一方生效，要避免覆盖就让 key 带上请求独有的部分。进程在上传途中被杀时没有其他进程接手，客户端重传；留下的分片由 bucket 生命周期规则回收。

API 文档在本地用 `cargo doc --locked -p kxed-plugin-object-store --open` 生成。
