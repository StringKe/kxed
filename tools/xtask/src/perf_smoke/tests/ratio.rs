use super::super::verdict::{CEILINGS, channel};

const CHANNEL: &str = r#"CHANNEL_CONFIG pid=1 runtime_threads=1 payload_bytes=64,1024,16384 windows=1,32,256 duration_ms=500 repetitions=3 tcp_nodelay=true
CHANNEL_SAMPLE {"mode":"tcp","payload_bytes":16384,"window":32,"repetition":1,"round_trips_per_second":88000.0}
CHANNEL_SAMPLE {"mode":"fabric","payload_bytes":16384,"window":32,"repetition":1,"round_trips_per_second":56000.0}
CHANNEL_SAMPLE {"mode":"fabric","payload_bytes":16384,"window":32,"repetition":2,"round_trips_per_second":55000.0}
CHANNEL_SAMPLE {"mode":"tcp","payload_bytes":16384,"window":32,"repetition":2,"round_trips_per_second":86000.0}
CHANNEL_SAMPLE {"mode":"tcp","payload_bytes":16384,"window":32,"repetition":3,"round_trips_per_second":99000.0}
CHANNEL_SAMPLE {"mode":"fabric","payload_bytes":16384,"window":32,"repetition":3,"round_trips_per_second":10000.0}
CHANNEL_SAMPLE {"mode":"fabric","payload_bytes":64,"window":32,"repetition":1,"round_trips_per_second":1.0}
"#;

#[test]
fn channel_ratio_is_the_median_tcp_rate_over_the_median_fabric_rate_at_16kib() {
    let ratios = channel(CHANNEL);
    assert_eq!(ratios.len(), 1);
    assert_eq!(ratios[0].name, "S2-16K");
    assert!((ratios[0].value - 88_000.0 / 55_000.0).abs() < 1e-12);
    let tcp_only: String = CHANNEL
        .lines()
        .filter(|line| !line.contains("\"fabric\""))
        .map(|line| format!("{line}\n"))
        .collect();
    assert!(channel(&tcp_only).is_empty(), "缺一种 mode 时不产生比值");
}

#[test]
fn every_ceiling_covers_a_metric_the_smoke_measures() {
    let measured = [
        "B1",
        "B2",
        "B3",
        "F1",
        "F1d",
        "S2-16K",
        "S1",
        "S2",
        "S3",
        "S3-secured",
        "S4-plain",
        "S4-secured",
        "S5",
        "S7",
        "S9",
        "S10",
        "S13",
        "S15",
        "S25",
    ];
    let names: Vec<_> = CEILINGS.iter().map(|(name, _)| *name).collect();
    assert_eq!(names, measured);
    assert!(
        CEILINGS
            .iter()
            .all(|(_, ceiling)| ceiling.is_finite() && *ceiling > 0.0)
    );
}
