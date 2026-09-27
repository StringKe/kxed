use crate::support;

use kxed_task::{
    TaskRegistrationError, TaskService, TaskSettingRule, TaskSettings, TaskSettingsError, TaskSpec,
};
use std::time::Duration;
use support::graph::{GraphChild, MapPlan, ReducePlan};

#[tokio::test(start_paused = true)]
async fn graph_registration_requires_an_exact_registered_normal_child() {
    let service = TaskService::new(TaskSettings::default()).unwrap();
    assert_eq!(
        service.register_map::<MapPlan>(),
        Err(TaskRegistrationError::ChildNotRegistered {
            kind: GraphChild::KIND,
        })
    );
    assert_eq!(
        service.register_map_reduce::<ReducePlan>(),
        Err(TaskRegistrationError::ChildNotRegistered {
            kind: GraphChild::KIND,
        })
    );
    service.register_normal::<GraphChild>().unwrap();
    service.register_map::<MapPlan>().unwrap();
    service.register_map_reduce::<ReducePlan>().unwrap();
    service.shutdown().await.unwrap();
}

#[test]
fn graph_settings_and_result_ttl_relationships_fail_closed() {
    assert_eq!(
        TaskSettings::default().result_ttl,
        Duration::from_secs(5 * 60)
    );
    let mut limits = TaskSettings::default();
    limits.result_ttl = Duration::from_secs(24 * 60 * 60 + 1);
    assert_eq!(limits.validate().unwrap_err().field, "result_ttl");
    let mut limits = TaskSettings::default();
    limits.graph_reorder_window = limits.graph_per_root_in_flight - 1;
    assert_eq!(
        limits.validate(),
        Err(TaskSettingsError {
            field: "graph_reorder_window",
            rule: TaskSettingRule::NotBelow("graph_per_root_in_flight"),
        })
    );
    let mut limits = TaskSettings::default();
    limits.graph_per_root_children = limits.graph_child_items + 1;
    assert_eq!(
        limits.validate(),
        Err(TaskSettingsError {
            field: "graph_per_root_children",
            rule: TaskSettingRule::NotAbove("graph_child_items"),
        })
    );
    let mut limits = TaskSettings::default();
    limits.running_concurrency = limits.graph_per_root_in_flight - 1;
    assert_eq!(
        limits.validate(),
        Err(TaskSettingsError {
            field: "graph_per_root_in_flight",
            rule: TaskSettingRule::NotAbove("running_concurrency"),
        })
    );
}
