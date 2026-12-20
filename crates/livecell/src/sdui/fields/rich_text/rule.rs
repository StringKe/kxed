//! 富文本取值的准入规则。渲染与校验共用同一份 `Policy`，浏览器拿到的工具与协议因此就是服务端校验用的那一份。

use super::{RichText, RichTextTool};
use crate::sdui::fields::file_upload::{descriptor, Limits};
use crate::sdui::rich_text::{RichTextDoc, RichTextErrorKind, RichTextRules};
use crate::sdui::schema::{
    validation::{is_empty_value, Rule},
    Closure, ClosureCtx,
};
use serde_json::Value;

/// 准入规则的 key，`validation_messages` 可按它覆盖被拒文案。
const RULE_KEY: &str = "rich_text";

const INVALID: &str = "sdui-rule-richtext-invalid";

#[derive(Clone)]
pub(super) struct Policy {
    pub tools: Vec<RichTextTool>,
    pub protocols: Vec<String>,
    pub targets: Option<Closure<Vec<(String, String)>>>,
    pub image_url: Option<Closure<String>>,
    pub limits: Limits,
}

impl Policy {
    /// 图片工具生效时的地址模板。没选 Image、没声明地址，或模板不合规时为 `None`。
    pub(super) fn image_template(&self, ctx: &ClosureCtx<'_>) -> Option<String> {
        let declared = self
            .image_url
            .as_ref()
            .filter(|_| self.tools.contains(&RichTextTool::Image))?;
        let template = declared.get(ctx);
        let usable = template.matches("{token}").count() == 1
            && crate::sdui::url::is_safe_href(&template.replace("{token}", "x"));
        usable.then_some(template)
    }

    /// 此刻生效的工具，按声明顺序。
    pub(super) fn tools(&self, ctx: &ClosureCtx<'_>) -> Vec<RichTextTool> {
        let images = self.image_template(ctx).is_some();
        self.tools
            .iter()
            .copied()
            .filter(|tool| images || *tool != RichTextTool::Image)
            .collect()
    }

    /// 链接目标的 (value, label)，没有声明时为空。
    pub(super) fn targets(&self, ctx: &ClosureCtx<'_>) -> Vec<(String, String)> {
        self.targets
            .as_ref()
            .map(|targets| targets.get(ctx))
            .unwrap_or_default()
    }

    /// 被拒时返回文案目录的 key。
    fn violation(&self, value: &Value, ctx: &ClosureCtx<'_>) -> Option<&'static str> {
        let protocols: Vec<&str> = self.protocols.iter().map(String::as_str).collect();
        let rules = RichTextRules::new(&self.tools(ctx)).link_protocols(&protocols);
        let doc = match RichTextDoc::parse(value, &rules) {
            Ok(doc) => doc,
            Err(error) => {
                return Some(match error.kind() {
                    RichTextErrorKind::TooLarge => "sdui-rule-richtext-too-long",
                    RichTextErrorKind::TooDeep => "sdui-rule-richtext-too-deep",
                    _ => INVALID,
                });
            }
        };
        let targets = doc.link_targets();
        if !targets.is_empty() {
            let known = self.targets(ctx);
            let listed = |target: &str| known.iter().any(|(value, _)| value == target);
            if !targets.into_iter().all(listed) {
                return Some(INVALID);
            }
        }
        let tokens = doc.image_tokens();
        if tokens.is_empty() {
            return None;
        }
        let limits = self.limits.resolve(ctx);
        tokens
            .into_iter()
            .find_map(|token| descriptor::token_violation(token, &limits))
            .map(descriptor::rule_message)
    }
}

impl RichText {
    /// 规则持有 `Policy` 的快照，影响准入的 builder 之后都要重登。
    pub(super) fn sync_rule(mut self) -> Self {
        let policy = self.policy.clone();
        self.field.rules.retain(|rule| rule.key() != RULE_KEY);
        self.field
            .rules
            .push(Rule::custom_with_key(RULE_KEY, move |value, ctx| {
                // 不进提交面的取值用户改不了，拒绝它只会让整张表单保存不了。
                let Some(value) = value.filter(|_| !ctx.is_locked() && !is_empty_value(value))
                else {
                    return Ok(());
                };
                match policy.violation(value, ctx) {
                    Some(key) => Err(ctx.sdui(key)),
                    None => Ok(()),
                }
            }));
        self
    }
}
