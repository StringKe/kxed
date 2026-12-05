use crate::authz::engine::{compile, Request};
use crate::authz::{
    AuthorizationConfig, GroupingRule, ObjectMatch, PolicyAction, PolicyEffect, PolicyPrincipal,
    PolicyRule,
};
use kxed_core::access::Grants;
use kxed_core::GuardName;

/// INV-26 穷举有界模型检验：遍历全部 128 种 `(abilities, id/role/perm allow/deny)` 组合及角色环，
/// 验证 deny 恒压过 allow、受限 token 的 identity/role allow 永不生效，且 grouping 环不导致自继承提权。
#[test]
fn inv26_bmc_deny_overrides_allow_and_restricted_abilities_exhaustive() {
    let default_guard = GuardName::new("web").unwrap();

    for mask in 0u8..128 {
        let has_abilities = (mask & 1) != 0;
        let id_allow = (mask & 2) != 0;
        let id_deny = (mask & 4) != 0;
        let role_allow = (mask & 8) != 0;
        let role_deny = (mask & 16) != 0;
        let perm_allow = (mask & 32) != 0;
        let perm_deny = (mask & 64) != 0;

        let mut policies = Vec::new();
        let mut push = |principal: PolicyPrincipal, object: &str, effect: PolicyEffect| {
            policies.push(PolicyRule {
                guard: None,
                principal,
                domain: "t1".to_owned(),
                object: object.to_owned(),
                object_match: ObjectMatch::Prefix,
                action: PolicyAction::method("GET"),
                effect,
            });
        };
        if id_allow {
            push(
                PolicyPrincipal::identity("alice"),
                "/api",
                PolicyEffect::Allow,
            );
        }
        if id_deny {
            push(
                PolicyPrincipal::identity("alice"),
                "/api/items",
                PolicyEffect::Deny,
            );
        }
        if role_allow {
            push(PolicyPrincipal::role("editor"), "/api", PolicyEffect::Allow);
        }
        if role_deny {
            push(
                PolicyPrincipal::role("editor"),
                "/api/items",
                PolicyEffect::Deny,
            );
        }
        if perm_allow {
            push(
                PolicyPrincipal::permission("items:read"),
                "/api",
                PolicyEffect::Allow,
            );
        }
        if perm_deny {
            push(
                PolicyPrincipal::permission("items:read"),
                "/api/items",
                PolicyEffect::Deny,
            );
        }
        // 加入与 subject 同名的角色规则，验证环 `alice -> editor -> alice` 不会触发 role("alice")。
        push(PolicyPrincipal::role("alice"), "/api", PolicyEffect::Allow);

        let config = AuthorizationConfig {
            policies,
            grouping: vec![
                GroupingRule {
                    guard: None,
                    subject: "alice".to_owned(),
                    role: "editor".to_owned(),
                    domain: "t1".to_owned(),
                },
                GroupingRule {
                    guard: None,
                    subject: "editor".to_owned(),
                    role: "alice".to_owned(),
                    domain: "t1".to_owned(),
                },
            ],
            public_paths: Vec::new(),
            protected_paths: Vec::new(),
        };

        let compiled = compile(&config, &default_guard).unwrap();
        let guard_policies = compiled.get(&default_guard).unwrap();
        let grants = Grants::permissions_only(["items:read"]).unwrap();
        let abilities_vec = vec!["items:read".to_owned()];
        let decision = guard_policies.decide(&Request {
            subject: "alice",
            domain: "t1",
            object: "/api/items",
            action: "GET",
            grants: &grants,
            abilities: has_abilities.then_some(abilities_vec.as_slice()),
        });

        let any_deny = id_deny || role_deny || perm_deny;
        let expected_allow = if has_abilities {
            perm_allow
        } else {
            id_allow || role_allow || perm_allow
        };
        assert_eq!(decision, expected_allow && !any_deny, "mask={mask:#09b}");
    }
}
