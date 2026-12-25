//! Linux WebKitGTK DMA-BUF / 硬件合成降级探测开关。
//! 针对部分 Wayland 或驱动下 WebKitGTK DMA-BUF 白屏/崩溃问题，输出可测试的降级决策并可应用进程环境变量。

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LinuxEnvSnapshot {
    pub session_type: Option<String>,
    pub wayland_display: Option<String>,
    pub force_disable_dmabuf: bool,
    pub force_software_raster: bool,
    pub gpu_vendor: Option<String>,
}

impl LinuxEnvSnapshot {
    pub fn from_env() -> Self {
        let flag = |key: &str| {
            std::env::var(key)
                .ok()
                .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        };
        Self {
            session_type: std::env::var("XDG_SESSION_TYPE").ok(),
            wayland_display: std::env::var("WAYLAND_DISPLAY").ok(),
            force_disable_dmabuf: flag("KXED_WEBKIT_DISABLE_DMABUF")
                || flag("WEBKIT_DISABLE_DMABUF_RENDERER"),
            force_software_raster: flag("KXED_WEBKIT_SOFTWARE_RASTER")
                || flag("LIBGL_ALWAYS_SOFTWARE"),
            gpu_vendor: std::env::var("KXED_GPU_VENDOR").ok(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinuxRenderDecision {
    pub disable_dmabuf: bool,
    pub disable_compositing: bool,
    pub software_raster: bool,
    pub reason: String,
}

pub struct LinuxWebKitProbe;

impl LinuxWebKitProbe {
    pub fn detect() -> LinuxRenderDecision {
        Self::evaluate(&LinuxEnvSnapshot::from_env())
    }

    pub fn evaluate(env: &LinuxEnvSnapshot) -> LinuxRenderDecision {
        if env.force_software_raster {
            return LinuxRenderDecision {
                disable_dmabuf: true,
                disable_compositing: true,
                software_raster: true,
                reason: "explicit software raster fallback requested".to_owned(),
            };
        }
        if env.force_disable_dmabuf {
            return LinuxRenderDecision {
                disable_dmabuf: true,
                disable_compositing: false,
                software_raster: false,
                reason: "explicit DMA-BUF disable flag set".to_owned(),
            };
        }
        let is_wayland = env
            .session_type
            .as_deref()
            .is_some_and(|s| s.eq_ignore_ascii_case("wayland"))
            || env
                .wayland_display
                .as_deref()
                .is_some_and(|s| !s.is_empty());
        let is_nvidia = env
            .gpu_vendor
            .as_deref()
            .is_some_and(|v| v.to_ascii_lowercase().contains("nvidia"));
        if is_wayland && is_nvidia {
            return LinuxRenderDecision {
                disable_dmabuf: true,
                disable_compositing: true,
                software_raster: false,
                reason: "Wayland + NVIDIA driver detected; disabling WebKitGTK DMA-BUF".to_owned(),
            };
        }
        if is_wayland {
            return LinuxRenderDecision {
                disable_dmabuf: true,
                disable_compositing: false,
                software_raster: false,
                reason: "Wayland session detected; enabling defensive DMA-BUF downgrade".to_owned(),
            };
        }
        LinuxRenderDecision {
            disable_dmabuf: false,
            disable_compositing: false,
            software_raster: false,
            reason: "hardware compositing enabled".to_owned(),
        }
    }

    /// 将探测到的 Linux 渲染策略写入进程环境变量。
    ///
    /// # Safety
    /// 调用方须保证在进程仍处于单线程状态、且尚未派生会并发读写环境变量的线程（如 WebKitGTK 渲染线程）之前调用。
    #[allow(unsafe_code)]
    pub unsafe fn apply_env_policy(decision: &LinuxRenderDecision) {
        #[cfg(target_os = "linux")]
        {
            // SAFETY: 由调用方遵守本函数 `# Safety` 契约，在主线程启动 WebKitGTK 渲染线程前调用。
            unsafe {
                if decision.disable_dmabuf {
                    std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
                }
                if decision.disable_compositing {
                    std::env::set_var("WEBKIT_DISABLE_COMPOSITING_MODE", "1");
                }
                if decision.software_raster {
                    std::env::set_var("LIBGL_ALWAYS_SOFTWARE", "1");
                }
            }
        }
        #[cfg(not(target_os = "linux"))]
        let _ = decision;
    }
}
