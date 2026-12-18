use super::support::build_record_registry;
use crate::auth::engine::authorizer::CedarAuthorizer;
use crate::auth::engine::store::{EntityStore, MemoryEntityStore, StoredEdge, StoredEntity};
use kxed_core::audit::Actor;
use kxed_core::auth::{
    AttrSchema, AttrType, AttrValue, AuthContext, Authorizer, AuthzError, AuthzRequest,
    ColumnMapping, EntityTypeSchema, EntityUid, FilterPlan, FilterRequest, PrincipalUid,
    SchemaRegistry,
};
use std::collections::BTreeMap;
use std::sync::Arc;

#[tokio::test]
async fn builtin_group_and_role_hierarchies_pass_schema_validation() {
    let mut reg = SchemaRegistry::new();
    reg.register_entity(EntityTypeSchema::new("Employee").with_member_of(["Group", "Role"]))
        .unwrap();
    let policy_src = r#"
        @id("allow-manage-users-via-nested-group-role")
        permit(
            principal in Role::"super_admin",
            action == Account::Action::"ManageUsers",
            resource
        );
    "#;
    let store = Arc::new(MemoryEntityStore::new());
    let actor = Actor::system();
    let emp = EntityUid::new("Employee", "1").unwrap();
    let sub_group = EntityUid::new("Group", "ops-sub").unwrap();
    let root_group = EntityUid::new("Group", "ops-root").unwrap();
    let role_admin = EntityUid::new("Role", "admin").unwrap();
    let role_super = EntityUid::new("Role", "super_admin").unwrap();

    store
        .grant_edge(
            StoredEdge::new(emp.clone(), sub_group.clone(), &actor, "g1"),
            &actor,
            "g1",
        )
        .await
        .unwrap();
    store
        .grant_edge(
            StoredEdge::new(sub_group, root_group.clone(), &actor, "g2"),
            &actor,
            "g2",
        )
        .await
        .unwrap();
    store
        .grant_edge(
            StoredEdge::new(root_group, role_admin.clone(), &actor, "g3"),
            &actor,
            "g3",
        )
        .await
        .unwrap();
    store
        .grant_edge(
            StoredEdge::new(role_admin, role_super, &actor, "g4"),
            &actor,
            "g4",
        )
        .await
        .unwrap();

    let authorizer = CedarAuthorizer::build(&reg, policy_src, store).unwrap();
    let decision = authorizer
        .inspect(&AuthzRequest::new(
            PrincipalUid::new("Employee", "1").unwrap(),
            "Account::Action::ManageUsers",
        ))
        .await
        .expect("nested Group/Role hierarchy must pass Cedar schema validation");
    assert!(decision.is_allowed());
}

