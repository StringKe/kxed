//! 字段下发给浏览器的校验规则。文案与服务端判定共用 `required_text` 和 `failure_text`，同一规则同一字段两侧逐字相同。

use super::Field;
use crate::sdui::schema::ClosureCtx;
use serde_json::{json, Value};

impl Field {
    /// `data-livecell-rules` 的取值：JSON 数组，每项 `{rule, value?, message}`，顺序与服务端判定一致。没有可下发的规则时返回 `None`。闭包形式的 `required` 可能依赖其他字段，浏览器不会重算，不下发。
    pub(crate) fn client_rules(&self, ctx: &ClosureCtx<'_>) -> Option<String> {
        let mut rules: Vec<Value> = Vec::new();
        let mut push = |rule: &str, value: Option<Value>, message: &str| {
            let entry = match value {
                Some(value) => json!({ "rule": rule, "value": value, "message": message }),
                None => json!({ "rule": rule, "message": message }),
            };
            if !rules.contains(&entry) {
                rules.push(entry);
            }
        };
        if self.required.is_constant() && self.required.get(ctx) {
            push("required", None, &self.required_text(ctx));
        }
        for rule in &self.rules {
            let checks = rule.client_checks();
            if checks.is_empty() {
                continue;
            }
            let message = self.failure_text(rule, &rule.default_message(ctx), ctx);
            for (name, value) in checks {
                push(name, value, &message);
            }
        }
        self.client_constraints(ctx, &mut push);
        (!rules.is_empty()).then(|| Value::Array(rules).to_string())
    }
}
