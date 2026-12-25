//! systemd service 的唯一模板：`setup --startup` 与仓库里的 `deploy/ec2/kxed.service` 都由它渲染，后者由测试逐字核对。

mod extras;

pub use extras::ServiceUnitExtras;

/// 部署之间不同的字段；其余行（停机信号与 30 秒窗口、78 不重启、sandbox）所有部署相同。
pub struct ServiceUnit<'a> {
    pub description: &'a str,
    pub user: Option<&'a str>,
    pub group: Option<&'a str>,
    pub state_directory: Option<&'a str>,
    pub working_directory: &'a str,
    pub environment_file: Option<&'a str>,
    pub checks: &'a [&'a str],
    pub binary: &'a str,
    pub memory_max: Option<&'a str>,
    /// `ProtectHome=` 的值；工作目录在 `/home` 下时只能是 `read-only`，再由 `ReadWritePaths=` 放开工作目录。
    pub protect_home: &'a str,
    pub writable: Option<&'a str>,
    /// `true` 时生成 `systemd --user` 单元：省略仅 root 可用的沙箱与身份字段，改用 `WantedBy=default.target`。
    pub user_mode: bool,
    /// `true` 且非 user 模式时授予 `CAP_NET_BIND_SERVICE`，允许非 root 服务直接绑定 80/443 等特权端口。
    pub allow_privileged_ports: bool,
}

