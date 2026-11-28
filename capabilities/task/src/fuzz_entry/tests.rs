use super::seeds;
use std::collections::BTreeMap;

#[test]
fn task_fuzz_targets_have_four_distinct_valid_domain_seeds() {
    let required = [
        "task_cron_and_ids",
        "task_payload",
        "task_remote_request",
        #[cfg(feature = "storage-redis")]
        "task_redis_meta",
    ];
    let mut valid: BTreeMap<&str, Vec<Vec<u8>>> = BTreeMap::new();
    for (name, bytes) in seeds::seeds() {
        if required.contains(&name) {
            assert!(is_accepted(name, &bytes), "invalid seed for {name}");
            valid.entry(name).or_default().push(bytes);
        }
    }
    for name in required {
        let unique: std::collections::BTreeSet<_> = valid.get(name).into_iter().flatten().collect();
        assert!(unique.len() >= 4, "{name} has fewer than four valid seeds");
    }
}

#[cfg(feature = "storage-redis")]
#[test]
fn redis_record_target_accepts_cron_graph_and_control_seeds() {
    let samples: Vec<_> = seeds::seeds()
        .into_iter()
        .filter(|(name, _)| *name == "task_redis_cron")
        .collect();
    let mut accepted = [0; 3];
    for (_, bytes) in samples {
        assert!(super::redis_cron(&bytes), "invalid Redis seed");
        accepted[usize::from(bytes[0] % 3)] += 1;
    }
    assert!(accepted[0] >= 3, "Cron needs three valid seeds");
    assert!(accepted[1] >= 1, "Graph needs a valid seed");
    assert!(
        accepted[2] >= 2,
        "Control needs known and unknown kind seeds"
    );
}

pub(super) fn is_accepted(name: &str, bytes: &[u8]) -> bool {
    match name {
        "task_cron_and_ids" => super::cron_and_ids(bytes),
        "task_payload" => super::payload(bytes),
        "task_remote_request" => super::remote_request(bytes),
        #[cfg(feature = "storage-redis")]
        "task_redis_meta" => super::redis_meta(bytes),
        _ => false,
    }
}
