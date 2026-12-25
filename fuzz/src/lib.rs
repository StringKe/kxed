//! fuzz target 表。每个入口接收不可信字节，违反不变式时 panic；返回值表示输入是否走到了解码成功的路径，`tests/seeds.rs` 据此确认每个 target 至少有一个合法种子。
//! 只能经 crate 私有路径到达的解码入口在各 crate 的 `fuzz` feature 下（`fuzz_entry`），其余直接用公开 API。

pub mod auth;
pub mod edge;
pub mod id;
mod markup;
pub mod navigation;
pub mod sdui;
pub mod session;
pub mod text;
pub mod upload;
pub mod wire;

pub type Entry = fn(&[u8]) -> bool;

pub const TARGETS: &[(&str, Entry)] = &[
    ("app_err_wire", wire::app_err_wire),
    (
        "app_signed_token",
        kxed_core::crypto::fuzz_entry::signed_token,
    ),
    (
        "auth_jwt_claims",
        kxed_plugins::auth::fuzz_entry::jwt_claims,
    ),
    (
        "auth_stored_session",
        kxed_plugins::auth::fuzz_entry::stored_session,
    ),
    ("canonical_path", edge::canonical_path),
    ("channel_request", kxed::fuzz_entry::channel_request),
    (
        "config_credentials",
        kxed_core::credentials_fuzz_entry::credentials,
    ),
    ("config_values", text::config_values),
    ("dispatch_envelope", kxed::fuzz_entry::dispatch_envelope),
    ("event_frame", wire::event_frame),
    ("event_payload", wire::event_payload),
    ("fabric_frame", kxed_runtime::fabric::fuzz_entry::frame),
    ("fabric_gossip", kxed_runtime::fabric::fuzz_entry::gossip),
    (
        "fabric_gossip_values",
        kxed_runtime::fabric::fuzz_entry::gossip_values,
    ),
    (
        "fabric_handshake",
        kxed_runtime::fabric::fuzz_entry::handshake,
    ),
    ("fabric_hello", kxed_runtime::fabric::fuzz_entry::hello),
    ("fabric_record", kxed_runtime::fabric::fuzz_entry::record),
    (
        "fly_account_form",
        kxed_plugins::livecell::fuzz_entry::account_form,
    ),
    (
        "fly_import_csv",
        kxed_livecell::fly::resource::transfer::fuzz_entry::import_csv,
    ),
    ("fly_record_key", text::fly_record_key),
    ("fly_return_to", navigation::fly_return_to),
    (
        "fly_table_cursor",
        kxed_livecell::fly::seaorm::fuzz_entry::table_cursor,
    ),
    ("forwarded_chain", edge::forwarded_chain),
    ("forwarded_headers", edge::forwarded_headers),
    ("grpc_message_limit", edge::grpc_message_limit),
    ("http_headers", edge::http_headers),
    (
        "http_host",
        kxed_plugins::security::fuzz_entry::request_host,
    ),
    ("http_multipart", upload::http_multipart),
    ("http_page_query", text::http_page_query),
    ("http_route_dispatch", kxed::fuzz_entry::http_route_dispatch),
    ("i18n_locale", text::i18n_locale),
    ("id_codec", id::id_codec),
    ("livecell_client_message", wire::livecell_client_message),
    (
        "livecell_forward_wire",
        kxed_plugins::livecell::fuzz_entry::forward,
    ),
    (
        "livecell_relay_markup",
        kxed_plugins::livecell::fuzz_entry::relay_markup,
    ),
    (
        "livecell_upload_headers",
        kxed_plugins::livecell::fuzz_entry::upload_headers,
    ),
    ("livecell_upload_token", text::livecell_upload_token),
    ("local_return_path", navigation::local_return_path),
    ("maintenance_bypass", kxed::fuzz_entry::maintenance_bypass),
    ("node_stat", kxed::fuzz_entry::node_stat),
    (
        "object_image_variant",
        kxed_plugins::object_store::fuzz_entry::image_variant,
    ),
    (
        "object_range_header",
        kxed_plugins::object_store::fuzz_entry::range_header,
    ),
    ("presence_client_frame", wire::presence_client_frame),
    (
        "presence_peer_frame",
        kxed_runtime::presence::fuzz_entry::peer_frame,
    ),
    ("presence_topic_members", wire::presence_topic_members),
    (
        "resident_payload",
        kxed_runtime::resident::fuzz_entry::payload,
    ),
    ("resident_wire", wire::resident_wire),
    ("sdui_markdown", sdui::sdui_markdown),
    (
        "sdui_notification_payload",
        kxed_livecell::sdui::fuzz_entry::notification_payload,
    ),
    ("sdui_query_text", text::sdui_query_text),
    ("sdui_sanitize_html", sdui::sdui_sanitize_html),
    ("sdui_table_cursor", sdui::sdui_table_cursor),
    (
        "seaorm_keyset_cursor",
        kxed_plugins::seaorm::fuzz_entry::keyset_cursor,
    ),
    (
        "search_engine_reply",
        kxed_plugins::search::fuzz_entry::engine_reply,
    ),
    (
        "search_filter_literal",
        kxed_plugins::search::fuzz_entry::filter_literal,
    ),
    (
        "session_cookie_parse",
        kxed_plugins::session::fuzz_entry::parse,
    ),
    (
        "session_cookie_reissue",
        kxed_plugins::session::fuzz_entry::reissue,
    ),
    ("session_record", session::session_record),
    (
        "task_control_wire",
        kxed_runtime::task::fuzz_entry::control_wire,
    ),
    (
        "task_cron_and_ids",
        kxed_runtime::task::fuzz_entry::cron_and_ids,
    ),
    ("task_payload", kxed_runtime::task::fuzz_entry::payload),
    (
        "task_redis_cron",
        kxed_runtime::task::fuzz_entry::redis_cron,
    ),
    (
        "task_redis_meta",
        kxed_runtime::task::fuzz_entry::redis_meta,
    ),
    (
        "task_remote_request",
        kxed_runtime::task::fuzz_entry::remote_request,
    ),
    (
        "task_stored_record",
        kxed_runtime::task::fuzz_entry::stored_record,
    ),
    ("tcp_length_prefix", edge::tcp_length_prefix),
    ("totp_input", auth::totp_input),
    ("webhook_signature", kxed_core::crypto::fuzz_entry::webhook),
    ("ws_handshake_parse", kxed::fuzz_entry::ws_handshake_parse),
];

