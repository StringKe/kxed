use super::dry_run::{
    PlanFlags, plan_install_files, plan_remove_record, plan_uninstall_record,
    plan_unit_and_service, plan_unit_state,
};
use super::install::prev_path;
use super::{
    INSTALL, SERVICE_ADD, SERVICE_DISABLE, SERVICE_ENABLE, SERVICE_REMOVE, SERVICE_RESTART,
    SERVICE_START, SERVICE_STOP, SERVICE_UPDATE, SETUP, UNINSTALL,
};
use crate::App;
use crate::app::cli::builtin::tests::call;
use kxed_core::ConfigLoader;
use kxed_core::command::{Output, ParsedArgs, Table};
use kxed_core::http::StatusCode;
use serde_json::Value;

fn test_app(environment: &str) -> App {
    let loader = ConfigLoader::new()
        .read_process_environment(false)
        .environment(environment)
        .expect("environment name");
    App::new().config(loader)
}

fn table_rows(output: &Output) -> Vec<(String, String, String)> {
    let Value::Array(rows) = output.to_json() else {
        panic!("expected table output, got {:?}", output.to_json());
    };
    rows.iter()
        .map(|row| {
            let cell = |key: &str| row[key].as_str().expect(key).to_owned();
            (cell("item"), cell("path"), cell("state"))
        })
        .collect()
}

fn assert_row(rows: &[(String, String, String)], item: &str, state: &str) {
    assert!(
        rows.iter().any(|(i, _, s)| i == item && s == state),
        "missing ({item}, {state}) in {rows:?}"
    );
}

fn assert_has_dry_run_note(output: &Output) {
    let notes = match output.body() {
        Output::Table(table) => table.notes(),
        Output::Record(record) => record.notes(),
        other => panic!("expected table or record, got {other:?}"),
    };
    assert!(
        notes.iter().any(|note| note.starts_with("dry-run:")),
        "missing dry-run note in {notes:?}"
    );
}

#[tokio::test]
async fn setup_dry_run_writes_nothing_and_reports_planned_layout_and_startup() {
    let root = tempfile::tempdir().expect("tempdir");
    let workdir = root.path().join("srv/app");

    let mut args = ParsedArgs::new();
    args.push("workdir", workdir.display().to_string());
    args.set_flag("dry-run");
    let outcome = call(&SETUP, test_app("staging"), args).await;
    assert_eq!(outcome.code, 0);
    assert_has_dry_run_note(&outcome.output);
    let rows = table_rows(&outcome.output);
    let items: Vec<(&str, &str)> = rows
        .iter()
        .map(|(i, _, s)| (i.as_str(), s.as_str()))
        .collect();
    assert_eq!(
        items,
        vec![
            ("workdir", "would_create"),
            ("config", "would_create"),
            ("environment", "would_create"),
            ("data", "would_create"),
            ("logs", "would_create"),
            ("dotenv", "would_create"),
        ]
    );
    assert!(!workdir.exists());

    let mut startup_args = ParsedArgs::new();
    startup_args.push("workdir", workdir.display().to_string());
    startup_args.push("name", "kxed-dry-run-setup-test");
    startup_args.set_flag("startup");
    startup_args.set_flag("user");
    startup_args.set_flag("dry-run");
    let startup_out = call(&SETUP, test_app("staging"), startup_args).await;
    assert_eq!(startup_out.code, 0);
    assert_has_dry_run_note(&startup_out.output);
    let startup_rows = table_rows(&startup_out.output);
    assert_row(&startup_rows, "unit", "would_create");
    assert_row(&startup_rows, "service", "would_enable_start");
    assert!(!workdir.exists());
}

#[tokio::test]
async fn setup_dry_run_detects_conflict_file_and_rejects_keygen_combo() {
    let root = tempfile::tempdir().expect("tempdir");
    std::fs::write(root.path().join("data"), "keep").unwrap();
    let mut args = ParsedArgs::new();
    args.push("workdir", root.path().display().to_string());
    args.set_flag("dry-run");
    let error = (SETUP.run)(test_app("local"), args)
        .await
        .err()
        .expect("file at data dir must conflict");
    assert_eq!(error.status(), StatusCode::CONFLICT);
    assert_eq!(
        std::fs::read_to_string(root.path().join("data")).unwrap(),
        "keep"
    );

    let mut keygen_args = ParsedArgs::new();
    keygen_args.set_flag("keygen");
    keygen_args.set_flag("dry-run");
    let error = (SETUP.run)(test_app("local"), keygen_args)
        .await
        .err()
        .expect("--keygen --dry-run must be rejected");
    assert_eq!(error.status(), StatusCode::BAD_REQUEST);
    assert!(error.to_string().contains("--dry-run"), "{error}");
}

