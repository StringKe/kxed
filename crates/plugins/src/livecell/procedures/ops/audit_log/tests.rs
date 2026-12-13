use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

fn sample_record(id: i64, entity: &str, subject_id: &str) -> AuditLogRecord {
    AuditLogRecord {
        id,
        kind: "authz_change".to_owned(),
        entity: entity.to_owned(),
        subject_id: subject_id.to_owned(),
        tenant_id: Some("default".to_owned()),
        action: "edge_granted".to_owned(),
        changes: Value::Null,
        actor_type: "user".to_owned(),
        actor_id: Some("23".to_owned()),
        created_at: "2026-12-09T16:26:05.142Z".to_owned(),
    }
}

#[tokio::test]
async fn presenter_resolves_entity_and_subject_labels_in_single_deduplicated_batch() {
    let calls = Arc::new(AtomicUsize::new(0));
    let calls_ref = Arc::clone(&calls);
    let presenter = AuditLogPresenter::new()
        .entity_label("Employee", "员工")
        .entity_label("Group", "权限组")
        .action_label("edge_granted", "授权生效")
        .action_labels([("force_logout", "强制下线")])
        .with_subject_resolver(move |pairs| {
            let calls_ref = Arc::clone(&calls_ref);
            async move {
                calls_ref.fetch_add(1, Ordering::SeqCst);
                let mut out = HashMap::new();
                for (entity, subject_id) in pairs {
                    match (entity.as_str(), subject_id.as_str()) {
                        ("Employee", "Employee::\"5\"") => {
                            out.insert((entity, subject_id), "张三".to_owned());
                        }
                        ("Group", "Group::\"media_ops\"") => {
                            out.insert((entity, subject_id), "媒体运营组".to_owned());
                        }
                        _ => {}
                    }
                }
                out
            }
        });

    let rows = vec![
        sample_record(1, "Employee", "Employee::\"5\""),
        sample_record(2, "Employee", "Employee::\"5\""),
        sample_record(3, "Group", "Group::\"media_ops\""),
        sample_record(4, "Group", "Group::\"unknown\""),
    ];
    let subject_names = resolve_subject_names(Some(&presenter), &rows).await;
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    let v1 = view_with_names(&rows[0], &HashMap::new(), Some(&presenter), &subject_names);
    assert_eq!(v1.entity, "Employee");
    assert_eq!(v1.entity_label.as_deref(), Some("员工"));
    assert_eq!(v1.action, "edge_granted");
    assert_eq!(v1.action_label.as_deref(), Some("授权生效"));
    assert_eq!(v1.subject_id, "Employee::\"5\"");
    assert_eq!(v1.subject_label, "张三");

    let v3 = view_with_names(&rows[2], &HashMap::new(), Some(&presenter), &subject_names);
    assert_eq!(v3.entity_label.as_deref(), Some("权限组"));
    assert_eq!(v3.subject_label, "媒体运营组");

    let v4 = view_with_names(&rows[3], &HashMap::new(), Some(&presenter), &subject_names);
    assert_eq!(v4.subject_label, "Group::\"unknown\"");
}

#[test]
fn date_filters_become_utc_day_bounds_and_reject_other_shapes() {
    let input = |date: &str| ListInput {
        filters: [(
            "created_at_to".to_owned(),
            FilterValue::Text(date.to_owned()),
        )]
        .into(),
        ..ListInput::default()
    };
    // 不在页面上下文里时 viewer 时区回退 UTC：上界是次日零点。
    assert_eq!(
        day_bound(&input("2026-01-01"), "created_at_to", |range| range
            .end_iso())
        .unwrap(),
        Some("2026-01-02T00:00:00Z".to_owned())
    );
    assert_eq!(
        day_bound(&ListInput::default(), "created_at_to", |range| range
            .end_iso())
        .unwrap(),
        None
    );
    assert!(
        day_bound(&input("2026-13-40"), "created_at_to", |range| range
            .end_iso())
        .is_err()
    );
}

#[test]
fn effective_per_page_defaults_to_25_and_clamps_to_bounds() {
    assert_eq!(effective_per_page(None), 25);
    assert_eq!(effective_per_page(Some(0)), 1);
    assert_eq!(effective_per_page(Some(10)), 10);
    assert_eq!(effective_per_page(Some(100)), 100);
    assert_eq!(effective_per_page(Some(500)), 100);
}
