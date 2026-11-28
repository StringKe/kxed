use super::*;
use crate::task::runtime::{admit_encoded_root, EncodedRoot, RuntimeShared};
use crate::task::{
    InstalledTaskAdapter, InstanceTrigger, LocalCronPlacement, TaskOptions, TaskOrigin,
    TaskSettings,
};

#[tokio::test]
async fn a_retained_occurrence_does_not_trap_a_recreated_schedule_at_the_same_instant() {
    let registry = crate::task::registry::Registry::default();
    registry.register_normal::<InsertProbe>().unwrap();
    let runner = registry.runner::<InsertProbe>().unwrap();
    let shared = RuntimeShared::new(
        Arc::new(TaskSettings::default()),
        InstalledTaskAdapter::local().inner(),
        Arc::new(LocalCronPlacement),
        Default::default(),
    );
    let root = EncodedRoot {
        fixed_id: None,
        kind: InsertProbe::KEY,
        name: InsertProbe::NAME,
        version: InsertProbe::VERSION,
        type_id: TypeId::of::<InsertProbe>(),
        payload: Bytes::new(),
        runner: runner.clone(),
        origin: TaskOrigin::Instance(InstanceTrigger::Now),
        scheduled: false,
        due: Instant::now(),
        deadline: None,
        context_deadline: None,
        options: TaskOptions::default().with_max_result(64),
        durable: None,
        attempt: 0,
        actor: kxed_core::audit::Actor::system(),
        trace: Default::default(),
    };
    let entry = admit_encoded_root(
        &shared,
        root,
        Instant::now() + std::time::Duration::from_secs(1),
    )
    .await
    .unwrap()
    .entry;
    let runtime = CronRuntime::new(2, 4, 4_096);
    let first = fresh_record(runtime.insert(new_record(&runtime, &runner).await));
    let original = first.take_due().unwrap();
    let slot = runtime
        .occurrence_slots
        .clone()
        .acquire_owned()
        .await
        .unwrap();
    assert!(runtime.publish(&original, &entry, slot));
    assert_eq!(runtime.cancel(&first), Some(CronCancelOutcome::Cancelled));

    let mut replacement = new_record(&runtime, &runner).await;
    replacement.next_system = original.scheduled;
    replacement.next_due = Instant::now();
    let second = fresh_record(runtime.insert(replacement));
    let previous_due = second.due().unwrap();
    let duplicate = second.take_due().unwrap();
    assert_eq!(original.occurrence_id, duplicate.occurrence_id);
    let slots_before = runtime.occurrence_slots.available_permits();
    let slot = runtime
        .occurrence_slots
        .clone()
        .acquire_owned()
        .await
        .unwrap();

    assert!(runtime.publish(&duplicate, &entry, slot));
    assert!(second.is_active());
    assert!(second.due().unwrap() > previous_due);
    assert_eq!(runtime.occurrence_slots.available_permits(), slots_before);
    assert!(second.occurrences().is_empty());
    assert_eq!(first.occurrences().len(), 1);
    let next = second.take_due().unwrap();
    assert_ne!(next.occurrence_id, original.occurrence_id);

    runtime.clear();
    shared.expire_all();
}
