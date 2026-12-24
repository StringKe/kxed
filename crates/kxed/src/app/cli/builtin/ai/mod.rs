//! 面向编码 AI 代理的内建离线命令：`ai describe` 导出编译期契约与配置预检，`ai create` 生成或安全更新受管 `AGENTS.md`，`ai docs show` 按任务或类型检索同版文档，`ai page plan` 输出 Fly 页面选型与计划模板。

mod diagnostics;
mod docs;
mod managed;
mod plan;
mod rules;

use super::{about, flag, optional, ready, routes, Builtin, BuiltinOutcome};
use crate::app::App;
use futures_util::future::BoxFuture;
use kxed_core::command::{
    usage_error, ArgKind, CommandTier, Output, ParsedArgs, Record, JSON_OPTION,
};
use kxed_core::AppErr;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;

pub(super) const DESCRIBE: Builtin = Builtin {
    path: &["ai", "describe"],
    about: "Describe every declared contract, route, task, event, resident and config status for AI coding agents",
    args: &[],
    optional_values: &[],
    tier: CommandTier::Offline,
    run: run_describe,
};

pub(super) const CREATE: Builtin = Builtin {
    path: &["ai", "create"],
    about: "Create, update managed block, or check an AGENTS.md tailored to the features and plugins enabled in this binary",
    args: &[
        optional(
            "out",
            ArgKind::Value,
            "Destination path (default AGENTS.md)",
            "PATH",
        ),
        flag(
            "stdout",
            "Print the generated AGENTS.md to stdout instead of writing a file",
        ),
        flag(
            "check",
            "Verify that the destination file's managed section matches the generated content and exit 1 on drift",
        ),
        flag(
            "force",
            "Overwrite an existing file that has no kxed managed section markers",
        ),
    ],
    optional_values: &[],
    tier: CommandTier::Offline,
    run: run_create,
};

pub(super) const DOCS_SHOW: Builtin = Builtin {
    path: &["ai", "docs", "show"],
    about: "Search version-matched kxed/Fly docs, patterns and anti-patterns by task or Rust type",
    args: &[
        optional(
            "query",
            ArgKind::Value,
            "Task phrase or Rust type/method to search (omit to list all topics)",
            "TEXT",
        ),
        optional(
            "topic",
            ArgKind::Value,
            "Exact topic slug (e.g. page-selection, form-fields, form-reactivity, readonly-detail, relations-tabs, actions-delivery)",
            "SLUG",
        ),
    ],
    optional_values: &[],
    tier: CommandTier::Offline,
    run: run_docs_show,
};

pub(super) const PAGE_PLAN: Builtin = Builtin {
    path: &["ai", "page", "plan"],
    about: "Generate a Fly page selection rationale and 6-part page plan template for this binary version",
    args: &[
        optional(
            "kind",
            ArgKind::Value,
            "Page kind: resource, form, detail, action, page, or dashboard (default resource)",
            "KIND",
        ),
        optional(
            "goal",
            ArgKind::Value,
            "One-sentence business goal (who acts on what, sees what, and decides what)",
            "TEXT",
        ),
        optional(
            "resource",
            ArgKind::Value,
            "Target resource or page name (e.g. MemberResource)",
            "NAME",
        ),
    ],
    optional_values: &[],
    tier: CommandTier::Offline,
    run: run_page_plan,
};

fn run_describe(app: App, args: ParsedArgs) -> BoxFuture<'static, Result<BuiltinOutcome, AppErr>> {
    ready(describe(&app, &args).map(BuiltinOutcome::ok))
}

fn run_create(app: App, args: ParsedArgs) -> BoxFuture<'static, Result<BuiltinOutcome, AppErr>> {
    ready(create(&app, &args).map(BuiltinOutcome::ok))
}

fn run_docs_show(
    _app: App,
    args: ParsedArgs,
) -> BoxFuture<'static, Result<BuiltinOutcome, AppErr>> {
    ready(docs::show(&args).map(BuiltinOutcome::ok))
}

fn run_page_plan(
    _app: App,
    args: ParsedArgs,
) -> BoxFuture<'static, Result<BuiltinOutcome, AppErr>> {
    ready(plan::plan(&args).map(BuiltinOutcome::ok))
}

fn describe(app: &App, args: &ParsedArgs) -> Result<Output, AppErr> {
    let about_record = about::about(app)?;
    let mut json_flag = ParsedArgs::new();
    json_flag.set_flag(JSON_OPTION);
    let routes_out = match routes::routes(app, &json_flag)? {
        Output::Value(value) => value,
        _ => Value::Null,
    };
    let procedures = collect_procedures();
    let tasks = collect_tasks();
    let events = collect_events();
    let residents = collect_residents();
    let dispatches = collect_dispatches();
    let check = app.check_config();
    let diagnostics = diagnostics::collect(app, &procedures, &events, &residents);

    if args.has_flag(JSON_OPTION) {
        return Ok(Output::Value(json!({
            "about": about_record.to_json(),
            "routes": routes_out,
            "procedures": procedures,
            "tasks": tasks,
            "events": events,
            "residents": residents,
            "dispatches": dispatches,
            "diagnostics": diagnostics,
            "config_check": serde_json::to_value(&check).unwrap_or(Value::Null),
        })));
    }

    let route_count = routes_out
        .get("items")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    let mut record = Record::new()
        .field("config_status", if check.is_ok() { "PASS" } else { "FAIL" })
        .field("config_errors", check.errors.len())
        .field("config_hints", check.hints.len())
        .field("diagnostics", diagnostics.len())
        .field("routes", route_count)
        .field("procedures", procedures.len())
        .field("tasks", tasks.len())
        .field("events", events.len())
        .field("residents", residents.len())
        .field("dispatches", dispatches.len())
        .field(
            "tip",
            "Pass --json to dump the full machine-readable contract graph",
        );
    for err in &check.errors {
        record = record.note(format!("config error: {err}"));
    }
    for hint in &check.hints {
        record = record.note(format!("config hint: {hint}"));
    }
    for item in &diagnostics {
        let kind = item
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or("diagnostic");
        if let Some(fix) = item.get("remediation").and_then(Value::as_str) {
            record = record.note(format!("{kind}: {fix}"));
        }
    }
    Ok(record.into())
}

