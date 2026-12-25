use super::{DatabaseFixture, FaultStore, Host, Probe, until};
use crate::service_support::{EVENT_LIMIT, settings, settled};
use kxed_runtime::task::storage::TaskStoreError;
use kxed_runtime::task::{CancellationToken, TaskOutcome, TaskSubmitError};
use std::sync::atomic::Ordering;
use std::time::Duration;

mod cancellation;

#[tokio::test]
async fn an_unknown_admission_does_not_lose_its_linked_cancellation() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    store.lose_admission_reply.store(true, Ordering::Release);
    let host = Host::new(store, 1).await;
    let token = CancellationToken::new();
    let error = host
        .service
        .submit(Probe {
            wait: false,
            failures: 0,
        })
        .max_result(128)
        .cancellation(token.clone())
        .after(Duration::from_secs(60))
        .await
        .unwrap_err();
    let TaskSubmitError::Storage(TaskStoreError::CommitUnknown(id)) = error else {
        panic!("{error}");
    };
    token.cancel();
    let handle = host.service.lookup_task::<Probe>(id).await.unwrap();
    assert_eq!(
        tokio::time::timeout(EVENT_LIMIT, settled(&handle))
            .await
            .unwrap()
            .unwrap()
            .as_ref(),
        &TaskOutcome::Cancelled
    );
    assert!(host.state.attempts.lock().unwrap().is_empty());
    host.service.shutdown().await.unwrap();
}

/// 确认未知而写入从未到达数据库时，监听在一个租期后释放结果槽位并停止查询。
#[tokio::test]
async fn an_unknown_admission_that_never_committed_releases_its_watch_after_a_lease() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    store.drop_admission.store(true, Ordering::Release);
    let mut config = settings();
    config.result_items = 1;
    let host = Host::with_settings(store.clone(), 1, config).await;
    let token = CancellationToken::new();
    let submit = |token: CancellationToken| {
        host.service
            .submit(Probe {
                wait: false,
                failures: 0,
            })
            .max_result(128)
            .cancellation(token)
            .after(Duration::from_secs(60))
    };
    let error = submit(token.clone()).await.unwrap_err();
    let TaskSubmitError::Storage(TaskStoreError::CommitUnknown(id)) = error else {
        panic!("{error}");
    };
    token.cancel();
    assert_eq!(
        submit(CancellationToken::new()).await.unwrap_err(),
        TaskSubmitError::AdmissionTimeout
    );
    // 监听退出后归还唯一结果槽位；新提交拿到槽位后按轮询间隔查询，已退出的监听保持零新增查询。
    store.drop_admission.store(true, Ordering::Release);
    let witness = tokio::time::timeout(EVENT_LIMIT, async {
        loop {
            match submit(CancellationToken::new()).await {
                Err(TaskSubmitError::Storage(TaskStoreError::CommitUnknown(witness))) => {
                    return witness;
                }
                Err(TaskSubmitError::AdmissionTimeout) => {}
                Err(error) => panic!("{error}"),
                Ok(_) => panic!("the witness admission was meant to be dropped"),
            }
        }
    })
    .await
    .expect("the unknown admission never released its result slot");
    let inspections = |id| store.inspections.lock().unwrap().get(&id).copied();
    let inspected = inspections(id);
    until(|| inspections(witness).unwrap_or(0) >= 4).await;
    assert_eq!(inspections(id), inspected);
    host.service.shutdown().await.unwrap();
}

/// 已确认的关联监听不按轮询间隔逐条查询记录，token 触发仍立即提交取消。
#[tokio::test]
async fn a_confirmed_linked_watch_does_not_poll_its_record() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    let host = Host::new(store.clone(), 1).await;
    let token = CancellationToken::new();
    let handle = host
        .service
        .submit(Probe {
            wait: false,
            failures: 0,
        })
        .max_result(128)
        .cancellation(token.clone())
        .after(Duration::from_secs(60))
        .await
        .unwrap();
    let inspections = |id: kxed_runtime::task::TaskId| {
        store
            .inspections
            .lock()
            .unwrap()
            .get(&id)
            .copied()
            .unwrap_or(0)
    };
    until(|| inspections(handle.id()) >= 1).await;
    // 未落库提交的监听按轮询间隔持续查询；其间已确认记录的监听保持零新增查询。
    store.drop_admission.store(true, Ordering::Release);
    let error = host
        .service
        .submit(Probe {
            wait: false,
            failures: 0,
        })
        .max_result(128)
        .cancellation(CancellationToken::new())
        .after(Duration::from_secs(60))
        .await
        .unwrap_err();
    let TaskSubmitError::Storage(TaskStoreError::CommitUnknown(witness)) = error else {
        panic!("{error}");
    };
    until(|| inspections(witness) >= 2).await;
    let before = inspections(handle.id());
    let polled = inspections(witness);
    until(|| inspections(witness) >= polled + 4).await;
    assert_eq!(inspections(handle.id()), before);
    token.cancel();
    assert_eq!(
        tokio::time::timeout(EVENT_LIMIT, settled(&handle))
            .await
            .unwrap()
            .unwrap()
            .as_ref(),
        &TaskOutcome::Cancelled
    );
    host.service.shutdown().await.unwrap();
}

#[tokio::test]
async fn abandoning_the_submission_future_does_not_abandon_the_link() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    store.hold_admission_reply.store(true, Ordering::Release);
    let host = Host::new(store.clone(), 1).await;
    let token = CancellationToken::new();
    let service = host.service.clone();
    let pending_token = token.clone();
    let submit = tokio::spawn(async move {
        service
            .submit(Probe {
                wait: false,
                failures: 0,
            })
            .max_result(128)
            .cancellation(pending_token)
            .after(Duration::from_secs(60))
            .await
    });
    until(|| store.admitted.lock().unwrap().is_some()).await;
    let id = store.admitted.lock().unwrap().unwrap();
    submit.abort();
    assert!(submit.await.unwrap_err().is_cancelled());
    token.cancel();
    let handle = host.service.lookup_task::<Probe>(id).await.unwrap();
    assert_eq!(
        tokio::time::timeout(EVENT_LIMIT, settled(&handle))
            .await
            .unwrap()
            .unwrap()
            .as_ref(),
        &TaskOutcome::Cancelled
    );
    host.service.shutdown().await.unwrap();
}
