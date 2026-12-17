use super::CompiledPolicies;
use crate::auth::engine::builtin_policies::builtin_guardrail_policies;
use cedar_policy::{PolicySet, Schema, ValidationMode, Validator};
use kxed_core::auth::AuthzError;
use std::collections::{HashMap, HashSet};
use std::str::FromStr;

pub(super) fn compile_and_validate(
    schema: &Schema,
    policy_src: &str,
    include_builtin_guardrails: bool,
    authority_id: Option<String>,
    revision: u64,
) -> Result<CompiledPolicies, AuthzError> {
    let full_src = if include_builtin_guardrails {
        format!("{}\n{}", builtin_guardrail_policies(), policy_src)
    } else {
        policy_src.to_owned()
    };

    let policy_set = PolicySet::from_str(&full_src)
        .map_err(|err| AuthzError::Schema(format!("Cedar policy parse error: {err}")))?;

    // 校验 @id 注解唯一性并构建 PolicyId -> 可读名映射。
    let mut policy_names = HashMap::new();
    let mut seen_ids = HashSet::new();
    for policy in policy_set.policies() {
        let display = match policy.annotation("id") {
            Some(id) => {
                if !seen_ids.insert(id.to_owned()) {
                    return Err(AuthzError::Schema(format!(
                        "duplicate Cedar policy @id({id:?})"
                    )));
                }
                id.to_owned()
            }
            None => policy.id().to_string(),
        };
        policy_names.insert(policy.id().clone(), display);
    }

    let validator = Validator::new(schema.clone());
    let validation = validator.validate(&policy_set, ValidationMode::Strict);
    if !validation.validation_passed() {
        let errors: Vec<String> = validation
            .validation_errors()
            .map(|err| err.to_string())
            .collect();
        return Err(AuthzError::Schema(format!(
            "Cedar policy strict validation failed ({} error(s)): {}",
            errors.len(),
            errors.join("; ")
        )));
    }

    Ok(CompiledPolicies {
        policy_set,
        policy_names,
        authority_id,
        revision,
    })
}
