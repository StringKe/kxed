//! `kxed-client-core`：面向 `kxed-tauri` 与 `kxed-webview` 的统一客户端公共核。
//! 提供全平台安全凭据、混合放置 `RpcRouter` 桥接、`SnapshotPlugin` 离线快照、256 帧背压流控、A/B 槽 + CAS 热更新状态机与子应用安全容器。

pub mod calls;
pub mod credentials;
pub mod host;
pub mod login;
pub mod ota;
pub mod page;
pub mod snapshot;
pub mod stream;
pub mod subapp;
pub mod subapp_bridge;

pub use calls::{Calls, WINDOW};
pub use credentials::{Keychain, SecureCredentialSpi};
pub use host::{ClientHost, ClientOptions, Source};
pub use ota::{
    AppliedRevocations, AssetEntry, AssetManifest, BundleManifest, CasPool, OriginCacheClearer,
    OriginCachePolicy, OtaConfig, OtaError, OtaManager, OtaState, OtaStatus, PackManifest,
    PatchAsset, PlatformAsset, RevocationList, RuntimeUpdateProjection, SignedRevocations, Slot,
    UpdateOutcome,
};
pub use page::{PageSessions, PAGE_COOKIE};
pub use snapshot::{Session, SnapshotPlugin, AUTHORIZATION_GUARD_NOT_REGISTERED};
pub use stream::{rejection, LAG_LIMIT};
pub use subapp::{
    HostConfirmation, PackAcl, SubAppBridgeScript, SubAppCallOutcome, SubAppMetadata, SubAppRouter,
};
