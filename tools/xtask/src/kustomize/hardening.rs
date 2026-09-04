use super::helpers::{boolean, contract, sequence, text};
use anyhow::Result;
use serde_yaml_ng::Value;

pub(crate) fn validate_image(container: &Value, name: &str) -> Result<()> {
    let image = text(container, &["image"]).unwrap_or_default();
    let immutable = image.rsplit_once("@sha256:").is_some_and(|(name, digest)| {
        !name.is_empty()
            && digest.len() == 64
            && digest
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    });
    contract(
        image == "kxed-full-backend:local" || immutable,
        format!("Deployment/{name} must use the local image or an immutable sha256 digest"),
    )
}

pub(crate) fn validate_container_security(container: &Value, name: &str) -> Result<()> {
    contract(
        boolean(container, &["securityContext", "allowPrivilegeEscalation"]) == Some(false),
        format!("Deployment/{name} must disable privilege escalation"),
    )?;
    contract(
        boolean(container, &["securityContext", "readOnlyRootFilesystem"]) == Some(true),
        format!("Deployment/{name} must use a read-only root filesystem"),
    )?;
    let dropped = sequence(
        container,
        &["securityContext", "capabilities", "drop"],
        &format!("Deployment/{name} dropped capabilities"),
    )?;
    contract(
        dropped.len() == 1 && dropped[0].as_str() == Some("ALL"),
        format!("Deployment/{name} must drop every Linux capability"),
    )
}

pub(crate) fn validate_pod_security(pod: &Value, name: &str) -> Result<()> {
    contract(
        super::helpers::integer(pod, &["terminationGracePeriodSeconds"]) == Some(20),
        format!("Deployment/{name} must preserve the 20 second shutdown window"),
    )?;
    contract(
        boolean(pod, &["automountServiceAccountToken"]) == Some(false),
        format!("Deployment/{name} must not mount a Kubernetes API token"),
    )?;
    contract(
        boolean(pod, &["securityContext", "runAsNonRoot"]) == Some(true),
        format!("Deployment/{name} must run as non-root"),
    )?;
    contract(
        text(pod, &["securityContext", "seccompProfile", "type"]) == Some("RuntimeDefault"),
        format!("Deployment/{name} must use RuntimeDefault seccomp"),
    )
}
