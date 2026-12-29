use super::*;
use crate::sdui::{Locale, RenderCtx};

#[test]
fn business_rules_localize_default_messages_without_trailing_punctuation() {
    for (tag, expected_http, expected_domain, expected_json, expected_money) in [
        (
            "zh-CN",
            "HTTP 或 HTTPS 网址",
            "有效的域名",
            "JSON 对象",
            "100 到 500 之间的整数金额",
        ),
        (
            "en",
            "HTTP or HTTPS URL",
            "valid domain name",
            "valid JSON object",
            "between 100 and 500",
        ),
    ] {
        let locale = Locale::parse(tag).unwrap();
        let page = RenderCtx::new("p", 0).with_locale(&locale, None);
        let errors = BTreeMap::new();
        let viewer = Viewer::anonymous();
        let run = |rule: Rule, val: Value| {
            let state = json!({"v": val});
            let ctx =
                ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Event, false)
                    .with_page_language(page);
            let mut field = Field::new("v".to_string(), ElementKind::TEXT_INPUT);
            field.rules.push(rule);
            field.validate(&ctx)
        };

        let http_msg = run(Rule::http_url(), json!("ftp://bad"))[0].clone();
        assert!(http_msg.contains(expected_http), "{tag}: {http_msg}");
        assert!(!http_msg.ends_with('.') && !http_msg.ends_with('。'));

        let domain_msg = run(Rule::domain(), json!("bad"))[0].clone();
        assert!(domain_msg.contains(expected_domain), "{tag}: {domain_msg}");
        assert!(!domain_msg.ends_with('.') && !domain_msg.ends_with('。'));

        let json_msg = run(Rule::json_object(), json!("[1]"))[0].clone();
        assert!(json_msg.contains(expected_json), "{tag}: {json_msg}");
        assert!(!json_msg.ends_with('.') && !json_msg.ends_with('。'));

        let money_msg = run(Rule::minor_money_range(100, 500), json!("999"))[0].clone();
        assert!(money_msg.contains(expected_money), "{tag}: {money_msg}");
        assert!(!money_msg.ends_with('.') && !money_msg.ends_with('。'));
    }
}
