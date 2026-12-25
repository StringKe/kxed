use super::support::{Render, update};
use crate::sdui::SchemaComponentExt;
use crate::sdui::table::query::{
    SortDirection, TableCapabilities, TableGroup, TableQuery, TableSort,
};
use crate::sdui::table::records::{MemoryRecords, RecordPage, RecordSource, list_input};
use crate::sdui::table::state::{TableEvent, TableState};
use crate::sdui::table::{Table, TextColumn};
use serde_json::{Value, json};
use std::sync::Arc;

fn keys(page: &RecordPage) -> Vec<&str> {
    page.records().iter().map(|r| r.key()).collect()
}

fn default_sorted_state() -> TableState {
    let rows = vec![
        json!({"id": 1, "name": "Beta", "created_at": "2026-01-01T10:00:00Z"}),
        json!({"id": 2, "name": "Alpha", "created_at": "2026-01-02T10:00:00Z"}),
    ];
    let caps = TableCapabilities::new().sortable(["created_at", "name", "id"]);
    let mut state = TableState::new("items", Arc::new(MemoryRecords::new(rows)))
        .default_sort_desc("created_at")
        .declare(caps);
    state.read_location("/items", None);
    state
}

#[test]
fn default_sort_desc_click_cycle_flips_and_restores_clean_url() {
    let mut state = default_sorted_state();
    assert_eq!(
        state.query().sorts(),
        &[TableSort::descending("created_at")]
    );
    // 默认 created_at DESC 下，首次点击默认列切升序而不是清空。
    assert_eq!(
        state.sort_url("created_at"),
        "/items?items_sort=created_at&items_dir=asc"
    );
    // 点击他列走 Asc -> Desc -> 回到默认排序（干净 URL）。
    assert_eq!(
        state.sort_url("name"),
        "/items?items_sort=name&items_dir=asc"
    );

    let target = state.field_target("sort");
    assert_eq!(
        state.apply_event(&update(&target, json!("created_at"))),
        TableEvent::Reload
    );
    assert_eq!(state.query().sorts(), &[TableSort::ascending("created_at")]);
    assert_eq!(state.sort_url("created_at"), "/items");

    state.apply_event(&update(&target, json!("created_at")));
    assert_eq!(
        state.query().sorts(),
        &[TableSort::descending("created_at")]
    );
    assert_eq!(state.url_for(state.query()), "/items");

    // 切换他列：name ASC -> name DESC -> 恢复默认 created_at DESC。
    state.apply_event(&update(&target, json!("name")));
    assert_eq!(state.query().sorts(), &[TableSort::ascending("name")]);
    state.apply_event(&update(&target, json!("name")));
    assert_eq!(state.query().sorts(), &[TableSort::descending("name")]);
    assert_eq!(state.sort_url("name"), "/items");
    state.apply_event(&update(&target, json!("name")));
    assert_eq!(
        state.query().sorts(),
        &[TableSort::descending("created_at")]
    );

    // 手写空串 URL 仍显式清空默认排序。
    state.read_location("/items", Some("items_sort="));
    assert!(state.query().sorts().is_empty());
    assert_eq!(state.url_for(state.query()), "/items?items_sort=");
}

#[test]
fn multi_sort_with_default_sort_flips_and_falls_back_cleanly() {
    let mut state = default_sorted_state();
    let target = state.field_target("sort");

    // 仅默认排序时 Shift+点击默认列翻转方向而非删空。
    assert_eq!(
        state.multi_sort_url("created_at"),
        "/items?items_sort=created_at&items_dir=asc"
    );
    state.apply_event(&update(&target, json!({"$multi": "created_at"})));
    assert_eq!(state.query().sorts(), &[TableSort::ascending("created_at")]);
    state.apply_event(&update(&target, json!({"$multi": "created_at"})));
    assert_eq!(
        state.query().sorts(),
        &[TableSort::descending("created_at")]
    );

    // Shift+点击他列追加次排序，再三态移除回到默认。
    state.apply_event(&update(&target, json!({"$multi": "name"})));
    assert_eq!(
        state.query().sorts(),
        &[
            TableSort::descending("created_at"),
            TableSort::ascending("name")
        ]
    );
    state.apply_event(&update(&target, json!({"$multi": "name"})));
    assert_eq!(
        state.query().sorts(),
        &[
            TableSort::descending("created_at"),
            TableSort::descending("name")
        ]
    );
    assert_eq!(state.multi_sort_url("name"), "/items");
    state.apply_event(&update(&target, json!({"$multi": "name"})));
    assert_eq!(
        state.query().sorts(),
        &[TableSort::descending("created_at")]
    );
}