#[tokio::test]
async fn extra_types_parents_and_attrs_project_cleanly_while_type_mismatch_still_fails() {
    let reg = build_record_registry();
    let policy_src = r#"
        @id("allow-view-in-role")
        permit(
            principal is AdminUser in Role::"viewer",
            action == Record::Action::"View",
            resource is Record
        ) when {
            principal.tenant_id == resource.tenant_id
        };
        @id("allow-list-in-role")
        permit(
            principal is AdminUser in Role::"viewer",
            action == Record::Action::"List",
            resource is Record
        ) when {
            principal.tenant_id == resource.tenant_id
        };
    "#;
    let store = Arc::new(MemoryEntityStore::new());
    let actor = Actor::system();
    let alice = EntityUid::new("AdminUser", "alice").unwrap();
    let role_viewer = EntityUid::new("Role", "viewer").unwrap();
    let undeclared_app_role = EntityUid::new("AppRole", "erp:operator").unwrap();
    let undeclared_dept = EntityUid::new("Department", "engineering").unwrap();

    store
        .upsert_entity(
            StoredEntity::new(alice.clone())
                .with_attr("tenant_id", AttrValue::String("t1".to_owned()))
                .with_attr(
                    "allowed_visibilities",
                    AttrValue::Set(vec![AttrValue::String("public".to_owned())]),
                )
                .with_attr("clearance", AttrValue::Int(5))
                .with_attr("email", AttrValue::String("alice@acme.test".to_owned()))
                .with_attr("unknown_extra_flag", AttrValue::Bool(true)),
            &actor,
            "seed alice with extra attrs",
        )
        .await
        .unwrap();
    store
        .grant_edge(
            StoredEdge::new(alice.clone(), role_viewer, &actor, "valid role"),
            &actor,
            "valid role",
        )
        .await
        .unwrap();
    store
        .grant_edge(
            StoredEdge::new(
                alice.clone(),
                undeclared_app_role.clone(),
                &actor,
                "cross-app role",
            ),
            &actor,
            "cross-app role",
        )
        .await
        .unwrap();
    store
        .grant_edge(
            StoredEdge::new(
                undeclared_app_role,
                undeclared_dept,
                &actor,
                "cross-app dept",
            ),
            &actor,
            "cross-app dept",
        )
        .await
        .unwrap();

    let authorizer = CedarAuthorizer::build(&reg, policy_src, store.clone()).unwrap();
    let mut rec_attrs = BTreeMap::new();
    rec_attrs.insert("id".to_owned(), AttrValue::Int(1));
    rec_attrs.insert("tenant_id".to_owned(), AttrValue::String("t1".to_owned()));
    rec_attrs.insert("owner_id".to_owned(), AttrValue::String("alice".to_owned()));
    rec_attrs.insert(
        "visibility".to_owned(),
        AttrValue::String("public".to_owned()),
    );
    rec_attrs.insert("amount".to_owned(), AttrValue::Int(10));
    rec_attrs.insert("locked".to_owned(), AttrValue::Bool(false));

    let decision = authorizer
        .inspect(
            &AuthzRequest::new(
                PrincipalUid::new("AdminUser", "alice").unwrap(),
                "Record::Action::\"View\"",
            )
            .with_resource(EntityUid::new("Record", "1").unwrap(), rec_attrs),
        )
        .await
        .expect("shared store extra entities/edges/attrs must project cleanly");
    assert!(decision.is_allowed());

    let plan = authorizer
        .plan_filter(&FilterRequest::new(
            PrincipalUid::new("AdminUser", "alice").unwrap(),
            "Record::Action::\"List\"",
            "Record",
            vec![ColumnMapping::new(
                "tenant_id",
                "tenant_id",
                AttrType::String,
                false,
            )],
            AuthContext::new(),
        ))
        .await
        .expect("plan_filter must also project shared store entities cleanly");
    assert!(!matches!(plan, FilterPlan::DenyAll));

    // 已声明属性的类型不匹配仍必须被 Cedar Schema 严格校验拦截（绝不静默放过）
    let mut bad_reg = SchemaRegistry::new();
    bad_reg
        .register_entity(
            EntityTypeSchema::new("Employee")
                .with_member_of(["Role"])
                .with_attr("level", AttrSchema::optional(AttrType::Long)),
        )
        .unwrap();
    let bad_store = Arc::new(MemoryEntityStore::new());
    let bob = EntityUid::new("Employee", "bob").unwrap();
    bad_store
        .upsert_entity(
            StoredEntity::new(bob).with_attr("level", AttrValue::String("not-a-number".to_owned())),
            &actor,
            "seed wrong attr type",
        )
        .await
        .unwrap();
    let bad_authz = CedarAuthorizer::build(
        &bad_reg,
        r#"@id("p") permit(principal is Employee, action == Account::Action::"ManageUsers", resource);"#,
        bad_store,
    )
    .unwrap();
    let err = bad_authz
        .inspect(&AuthzRequest::new(
            PrincipalUid::new("Employee", "bob").unwrap(),
            "Account::Action::ManageUsers",
        ))
        .await
        .expect_err("type mismatch on declared attr must still fail schema validation");
    assert!(matches!(err, AuthzError::Schema(_)), "got {err:?}");
}

#[tokio::test]
async fn builtin_debug_inspect_action_passes_schema_validation_for_allow_and_deny() {
    let mut reg = SchemaRegistry::new();
    reg.register_entity(EntityTypeSchema::new("Employee").with_member_of(["Group", "Role"]))
        .unwrap();
    for owner in ["alice", "bob", "员工"] {
        for panel in ["bar", "面板"] {
            let policy = format!(
                r#"
                    @id("allow-debug-bar")
                    permit(
                        principal == Employee::"{owner}",
                        action == Debug::Action::"Inspect",
                        resource == Debug::"{panel}"
                    );
                "#
            );
            let authorizer =
                CedarAuthorizer::build(&reg, &policy, Arc::new(MemoryEntityStore::new()))
                    .expect("builtin Debug entity and Debug::Action::Inspect must compile");
            for employee in ["alice", "bob", "员工", "alice-2"] {
                for target in ["bar", "面板", "bar-2"] {
                    let request = AuthzRequest::new(
                        PrincipalUid::new("Employee", employee).unwrap(),
                        r#"Debug::Action::"Inspect""#,
                    )
                    .with_resource(EntityUid::new("Debug", target).unwrap(), BTreeMap::new());
                    let decision = authorizer.inspect(&request).await.unwrap();
                    assert_eq!(
                        decision.is_allowed(),
                        employee == owner && target == panel,
                        "{owner} / {panel} → {employee} / {target}"
                    );
                }
            }
        }
    }
}
