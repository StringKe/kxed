use super::stat_totals::failures;

const SNAPSHOT: &str = "pub(crate) struct NodeStat {
    pub node: String,
    pub process: ProcessStat,
    pub connections: ConnectionsStat,
    pub presence: PresenceStat,
    #[serde(default)]
    pub resident: Option<ResidentStat>,
}
pub(crate) struct ProcessStat {
    pub pid: u32,
    pub uptime_secs: u64,
}
pub(crate) struct ConnectionsStat {
    /// 已接纳的长连接。
    pub in_flight: u64,
}
pub(crate) struct PresenceStat {
    pub online_local: u64,
}
pub(crate) struct ResidentStat {
    pub instances: u64,
    pub mailbox_depth: u64,
}
";

fn aggregate(columns: &[&str], totals: &[&str]) -> String {
    let columns: String = columns
        .iter()
        .map(|column| format!("    \"{column}\",\n"))
        .collect();
    let totals: String = totals
        .iter()
        .map(|key| format!("            \"{key}\": 0,\n"))
        .collect();
    format!(
        "const COLUMNS: [&str; 3] = [\n{columns}];\nfn document() {{\n    json!({{\n        \"total\": {{\n{totals}        }},\n        \"nodes\": nodes,\n    }})\n}}\n"
    )
}

#[test]
fn section_and_field_keys_pass() {
    let columns = [
        "node",
        "pid",
        "version",
        "uptime_secs",
        "connections_in_flight",
        "online_local",
        "resident_instances",
        "resident_mailbox_depth",
    ];
    let totals = [
        "node_count",
        "reachable",
        "versions",
        "connections_in_flight",
        "online_local",
        "resident_instances",
    ];
    assert_eq!(
        failures(&aggregate(&columns, &totals), SNAPSHOT),
        Vec::<String>::new()
    );
}

#[test]
fn shortened_columns_and_unknown_total_keys_fail() {
    let columns = [
        "node",
        "conn_in_flight",
        "residents",
        "mailbox",
        "in_flight",
    ];
    let totals = ["nodes", "reachable", "residents", "process_pid"];
    let found: Vec<_> = failures(&aggregate(&columns, &totals), SNAPSHOT)
        .iter()
        .map(|failure| {
            let (at, rest) = failure.split_once(": ").unwrap();
            (at.to_owned(), rest.split('`').nth(1).unwrap().to_owned())
        })
        .collect();
    let path = "crates/kxed/src/app/cli/stat/aggregate.rs";
    let expected = [
        ("3", "conn_in_flight"),
        ("4", "residents"),
        ("5", "mailbox"),
        ("6", "in_flight"),
        ("11", "nodes"),
        ("14", "process_pid"),
    ];
    assert_eq!(
        found,
        expected.map(|(line, key)| (format!("{path}:{line}"), key.to_owned()))
    );
}
