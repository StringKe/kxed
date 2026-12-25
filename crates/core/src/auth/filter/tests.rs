use super::*;
use crate::auth::{AccessResource, AttrType, AttrValue, ColumnMapping, EntityUid};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq)]
struct SiteItem {
    id: String,
    region: String,
    tier: i64,
    frozen: bool,
    tag: Option<String>,
}

impl AccessResource for SiteItem {
    const ENTITY_TYPE: &'static str = "Site";

    fn resource_id(&self) -> String {
        self.id.clone()
    }

    fn resource_attrs(&self) -> BTreeMap<String, AttrValue> {
        let mut attrs = BTreeMap::new();
        attrs.insert("region".to_owned(), AttrValue::String(self.region.clone()));
        attrs.insert("tier".to_owned(), AttrValue::Int(self.tier));
        attrs.insert("frozen".to_owned(), AttrValue::Bool(self.frozen));
        if let Some(tag) = &self.tag {
            attrs.insert("tag".to_owned(), AttrValue::String(tag.clone()));
        }
        attrs
    }

    fn column_mappings() -> Vec<ColumnMapping> {
        vec![
            ColumnMapping::new("region", "site_region", AttrType::String, false),
            ColumnMapping::new("tier", "site_tier", AttrType::Long, false),
            ColumnMapping::new("frozen", "is_frozen", AttrType::Bool, false),
            ColumnMapping::new("tag", "site_tag", AttrType::String, true),
        ]
    }
}

#[test]
fn compiled_filter_evaluates_predicates_and_merges_or_eq_branches() {
    let expr = FilterExpr::and([
        FilterExpr::or([
            FilterExpr::eq("id", EntityUid::new("Site", "s1").unwrap()),
            FilterExpr::eq("id", EntityUid::new("Site", "s2").unwrap()),
            FilterExpr::eq("id", EntityUid::new("Site", "s3").unwrap()),
        ]),
        FilterExpr::compare("site_tier", FilterOp::Gte, 2_i64),
        FilterExpr::negate(FilterExpr::eq("is_frozen", true)),
        FilterExpr::negate(FilterExpr::and([
            FilterExpr::is_not_null("site_tag"),
            FilterExpr::eq("site_tag", "blocked"),
        ])),
    ]);
    let plan = FilterPlan::from_expr(expr);
    let items = vec![
        SiteItem {
            id: "s1".to_owned(),
            region: "apac".to_owned(),
            tier: 3,
            frozen: false,
            tag: None,
        },
        SiteItem {
            id: "s2".to_owned(),
            region: "apac".to_owned(),
            tier: 3,
            frozen: false,
            tag: Some("blocked".to_owned()),
        },
        SiteItem {
            id: "s3".to_owned(),
            region: "eu".to_owned(),
            tier: 1,
            frozen: false,
            tag: Some("ok".to_owned()),
        },
        SiteItem {
            id: "s4".to_owned(),
            region: "apac".to_owned(),
            tier: 5,
            frozen: false,
            tag: None,
        },
    ];

    let allowed = plan.filter_resources(items.clone()).unwrap();
    assert_eq!(allowed.len(), 1);
    assert_eq!(allowed[0].id, "s1");

    let refs = plan.filter_resource_refs(&items).unwrap();
    assert_eq!(refs.len(), 1);
    assert_eq!(refs[0].id, "s1");
}

#[test]
fn missing_unprotected_attr_under_not_fails_closed() {
    // 对应 Cedar `forbid when { resource.frozen == true }` 的残差 `NOT (is_frozen == true)`。
    // 资源缺失 `frozen` 属性时 Cedar 会报错并 fail-closed 拒绝，内存求值绝不能把缺失反转成允许。
    let plan = FilterPlan::from_expr(FilterExpr::negate(FilterExpr::eq("frozen", true)));
    let uid = EntityUid::new("Site", "s-missing").unwrap();
    let empty = BTreeMap::new();
    assert!(!plan.matches_attrs(&uid, &empty, &[]));

    let mut present = BTreeMap::new();
    present.insert("frozen".to_owned(), AttrValue::Bool(false));
    assert!(plan.matches_attrs(&uid, &present, &[]));
}

#[test]
fn allow_all_and_deny_all_short_circuit() {
    let items = vec![SiteItem {
        id: "s1".to_owned(),
        region: "apac".to_owned(),
        tier: 1,
        frozen: false,
        tag: None,
    }];
    assert_eq!(
        FilterPlan::AllowAll
            .filter_resources(items.clone())
            .unwrap()
            .len(),
        1
    );
    assert!(
        FilterPlan::DenyAll
            .filter_resources(items)
            .unwrap()
            .is_empty()
    );
}
