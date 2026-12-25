use super::redact::{Leaf, REDACTED, cell, flatten, is_under, key_path as path};
use super::{Builtin, BuiltinOutcome, CONFIG_CHECK, config_error, flag, load, optional, ready};
use crate::app::App;
use crate::app::cli::exit::CONFIG as EX_CONFIG;
use futures_util::future::BoxFuture;
use kxed_core::AppErr;
use kxed_core::command::{ArgKind, Cell, CommandTier, Output, ParsedArgs, Table, usage_error};
use serde_json::Value;

pub(super) const CHECK: Builtin = Builtin {
    path: &CONFIG_CHECK,
    about: "Check the configuration that serve uses without binding ports or connecting to services; exits 0 on PASS and 78 on FAIL",
    args: &[],
    optional_values: &[],
    tier: CommandTier::Offline,
    run: run_check,
};

pub(super) const SHOW: Builtin = Builtin {
    path: &["config", "show"],
    about: "List the effective configuration values; secrets show as <redacted> and credentials inside values are removed",
    args: &[
        optional(
            "namespace",
            ArgKind::Positional,
            "Only list this namespace or key prefix",
            "NAMESPACE",
        ),
        flag(
            "all",
            "Also list keys that are not configured and only have defaults",
        ),
    ],
    optional_values: &[],
    tier: CommandTier::Offline,
    run: run_show,
};

/// 未认领的 namespace 没有 schema，判断不了哪些键是 secret，只列键名。
const UNCLAIMED: &str = "<unclaimed>";

fn run_check(app: App, args: ParsedArgs) -> BoxFuture<'static, Result<BuiltinOutcome, AppErr>> {
    ready(check(&app, &args))
}

fn check(app: &App, args: &ParsedArgs) -> Result<BuiltinOutcome, AppErr> {
    // `config.strict = false` 下只告警不报错的项经线程内 subscriber 写到 stderr；它不读环境变量，日志变量写错时照样能用。
    // tracing 把线程内 subscriber 也算作「已安装」，日志变量的判定因此要先于它求值，再并进报告。
    let logging_error = app.logging_error();
    let warnings = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::WARN)
        .with_writer(std::io::stderr)
        .finish();
    let mut report = tracing::subscriber::with_default(warnings, || app.check_config());
    report.push_unique(logging_error);
    let code = if report.is_ok() { 0 } else { EX_CONFIG };
    let output = if args.has_flag("json") {
        Output::value(&report)?
    } else {
        Output::text(report.to_string().trim_end())
    };
    Ok(BuiltinOutcome::with_code(output, code))
}

fn run_show(app: App, args: ParsedArgs) -> BoxFuture<'static, Result<BuiltinOutcome, AppErr>> {
    ready(show(&app, &args).map(BuiltinOutcome::ok))
}

