//! `AuthPlugin` 自报 `cedar` trace 面板：记录 Cedar 裁决/过滤计划、策略命中与重复裁决预警。

use kxed_core::auth::{AuthzDecision, AuthzRequest, EntityUid, FilterPlan, FilterRequest};
use kxed_core::debug_trace::{
    TraceColumnFormat, TraceColumnSpec, TraceContributor, TraceEntry, TraceGroupSummary,
    TracePanelCategory, TracePanelDescriptor, TracePanelSnapshot, TracePanelView, TraceSeverity,
    TraceSummaryCard, TraceThresholds, TraceWarning, record_with,
};
use std::collections::BTreeMap;

pub(crate) const CEDAR_PANEL_ID: &str = "cedar";

/// `AuthPlugin` 向 `TraceRegistry` 注册的 Cedar 授权面板贡献者。
pub(crate) struct AuthTraceContributor;

impl TraceContributor for AuthTraceContributor {
    fn panels(&self) -> Vec<TracePanelDescriptor> {
        vec![
            TracePanelDescriptor::new(CEDAR_PANEL_ID, "debug-panel-cedar", "Cedar")
                .with_category(TracePanelCategory::Security)
                .with_order(35)
                .with_view(TracePanelView::Table)
                .with_columns(vec![
                    TraceColumnSpec::new("action", "debug-col-action", "Action")
                        .with_format(TraceColumnFormat::Code),
                    TraceColumnSpec::new("resource", "debug-col-resource", "Resource")
                        .with_format(TraceColumnFormat::Code),
                    TraceColumnSpec::new("decision", "debug-col-decision", "Decision")
                        .with_format(TraceColumnFormat::Status),
                    TraceColumnSpec::new("policies", "debug-col-summary", "Policies")
                        .with_format(TraceColumnFormat::Badge),
                    TraceColumnSpec::new("duration_us", "debug-col-duration", "Duration")
                        .with_format(TraceColumnFormat::Duration),
                ]),
        ]
    }

    fn summarize(
        &self,
        _panel_id: &str,
        entries: &[TraceEntry],
        _thresholds: &TraceThresholds,
    ) -> TracePanelSnapshot {
        let mut total_us = 0_u64;
        let mut denies = 0_usize;
        let mut grouped: BTreeMap<String, (usize, u64, u64)> = BTreeMap::new();

        for entry in entries {
            total_us = total_us.saturating_add(entry.duration_us);
            if entry.fields.get("decision").and_then(|v| v.as_str()) == Some("Deny") {
                denies += 1;
            }
            if let Some(key) = &entry.group_key {
                let slot = grouped.entry(key.clone()).or_insert((0, 0, 0));
                slot.0 += 1;
                slot.1 = slot.1.saturating_add(entry.duration_us);
                slot.2 = slot.2.max(entry.duration_us);
            }
        }

        let mut warnings = Vec::new();
        let mut groups: Vec<TraceGroupSummary> = grouped
            .into_iter()
            .filter(|(_, (count, _, _))| *count >= 2)
            .map(|(key, (count, total_duration_us, max_duration_us))| {
                if count >= 3 {
                    warnings.push(TraceWarning {
                        code: "duplicate_cedar".into(),
                        message: format!("Cedar check evaluated {count} times for same tuple"),
                        severity: TraceSeverity::Warn,
                        detail: Some(key.clone()),
                    });
                }
                TraceGroupSummary {
                    key,
                    count,
                    total_duration_us,
                    max_duration_us,
                    severity: if count >= 3 {
                        TraceSeverity::Warn
                    } else {
                        TraceSeverity::Normal
                    },
                }
            })
            .collect();
        groups.sort_by_key(|a| std::cmp::Reverse(a.count));

        let severity = if !warnings.is_empty() {
            TraceSeverity::Warn
        } else {
            TraceSeverity::Normal
        };

        let cards = vec![
            TraceSummaryCard {
                label_key: "debug-col-decision".into(),
                default_label: "Checks".into(),
                value: entries.len().to_string(),
                severity: TraceSeverity::Normal,
            },
            TraceSummaryCard {
                label_key: "debug-card-errors".into(),
                default_label: "Denied".into(),
                value: denies.to_string(),
                severity: if denies > 0 {
                    TraceSeverity::Info
                } else {
                    TraceSeverity::Normal
                },
            },
            TraceSummaryCard {
                label_key: "debug-card-duration".into(),
                default_label: "Duration".into(),
                value: format!("{:.2} ms", (total_us as f64) / 1000.0),
                severity: TraceSeverity::Normal,
            },
        ];

        TracePanelSnapshot {
            badge: entries.len().to_string(),
            count: entries.len(),
            total_duration_us: total_us,
            severity,
            cards,
            warnings,
            groups,
            sections: Vec::new(),
            entries: entries.to_vec(),
            payload: None,
        }
    }
}