#[tokio::test]
async fn install_dry_run_covers_first_install_upgrade_unchanged_and_zero_writes() {
    let root = tempfile::tempdir().expect("tempdir");
    let bin_dir = root.path().join("bin");
    let workdir = root.path().join("work");

    let mut args = ParsedArgs::new();
    args.push("name", "kxed-dry-run-install-test");
    args.push("bin-dir", bin_dir.display().to_string());
    args.push("workdir", workdir.display().to_string());
    args.set_flag("dry-run");
    let outcome = call(&INSTALL, test_app("production"), args).await;
    assert_eq!(outcome.code, 0);
    assert_has_dry_run_note(&outcome.output);
    let rows = table_rows(&outcome.output);
    assert_row(&rows, "binary", "would_install");
    assert_row(&rows, "dotenv", "would_create");
    assert_row(&rows, "service", "would_enable_start");
    assert!(!bin_dir.exists() && !workdir.exists());

    let mut no_start = ParsedArgs::new();
    no_start.push("name", "kxed-dry-run-install-test");
    no_start.push("bin-dir", bin_dir.display().to_string());
    no_start.push("workdir", workdir.display().to_string());
    no_start.set_flag("no-start");
    no_start.set_flag("dry-run");
    let ns_out = call(&INSTALL, test_app("production"), no_start).await;
    assert_eq!(ns_out.code, 0);
    assert_row(&table_rows(&ns_out.output), "service", "would_reload");

    std::fs::create_dir_all(&bin_dir).unwrap();
    let target = bin_dir.join("demo");
    std::fs::write(&target, b"old-v1").unwrap();
    let source = root.path().join("new-v2");
    std::fs::write(&source, b"new-v2-binary").unwrap();
    let mut upgrade_table = Table::new(["item", "path", "state"]);
    let (_, changed) = plan_install_files(
        &test_app("production"),
        &source,
        &bin_dir,
        &workdir,
        "demo",
        &mut upgrade_table,
    )
    .expect("upgrade plan");
    assert!(changed);
    let upgrade_rows = table_rows(&Output::from(upgrade_table));
    assert_row(&upgrade_rows, "binary", "would_upgrade");
    assert!(
        upgrade_rows
            .iter()
            .any(|(i, p, s)| i == "backup" && p.ends_with("demo.prev") && s == "would_backup")
    );
    assert_eq!(std::fs::read(&target).unwrap(), b"old-v1");
    assert!(!prev_path(&target).exists() && !workdir.exists());

    std::fs::write(&source, b"old-v1").unwrap();
    let mut same_table = Table::new(["item", "path", "state"]);
    let (_, changed) = plan_install_files(
        &test_app("production"),
        &source,
        &bin_dir,
        &workdir,
        "demo",
        &mut same_table,
    )
    .expect("same plan");
    assert!(!changed);
    let same_rows = table_rows(&Output::from(same_table));
    assert_row(&same_rows, "binary", "unchanged");
    assert!(!same_rows.iter().any(|(i, _, _)| i == "backup"));
}

#[test]
fn unit_state_planner_reports_create_unchanged_conflict_update_and_restart() {
    let root = tempfile::tempdir().expect("tempdir");
    let unit = root.path().join("demo.service");
    assert_eq!(
        plan_unit_state(&unit, "v1\n", false).unwrap(),
        "would_create"
    );

    std::fs::write(&unit, "v1\n").unwrap();
    assert_eq!(plan_unit_state(&unit, "v1\n", false).unwrap(), "unchanged");
    assert_eq!(plan_unit_state(&unit, "v2\n", false).unwrap(), "conflict");
    assert_eq!(
        plan_unit_state(&unit, "v2\n", true).unwrap(),
        "would_update"
    );

    let mut table = Table::new(["item", "path", "state"]);
    let flags = PlanFlags(true, true, true);
    plan_unit_and_service(&unit, "v2\n", "demo.service", flags, &mut table).unwrap();
    let rows = table_rows(&Output::from(table));
    assert_eq!(rows[0].2, "would_update");
    assert_eq!(rows[1].2, "would_reload_restart");
    assert_eq!(std::fs::read_to_string(&unit).unwrap(), "v1\n");
}

