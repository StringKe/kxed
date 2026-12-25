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
    ErrorPageMeta, append_vary_accept, is_replaceable_error, prefers_html, replace_with_html_error,
};
pub use forwarded::{
    MAX_FORWARDED_HEADER_BYTES, forwarded_client, forwarded_client_through,
    resolve_forwarded_client, source_prefix,
};
pub(crate) use guard::validate_guard_name;
pub use guard::{GuardName, GuardNameError, MAX_GUARD_NAME_BYTES, RESERVED_ACTOR_TYPES};
pub use identity::{
    Identity, IdentityError, MAX_IDENTITY_METADATA_ENTRIES, MAX_IDENTITY_METADATA_KEY_BYTES,
    MAX_IDENTITY_METADATA_VALUE_BYTES, TaskIdentity, decode_framework_payload,
};
pub use identity_set::{IdentitySet, IdentitySetError, MAX_REQUEST_GUARDS};
pub use kxed_utils::head::{
    ArticleJsonLd, HeadAlternate, HeadPreload, OpenGraph, PageHead, SoftwareJsonLd, TwitterCard,
    escape_json_ld_raw, serialize_json_ld,
};
pub use navigation::{MAX_RETURN_PATH_BYTES, accepts_html, accepts_markdown, local_return_path};
pub use origin::{RequestOrigin, TrustedForwardedHost, parse_authority};
pub use origins::AllowedOrigins;
pub use path::{
    MAX_PATH_RULE_BYTES, PathPrefixTable, canonical_path, decode_non_ascii_path, is_path_rule,
    matches_path_prefix,
};
pub use peer_addr::PeerAddr;
pub(crate) use pipeline::HttpPipelineRegistry;
pub use pipeline::{HttpStage, PublicHttpGraphs, SealedHttpPipeline};
pub use raw_uri::RawRequestUri;
pub use scheme::RequestScheme;
pub use tenant::{
    CurrentTenant, TENANT_MISMATCH, TENANT_REQUIRED, TenantId, TenantRoute, TenantRouteService,
    TenantSource, tenant_route,
};
pub use timezone::{
    ALT_TIMEZONE_HEADER, DEFAULT_TIMEZONE, RequestTimezone, TIMEZONE_HEADER, TimezoneError,
    TimezoneOrigin,
};

#[cfg(test)]
mod tests;