fn show(app: &App, args: &ParsedArgs) -> Result<Table, AppErr> {
    let only: Option<String> = args
        .value("namespace")
        .map_err(|error| usage_error(error.to_string()))?;
    let all = args.has_flag("all");
    let repository = load(app)?;
    // `get` 会把读过的路径记成已认领，未认领清单要在读取之前取。
    let unclaimed = repository.unclaimed_namespaces();
    let sources = repository.sources();
    let readers = app.command_readers();
    let checks = kxed_core::section_checks();
    let namespaces: Vec<&str> = checks.iter().map(|check| check.namespace).collect();
    // 参数可以是 namespace，也可以是它下面的键前缀或它上面的一段。
    let related = |namespace: &str| {
        only.as_deref()
            .is_none_or(|only| is_under(namespace, only) || is_under(only, namespace))
    };
    let selected = |leaf: &Leaf, namespace: &str| {
        only.as_deref()
            .is_none_or(|only| is_under(&path(namespace, leaf), only))
    };
    if let Some(only) = only.as_deref() {
        let known = namespaces
            .iter()
            .copied()
            .chain(unclaimed.iter().map(String::as_str));
        if !known.clone().any(&related) {
            let known: Vec<&str> = known.collect();
            return Err(usage_error(format!(
                "no configuration namespace matches {only}; namespaces: {}",
                known.join(", ")
            )));
        }
    }
    let overrides = builder_overrides(app);
    let mut noted: Vec<(&'static str, &'static str)> = Vec::new();
    let mut table = Table::new(["key", "value"]).empty("No configured values.");
    for check in checks.iter().filter(|check| related(check.namespace)) {
        let mut configured = if repository.contains(check.namespace).map_err(config_error)? {
            Some(
                repository
                    .get::<Value>(check.namespace)
                    .map_err(config_error)?,
            )
        } else {
            None
        };
        for (key, _, override_value) in &overrides {
            if let Some(relative) = key
                .strip_prefix(check.namespace)
                .and_then(|rest| rest.strip_prefix('.'))
            {
                let target = configured.get_or_insert_with(|| Value::Object(Default::default()));
                insert_path(target, relative, override_value.clone());
            }
        }
        let value = match configured {
            Some(value) if all => check.effective_value(&repository, value),
            Some(value) => value,
            None if all && check.is_read_by(&readers) => check.effective_defaults(&repository),
            None => continue,
        };
        // 嵌套 section 的键由它自己那一轮按自己的 secret_keys 输出，父 section 这里不重复也不泄露。
        let nested = |leaf: &Leaf| {
            let path = path(check.namespace, leaf);
            namespaces.iter().any(|other| {
                *other != check.namespace
                    && is_under(other, check.namespace)
                    && is_under(&path, other)
            })
        };
        for leaf in flatten(check.namespace, &value) {
            if !nested(&leaf) && selected(&leaf, check.namespace) {
                let full_path = path(check.namespace, &leaf);
                if let Some((key, setter, _)) =
                    overrides.iter().find(|(key, _, _)| *key == full_path)
                {
                    noted.push((*key, *setter));
                }
                // 写进加密配置文件的值不论键名都按 secret 处理，那是运维表明它保密的方式。
                let value = if sources.is_credential(&full_path) {
                    Cell::from(REDACTED)
                } else {
                    cell(&leaf, check.secret_keys)
                };
                table.push([Cell::from(leaf.key.clone()), value]);
            }
        }
    }
    for namespace in unclaimed
        .iter()
        .filter(|namespace| related(namespace.as_str()))
    {
        let value = repository.get::<Value>(namespace).map_err(config_error)?;
        for leaf in flatten(namespace, &value) {
            if selected(&leaf, namespace) {
                table.push([Cell::from(leaf.key), Cell::from(UNCLAIMED)]);
            }
        }
    }
    if !noted.is_empty() {
        let summary = noted
            .iter()
            .map(|(key, setter)| format!("{key} ({setter})"))
            .collect::<Vec<_>>()
            .join(", ");
        table = table.note(format!("overridden by App builder: {summary}"));
    }
    Ok(table)
}

fn builder_overrides(app: &App) -> Vec<(&'static str, &'static str, Value)> {
    let mut overrides = Vec::new();
    if let Some(addr) = app.http_addr {
        overrides.push((
            "server.http.bind",
            "App::http_bind",
            Value::String(addr.to_string()),
        ));
    }
    if let Some(addr) = app.ws_addr {
        overrides.push((
            "server.websocket.bind",
            "App::ws_bind",
            Value::String(addr.to_string()),
        ));
    }
    if let Some(addr) = app.management_addr {
        overrides.push((
            "server.management.bind",
            "App::management_bind",
            Value::String(addr.to_string()),
        ));
    }
    if let Some(concurrency) = app.task_concurrency {
        overrides.push((
            "tasks.concurrency",
            "App::task_concurrency",
            Value::from(concurrency),
        ));
    }
    if let Some(timeout) = app.udp_idle_timeout {
        overrides.push((
            "server.udp.idle_timeout",
            "App::udp_idle_timeout",
            Value::String(kxed_duration::format_duration(timeout).to_string()),
        ));
    }
    overrides
}

fn insert_path(target: &mut Value, relative_path: &str, value: Value) {
    let mut current = target;
    let mut segments = relative_path.split('.').peekable();
    while let Some(segment) = segments.next() {
        if !current.is_object() {
            *current = Value::Object(Default::default());
        }
        let map = current.as_object_mut().expect("object");
        if segments.peek().is_none() {
            map.insert(segment.to_owned(), value);
            return;
        }
        current = map
            .entry(segment.to_owned())
            .or_insert_with(|| Value::Object(Default::default()));
    }
}
