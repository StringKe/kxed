use super::{
    HubListApps, InvalidHttp, InvalidMutation, InvalidPublic, InvalidRemote, InvalidStream,
    StubAuthenticator,
};
use crate::rpc::mcp::{McpPlugin, RestrictedMcpConfig};
use kxed_core::ConfigLoader;
use kxed_core::plugin::{Plugin, ProcessLocalProbe};
use std::time::Duration;

fn check(plugin: &McpPlugin) -> Result<(), String> {
    let config = ConfigLoader::new().load().expect("empty config");
    let probe = ProcessLocalProbe::new(config, Vec::new());
    plugin
        .check_config(&probe)
        .map_err(|error| error.to_string())
}

#[test]
fn accepts_valid_internal_local_query() {
    let plugin = McpPlugin::restricted(StubAuthenticator)
        .with_query::<HubListApps>("hub:mcp.read", "Hub::Action::\"AppsRead\"");
    assert!(check(&plugin).is_ok());
}

#[test]
fn rejects_duplicate_empty_and_wildcard_mappings() {
    let duplicate = McpPlugin::restricted(StubAuthenticator)
        .with_query::<HubListApps>("hub:mcp.read", "Hub::Action::\"AppsRead\"")
        .with_query::<HubListApps>("hub:mcp.read", "Hub::Action::\"AppsRead\"");
    assert!(check(&duplicate).unwrap_err().contains("duplicate"));

    let empty_scope = McpPlugin::restricted(StubAuthenticator)
        .with_query::<HubListApps>("   ", "Hub::Action::\"AppsRead\"");
    assert!(check(&empty_scope).unwrap_err().contains("product_scope"));

    let wildcard_scope = McpPlugin::restricted(StubAuthenticator)
        .with_query::<HubListApps>("*", "Hub::Action::\"AppsRead\"");
    assert!(
        check(&wildcard_scope)
            .unwrap_err()
            .contains("product_scope")
    );

    let empty_action =
        McpPlugin::restricted(StubAuthenticator).with_query::<HubListApps>("hub:mcp.read", "");
    assert!(check(&empty_action).unwrap_err().contains("cedar_action"));
}

#[test]
fn rejects_non_query_remote_stream_public_and_http_procedures() {
    let mutation = McpPlugin::restricted(StubAuthenticator)
        .with_query::<InvalidMutation>("hub:mcp.read", "Hub::Action::\"AppsRead\"");
    assert!(check(&mutation).unwrap_err().contains("query"));

    let remote = McpPlugin::restricted(StubAuthenticator)
        .with_query::<InvalidRemote>("hub:mcp.read", "Hub::Action::\"AppsRead\"");
    assert!(check(&remote).unwrap_err().contains("locally"));

    let stream = McpPlugin::restricted(StubAuthenticator)
        .with_query::<InvalidStream>("hub:mcp.read", "Hub::Action::\"AppsRead\"");
    assert!(check(&stream).unwrap_err().contains("streaming"));

    let public = McpPlugin::restricted(StubAuthenticator)
        .with_query::<InvalidPublic>("hub:mcp.read", "Hub::Action::\"AppsRead\"");
    assert!(check(&public).unwrap_err().contains("public"));

    let http = McpPlugin::restricted(StubAuthenticator)
        .with_query::<InvalidHttp>("hub:mcp.read", "Hub::Action::\"AppsRead\"");
    assert!(check(&http).unwrap_err().contains("HTTP/REST"));
}

#[test]
fn rejects_invalid_budgets_and_mode_mixing() {
    let zero_timeout = McpPlugin::restricted_with_config(
        StubAuthenticator,
        RestrictedMcpConfig::new().with_timeout(Duration::ZERO),
    );
    assert!(check(&zero_timeout).unwrap_err().contains("timeout"));

    let zero_bytes = McpPlugin::restricted(StubAuthenticator).with_max_response_bytes(0);
    assert!(
        check(&zero_bytes)
            .unwrap_err()
            .contains("max_response_bytes")
    );

    let flat_query =
        McpPlugin::new().with_query::<HubListApps>("hub:mcp.read", "Hub::Action::\"AppsRead\"");
    assert!(check(&flat_query).unwrap_err().contains("restricted mode"));

    let mixed_governance = McpPlugin::restricted(StubAuthenticator).with_governance_mode();
    assert!(
        check(&mixed_governance)
            .unwrap_err()
            .contains("cannot be combined")
    );
}
