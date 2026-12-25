use super::super::ai::{CREATE, DESCRIBE, DOCS_SHOW, PAGE_PLAN};
use super::super::routes::ROUTES;
use super::{call, json_of};
use crate::App;
use crate::app::config_check_tests::runtime_with;
use kxed_core::command::{Output, ParsedArgs};
use serde_json::json;

#[tokio::test]
async fn ai_describe_exports_summary_and_full_contract_graph() {
    let summary = call(
        &DESCRIBE,
        App::new().config(runtime_with(&[])),
        ParsedArgs::new(),
    )
    .await;
    assert_eq!(summary.code, 0);
    let record = summary.output.to_json();
    assert_eq!(record["config_status"], "PASS", "{record}");

    let mut args = ParsedArgs::new();
    args.set_flag("json");
    let full = json_of(&DESCRIBE, App::new().config(runtime_with(&[])), args).await;
    assert!(full["about"]["kxed_version"].is_string(), "{full}");
    assert!(full["routes"]["items"].is_array(), "{full}");
    assert!(full["procedures"].is_array(), "{full}");
    assert!(full["tasks"].is_array(), "{full}");
    assert!(full["events"].is_array(), "{full}");
    assert!(full["residents"].is_array(), "{full}");
    assert_eq!(full["config_check"]["status"], "PASS", "{full}");
}

#[tokio::test]
async fn ai_create_removes_retired_links_and_preserves_manual_sections() {
    let mut stdout_args = ParsedArgs::new();
    stdout_args.set_flag("stdout");
    let printed = call(&CREATE, App::new().config(runtime_with(&[])), stdout_args).await;
    assert_eq!(printed.code, 0);
    let Output::Text(markdown) = printed.output else {
        panic!("expected text output");
    };
    assert!(markdown.starts_with("# AGENTS.md - kxed Application Guidelines"));
    assert!(markdown.contains("cargo run -- ai describe --json"));
    assert!(markdown.contains("cargo run -- ai docs show"));
    assert!(markdown.contains("cargo run -- ai page plan"));
    assert!(
        !markdown.contains("kxed.dev"),
        "retired kxed.dev links must not be emitted"
    );
    assert!(
        !markdown.contains("llms-full.txt"),
        "410 llms-full.txt link must not be emitted"
    );
    #[cfg(feature = "livecell-fly")]
    {
        assert!(markdown.contains("Fly Page Selection Order"), "{markdown}");
        assert!(markdown.contains("detail_fields()"), "{markdown}");
        assert!(markdown.contains("body_visible_when"), "{markdown}");
        assert!(
            markdown.contains("kxed-fly-development/SKILL.md"),
            "{markdown}"
        );
    }

    let dir = tempfile::tempdir().expect("tempdir");
    let target = dir.path().join("AGENTS.md");
    let path_str = target.to_str().expect("utf8 path").to_owned();

    // 新文件写入带受管区标记
    let mut write_args = ParsedArgs::new();
    write_args.push("out", &path_str);
    let written = call(&CREATE, App::new().config(runtime_with(&[])), write_args).await;
    assert_eq!(written.code, 0);
    let initial = std::fs::read_to_string(&target).expect("read generated");
    assert!(initial.contains("<!-- kxed:ai-create:begin -->"));
    assert!(initial.contains("<!-- kxed:ai-create:end -->"));

    // 受管区前后加入应用手工段落后，--check 仍通过，重新生成保留手工段落
    let with_manual = format!("# Project Header\n\n{initial}\n## Local Manual Rule\nKeep me.\n");
    std::fs::write(&target, &with_manual).expect("write manual sections");

    let mut check_args = ParsedArgs::new();
    check_args.push("out", &path_str);
    check_args.set_flag("check");
    let matched = call(&CREATE, App::new().config(runtime_with(&[])), check_args).await;
    assert_eq!(matched.code, 0);

    let drifted_body = with_manual.replace("First-Step Introspection", "Stale Heading");
    std::fs::write(&target, &drifted_body).expect("drift managed section");

    let mut drift_check = ParsedArgs::new();
    drift_check.push("out", &path_str);
    drift_check.set_flag("check");
    let drifted = call(&CREATE, App::new().config(runtime_with(&[])), drift_check).await;
    assert_eq!(drifted.code, 1);

    let mut update_args = ParsedArgs::new();
    update_args.push("out", &path_str);
    let updated = call(&CREATE, App::new().config(runtime_with(&[])), update_args).await;
    assert_eq!(updated.code, 0);
    let after_update = std::fs::read_to_string(&target).expect("read updated");
    assert!(after_update.contains("# Project Header"));
    assert!(after_update.contains("## Local Manual Rule\nKeep me."));
    assert!(after_update.contains("First-Step Introspection"));

    // 无标记已有文件默认拒绝覆盖，传 --force 才允许覆盖
    let manual_only = dir.path().join("MANUAL.md");
    let manual_str = manual_only.to_str().expect("utf8 path").to_owned();
    std::fs::write(&manual_only, "# Hand-written AGENTS\nDo not lose this.\n").expect("seed");

    let mut refused_args = ParsedArgs::new();
    refused_args.push("out", &manual_str);
    let refused = call(&CREATE, App::new().config(runtime_with(&[])), refused_args).await;
    assert_eq!(refused.code, 1);
    assert!(
        std::fs::read_to_string(&manual_only)
            .expect("read preserved")
            .contains("Do not lose this.")
    );

    let mut forced_args = ParsedArgs::new();
    forced_args.push("out", &manual_str);
    forced_args.set_flag("force");
    let forced = call(&CREATE, App::new().config(runtime_with(&[])), forced_args).await;
    assert_eq!(forced.code, 0);
    assert!(
        std::fs::read_to_string(&manual_only)
            .expect("read forced")
            .contains("<!-- kxed:ai-create:begin -->")
    );
}

