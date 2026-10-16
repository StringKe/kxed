use super::json_path::{boolean, contract, integer, sequence, text};
use anyhow::{bail, Result};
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

/// 进程收到 SIGTERM 后的最坏等待加余量，构成见 docs/SPEC.md 第 13 节。
const PROCESS_SHUTDOWN_WINDOW_SECS: i64 = 20;

/// Kubernetes 的宽限期从 preStop 开始计时，它必须同时覆盖 endpoint 摘除传播的等待与进程自己的停机窗口。
pub(crate) fn validate_shutdown_window(pod: &Value, container: &Value, name: &str) -> Result<()> {
    let command = sequence(
        container,
        &["lifecycle", "preStop", "exec", "command"],
        &format!("Deployment/{name} preStop command"),
    )?;
    let delay = match command {
        [program, seconds] if program.as_str() == Some("/bin/sleep") => seconds
            .as_str()
            .and_then(|seconds| seconds.parse::<i64>().ok())
            .filter(|seconds| *seconds > 0),
        _ => None,
    };
    let Some(delay) = delay else {
        bail!("Deployment/{name} preStop must be /bin/sleep <seconds> so endpoint removal propagates before SIGTERM");
    };
    contract(
        integer(pod, &["terminationGracePeriodSeconds"])
            == Some(delay + PROCESS_SHUTDOWN_WINDOW_SECS),
        format!(
            "Deployment/{name} terminationGracePeriodSeconds must equal the {delay} second preStop plus the {PROCESS_SHUTDOWN_WINDOW_SECS} second process shutdown window"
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

    fn window(grace: i64, command: serde_json::Value) -> anyhow::Result<()> {
        let pod = yaml(serde_json::json!({ "terminationGracePeriodSeconds": grace }));
        let container = yaml(
            serde_json::json!({ "lifecycle": { "preStop": { "exec": { "command": command } } } }),
        );
        validate_shutdown_window(&pod, &container, "kxed-test")
    }

    #[test]
    fn grace_period_covers_the_pre_stop_delay_and_the_process_window() {
        window(25, serde_json::json!(["/bin/sleep", "5"])).unwrap();
        let error = window(20, serde_json::json!(["/bin/sleep", "5"]))
            .unwrap_err()
            .to_string();
        assert!(error.contains("process shutdown window"), "{error}");
    }

    #[test]
    fn workloads_without_a_sleeping_pre_stop_are_rejected() {
        let missing = validate_shutdown_window(
            &yaml(serde_json::json!({ "terminationGracePeriodSeconds": 20 })),
            &yaml(serde_json::json!({})),
            "kxed-test",
        )
        .unwrap_err()
        .to_string();
        assert!(missing.contains("preStop command"), "{missing}");
        for command in [
            serde_json::json!(["/bin/sleep", "0"]),
            serde_json::json!(["/bin/true"]),
            serde_json::json!(["sh", "-c", "sleep 5"]),
        ] {
            let error = window(25, command.clone()).unwrap_err().to_string();
            assert!(error.contains("/bin/sleep <seconds>"), "{command}: {error}");
        }
    }
}
