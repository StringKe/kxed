//! systemd socket activation（`LISTEN_PID`、`LISTEN_FDS`、`LISTEN_FDNAMES`）监听接管。
//! 进程未收到合法 `LISTEN_FDS` 或 `LISTEN_PID` 不匹配时返回空，调用方照旧执行普通 `bind`。

// 只有 unix 能接管描述符；其他平台只在测试里编译解析逻辑，免得 Windows 构建出现未用代码。
#[cfg(any(unix, test))]
use crate::plugin::PluginError;
use crate::plugin::PluginResult;
#[cfg(any(unix, test))]
use std::io;
use std::net::SocketAddr;
use tokio::net::TcpListener;

#[cfg(any(unix, test))]
const SD_LISTEN_FDS_START: i32 = 3;

#[derive(Default)]
pub(super) struct InheritedListeners {
    pub(super) http: Option<(TcpListener, SocketAddr)>,
    pub(super) management: Option<(TcpListener, SocketAddr)>,
}

/// 进程环境变量中是否声明了可供本进程接管的 systemd `mgmt` 监听描述符（不消费 FD）。
pub(crate) fn has_inherited_management_fd() -> bool {
    #[cfg(unix)]
    {
        let pid = std::process::id();
        let listen_pid = std::env::var("LISTEN_PID").ok();
        let listen_fds = std::env::var("LISTEN_FDS").ok();
        let listen_fdnames = std::env::var("LISTEN_FDNAMES").ok();
        matches!(
            plan_inherited(
                pid,
                listen_pid.as_deref(),
                listen_fds.as_deref(),
                listen_fdnames.as_deref(),
            ),
            Ok(plan) if plan.management_fd.is_some()
        )
    }
    #[cfg(not(unix))]
    {
        false
    }
}

/// 从当前进程环境变量接管 systemd 传入的 `http` 与 `mgmt` 监听套接字（每进程至多消费一次）。
pub(super) fn take_inherited_listeners() -> PluginResult<InheritedListeners> {
    #[cfg(unix)]
    {
        use std::os::fd::FromRawFd;
        use std::sync::atomic::{AtomicBool, Ordering};

        static CONSUMED: AtomicBool = AtomicBool::new(false);

        let pid = std::process::id();
        let listen_pid = std::env::var("LISTEN_PID").ok();
        let listen_fds = std::env::var("LISTEN_FDS").ok();
        let listen_fdnames = std::env::var("LISTEN_FDNAMES").ok();

        let plan = plan_inherited(
            pid,
            listen_pid.as_deref(),
            listen_fds.as_deref(),
            listen_fdnames.as_deref(),
        )?;
        if plan.http_fd.is_none() && plan.management_fd.is_none() {
            return Ok(InheritedListeners::default());
        }
        if CONSUMED.swap(true, Ordering::AcqRel) {
            return Ok(InheritedListeners::default());
        }
        open_planned(plan, |fd| {
            // SAFETY: systemd 协议保证 LISTEN_PID == getpid() 时 [3, 3 + LISTEN_FDS) 为父进程移交的监听套接字，
            // 且 CONSUMED 原子标记确保本进程内至多接管一次，不会重复所有权。
            #[allow(unsafe_code)]
            let std_listener = unsafe { std::net::TcpListener::from_raw_fd(fd) };
            std_listener.set_nonblocking(true)?;
            let addr = std_listener.local_addr()?;
            let listener = TcpListener::from_std(std_listener)?;
            Ok((listener, addr))
        })
    }
    #[cfg(not(unix))]
    {
        Ok(InheritedListeners::default())
    }
}

#[cfg(any(unix, test))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct InheritedPlan {
    http_fd: Option<i32>,
    management_fd: Option<i32>,
}

#[cfg(any(unix, test))]
fn plan_inherited(
    current_pid: u32,
    listen_pid: Option<&str>,
    listen_fds: Option<&str>,
    listen_fdnames: Option<&str>,
) -> PluginResult<InheritedPlan> {
    let Some(raw_fds) = listen_fds.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(InheritedPlan::default());
    };
    if let Some(raw_pid) = listen_pid.map(str::trim).filter(|s| !s.is_empty()) {
        let parsed_pid: u32 = raw_pid.parse().map_err(|_| {
            PluginError::config(format!(
                "LISTEN_PID must be a valid process id, got {raw_pid:?}"
            ))
        })?;
        if parsed_pid != current_pid {
            return Ok(InheritedPlan::default());
        }
    }
    let count: usize = raw_fds.parse().map_err(|_| {
        PluginError::config(format!(
            "LISTEN_FDS must be a non-negative integer, got {raw_fds:?}"
        ))
    })?;
    if count == 0 {
        return Ok(InheritedPlan::default());
    }
    let names: Vec<&str> = listen_fdnames
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.split(':').collect())
        .unwrap_or_default();

    let mut plan = InheritedPlan::default();
    for idx in 0..count {
        let fd = SD_LISTEN_FDS_START
            .checked_add(i32::try_from(idx).map_err(|_| {
                PluginError::config(format!("LISTEN_FDS count {count} exceeds platform range"))
            })?)
            .ok_or_else(|| PluginError::config("LISTEN_FDS descriptor index overflow"))?;
        let name = names.get(idx).copied().unwrap_or("").trim();
        if name.eq_ignore_ascii_case("http") || (name.is_empty() && count == 1 && names.is_empty())
        {
            if plan.http_fd.replace(fd).is_some() {
                return Err(PluginError::config(
                    "LISTEN_FDNAMES declares duplicate `http` listener descriptors",
                ));
            }
        } else if (name.eq_ignore_ascii_case("mgmt") || name.eq_ignore_ascii_case("management"))
            && plan.management_fd.replace(fd).is_some()
        {
            return Err(PluginError::config(
                "LISTEN_FDNAMES declares duplicate `mgmt` listener descriptors",
            ));
        }
    }
    Ok(plan)
}