pub(crate) fn record_decision(
    request: &AuthzRequest,
    resource: &EntityUid,
    decision: &AuthzDecision,
) {
    record_with(|| {
        let principal = request.principal.to_string();
        let resource_str = resource.to_string();
        let decision_str = if decision.allowed { "Allow" } else { "Deny" };
        let policies = if decision.matched_policies.is_empty() {
            "-".to_owned()
        } else {
            decision.matched_policies.join(", ")
        };
        let group_key = format!("{principal} | {} | {resource_str}", request.action);
        let sev = if !decision.errors.is_empty() {
            TraceSeverity::Error
        } else if !decision.allowed {
            TraceSeverity::Info
        } else {
            TraceSeverity::Normal
        };
        TraceEntry::new(
            CEDAR_PANEL_ID,
            "cedar.inspect",
            format!("{} -> {}", request.action, decision_str),
        )
        .with_duration_us(decision.duration_us)
        .with_severity(sev)
        .with_group_key(group_key)
        .with_field("principal", principal)
        .with_field("action", request.action.clone())
        .with_field("resource", resource_str)
        .with_field("decision", decision_str)
        .with_field("policies", policies)
    });
}

pub(crate) fn record_filter_plan(request: &FilterRequest, plan: &FilterPlan, duration_us: u64) {
    record_with(|| {
        let plan_kind = match plan {
            FilterPlan::AllowAll => "AllowAll",
            FilterPlan::DenyAll => "DenyAll",
            FilterPlan::Filter(_) => "Filter",
        };
        TraceEntry::new(
            CEDAR_PANEL_ID,
            "cedar.plan_filter",
            format!(
                "{} ({}) -> {}",
                request.action, request.resource_type, plan_kind
            ),
        )
        .with_duration_us(duration_us)
        .with_field("principal", request.principal.to_string())
        .with_field("action", request.action.clone())
        .with_field("resource", request.resource_type.clone())
        .with_field("decision", plan_kind)
        .with_field("policies", "TPE")
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cedar_contributor_detects_duplicate_evaluations() {
        let contributor = AuthTraceContributor;
        let key = "User::\"1\" | Action::\"read\" | Order::\"9\"";
        let entries = vec![
            TraceEntry::new(CEDAR_PANEL_ID, "cedar.inspect", "read -> Allow")
                .with_duration_us(120)
                .with_group_key(key)
                .with_field("decision", "Allow"),
            TraceEntry::new(CEDAR_PANEL_ID, "cedar.inspect", "read -> Allow")
                .with_duration_us(110)
                .with_group_key(key)
                .with_field("decision", "Allow"),
            TraceEntry::new(CEDAR_PANEL_ID, "cedar.inspect", "read -> Allow")
                .with_duration_us(100)
                .with_group_key(key)
                .with_field("decision", "Allow"),
        ];
        let snap = contributor.summarize(CEDAR_PANEL_ID, &entries, &TraceThresholds::default());
        assert_eq!(snap.count, 3);
        assert_eq!(snap.severity, TraceSeverity::Warn);
        assert!(snap.warnings.iter().any(|w| w.code == "duplicate_cedar"));
    }
}