#[tokio::test]
async fn uninstall_dry_run_predicts_removals_without_deleting_files() {
    let root = tempfile::tempdir().expect("tempdir");
    let bin_dir = root.path().join("bin");
    std::fs::create_dir_all(&bin_dir).unwrap();
    let binary = bin_dir.join("kxed-dry-run-uninstall");
    let backup = prev_path(&binary);
    std::fs::write(&binary, b"bin").unwrap();
    std::fs::write(&backup, b"prev").unwrap();

    let mut args = ParsedArgs::new();
    args.push("name", "kxed-dry-run-uninstall");
    args.push("bin-dir", bin_dir.display().to_string());
    args.set_flag("user");
    args.set_flag("dry-run");
    let outcome = call(&UNINSTALL, test_app("local"), args).await;
    assert_eq!(outcome.code, 0);
    assert_has_dry_run_note(&outcome.output);
    let json = outcome.output.to_json();
    assert_eq!(json["dry_run"], true);
    assert_eq!(json["would_remove_binary"], true);
    assert_eq!(json["would_remove_backup"], true);
    assert_eq!(json["would_remove_service"], false);
    assert_eq!(json["would_remove_unit"], false);
    assert_eq!(json["workdir_kept"], true);
    assert!(binary.exists() && backup.exists());

    let fake_unit = root.path().join("demo.service");
    std::fs::write(&fake_unit, "unit").unwrap();
    let rec = plan_uninstall_record("demo.service".into(), &fake_unit, &binary).to_json();
    assert_eq!(rec["would_remove_service"], true);
    assert_eq!(rec["would_remove_unit"], true);
    assert!(fake_unit.exists());
}

#[tokio::test]
async fn service_commands_dry_run_work_non_root_with_complete_structure() {
    let root = tempfile::tempdir().expect("tempdir");
    let service_name = "kxed-dry-run-svc-test";

    let mut add_args = ParsedArgs::new();
    add_args.push("workdir", root.path().display().to_string());
    add_args.push("name", service_name);
    add_args.set_flag("dry-run");
    let add_out = call(&SERVICE_ADD, test_app("local"), add_args).await;
    assert_eq!(add_out.code, 0);
    assert_has_dry_run_note(&add_out.output);
    let add_rows = table_rows(&add_out.output);
    assert_eq!(add_rows.len(), 2);
    assert_eq!(add_rows[0].0, "unit");
    assert_eq!(
        (add_rows[1].0.as_str(), add_rows[1].2.as_str()),
        ("service", "would_enable_start")
    );

    let mut update_args = ParsedArgs::new();
    update_args.push("workdir", root.path().display().to_string());
    update_args.push("name", service_name);
    update_args.set_flag("dry-run");
    let update_err = (SERVICE_UPDATE.run)(test_app("local"), update_args)
        .await
        .err()
        .expect("missing unit must return NOT_FOUND");
    assert_eq!(update_err.status(), StatusCode::NOT_FOUND);

    let mut remove_args = ParsedArgs::new();
    remove_args.push("name", service_name);
    remove_args.set_flag("dry-run");
    let remove_out = call(&SERVICE_REMOVE, test_app("local"), remove_args).await;
    assert_eq!(remove_out.code, 0);
    assert_has_dry_run_note(&remove_out.output);
    let remove_json = remove_out.output.to_json();
    assert_eq!(remove_json["dry_run"], true);
    assert_eq!(remove_json["would_disable_stop"], false);
    assert_eq!(remove_json["would_remove_unit"], false);
    assert_eq!(remove_json["workdir_kept"], true);

    let fake_unit = root.path().join("present.service");
    std::fs::write(&fake_unit, "unit").unwrap();
    let present_remove = plan_remove_record("present.service".into(), &fake_unit).to_json();
    assert_eq!(present_remove["would_disable_stop"], true);
    assert_eq!(present_remove["would_remove_unit"], true);

    for builtin in [
        &SERVICE_START,
        &SERVICE_STOP,
        &SERVICE_RESTART,
        &SERVICE_ENABLE,
        &SERVICE_DISABLE,
    ] {
        let mut args = ParsedArgs::new();
        args.push("name", service_name);
        args.set_flag("dry-run");
        let outcome = call(builtin, test_app("local"), args).await;
        assert_eq!(outcome.code, 0, "failed for {:?}", builtin.path);
        assert_has_dry_run_note(&outcome.output);
        let json = outcome.output.to_json();
        assert_eq!(json["dry_run"], true);
        assert_eq!(json["registered"], false);
        assert!(json["service"].as_str().unwrap().contains(service_name));
        assert!(!json["backend"].as_str().unwrap().is_empty());
        assert!(!json["unit"].as_str().unwrap().is_empty());
        let cmd = json["would_run"].as_str().expect("would_run string");
        assert!(
            cmd.contains("systemctl") || cmd.contains("launchctl"),
            "unexpected would_run for {:?}: {cmd}",
            builtin.path
        );
    }
}
