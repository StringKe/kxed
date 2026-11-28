use std::future::Future;

tokio::task_local! {
    static ORIGIN: ExecutionOrigin;
}

#[doc(hidden)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ExecutionOrigin {
    #[default]
    Application,
    EventHandler,
}

#[doc(hidden)]
pub fn execution_origin() -> ExecutionOrigin {
    ORIGIN.try_with(|origin| *origin).unwrap_or_default()
}

#[doc(hidden)]
pub async fn within_execution_origin<F>(origin: ExecutionOrigin, future: F) -> F::Output
where
    F: Future,
{
    ORIGIN.scope(origin, future).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn origin_is_scoped_to_the_polled_future() {
        assert_eq!(execution_origin(), ExecutionOrigin::Application);

        within_execution_origin(ExecutionOrigin::EventHandler, async {
            assert_eq!(execution_origin(), ExecutionOrigin::EventHandler);
            tokio::task::yield_now().await;
            assert_eq!(execution_origin(), ExecutionOrigin::EventHandler);
        })
        .await;

        assert_eq!(execution_origin(), ExecutionOrigin::Application);
    }

    #[tokio::test]
    async fn spawned_work_does_not_inherit_event_origin() {
        within_execution_origin(ExecutionOrigin::EventHandler, async {
            let observed = tokio::spawn(async { execution_origin() }).await.unwrap();
            assert_eq!(observed, ExecutionOrigin::Application);
        })
        .await;
    }
}
