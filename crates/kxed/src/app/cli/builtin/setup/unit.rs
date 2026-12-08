//! systemd service 的唯一模板：`setup --startup` 与仓库里的 `deploy/ec2/kxed.service` 都由它渲染，后者由测试逐字核对。

/// 部署之间不同的字段；其余行（停机信号与 30 秒窗口、78 不重启、sandbox）所有部署相同。
pub(crate) struct ServiceUnit<'a> {
    pub(crate) description: &'a str,
    pub(crate) user: Option<&'a str>,
    pub(crate) group: Option<&'a str>,
    pub(crate) state_directory: Option<&'a str>,
    pub(crate) working_directory: &'a str,
    pub(crate) environment_file: Option<&'a str>,
    pub(crate) checks: &'a [&'a str],
    pub(crate) binary: &'a str,
    pub(crate) memory_max: Option<&'a str>,
    /// `ProtectHome=` 的值；工作目录在 `/home` 下时只能是 `read-only`，再由 `ReadWritePaths=` 放开工作目录。
    pub(crate) protect_home: &'a str,
    pub(crate) writable: Option<&'a str>,
    /// `true` 时生成 `systemd --user` 单元：省略仅 root 可用的沙箱与身份字段，改用 `WantedBy=default.target`。
    pub(crate) user_mode: bool,
    /// `true` 且非 user 模式时授予 `CAP_NET_BIND_SERVICE`，允许非 root 服务直接绑定 80/443 等特权端口。
    pub(crate) allow_privileged_ports: bool,
}

impl ServiceUnit<'_> {
    pub(crate) fn render(&self) -> String {
        let mut lines = vec![
            "[Unit]".to_owned(),
            format!("Description={}", self.description),
            "Wants=network-online.target".to_owned(),
            "After=network-online.target".to_owned(),
            String::new(),
            "[Service]".to_owned(),
            "Type=notify".to_owned(),
            "WatchdogSec=30s".to_owned(),
        ];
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
        lines.extend(optional("EnvironmentFile", self.environment_file));
        lines.extend(
            self.checks
                .iter()
                .map(|check| format!("ExecStartPre={check}")),
        );
        lines.push("# 预检放在主进程里：RestartPreventExitStatus 只看主进程的退出码，ExecStartPre 以 78 退出时照样每 2 秒重跑。".to_owned());
        let binary = self.binary;
        lines.push(format!(
            "ExecStart=/bin/sh -c '{binary} config check && exec {binary}'"
        ));
        lines.extend(
            [
                "Restart=on-failure",
                "RestartSec=2s",
                "RestartPreventExitStatus=78",
            ]
            .map(str::to_owned),
        );
        if !self.user_mode {
            lines.push("LimitNOFILE=65536".to_owned());
        }
        lines.extend(optional("MemoryMax", self.memory_max));
        lines.extend(["KillSignal=SIGTERM", "TimeoutStopSec=30s"].map(str::to_owned));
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
pub(crate) fn plain_path(text: &str) -> bool {
    !text.is_empty()
        && text.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'.' | b'_' | b'-' | b'+' | b'@')
        })
}

/// service 名不能带路径分隔符或相对目录段。
pub(crate) fn plain_name(text: &str) -> bool {
    !text.is_empty()
        && text != "."
        && text != ".."
        && text.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-' | b'+' | b'@')
        })
}
