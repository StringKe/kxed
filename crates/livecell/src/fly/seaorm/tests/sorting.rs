//! 多列排序、主键去重与 SQL 性能回归测试（非空游标无 `IS NULL`、行值比较、`Simple` 跳 `COUNT(*)`、扁平 `COUNT(*)`）。

use super::cursor::keys;
use super::*;
use crate::sdui::table::PaginationMode;
use crate::sdui::{TableQuery, TableSort};
use std::sync::Mutex;

pub(super) async fn multi_sort_dedup_and_sql_perf(db: &DatabaseConnection) {
    let statements = Arc::new(Mutex::new(Vec::new()));
    let captured = statements.clone();
    let mut measured = db.clone();
    measured.set_metric_callback(move |info| {
        assert!(!info.failed, "SQL failed: {}", info.statement.sql);
        captured.lock().unwrap().push(info.statement.sql.clone());
    });

    // 允许按主键 `id` 排序，验证主键去重与单列/多列 SQL 形状。
    let store = SeaOrmStore::<note::Entity>::new(
        measured,
        [
            ColumnRule::new(note::Column::Id).sortable(),
            ColumnRule::new(note::Column::DisplayName)
                .writable()
                .sortable()
                .groupable(),
            ColumnRule::new(note::Column::Score).writable().sortable(),
            ColumnRule::new(note::Column::OptionalTag)
                .writable()
                .sortable(),
        ],
        |viewer| async move {
            Ok(DataScope::tenant(
                note::Column::TenantId,
                viewer.tenant().unwrap(),
            ))
        },
        |record: &note::Model| json!({"displayName": record.display_name, "score": record.score}),
    )
    .unwrap();

    let member = viewer("multi-sort-sql");
    let mut ids = Vec::new();
    for (name, score) in [("A", 10), ("A", 30), ("A", 30), ("B", 20), ("B", 5)] {
        ids.push(
            store
                .create(&member, &json!({"displayName": name, "score": score}))
                .await
                .unwrap()
                .to_string(),
        );
    }

    // 1. 多列排序（displayName ASC, score DESC -> tiebreaker id DESC）同时验证 page 与 cursor 一致。
    // id 递增：ids[2] > ids[1]，相同 ("A", 30) 按 id DESC 排，所以 2 在 1 前。
    let expected_multi = [2, 1, 0, 3, 4].map(|i| ids[i].clone());
    let multi_page_query = TableQuery::new()
        .with_sorts([
            TableSort::ascending("displayName"),
            TableSort::descending("score"),
        ])
        .with_per_page(10);
    statements.lock().unwrap().clear();
    let page = store.list(&member, &multi_page_query).await.unwrap();
    assert_eq!(keys(&page), expected_multi);
    assert_eq!(page.total(), Some(5));
    let executed = statements.lock().unwrap().clone();
    assert_eq!(executed.len(), 2, "{executed:?}");
    let count_sql = executed[0].to_uppercase();
    assert!(count_sql.contains("COUNT(*)"), "{count_sql}");
    assert!(
        !count_sql.contains("FROM (SELECT"),
        "COUNT 应为扁平查询: {count_sql}"
    );
    assert!(
        !count_sql.contains("ORDER BY"),
        "COUNT 不得带 ORDER BY: {count_sql}"
    );

    let mut multi_cursor_query = multi_page_query
        .clone()
        .cursor_pagination()
        .with_per_page(2);
    let mut walked = Vec::new();
    loop {
        statements.lock().unwrap().clear();
        let p = store.list(&member, &multi_cursor_query).await.unwrap();
        let sqls = statements.lock().unwrap().clone();
        assert_eq!(sqls.len(), 1, "{sqls:?}");
        assert!(
            !sqls[0].to_uppercase().contains("IS NULL"),
            "非空列游标排序不得生成 IS NULL 表达式: {}",
            sqls[0]
        );
        walked.extend(keys(&p));
        let Some(next) = p.cursors().unwrap().next().map(str::to_string) else {
            break;
        };
        multi_cursor_query.set_cursor(Some(next));
        assert!(walked.len() <= 5);
    }
    assert_eq!(walked, expected_multi);

    // 2. 非空同向多列游标（score DESC + tiebreaker id DESC）第二页走行值比较且不含 IS NULL。
    let mut tuple_query = TableQuery::new()
        .with_sort(TableSort::descending("score"))
        .cursor_pagination()
        .with_per_page(2);
    let p1 = store.list(&member, &tuple_query).await.unwrap();
    assert_eq!(keys(&p1), [ids[2].clone(), ids[1].clone()]);
    tuple_query.set_cursor(p1.cursors().unwrap().next().map(str::to_string));
    statements.lock().unwrap().clear();
    let p2 = store.list(&member, &tuple_query).await.unwrap();
    assert_eq!(keys(&p2), [ids[3].clone(), ids[0].clone()]);
    let sqls = statements.lock().unwrap().clone();
    assert_eq!(sqls.len(), 1, "{sqls:?}");
    let upper = sqls[0].to_uppercase();
    assert!(!upper.contains("IS NULL"), "{upper}");
    assert!(
        upper.contains(") < ("),
        "同向非空多列游标应使用行值比较: {upper}"
    );

    // 3. 按主键 id DESC 排序：不重复追加主键 ORDER BY，游标翻页往返准确。
    let mut pk_query = TableQuery::new()
        .with_sort(TableSort::descending("id"))
        .cursor_pagination()
        .with_per_page(2);
    statements.lock().unwrap().clear();
    let pk1 = store.list(&member, &pk_query).await.unwrap();
    assert_eq!(keys(&pk1), [ids[4].clone(), ids[3].clone()]);
    let pk_sql = statements.lock().unwrap()[0].clone();
    let order_clause = pk_sql
        .split_once("ORDER BY")
        .map(|(_, tail)| tail)
        .expect("ORDER BY");
    assert_eq!(
        order_clause.matches("id").count(),
        1,
        "主键排序不得重复追加 id: {order_clause}"
    );
    pk_query.set_cursor(pk1.cursors().unwrap().next().map(str::to_string));
    let pk2 = store.list(&member, &pk_query).await.unwrap();
    assert_eq!(keys(&pk2), [ids[2].clone(), ids[1].clone()]);
    pk_query.set_cursor(pk2.cursors().unwrap().previous().map(str::to_string));
    let back = store.list(&member, &pk_query).await.unwrap();
    assert_eq!(keys(&back), keys(&pk1));

    // 4. PaginationMode::Simple 跳过 COUNT(*)，用 limit+1 准确判定 has_more。
    statements.lock().unwrap().clear();
    let simple_p1 = store
        .list(
            &member,
            &TableQuery::new()
                .with_pagination_mode(PaginationMode::Simple)
                .with_sort(TableSort::descending("id"))
                .with_per_page(3)
                .with_page(1),
        )
        .await
        .unwrap();
    assert_eq!(simple_p1.total(), None);
    assert!(simple_p1.has_more());
    assert_eq!(
        keys(&simple_p1),
        [ids[4].clone(), ids[3].clone(), ids[2].clone()]
    );
    let simple_sqls = statements.lock().unwrap().clone();
    assert_eq!(
        simple_sqls.len(),
        1,
        "Simple 分页只执行一次数据查询: {simple_sqls:?}"
    );
    assert!(!simple_sqls[0].to_uppercase().contains("COUNT("));

    let simple_p2 = store
        .list(
            &member,
            &TableQuery::new()
                .with_pagination_mode(PaginationMode::Simple)
                .with_sort(TableSort::descending("id"))
                .with_per_page(3)
                .with_page(2),
        )
        .await
        .unwrap();
    assert_eq!(simple_p2.total(), None);
    assert!(!simple_p2.has_more());
    assert_eq!(keys(&simple_p2), [ids[1].clone(), ids[0].clone()]);

    // 5. SeaOrmStore::with_default_sort_desc 在 page / Simple / cursor 下统一生效，且可被显式排序或禁用覆写。
    let defaulted = store.clone().with_default_sort_desc(note::Column::Score);
    let expected_score_desc = [
        ids[2].clone(),
        ids[1].clone(),
        ids[3].clone(),
        ids[0].clone(),
        ids[4].clone(),
    ];
    let def_page = defaulted.list(&member, &TableQuery::new()).await.unwrap();
    assert_eq!(keys(&def_page), expected_score_desc);

    statements.lock().unwrap().clear();
    let def_simple = defaulted
        .list(
            &member,
            &TableQuery::new()
                .with_pagination_mode(PaginationMode::Simple)
                .with_per_page(2),
        )
        .await
        .unwrap();
    assert_eq!(keys(&def_simple), &expected_score_desc[..2]);
    assert!(def_simple.has_more());
    assert!(
        !statements.lock().unwrap()[0]
            .to_uppercase()
            .contains("COUNT(")
    );

    let mut def_cursor = TableQuery::new().cursor_pagination().with_per_page(2);
    let mut def_walked = Vec::new();
    loop {
        statements.lock().unwrap().clear();
        let p = defaulted.list(&member, &def_cursor).await.unwrap();
        let sql = statements.lock().unwrap()[0].to_uppercase();
        assert!(!sql.contains("IS NULL"), "{sql}");
        if def_cursor.cursor().is_some() {
            assert!(sql.contains(") < ("), "默认排序游标应走同向行值比较: {sql}");
        }
        def_walked.extend(keys(&p));
        let Some(next) = p.cursors().unwrap().next().map(str::to_string) else {
            break;
        };
        def_cursor.set_cursor(Some(next));
    }
    assert_eq!(def_walked, expected_score_desc);

    let override_asc = defaulted
        .list(
            &member,
            &TableQuery::new().with_sort(TableSort::ascending("score")),
        )
        .await
        .unwrap();
    assert_eq!(
        keys(&override_asc),
        [
            ids[4].clone(),
            ids[0].clone(),
            ids[3].clone(),
            ids[1].clone(),
            ids[2].clone()
        ]
    );
    let disabled = defaulted
        .list(&member, &TableQuery::new().without_default_sort())
        .await
        .unwrap();
    assert_eq!(keys(&disabled), ids);

    // 6. SeaOrmStore::paginate_query 支持 PaginationMode::Simple 跳过 COUNT(*) 并正确返回 has_more。
    let base_select = {
        use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QueryOrder};
        note::Entity::find()
            .filter(note::Column::TenantId.eq("multi-sort-sql"))
            .order_by_desc(note::Column::Id)
    };
    let project = |model: &note::Model| {
        Ok(crate::sdui::Record::new(
            model.id.to_string(),
            json!({"id": model.id, "displayName": model.display_name}),
        ))
    };
    let mut measured_pg = db.clone();
    let pg_sqls = Arc::new(Mutex::new(Vec::new()));
    let pg_captured = pg_sqls.clone();
    measured_pg.set_metric_callback(move |info| {
        pg_captured.lock().unwrap().push(info.statement.sql.clone());
    });
    let pq1 = SeaOrmStore::<note::Entity>::paginate_query(
        &measured_pg,
        base_select.clone(),
        &TableQuery::new()
            .with_pagination_mode(PaginationMode::Simple)
            .with_per_page(3)
            .with_page(1),
        project,
    )
    .await
    .unwrap();
    assert_eq!(pq1.total(), None);
    assert!(pq1.has_more());
    assert_eq!(keys(&pq1), [ids[4].clone(), ids[3].clone(), ids[2].clone()]);
    let ran = pg_sqls.lock().unwrap().clone();
    assert_eq!(
        ran.len(),
        1,
        "paginate_query Simple 模式不应发 COUNT(*): {ran:?}"
    );
    assert!(!ran[0].to_uppercase().contains("COUNT("));

    let pq2 = SeaOrmStore::<note::Entity>::paginate_query(
        &measured_pg,
        base_select,
        &TableQuery::new()
            .with_pagination_mode(PaginationMode::Simple)
            .with_per_page(3)
            .with_page(2),
        project,
    )
    .await
    .unwrap();
    assert_eq!(pq2.total(), None);
    assert!(!pq2.has_more());
    assert_eq!(keys(&pq2), [ids[1].clone(), ids[0].clone()]);
}
