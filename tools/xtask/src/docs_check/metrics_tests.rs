use super::metrics::{Labels, compare, design_labels, design_table, produced_labels};
use std::collections::BTreeSet;

const DESIGN: &str = "## 18. Metrics\n\n### 18.2 Metrics\n\n| 领域 | Series |\n|---|---|\n| Event | `kxed_event_drop_total{name}`、`kxed_event_handler_total{name}`、`kxed_ready` |\n| HTTP | `kxed_http_request_duration_seconds{method,class}`、`kxed_udp_reply_reject_total{reason=\"amplification\"}` |\n";

fn labels(entries: &[(&str, &[&str])]) -> Labels {
    entries
        .iter()
        .map(|(family, names)| {
            let names = names.iter().map(|name| (*name).to_owned()).collect();
            ((*family).to_owned(), names)
        })
        .collect()
}

#[test]
fn design_labels_take_the_names_before_the_equals_sign() {
    assert_eq!(
        design_labels(DESIGN),
        labels(&[
            ("kxed_event_drop_total", &["name"]),
            ("kxed_event_handler_total", &["name"]),
            ("kxed_http_request_duration_seconds", &["class", "method"]),
            ("kxed_udp_reply_reject_total", &["reason"]),
        ])
    );
}

#[test]
fn produced_labels_read_literal_format_strings_and_skip_comments_and_interpolated_names() {
    let source = r#"
// kxed_old_total{{identity=\"{identity}\"}}
writeln!(out, "kxed_event_handler_total{{name=\"{event}\"}} {value}");
writeln!(out, "kxed_http_request_duration_seconds_bucket{{method=\"GET\",class=\"2xx\",le=\"{le}\"}} {count}");
writeln!(out, "kxed_task_reject_total{{{label}=\"{value}\"}} {count}");
writeln!(out, "kxed_auth_record_{name}");
assert!(rendered.contains("kxed_udp_reply_reject_total{reason=\"amplification\"} 1"));
"#;
    assert_eq!(
        produced_labels(source),
        labels(&[
            ("kxed_event_handler_total", &["name"]),
            (
                "kxed_http_request_duration_seconds_bucket",
                &["class", "le", "method"]
            ),
            ("kxed_udp_reply_reject_total", &["reason"]),
        ])
    );
}

#[test]
fn matching_labels_pass_and_histogram_bucket_bounds_are_ignored() {
    let produced = labels(&[
        ("kxed_event_handler_total", &["name"]),
        (
            "kxed_http_request_duration_seconds_bucket",
            &["class", "le", "method"],
        ),
        ("kxed_udp_reply_reject_total", &["reason"]),
        ("kxed_not_tabled_total", &["x"]),
    ]);
    assert_eq!(
        compare(&design_labels(DESIGN), &design_table(DESIGN), &produced),
        Vec::<String>::new()
    );
}

#[test]
fn a_renamed_or_undocumented_label_fails() {
    let produced = labels(&[
        ("kxed_event_handler_total", &["identity"]),
        ("kxed_ready", &["phase"]),
    ]);
    assert_eq!(
        compare(&design_labels(DESIGN), &design_table(DESIGN), &produced),
        vec![
            "docs/concepts/DESIGN.md section 18.2 labels `kxed_event_handler_total` with {name}, but the production sources write {identity}",
            "docs/concepts/DESIGN.md section 18.2 labels `kxed_ready` with {}, but the production sources write {phase}",
        ]
    );
    assert_eq!(
        compare(&Labels::new(), &BTreeSet::new(), &produced),
        Vec::<String>::new()
    );
}
