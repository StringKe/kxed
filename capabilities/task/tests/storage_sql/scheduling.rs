use super::service_support::{options, settings, settled, until, Host, Probe};
use super::support::DatabaseFixture;
use kxed_task::{InstanceTrigger, TaskOutcome};
use std::sync::Arc;
use std::time::Duration;

#[tokio::test]
async fn a_freed_execution_slot_claims_pending_work_without_waiting_for_the_idle_poll() {
    let fixture = DatabaseFixture::new().await;
    let mut config = settings();
    config.running_concurrency = 1;
    config.graph_per_root_in_flight = 1;
    config.storage_lease_duration = Duration::from_secs(30);
    config.storage_poll_interval = Some(Duration::from_secs(5));
    let host = Host::with_settings(Arc::new(fixture.store.clone()), 7, config).await;
    let blocked = host
        .service
        .submit(
            Probe {
                wait: true,
                failures: 0,
            },
            InstanceTrigger::Now,
            options(),
        )
        .await
        .unwrap();
    until(|| host.state.attempts.lock().unwrap().len() == 1).await;
    let queued = host
        .service
        .submit(
            Probe {
                wait: false,
                failures: 0,
            },
            InstanceTrigger::Now,
            options(),
        )
        .await
        .unwrap();
    host.state.gate.add_permits(1);
    tokio::time::timeout(Duration::from_secs(2), async {
        assert_eq!(
            settled(&blocked).await.unwrap().as_ref(),
            &TaskOutcome::Succeeded((7, 0))
        );
        assert_eq!(
            settled(&queued).await.unwrap().as_ref(),
            &TaskOutcome::Succeeded((7, 0))
        );
    })
    .await
    .expect("本机完成事件必须唤醒领取，不能等待 5 秒 idle poll");
    host.service.shutdown().await.unwrap();
}
