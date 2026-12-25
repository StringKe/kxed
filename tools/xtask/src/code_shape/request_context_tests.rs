use super::request_context::failures;
use std::path::Path;

#[test]
fn rejects_manual_request_context_assembly_in_production_code() {
    let lines = [
        "pub fn bridge(state: AppState, principal: PrincipalUid) {",
        "    let req = RequestContext::new(\"ws\", state);",
        "    let _ = req.set_principal(principal);",
        "}",
    ];
    let found = failures(Path::new("crates/kxed/src/protocol/ws/runtime.rs"), &lines);
    assert_eq!(found.len(), 1);
    assert!(found[0].contains("crates/kxed/src/protocol/ws/runtime.rs:3:"));
}

#[test]
fn rejects_with_deadline_and_set_identities_in_production_code() {
    let lines = [
        "fn spawn_after(state: AppState, ids: IdentitySet, deadline: Instant) {",
        "    let req = RequestContext::with_deadline(\"after\", state, deadline);",
        "    let _ = req.set_identities(ids);",
        "}",
    ];
    let found = failures(
        Path::new("crates/core/src/handler/context/after_response.rs"),
        &lines,
    );
    assert_eq!(found.len(), 1);
    assert!(found[0].contains("after_response.rs:3:"));
}

#[test]
fn allows_fork_and_for_background_without_manual_constructor() {
    let lines = [
        "pub fn bridge(parent: &RequestContext, state: AppState) -> RequestContext {",
        "    parent.fork_detached(state, None)",
        "}",
    ];
    assert!(failures(Path::new("crates/kxed/src/protocol/ws/runtime.rs"), &lines).is_empty());
}

#[test]
fn allows_auth_middleware_setting_principal_without_constructor() {
    let lines = [
        "pub fn resolve(context: &RequestContext, uid: PrincipalUid) {",
        "    let _ = context.set_principal(uid);",
        "}",
    ];
    assert!(
        failures(
            Path::new("crates/plugins/src/auth/layer/resolve.rs"),
            &lines
        )
        .is_empty()
    );
}

#[test]
fn ignores_inline_cfg_test_blocks_and_test_files() {
    let lines = [
        "pub fn prod() {}",
        "#[cfg(test)]",
        "mod tests {",
        "    fn t() {",
        "        let req = RequestContext::new(\"t\", AppState::default());",
        "        req.set_principal(uid).unwrap();",
        "    }",
        "}",
    ];
    assert!(failures(Path::new("crates/plugins/src/demo/mod.rs"), &lines).is_empty());
    assert!(failures(Path::new("crates/plugins/src/demo/mod_tests.rs"), &lines).is_empty());
}

#[test]
fn allows_core_request_owner_and_registered_ingress_bridges() {
    let lines = [
        "fn f() {",
        "    let req = RequestContext::new(\"x\", state);",
        "    req.set_principal(uid).unwrap();",
        "}",
    ];
    assert!(failures(Path::new("crates/core/src/request/context.rs"), &lines).is_empty());
    assert!(
        failures(
            Path::new("crates/plugins/src/livecell/procedures/mod.rs"),
            &lines
        )
        .is_empty()
    );
}
