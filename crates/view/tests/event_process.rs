#![forbid(unsafe_code)]

use kxed_view::{
    prelude::*,
    render::{
        DispatchOutcome, Event, EventPath, EventPathSegment, EventRegistry, intern_event_path,
        resolve_interned_event_path,
    },
};
use proptest::prelude::*;
use std::process::Command;

fn buttons(rows: &[u64], hit: Signal<u64>) -> impl View + '_ {
    view! {
        <section>
            @for key in rows key=*key {
                <button on:click=move || { hit.set(*key); }>{*key}</button>
            }
        </section>
    }
}

fn ids(html: &str) -> Vec<u32> {
    html.split("data-kx-on-click=\"")
        .skip(1)
        .map(|s| s.split_once('"').unwrap().0.parse().unwrap())
        .collect()
}

#[test]
fn collision_pair_keeps_identity_after_worker_handoff() {
    const TRANSFER: &str = "KXED_TEST_RENDERED_EVENT_ID";
    let mut rt = ScopedRuntime::new();
    with_runtime(&mut rt, || {
        let hit = signal(0u64);
        let transferred = std::env::var(TRANSFER).ok();
        if transferred.is_some() {
            let _ = buttons(&[71657], hit).render_to_string();
        }
        let rows = buttons(&[70501, 71657], hit);
        let rendered = ids(&rows.render_to_string());
        assert_eq!(rendered.len(), 2);
        assert_ne!(rendered[0], rendered[1]);
        assert_eq!(rendered, ids(&rows.snapshot().materialize_html()));
        if let Some(raw) = transferred {
            let mut fields = raw.split(',');
            let id = fields.next().unwrap().parse().unwrap();
            let registered = fields.next().unwrap().parse().unwrap();
            let snapshot: Vec<u8> = fields.map(|s| s.parse().unwrap()).collect();
            let registry = EventRegistry::restore_for_page(&snapshot, "page-a/v1").unwrap();
            let moved = buttons(&[71657, u64::MAX], hit);
            assert_eq!(
                moved.dispatch_registered_event(registered, &Event::click(), &registry),
                DispatchOutcome::Handled
            );
            assert_eq!(hit.get(), u64::MAX);
            hit.set(0);
            assert_eq!(
                rows.dispatch_event_checked(id, &Event::click()),
                DispatchOutcome::Handled
            );
            assert_eq!(hit.get(), 70501);
            hit.set(0);
            let remaining = buttons(&[71657], hit);
            assert_eq!(
                remaining.dispatch_event_checked(id, &Event::click()),
                DispatchOutcome::NotFound
            );
            assert_eq!(hit.get(), 0);
            return;
        }
        let mut registry = EventRegistry::new();
        let page = buttons(&[u64::MAX, 71657], hit);
        let registered = ids(&page
            .snapshot()
            .materialize_html_with_registry(&mut registry));
        let snapshot = registry.snapshot_for_page("page-a/v1").unwrap();
        let bytes = snapshot
            .iter()
            .map(u8::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "collision_pair_keeps_identity_after_worker_handoff",
                "--nocapture",
            ])
            .env(
                TRANSFER,
                format!("{},{},{bytes}", rendered[0], registered[0]),
            )
            .output()
            .unwrap();
        assert!(
            child.status.success(),
            "{} {}",
            String::from_utf8_lossy(&child.stdout),
            String::from_utf8_lossy(&child.stderr)
        );
        assert!(String::from_utf8_lossy(&child.stdout).contains("1 passed"));
    });
}

fn integer_path(slot_id: u32, key: u64, local_id: u32) -> EventPath {
    let mut path = EventPath {
        local_id,
        ..EventPath::default()
    };
    path.segments.push(EventPathSegment::Keyed {
        slot_id,
        key: ListKey::UInt(key),
    });
    path
}

proptest! {
    #[test]
    fn integer_rows_round_trip(slot in 0..16u32, key in 0..(1u64 << 21), local in 0..16u32) {
        let path = integer_path(slot, key, local);
        let id = intern_event_path(path.clone());
        prop_assert_eq!(resolve_interned_event_path(id), Some(path));
    }
}

#[test]
fn integer_row_fields_never_truncate_or_overlap() {
    let mut seen = std::collections::HashSet::new();
    for slot in [0, 15, 16] {
        for key in [0, (1 << 21) - 1, 1 << 21, u64::MAX] {
            for local in [0, 15, 16] {
                let path = integer_path(slot, key, local);
                let id = intern_event_path(path.clone());
                assert!(seen.insert(id));
                assert_eq!(resolve_interned_event_path(id), Some(path));
            }
        }
    }
}

