//! 应用没有给 `TopicAuthorizer` 而登记了 `App::channel` 规则时，页面订阅的 topic 按同一张规则表判定，
//! 与 `Ws::subscribe`、`Sse::from_topic` 结论一致。runtime 只交出 viewer（N>1 时 owner 进程也只有它），
//! 所以按 viewer 重建身份交给规则；凭据是否仍有效由 Livecell 的连接复查负责，这里不再读认证存储。

use kxed_core::plugin::AppState;
use kxed_core::SharedChannelAuthorizer;
use kxed_core::{authorize_channel, AppCtx, GuardName, Identity, RequestContext};
use kxed_livecell::{LiveError, LivecellRuntime, TopicAuthorizer, Viewer};
use std::sync::Arc;

/// 规则回调里 `identity.scheme()` 读到的值：身份由 Livecell viewer 重建，不是某次登录的原始凭据。
const VIEWER_SCHEME: &str = "livecell";

/// 应用给了 authorizer 时用它；没有频道规则表时保留 engine 的缺省规则。
pub(crate) fn install(
    runtime: &LivecellRuntime,
    state: &AppState,
    explicit: Option<TopicAuthorizer>,
) {
    if let Some(authorizer) = explicit {
        runtime.set_topic_authorizer(authorizer);
        return;
    }
    if state.get::<SharedChannelAuthorizer>().is_none() {
        return;
    }
    let state = state.clone();
    runtime.set_topic_authorizer(TopicAuthorizer::new(
        move |viewer: Viewer, topic: String| {
            let state = state.clone();
            async move { channel_allows(state, &viewer, &topic).await }
        },
    ));
}

/// 403 与 401 是确定的拒绝；规则故障（503）作为错误交回 runtime，按拒绝处理并写 warn。
async fn channel_allows(state: AppState, viewer: &Viewer, topic: &str) -> Result<bool, LiveError> {
    let request = RequestContext::new("livecell-topic", state);
    if let Some(identity) = identity_of(viewer) {
        if request.set_identity(Arc::new(identity)).is_err() {
            return Ok(false);
        }
    }
    match authorize_channel(&AppCtx::with_request(request), topic).await {
        Ok(()) => Ok(true),
        Err(error) if error.status().is_client_error() => Ok(false),
        Err(error) => Err(LiveError::internal(format!(
            "channel rule for topic {topic} is unavailable: {error}"
        ))),
    }
}

/// 匿名 viewer 或 guard 名不合规则时按匿名判定，需要身份的规则因此拒绝。
fn identity_of(viewer: &Viewer) -> Option<Identity> {
    let guard = GuardName::new(viewer.guard()?).ok()?;
    let mut identity = Identity::new(guard, viewer.subject()?, VIEWER_SCHEME).ok()?;
    if let Some(tenant) = viewer.tenant() {
        identity = identity.with_tenant(tenant).ok()?;
    }
    if let Some(session) = viewer.auth_session() {
        identity = identity.with_auth_session(session).ok()?;
    }
    Some(identity)
}
