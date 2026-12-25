use super::launchd::{LaunchdPlist, LaunchdPrintState, parse_print_output};
use super::systemd::place_unit;
use super::unit::{ServiceUnit, is_plain_name, is_plain_path};
use super::{SERVICE_SHOW, SETUP};
use crate::App;
use crate::app::cli::builtin::tests::call;
use kxed_core::ConfigLoader;
use kxed_core::command::{Output, ParsedArgs};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;

fn app(environment: &str) -> App {
    let loader = ConfigLoader::new()
        .read_process_environment(false)
        .environment(environment)
        .expect("environment name");
    App::new().config(loader)
}

async fn setup_rows(workdir: &Path, environment: &str) -> Vec<(String, String, String)> {
    let mut args = ParsedArgs::new();
    args.push("workdir", workdir.display().to_string());
    let outcome = call(&SETUP, app(environment), args).await;
    assert_eq!(outcome.code, 0);
    let Value::Array(rows) = outcome.output.to_json() else {
        panic!("setup returns a table");
    };
    rows.iter()
        .map(|row| {
            let cell = |key: &str| row[key].as_str().expect(key).to_owned();
            (cell("item"), cell("path"), cell("state"))
        })
        .collect()
}

/// 第一次建出全部目录（含 logs）与 `.env`；第二次全部报 exists，手改过的 `.env` 原样保留。
#[tokio::test]
async fn setup_creates_the_layout_once_and_keeps_existing_files() {
    let root = tempfile::tempdir().expect("tempdir");
    let workdir = root.path().join("srv/app");
    let first = setup_rows(&workdir, "staging").await;
    let expected = [
        ("workdir", workdir.clone()),
        ("config", workdir.join("config")),
        ("environment", workdir.join("config/environments/staging")),
        ("data", workdir.join("data")),
        ("logs", workdir.join("logs")),
        ("dotenv", workdir.join(".env")),
    ];
    assert_eq!(first.len(), expected.len());
    for ((item, path, state), (want, want_path)) in first.iter().zip(&expected) {
        assert_eq!(
            (item.as_str(), path.as_str(), state.as_str()),
            (*want, want_path.display().to_string().as_str(), "created")
        );
    }
    assert_eq!(
        std::fs::read_to_string(workdir.join(".env")).unwrap(),
        "KXED_ENV=staging\n"
    );
    std::fs::write(
        workdir.join(".env"),
        "KXED_ENV=staging\nKXED__SERVER__HTTP__BIND=127.0.0.1:0\n",
    )
    .unwrap();
    let second = setup_rows(&workdir, "staging").await;
    assert!(
        second.iter().all(|(_, _, state)| state == "exists"),
        "{second:?}"
    );
    assert!(
        std::fs::read_to_string(workdir.join(".env"))
            .unwrap()
            .contains("KXED__SERVER")
    );
    let report = ConfigLoader::new()
        .root(&workdir)
        .read_process_environment(false)
        .load();
    let sources = report.expect("the layout loads").sources().clone();
    assert_eq!(sources.environment, "staging");
    assert!(sources.environment_overlay);
}

#[tokio::test]
async fn setup_refuses_a_file_where_a_directory_belongs() {
    let root = tempfile::tempdir().expect("tempdir");
    std::fs::write(root.path().join("data"), "keep").unwrap();
    let mut args = ParsedArgs::new();
    args.push("workdir", root.path().display().to_string());
    let error = match (SETUP.run)(app("local"), args).await {
        Ok(_) => panic!("a file named data is not a data directory"),
        Err(error) => error,
    };
    assert!(error.to_string().contains("is not a directory"), "{error}");
    assert_eq!(
        std::fs::read_to_string(root.path().join("data")).unwrap(),
        "keep"
    );
}

fn ec2() -> String {
    ServiceUnit {
        description: "kxed full backend",
        user: Some("kxed"),
        group: Some("kxed"),
        state_directory: Some("kxed"),
        working_directory: "/var/lib/kxed",
        environment_file: Some("/etc/kxed/kxed.env"),
        checks: &[
            "/usr/bin/sha256sum --check /etc/kxed/kxed.sha256",
            "/usr/bin/test -r ${KXED_CONFIG_DIR}/environments/${KXED_ENV}/tasks.toml",
            "/usr/bin/test -r ${KXED_CONFIG_DIR}/environments/${KXED_ENV}/auth.toml",
        ],
        binary: "/opt/kxed/bin/kxed-example-full-backend",
        memory_max: Some("512M"),
        protect_home: "true",
        writable: None,
        user_mode: false,
        allow_privileged_ports: false,
    }
    .render()
}

