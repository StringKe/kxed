#[cfg(feature = "security")]
mod access_log_client_ip;
mod addr_file;
mod after_response;
mod after_response_drain;
mod app_cron;
mod app_crypto;
mod app_logging;
mod app_slot;
#[cfg(all(
    feature = "auth",
    feature = "auth-session",
    feature = "session",
    feature = "testing"
))]
mod auth_outage;
#[cfg(feature = "auth")]
mod auth_outage_streams;
#[cfg(all(feature = "auth", feature = "session"))]
mod authz_public_procedures;
mod codec_rejection;
#[cfg(feature = "compression")]
mod compression_responses;
mod config_check;
mod config_repository;
mod config_section_derive;
mod config_strict;
mod context_access;
mod dispatch_deadline;
mod dispatch_instrument;
mod dispatch_local;
mod dispatch_reroute;
mod dispatch_wire;
mod dispatch_wire_golden;
mod drain_semantics;
mod ephemeral;
mod error_formatter;
mod error_report;
mod etag;
mod event_identity;
mod event_lifecycle_boundary;
mod event_on_default;
mod event_payload_boundary;
#[cfg(all(feature = "security", feature = "testing"))]
mod exposure_policy;
mod failure_log;
mod filter_outbound;
#[cfg(all(feature = "livecell-fly", feature = "session"))]
mod fly_accounts;
#[cfg(all(
    feature = "testing",
    feature = "livecell-fly",
    feature = "notify",
    feature = "seaorm-sqlite",
    feature = "seaorm-migration"
))]
mod fly_notifications;
#[cfg(feature = "http2")]
mod grpc_calls;
#[cfg(feature = "http2")]
mod grpc_codec;
#[cfg(all(feature = "http2", feature = "rpc-grpc"))]
mod grpc_procedures;
#[cfg(feature = "http2")]
mod grpc_streaming;
mod handler_setup_panic;
mod health_check;
#[cfg(all(feature = "http2", feature = "tls"))]
mod http2_protocol;
mod http_body_budget;
mod http_body_limit;
#[cfg(feature = "http-client")]
mod http_client_outbound;
mod http_drain_signal;
mod http_extract_rejections;
mod http_handler_deadline;
mod http_handler_panic;
mod http_io_deadlines;
mod http_latency;
mod http_lingering_close;
mod http_request_id;
mod http_response_classes;
mod http_retry_after;
mod http_shutdown_graceful;
#[cfg(feature = "livecell")]
mod i18n_owners;
#[cfg(unix)]
mod listener_backoff;
mod listener_rollback;
#[cfg(feature = "livecell-sdui")]
mod livecell;
#[cfg(feature = "livecell")]
mod livecell_body_limit;
#[cfg(feature = "livecell")]
mod livecell_expiry;
#[cfg(feature = "livecell")]
mod livecell_fanout;
#[cfg(feature = "livecell")]
mod livecell_forward;
#[cfg(feature = "livecell")]
mod livecell_forward_ws;
#[cfg(all(feature = "livecell", feature = "auth-session", feature = "session"))]
mod livecell_guards;
#[cfg(feature = "livecell")]
mod livecell_large_response;
#[cfg(all(feature = "livecell-sdui", feature = "auth"))]
mod livecell_notify;
#[cfg(feature = "livecell")]
mod livecell_publish;
#[cfg(feature = "livecell")]
mod livecell_routes;
#[cfg(feature = "livecell")]
mod livecell_sessions;
#[cfg(feature = "livecell")]
mod livecell_socket_detach;
#[cfg(feature = "livecell")]
mod livecell_socket_probe;
#[cfg(feature = "livecell")]
mod livecell_socket_rejection;
#[cfg(feature = "livecell")]
mod livecell_upload;
mod log_redaction;
mod logging_init;
mod logging_layer;
mod long_response_quota;
#[cfg(feature = "testing")]
mod maintenance;
mod map_reduce_panic;
#[cfg(all(feature = "rpc-mcp", feature = "testing"))]
mod mcp_procedures;
mod method_route_layer;
mod metrics_catalog;
#[cfg(feature = "testing")]
mod metrics_upkeep;
mod multi_site;
#[cfg(all(feature = "templates", feature = "i18n"))]
mod multi_site_i18n_templates;
#[cfg(feature = "multipart")]
mod multipart_uploads;
#[cfg(all(
    feature = "notify",
    feature = "seaorm-sqlite",
    feature = "seaorm-migration",
    feature = "testing"
))]
mod notify_push;
#[cfg(all(feature = "multipart", feature = "object-store"))]
mod object_store_uploads;
mod official_plugins;
#[cfg(all(feature = "openapi", feature = "testing"))]
mod openapi_routes;
mod operations_isolation;
#[cfg(feature = "otel")]
mod otel_export;
#[cfg(all(feature = "auth", feature = "security", feature = "session"))]
mod plugin_metrics;
mod plugin_registry;
#[cfg(feature = "auth")]
mod policy;
mod presence_crash;
mod presence_plugin;
mod presence_queries;
mod presence_rebind;
#[cfg(feature = "auth")]
mod procedure_idempotency;
mod procedure_metrics;
#[cfg(feature = "auth")]
mod procedure_token_task;
#[cfg(all(feature = "cache", feature = "session"))]
mod process_topology;
mod protocol_error_levels;
mod protocol_plugin_state;
mod readiness_reasons;
mod residents_config_table;
#[cfg(feature = "auth")]
mod route_group_access;
#[cfg(feature = "auth")]
mod rpc_ws;
mod runtime_surface;
#[cfg(all(feature = "security", feature = "session"))]
mod security_cors_csrf;
#[cfg(feature = "security")]
mod security_hosts;
mod seo_geo;
#[cfg(all(feature = "session", feature = "seaorm-sqlite"))]
mod session_database;
#[cfg(all(feature = "auth-session", feature = "session"))]
mod session_handler_deadline;
mod sse;
#[cfg(feature = "auth")]
mod sse_revalidation;
mod startup_log;
#[cfg(feature = "testing")]
mod stat_remote;
#[cfg(feature = "static-files")]
mod static_files_mounts;
#[cfg(feature = "static-files")]
mod static_files_multi_spa;
#[cfg(feature = "static-files")]
mod static_files_spa;
mod subscribe_topic;
// `livecell` 与 `livecell_fanout::support` 共用同一份裸 HTTP/WS harness。
#[allow(dead_code)]
mod support;
mod task_health_boundary;
mod task_middleware;
mod task_plugin;
mod task_shutdown;
mod task_storage_distribution;
mod task_submit;
mod task_wire_golden;
mod tcp_framer_panic;
mod tcp_lingering_close;
mod tcp_procedures;
#[cfg(all(feature = "auth", feature = "seaorm-sqlite"))]
mod tenant_scope;
#[cfg(all(feature = "livecell-fly-seaorm", feature = "seaorm-sqlite"))]
mod tenant_scope_fly;
#[cfg(feature = "testing")]
mod testing_harness;
#[cfg(any(feature = "tls", feature = "tls-ring"))]
mod tls_http;
#[cfg(feature = "tls")]
mod tls_key_exchange;
#[cfg(any(feature = "tls", feature = "tls-ring"))]
mod tls_support;
#[cfg(any(feature = "tls", feature = "tls-ring"))]
mod tls_tcp;
mod topic_members;
mod transport_begin_drain;
mod transport_frozen_peer;
mod transport_limits;
mod transport_read_timeouts;
mod udp_procedures;
mod undispatched_command;
mod validate;
#[cfg(all(feature = "cache", feature = "testing"))]
mod webhook_replay;
mod wire_omitted_input;
#[cfg(all(feature = "seaorm-sqlite", feature = "testing"))]
mod within_memory_business_database;
#[cfg(feature = "security")]
mod ws_client_ip;
mod ws_oversize;
#[cfg(feature = "auth")]
mod ws_revalidation;
