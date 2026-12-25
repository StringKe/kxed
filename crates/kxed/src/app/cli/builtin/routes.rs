use super::{
    Builtin, BuiltinOutcome, config_error, load, optional, ready, separate_ws, short_type_name,
};
use crate::app::App;
use crate::server::RuntimeConfig;
use futures_util::future::BoxFuture;
use kxed_core::command::{
    ArgKind, Cell, CommandTier, JSON_OPTION, Output, ParsedArgs, RouteInfo, RouteKind, Table,
    usage_error,
};
use kxed_core::http::Method;
use kxed_core::{AppErr, ProcessCapabilities, RESERVED_HTTP_PATHS};

pub(super) const ROUTES: Builtin = Builtin {
    path: &["routes"],
    about: "List the HTTP and WebSocket routes with the listener each one is on",
    args: &[optional(
        "path",
        ArgKind::Value,
        "Only list routes whose path starts with this prefix, and the mounts that may serve it",
        "PREFIX",
    )],
    optional_values: &[],
    tier: CommandTier::Offline,
    run,
};

/// `GET /stat`、`GET, POST, DELETE /drain/tasks` 与 `POST /drain/tasks/resume` 只挂在分离的 management 监听上，不在保留路径表里。
const STAT_PATH: &str = "/stat";
const DRAIN_TASKS_PATH: &str = "/drain/tasks";
const DRAIN_TASKS_RESUME_PATH: &str = "/drain/tasks/resume";

struct Row {
    info: RouteInfo,
    source: String,
    listener: &'static str,
    host: Option<String>,
}

fn run(app: App, args: ParsedArgs) -> BoxFuture<'static, Result<BuiltinOutcome, AppErr>> {
    ready(routes(&app, &args).map(BuiltinOutcome::ok))
}

