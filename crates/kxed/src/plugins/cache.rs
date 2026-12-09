#[cfg(feature = "cache-sql")]
#[cfg_attr(docsrs, doc(cfg(feature = "cache-sql")))]
pub use kxed_plugins::cache::{cache_migrations, SqlCacheStore};
#[cfg(feature = "cache-http")]
#[cfg_attr(docsrs, doc(cfg(feature = "cache-http")))]
pub use kxed_plugins::cache::{
    idempotency, response_cache, IdempotencyConfig, IdempotencyFingerprinter, IdempotencyKey,
    IdempotencyLayer, IdempotencyService, ResponseCache, ResponseCacheConfig, ResponseCacheLayer,
    ResponseCacheQueryMode, ResponseCacheService, DEFAULT_IDEMPOTENCY_TTL, DEFAULT_IN_FLIGHT_TTL,
    DEFAULT_MAX_BODY_BYTES, DEFAULT_MAX_IDEMPOTENCY_REQUEST_BYTES,
    DEFAULT_MAX_IDEMPOTENCY_RESPONSE_BYTES, DEFAULT_RESPONSE_CACHE_TTL,
    IDEMPOTENCY_OPERATION_ID_HEADER,
};
pub use kxed_plugins::cache::{
    AppCtxCache, Cache, CacheBackendKind, CacheCapability, CacheConfig, CacheError, CacheKey,
    CacheLocality, CacheLock, CacheLockRenewal, CachePlugin, CacheRedisConfig, CacheScope,
    CacheUsage, CacheValue, CooldownDeduper, SortedSet, TaggedCache, MAX_KEY_BYTES, MAX_TTL,
    TAG_GENERATION_TTL, WEBHOOK_PROCESSING_TTL,
};