/// 仓库里的 EC2 unit 是同一份模板按 EC2 参数渲染的结果；改模板或改文件的任何一边，这里都会失败。
#[test]
fn the_ec2_unit_is_rendered_from_the_setup_template() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../deploy/ec2/kxed.service");
    let committed = std::fs::read_to_string(&path).expect("deploy/ec2/kxed.service");
    assert_eq!(ec2(), committed);
}

#[test]
fn user_mode_systemd_unit_omits_root_sandbox_and_targets_default() {
    let rendered = ServiceUnit {
        description: "my-app",
        user: Some("1000"),
        group: Some("1000"),
        state_directory: Some("my-app"),
        working_directory: "/home/alice/.local/share/my-app",
        environment_file: Some("/home/alice/.local/share/my-app/.env"),
        checks: &[],
        binary: "/home/alice/.local/bin/my-app",
        memory_max: Some("512M"),
        protect_home: "read-only",
        writable: Some("/home/alice/.local/share/my-app"),
        user_mode: true,
        allow_privileged_ports: true,
    }
    .render();
    for kept in [
        "Type=notify",
        "WatchdogSec=30s",
        "WorkingDirectory=/home/alice/.local/share/my-app",
        "Environment=MALLOC_ARENA_MAX=2",
        "EnvironmentFile=/home/alice/.local/share/my-app/.env",
        "ExecStart=/bin/sh -c '/home/alice/.local/bin/my-app config check && exec /home/alice/.local/bin/my-app'",
        "Restart=on-failure",
        "RestartSec=2s",
        "RestartPreventExitStatus=78",
        "MemoryMax=512M",
        "KillSignal=SIGTERM",
        "TimeoutStopSec=30s",
        "WantedBy=default.target",
    ] {
        assert!(rendered.contains(kept), "missing `{kept}` in:\n{rendered}");
    }
    for omitted in [
        "User=",
        "Group=",
        "StateDirectory=",
        "ProtectSystem=",
        "ProtectHome=",
        "ReadWritePaths=",
        "ProtectKernelTunables=",
        "ProtectKernelModules=",
        "ProtectControlGroups=",
        "RestrictSUIDSGID=",
        "LockPersonality=",
        "MemoryDenyWriteExecute=",
        "RestrictRealtime=",
        "SystemCallArchitectures=",
        "AmbientCapabilities=",
        "CapabilityBoundingSet=",
        "WantedBy=multi-user.target",
    ] {
        assert!(
            !rendered.contains(omitted),
            "unexpected `{omitted}` in user unit:\n{rendered}"
        );
    }
}

#[test]
fn placing_a_unit_never_overwrites_without_force_and_replaces_with_force() {
    let root = tempfile::tempdir().expect("tempdir");
    let path = root.path().join("app.service");
    assert_eq!(place_unit(&path, "one\n", false).unwrap(), "created");
    assert_eq!(place_unit(&path, "one\n", false).unwrap(), "exists");
    let error = place_unit(&path, "two\n", false).expect_err("different content is refused");
    assert!(
        error.to_string().contains("nothing was overwritten"),
        "{error}"
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "one\n");

    assert_eq!(place_unit(&path, "two\n", true).unwrap(), "updated");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "two\n");
    let names: Vec<_> = std::fs::read_dir(root.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(names, ["app.service"]);
}

#[test]
fn unit_paths_with_shell_or_specifier_characters_are_refused() {
    for accepted in ["/srv/app", "/opt/kxed/bin/app-1.2_x+y@z"] {
        assert!(is_plain_path(accepted), "{accepted}");
    }
    let refused = [
        "",
        "/srv/my app",
        "/srv/100%",
        "/srv/$HOME",
        "/srv/a'b",
        "/srv/a\nb",
        "/srv/中",
    ];
    for bad in refused {
        assert!(!is_plain_path(bad), "{bad:?}");
    }
    assert!(is_plain_name("my-app_1.0") && !is_plain_name("a/b") && !is_plain_name(".."));
}

