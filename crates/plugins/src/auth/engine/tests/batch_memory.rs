use crate::auth::engine::{
    CedarAuthorizer, EntityStore, MemoryEntityStore, StoredEdge, StoredEntity,
};
use kxed_core::audit::Actor;
use kxed_core::auth::{
    ActionSchema, AttrSchema, AttrType, AttrValue, AuthContext, Authorizer, AuthzRequest,
    BatchAuthzRequest, BatchResource, EntityTypeSchema, EntityUid, PrincipalUid, SchemaRegistry,
};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;

fn site_registry(with_site_group: bool) -> SchemaRegistry {
    let mut reg = SchemaRegistry::new();
    reg.register_entity(
        EntityTypeSchema::new("Employee")
            .with_member_of(["Group", "AppRole"])
            .with_attr("tenant_id", AttrSchema::required(AttrType::String))
            .with_attr(
                "allowed_regions",
                AttrSchema::required(AttrType::Set(Box::new(AttrType::String))),
            ),
    )
    .unwrap();
    reg.register_entity(EntityTypeSchema::new("AppRole"))
        .unwrap();
    let mut site = EntityTypeSchema::new("Site")
        .with_attr("tenant_id", AttrSchema::required(AttrType::String))
        .with_attr("region", AttrSchema::required(AttrType::String))
        .with_attr("tier", AttrSchema::required(AttrType::Long))
        .with_attr("frozen", AttrSchema::required(AttrType::Bool))
        .with_attr("tag", AttrSchema::optional(AttrType::String));
    if with_site_group {
        reg.register_entity(EntityTypeSchema::new("SiteGroup"))
            .unwrap();
        site = site.with_member_of(["SiteGroup"]);
    }
    reg.register_entity(site).unwrap();
    reg.register_action(ActionSchema {
        id: "Site::Action::\"View\"".to_owned(),
        namespace: "Site".to_owned(),
        name: "View".to_owned(),
        principal_types: vec!["Employee".to_owned()],
        resource_types: vec!["Site".to_owned()],
        read: true,
        write: false,
        sensitive: false,
    })
    .unwrap();
    reg
}

fn build_1000_sites() -> Vec<BatchResource> {
    let regions = ["apac", "eu", "us", "latam"];
    let mut out = Vec::with_capacity(1000);
    for i in 0..1000usize {
        let uid = EntityUid::new("Site", format!("site-{i:04}")).unwrap();
        let mut attrs = BTreeMap::new();
        attrs.insert(
            "tenant_id".to_owned(),
            AttrValue::String(if i % 5 == 0 { "t2" } else { "t1" }.to_owned()),
        );
        attrs.insert(
            "region".to_owned(),
            AttrValue::String(regions[i % regions.len()].to_owned()),
        );
        attrs.insert("tier".to_owned(), AttrValue::Int((i % 10) as i64));
        attrs.insert("frozen".to_owned(), AttrValue::Bool(i % 13 == 0));
        if i % 7 == 0 {
            attrs.insert(
                "tag".to_owned(),
                AttrValue::String(if i % 14 == 0 { "blocked" } else { "vip" }.to_owned()),
            );
        }
        out.push(BatchResource::new(uid, attrs));
    }
    out
}

