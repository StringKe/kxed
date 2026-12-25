use kxed_core::debug_trace::{TraceEntry, TracePanelSnapshot, TraceSeverity, TraceSummaryCard};

pub(super) fn summarize(entries: &[TraceEntry], label: &'static str) -> TracePanelSnapshot {
    let mut total = 0_u64;
    let mut errors = 0_usize;
    for entry in entries {
        total = total.saturating_add(entry.duration_us);
        errors += usize::from(entry.severity == TraceSeverity::Error);
    }
    let severity = if errors == 0 {
        TraceSeverity::Normal
    } else {
        TraceSeverity::Error
    };
    let card = |key: &'static str, label: &'static str, value, severity| TraceSummaryCard {
        label_key: key.into(),
        default_label: label.into(),
        value,
        severity,
    };
    TracePanelSnapshot {
        badge: entries.len().to_string(),
        count: entries.len(),
        total_duration_us: total,
        severity,
        cards: vec![
            card(
                "debug-col-op",
                label,
                entries.len().to_string(),
                TraceSeverity::Normal,
            ),
            card(
                "debug-card-duration",
                "Duration",
                format!("{:.2} ms", total as f64 / 1000.0),
                TraceSeverity::Normal,
            ),
            card("debug-card-errors", "Errors", errors.to_string(), severity),
        ],
        entries: entries.to_vec(),
        ..Default::default()
    }
}

#[cfg(test)]
pub(super) fn verify(contributor: &dyn kxed_core::debug_trace::TraceContributor, label: &str) {
    use kxed_core::debug_trace::{TraceSeverity::*, TraceThresholds};

    let panel = contributor.panels().remove(0);
    for len in 0..=4 {
        for mut mask in 0..4_u32.pow(len) {
            let entries: Vec<_> = (0..len)
                .map(|i| {
                    let severity = [Normal, Info, Warn, Error][(mask % 4) as usize];
                    mask /= 4;
                    TraceEntry::new(panel.id.clone(), "event", i.to_string())
                        .with_duration_us([7, 1_001, u64::MAX - 1, 0][i as usize])
                        .with_severity(severity)
                })
                .collect();
            let result = contributor.summarize(&panel.id, &entries, &TraceThresholds::default());
            let total: u128 = entries.iter().map(|e| u128::from(e.duration_us)).sum();
            let total = u64::try_from(total).unwrap_or(u64::MAX);
            let errors = entries.iter().filter(|e| e.severity == Error).count();
            let severity = if errors == 0 { Normal } else { Error };
            assert_eq!(
                (result.count, result.badge),
                (entries.len(), len.to_string())
            );
            assert_eq!(result.total_duration_us, total);
            assert_eq!(result.severity, severity);
            assert!(
                result.groups.is_empty()
                    && result.warnings.is_empty()
                    && result.sections.is_empty()
            );
            assert!(result.payload.is_none());
            assert!(
                result
                    .entries
                    .iter()
                    .map(|e| &e.summary)
                    .eq(entries.iter().map(|e| &e.summary))
            );
            let expected = [
                ("debug-col-op", label, len.to_string(), Normal),
                (
                    "debug-card-duration",
                    "Duration",
                    format!("{:.2} ms", total as f64 / 1000.0),
                    Normal,
                ),
                ("debug-card-errors", "Errors", errors.to_string(), severity),
            ];
            assert_eq!(result.cards.len(), expected.len());
            for (card, (key, title, value, level)) in result.cards.iter().zip(expected) {
                assert_eq!(card.label_key, key);
                assert_eq!(card.default_label, title);
                assert_eq!(
                    (card.value.as_str(), card.severity),
                    (value.as_str(), level)
                );
            }
        }
    }
}
