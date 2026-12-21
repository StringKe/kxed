use super::{config_error, load, ready, separate_ws, short_type_name, Builtin, BuiltinOutcome};
use crate::app::App;
use crate::assembly::DefaultAssembly;
use crate::server::metrics::build_info::{
    kxed_revision, resolve_app_revision, KXED_VERSION, PANIC_STRATEGY, UNKNOWN_VERSION,
};
use crate::server::{ListenerBinds, RuntimeConfig};
use futures_util::future::BoxFuture;
use kxed_core::command::{Cell, CommandTier, ParsedArgs, Record};
use kxed_core::{AppErr, ProcessCapabilities};

pub(super) const ABOUT: Builtin = Builtin {
    path: &["about"],
    about: "Show version, build info, features, plugins and listen addresses",
    args: &[],
    optional_values: &[],
    tier: CommandTier::Offline,
    run,
};

fn run(app: App, _: ParsedArgs) -> BoxFuture<'static, Result<BuiltinOutcome, AppErr>> {
    ready(about(&app).map(BuiltinOutcome::ok))
}

pub(super) fn about(app: &App) -> Result<Record, AppErr> {
    let repository = load(app)?;
    let sources = repository.sources();
    let config_files: Vec<String> = sources
        .files
        .iter()
        .map(|file| file.display().to_string())
        .collect();
    let environment = repository.environment().to_owned();
    let parts = RuntimeConfig::from_repository(repository.clone())
        .map_err(config_error)?
        .into_parts();
    let mut plugins = DefaultAssembly::registered_ids(app.plugins.ids());
    plugins.extend(app.declared_plugins.iter().map(|declared| declared.id));
    let plugins: Vec<String> = plugins
        .into_iter()
        .map(|id| short_type_name(id.name()).to_owned())
        .collect();
    let task_storage = if app.task_store.is_some() {
        "custom".to_owned()
    } else if DefaultAssembly::opens_task_storage(&parts.task_storage) {
        parts.task_storage.scheme().to_owned()
    } else {
        "not opened".to_owned()
    };
    let capabilities: Vec<String> = parts
        .fabric
        .capabilities
        .iter_names()
        .map(|(name, _)| name.to_ascii_lowercase())
        .collect();
    let address = |addr: Option<std::net::SocketAddr>| Cell::opt(addr.map(|addr| addr.to_string()));
    let public = parts
        .fabric
        .capabilities
        .contains(ProcessCapabilities::PUBLIC_CONNECTIONS);
    let topology = if parts.fabric.starts_clustered() {
        "多实例"
    } else {
        "单实例"
    };
    let discovery_mode = parts.fabric.discovery_mode.as_str();
    let membership_backend = parts.fabric.membership_backend.as_str();
    let fabric_seeds = parts.fabric.seeds.len();
    let mesh_bind = {
        #[cfg(feature = "mesh")]
        {
            repository
                .config::<kxed_plugins::mesh::MeshConfig>()
                .ok()
                .filter(|cfg| {
                    cfg.enabled
                        && (parts.server.role != kxed_core::ProcessRole::Worker
                            || cfg.listen_in_worker)
                })
                .and_then(|cfg| cfg.parsed_bind().ok().flatten())
        }
        #[cfg(not(feature = "mesh"))]
        {
            None::<std::net::SocketAddr>
        }
    };
    Ok(Record::new()
        .field(
            "app_version",
            app.version.as_deref().unwrap_or(UNKNOWN_VERSION),
        )
        .field("kxed_version", KXED_VERSION)
        .field("kxed_revision", kxed_revision())
        .field("revision", resolve_app_revision(app.revision.as_deref()))
        .field("build_generation", crate::app::build_generation())
        .field("panic", PANIC_STRATEGY)
        .field("environment", environment)
        .field("config_files", config_files)
        .field("features", compiled_features())
        .field("plugins", plugins)
        .field("task_storage", task_storage)
        .field("capabilities", capabilities)
        .field(
            "http",
            app.http_addr.unwrap_or(parts.server.http).to_string(),
        )
        .field(
            "ws",
            address(separate_ws(
                app,
                &repository,
                parts.server.websocket,
                public,
            )),
        )
        .field(
            "management",
            address(app.management_addr.or(parts.server.management)),
        )
        .field("mesh", address(mesh_bind))
        .field(
            "tcp",
            listeners(
                app.tcp.entries.iter().map(|entry| entry.name.as_str()),
                &parts.server.tcp,
            ),
        )
        .field(
            "udp",
            listeners(
                app.udp.entries.iter().map(|entry| entry.name.as_str()),
                &parts.server.udp,
            ),
        )
        .field("fabric_cluster_id", parts.fabric.cluster_id)
        .field("fabric_topology", topology)
        .field("fabric_discovery_mode", discovery_mode)
        .field("fabric_membership_backend", membership_backend)
        .field("fabric_seeds", fabric_seeds))
}

fn listeners<'a>(names: impl Iterator<Item = &'a str>, binds: &ListenerBinds) -> Vec<String> {
    names
        .map(|name| {
            let addr = binds.named.get(name).unwrap_or(&binds.default);
            format!("{name}={addr}")
        })
        .collect()
}

pub(super) fn compiled_features() -> Vec<String> {
    FEATURES
        .iter()
        .filter(|(_, enabled)| *enabled)
        .map(|(name, _)| (*name).to_owned())
        .collect()
}