fn create(app: &App, args: &ParsedArgs) -> Result<Output, AppErr> {
    let stdout = args.has_flag("stdout");
    let check = args.has_flag("check");
    let force = args.has_flag("force");
    if stdout && check {
        return Err(usage_error("--stdout and --check cannot be combined"));
    }
    if stdout && force {
        return Err(usage_error("--stdout and --force cannot be combined"));
    }
    if check && force {
        return Err(usage_error("--check and --force cannot be combined"));
    }
    let out_path: Option<String> = args
        .value("out")
        .map_err(|error| usage_error(error.to_string()))?;
    let path = PathBuf::from(out_path.as_deref().unwrap_or("AGENTS.md"));
    let content = rules::render_guidelines(app)?;
    if stdout {
        return Ok(Output::text(content.trim_end()));
    }
    managed::write_or_check_managed(&path, &content, check, force)
}

fn collect_procedures() -> Vec<Value> {
    let mut list: Vec<_> = kxed_runtime::procedure::procedures()
        .map(|reg| reg.descriptor)
        .collect();
    list.sort_by_key(|desc| desc.name);
    list.into_iter()
        .map(|desc| {
            let exposure = if desc.internal {
                "internal"
            } else if desc.public {
                "public"
            } else {
                "authenticated"
            };
            let errors: Vec<&str> = desc.errors.iter().map(|err| err.code).collect();
            json!({
                "name": desc.name,
                "kind": desc.kind,
                "exposure": exposure,
                "http": desc.http,
                "stream": desc.stream,
                "bind": desc.bind,
                "position": desc.position,
                "idempotent": desc.idempotent,
                "roles": desc.access.roles,
                "permissions": desc.access.permissions,
                "can": desc.access.can,
                "errors": errors,
                "source": desc.source,
                "description": desc.description,
                "input": (desc.input)(),
                "output": (desc.output)(),
            })
        })
        .collect()
}

fn collect_tasks() -> Vec<Value> {
    let mut list: Vec<_> = inventory::iter::<kxed_runtime::task::TaskRegistration>
        .into_iter()
        .collect();
    list.sort_by_key(|task| task.name);
    list.into_iter()
        .map(|task| {
            json!({
                "name": task.name,
                "explicit": task.explicit,
                "aliases": task.aliases,
                "mode": format!("{:?}", task.mode).to_lowercase(),
                "queue": task.queue,
                "retry": format!("{:?}", task.retry).to_lowercase(),
                "dead_letter": task.dead_letter,
                "encrypted": task.encrypted,
                "source": task.source,
            })
        })
        .collect()
}

fn collect_events() -> Vec<Value> {
    let mut subs: BTreeMap<&str, Vec<Value>> = BTreeMap::new();
    for on in inventory::iter::<kxed_runtime::event::EventOn> {
        let delivery = match on.delivery {
            kxed_runtime::event::OnDelivery::Once => "once",
            kxed_runtime::event::OnDelivery::EveryProcess => "every_process",
            kxed_runtime::event::OnDelivery::Durable => "durable",
        };
        subs.entry(on.event)
            .or_default()
            .push(json!({ "handler": on.handler, "delivery": delivery }));
    }
    let mut codecs: Vec<_> = inventory::iter::<kxed_runtime::event::EventCodecRegistration>
        .into_iter()
        .collect();
    codecs.sort_by_key(|codec| codec.name);
    codecs
        .into_iter()
        .map(|codec| {
            json!({
                "name": codec.name,
                "explicit": codec.explicit,
                "source": codec.source,
                "subscribers": subs.remove(codec.name).unwrap_or_default(),
            })
        })
        .collect()
}

fn collect_residents() -> Vec<Value> {
    let mut messages: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for msg in inventory::iter::<kxed_runtime::resident::MessageHandlerRegistration> {
        messages
            .entry(msg.resident_name)
            .or_default()
            .push(msg.message);
    }
    for list in messages.values_mut() {
        list.sort_unstable();
    }
    let mut list: Vec<_> = inventory::iter::<kxed_runtime::resident::ResidentRegistration>
        .into_iter()
        .collect();
    list.sort_by_key(|res| res.name);
    list.into_iter()
        .map(|res| {
            json!({
                "name": res.name,
                "type_path": res.type_path,
                "messages": messages.remove(res.name).unwrap_or_default(),
            })
        })
        .collect()
}

fn collect_dispatches() -> Vec<Value> {
    let mut list: Vec<_> = inventory::iter::<crate::mailbox::DispatchRegistration>
        .into_iter()
        .collect();
    list.sort_by_key(|disp| disp.name);
    list.into_iter()
        .map(|disp| {
            json!({
                "name": disp.name,
                "explicit": disp.explicit,
                "source": disp.source,
            })
        })
        .collect()
}