/// 全部 target 的合法样本，按 target 名分组写入初始语料。
pub fn seeds() -> Vec<(&'static str, Vec<u8>)> {
    let mut seeds = kxed_runtime::fabric::fuzz_entry::seeds();
    seeds.extend(kxed_runtime::task::fuzz_entry::seeds());
    seeds.extend(kxed_runtime::resident::fuzz_entry::seeds());
    seeds.extend(kxed_runtime::presence::fuzz_entry::seeds());
    seeds.extend(kxed_plugins::livecell::fuzz_entry::seeds());
    seeds.extend(kxed_livecell::fly::seaorm::fuzz_entry::seeds());
    seeds.extend(kxed_livecell::fly::resource::transfer::fuzz_entry::seeds());
    seeds.extend(kxed_livecell::sdui::fuzz_entry::seeds());
    seeds.extend(kxed_plugins::seaorm::fuzz_entry::seeds());
    seeds.extend(wire::seeds());
    seeds.extend(text::seeds());
    seeds.extend(upload::seeds());
    seeds.extend(edge::seeds());
    seeds.extend(session::seeds());
    seeds.extend(sdui::seeds());
    seeds.extend(auth::seeds());
    seeds.extend(navigation::seeds());
    seeds.extend(id::seeds());
    seeds.extend(
        [
            &br#"{"kind":"SendMessage","body":{"at":[1,2.5,null]},"topic":"room.7","ref":"12"}"#[..],
            &br#"{"kind":"Typing"}"#[..],
            &br#"{"type":"subscribe","topic":"room.7","ref":"3","payload":{"since":41},"resume":true}"#[..],
            &br#"{"type":"unsubscribe","topic":"room.7","ref":"4"}"#[..],
        ]
        .map(|seed| ("channel_request", seed.to_vec())),
    );
    seeds.extend(
        kxed_core::crypto::fuzz_entry::seeds()
            .into_iter()
            .map(|seed| ("app_signed_token", seed)),
    );
    seeds.extend(
        kxed_core::credentials_fuzz_entry::seeds()
            .into_iter()
            .map(|seed| ("config_credentials", seed)),
    );
    seeds.extend(
        kxed_core::crypto::fuzz_entry::webhook_seeds()
            .into_iter()
            .map(|seed| ("webhook_signature", seed)),
    );
    seeds.extend(
        kxed_plugins::session::fuzz_entry::parse_seeds()
            .into_iter()
            .map(|seed| ("session_cookie_parse", seed)),
    );
    seeds.extend(
        kxed_plugins::session::fuzz_entry::seeds()
            .into_iter()
            .map(|seed| ("session_cookie_reissue", seed)),
    );
    seeds.extend(
        kxed_plugins::object_store::fuzz_entry::seeds()
            .into_iter()
            .map(|seed| ("object_range_header", seed)),
    );
    seeds.extend(
        kxed_plugins::object_store::fuzz_entry::image_seeds()
            .into_iter()
            .map(|seed| ("object_image_variant", seed)),
    );
    seeds.extend(
        kxed_plugins::search::fuzz_entry::seeds()
            .into_iter()
            .map(|seed| ("search_filter_literal", seed)),
    );
    seeds.extend(
        kxed_plugins::search::fuzz_entry::engine_reply_seeds()
            .into_iter()
            .map(|seed| ("search_engine_reply", seed)),
    );
    seeds.extend(
        kxed_plugins::security::fuzz_entry::request_host_seeds()
            .into_iter()
            .map(|seed| ("http_host", seed)),
    );
    seeds
}