#[cfg(any(unix, test))]
fn open_planned(
    plan: InheritedPlan,
    mut opener: impl FnMut(i32) -> io::Result<(TcpListener, SocketAddr)>,
) -> PluginResult<InheritedListeners> {
    let http = match plan.http_fd {
        Some(fd) => {
            let (listener, addr) = opener(fd).map_err(|err| {
                PluginError::message(format!(
                    "failed to inherit systemd `http` socket fd {fd}: {err}"
                ))
            })?;
            tracing::info!(
                target: "kxed::transport",
                fd,
                %addr,
                "inherited HTTP listener from systemd socket activation"
            );
            Some((listener, addr))
        }
        None => None,
    };
    let management = match plan.management_fd {
        Some(fd) => {
            let (listener, addr) = opener(fd).map_err(|err| {
                PluginError::message(format!(
                    "failed to inherit systemd `mgmt` socket fd {fd}: {err}"
                ))
            })?;
            tracing::info!(
                target: "kxed::transport",
                fd,
                %addr,
                "inherited management listener from systemd socket activation"
            );
            Some((listener, addr))
        }
        None => None,
    };
    Ok(InheritedListeners { http, management })
}

#[cfg(test)]
mod tests {
    use super::{open_planned, plan_inherited, InheritedPlan};

    #[test]
    fn parses_http_and_mgmt_fdnames_for_matching_pid() {
        let plan = plan_inherited(1234, Some("1234"), Some("2"), Some("http:mgmt"))
            .expect("valid systemd env");
        assert_eq!(
            plan,
            InheritedPlan {
                http_fd: Some(3),
                management_fd: Some(4),
            }
        );
    }

    #[test]
    fn ignores_descriptors_when_listen_pid_mismatches() {
        let plan = plan_inherited(1234, Some("9999"), Some("2"), Some("http:mgmt"))
            .expect("mismatched pid ignored");
        assert_eq!(plan, InheritedPlan::default());
    }

    #[test]
    fn single_unnamed_fd_defaults_to_http_and_absent_env_is_noop() {
        assert_eq!(
            plan_inherited(42, Some("42"), Some("1"), None).unwrap(),
            InheritedPlan {
                http_fd: Some(3),
                management_fd: None,
            }
        );
        assert_eq!(
            plan_inherited(42, None, None, None).unwrap(),
            InheritedPlan::default()
        );
        assert_eq!(
            plan_inherited(42, Some("42"), Some("0"), Some("http")).unwrap(),
            InheritedPlan::default()
        );
    }

    #[test]
    fn rejects_invalid_or_duplicate_fdnames() {
        assert!(plan_inherited(42, Some("42"), Some("abc"), Some("http")).is_err());
        assert!(plan_inherited(42, Some("42"), Some("2"), Some("http:http")).is_err());
        assert!(plan_inherited(42, Some("42"), Some("2"), Some("mgmt:management")).is_err());
    }

    #[tokio::test]
    async fn open_planned_adopts_real_tcp_listeners() {
        let http_std = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let mgmt_std = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        http_std.set_nonblocking(true).unwrap();
        mgmt_std.set_nonblocking(true).unwrap();
        let http_expected = http_std.local_addr().unwrap();
        let mgmt_expected = mgmt_std.local_addr().unwrap();

        let mut http_slot = Some(http_std);
        let mut mgmt_slot = Some(mgmt_std);
        let plan = plan_inherited(7, Some("7"), Some("2"), Some("http:mgmt")).unwrap();
        let inherited = open_planned(plan, |fd| {
            let std_listener = match fd {
                3 => http_slot.take().unwrap(),
                4 => mgmt_slot.take().unwrap(),
                other => panic!("unexpected fd {other}"),
            };
            let addr = std_listener.local_addr()?;
            Ok((tokio::net::TcpListener::from_std(std_listener)?, addr))
        })
        .expect("adopt real listeners");

        assert_eq!(
            inherited.http.as_ref().map(|(_, a)| *a),
            Some(http_expected)
        );
        assert_eq!(
            inherited.management.as_ref().map(|(_, a)| *a),
            Some(mgmt_expected)
        );
    }
}
