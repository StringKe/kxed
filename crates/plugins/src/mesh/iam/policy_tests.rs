use crate::mesh::iam::{AppManifest, PermissionSpec, QuadPolicy, ResolvedAccess};

fn resolved(permissions: &[&str], is_super_admin: bool) -> ResolvedAccess {
    ResolvedAccess {
        user_id: "u1".to_owned(),
        tenant_id: "default".to_owned(),
        app_slug: "crm".to_owned(),
        roles: Vec::new(),
        permissions: permissions.iter().map(|p| (*p).to_owned()).collect(),
        is_super_admin,
        version: 1,
        accessible_apps: Vec::new(),
    }
}

#[test]
fn permission_specs_and_manifest_stay_single_source_of_truth() {
    let policy = QuadPolicy::new("crm", "sales", "order")
        .with_resource_label("订单")
        .crud()
        .with_restore()
        .action("approve", "审批")
        .with_labels([("update", "修改")])
        .with_descriptions([("approve", "财务审批通过后自动出库")]);

    let specs = policy.permission_specs();
    let expected = vec![
        PermissionSpec::new("crm:sales:order:list", "订单 - 列表"),
        PermissionSpec::new("crm:sales:order:view", "订单 - 查看"),
        PermissionSpec::new("crm:sales:order:create", "订单 - 新建"),
        PermissionSpec::new("crm:sales:order:update", "订单 - 修改"),
        PermissionSpec::new("crm:sales:order:delete", "订单 - 删除"),
        PermissionSpec::new("crm:sales:order:restore", "订单 - 恢复"),
        PermissionSpec::new("crm:sales:order:approve", "订单 - 审批")
            .with_description("财务审批通过后自动出库"),
    ];
    assert_eq!(specs, expected);

    let via_permissions =
        AppManifest::new("crm", "CRM", "/admin").with_permissions(policy.permission_specs());
    let via_policy = AppManifest::new("crm", "CRM", "/admin").with_policy(&policy);
    assert_eq!(via_permissions, via_policy);
    assert_eq!(via_policy.permissions.len(), 7);
}

#[test]
fn can_resolved_action_checks_declared_actions_and_super_admin() {
    let policy = QuadPolicy::new("crm", "sales", "order")
        .read_only()
        .action_with_description("approve", "审批", "审批订单");

    let super_admin = resolved(&[], true);
    assert!(policy.can_resolved_action(&super_admin, "list"));
    assert!(policy.can_resolved_action(&super_admin, "view"));
    assert!(policy.can_resolved_action(&super_admin, "approve"));
    // 未在策略中声明的动作即使超管也不能通过，确保清单与运行时严格一致。
    assert!(!policy.can_resolved_action(&super_admin, "delete"));

    let approver = resolved(&["crm:sales:order:view", "crm:sales:order:approve"], false);
    assert!(!policy.can_resolved_action(&approver, "list"));
    assert!(policy.can_resolved_action(&approver, "view"));
    assert!(policy.can_resolved_action(&approver, "approve"));

    let wildcard = resolved(&["crm:sales:*"], false);
    assert!(policy.can_resolved_action(&wildcard, "list"));
    assert!(policy.can_resolved_action(&wildcard, "approve"));
    assert!(!policy.can_resolved_action(&wildcard, "delete"));
}

#[cfg(feature = "livecell-fly")]
#[test]
fn quad_policy_access_and_can_action_for_viewer() {
    use kxed_livecell::fly::{ResourceAccess, ResourceOperation};
    use kxed_livecell::{Viewer, ViewerGrants};

    let crud_policy = QuadPolicy::new("crm", "sales", "order")
        .crud()
        .with_restore()
        .action("approve", "审批");
    let read_only_policy = QuadPolicy::new("crm", "audit", "log").read_only();

    // 匿名访问者一律无权。
    let anon = Viewer::anonymous().with_grants(ViewerGrants::new().with_super_admin(true));
    assert_eq!(crud_policy.access(&anon), ResourceAccess::none());
    assert!(!crud_policy.can_action(&anon, "approve"));

    // 超管获得策略声明的全部标准操作，但只读策略绝不放开写操作。
    let super_admin =
        Viewer::authenticated("root").with_grants(ViewerGrants::new().with_super_admin(true));
    assert_eq!(
        crud_policy.access(&super_admin),
        ResourceAccess::all().allow(ResourceOperation::Restore)
    );
    assert!(crud_policy.can_action(&super_admin, "approve"));
    assert!(!crud_policy.can_action(&super_admin, "undeclared"));
    assert_eq!(
        read_only_policy.access(&super_admin),
        ResourceAccess::none()
            .allow(ResourceOperation::List)
            .allow(ResourceOperation::View)
    );

    // 细粒度四元组授权与自定义动作判定。
    let editor = Viewer::authenticated("alice").with_grants(
        ViewerGrants::new()
            .with_permission("crm:sales:order:list")
            .with_permission("crm:sales:order:update")
            .with_permission("crm:sales:order:approve"),
    );
    assert_eq!(
        crud_policy.access(&editor),
        ResourceAccess::none()
            .allow(ResourceOperation::List)
            .allow(ResourceOperation::Update)
    );
    assert!(crud_policy.can_action(&editor, "approve"));
    assert!(!crud_policy.can_action(&editor, "delete"));
    assert!(!crud_policy.can_action(&editor, "restore"));

    // 通配符授权：只放行策略声明内的动作。
    let domain_admin = Viewer::authenticated("bob")
        .with_grants(ViewerGrants::new().with_permission("crm:sales:order:*"));
    assert_eq!(
        crud_policy.access(&domain_admin),
        ResourceAccess::all().allow(ResourceOperation::Restore)
    );
    assert!(crud_policy.can_action(&domain_admin, "approve"));
    assert!(!crud_policy.can_action(&domain_admin, "purge"));
}
