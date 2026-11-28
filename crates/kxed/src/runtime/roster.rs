//! `App::resident_roster` 的后台扫描：启动时跑一次，之后放置视图每次变化再跑一次，对本机拥有、还没激活的 key 各触发一次冷激活，不投递业务消息。

use crate::app::roster::ResidentRoster;
use crate::plugin::AppState;
use crate::runtime::wait_for_watch;
use crate::AppCtx;
use kxed_runtime::resident::ResidentService;
use tokio::sync::watch;

pub(crate) fn spawn(
    rosters: Vec<ResidentRoster>,
    state: AppState,
    shutdown: watch::Receiver<bool>,
) {
    for roster in rosters {
        let state = state.clone();
        let mut shutdown = shutdown.clone();
        tokio::spawn(async move {
            let Some(service) = state.get::<ResidentService>() else {
                return;
            };
            let mut watch = service.subscribe_placement();
            let ctx = AppCtx::new(state.clone());
            roster(ctx.clone()).await;
            loop {
                tokio::select! {
                    () = wait_for_watch(&mut shutdown) => break,
                    changed = watch.changed() => {
                        if changed.is_err() {
                            break;
                        }
                        roster(ctx.clone()).await;
                    }
                }
            }
        });
    }
}