impl ServiceUnit<'_> {
    pub fn render(&self) -> String {
        self.render_with_extras(&ServiceUnitExtras::default())
    }

    /// 带多机/模板扩展字段渲染 systemd 单元；`extras` 为默认空值时输出与 [`Self::render`] 逐字相同。
    pub fn render_with_extras(&self, extras: &ServiceUnitExtras<'_>) -> String {
        let mut wants = vec!["network-online.target"];
        wants.extend_from_slice(&extras.extra_wants);
        let mut after = vec!["network-online.target"];
        after.extend_from_slice(&extras.extra_after);
        let mut lines = vec![
            "[Unit]".to_owned(),
            format!("Description={}", self.description),
            format!("Wants={}", wants.join(" ")),
            format!("After={}", after.join(" ")),
        ];
        lines.extend(
            extras
                .condition_path_exists
                .iter()
                .map(|path| format!("ConditionPathExists={path}")),
        );
        if let Some(interval) = extras.start_limit_interval_sec {
            lines.push(format!("StartLimitIntervalSec={interval}"));
        }
        lines.extend([
            String::new(),
            "[Service]".to_owned(),
            "Type=notify".to_owned(),
        ]);
        let watchdog = extras.watchdog_sec.unwrap_or(Some("30s"));
        if let Some(sec) = watchdog {
            lines.push(format!("WatchdogSec={sec}"));
        }
        let optional = |key: &str, value: Option<&str>| value.map(|value| format!("{key}={value}"));
        if !self.user_mode {
            lines.extend(optional("User", self.user));
            lines.extend(optional("Group", self.group));
            if let Some(directory) = self.state_directory {
                lines.push(format!("StateDirectory={directory}"));
                lines.push("StateDirectoryMode=0700".to_owned());
            }
        }
        lines.push(format!("WorkingDirectory={}", self.working_directory));
        lines.push("Environment=MALLOC_ARENA_MAX=2".to_owned());
        lines.extend(
            extras
                .environments
                .iter()
                .map(|(key, value)| format!("Environment={key}={value}")),
        );
        lines.extend(optional("EnvironmentFile", self.environment_file));
        lines.extend(
            extras
                .extra_environment_files
                .iter()
                .map(|path| format!("EnvironmentFile={path}")),
        );
        lines.extend(
            extras
                .encrypted_credentials
                .iter()
                .map(|(name, path)| format!("LoadCredentialEncrypted={name}:{path}")),
        );
        lines.extend(
            self.checks
                .iter()
                .map(|check| format!("ExecStartPre={check}")),
        );
        if let Some(exec_start) = extras.exec_start_override {
            lines.push(format!("ExecStart={exec_start}"));
        } else {
            lines.push("# 预检放在主进程里：RestartPreventExitStatus 只看主进程的退出码，ExecStartPre 以 78 退出时照样每 2 秒重跑。".to_owned());
            let binary = self.binary;
            lines.push(format!(
                "ExecStart=/bin/sh -c '{binary} config check && exec {binary}'"
            ));
        }
        lines.extend(optional("StandardOutput", extras.standard_output));
        lines.extend(optional("StandardError", extras.standard_error));
        lines.extend(optional("SyslogIdentifier", extras.syslog_identifier));
        let restart = extras.restart_policy.unwrap_or("on-failure");
        lines.extend([
            format!("Restart={restart}"),
            "RestartSec=2s".to_owned(),
            "RestartPreventExitStatus=78".to_owned(),
        ]);
        if !self.user_mode {
            let nofile = extras.limit_nofile.unwrap_or("65536");
            lines.push(format!("LimitNOFILE={nofile}"));
        }
        lines.extend(optional("LimitCORE", extras.limit_core));
        lines.extend(optional("MemoryMax", self.memory_max));
        let timeout_stop = extras.timeout_stop_sec.unwrap_or("30s");
        lines.extend([
            "KillSignal=SIGTERM".to_owned(),
            format!("TimeoutStopSec={timeout_stop}"),
        ]);
        if !self.user_mode {
            lines.push("NoNewPrivileges=true".to_owned());
            if self.allow_privileged_ports {
                lines.extend(
                    [
                        "AmbientCapabilities=CAP_NET_BIND_SERVICE",
                        "CapabilityBoundingSet=CAP_NET_BIND_SERVICE",
                    ]
                    .map(str::to_owned),
                );
            }
            lines.push("PrivateTmp=true".to_owned());
            lines.push(format!("ProtectHome={}", self.protect_home));
            lines.push("ProtectSystem=strict".to_owned());
            lines.extend(optional("ReadWritePaths", self.writable));
            lines.extend(
                [
                    "ProtectKernelTunables=true",
                    "ProtectKernelModules=true",
                    "ProtectControlGroups=true",
                    "RestrictSUIDSGID=true",
                    "LockPersonality=true",
                    "MemoryDenyWriteExecute=true",
                    "RestrictRealtime=true",
                    "SystemCallArchitectures=native",
                ]
                .map(str::to_owned),
            );
        }
        lines.extend(
            [
                "UMask=0027",
                "",
                "[Install]",
                if self.user_mode {
                    "WantedBy=default.target"
                } else {
                    "WantedBy=multi-user.target"
                },
                "",
            ]
            .map(str::to_owned),
        );
        lines.join("\n")
    }
}

/// unit 里的路径不加引号：`/bin/sh -c '..'` 与 systemd 的 `%` specifier、`$` 展开都碰不到这些字符。
pub fn is_plain_path(text: &str) -> bool {
    !text.is_empty()
        && text.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'.' | b'_' | b'-' | b'+' | b'@')
        })
}

/// 模板化 systemd 路径校验：在 [`is_plain_path`] 基础上允许 `%i` 实例占位符与可选 `EnvironmentFile=` 前导 `-`。
pub fn is_plain_template_path(text: &str) -> bool {
    let body = text.strip_prefix('-').unwrap_or(text);
    if body.is_empty() {
        return false;
    }
    let bytes = body.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            if bytes.get(index + 1) != Some(&b'i') {
                return false;
            }
            index += 2;
            continue;
        }
        let allowed = bytes[index].is_ascii_alphanumeric()
            || matches!(bytes[index], b'/' | b'.' | b'_' | b'-' | b'+' | b'@');
        if !allowed {
            return false;
        }
        index += 1;
    }
    true
}

/// service 名不能带路径分隔符或相对目录段。
pub fn is_plain_name(text: &str) -> bool {
    !text.is_empty()
        && text != "."
        && text != ".."
        && text.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-' | b'+' | b'@')
        })
}