#[test]
fn old_fingerprints_never_decode_as_row_numbers() {
    let mut rt = ScopedRuntime::new();
    with_runtime(&mut rt, || {
        let hit = signal(0u64);
        let rows = buttons(&[2545, 944294], hit);
        let _ = rows.render_to_string();
        assert_eq!(
            rows.dispatch_event_checked(3222169766, &Event::click()),
            DispatchOutcome::NotFound
        );
        assert_eq!(hit.get(), 0);
    });
}

#[test]
fn page_handoff_preserves_full_paths_and_rejects_another_generation() {
    let mut rt = ScopedRuntime::new();
    with_runtime(&mut rt, || {
        let hit = signal(0u64);
        let old = buttons(&[u64::MAX, 1090464], hit);
        let mut registry = EventRegistry::new();
        let rendered = ids(&old.snapshot().materialize_html_with_registry(&mut registry));
        let snapshot = registry.snapshot_for_page("page-a/v1").unwrap();
        assert!(registry.snapshot_for_page("").is_none());
        assert!(EventRegistry::restore_for_page(&snapshot, "page-b/v1").is_none());
        assert!(EventRegistry::restore_for_page(&snapshot, "page-a/v2").is_none());
        for end in 0..snapshot.len() {
            assert!(EventRegistry::restore_for_page(&snapshot[..end], "page-a/v1").is_none());
        }
        let mut extra = snapshot.clone();
        extra.push(0);
        assert!(EventRegistry::restore_for_page(&extra, "page-a/v1").is_none());
        let mut restored = EventRegistry::restore_for_page(&snapshot, "page-a/v1").unwrap();
        let reordered = buttons(&[1090464, u64::MAX], hit);
        let reversed = ids(&reordered
            .snapshot()
            .materialize_html_with_registry(&mut restored));
        assert_eq!(reversed, [rendered[1], rendered[0]]);
        assert_eq!(
            reordered.dispatch_registered_event(rendered[0], &Event::click(), &restored),
            DispatchOutcome::Handled
        );
        assert_eq!(hit.get(), u64::MAX);
        hit.set(0);
        let remaining = buttons(&[1090464], hit);
        let local = ids(&remaining.render_to_string())[0];
        for id in [local, rendered[0], 0] {
            assert_eq!(
                remaining.dispatch_registered_event(id, &Event::click(), &restored),
                DispatchOutcome::NotFound
            );
        }
        assert_eq!(hit.get(), 0);
    });
}

#[test]
fn colliding_string_paths_fail_closed_and_page_registry_preserves_both() {
    let mut rt = ScopedRuntime::new();
    with_runtime(&mut rt, || {
        let hit = signal(0);
        let keys = [("12003", 1), ("81194", 2)];
        let rows = view! {
            <section>
                @for row in &keys key=row.0 {
                    <button on:click=move || { hit.set(row.1); }>{row.0}</button>
                }
            </section>
        };
        let plain = ids(&rows.render_to_string());
        assert_eq!(plain.len(), 2);
        assert_eq!(plain[0], plain[1]);
        assert_eq!(ids(&rows.snapshot().materialize_html()), plain);
        assert_eq!(
            rows.dispatch_event_checked(plain[0], &Event::click()),
            DispatchOutcome::Ambiguous
        );
        let mut reg = EventRegistry::new();
        assert_eq!(
            rows.dispatch_event_in_registry(plain[0], &Event::click(), &reg),
            DispatchOutcome::Ambiguous
        );
        assert_eq!(hit.get(), 0);

        let mut buf = HtmlBuffer::new();
        let mut assets = AssetCollector::new();
        rows.render_to(&mut RenderSink::new(&mut buf, &mut assets).with_event_registry(&mut reg));
        let registered = ids(&buf.into_string());
        assert_eq!(
            registered,
            ids(&rows.snapshot().materialize_html_with_registry(&mut reg))
        );
        assert_ne!(registered[0], registered[1]);
        let snapshot = reg.snapshot_for_page("page").unwrap();
        let restored = EventRegistry::restore_for_page(&snapshot, "page").unwrap();
        for (i, &id) in registered.iter().enumerate() {
            assert_eq!(
                rows.dispatch_registered_event(id, &Event::click(), &restored),
                DispatchOutcome::Handled
            );
            assert_eq!(hit.get(), keys[i].1);
        }
    });
}