#[test]
fn multi_column_default_sorts_and_without_default_sort_apis_work() {
    let caps = TableCapabilities::new().sortable(["created_at", "id", "name"]);
    let mut state = TableState::new("items", Arc::new(MemoryRecords::new([])))
        .default_sorts([
            TableSort::descending("created_at"),
            TableSort::descending("id"),
        ])
        .declare(caps.clone());
    state.read_location("/items", None);
    let target = state.field_target("sort");
    state.apply_event(&update(&target, json!("name")));
    state.apply_event(&update(&target, json!("name")));
    state.apply_event(&update(&target, json!("name")));
    assert_eq!(
        state.query().sorts(),
        &[
            TableSort::descending("created_at"),
            TableSort::descending("id")
        ]
    );

    // without_default_sort 标记禁止注入，且三态清空后与 URL 解码保持一致。
    let mut disabled = TableState::new("items", Arc::new(MemoryRecords::new([])))
        .default_sort_desc("created_at")
        .without_default_sort()
        .declare(caps);
    assert!(disabled.defaults().is_default_sort_disabled());
    assert!(disabled.query().is_default_sort_disabled());
    disabled.read_location("/items", None);
    assert!(disabled.matches_location());

    let sort_target = disabled.field_target("sort");
    disabled.apply_event(&update(&sort_target, json!("name")));
    assert!(!disabled.query().is_default_sort_disabled());
    disabled.apply_event(&update(&sort_target, json!("name")));
    disabled.apply_event(&update(&sort_target, json!("name")));
    assert!(disabled.query().sorts().is_empty());
    assert!(disabled.matches_location());

    // set_defaults 原地更新默认查询，空白列名被忽略。
    let mut fresh = TableState::new("items", Arc::new(MemoryRecords::new([])))
        .default_sort("   ", SortDirection::Descending);
    assert!(fresh.defaults().sorts().is_empty());
    fresh.set_defaults(TableQuery::new().with_sort(TableSort::ascending("name")));
    assert_eq!(fresh.defaults().sorts(), &[TableSort::ascending("name")]);
    assert_eq!(fresh.query().sorts(), &[TableSort::ascending("name")]);
}

#[test]
fn apply_sort_security_and_noop_direction_do_not_corrupt_state() {
    let mut state = default_sorted_state();
    state.read_location("/items", Some("items_page=3"));
    assert_eq!(state.query().page(), 3);

    // 非空数组全为未授权列时保留原排序、不重置分页、返回 Unchanged。
    let sort_target = state.field_target("sort");
    assert_eq!(
        state.apply_event(&update(&sort_target, json!(["secret:asc", "hidden:desc"]))),
        TableEvent::Unchanged
    );
    assert_eq!(
        state.query().sorts(),
        &[TableSort::descending("created_at")]
    );
    assert_eq!(state.query().page(), 3);

    // 同方向 apply_direction 不重置分页、返回 Unchanged。
    let dir_target = state.field_target("dir");
    assert_eq!(
        state.apply_event(&update(&dir_target, json!("desc"))),
        TableEvent::Unchanged
    );
    assert_eq!(state.query().page(), 3);

    // 反方向 apply_direction 生效并重置分页。
    assert_eq!(
        state.apply_event(&update(&dir_target, json!("asc"))),
        TableEvent::Reload
    );
    assert_eq!(state.query().sorts(), &[TableSort::ascending("created_at")]);
    assert_eq!(state.query().page(), 1);

    // 空数组显式清空排序。
    assert_eq!(
        state.apply_event(&update(&sort_target, json!([]))),
        TableEvent::Reload
    );
    assert!(state.query().sorts().is_empty());

    // set_sort 过滤空白列名。
    let mut q = TableQuery::new().with_page(4);
    q.set_sort(Some(TableSort::ascending("   ")));
    assert!(q.sorts().is_empty());
    assert_eq!(q.page(), 4);
}

