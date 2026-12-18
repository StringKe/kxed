use kxed_view_core::block::{
    diff_blocks, BlockSnapshot, DiffScratch, DynamicSlot, KeyedItemSnapshot, ListKey,
    SnapshotRenderOp, WireTemplateId,
};
use kxed_view_core::cache::{CacheKey, ComponentCache, DepStore};
use kxed_view_core::render::{EventPath, EventPathSegment, EventRegistry};
use kxed_view_core::wire::PatchOp;
use proptest::prelude::*;

const SLOT: SnapshotRenderOp = SnapshotRenderOp::Slot {
    slot_id: 0,
    emit_anchors: true,
};

fn row(key: String, value: &str) -> BlockSnapshot {
    let mut content = BlockSnapshot::with_layout(WireTemplateId(2), 1, &[], &[SLOT]);
    content.push_slot(DynamicSlot::Text(value.into()));
    let mut page = BlockSnapshot::with_layout(WireTemplateId(1), 1, &[], &[SLOT]);
    page.push_slot(DynamicSlot::KeyedList(vec![KeyedItemSnapshot {
        key: ListKey::Str(key),
        html: String::new(),
        snapshot: content,
    }]));
    page
}

fn rcdata(statics: &'static [&'static str], text: &str, depth: u8) -> BlockSnapshot {
    use SnapshotRenderOp::{EnterRcdata, ExitRcdata, Static};

    let mut slot = DynamicSlot::Text(text.into());
    for _ in 0..depth {
        let mut inner = BlockSnapshot::with_layout(WireTemplateId(8), 1, &[], &[SLOT]);
        inner.push_slot(slot);
        slot = DynamicSlot::Component {
            html: String::new(),
            inner: Box::new(inner),
        };
    }
    let mut result = BlockSnapshot::with_layout(
        WireTemplateId(7),
        1,
        statics,
        &[Static(0), EnterRcdata, SLOT, ExitRcdata, Static(1)],
    );
    result.push_slot(slot);
    result
}

