//! Native Shell（[nsh.dev](https://nsh.dev)）全栈服务端集成薄门面插件。
//! 底层委托 [`crate::delivery`] 提供 `.nshpkg` OTA 清单/签名与吊销列表、原生 App 更新分发，并保留 `nsh-ssr` 与 Web 静态托管/dev 代理。
//! TSX RPC 客户端生成已统一收口至 `crate::rpc`（`./app rpc ts --target nsh`）。

mod config;
mod error;
mod events;
mod handle;
mod http;
mod model;
mod plugin;
mod routes;
#[cfg(feature = "nsh-ssr")]
mod ssr;
mod store;
#[cfg(test)]
mod tests;
mod trace;
mod web;

pub use crate::delivery::{
    DeliverySigningKey as NshSigningKey, sha256_hex, validate_app_id, validate_asset_file_name,
    validate_channel, verify_ed25519_signature,
};
pub use config::{DEFAULT_NSH_CHANNEL, DEFAULT_NSH_PREFIX, NshConfig, NshWebConfig};
pub use error::{NshError, NshTablesError};
pub use events::{NshEvent, NshEventEmitter, NshEventKind, NshEventListener};
pub use handle::{AppCtxNsh, NshHandle};
pub use model::{
    NewNshAppRelease, NewNshPackage, NshAppRelease, NshManifest, NshManifestNotesEntry,
    NshManifestPackage, NshPackageRecord, NshPatchAsset, NshPlatform, NshPlatformAsset,
    NshRevocationList, NshSignedManifest,
};
pub use plugin::{NshCapability, NshPlugin};
#[cfg(feature = "nsh-ssr")]
pub use ssr::{NshPage, NshSsr};
pub use store::{
    DEFAULT_NSH_APP_RELEASES_TABLE, DEFAULT_NSH_BLOBS_TABLE, DEFAULT_NSH_PACKAGES_TABLE,
    DEFAULT_NSH_REVOCATIONS_TABLE, MemoryNshStore, NshStore, NshStoreFuture, NshTables,
};
#[cfg(feature = "nsh-sql")]
#[cfg_attr(docsrs, doc(cfg(feature = "nsh-sql")))]
pub use store::{SqlNshStore, nsh_migrations, nsh_migrations_with_tables};