macro_rules! features {
    ($($name:tt),* $(,)?) => {
        /// `Cargo.toml` 里拼错或删掉的名字由 `unexpected_cfgs` 报出。
        const FEATURES: &[(&str, bool)] = &[$(($name, cfg!(feature = $name))),*];
    };
}

features!(
    "testing",
    "tls",
    "tls-acme",
    "tls-acme-route53",
    "tls-ring",
    "http2",
    "grpc",
    "compression",
    "static-files",
    "multipart",
    "otel",
    "task-sql",
    "task-sqlite",
    "task-postgres",
    "task-mysql",
    "task-redis",
    "task-redis-tls",
    "auth",
    "auth-oauth",
    "auth-oauth-provider",
    "auth-otp",
    "auth-passkey",
    "auth-sync",
    "auth-redis",
    "auth-session",
    "auth-sql",
    "auth-sqlite",
    "auth-postgres",
    "auth-mysql",
    "aws-sigv4",
    "aws-sigv4a",
    "batch-ingest",
    "batch-ingest-redis",
    "cache",
    "cache-http",
    "cache-redis",
    "cache-sql",
    "client-meta",
    "client-meta-ip",
    "client-meta-device",
    "client-meta-update",
    "delivery",
    "delivery-sql",
    "consensus",
    "debug-bar",
    "cloudfront",
    "dns",
    "dns-verify",
    "domain-events",
    "domain-events-sql",
    "domain-events-mesh",
    "http-client",
    "i18n",
    "i18n-db",
    "identity",
    "identity-sql",
    "identity-sqlite",
    "identity-postgres",
    "identity-mysql",
    "inspect",
    "ledger",
    "ledger-sql",
    "cluster-backends",
    "view",
    "livecell",
    "livecell-sdui",
    "livecell-fly",
    "livecell-fly-seaorm",
    "livecell-object-store",
    "mail",
    "mail-imap",
    "mail-pop3",
    "mesh",
    "notify",
    "notify-fcm",
    "notify-webpush",
    "nsh",
    "nsh-sql",
    "nsh-ssr",
    "object-store",
    "object-store-tus",
    "openapi",
    "outbox",
    "outbox-sql",
    "procedure-client",
    "reliable-push",
    "reliable-push-redis",
    "reliable-push-sql",
    "rollups",
    "redis",
    "rpc-grpc",
    "rpc-java",
    "rpc-jsonrpc",
    "rpc-mcp",
    "rpc-php",
    "rpc-ts",
    "redis-tls",
    "redis-tls-ring",
    "redis-sentinel",
    "redis-replicas",
    "redis-unix-sockets",
    "security",
    "security-redis",
    "session",
    "session-lease",
    "session-redis",
    "session-sql",
    "settings",
    "settings-fly",
    "spreadsheet",
    "spreadsheet-xlsx",
    "state-machine",
    "state-machine-redis",
    "state-machine-sql",
    "seaorm-postgres",
    "seaorm-mysql",
    "seaorm-sqlite",
    "seaorm-migration",
    "seaorm-object-store",
    "seaorm-decimal",
    "seaorm-time",
    "analytics",
    "analytics-clickhouse",
    "analytics-lake",
    "search",
    "search-elasticsearch",
    "search-opensearch",
    "search-meilisearch",
    "search-typesense",
    "site-mount",
    "templates",
    "templates-autoreload",
    "vite",
    "web-ssr",
    "webhook",
    "webhook-http",
    "webhook-sql",
    "utils-crypto",
    "utils-draw",
);

#[cfg(test)]
mod tests {
    use super::{about, FEATURES};
    use crate::app::App;
    use kxed_core::ConfigLoader;
    use std::collections::BTreeSet;

    #[test]
    fn about_registers_every_new_facade_feature_without_duplicates() {
        let mut seen = BTreeSet::new();
        for (name, _) in FEATURES {
            assert!(seen.insert(*name), "duplicate feature `{name}` in FEATURES");
        }
        for expected in [
            "rollups",
            "spreadsheet",
            "spreadsheet-xlsx",
            "mail",
            "rpc-jsonrpc",
            "client-meta",
            "client-meta-ip",
            "client-meta-device",
            "client-meta-update",
            "batch-ingest",
            "batch-ingest-redis",
            "utils-crypto",
            "utils-draw",
        ] {
            assert!(seen.contains(expected), "missing feature `{expected}`");
        }
    }

    #[test]
    fn about_reports_fabric_topology_discovery_mode_and_membership_backend() {
        let single = App::new().config(ConfigLoader::testing());
        let json = about(&single).unwrap().to_json();
        assert_eq!(json["fabric_topology"], "单实例");
        assert_eq!(json["fabric_discovery_mode"], "none");
        assert_eq!(json["fabric_membership_backend"], "chitchat");

        let clustered = App::new().config(
            ConfigLoader::testing()
                .with_override("fabric.discovery.mode", "multicast")
                .unwrap()
                .with_override("fabric.membership.backend", "static")
                .unwrap()
                .with_override("fabric.placement.expected_nodes", 2)
                .unwrap(),
        );
        let json = about(&clustered).unwrap().to_json();
        assert_eq!(json["fabric_topology"], "多实例");
        assert_eq!(json["fabric_discovery_mode"], "multicast");
        assert_eq!(json["fabric_membership_backend"], "static");
    }
}
