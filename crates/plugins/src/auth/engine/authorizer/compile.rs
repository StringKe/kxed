use super::CompiledPolicies;
use crate::auth::engine::builtin_policies::builtin_guardrail_policies;
use crate::auth::engine::store::{to_cedar_uid, StoredPolicyTemplate, StoredTemplateLink};
use cedar_policy::{PolicyId, PolicySet, Schema, SlotId, Template, ValidationMode, Validator};
use kxed_core::auth::AuthzError;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::str::FromStr;

pub(super) fn load_policies_dir(dir: &Path) -> Result<String, AuthzError> {
    if !dir.exists() {
        return Ok(String::new());
    }
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .map_err(|err| {
            AuthzError::Schema(format!(
                "failed to read policies directory `{}`: {err}",
                dir.display()
            ))
        })?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().and_then(|e| e.to_str()) == Some("cedar"))
        .collect();
    files.sort();

    let mut combined = String::new();
    for file in files {
        let content = std::fs::read_to_string(&file).map_err(|err| {
            AuthzError::Schema(format!(
                "failed to read policy file `{}`: {err}",
                file.display()
            ))
        })?;
        combined.push_str(&content);
        combined.push('\n');
    }
    Ok(combined)
}

/// Cedar 的解析与 Strict 校验是纯计算，动作多的应用要几百毫秒，放到阻塞线程池，不占异步线程。
pub(crate) async fn offload<T: Send + 'static>(
    compile: impl FnOnce() -> Result<T, AuthzError> + Send + 'static,
) -> Result<T, AuthzError> {
    tokio::task::spawn_blocking(compile)
        .await
        .map_err(|error| {
            AuthzError::Unavailable(format!("Cedar compilation did not finish: {error}"))
        })?
}

pub(super) fn compile_and_validate(
    schema: &Schema,
    policy_src: &str,
    include_builtin_guardrails: bool,
    authority_id: Option<String>,
    revision: u64,
) -> Result<CompiledPolicies, AuthzError> {
    compile_and_validate_with_templates(
        schema,
        policy_src,
        &[],
        &[],
        include_builtin_guardrails,
        authority_id,
        revision,
    )
}

pub(super) fn compile_and_validate_with_templates(
    schema: &Schema,
    policy_src: &str,
    templates: &[StoredPolicyTemplate],
    links: &[StoredTemplateLink],
    include_builtin_guardrails: bool,
    authority_id: Option<String>,
    revision: u64,
) -> Result<CompiledPolicies, AuthzError> {
    let full_src = if include_builtin_guardrails {
        format!("{}\n{}", builtin_guardrail_policies(), policy_src)
    } else {
        policy_src.to_owned()
    };

    let mut policy_set = PolicySet::from_str(&full_src)
        .map_err(|err| AuthzError::Schema(format!("Cedar policy parse error: {err}")))?;

    let mut active_templates: HashSet<&str> = HashSet::with_capacity(templates.len());
    for tpl in templates {
        if !tpl.enabled {
            continue;
        }
        let template_id = PolicyId::new(&tpl.id);
        let parsed = Template::parse(Some(template_id), &tpl.source).map_err(|err| {
            AuthzError::Schema(format!(
                "Cedar policy template `{}` parse error: {err}",
                tpl.id
            ))
        })?;
        policy_set.add_template(parsed).map_err(|err| {
            AuthzError::Schema(format!(
                "Cedar policy template `{}` add error: {err}",
                tpl.id
            ))
        })?;
        active_templates.insert(tpl.id.as_str());
    }

    for link in links {
        if !active_templates.contains(link.template_id.as_str()) {
            continue;
        }
        let mut slot_vals = HashMap::with_capacity(2);
        if let Some(ref principal) = link.principal {
            slot_vals.insert(SlotId::principal(), to_cedar_uid(principal)?);
        }
        if let Some(ref resource) = link.resource {
            slot_vals.insert(SlotId::resource(), to_cedar_uid(resource)?);
        }
        policy_set
            .link(
                PolicyId::new(&link.template_id),
                PolicyId::new(&link.link_id),
                slot_vals,
            )
            .map_err(|err| {
                AuthzError::Schema(format!(
                    "Cedar template link `{}` (template `{}`) failed: {err}",
                    link.link_id, link.template_id
                ))
            })?;
    }

    // 静态策略校验 @id 注解唯一性；模板链接策略继承模板注解，以 link_id 作为唯一可读名。
    let mut policy_names = HashMap::new();
    let mut seen_ids = HashSet::new();
    for policy in policy_set.policies() {
        let display = if policy.is_static() {
            match policy.annotation("id") {
                Some(id) => {
                    if !seen_ids.insert(id.to_owned()) {
                        return Err(AuthzError::Schema(format!(
                            "duplicate Cedar policy @id({id:?})"
                        )));
                    }
                    id.to_owned()
                }
                None => policy.id().to_string(),
            }
        } else {
            policy.id().to_string()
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
