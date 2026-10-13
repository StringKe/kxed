//! `App::channel` 的规则表。topic 以 `.` 分段，模式里 `{name}` 匹配一段、`{*rest}` 匹配其后的全部；
//! 匹配交给 matchit：`.` 换成 `/` 后按路由匹配，所以含 `/` 的 topic 不匹配任何规则。

use futures_util::future::BoxFuture;
use kxed_core::{rule_outcome, AppErr, ChannelAuthorizer, ChannelCtx, ChannelParams};
use parking_lot::RwLock;
use std::future::Future;
use std::sync::Arc;

type Rule = Arc<
    dyn Fn(ChannelCtx, ChannelParams) -> BoxFuture<'static, Result<bool, AppErr>> + Send + Sync,
>;

#[derive(Default)]
pub(crate) struct ChannelRules {
    router: RwLock<matchit::Router<Rule>>,
}

impl ChannelRules {
    /// 模式本身是否合法，`App::channel` 登记时就报出，不等到 `start`。
    pub(crate) fn check_pattern(pattern: &str) -> Result<(), String> {
        matchit::Router::new()
            .insert(route_of(pattern)?, ())
            .map_err(|error| format!("channel pattern {pattern:?} is invalid: {error}"))
    }

    pub(crate) fn insert<F, Fut>(&self, pattern: &str, check: F) -> Result<(), String>
    where
        F: Fn(ChannelCtx, ChannelParams) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<bool, AppErr>> + Send + 'static,
    {
        let rule: Rule = Arc::new(
            move |ctx: ChannelCtx,
                  params: ChannelParams|
                  -> BoxFuture<'static, Result<bool, AppErr>> {
                Box::pin(check(ctx, params))
            },
        );
        self.router
            .write()
            .insert(route_of(pattern)?, rule)
            .map_err(|error| format!("channel pattern {pattern:?} cannot be registered: {error}"))
    }

    fn lookup(&self, topic: &str) -> Option<(Rule, ChannelParams)> {
        if topic.is_empty() || topic.contains('/') {
            return None;
        }
        let path = format!("/{}", topic.replace('.', "/"));
        let router = self.router.read();
        let matched = router.at(&path).ok()?;
        let params = matched
            .params
            .iter()
            .map(|(name, value)| (name.to_owned(), value.replace('/', ".")));
        Some((matched.value.clone(), ChannelParams::new(params)))
    }
}

impl ChannelAuthorizer for ChannelRules {
    fn authorize(&self, ctx: ChannelCtx) -> BoxFuture<'static, Result<(), AppErr>> {
        let topic = ctx.topic().to_owned();
        let Some((rule, params)) = self.lookup(&topic) else {
            return Box::pin(std::future::ready(rule_outcome(&topic, Ok(false))));
        };
        Box::pin(async move { rule_outcome(&topic, rule(ctx, params).await) })
    }
}

/// 模式里出现 `/` 会与 `.` 分段混淆，直接拒绝。
fn route_of(pattern: &str) -> Result<String, String> {
    if pattern.is_empty() || pattern.contains('/') {
        return Err(format!(
            "channel pattern {pattern:?} must be non-empty and use '.' between segments"
        ));
    }
    Ok(format!("/{}", pattern.replace('.', "/")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kxed_core::plugin::AppState;
    use kxed_core::AppCtx;

    fn rules() -> ChannelRules {
        let rules = ChannelRules::default();
        rules
            .insert("orders.{id}", |_, params: ChannelParams| async move {
                Ok(params.get::<i64>("id")? == 42)
            })
            .unwrap();
        rules.insert("news", |_, _| async { Ok(true) }).unwrap();
        rules
            .insert(
                "rooms.{room}.{*rest}",
                |ctx: ChannelCtx, params: ChannelParams| async move {
                    Ok(params.raw("room") == Some("lobby")
                        && params.raw("rest") == Some("chat.typing")
                        && ctx.topic() == "rooms.lobby.chat.typing")
                },
            )
            .unwrap();
        rules
            .insert("reports.{day}", |_, _| async {
                Err(AppErr::internal("report store is down"))
            })
            .unwrap();
        rules
    }

    async fn check(rules: &ChannelRules, topic: &str) -> Result<(), u16> {
        let ctx = ChannelCtx::new(AppCtx::new(AppState::default()), topic);
        rules
            .authorize(ctx)
            .await
            .map_err(|error| error.status().as_u16())
    }

    #[tokio::test]
    async fn topics_match_dot_separated_patterns() {
        let rules = rules();
        assert_eq!(check(&rules, "orders.42").await, Ok(()));
        assert_eq!(check(&rules, "orders.7").await, Err(403));
        assert_eq!(check(&rules, "orders.abc").await, Err(403));
        assert_eq!(check(&rules, "orders.42.items").await, Err(403));
        assert_eq!(check(&rules, "news").await, Ok(()));
        assert_eq!(check(&rules, "rooms.lobby.chat.typing").await, Ok(()));
        assert_eq!(check(&rules, "reports.monday").await, Err(503));
    }

    #[tokio::test]
    async fn unmatched_and_slash_topics_are_denied() {
        let rules = rules();
        assert_eq!(check(&rules, "invoices.1").await, Err(403));
        assert_eq!(check(&rules, "orders/42").await, Err(403));
        assert_eq!(check(&rules, "").await, Err(403));
    }

    #[test]
    fn invalid_and_conflicting_patterns_are_reported() {
        assert!(ChannelRules::check_pattern("orders.{id}").is_ok());
        assert!(ChannelRules::check_pattern("orders/{id}").is_err());
        assert!(ChannelRules::check_pattern("orders.{id").is_err());
        assert!(ChannelRules::check_pattern("").is_err());
        let rules = rules();
        let conflict = rules
            .insert("orders.{order}", |_, _| async { Ok(true) })
            .unwrap_err();
        assert!(conflict.contains("orders.{order}"), "{conflict}");
    }
}