/// `--json` 是 `{items, unlisted_plugins, unexpanded_mounts}`：只按类型声明、没有实例的 plugin（`App::plugins_with` 构造的）给不出路由，mount 行下的路由也不展开；两者各自列出，文本模式在表后各写一行 note，核对暴露面时不会把这张表当成全集。
pub(super) fn routes(app: &App, args: &ParsedArgs) -> Result<Output, AppErr> {
    let prefix: Option<String> = args
        .value("path")
        .map_err(|error| usage_error(error.to_string()))?;
    let repository = load(app)?;
    let parts = RuntimeConfig::from_repository(repository.clone())
        .map_err(config_error)?
        .into_parts();
    let public = parts
        .fabric
        .capabilities
        .contains(ProcessCapabilities::PUBLIC_CONNECTIONS);
    let separate_ws = separate_ws(app, &repository, parts.server.websocket, public).is_some();
    let ws_listener = if separate_ws { "ws" } else { "http" };
    let management = app.management_addr.or(parts.server.management).is_some();
    let listener_of = |kind: RouteKind| match kind {
        RouteKind::Ws => ws_listener,
        RouteKind::Management => "management",
        _ => "http",
    };
    let host_routes = if public {
        app.router
            .check_host_routes(&repository)
            .map_err(config_error)?
    } else {
        Vec::new()
    };
    let has_hosts = host_routes.iter().any(|(_, infos)| !infos.is_empty());
    let mut rows: Vec<Row> = if public {
        app.router
            .route_table()
            .iter()
            .map(|info| Row {
                listener: listener_of(info.kind),
                info: info.clone(),
                source: "app".to_owned(),
                host: None,
            })
            .collect()
    } else {
        Vec::new()
    };
    for (host, infos) in host_routes {
        for info in infos {
            rows.push(Row {
                listener: listener_of(info.kind),
                info,
                source: "app".to_owned(),
                host: Some(host.clone()),
            });
        }
    }
    if public {
        rows.extend(parts.server.serve.static_mounts.iter().map(|mount| Row {
            info: RouteInfo::mount(mount.route.clone()),
            source: "kxed".to_owned(),
            listener: "http",
            host: None,
        }));
        for info in kxed_runtime::procedure::route_table(
            &repository,
            app.api_version,
            app.serves_plugin_procedures(),
        )
        .map_err(config_error)?
        {
            rows.push(Row {
                listener: listener_of(info.kind),
                info,
                source: "procedure".to_owned(),
                host: None,
            });
        }
    }
    let mut instances = Vec::new();
    for (plugin, routes) in app.plugins.routes(&repository) {
        instances.push(plugin);
        let source = short_type_name(plugin.name()).to_owned();
        for info in routes.map_err(config_error)? {
            if info.kind == RouteKind::Management {
                if !management {
                    continue;
                }
            } else if !public {
                continue;
            }
            rows.push(Row {
                listener: listener_of(info.kind),
                info,
                source: source.clone(),
                host: None,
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
        rows.push(Row {
            info: RouteInfo::http(
                [Method::GET, Method::POST, Method::DELETE],
                DRAIN_TASKS_PATH,
            ),
            source: "kxed".to_owned(),
            listener: "management",
            host: None,
        });
        rows.push(Row {
            info: RouteInfo::http([Method::POST], DRAIN_TASKS_RESUME_PATH),
            source: "kxed".to_owned(),
            listener: "management",
            host: None,
        });
    }
    if let Some(prefix) = prefix.as_deref() {
        rows.retain(|row| serves(&row.info, prefix));
    }
    rows.sort_by(|left, right| {
        (
            &left.info.path,
            &left.host,
            left.listener,
            &left.source,
            &left.info.name,
        )
            .cmp(&(
                &right.info.path,
                &right.host,
                right.listener,
                &right.source,
                &right.info.name,
            ))
    });
    let mut mounts: Vec<String> = rows
        .iter()
        .filter(|row| row.info.kind == RouteKind::Mount)
        .map(|row| match &row.host {
            Some(host) => format!("{host}{}", row.info.path),
            None => row.info.path.clone(),
        })
        .collect();
    mounts.dedup();
    let long_lived_routes: Vec<serde_json::Value> = rows
        .iter()
        .filter(|row| row.info.long_lived)
        .map(|row| {
            serde_json::json!({
                "path": row.info.path,
                "kind": kind_name(row.info.kind),
                "listener": row.listener,
                "source": row.source,
            })
        })
        .collect();
    let empty_msg = match prefix.as_deref() {
        Some(p) if !p.is_empty() && !p.starts_with('/') && p != "*" => {
            format!("No routes match prefix {p:?}; route paths start with '/' (try --path /{p}).")
        }
        Some(p) => format!("No routes match prefix {p:?}."),
        None => "No routes.".to_owned(),
    };
    let mut table = if has_hosts {
        Table::new([
            "method", "path", "name", "kind", "source", "listener", "host",
        ])
        .empty(empty_msg)
    } else {
        Table::new(["method", "path", "name", "kind", "source", "listener"]).empty(empty_msg)
    };
    for row in rows {
        if has_hosts {
            table.push([
                Cell::List(methods(&row.info.methods)),
                Cell::from(row.info.path),
                Cell::opt(row.info.name),
                Cell::from(kind_name(row.info.kind)),
                Cell::from(row.source),
                Cell::from(row.listener),
                Cell::opt(row.host),
            ]);
        } else {
            table.push([
                Cell::List(methods(&row.info.methods)),
                Cell::from(row.info.path),
                Cell::opt(row.info.name),
                Cell::from(kind_name(row.info.kind)),
                Cell::from(row.source),
                Cell::from(row.listener),
            ]);
        }
    }
    let mut unlisted: Vec<&str> = app
        .declared_plugins
        .iter()
        .filter(|declared| !instances.contains(&declared.id))
        .map(|declared| short_type_name(declared.id.name()))
        .collect();
    unlisted.sort_unstable();
    if args.has_flag(JSON_OPTION) {
        return Ok(Output::Value(serde_json::json!({
            "items": table.to_json(),
            "long_lived_routes": long_lived_routes,
            "unlisted_plugins": unlisted,
            "unexpanded_mounts": mounts,
        })));
    }
    if !unlisted.is_empty() {
        table = table.note(format!(
            "routes registered by {} are not listed: App::plugins_with builds these plugins at startup, so their routes exist only in a running process",
            unlisted.join(", ")
        ));
    }
    if !mounts.is_empty() {
        table = table.note(format!(
            "routes under the mount rows ({}) are not listed: a mount is an HTTP router or a static directory, and * is a route graph from map_http, merge_http, fallback or App::http_router; routes registered with Router::group and gRPC services passed as kxed::grpc::GrpcRoutes are listed one by one",
            mounts.join(", ")
        ));
    }
    Ok(table.into())
}

/// mount 行只有前缀：它在 `prefix` 之下，或 `prefix` 落在它之下（其下的路由没有展开，可能正是要找的那条）时都保留；`*` 可能含任何路径。
/// gRPC 行同理，`/<package.Service>/*` 含这个 service 的全部方法。
fn serves(info: &RouteInfo, prefix: &str) -> bool {
    info.path.starts_with(prefix)
        || (info.kind == RouteKind::Mount
            && (info.path == "*" || prefix.starts_with(info.path.as_str())))
        || (info.kind == RouteKind::Grpc && prefix.starts_with(info.path.trim_end_matches('*')))
}

fn kxed_row(path: &str, listener: &'static str) -> Row {
    Row {
        info: RouteInfo::http([Method::GET], path),
        source: "kxed".to_owned(),
        listener,
        host: None,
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
        RouteKind::Http | RouteKind::Management => "http",
        RouteKind::Ws => "ws",
        RouteKind::Mount => "mount",
        RouteKind::Grpc => "grpc",
        _ => "other",
    }
}
