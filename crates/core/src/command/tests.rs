use super::*;
use crate::plugin::PluginId;
use serde_json::json;
use std::time::{Duration, UNIX_EPOCH};

#[test]
fn paged_tables_render_items_and_next_with_time_keys_in_millis() {
    let dead_at = UNIX_EPOCH + Duration::from_millis(1_700_000_000_123);
    let table = Table::new(["id", "dead_at", "code"])
        .row([Cell::from("t1"), Cell::from(dead_at), Cell::Null])
        .row([
            Cell::from("t2"),
            Cell::from(None::<std::time::SystemTime>),
            Cell::from("boom"),
        ])
        .paged(Some("c2".to_owned()));
    assert_eq!(
        Output::from(table).to_json(),
        json!({
            "items": [
                {"id": "t1", "dead_at_ms": 1_700_000_000_123_u64, "code": null},
                {"id": "t2", "dead_at_ms": null, "code": "boom"},
            ],
            "next": "c2",
        })
    );
}

#[test]
fn unpaged_tables_are_arrays_and_records_are_objects() {
    let table = Table::new(["name", "queued"]).row([Cell::from("Charge"), Cell::from(3_u64)]);
    assert_eq!(table.to_json(), json!([{"name": "Charge", "queued": 3}]));
    let plugins: &[&str] = &["TaskPlugin", "AuthPlugin"];
    let record = Record::new()
        .field("status", "cancelled")
        .field("version", 2_u32)
        .field("plugins", plugins);
    assert_eq!(record.fields()[2].1.text(), "TaskPlugin, AuthPlugin");
    assert_eq!(
        Output::from(record).to_json(),
        json!({"status": "cancelled", "version": 2, "plugins": ["TaskPlugin", "AuthPlugin"]})
    );
    assert_eq!(Output::from(()).to_json(), serde_json::Value::Null);
}

#[test]
#[should_panic(expected = "table row width")]
fn a_row_with_the_wrong_width_is_a_command_defect() {
    let _ = Table::new(["a", "b"]).row([Cell::from(1_u64)]);
}

#[test]
fn parsed_args_report_the_argument_name_for_invalid_and_missing_values() {
    let mut args = ParsedArgs::new();
    args.push("limit", "x").push("ids", "1").push("ids", "2");
    args.set_flag("all");
    let invalid = args.required::<u32>("limit").unwrap_err();
    assert_eq!(invalid.arg, "limit");
    assert!(invalid.message.contains("invalid value 'x' for 'limit'"));
    assert_eq!(
        args.required::<u32>("after").unwrap_err(),
        ArgError::missing("after")
    );
    assert_eq!(args.values::<u64>("ids").unwrap(), vec![1, 2]);
    assert_eq!(args.value::<u64>("absent").unwrap(), None);
    assert!(args.flag("all") && !args.flag("force"));
    assert!(validate_as::<u16>("70000").is_err());
}

#[test]
fn path_segments_are_lowercase_kebab_case() {
    for segment in ["task", "dead-letters", "v2"] {
        assert!(is_path_segment(segment), "{segment}");
    }
    for segment in ["", "Task", "dead_letters", "-x", "x-", "a--b", "2fa"] {
        assert!(!is_path_segment(segment), "{segment}");
    }
}

struct Owner;

impl crate::plugin::Plugin for Owner {
    fn routes(
        &self,
        config: &crate::ConfigRepository,
    ) -> crate::plugin::PluginResult<Vec<RouteInfo>> {
        Ok(vec![RouteInfo::ws(format!("/{}", config.environment()))])
    }
}

#[test]
fn registered_plugins_report_their_routes_from_config_without_starting() {
    let repository = crate::ConfigLoader::testing().load().unwrap();
    let mut registry = crate::plugin::PluginRegistry::new();
    registry.register(Owner);
    let routes = registry.routes(&repository);
    assert_eq!(routes.len(), 1);
    assert_eq!(routes[0].0, PluginId::of::<Owner>());
    let expected = RouteInfo::ws(format!("/{}", repository.environment()));
    assert_eq!(routes[0].1.as_ref().unwrap(), &vec![expected]);
}

#[test]
fn stat_sections_reject_duplicates_and_snapshot_each_section() {
    let sections = StatSections::default();
    sections
        .register("livecell", || json!({"pages": 2}))
        .unwrap();
    assert!(sections.register("livecell", || json!({})).is_err());
    assert!(sections.register("Live_Cell", || json!({})).is_err());
    assert_eq!(sections.snapshot()["livecell"], json!({"pages": 2}));
}

#[test]
fn offline_state_holds_the_command_process_marker() {
    let repository = crate::ConfigLoader::testing().load().unwrap();
    let state = offline_state(repository).unwrap();
    assert!(CommandProcess::active(&state));
    assert!(state.contains::<crate::ConfigRepository>());
    assert!(!CommandProcess::active(&crate::plugin::AppState::default()));
}

#[test]
fn a_failed_output_keeps_its_body_and_its_json() {
    let table = Table::new(["old_id", "error"]).row([Cell::from("t1"), Cell::from("gone")]);
    let plain = Output::from(table.clone());
    assert!(!plain.is_failed());
    let failed = plain.clone().failed();
    assert!(failed.is_failed());
    assert_eq!(failed.body(), &plain);
    assert_eq!(failed.to_json(), plain.to_json());
    assert_eq!(failed.clone().failed(), failed, "failed is idempotent");
}

crate::command_group!("core-tests", "second about");
crate::command_group!("core-tests", "first about");
crate::command_group!("core-tests nested", "nested about");

#[test]
fn command_groups_are_listed_once_per_path() {
    let groups: Vec<(&str, &str)> = command_groups()
        .into_iter()
        .filter(|group| group.path.starts_with("core-tests"))
        .map(|group| (group.path, group.about))
        .collect();
    assert_eq!(
        groups,
        [
            ("core-tests", "first about"),
            ("core-tests nested", "nested about")
        ]
    );
}

#[test]
fn range_validation_parses_first_and_then_checks_the_bounds() {
    assert!(validate_in::<u32, _>("1", 1..=256, "1..=256").is_ok());
    assert_eq!(
        validate_in::<u32, _>("0", 1..=256, "1..=256").unwrap_err(),
        "must be in 1..=256"
    );
    assert!(validate_in::<u32, _>("9999", 1.., "1..").is_ok());
    assert!(validate_in::<u32, _>("x", 1.., "1..")
        .unwrap_err()
        .contains("invalid digit"));
}

#[test]
fn usage_errors_carry_the_usage_code() {
    let error = usage_error("pass <id> or --all");
    assert_eq!(error.code(), Some(USAGE_CODE));
    assert_eq!(error.status(), axum::http::StatusCode::BAD_REQUEST);
}
