//! 统一请求画像插件：集成离线 IP 地理/ASN 查询（`client-meta-ip`）与 User-Agent / Client Hints 设备识别（`client-meta-device`），
//! 并通过共享远程热更新引擎（`client-meta-update`）对 MMDB 与设备规则快照提供原子热替换。

mod config;
#[cfg(feature = "client-meta-device")]
pub(crate) mod device;
#[cfg(feature = "client-meta-ip")]
pub(crate) mod ip;
mod plugin;
#[cfg(feature = "client-meta-update")]
mod updater;

pub use config::{
    ClientMetaConfig, DEFAULT_CACHE_CAPACITY, DEFAULT_MAX_RULES_BYTES, DEFAULT_MAX_UA_BYTES,
    DEFAULT_UPDATE_INTERVAL, DEFAULT_UPDATE_TIMEOUT, MAX_CACHE_CAPACITY, MAX_MAX_UA_BYTES,
    MIN_MAX_RULES_BYTES, MIN_MAX_UA_BYTES,
};
#[cfg(feature = "client-meta-device")]
#[cfg_attr(docsrs, doc(cfg(feature = "client-meta-device")))]
pub use config::{DeviceConfig, DeviceUpdateConfig};
#[cfg(feature = "client-meta-ip")]
#[cfg_attr(docsrs, doc(cfg(feature = "client-meta-ip")))]
pub use config::{IpConfig, IpUpdateConfig};

#[cfg(feature = "client-meta-device")]
#[cfg_attr(docsrs, doc(cfg(feature = "client-meta-device")))]
pub use device::{
    classify_traffic, classify_traffic_headers, AppCtxDevice, AppRuleSpec, BotRuleSpec,
    BrandGroupSpec, BrandModelSpec, BrandVersion, BrowserRuleSpec, ClientHints, DeviceDetector,
    DeviceError, DeviceInfo, DeviceKind, DeviceRuleSpec, DeviceTrafficClass, OsRuleSpec,
    RuleReloadSummary, RuleSnapshot, MAX_REGEX_PATTERN_BYTES, MAX_TOTAL_RULES,
};
#[cfg(feature = "client-meta-ip")]
#[cfg_attr(docsrs, doc(cfg(feature = "client-meta-ip")))]
pub use ip::{
    parse_edge_geo_headers, require_country, resolve_ip_info_with_edge_headers, AppCtxIp,
    EdgeGeoOrigin, IpDatabase, IpError, IpInfo, RequireCountry, RequireCountryService,
};
pub use plugin::{ClientMetaCapability, ClientMetaPlugin};

#[cfg(doctest)]
mod readme_examples {}
