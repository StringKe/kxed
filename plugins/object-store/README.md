# kxed-plugin-object-store

`kxed-plugin-object-store` 是官方 S3 兼容对象存储 plugin：按 `object_store.s3.*` 连接 AWS S3、MinIO、R2、RustFS 等存储，start 时把 `ObjectStores` 放进 AppState，每个请求都有超时上限。

```toml
[dependencies]
kxed-core = { git = "https://github.com/StringKe/kxed.git" }
kxed-plugin-object-store = { git = "https://github.com/StringKe/kxed.git" }
```

kxed 还没有发布到 crates.io，依赖写成 git 依赖，写法见[仓库 README 快速开始](../../README.md#快速开始)。

应用可以直接把 `ObjectStorePlugin::new()` 注册到 `kxed-core` lifecycle，也可以启用 `kxed` 的 `object-store` feature 后使用 `kxed::plugins::object_store`。`livecell-object-store` feature 隐含 `object-store`，让 Livecell 上传复用同一连接，见 [Livecell plugin](../livecell/plugin/README.md)。

## 用法

handler 引入 `AppCtxObjectStore` 后调用 `ctx.object_stores()` 取 `ObjectStores`，再用 `get`、`put`、`delete` 读写；未注册 plugin 时返回 500，code `state_missing`。

```rust
use kxed_core::{AppCtx, AppErr};
use kxed_plugin_object_store::object_store::path::Path;
use kxed_plugin_object_store::AppCtxObjectStore;

async fn avatar(ctx: AppCtx) -> Result<Vec<u8>, AppErr> {
    let bytes = ctx.object_stores()?.get(&Path::from("avatars/ada.png")).await?;
    Ok(bytes.to_vec())
}
```

依赖对象存储的 plugin 用 `require_capability::<ObjectStoreCapability>()` 排在本 plugin 之后。`ObjectStorePlugin::with_stores(stores)` 使用调用方构造的存储，不读 `object_store.s3.*`。

存储超时返回 `ObjectStoreError::TimedOut`，`is_unavailable()` 把超时与存储 5xx 归为暂不可用，`is_not_found()` 判定对象不存在。`ObjectStoreError` 实现 `CallFailure` 与到 `AppErr` 的转换：暂不可用 503 `object_store_unavailable`，对象不存在 404 `object_store_not_found`，其余 500 `object_store_error`，响应文本固定，存储原文只进日志。ready 时 plugin 对存储做一次有界的根目录列举，失败则启动回滚。

## Config

| key | default | contract |
| --- | --- | --- |
| `object_store.s3.bucket` | 无 | 必填，缺失或为空时 build 失败；集群内必须一致 |
| `object_store.s3.region` | `us-east-1` | 非空；集群内必须一致 |
| `object_store.s3.endpoint` | 空 | 空串走 AWS 官方端点；兼容存储写完整 URL；集群内必须一致 |
| `object_store.s3.access_key_id`、`object_store.s3.secret_access_key` | 空 | `SecretString`，Debug 与报错脱敏 |
| `object_store.s3.allow_http` | `false` | 允许 `http://` 端点，只用于本地测试存储 |
| `object_store.s3.virtual_hosted_style` | `false` | 使用 virtual-hosted 风格寻址 |
| `object_store.s3.timeout` | `10s` | `1s..=300s`；单次存储请求上限，含客户端重试 |

环境变量按 `KXED__OBJECT_STORE__S3__BUCKET` 这样的双下划线分层。

## 多进程

每个进程各自连接同一个存储，对象存在存储里，不在进程内。多进程部署里 `bucket`、`region` 与 `endpoint` 必须一致，由配置的集群一致性校验保证。需要全集群可读的上传、导出文件放在这里，不要写本机目录。

API 文档在本地用 `cargo doc --locked -p kxed-plugin-object-store --open` 生成。