#[tokio::test]
async fn batch_memory_catalog_1000_sites_matches_per_item_cedar_and_beats_loop() {
    let reg = site_registry(false);
    let store = Arc::new(MemoryEntityStore::new());
    let actor = Actor::system();

    let alice = PrincipalUid::new("Employee", "alice").unwrap();
    let role_ops = EntityUid::new("AppRole", "gw_game:site_ops").unwrap();
    store.insert_entity_sync(StoredEntity::new(role_ops.clone()));
    store.insert_entity_sync(
        StoredEntity::new(alice.clone())
            .with_attr("tenant_id", "t1")
            .with_attr("allowed_regions", vec!["apac", "eu"])
            .with_parent(role_ops),
    );

    let policy = r#"
        @id("site-ops-view")
        permit(
            principal in AppRole::"gw_game:site_ops",
            action == Site::Action::"View",
            resource is Site
        ) when {
            resource.tenant_id == principal.tenant_id &&
            principal.allowed_regions.contains(resource.region) &&
            resource.tier <= 6
        };

        @id("forbid-frozen-or-blocked")
        forbid(
            principal,
            action == Site::Action::"View",
            resource is Site
        ) when {
            resource.frozen || (resource has tag && resource.tag == "blocked")
        };
    "#;

    let authorizer = CedarAuthorizer::build(&reg, policy, store)
        .unwrap()
        .with_audit_decisions(false);
    let sites = build_1000_sites();
    let ctx = AuthContext::default();

    // 预热一次，避免首次加载噪声
    let batch_req = BatchAuthzRequest::new(
        alice.clone(),
        "Site::Action::\"View\"",
        "Site",
        sites.clone(),
        ctx.clone(),
    );
    let _ = authorizer.authorize_batch(&batch_req).await.unwrap();

    // 1. 批量内存目录授权（不手写 ColumnMapping，自动从 Schema 推导并走 1 次 TPE + 内存求值）
    let t_batch = Instant::now();
    let batch_results = authorizer.authorize_batch(&batch_req).await.unwrap();
    let batch_us = t_batch.elapsed().as_micros();

    // 2. 逐条 Cedar inspect 基线（即使在 closure_cache::scope 内）
    let t_single = Instant::now();
    let mut single_results = Vec::with_capacity(sites.len());
    for site in &sites {
        let req = AuthzRequest::new(alice.clone(), "Site::Action::\"View\"")
            .with_resource(site.uid.clone(), site.attrs.clone())
            .with_context(ctx.clone());
        let allowed = authorizer.inspect(&req).await.unwrap().is_allowed();
        single_results.push(allowed);
    }
    let single_us = t_single.elapsed().as_micros();

    assert_eq!(batch_results.len(), 1000);
    assert_eq!(
        batch_results, single_results,
        "batch memory evaluation must match per-item Cedar inspect for all 1000 sites"
    );
    let allowed_count = batch_results.iter().filter(|&&ok| ok).count();
    assert!(allowed_count > 100 && allowed_count < 900);
    eprintln!(
        "[bench] 1000 sites attr-policy: batch={batch_us}us, per_item_cedar={single_us}us, allowed={allowed_count}/1000"
    );
    // 批量内存求值应显著快于 1000 次逐条 Cedar
    assert!(
        batch_us < single_us,
        "expected batch ({batch_us}us) faster than per-item Cedar ({single_us}us)"
    );
    let _ = actor;
}

#[tokio::test]
async fn batch_1000_sites_with_200_per_site_policies_matches_cedar_and_collapses_or() {
    let reg = site_registry(false);
    let store = Arc::new(MemoryEntityStore::new());
    let alice = PrincipalUid::new("Employee", "alice-multi").unwrap();

    let mut roles = Vec::new();
    let mut policy_src = String::new();
    for i in 0..200usize {
        let role_id = format!("gw_game:site_{i:04}");
        let role_uid = EntityUid::new("AppRole", role_id.clone()).unwrap();
        store.insert_entity_sync(StoredEntity::new(role_uid.clone()));
        roles.push(role_uid);
        policy_src.push_str(&format!(
            "@id(\"allow-site-{i:04}\")\npermit(principal in AppRole::\"{role_id}\", action == Site::Action::\"View\", resource == Site::\"site-{i:04}\");\n"
        ));
    }
    let mut alice_ent = StoredEntity::new(alice.clone())
        .with_attr("tenant_id", "t1")
        .with_attr("allowed_regions", vec!["apac"]);
    for role in roles {
        alice_ent = alice_ent.with_parent(role);
    }
    store.insert_entity_sync(alice_ent);

    let authorizer = CedarAuthorizer::build(&reg, &policy_src, store)
        .unwrap()
        .with_audit_decisions(false);
    let sites = build_1000_sites();
    let batch_req = BatchAuthzRequest::new(
        alice.clone(),
        "Site::Action::\"View\"",
        "Site",
        sites.clone(),
        AuthContext::default(),
    );

    let t_batch = Instant::now();
    let batch_results = authorizer.authorize_batch(&batch_req).await.unwrap();
    let batch_us = t_batch.elapsed().as_micros();

    let t_single = Instant::now();
    let mut single_results = Vec::with_capacity(sites.len());
    for site in &sites {
        let req = AuthzRequest::new(alice.clone(), "Site::Action::\"View\"")
            .with_resource(site.uid.clone(), site.attrs.clone());
        single_results.push(authorizer.inspect(&req).await.unwrap().is_allowed());
    }
    let single_us = t_single.elapsed().as_micros();

    assert_eq!(batch_results, single_results);
    assert_eq!(batch_results.iter().filter(|&&ok| ok).count(), 200);
    eprintln!(
        "[bench] 1000 sites 200-per-site-policies: batch={batch_us}us, per_item_cedar={single_us}us"
    );
}

