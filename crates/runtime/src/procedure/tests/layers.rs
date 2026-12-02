use super::{as_user, state};
use crate::procedure::{
    execute, mutation, AppCtxProcedures, Caller, LayerKey, Origin, ProcedureDescriptor,
    ProcedureLayer, ProcedureLayers,
};
use futures_util::future::BoxFuture;
use kxed_core::{AppCtx, AppErr, StatusCode};
use std::any::Any;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

/// 测试用的配额：整个测试里最多放行这么多次。
pub(super) struct Quota(pub(super) u32);

pub(super) const ONE: Quota = Quota(1);

#[mutation(rate_limit = ONE)]
async fn export(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

#[mutation(rate_limit = ONE)]
async fn export_twice(ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(ctx.call(export, ()).await? + ctx.call(export, ()).await?)
}

#[derive(Clone, Default)]
struct Counting(Arc<AtomicU32>);

impl ProcedureLayer for Counting {
    fn accepts(&self, argument: &(dyn Any + Send + Sync)) -> Result<(), String> {
        argument
            .downcast_ref::<Quota>()
            .map(drop)
            .ok_or_else(|| "expects a Quota".to_owned())
    }

    fn before<'a>(
        &'a self,
        _ctx: &'a AppCtx,
        _procedure: &'static ProcedureDescriptor,
        key: &'a LayerKey,
        argument: &'static (dyn Any + Send + Sync),
    ) -> BoxFuture<'a, Result<(), AppErr>> {
        Box::pin(async move {
            assert!(key.as_text().contains("ann"));
            let limit = argument.downcast_ref::<Quota>().unwrap().0;
            if self.0.fetch_add(1, Ordering::SeqCst) >= limit {
                return Err(AppErr::new(StatusCode::TOO_MANY_REQUESTS, "slow down")
                    .with_code("rate_limited"));
            }
            Ok(())
        })
    }
}

#[tokio::test]
async fn layers_run_once_at_the_outermost_external_entry() {
    let state = state();
    let counting = Counting::default();
    state
        .insert(
            "test",
            ProcedureLayers::new().with("rate_limit", counting.clone()),
        )
        .unwrap();
    let ann = as_user(&state, "ann");
    assert_eq!(
        execute::<export_twice>(&ann, Caller::remote(None), ())
            .await
            .unwrap(),
        2
    );
    assert_eq!(
        counting.0.load(Ordering::SeqCst),
        1,
        "nested calls do not count again"
    );
    let limited = execute::<export>(&ann, Caller::remote(None), ())
        .await
        .unwrap_err();
    assert_eq!(limited.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(
        ann.call(export, ()).await.unwrap(),
        1,
        "in-process calls are not limited"
    );
}

/// Tauri 本机执行与 `/_rpc` 同一套规则：只暴露非 internal 的 procedure，入口层按调用方计数。
#[tokio::test]
async fn a_local_desktop_call_is_exposed_and_limited_like_a_remote_one() {
    let state = state();
    let counting = Counting::default();
    state
        .insert(
            "test",
            ProcedureLayers::new().with("rate_limit", counting.clone()),
        )
        .unwrap();
    let ann = as_user(&state, "ann");
    let local = || Caller::with_origin(Origin::Local, None);
    assert_eq!(execute::<export>(&ann, local(), ()).await.unwrap(), 1);
    let limited = execute::<export>(&ann, local(), ()).await.unwrap_err();
    assert_eq!(limited.status(), StatusCode::TOO_MANY_REQUESTS);
    let hidden = execute::<local_only>(&ann, local(), ()).await.unwrap_err();
    assert_eq!(hidden.status(), StatusCode::NOT_FOUND);
}

#[mutation(internal)]
async fn local_only(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

#[test]
fn startup_verification_names_the_procedure_whose_layer_is_missing() {
    let error = ProcedureLayers::verify(None).unwrap_err();
    assert!(
        error.contains("`rate_limit`") && error.contains("SecurityPlugin"),
        "{error}"
    );
    let layers = ProcedureLayers::new().with("rate_limit", Counting::default());
    assert_eq!(ProcedureLayers::verify(Some(&layers)), Ok(()));
}

#[test]
fn caller_keys_cannot_collide_through_separators() {
    let key = |guard: &str, subject: &str| LayerKey::Caller {
        guard: guard.into(),
        subject: subject.into(),
        tenant: None,
    };
    assert_ne!(key("a:b", "c").as_text(), key("a", "b:c").as_text());
}
