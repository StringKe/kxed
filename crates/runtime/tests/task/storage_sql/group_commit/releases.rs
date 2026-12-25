use super::{TaskStore, claim, leases, row_lock_fixture, store};
use futures_util::future::join_all;
use std::collections::HashSet;

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_DATABASE_URL (PostgreSQL, MySQL or TiDB)"]
async fn a_partial_release_reports_only_valid_fences_and_keeps_the_rest() {
    for size in [2, 7, 18] {
        let fixture = row_lock_fixture().await;
        let store = store(&fixture, 2).await;
        let original = leases(&store, size).await;
        let mut requests = original.clone();
        for (index, request) in requests.iter_mut().enumerate() {
            match index % 5 {
                0 => request.incarnation = original[(index + 1) % size].incarnation,
                1 | 4 => {}
                2 => request.owner[0] ^= 1,
                _ => request.generation += 1,
            }
        }
        let released = join_all(requests.iter().map(|lease| store.release(*lease))).await;
        let mut expected = HashSet::new();
        for ((lease, request), result) in original.iter().zip(requests).zip(released) {
            let live = *lease == request;
            assert_eq!(result, Ok(live));
            if live {
                expected.insert(lease.id);
            }
        }
        let current = store.claim(claim(2)).await.unwrap();
        assert_eq!(
            current
                .iter()
                .map(|task| task.lease.unwrap().id)
                .collect::<HashSet<_>>(),
            expected
        );
        for lease in original {
            assert_eq!(
                store.release(lease).await,
                Ok(!expected.contains(&lease.id))
            );
        }
        let valid = current
            .iter()
            .map(|task| store.release(task.lease.unwrap()));
        assert!(
            join_all(valid)
                .await
                .iter()
                .all(|result| *result == Ok(true))
        );
        store.close().await.unwrap();
    }
}
