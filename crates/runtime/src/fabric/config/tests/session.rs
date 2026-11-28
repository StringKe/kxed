use crate::fabric::config::FabricSettings;
use std::time::Duration;

#[test]
fn retire_timeout_accepts_both_ends_of_the_supported_range() {
    for (value, expected) in [("100ms", 100u64), ("60s", 60_000)] {
        let config = FabricSettings::from_vars(|key| {
            (key == "SESSION_RETIRE_TIMEOUT").then(|| value.to_string())
        })
        .unwrap();
        assert_eq!(config.retire_timeout, Duration::from_millis(expected));
    }
}
