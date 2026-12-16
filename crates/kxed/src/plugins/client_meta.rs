#[cfg(feature = "client-meta-device")]
#[cfg_attr(docsrs, doc(cfg(feature = "client-meta-device")))]
pub use kxed_plugins::client_meta::{
    classify_traffic, classify_traffic_headers, AppCtxDevice, AppRuleSpec, BotRuleSpec,
    BrandGroupSpec, BrandModelSpec, BrandVersion, BrowserRuleSpec, ClientHints, DeviceConfig,
    DeviceDetector, DeviceError, DeviceInfo, DeviceKind, DeviceRuleSpec, DeviceTrafficClass,
    DeviceUpdateConfig, OsRuleSpec, RuleReloadSummary, RuleSnapshot, MAX_REGEX_PATTERN_BYTES,
    MAX_TOTAL_RULES,
};
#[cfg(feature = "client-meta-ip")]
#[cfg_attr(docsrs, doc(cfg(feature = "client-meta-ip")))]
pub use kxed_plugins::client_meta::{
    parse_edge_geo_headers, require_country, resolve_ip_info_with_edge_headers, AppCtxIp,
    EdgeGeoOrigin, IpConfig, IpDatabase, IpError, IpInfo, IpUpdateConfig, RequireCountry,
    RequireCountryService,
};
pub use kxed_plugins::client_meta::{
    ClientMetaCapability, ClientMetaConfig, ClientMetaPlugin, DEFAULT_CACHE_CAPACITY,
    DEFAULT_MAX_RULES_BYTES, DEFAULT_MAX_UA_BYTES, DEFAULT_UPDATE_INTERVAL, DEFAULT_UPDATE_TIMEOUT,
    MAX_CACHE_CAPACITY, MAX_MAX_UA_BYTES, MIN_MAX_RULES_BYTES, MIN_MAX_UA_BYTES,
};