#[cfg(test)]
mod tests {
    use super::{ServiceUnit, ServiceUnitExtras, is_plain_template_path};

    fn sample_unit() -> ServiceUnit<'static> {
        ServiceUnit {
            description: "gw-hub slot %i",
            user: Some("gw"),
            group: Some("gw"),
            state_directory: None,
            working_directory: "/srv/gw-hub/slots/%i/current",
            environment_file: Some("-/srv/gw-hub/shared/.env"),
            checks: &[],
            binary: "/srv/gw-hub/slots/%i/current/gw-hub",
            memory_max: None,
            protect_home: "yes",
            writable: Some("/var/log/gw"),
            user_mode: false,
            allow_privileged_ports: false,
        }
    }

    #[test]
    fn render_matches_empty_extras_verbatim() {
        let unit = sample_unit();
        assert_eq!(
            unit.render(),
            unit.render_with_extras(&ServiceUnitExtras::default())
        );
    }

    #[test]
    fn render_with_extras_supports_multi_env_credentials_condition_and_slot_template() {
        let unit = sample_unit();
        let mut extras = ServiceUnitExtras::new();
        extras
            .wants("redis@gw-hub.service")
            .after("redis@gw-hub.service")
            .condition_path_exists("/srv/gw-hub/slots/%i/current/gw-hub")
            .start_limit_interval_sec("0")
            .extra_environment_file("/srv/gw-hub/slots/%i.env")
            .environment("KXED_ENV", "production")
            .load_credential_encrypted("gw-shared", "/etc/credstore.encrypted/gw-shared.cred")
            .exec_start_override("/srv/gw-hub/slots/%i/current/gw-hub serve")
            .restart_policy("always")
            .watchdog_sec(Some("60s"))
            .timeout_stop_sec("45s")
            .limit_nofile("131072")
            .limit_core("infinity")
            .standard_output("append:/var/log/gw/gw-hub.log")
            .standard_error("append:/var/log/gw/gw-hub.log")
            .syslog_identifier("gw-hub-slot-%i");

        let rendered = unit.render_with_extras(&extras);
        for expected in [
            "Wants=network-online.target redis@gw-hub.service",
            "After=network-online.target redis@gw-hub.service",
            "ConditionPathExists=/srv/gw-hub/slots/%i/current/gw-hub",
            "StartLimitIntervalSec=0",
            "WatchdogSec=60s",
            "Environment=KXED_ENV=production",
            "EnvironmentFile=-/srv/gw-hub/shared/.env",
            "EnvironmentFile=/srv/gw-hub/slots/%i.env",
            "LoadCredentialEncrypted=gw-shared:/etc/credstore.encrypted/gw-shared.cred",
            "ExecStart=/srv/gw-hub/slots/%i/current/gw-hub serve",
            "StandardOutput=append:/var/log/gw/gw-hub.log",
            "StandardError=append:/var/log/gw/gw-hub.log",
            "SyslogIdentifier=gw-hub-slot-%i",
            "Restart=always",
            "LimitNOFILE=131072",
            "LimitCORE=infinity",
            "TimeoutStopSec=45s",
        ] {
            assert!(
                rendered.contains(expected),
                "missing `{expected}` in:\n{rendered}"
            );
        }
    }

    #[test]
    fn plain_template_path_allows_percent_i_and_optional_dash_only() {
        assert!(is_plain_template_path(
            "/srv/gw-hub/slots/%i/current/gw-hub"
        ));
        assert!(is_plain_template_path("-/srv/gw-hub/shared/.env"));
        assert!(!is_plain_template_path(""));
        assert!(!is_plain_template_path("-"));
        assert!(!is_plain_template_path("/srv/%n/app"));
        assert!(!is_plain_template_path("/srv/$HOME/app"));
        assert!(!is_plain_template_path("/srv/with space/app"));
    }
}
