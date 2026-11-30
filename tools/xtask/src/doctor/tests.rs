use super::{needed, probe, Purpose, TOOLS};

fn tool(name: &str) -> &'static super::Tool {
    TOOLS.iter().find(|tool| tool.name == name).unwrap()
}

#[test]
fn a_missing_program_is_reported_and_a_present_one_returns_its_version() {
    assert_eq!(
        probe(&[&["kxed-tool-that-does-not-exist", "--version"]]),
        None
    );
    assert_eq!(probe(&[&["sh", "-c", "exit 3"]]), None);
    let version = probe(&[
        &["kxed-tool-that-does-not-exist"],
        &["sh", "-c", "echo tool 1.2.3"],
    ]);
    assert_eq!(version.as_deref(), Some("tool 1.2.3"));
}

/// `gate --only msrv` 不应因为没装 Chrome 或 vp 而失败。
#[test]
fn the_gate_checks_only_tools_its_planned_steps_use() {
    let msrv: &[&str] = &["msrv"];
    assert!(needed(tool("rustup"), Purpose::Gate, Some(msrv)));
    for name in [
        "vp",
        "Chrome",
        "cargo-audit",
        "cargo-nextest",
        "PHP",
        "Composer",
    ] {
        assert!(!needed(tool(name), Purpose::Gate, Some(msrv)), "{name}");
    }
    assert!(needed(
        tool("Chrome"),
        Purpose::Gate,
        Some(&["browser-test"])
    ));
    assert!(needed(
        tool("vp"),
        Purpose::Gate,
        Some(&["vite-plugin-check"])
    ));
    assert!(needed(
        tool("vp"),
        Purpose::Gate,
        Some(&["vite-integration"])
    ));
    let test: &[&str] = &["test"];
    assert!(needed(tool("Chrome"), Purpose::Gate, Some(test)));
    assert!(!needed(tool("vp"), Purpose::Gate, Some(test)));
    assert!(!needed(
        tool("Chrome"),
        Purpose::Gate,
        Some(&["test-build"])
    ));
    assert!(needed(tool("cargo-audit"), Purpose::Gate, None));
    assert!(
        needed(tool("cargo-deny"), Purpose::Gate, None),
        "desktop-check audits desktop/Cargo.lock"
    );
    assert!(!needed(tool("cargo-deny"), Purpose::Gate, Some(test)));
    assert!(needed(
        tool("cargo-deny"),
        Purpose::Release,
        Some(&["license"])
    ));
    assert!(needed(tool("cargo-fuzz"), Purpose::Fuzz, None));
    assert!(needed(tool("docker"), Purpose::Services, None));
    let nightly = tool("fuzz nightly");
    assert!(needed(nightly, Purpose::Gate, Some(&["fuzz-check"])));
    assert!(!needed(nightly, Purpose::Gate, Some(msrv)));
}

/// `/openapi.json` 的 lint 经 npx 运行 `@redocly/cli`，只在计划含 `rpc-targets` 时要求它。
#[test]
fn npx_is_required_exactly_when_the_openapi_lint_step_is_planned() {
    let npx = tool("npx");
    assert!(needed(npx, Purpose::Gate, Some(&["rpc-targets"])));
    assert!(needed(npx, Purpose::Gate, None));
    assert!(!needed(npx, Purpose::Gate, Some(&["msrv"])));
    assert!(!needed(npx, Purpose::Release, None));
    assert_eq!(npx.candidates.len(), 1);
    assert_eq!(npx.candidates[0], ["npx", "--version"]);
}

/// `cloudflare build` 只交叉编译，要 zig 与 cargo-zigbuild；`deploy` 另要 Docker 构建镜像、npx 运行 wrangler。
#[test]
fn cloudflare_build_needs_the_cross_compiler_and_deploy_adds_docker_and_npx() {
    let build: &[&str] = &["cloudflare-build"];
    let deploy: &[&str] = &["cloudflare-build", "cloudflare-deploy"];
    for name in ["zig", "cargo-zigbuild"] {
        assert!(
            needed(tool(name), Purpose::Cloudflare, Some(build)),
            "{name}"
        );
        assert!(!needed(tool(name), Purpose::Gate, None), "{name}");
    }
    for name in ["docker", "npx"] {
        assert!(
            !needed(tool(name), Purpose::Cloudflare, Some(build)),
            "{name}"
        );
        assert!(
            needed(tool(name), Purpose::Cloudflare, Some(deploy)),
            "{name}"
        );
    }
}

/// 探测与安装提示里的日期要跟 `fuzz/rust-toolchain.toml` 一起改，否则 gate 预检查的是另一个 nightly。
#[test]
fn the_fuzz_toolchain_probe_names_the_pinned_nightly() {
    let root = crate::support::workspace_root();
    let channel = crate::support::toolchain::parse_channel(
        &std::fs::read_to_string(root.join("fuzz/rust-toolchain.toml")).unwrap(),
        "fuzz/rust-toolchain.toml",
    )
    .unwrap();
    let nightly = tool("fuzz nightly");
    assert_eq!(nightly.candidates[0][2], channel);
    assert!(nightly.install.contains(&channel), "{}", nightly.install);
}
