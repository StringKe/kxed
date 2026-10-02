use crate::config::FabricConfig;
use std::time::Duration;

#[test]
fn retire_deadline_accepts_both_ends_of_the_supported_range() {
    for (value, expected) in [("100", 100u64), ("60000", 60_000)] {
        let config = FabricConfig::from_vars(|key| {
            (key == "SESSION_RETIRE_DEADLINE_MS").then(|| value.to_string())
        })
        .unwrap();
        assert_eq!(config.retire_deadline, Duration::from_millis(expected));
    }
}
