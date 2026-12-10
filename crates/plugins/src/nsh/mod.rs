//! Native Shell（[nsh.dev](https://nsh.dev)）全栈服务端集成插件。
//! 提供四大能力：
//! 1. `.nshpkg` 签名包托管与 OTA 更新清单（`latest.json` + Ed25519 分离签名 `latest.json.sig` + 多语言发行说明 `notes.<locale>.md` + 吊销列表 `revocations.json`）；
//! 2. 原生 App 整包更新分发（多平台归档、商店外链与 zstd 差分补丁）；
//! 3. NSH Web 静态托管（`nsh package --target web`，含 `.wasm` MIME、长缓存、SPA 回退）与本地 `nsh dev` 代理；
//! 4. NSH TSX（QuickJS `fetch` + `nsh` `signal`）类型安全 RPC 客户端代码生成。

mod config;
mod crypto;
mod error;
mod handle;
mod http;
mod model;
mod plugin;
mod rpc;
mod store;
#[cfg(test)]
mod tests;
mod web;

pub use config::{NshConfig, NshWebConfig, DEFAULT_NSH_CHANNEL, DEFAULT_NSH_PREFIX};
pub use crypto::{
    sha256_hex, validate_app_id, validate_asset_file_name, validate_channel,
    verify_ed25519_signature, NshSigningKey,
};
pub use error::{NshError, NshTablesError};
pub use handle::{AppCtxNsh, NshHandle};
pub use model::{
    NewNshAppRelease, NewNshPackage, NshAppRelease, NshManifest, NshManifestNotesEntry,
    NshManifestPackage, NshPackageRecord, NshPatchAsset, NshPlatform, NshPlatformAsset,
    NshRevocationList, NshSignedManifest,
};
pub use plugin::{NshCapability, NshPlugin};
pub use rpc::{generate_nsh_rpc_client, NshRpcClientOptions, NSH_RPC_RUNTIME_TS};
pub use store::{
    MemoryNshStore, NshStore, NshStoreFuture, NshTables, DEFAULT_NSH_APP_RELEASES_TABLE,
    DEFAULT_NSH_BLOBS_TABLE, DEFAULT_NSH_PACKAGES_TABLE, DEFAULT_NSH_REVOCATIONS_TABLE,
};
#[cfg(feature = "nsh-sql")]
#[cfg_attr(docsrs, doc(cfg(feature = "nsh-sql")))]
pub use store::{nsh_migrations, nsh_migrations_with_tables, SqlNshStore};
