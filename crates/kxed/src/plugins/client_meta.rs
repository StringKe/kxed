#[cfg(feature = "client-meta-device")]
pub use kxed_plugins::client_meta::{
    AppCtxDevice, AppRuleSpec, BotRuleSpec, BrandGroupSpec, BrandModelSpec, BrandVersion,
    BrowserRuleSpec, ClientHints, DeviceConfig, DeviceDetector, DeviceError, DeviceInfo,
    DeviceKind, DeviceRuleSpec, DeviceTrafficClass, DeviceUpdateConfig, MAX_REGEX_PATTERN_BYTES,
    MAX_TOTAL_RULES, OsRuleSpec, RuleReloadSummary, RuleSnapshot, classify_traffic,
    classify_traffic_headers,
};
#[cfg(feature = "client-meta-ip")]
pub use kxed_plugins::client_meta::{
    AppCtxIp, EdgeGeoOrigin, IpConfig, IpDatabase, IpError, IpInfo, IpUpdateConfig, RequireCountry,
    RequireCountryService, parse_edge_geo_headers, require_country,
    resolve_ip_info_with_edge_headers,
};
pub use kxed_plugins::client_meta::{
    ClientMetaCapability, ClientMetaConfig, ClientMetaPlugin, DEFAULT_CACHE_CAPACITY,
    DEFAULT_MAX_RULES_BYTES, DEFAULT_MAX_UA_BYTES, DEFAULT_UPDATE_INTERVAL, DEFAULT_UPDATE_TIMEOUT,
    MAX_CACHE_CAPACITY, MAX_MAX_UA_BYTES, MIN_MAX_RULES_BYTES, MIN_MAX_UA_BYTES,
};