#[test]
fn integer_row_ids_resolve_in_a_fresh_worker_without_rendering_the_list() {
    use kxed_view_core::render::{intern_event_path, resolve_interned_event_path};
    use proptest::test_runner::TestRunner;
    use std::process::Command;

    const TRANSFER: &str = "KXED_TEST_INTEGER_ROW_IDS";
    let path = |slot_id, key, local_id| EventPath {
        segments: smallvec::smallvec![EventPathSegment::Keyed {
            slot_id,
            key: ListKey::UInt(key)
        }],
        local_id,
    };
    if let Ok(data) = std::env::var(TRANSFER) {
        let rows: Vec<(u32, u64, u32, u32)> = serde_json::from_str(&data).unwrap();
        for (slot, key, local, id) in rows {
            assert_eq!(
                resolve_interned_event_path(id),
                Some(path(slot, key, local))
            );
        }
        return;
    }

    let rows = prop::collection::vec((0u32..16, 0u64..1 << 21, 0u32..16), 1..24);
    let mut runner = TestRunner::new(ProptestConfig::with_cases(8));
    runner
        .run(&rows, |rows| {
            let transfer: Vec<_> = rows
                .into_iter()
                .map(|(slot, key, local)| {
                    (slot, key, local, intern_event_path(path(slot, key, local)))
                })
                .collect();
            let child = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "integer_row_ids_resolve_in_a_fresh_worker_without_rendering_the_list",
                    "--nocapture",
                ])
                .env(TRANSFER, serde_json::to_string(&transfer).unwrap())
                .output()
                .unwrap();
            prop_assert!(
                child.status.success(),
                "{}",
                String::from_utf8_lossy(&child.stderr)
            );
            prop_assert!(String::from_utf8_lossy(&child.stdout).contains("1 passed"));
            Ok(())
        })
        .unwrap();
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(96))]

    #[test]
    fn changed_raw_html_replaces_the_whole_frame_including_earlier_text(
        text in "[a-z中文🚀<>&]{0,32}",
        value in any::<u64>(),
    ) {
        const OPS: &[SnapshotRenderOp] = &[
            SLOT,
            SnapshotRenderOp::Slot { slot_id: 1, emit_anchors: true },
        ];
        let render = |label: &str, html: String| {
            let mut page = BlockSnapshot::with_layout(WireTemplateId(1), 2, &[], OPS);
            page.push_slot(DynamicSlot::Text(label.to_owned()));
            page.push_slot(DynamicSlot::RawHtml(html));
            page
        };
        let old = render("old", "<i>old</i>".into());
        let new = render(&text, format!("<b>{value}</b>"));
        let escaped = text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
        let html = format!("<!--kx:t-->{escaped}<!--/kx:t--><!--kx:t--><b>{value}</b><!--/kx:t-->");
        let mut scratch = DiffScratch::new();
        prop_assert_eq!(diff_blocks(&old, &new, &mut scratch), vec![PatchOp::FullSync { html }]);
        prop_assert!(diff_blocks(&new, &new, &mut scratch).is_empty());
    }

    #[test]
    fn old_and_new_keys_share_the_same_utf8_wire_limit(
        prefix in "[a-z中文🚀&%<>\\r\\n-]{0,16}",
        old_len in 252usize..=260,
        new_len in 252usize..=260,
    ) {
        let key = |bytes| format!("{prefix}{}", "x".repeat(bytes - prefix.len()));
        let old = row(key(old_len), "old");
        let new = row(key(new_len), "<changed>");
        let mut scratch = DiffScratch::new();
        prop_assert!(diff_blocks(&old, &old, &mut scratch).is_empty());
        let ops = diff_blocks(&old, &new, &mut scratch);
        if old_len.max(new_len) > 256 {
            let [PatchOp::ReplaceBlock { slot: 0, html }] = ops.as_slice() else {
                return Err(TestCaseError::fail(format!("expected block replacement, got {ops:?}")));
            };
            prop_assert_eq!(format!("<!--kx:b:0-->{html}<!--/kx:b:0-->"), new.materialize_html());
        } else {
            let keyed = matches!(ops.as_slice(), [PatchOp::KeyedList { slot: 0, ops }] if !ops.is_empty());
            prop_assert!(keyed);
        }
    }

    #[test]
    fn colliding_templates_still_materialize_nested_rcdata(
        text in "[a-z中文🚀<>&/!\\r\\n-]{0,48}",
        depth in 0u8..8,
    ) {
        let old = rcdata(&["<title>", "</title>"], &text, depth);
        let new = rcdata(&["<textarea>", "</textarea>"], &text, depth);
        let escaped = text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
        let html = format!("<textarea>{escaped}</textarea>");
        prop_assert_eq!(new.materialize_html(), html.as_str());
        let ops = diff_blocks(&old, &new, &mut DiffScratch::new());
        prop_assert_eq!(ops, vec![PatchOp::FullSync { html }]);
    }

    #[test]
    fn event_table_handoff_preserves_every_path_only_for_its_page(
        page in "[a-z中文🚀]{1,20}",
        rows in prop::collection::vec((any::<u32>(), any::<u64>(), any::<u32>()), 1..24),
        cut in any::<usize>(),
    ) {
        let mut registry = EventRegistry::new();
        let mut recorded = Vec::new();
        for (slot_id, key, local_id) in rows {
            let path = EventPath {
                segments: smallvec::smallvec![
                    EventPathSegment::Component { slot_id },
                    EventPathSegment::Keyed { slot_id, key: ListKey::UInt(key) },
                ],
                local_id,
            };
            recorded.push((registry.register(path.clone()), path));
        }
        let saved = registry.snapshot_for_page(&page).unwrap();
        let other = format!("{page}-next");
        prop_assert!(EventRegistry::restore_for_page(&saved, &other).is_none());
        prop_assert!(EventRegistry::restore_for_page(&saved[..cut % saved.len()], &page).is_none());
        let mut restored = EventRegistry::restore_for_page(&saved, &page).unwrap();
        for (id, path) in recorded.into_iter().rev() {
            prop_assert_eq!(restored.resolve(id), Some(&path));
            prop_assert_eq!(restored.register(path), id);
        }
        prop_assert_eq!(restored.snapshot_for_page(&page), Some(saved));
    }

    #[test]
    fn cache_observes_resets_even_when_versions_repeat(
        operations in prop::collection::vec((0u8..4, 0u64..8), 1..48),
    ) {
        let mut cache = ComponentCache::default();
        let store = DepStore::new(2);
        let mut expected = 1;
        let mut generation = 0;
        let mut read = |generation| {
            *cache.get_or_render(CacheKey::new(1, 1, 1), (), &store, |tracker| {
                (generation, tracker.track(0))
            })
        };
        prop_assert_eq!(read(generation), (generation, expected));
        for (action, version) in operations {
            match action {
                0 => { store.bump(0); expected += 1; }
                1 => { store.bump(1); }
                _ => {
                    generation += 1;
                    if action == 2 { expected = version; }
                    store.reset_all(expected);
                }
            }
            prop_assert_eq!(read(generation), (generation, expected));
        }
    }

    #[test]
    fn stores_with_identical_epochs_do_not_share_a_render(
        order in prop::collection::vec(0usize..3, 2..40),
        key in any::<u64>(),
    ) {
        let mut cache = ComponentCache::default();
        let stores = [DepStore::new(2), DepStore::new(2), DepStore::new(2)];
        for index in order {
            let value = cache.get_or_render(CacheKey::new(key, 1, 1), (), &stores[index], |tracker| {
                tracker.track(1);
                index
            });
            prop_assert_eq!(*value, index);
        }
    }
}