#[test]
fn sort_url_template_matches_table_state_and_omits_empty_cursor() {
    let caps = TableCapabilities::new()
        .global_search()
        .sortable(["created_at", "name", "id"])
        .filters(["status"]);
    let mut state = TableState::new("orders", Arc::new(MemoryRecords::new([])))
        .with_defaults(
            TableQuery::new()
                .cursor_pagination()
                .with_sort(TableSort::descending("created_at")),
        )
        .declare(caps);
    state.read_location(
        "/orders",
        Some("tab=all&orders_search=abc&orders_f_status=open&orders_cursor=tok1"),
    );

    let tpl = state.sort_url_template();
    for col in ["created_at", "name", "id"] {
        let single = tpl.sort_url(state.query(), state.defaults(), col);
        let multi = tpl.multi_sort_url(state.query(), state.defaults(), col);
        assert_eq!(single, state.sort_url(col));
        assert_eq!(multi, state.multi_sort_url(col));
        assert!(!single.contains("orders_cursor="), "{single}");
        assert!(!multi.contains("orders_cursor="), "{multi}");
    }
}

#[test]
fn procedure_list_input_serializes_all_multi_sorts() {
    let query = TableQuery::new().with_sorts([
        TableSort::descending("created_at"),
        TableSort::ascending("name"),
        TableSort::descending("id"),
    ]);
    let input = list_input(&query);
    assert_eq!(
        input.get("sort"),
        Some(&json!([
            {"column": "created_at", "direction": "desc"},
            {"column": "name", "direction": "asc"},
            {"column": "id", "direction": "desc"},
        ]))
    );
}

#[test]
fn sortable_header_renders_localized_aria_label_with_priority() {
    let mut state = default_sorted_state();
    state.read_location("/items", Some("items_sort=created_at:desc,name:asc"));
    let table = Table::make(&state)
        .column(TextColumn::make("created_at").label("Created").sortable())
        .column(TextColumn::make("name").label("Name").sortable());

    let en_html = table.render_schema_to_string(&Render::empty().ctx());
    assert!(
        en_html.contains(
            "aria-label=\"Created (sorted descending, priority 1; Shift+click for multi-sort)\""
        ),
        "{en_html}"
    );
    assert!(
        en_html.contains(
            "aria-label=\"Name (sorted ascending, priority 2; Shift+click for multi-sort)\""
        ),
        "{en_html}"
    );

    let zh = crate::sdui::i18n::Locale::parse("zh-CN").unwrap();
    let zh_render = Render::empty();
    let zh_html = table.render_schema_to_string(&zh_render.ctx().with_language(&zh, None));
    assert!(
        zh_html.contains("aria-label=\"Created（当前第 1 级降序；Shift+点击可组合排序）\""),
        "{zh_html}"
    );
}

