//! Native Shell（[nsh.dev](https://nsh.dev)）全栈服务端集成插件。
//! 提供 `.nshpkg` OTA 清单/签名与吊销列表、原生 App 更新分发、Web 静态托管/dev 代理及 TSX RPC 客户端生成。

mod config;
mod crypto;
mod error;
mod handle;
mod http;
mod model;
mod plugin;
mod rpc;
#[cfg(feature = "nsh-ssr")]
mod ssr;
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
#[cfg(feature = "nsh-ssr")]
pub use ssr::{NshPage, NshSsr};
#[cfg(feature = "nsh-sql")]
#[cfg_attr(docsrs, doc(cfg(feature = "nsh-sql")))]
pub use store::{nsh_migrations, nsh_migrations_with_tables, SqlNshStore};
pub use store::{
    MemoryNshStore, NshStore, NshStoreFuture, NshTables, DEFAULT_NSH_APP_RELEASES_TABLE,
    DEFAULT_NSH_BLOBS_TABLE, DEFAULT_NSH_PACKAGES_TABLE, DEFAULT_NSH_REVOCATIONS_TABLE,
};
