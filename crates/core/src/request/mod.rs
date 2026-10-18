mod client_ip;
mod context;
mod deadline;
mod forwarded;
mod guard;
mod identity;
mod identity_set;
mod navigation;
mod path;
mod pipeline;
mod tenant;

pub use client_ip::ClientIp;
pub use context::RequestContext;
pub use deadline::DeadlineSetCookie;
pub use forwarded::{
    forwarded_client, forwarded_client_through, source_prefix, MAX_FORWARDED_HEADER_BYTES,
};
pub(crate) use guard::{is_type_name, validate_guard_name};
pub use guard::{GuardName, GuardNameError, MAX_GUARD_NAME_BYTES, RESERVED_ACTOR_TYPES};
pub use identity::{
    decode_framework_payload, Identity, IdentityError, TaskIdentity, MAX_IDENTITY_METADATA_ENTRIES,
    MAX_IDENTITY_METADATA_KEY_BYTES, MAX_IDENTITY_METADATA_VALUE_BYTES,
};
pub use identity_set::{IdentitySet, IdentitySetError, MAX_REQUEST_GUARDS};
pub use navigation::{accepts_html, local_return_path, MAX_RETURN_PATH_BYTES};
pub use path::{canonical_path, is_path_rule, PathPrefixTable, MAX_PATH_RULE_BYTES};
pub(crate) use pipeline::HttpPipelineRegistry;
pub use pipeline::{HttpStage, PublicHttpGraphs, SealedHttpPipeline};
pub use tenant::{
    tenant_route, CurrentTenant, TenantId, TenantRoute, TenantRouteService, TenantSource,
    TENANT_MISMATCH, TENANT_REQUIRED,
};

#[cfg(test)]
mod tests;
