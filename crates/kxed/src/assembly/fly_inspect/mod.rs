//! Fly 请求记录页的数据面。Fly 不依赖 `kxed-plugins::inspect`，只认识 `RequestLog`；`InspectPlugin` 开启记录时在 build 阶段提供 `InspectedRequests`，这里在 start 时把它包成 `Arc<dyn RequestLog>` 放进 AppState。
//! 全部 build 都在第一个 start 之前，所以不需要排在应用注册的 `InspectPlugin` 之后；它没注册或没开启记录时不提供，应用的 plugin 据此决定是否挂这一页。

use crate::plugin::{Plugin, PluginResult, PluginRun};
use kxed_livecell::fly::ops::{InspectedLog, InspectedRequest, InspectedStatement, RequestLog};
use kxed_livecell::fly::sdui::ComponentFuture;
use kxed_livecell::fly::ResourceError;
use kxed_plugins::inspect::InspectedRequests;
use std::sync::Arc;

#[cfg(test)]
mod tests;

pub(crate) struct FlyInspectPlugin;

impl Plugin for FlyInspectPlugin {
    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        if let Some(requests) = ctx.app_state().get::<InspectedRequests>() {
            let log: Arc<dyn RequestLog> = Arc::new(InspectedRequestLog(requests));
            ctx.provide(log)?;
        }
        Ok(())
    }
}

struct InspectedRequestLog(Arc<InspectedRequests>);

impl RequestLog for InspectedRequestLog {
    fn requests(
        &self,
        before: Option<u64>,
        limit: usize,
    ) -> ComponentFuture<'_, Result<Vec<InspectedRequest>, ResourceError>> {
        let page = self.0.page(before, limit);
        Box::pin(async move { Ok(page.into_iter().map(convert).collect()) })
    }

    fn request(
        &self,
        id: u64,
    ) -> ComponentFuture<'_, Result<Option<InspectedRequest>, ResourceError>> {
        let found = self.0.get(id).map(convert);
        Box::pin(async move { Ok(found) })
    }
}

fn convert(request: kxed_plugins::inspect::InspectedRequest) -> InspectedRequest {
    let statements = request
        .statements
        .into_iter()
        .map(|statement| InspectedStatement {
            sql: statement.sql,
            count: statement.count,
            elapsed: statement.elapsed,
            failures: statement.failures,
        });
    let logs = request.logs.into_iter().map(|log| InspectedLog {
        level: log.level,
        target: log.target,
        message: log.message,
    });
    InspectedRequest {
        id: request.id,
        request_id: request.request_id,
        method: request.method,
        route: request.route,
        status: request.status,
        started_at: request.started_at,
        elapsed: request.elapsed,
        statement_count: request.statement_count,
        statement_elapsed: request.statement_elapsed,
        statements: statements.collect(),
        logs: logs.collect(),
        logs_omitted: request.logs_omitted,
    }
}
