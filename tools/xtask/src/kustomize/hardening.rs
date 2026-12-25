use super::json_path::{at, boolean, contract, integer, sequence, text};
use anyhow::Result;
use serde_norway::Value;

/// 通用基座的占位 image 与示例 overlay 换成的 kind 本地 image；其余部署必须固定到 digest。
const LOCAL_IMAGES: [&str; 2] = ["kxed-app:local", "kxed-full-backend:local"];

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
        LOCAL_IMAGES.contains(&image) || immutable,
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

/// 进程收到 SIGTERM 后的最坏等待加余量（含摘流段），构成见 docs/reference/SPEC.md 第 13 节。
pub(crate) const PROCESS_SHUTDOWN_WINDOW_SECS: i64 = 30;

/// 进程收到 SIGTERM 先自己撤回 readiness 等 endpoint 摘除传播，preStop sleep 会把这段等待算两次。
pub(crate) fn validate_shutdown_window(pod: &Value, container: &Value, name: &str) -> Result<()> {
    contract(
        at(container, &["lifecycle", "preStop"]).is_none(),
        format!(
            "Deployment/{name} must not set a preStop hook: the process withdraws readiness itself after SIGTERM"
        ),
    )?;
    contract(
        integer(pod, &["terminationGracePeriodSeconds"]) == Some(PROCESS_SHUTDOWN_WINDOW_SECS),
        format!(
            "Deployment/{name} terminationGracePeriodSeconds must equal the {PROCESS_SHUTDOWN_WINDOW_SECS} second process shutdown window"
        ),
    )
}

pub(crate) fn validate_pod_security(pod: &Value, name: &str) -> Result<()> {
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

#[cfg(test)]
mod tests {
    use super::validate_shutdown_window;
    use serde_norway::Value;

    fn yaml(value: serde_json::Value) -> Value {
        serde_norway::to_value(value).unwrap()
    }

    fn window(grace: i64, container: serde_json::Value) -> anyhow::Result<()> {
        let pod = yaml(serde_json::json!({ "terminationGracePeriodSeconds": grace }));
        validate_shutdown_window(&pod, &yaml(container), "kxed-test")
    }

    #[test]
    fn grace_period_equals_the_process_window() {
        window(30, serde_json::json!({})).unwrap();
        for grace in [25, 35] {
            let error = window(grace, serde_json::json!({}))
                .unwrap_err()
                .to_string();
            assert!(
                error.contains("process shutdown window"),
                "{grace}: {error}"
            );
        }
    }

    #[test]
    fn a_pre_stop_hook_is_rejected() {
        let sleeping = serde_json::json!({ "lifecycle": { "preStop": { "exec": { "command": ["/bin/sleep", "5"] } } } });
        let error = window(30, sleeping).unwrap_err().to_string();
        assert!(error.contains("must not set a preStop hook"), "{error}");
    }
}
