//! 规则到控件属性的映射：同一条声明既进 HTML 约束又进服务端判定，两侧不会分叉。

use crate::sdui::schema::validation::Rule;

#[test]
fn every_constraint_rule_publishes_the_control_attribute_it_promises() {
    let attributes = |rule: Rule| rule.html_attributes();
    assert_eq!(
        attributes(Rule::min_length(2)),
        vec![("minlength", "2".to_string())]
    );
    assert_eq!(
        attributes(Rule::max_length(8)),
        vec![("maxlength", "8".to_string())]
    );
    assert_eq!(
        attributes(Rule::min_value(1.0)),
        vec![("min", "1".to_string())]
    );
    assert_eq!(
        attributes(Rule::max_value(10.5)),
        vec![("max", "10.5".to_string())]
    );
    assert_eq!(
        attributes(Rule::between(1.0, 10.0)),
        vec![("min", "1".to_string()), ("max", "10".to_string())]
    );
    assert_eq!(
        attributes(Rule::multiple_of(0.5)),
        vec![("step", "0.5".to_string())]
    );
    assert_eq!(
        attributes(Rule::email()),
        vec![("inputmode", "email".to_string())]
    );
    assert_eq!(
        attributes(Rule::url()),
        vec![("inputmode", "url".to_string())]
    );
    assert_eq!(
        attributes(Rule::http_url()),
        vec![("inputmode", "url".to_string())]
    );
    assert_eq!(
        attributes(Rule::minor_money_range(100, 50_000)),
        vec![
            ("inputmode", "numeric".to_string()),
            ("step", "1".to_string()),
            ("min", "100".to_string()),
            ("max", "50000".to_string()),
        ]
    );
    assert!(attributes(Rule::domain()).is_empty());
    assert!(attributes(Rule::json_object()).is_empty());
    assert_eq!(
        attributes(Rule::numeric()),
        vec![("inputmode", "decimal".to_string())]
    );
    assert_eq!(
        attributes(Rule::integer()),
        vec![
            ("inputmode", "numeric".to_string()),
            ("step", "1".to_string())
        ]
    );
    assert_eq!(
        attributes(Rule::regex("[a-z]+", "小写")),
        vec![("pattern", "[a-z]+".to_string())]
    );
    // type 归控件所有：同一条规则挂到 textarea 上时改 type 会毁掉控件。
    for rule in [Rule::email(), Rule::url(), Rule::alpha(), Rule::integer()] {
        assert!(
            rule.html_attributes()
                .iter()
                .all(|(name, _)| *name != "type")
        );
    }
    for rule in [Rule::required(), Rule::confirmed(), Rule::size(3)] {
        assert!(rule.html_attributes().is_empty());
    }
}

#[test]
fn the_alpha_family_publishes_the_same_pattern_it_judges_with() {
    for (rule, sample, rejected) in [
        (Rule::alpha(), "kxed", "kxed1"),
        (Rule::alpha_num(), "kxed1", "kxed-1"),
        (Rule::alpha_dash(), "kxed-1", "kxed 1"),
    ] {
        let published = rule.html_attributes();
        let (name, pattern) = published.first().expect("字母类规则必须发布 pattern");
        assert_eq!(*name, "pattern");
        assert!(super::super::pattern::matches(pattern, sample));
        assert!(!super::super::pattern::matches(pattern, rejected));
    }
}
