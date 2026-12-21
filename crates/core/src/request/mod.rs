mod client_ip;
mod context;
mod csrf;
mod deferred;
mod error_page;
mod forwarded;
mod guard;
mod identity;
mod identity_set;
mod navigation;
mod origin;
mod origins;
mod path;
mod peer_addr;
mod pipeline;
mod raw_uri;
mod scheme;
mod tenant;
mod timezone;

pub use client_ip::ClientIp;
pub use context::RequestContext;
pub use csrf::{
    accepts, accepts_with_scheme, accepts_with_trusted_host, is_listed, is_safe, is_same_origin,
    is_same_origin_with_scheme, is_same_origin_with_trusted_host,
};
pub(crate) use deferred::{AfterRefusal, MAX_AFTER_RESPONSE};
pub use error_page::{
    append_vary_accept, is_replaceable_error, prefers_html, replace_with_html_error, ErrorPageMeta,
};
pub use forwarded::{
    forwarded_client, forwarded_client_through, resolve_forwarded_client, source_prefix,
    MAX_FORWARDED_HEADER_BYTES,
};
pub(crate) use guard::validate_guard_name;
pub use guard::{GuardName, GuardNameError, MAX_GUARD_NAME_BYTES, RESERVED_ACTOR_TYPES};
pub use identity::{
    decode_framework_payload, Identity, IdentityError, TaskIdentity, MAX_IDENTITY_METADATA_ENTRIES,
    MAX_IDENTITY_METADATA_KEY_BYTES, MAX_IDENTITY_METADATA_VALUE_BYTES,
};
pub use identity_set::{IdentitySet, IdentitySetError, MAX_REQUEST_GUARDS};
pub use kxed_utils::head::{
    escape_json_ld_raw, serialize_json_ld, ArticleJsonLd, HeadAlternate, HeadPreload, OpenGraph,
    PageHead, SoftwareJsonLd, TwitterCard,
};
pub use navigation::{accepts_html, accepts_markdown, local_return_path, MAX_RETURN_PATH_BYTES};
pub use origin::{parse_authority, RequestOrigin, TrustedForwardedHost};
pub use origins::AllowedOrigins;
pub use path::{
    canonical_path, decode_non_ascii_path, is_path_rule, matches_path_prefix, PathPrefixTable,
    MAX_PATH_RULE_BYTES,
};
pub use peer_addr::PeerAddr;
pub(crate) use pipeline::HttpPipelineRegistry;
pub use pipeline::{HttpStage, PublicHttpGraphs, SealedHttpPipeline};
pub use raw_uri::RawRequestUri;
pub use scheme::RequestScheme;
pub use tenant::{
    tenant_route, CurrentTenant, TenantId, TenantRoute, TenantRouteService, TenantSource,
    TENANT_MISMATCH, TENANT_REQUIRED,
};
pub use timezone::{
    RequestTimezone, TimezoneError, TimezoneOrigin, ALT_TIMEZONE_HEADER, DEFAULT_TIMEZONE,
    TIMEZONE_HEADER,
};

#[cfg(test)]
mod tests;
