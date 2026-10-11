use super::{config_error, load, optional, ready, short_type_name, Builtin, BuiltinOutcome};
use crate::app::App;
use crate::runtime::RuntimeConfig;
use axum::http::Method;
use futures_util::future::BoxFuture;
use kxed_core::command::{
    usage_error, ArgKind, Cell, CommandTier, ParsedArgs, RouteInfo, RouteKind, Table,
};
use kxed_core::{AppErr, ProcessCapabilities, RESERVED_HTTP_PATHS};

pub(super) const ROUTES: Builtin = Builtin {
    path: &["routes"],
    about: "List the HTTP and WebSocket routes of the app, its plugins and kxed, with the listener each one is on",
    args: &[optional(
        "path",
        ArgKind::Value,
        "Only list routes whose path starts with this prefix",
        "PREFIX",
    )],
    optional_values: &[],
    tier: CommandTier::Offline,
    run,
};

/// `GET /stat` 只挂在分离的 management 监听上，不在保留路径表里。
const STAT_PATH: &str = "/stat";

struct Row {
    info: RouteInfo,
    source: String,
    listener: &'static str,
}

fn run(app: App, args: ParsedArgs) -> BoxFuture<'static, Result<BuiltinOutcome, AppErr>> {
    ready(routes(&app, &args).map(BuiltinOutcome::ok))
}

fn routes(app: &App, args: &ParsedArgs) -> Result<Table, AppErr> {
    let prefix: Option<String> = args
        .value("path")
        .map_err(|error| usage_error(error.to_string()))?;
    let repository = load(app)?;
    let parts = RuntimeConfig::from_repository(repository.clone())
        .map_err(config_error)?
        .into_parts();
    let separate_ws = app.ws_addr.or(parts.server.websocket).is_some() && !app.router.ws.is_empty();
    let ws_listener = if separate_ws { "ws" } else { "http" };
    let management = app.management_addr.or(parts.server.management).is_some();
    let public = parts
        .fabric
        .capabilities
        .contains(ProcessCapabilities::PUBLIC_CONNECTIONS);
    let listener_of = |kind: RouteKind| match kind {
        RouteKind::Ws => ws_listener,
        RouteKind::Http | RouteKind::Mount => "http",
    };
    let mut rows: Vec<Row> = app
        .router
        .route_table()
        .iter()
        .map(|info| Row {
            listener: listener_of(info.kind),
            info: info.clone(),
            source: "app".to_owned(),
        })
        .collect();
    rows.extend(parts.server.serve.static_mounts.iter().map(|mount| Row {
        info: RouteInfo::mount(mount.route.clone()),
        source: "kxed".to_owned(),
        listener: "http",
    }));
    for (plugin, routes) in app.plugins.routes(&repository) {
        let source = short_type_name(plugin.name()).to_owned();
        for info in routes.map_err(config_error)? {
            rows.push(Row {
                listener: listener_of(info.kind),
                info,
                source: source.clone(),
            });
        }
    }
    // management 分离且开着公开连接时探针只在 management 上；公开连接关闭时 HTTP 端口本身就是运维面，两边都有。
    let probe_listeners: &[&'static str] = match (management, public) {
        (true, true) => &["management"],
        (true, false) => &["http", "management"],
        (false, _) => &["http"],
    };
    for path in RESERVED_HTTP_PATHS {
        for listener in probe_listeners {
            rows.push(kxed_row(path, listener));
        }
    }
    if management {
        rows.push(kxed_row(STAT_PATH, "management"));
    }
    if let Some(prefix) = prefix.as_deref() {
        rows.retain(|row| row.info.path == "*" || row.info.path.starts_with(prefix));
    }
    rows.sort_by(|left, right| left.info.path.cmp(&right.info.path));
    let mut table =
        Table::new(["method", "path", "kind", "source", "listener"]).empty("No routes.");
    for row in rows {
        table.push([
            Cell::List(methods(&row.info.methods)),
            Cell::from(row.info.path),
            Cell::from(kind_name(row.info.kind)),
            Cell::from(row.source),
            Cell::from(row.listener),
        ]);
    }
    Ok(table)
}

fn kxed_row(path: &str, listener: &'static str) -> Row {
    Row {
        info: RouteInfo::http([Method::GET], path),
        source: "kxed".to_owned(),
        listener,
    }
}

fn methods(methods: &[Method]) -> Vec<String> {
    if methods.is_empty() {
        return vec!["*".to_owned()];
    }
    methods.iter().map(ToString::to_string).collect()
}

fn kind_name(kind: RouteKind) -> &'static str {
    match kind {
        RouteKind::Http => "http",
        RouteKind::Ws => "ws",
        RouteKind::Mount => "mount",
    }
}