#[tokio::test]
async fn ai_docs_show_searches_by_task_or_type_with_version_source() {
    let mut list_args = ParsedArgs::new();
    list_args.set_flag("json");
    let index = json_of(&DOCS_SHOW, App::new().config(runtime_with(&[])), list_args).await;
    assert!(index["version"]["kxed_version"].is_string(), "{index}");
    assert!(index["version"]["kxed_revision"].is_string(), "{index}");
    assert_eq!(
        index["version"]["skill_path"],
        ".claude/skills/kxed-fly-development/SKILL.md"
    );
    let items = index["items"].as_array().expect("items array");
    assert!(items.len() >= 6, "expected at least 6 Fly lessons: {index}");

    let mut query_args = ParsedArgs::new();
    query_args.push("query", "detail_fields");
    query_args.set_flag("json");
    let hit = json_of(&DOCS_SHOW, App::new().config(runtime_with(&[])), query_args).await;
    let hits = hit["items"].as_array().expect("hits array");
    assert_eq!(hits.len(), 1, "{hit}");
    assert_eq!(hits[0]["topic"], "readonly-detail");

    let mut topic_args = ParsedArgs::new();
    topic_args.push("topic", "form-reactivity");
    let text_out = call(&DOCS_SHOW, App::new().config(runtime_with(&[])), topic_args).await;
    assert_eq!(text_out.code, 0);
    let Output::Text(body) = text_out.output else {
        panic!("expected text output");
    };
    assert!(body.contains("body_visible_when"), "{body}");
    assert!(body.contains("visible_when"), "{body}");
}

#[tokio::test]
async fn ai_page_plan_outputs_template_and_ux_principles() {
    let mut args = ParsedArgs::new();
    args.push("kind", "detail");
    args.push("resource", "MemberResource");
    args.push("goal", "运营在同一主题核对会员资金记录");
    args.set_flag("json");

    let plan = json_of(&PAGE_PLAN, App::new().config(runtime_with(&[])), args).await;
    assert_eq!(plan["kind"], "detail");
    assert!(plan["version"]["kxed_version"].is_string(), "{plan}");
    assert_eq!(
        plan["plan"]["role_and_outcome"],
        "运营在同一主题核对会员资金记录"
    );
    assert!(
        plan["plan"]["existing_position"]
            .as_str()
            .is_some_and(|s| s.contains("MemberResource"))
    );
    assert_eq!(
        plan["ux_principles"].as_array().map(Vec::len),
        Some(4),
        "{plan}"
    );

    let mut text_args = ParsedArgs::new();
    text_args.push("kind", "page");
    let rendered = call(&PAGE_PLAN, App::new().config(runtime_with(&[])), text_args).await;
    assert_eq!(rendered.code, 0);
    let Output::Text(md) = rendered.output else {
        panic!("expected text output");
    };
    assert!(md.contains("PageContract"), "{md}");
    assert!(md.contains("四条简洁交互原则核对"), "{md}");
}

#[tokio::test]
async fn config_check_and_ai_describe_surface_typo_hints_and_route_prefix_guidance() {
    let typo_app = App::new().config(runtime_with(&[("servr.http.bind", json!("127.0.0.1:0"))]));
    let report = typo_app.check_config();
    assert!(!report.is_ok());
    assert!(
        report
            .hints
            .iter()
            .any(|hint| hint.contains("`servr` is close to `server`")),
        "{report:?}"
    );

    let described = call(&DESCRIBE, typo_app, ParsedArgs::new()).await;
    let Output::Record(record) = described.output else {
        panic!("expected record output");
    };
    assert!(
        record
            .notes()
            .iter()
            .any(|note| note.contains("config error:")),
        "{:?}",
        record.notes()
    );
    assert!(
        record
            .notes()
            .iter()
            .any(|note| note.contains("`servr` is close to `server`")),
        "{:?}",
        record.notes()
    );

    let mut no_slash = ParsedArgs::new();
    no_slash.push("path", "orders");
    let filtered = call(&ROUTES, App::new().config(runtime_with(&[])), no_slash).await;
    let Output::Table(table) = filtered.output else {
        panic!("expected table");
    };
    assert!(table.rows().is_empty());
    assert!(
        table.empty_message().contains("--path /orders"),
        "{}",
        table.empty_message()
    );
}
