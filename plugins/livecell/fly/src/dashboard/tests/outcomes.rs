use super::{at, card, morphed, open, opened, reading, runtime, settled};
use crate::dashboard::{WidgetData, ACTION_REFRESH, ACTION_RETRY};
use crate::resource::tests::{call, message};
use crate::ResourceError;
use kxed_livecell_sdui::Viewer;

#[tokio::test]
async fn each_card_states_its_own_outcome_without_affecting_its_neighbours() {
    let cards = vec![
        reading(
            "Revenue",
            Ok(WidgetData::new(1234.5).with_updated_at(at(10, 42))),
        ),
        reading("Refunds", Ok(WidgetData::empty())),
        reading(
            "Payouts",
            Err(ResourceError::failed("connection refused at 10.0.0.7")),
        ),
        reading(
            "Ledger",
            Err(ResourceError::unconfirmed("May have taken effect")),
        ),
        reading("Payroll", Err(ResourceError::denied("Finance only"))),
        reading("Archive", Err(ResourceError::not_found("No archive"))),
        reading(
            "Backlog",
            Err(ResourceError::conflict("Rebuild the summary first")),
        ),
        reading(
            "Forecast",
            Ok(WidgetData::new(7.0)
                .with_updated_at(at(9, 0))
                .with_stale(true)),
        ),
    ];
    let runtime = runtime(cards, open());
    let html = &opened(&runtime).await;

    assert!(html.contains(">Overview<"), "{html}");
    assert!(html.contains(ACTION_REFRESH), "{html}");
    assert!(!html.contains("10.0.0.7"), "{html}");

    let ready = card(html, "Revenue");
    assert!(ready.contains(">¥1,234.50<"), "{ready}");
    assert!(ready.contains("Updated <time"), "{ready}");
    assert!(ready.contains("datetime=\"2026-10-19T10:42Z\""), "{ready}");
    assert!(
        ready.contains("data-livecell-local-time=\"datetime\""),
        "{ready}"
    );
    assert!(ready.contains(">2026-10-19 10:42 UTC</time>"), "{ready}");
    assert!(!ready.contains("data-state="), "{ready}");

    let empty = card(html, "Refunds");
    assert!(empty.contains("data-state=\"empty\""), "{empty}");
    assert!(empty.contains("No data"), "{empty}");
    assert!(!empty.contains("¥0.00"), "{empty}");

    let failed = card(html, "Payouts");
    assert!(failed.contains("data-state=\"error\""), "{failed}");
    assert!(failed.contains("role=\"alert\""), "{failed}");
    assert!(failed.contains("Unable to load"), "{failed}");

    let unconfirmed = card(html, "Ledger");
    assert!(unconfirmed.contains("Unable to load"), "{unconfirmed}");
    assert!(
        !unconfirmed.contains("May have taken effect"),
        "{unconfirmed}"
    );

    let denied = card(html, "Payroll");
    assert!(denied.contains("data-state=\"forbidden\""), "{denied}");
    assert!(!denied.contains('¥'), "{denied}");

    let missing = card(html, "Archive");
    assert!(missing.contains("data-state=\"not-found\""), "{missing}");
    assert!(!missing.contains(ACTION_RETRY), "{missing}");
    assert!(!denied.contains(ACTION_RETRY), "{denied}");

    let conflict = card(html, "Backlog");
    assert!(conflict.contains("Rebuild the summary first"), "{conflict}");
    assert!(conflict.contains(ACTION_RETRY), "{conflict}");

    let stale = card(html, "Forecast");
    assert!(stale.contains(">¥7.00<"), "{stale}");
    assert!(stale.contains("data-kxed-stale=\"true\""), "{stale}");
    assert!(
        stale.contains("May be out of date; updated <time"),
        "{stale}"
    );
    assert!(stale.contains(">2026-10-19 09:00 UTC</time>"), "{stale}");
}

#[tokio::test]
async fn refresh_keeps_the_last_reading_on_a_transient_failure_and_drops_it_when_denied() {
    let revenue = reading(
        "Revenue",
        Ok(WidgetData::new(10.0).with_updated_at(at(10, 0))),
    );
    let runtime = runtime(vec![revenue.clone()], open());
    let viewer = Viewer::authenticated("alice");
    let page = runtime.mount("/admin", None, viewer.clone()).await.unwrap();
    let html = settled(&runtime, &page, &viewer).await;
    assert!(card(&html, "Revenue").contains(">¥10.00<"), "{html}");
    let refresh = |id: &str, revision: u64| {
        message(
            &page,
            id,
            revision,
            vec![],
            vec![call(ACTION_REFRESH, vec![])],
        )
    };

    revenue.answer(Err(ResourceError::failed("timeout")));
    let timed_out = runtime
        .handle(refresh("timeout", 0), &viewer)
        .await
        .unwrap();
    assert_eq!(timed_out.error, None);
    let html = morphed(&timed_out);
    let kept = card(&html, "Revenue");
    assert!(kept.contains(">¥10.00<"), "{kept}");
    assert!(kept.contains("data-kxed-stale=\"true\""), "{kept}");
    assert!(kept.contains("May be out of date; updated <time"), "{kept}");
    assert!(kept.contains(">2026-10-19 10:00 UTC</time>"), "{kept}");

    revenue.answer(Err(ResourceError::unconfirmed("lost reply")));
    let unconfirmed = runtime
        .handle(refresh("unconfirmed", timed_out.revision), &viewer)
        .await
        .unwrap();
    let html = morphed(&unconfirmed);
    let kept = card(&html, "Revenue");
    assert!(kept.contains(">¥10.00<"), "{kept}");
    assert!(kept.contains("data-kxed-stale=\"true\""), "{kept}");

    revenue.answer(Err(ResourceError::denied("revoked")));
    let revoked = runtime
        .handle(refresh("revoked", unconfirmed.revision), &viewer)
        .await
        .unwrap();
    let html = morphed(&revoked);
    let denied = card(&html, "Revenue");
    assert!(denied.contains("data-state=\"forbidden\""), "{denied}");
    assert!(!denied.contains("¥10.00"), "{denied}");

    revenue.answer(Ok(WidgetData::new(20.0)));
    let restored = runtime
        .handle(refresh("restored", revoked.revision), &viewer)
        .await
        .unwrap();
    let html = morphed(&restored);
    let fresh = card(&html, "Revenue");
    assert!(fresh.contains(">¥20.00<"), "{fresh}");
    assert!(!fresh.contains("data-kxed-stale"), "{fresh}");
}