#[test]
fn launchd_plist_renders_escaped_xml_with_supervisor_and_env() {
    let mut environment = BTreeMap::new();
    environment.insert("KXED_ENV".to_owned(), "production".to_owned());
    environment.insert("SPECIAL".to_owned(), "a&b<c>'\"d".to_owned());
    let plist = LaunchdPlist {
        name: "my-app",
        binary: "/Users/dev/.local/bin/my-app",
        working_directory: "/Users/dev/.local/share/my-app",
        environment,
    }
    .render();
    for expected in [
        "<key>Label</key>\n  <string>io.kxed.my-app</string>",
        "<string>/Users/dev/.local/bin/my-app</string>",
        "<string>service</string>",
        "<string>run</string>",
        "<string>--workdir</string>",
        "<key>RunAtLoad</key>\n  <true/>",
        "<key>Crashed</key>\n    <true/>",
        "<key>ExitTimeOut</key>\n  <integer>30</integer>",
        "<string>/Users/dev/.local/share/my-app/logs/my-app.out.log</string>",
        "<string>/Users/dev/.local/share/my-app/logs/my-app.err.log</string>",
        "<key>KXED_ENV</key>\n    <string>production</string>",
        "<string>a&amp;b&lt;c&gt;&apos;&quot;d</string>",
    ] {
        assert!(
            plist.contains(expected),
            "missing `{expected}` in:\n{plist}"
        );
    }
}

#[test]
fn launchd_print_output_is_parsed_into_state_fields() {
    let sample = r#"
gui/501/io.kxed.demo = {
    active count = 1
    state = running
    pid = 4219
    working directory = /Users/dev/.local/share/demo
}
"#;
    assert_eq!(
        parse_print_output(sample),
        LaunchdPrintState {
            loaded: true,
            state: "running".to_owned(),
            pid: "4219".to_owned(),
            working_directory: "/Users/dev/.local/share/demo".to_owned(),
        }
    );
}

async fn render_show(workdir: &Path, format: &str, flags: &[&'static str]) -> String {
    let mut args = ParsedArgs::new();
    args.push("workdir", workdir.display().to_string());
    args.push("name", "demo");
    args.push("format", format);
    for flag in flags {
        args.set_flag(flag);
    }
    let outcome = call(&SERVICE_SHOW, app("local"), args).await;
    assert_eq!(outcome.code, 0);
    match outcome.output {
        Output::Text(text) => text,
        _ => panic!("service show outputs text"),
    }
}

#[tokio::test]
async fn service_show_renders_systemd_and_launchd_without_touching_system() {
    let root = tempfile::tempdir().expect("tempdir");
    let unit = render_show(root.path(), "systemd", &["user"]).await;
    assert!(unit.contains("Description=demo"), "{unit}");
    assert!(unit.contains("WantedBy=default.target"), "{unit}");
    let plist = render_show(root.path(), "launchd", &[]).await;
    assert!(plist.contains("<string>io.kxed.demo</string>"), "{plist}");
}

#[tokio::test]
async fn service_show_privileged_ports_adds_capabilities_only_in_system_unit() {
    let root = tempfile::tempdir().expect("tempdir");
    let plain = render_show(root.path(), "systemd", &[]).await;
    let user = render_show(root.path(), "systemd", &["user", "privileged-ports"]).await;
    for unit in [plain, user] {
        assert!(!unit.contains("AmbientCapabilities="), "{unit}");
        assert!(!unit.contains("CapabilityBoundingSet="), "{unit}");
    }
    let privileged = render_show(root.path(), "systemd", &["privileged-ports"]).await;
    let block = "NoNewPrivileges=true\nAmbientCapabilities=CAP_NET_BIND_SERVICE\nCapabilityBoundingSet=CAP_NET_BIND_SERVICE\nPrivateTmp=true";
    assert!(privileged.contains(block), "{privileged}");
}

#[tokio::test]
async fn setup_keygen_prints_valid_env_line_and_rejects_startup_flag() {
    let mut args = ParsedArgs::new();
    args.set_flag("keygen");
    let outcome = call(&SETUP, app("local"), args).await;
    assert_eq!(outcome.code, 0);
    let Value::String(line) = outcome.output.to_json() else {
        panic!("setup --keygen returns a text line");
    };
    let key = line.strip_prefix("KXED__APP__KEY=").expect("env prefix");
    assert!(kxed_core::crypto::AppKey::from_base64(key).is_ok());

    let mut conflict = ParsedArgs::new();
    conflict.set_flag("keygen");
    conflict.set_flag("startup");
    let err = (SETUP.run)(app("local"), conflict)
        .await
        .err()
        .expect("conflict");
    assert!(err.to_string().contains("--startup"), "{err}");
}
