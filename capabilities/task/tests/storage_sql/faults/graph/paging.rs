use super::super::FaultStore;
use crate::graph_service::settle::settle_while_progressing;
use crate::graph_service::support::{result, single_slot, Batch, Fold, Host};
use crate::support::DatabaseFixture;
use kxed_task::storage::MAX_STORE_CLAIM_BATCH;
use kxed_task::{InstanceTrigger, TaskOptions, TaskOutcome};
use std::sync::atomic::Ordering;
use std::time::Duration;

/// 单执行槽串行跑 130 个 child，总耗时随共享库负载线性增长；只在 child 完成数停止增长时判定挂起。
#[tokio::test]
async fn map_reports_read_bounded_pages_without_omitting_children() {
    for count in [0_u8, 8, 130] {
        let fixture = DatabaseFixture::new().await;
        let store = FaultStore::new(fixture.store.clone());
        let mut settings = single_slot();
        settings.graph_per_root_children = usize::from(count).max(8);
        let host = Host::new(store.clone(), 1, settings).await;
        let task = host
            .service
            .submit(
                Batch {
                    children: count,
                    failures: 0,
                    seal: true,
                },
                InstanceTrigger::Now,
                TaskOptions::default().with_max_result(512),
            )
            .await
            .unwrap();
        let children = host.children.clone();
        let outcome = settle_while_progressing(&[task], Duration::from_secs(10), || {
            children.finished.load(Ordering::Acquire)
        })
        .await
        .remove(0);
        let TaskOutcome::Succeeded(report) = outcome.as_ref() else {
            panic!("{outcome:?}");
        };
        assert_eq!(
            (report.accepted, report.succeeded, report.attempts),
            (u32::from(count), u32::from(count), u32::from(count))
        );
        assert_eq!(
            host.children.finished.load(Ordering::Acquire),
            usize::from(count)
        );
        host.service.shutdown().await.unwrap();
        let reads = store.graph_reads.lock().unwrap();
        assert!(reads
            .iter()
            .all(|(_, limit)| (1..=MAX_STORE_CLAIM_BATCH).contains(limit)));
        assert!(
            reads.len() <= usize::from(count).div_ceil(MAX_STORE_CLAIM_BATCH) + 1,
            "{reads:?}"
        );
        assert_eq!(reads[0].0, None);
        if count > 0 {
            assert_eq!(reads.last().unwrap().0, Some(u32::from(count) - 1));
        }
    }
}

#[tokio::test]
async fn reducer_consumes_prefetched_children_in_emission_order() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    let host = Host::new(store.clone(), 1, single_slot()).await;
    let task = host
        .service
        .submit(
            Fold::new(8),
            InstanceTrigger::Now,
            TaskOptions::default().with_max_result(512),
        )
        .await
        .unwrap();
    let outcome = result(&task).await;
    let TaskOutcome::Succeeded(summary) = outcome.as_ref() else {
        panic!("{outcome:?}");
    };
    assert_eq!(
        summary.children,
        (0..8)
            .map(|ordinal| (ordinal.to_string(), 1, 1))
            .collect::<Vec<_>>()
    );
    assert_eq!(host.children.finished.load(Ordering::Acquire), 8);
    host.service.shutdown().await.unwrap();
    assert_eq!(store.graph_reads.lock().unwrap().len(), 2);
}
