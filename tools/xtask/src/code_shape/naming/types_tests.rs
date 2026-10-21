use super::types::{config_failures, failures};

fn check(source: &str) -> Vec<String> {
    let lines: Vec<&str> = source.lines().collect();
    failures("crates/x/src/lib.rs", &lines)
}

#[test]
fn domain_suffixes_and_the_listed_exceptions_pass() {
    let source = "pub struct HttpClientError;\npub struct AppErr;\npub struct RequestContext;\npub type DispatchFuture = ();\npub enum AssetSource {}\npub enum TaskOrigin {}\npub trait TenantSource {}\npub struct MountCtx;\npub struct ChannelParams;\npub(crate) struct HandlerFut;\n#[derive(Clone)]\npub struct SyncSettings;\n/// pub struct OutboundErr;\n";
    assert_eq!(check(source), Vec::<String>::new());
}

#[test]
fn abbreviated_and_misused_suffixes_fail() {
    let source = "pub struct OutboundErr;\npub type DispatchFut = ();\npub struct CommandDecl;\npub struct ExportParams;\npub struct LivecellStats;\npub struct EventContext;\npub enum EngineKind {}\npub enum ErrorSource {}\n#[derive(Debug, Deserialize)]\npub struct ObjectStoreSettings;\n";
    assert_eq!(
        check(source),
        [
            "crates/x/src/lib.rs:1: `OutboundErr` ends with `Err`; this kind of public type ends with `Error`",
            "crates/x/src/lib.rs:2: `DispatchFut` ends with `Fut`; this kind of public type ends with `Future`",
            "crates/x/src/lib.rs:3: `CommandDecl` ends with `Decl`; this kind of public type ends with `Registration`",
            "crates/x/src/lib.rs:4: `ExportParams` ends with `Params`; this kind of public type ends with `Options`",
            "crates/x/src/lib.rs:5: `LivecellStats` ends with `Stats`; this kind of public type ends with `MetricsSnapshot`",
            "crates/x/src/lib.rs:6: `EventContext` ends with `Context`; this kind of public type ends with `Ctx`",
            "crates/x/src/lib.rs:7: `EngineKind` has no domain prefix; facade re-exports are flat, write `<Domain>EngineKind`",
            "crates/x/src/lib.rs:8: enum `ErrorSource` ends with `Source`, which names a trait that provides a value; an enum telling where a value came from ends with `Origin`",
            "crates/x/src/lib.rs:10: `ObjectStoreSettings` derives Deserialize; a deserialized config section ends with `Config`, `Settings` is the validated runtime form",
        ]
    );
}

#[test]
fn bare_mode_and_policy_need_the_object_they_choose_for() {
    let source = "pub enum Mode {}\npub struct Policy;\npub enum ThemeMode {}\npub struct RetryPolicy;\npub trait Policy<R> {}\n";
    assert_eq!(
        check(source),
        [
            "crates/x/src/lib.rs:1: `Mode` has no domain prefix; facade re-exports are flat, write `<Domain>Mode`",
            "crates/x/src/lib.rs:2: `Policy` has no domain prefix; facade re-exports are flat, write `<Domain>Policy`",
        ]
    );
}

#[test]
fn public_error_types_end_with_error() {
    let source = [
        "#[derive(Clone, Copy, Debug, thiserror::Error)]",
        "#[error(\"quota is invalid\")]",
        "pub struct InvalidQuota;",
        "#[derive(Debug, Error)]",
        "pub enum PaymentRejection {}",
        "pub struct LocalPushRefused;",
        "impl std::error::Error for LocalPushRefused {}",
        "pub enum TaskFailure<E> {}",
        "impl<E> std::error::Error for TaskFailure<E> {}",
        "#[derive(Debug, thiserror::Error)]",
        "pub enum CodecError {}",
        "pub struct Outcome;",
        "impl fmt::Display for Outcome {}",
        "pub struct SchemaSource;",
        "pub struct InvoiceSource;",
        "pub struct SharedRecordSource(Arc<dyn ErasedRecordSource>);",
    ];
    assert_eq!(
        failures("crates/x/src/lib.rs", &source),
        [
            "crates/x/src/lib.rs:3: struct `InvalidQuota` implements std::error::Error; name public error types `<Domain>Error`",
            "crates/x/src/lib.rs:5: enum `PaymentRejection` implements std::error::Error; name public error types `<Domain>Error`",
            "crates/x/src/lib.rs:6: struct `LocalPushRefused` implements std::error::Error; name public error types `<Domain>Error`",
            "crates/x/src/lib.rs:15: struct `InvoiceSource` ends with `Source`, which names a trait that provides a value; an enum telling where a value came from ends with `Origin`",
        ]
    );
}

#[test]
fn config_sections_end_with_config() {
    let source = [
        "#[derive(Debug, Deserialize, ConfigSection)]",
        "#[config(namespace = \"search\")]",
        "pub struct SearchConfig {}",
        "#[derive(",
        "    Deserialize,",
        "    ConfigSection,",
        ")]",
        "struct LivecellSection {}",
        "impl ConfigSection for Billing {}",
        "impl kxed::ConfigSection for BillingConfig {}",
        "/// impl ConfigSection for Example {}",
        "#[cfg(test)]",
        "mod tests {",
        "    impl ConfigSection for Owned {}",
        "}",
    ];
    assert_eq!(
        config_failures("examples/x/src/main.rs", &source),
        [
            "examples/x/src/main.rs:8: `LivecellSection` is a ConfigSection; name config sections `<Domain>Config`",
            "examples/x/src/main.rs:9: `Billing` is a ConfigSection; name config sections `<Domain>Config`",
        ]
    );
}