#[tokio::test]
async fn memory_records_sorts_exact_ints_timestamps_nulls_unicode_and_top_k() {
    // 1. 精确 64 位大整数（> 2^53）与混合整数/浮点（含 -0.0 / -5.0）。
    let big_rows = vec![
        json!({"id": "c", "n": 9_007_199_254_740_994_i64}),
        json!({"id": "a", "n": 9_007_199_254_740_992_i64}),
        json!({"id": "b", "n": 9_007_199_254_740_993_i64}),
        json!({"id": "neg_f", "n": -5.5}),
        json!({"id": "neg_i", "n": -5}),
        json!({"id": "neg_i_f", "n": -5.0}),
    ];
    let big_page = MemoryRecords::new(big_rows)
        .load(&TableQuery::new().with_sort(TableSort::ascending("n")))
        .await
        .unwrap();
    assert_eq!(
        keys(&big_page),
        ["neg_f", "neg_i", "neg_i_f", "a", "b", "c"]
    );

    // 2. RFC-3339 混合小数秒与时区偏移。
    let ts_rows = vec![
        json!({"id": "frac", "ts": "2026-09-05T11:22:33.500Z"}),
        json!({"id": "tz_early", "ts": "2026-09-05T15:00:00+04:00"}),
        json!({"id": "exact", "ts": "2026-09-05T11:22:33Z"}),
        json!({"id": "tz_late", "ts": "2026-09-05T20:00:00+08:00"}),
    ];
    let ts_page = MemoryRecords::new(ts_rows)
        .load(&TableQuery::new().with_sort(TableSort::ascending("ts")))
        .await
        .unwrap();
    assert_eq!(keys(&ts_page), ["tz_early", "exact", "frac", "tz_late"]);

    // 3. 缺失字段与显式 null 等价（页码分页与游标分页一致）。
    let null_rows = vec![
        json!({"id": 1, "v": "b"}),
        json!({"id": 2}),
        json!({"id": 3, "v": null}),
        json!({"id": 4, "v": "a"}),
    ];
    let source = MemoryRecords::new(null_rows);
    let paged = source
        .load(&TableQuery::new().with_sort(TableSort::ascending("v")))
        .await
        .unwrap();
    let cursored = source
        .load(
            &TableQuery::new()
                .cursor_pagination()
                .with_sort(TableSort::ascending("v")),
        )
        .await
        .unwrap();
    assert_eq!(keys(&paged), ["2", "3", "4", "1"]);
    assert_eq!(keys(&cursored), ["2", "3", "4", "1"]);

    // 4. Unicode 大小写无关排序（零分配路径）。
    let uni_rows = vec![
        json!({"id": "1", "s": "beta"}),
        json!({"id": "2", "s": "Äpfel"}),
        json!({"id": "3", "s": "alpha"}),
        json!({"id": "4", "s": "äpfel"}),
    ];
    let uni_page = MemoryRecords::new(uni_rows)
        .load(&TableQuery::new().with_sort(TableSort::ascending("s")))
        .await
        .unwrap();
    assert_eq!(keys(&uni_page), ["3", "1", "2", "4"]);

    // 5. Top-K 局部排序（200 行取第 1 页 10 条）与全量排序一致，且保持平局稳定性。
    let many: Vec<Value> = (0..200)
        .map(|i| json!({"id": i, "bucket": i % 7, "score": (200 - i) % 13}))
        .collect();
    let many_source = MemoryRecords::new(many);
    let top_page = many_source
        .load(
            &TableQuery::new()
                .with_sorts([
                    TableSort::descending("score"),
                    TableSort::ascending("bucket"),
                ])
                .with_per_page(10),
        )
        .await
        .unwrap();
    let full_page = many_source
        .load(
            &TableQuery::new()
                .with_sorts([
                    TableSort::descending("score"),
                    TableSort::ascending("bucket"),
                ])
                .with_per_page(100),
        )
        .await
        .unwrap();
    assert_eq!(keys(&top_page), &keys(&full_page)[..10]);
    assert_eq!(top_page.total(), Some(200));

    // 6. 单趟 group + multi-sort 一致性。
    let grouped = MemoryRecords::new([
        json!({"id": 1, "team": "b", "rank": 2, "name": "z"}),
        json!({"id": 2, "team": "a", "rank": 1, "name": "b"}),
        json!({"id": 3, "team": "a", "rank": 1, "name": "a"}),
        json!({"id": 4, "team": "a", "rank": 2, "name": "c"}),
    ])
    .load(
        &TableQuery::new()
            .with_group(TableGroup::ascending("team"))
            .with_sorts([TableSort::descending("rank"), TableSort::ascending("name")]),
    )
    .await
    .unwrap();
    assert_eq!(keys(&grouped), ["4", "3", "2", "1"]);
}

#[tokio::test]
async fn memory_records_cursor_dedups_key_and_isolates_tab_and_tree_context() {
    let source = MemoryRecords::new([
        json!({"id": 1, "parent_id": null, "name": "r1"}),
        json!({"id": 2, "parent_id": null, "name": "r2"}),
        json!({"id": 3, "parent_id": null, "name": "r3"}),
    ]);
    let base = TableQuery::new()
        .cursor_pagination()
        .with_per_page(2)
        .with_sort(TableSort::descending("id"));
    let first = source.load(&base).await.unwrap();
    assert_eq!(keys(&first), ["3", "2"]);
    let next_token = first.cursors().unwrap().next().unwrap().to_string();

    let mut second_q = base.clone();
    second_q.set_cursor(Some(next_token.clone()));
    let second = source.load(&second_q).await.unwrap();
    assert_eq!(keys(&second), ["1"]);

    // 切换 tab 或 tree_parent 后旧游标失效。
    let mut tab_changed = base.clone().with_tab("archived");
    tab_changed.set_cursor(Some(next_token.clone()));
    assert!(source.load(&tab_changed).await.is_err());

    let mut tree_changed = base.with_tree("parent_id");
    tree_changed.set_cursor(Some(next_token));
    assert!(source.load(&tree_changed).await.is_err());
}
