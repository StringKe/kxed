use super::*;
use crate::plugin::PluginId;
use serde_json::json;
use std::time::{Duration, UNIX_EPOCH};

#[test]
fn paged_tables_render_items_and_next_with_time_keys_in_millis() {
    let failed_at = UNIX_EPOCH + Duration::from_millis(1_700_000_000_123);
    let table = Table::new(["id", "failed_at", "code"])
        .row([Cell::from("t1"), Cell::from(failed_at), Cell::Null])
        .row([
            Cell::from("t2"),
            Cell::from(None::<std::time::SystemTime>),
            Cell::from("boom"),
        ])
        .paged(Some("c2".to_owned()))
        .field("retried", 1_u64);
    assert_eq!(
        Output::from(table).to_json(),
        json!({
            "items": [
                {"id": "t1", "failed_at_ms": 1_700_000_000_123_u64, "code": null},
                {"id": "t2", "failed_at_ms": null, "code": "boom"},
            ],
            "next": "c2",
            "retried": 1,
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
    assert!(args.has_flag("all") && !args.has_flag("force"));
    assert!(u16::parse_arg("70000").is_err());
    let parse: ParseArg<u64> = u64::parse_arg;
    assert_eq!(args.values_with("ids", parse).unwrap(), vec![1, 2]);
    assert_eq!(args.value_with("absent", parse).unwrap(), None);
    let invalid = args.required_with("limit", parse).unwrap_err();
    assert!(invalid.message.contains("invalid value 'x' for 'limit'"));
}

/// 「ids 或 --all 二选一必填」：两者都没给才是错误，报错点出两边的名字。
#[test]
fn required_unless_accepts_either_side_and_rejects_neither() {
    let mut ids = ParsedArgs::new();
    ids.push("ids", "1");
    assert!(ids.require_unless("ids", &["all"]).is_ok());
    let mut all = ParsedArgs::new();
    all.set_flag("all");
    assert!(all.require_unless("ids", &["all"]).is_ok());
    let neither = ParsedArgs::new()
        .require_unless("ids", &["all"])
        .unwrap_err();
    assert_eq!(neither.arg, "ids");
    assert_eq!(neither.message, "pass 'ids' or one of: all");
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

/// derive 展开里的断言与保留名常量是同一份规则：每个保留名都被拒，合法的声明通过。
#[test]
fn every_reserved_name_fails_the_declaration_assertion() {
    assert_names(&["orders", "replay"], &["dry-run"], &['d'], true);
    let rejected = |path: &'static [&'static str],
                    longs: &'static [&'static str],
                    shorts: &'static [char],
                    destructive: bool| {
        std::panic::catch_unwind(move || assert_names(path, longs, shorts, destructive)).is_err()
    };
    for root in RESERVED_ROOTS {
        let path: &'static [&'static str] = Vec::leak(vec![root, "x"]);
        assert!(rejected(path, &[], &[], false), "{root}");
    }
    for long in GLOBAL_OPTIONS {
        let longs: &'static [&'static str] = Vec::leak(vec![long]);
        assert!(rejected(&["a"], longs, &[], false), "--{long}");
    }
    for short in RESERVED_SHORTS {
        let shorts: &'static [char] = Vec::leak(vec![short]);
        assert!(rejected(&["a"], &[], shorts, false), "-{short}");
    }
    assert!(rejected(&["a"], &[FORCE_OPTION], &[], true));
    assert!(!rejected(&["a"], &[FORCE_OPTION], &[], false));
    assert!(rejected(&["Orders"], &[], &[], false));
    assert!(rejected(&["a"], &["dry_run"], &[], false));
}

#[test]
fn rows_take_tuples_arrays_and_displayed_values() {
    let address: std::net::SocketAddr = "127.0.0.1:80".parse().unwrap();
    let table = Table::new(["id", "name", "queued", "addr"])
        .row((7_u64, "Charge", 3_u32, Cell::display(address)))
        .row(["a".into(), "b".into(), Cell::Null, Cell::opt(None::<&str>)])
        .row(vec![Cell::from(8_u64); 4])
        .note("two rows are not listed");
    assert_eq!(
        table.to_json(),
        json!([
            {"id": 7, "name": "Charge", "queued": 3, "addr": "127.0.0.1:80"},
            {"id": "a", "name": "b", "queued": null, "addr": null},
            {"id": 8, "name": 8, "queued": 8, "addr": 8},
        ])
    );
    assert_eq!(table.notes(), ["two rows are not listed"]);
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
    assert!(CommandProcess::is_active(&state));
    assert!(state.contains::<crate::ConfigRepository>());
    assert!(!CommandProcess::is_active(
        &crate::plugin::AppState::default()
    ));

    assert!(CommandProcess::is_offline(&state));
    let booted = crate::plugin::AppState::with_framework_state(CommandProcess).unwrap();
    assert!(!CommandProcess::is_offline(&booted));
    let missing = |state| {
        crate::AppCtx::new(state)
            .require_state::<Owner>()
            .err()
            .expect("the state is not installed")
    };
    let offline = missing(state);
    assert_eq!(offline.code(), Some("state_not_registered"));
    let cause = offline
        .internal_cause()
        .expect("the cause is kept for the command line");
    assert!(cause.contains("declared offline"), "{cause}");
    let booted = missing(booted);
    assert!(
        booted
            .internal_cause()
            .unwrap()
            .contains("App::new().provide")
    );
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
    assert_eq!(failed.error(), None);

    let error = AppErr::new(
        crate::http::StatusCode::SERVICE_UNAVAILABLE,
        "store is down",
    );
    let interrupted = plain.clone().interrupted(error.clone());
    assert!(interrupted.is_failed());
    assert_eq!(interrupted.error(), Some(&error));
    assert_eq!(interrupted.body(), &plain);
    assert_eq!(interrupted.to_json(), plain.to_json());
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
    let check = |value: &str, range: std::ops::RangeInclusive<u32>| {
        u32::parse_arg(value).and_then(|parsed| validate_in(&parsed, range, "1..=256"))
    };
    assert!(check("1", 1..=256).is_ok());
    assert_eq!(check("0", 1..=256).unwrap_err(), "must be in 1..=256");
    assert!(validate_in(&9999_u32, 1.., "1..").is_ok());
    assert!(check("x", 1..=256).unwrap_err().contains("invalid digit"));
}

/// 退出类别跟着 `usage_error` 走，不跟着 code 字符串走：业务错误自取 `usage` 这个 code 不是用法错误。
#[test]
fn usage_errors_carry_the_usage_exit_and_code() {
    let error = usage_error("pass <id> or --all");
    assert_eq!(error.code(), Some(USAGE_CODE));
    assert_eq!(error.command_exit(), Some(CommandExit::Usage));
    assert_eq!(error.status(), crate::http::StatusCode::BAD_REQUEST);
    let business = AppErr::new(crate::http::StatusCode::CONFLICT, "quota").with_code("usage");
    assert_eq!(business.command_exit(), None);
}

#[test]
fn command_defects_are_settled_and_not_executed() {
    use crate::{CallFailure, FailureClass};
    let unserializable = std::collections::BTreeMap::from([((1_u8, 2_u8), 3_u8)]);
    let Err(output) = Output::value(&unserializable) else {
        panic!("a map with tuple keys is not a JSON value");
    };
    for defect in [output, not_parsed::<u8>()] {
        assert_eq!(defect.class(), FailureClass::Settled);
        assert!(!defect.may_have_executed());
    }
}
