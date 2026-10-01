use bytes::Bytes;
use kxed_task::{
    InstanceTrigger, NormalTask, RemoteExecuteReply, RemoteExecuteRequest, RemoteRejection,
    TaskContext, TaskFuture, TaskId, TaskMode, TaskOptions, TaskOrigin, TaskService, TaskSettings,
    TaskSpec, TaskSubmitError,
};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicUsize, Ordering};

static RUNS: AtomicUsize = AtomicUsize::new(0);

#[derive(Serialize, Deserialize)]
struct LimitedTask(Vec<u8>);

impl TaskSpec for LimitedTask {
    type Output = Vec<u8>;
    type Error = String;
    const KIND: u16 = 45_201;
    const IDENTITY: &'static str = "test.remote-limits";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 16;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
}

impl NormalTask for LimitedTask {
    fn run(self, _: TaskContext) -> TaskFuture<'static, Result<Vec<u8>, String>> {
        Box::pin(async move {
            RUNS.fetch_add(1, Ordering::Release);
            Ok(self.0)
        })
    }
}

fn request(payload: Bytes, result_limit: u32) -> Bytes {
    Bytes::from(
        postcard::to_allocvec(&RemoteExecuteRequest {
            kind: LimitedTask::KIND,
            identity: LimitedTask::IDENTITY.to_owned(),
            version: LimitedTask::VERSION,
            task_id: TaskId::from_bytes([1; 16]),
            attempt: 0,
            origin: TaskOrigin::Instance(InstanceTrigger::Now),
            context_deadline_unix_millis: None,
            idempotency_key: None,
            result_limit,
            payload,
            affinity: None,
            actor: None,
            attempt_deadline_unix_millis: None,
        })
        .unwrap(),
    )
}

#[tokio::test]
async fn remote_admission_enforces_the_receivers_declaration_before_execution() {
    let service = TaskService::new(TaskSettings::default()).unwrap();
    service.register_normal::<LimitedTask>().unwrap();
    let payload = Bytes::from(postcard::to_allocvec(&LimitedTask(vec![1; 15])).unwrap());
    assert_eq!(payload.len(), LimitedTask::MAX_ENCODED_INPUT_BYTES);
    let oversized = Bytes::from(postcard::to_allocvec(&LimitedTask(vec![1; 16])).unwrap());
    assert!(matches!(
        service
            .submit(
                LimitedTask(vec![1; 16]),
                InstanceTrigger::Now,
                TaskOptions::default()
            )
            .await,
        Err(TaskSubmitError::TooLarge)
    ));

    for (input, result_limit) in [
        (oversized, 128),
        (payload.clone(), 129),
        (payload.clone(), 63),
    ] {
        let wire = service
            .accept_remote_execution(request(input, result_limit))
            .await
            .unwrap();
        let reply: RemoteExecuteReply = postcard::from_bytes(&wire).unwrap();
        assert!(
            matches!(
                reply,
                RemoteExecuteReply::Rejected(RemoteRejection::SchemaMismatch)
            ),
            "{reply:?}"
        );
        assert_eq!(RUNS.load(Ordering::Acquire), 0);
    }

    let wire = service
        .accept_remote_execution(request(payload.clone(), 128))
        .await
        .unwrap();
    assert!(
        matches!(postcard::from_bytes::<RemoteExecuteReply>(&wire).unwrap(), RemoteExecuteReply::Success(value) if value == payload)
    );
    assert_eq!(RUNS.load(Ordering::Acquire), 1);
    service.shutdown().await.unwrap();
}