#[tokio::test]
async fn batch_falls_back_to_shared_cedar_for_resource_hierarchy_and_respects_pat_guardrails() {
    let reg = site_registry(true);
    let store = Arc::new(MemoryEntityStore::new());
    let actor = Actor::system();

    let alice = PrincipalUid::new("Employee", "alice-hier").unwrap();
    let vip_group = EntityUid::new("SiteGroup", "vip").unwrap();
    store.insert_entity_sync(StoredEntity::new(vip_group.clone()));
    store.insert_entity_sync(
        StoredEntity::new(alice.clone())
            .with_attr("tenant_id", "t1")
            .with_attr("allowed_regions", vec!["apac"]),
    );

    let mut sites = Vec::new();
    for i in 0..20usize {
        let uid = EntityUid::new("Site", format!("h-site-{i}")).unwrap();
        let mut ent = StoredEntity::new(uid.clone())
            .with_attr("tenant_id", "t1")
            .with_attr("region", "apac")
            .with_attr("tier", 1_i64)
            .with_attr("frozen", false);
        if i % 2 == 0 {
            ent = ent.with_parent(vip_group.clone());
        }
        store.insert_entity_sync(ent);
        if i % 2 == 0 {
            store
                .grant_edge(
                    StoredEdge::new(uid.clone(), vip_group.clone(), &actor, "seed"),
                    &actor,
                    "seed",
                )
                .await
                .unwrap();
        }
        let mut attrs = BTreeMap::new();
        attrs.insert("tenant_id".to_owned(), AttrValue::String("t1".to_owned()));
        attrs.insert("region".to_owned(), AttrValue::String("apac".to_owned()));
        attrs.insert("tier".to_owned(), AttrValue::Int(1));
        attrs.insert("frozen".to_owned(), AttrValue::Bool(false));
        sites.push(BatchResource::new(uid, attrs));
    }

    let policy = r#"
        @id("allow-vip-site-group")
        permit(
            principal == Employee::"alice-hier",
            action == Site::Action::"View",
            resource in SiteGroup::"vip"
        );
    "#;
    let authorizer = CedarAuthorizer::build(&reg, policy, store)
        .unwrap()
        .with_audit_decisions(false);

    let batch_req = BatchAuthzRequest::new(
        alice.clone(),
        "Site::Action::\"View\"",
        "Site",
        sites.clone(),
        AuthContext::default(),
    );
    let batch_results = authorizer.authorize_batch(&batch_req).await.unwrap();
    let mut single_results = Vec::new();
    for site in &sites {
        let req = AuthzRequest::new(alice.clone(), "Site::Action::\"View\"")
            .with_resource(site.uid.clone(), site.attrs.clone());
        single_results.push(authorizer.inspect(&req).await.unwrap().is_allowed());
    }
    assert_eq!(batch_results, single_results);
    assert_eq!(batch_results.iter().filter(|&&ok| ok).count(), 10);

    // 受限 PAT 缺少能力时应全部拒绝
    let restricted_ctx = AuthContext::default().with_restricted_token(["Other::Action::\"Read\""]);
    let restricted_req = BatchAuthzRequest::new(
        alice,
        "Site::Action::\"View\"",
        "Site",
        sites,
        restricted_ctx,
    );
    let restricted_results = authorizer.authorize_batch(&restricted_req).await.unwrap();
    assert!(restricted_results.iter().all(|&ok| !ok));
}
