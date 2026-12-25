use crate::cron_catalog_scenario::{all_ids, declare, every_page, idle_host, merged};
use crate::names::{Before, Renamed};
use kxed_runtime::task::TaskSpec;
use kxed_runtime::task::storage::TaskStore;
use std::sync::Arc;

/// 带别名声明（`aliases`）的 Task 接管对应别名下的既有计划：按主名或别名查询均返回同一组计划，`task` 列统一显示主名。
pub async fn schedules_stored_under_an_alias_belong_to_the_renamed_declaration(
    writer: Arc<dyn TaskStore>,
    reader: Arc<dyn TaskStore>,
) {
    let before = idle_host(writer, 1).await;
    before.service.register_normal::<Before>().unwrap();
    let aliased = declare(&before.service, 0..2, Before(1)).await;
    before.service.shutdown().await.unwrap();

    let after = idle_host(reader, 2).await;
    after.service.register_normal::<Renamed>().unwrap();
    let service = &after.service;
    let fresh = declare(service, [7], Renamed(2)).await;
    let expected = merged([&aliased, &fresh]);
    for task in [Some(Renamed::NAME), Some(Before::NAME)] {
        let pages = every_page(service, task, 2).await;
        assert_eq!(all_ids(&pages), expected, "{task:?}");
        let rows = pages.iter().flat_map(|page| &page.rows);
        assert!(
            rows.into_iter()
                .all(|row| row.task == Renamed::NAME && row.declared)
        );
    }
    let every = every_page(service, None, 256).await;
    let renamed = every[0]
        .rows
        .iter()
        .filter(|row| expected.contains(&row.info.id));
    assert!(
        renamed
            .into_iter()
            .all(|row| row.task == Renamed::NAME && row.declared)
    );
    let named = service
        .cron_schedules_by_name(Renamed::NAME, None, 256)
        .await
        .unwrap();
    let named: Vec<_> = named.iter().map(|info| info.id).collect();
    assert_eq!(named, expected);
    assert_eq!(
        service
            .cron_schedules_by_name(Before::NAME, None, 1)
            .await
            .unwrap()
            .len(),
        1
    );
    after.service.shutdown().await.unwrap();
}
