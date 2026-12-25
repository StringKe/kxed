//! 桌面端 `wry + tao` 宿主壳与同窗多 WebView 子应用容器（完全不引入 Tauri 上层框架）。

use crate::ipc::{IpcDispatcher, IpcOutbound, bridge_init_script};
use crate::linux_probe::LinuxWebKitProbe;
use crate::protocol::{serve_subapp_request, serve_webview_request};
use crate::subapp::{SubAppBounds, WebviewSubAppManager};
use kxed_client_core::ota::OtaManager;
use kxed_client_core::subapp::SafeAreaInsets;
use std::borrow::Cow;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use tao::dpi::{LogicalPosition, LogicalSize};
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoop, EventLoopBuilder, EventLoopProxy};
use tao::window::{Window, WindowBuilder};
use wry::{PageLoadEvent, Rect, WebContext, WebView, WebViewBuilder};

#[derive(Clone, Debug)]
pub struct DesktopShellConfig {
    pub title: String,
    pub width: f64,
    pub height: f64,
    pub main_label: String,
    pub entry_url: String,
    pub data_dir: PathBuf,
    pub devtools: bool,
}

impl DesktopShellConfig {
    pub fn new(title: impl Into<String>, data_dir: impl Into<PathBuf>) -> Self {
        Self {
            title: title.into(),
            width: 1200.0,
            height: 800.0,
            main_label: "main".to_owned(),
            entry_url: "kxed-app://localhost/index.html".to_owned(),
            data_dir: data_dir.into(),
            devtools: cfg!(debug_assertions),
        }
    }
}

#[derive(Debug)]
pub enum ShellEvent {
    EvalMain(String),
    EvalSubApp {
        app_id: String,
        script: String,
    },
    OpenSubApp {
        app_id: String,
        bounds: SubAppBounds,
    },
    CloseSubApp {
        app_id: String,
    },
}

/// 同窗口多 WebView 子应用容器：每个子 WebView 使用独立隔离数据目录与 `atDocumentStart` 冻结脚本。
pub struct MultiWebviewContainer {
    children: HashMap<String, (WebView, WebContext)>,
    data_root: PathBuf,
}

/// 打开同窗子 WebView 所需的宿主运行时上下文。
#[derive(Clone)]
pub struct ChildHostContext {
    pub ota: Arc<OtaManager>,
    pub manager: WebviewSubAppManager,
    pub proxy: EventLoopProxy<ShellEvent>,
    pub rt: tokio::runtime::Handle,
}

impl MultiWebviewContainer {
    pub fn new(data_root: PathBuf) -> Self {
        Self {
            children: HashMap::new(),
            data_root,
        }
    }

    pub fn open_child(
        &mut self,
        window: &Window,
        ctx: ChildHostContext,
        app_id: &str,
        bounds: SubAppBounds,
    ) -> Result<(), String> {
        let send_expr = "function(m){window.ipc.postMessage(JSON.stringify(m));}";
        let spec = ctx
            .rt
            .block_on(ctx.manager.prepare_child(
                app_id,
                bounds,
                &SafeAreaInsets::default(),
                send_expr,
            ))
            .map_err(|err| err.to_string())?;
        let store_dir = self.data_root.join("subapps").join(&spec.app_id);
        std::fs::create_dir_all(&store_dir).map_err(|e| e.to_string())?;
        let mut web_ctx = WebContext::new(Some(store_dir));
        let aid = spec.app_id.clone();
        let aid_proto = spec.app_id.clone();
        let rt_ipc = ctx.rt.clone();
        let mgr_ipc = ctx.manager.clone();
        let ota_proto = ctx.ota.clone();
        let proxy_ipc = ctx.proxy.clone();
        let child = WebViewBuilder::new_with_web_context(&mut web_ctx)
            .with_bounds(Rect {
                position: LogicalPosition::new(spec.bounds.x, spec.bounds.y).into(),
                size: LogicalSize::new(spec.bounds.width, spec.bounds.height).into(),
            })
            .with_initialization_script(&spec.init_script)
            .with_custom_protocol("kxed-app".to_owned(), move |_id, req| {
                let uri = req.uri().to_string();
                serve_subapp_request(&ota_proto, &aid_proto, &uri).map(Cow::Owned)
            })
            .with_ipc_handler(move |req| {
                let body = req.body().clone();
                let aid = aid.clone();
                let mgr = mgr_ipc.clone();
                let proxy = proxy_ipc.clone();
                rt_ipc.spawn(async move {
                    let script = mgr.dispatch_subapp_ipc(&aid, &body).await;
                    let _ = proxy.send_event(ShellEvent::EvalSubApp {
                        app_id: aid,
                        script,
                    });
                });
            })
            .with_url(&spec.url)
            .build_as_child(window)
            .map_err(|e| e.to_string())?;
        self.children.insert(spec.app_id, (child, web_ctx));
        Ok(())
    }

    pub fn close_child(&mut self, app_id: &str) -> bool {
        self.children.remove(app_id).is_some()
    }

    pub fn eval_child(&self, app_id: &str, script: &str) {
        if let Some((view, _)) = self.children.get(app_id) {
            let _ = view.evaluate_script(script);
        }
    }
}

pub struct DesktopShell;

impl DesktopShell {
    pub fn run(
        config: DesktopShellConfig,
        dispatcher: IpcDispatcher,
        ota: Arc<OtaManager>,
        subapps: WebviewSubAppManager,
        rt: tokio::runtime::Handle,
    ) -> Result<(), String> {
        let decision = LinuxWebKitProbe::detect();
        // SAFETY: DesktopShell::run 位于桌面入口主线程，在创建 EventLoop 与 WebKitGTK WebContext 之前设置进程环境变量。
        #[allow(unsafe_code)]
        unsafe {
            LinuxWebKitProbe::apply_env_policy(&decision);
        }

        let event_loop: EventLoop<ShellEvent> = EventLoopBuilder::with_user_event().build();
        let proxy = event_loop.create_proxy();
        let window = WindowBuilder::new()
            .with_title(&config.title)
            .with_inner_size(LogicalSize::new(config.width, config.height))
            .build(&event_loop)
            .map_err(|e| e.to_string())?;

        std::fs::create_dir_all(&config.data_dir).map_err(|e| e.to_string())?;
        let mut main_ctx = WebContext::new(Some(config.data_dir.join("main-profile")));
        let init_js = bridge_init_script("function(raw){window.ipc.postMessage(raw);}");
        let main_origin = config
            .entry_url
            .split('/')
            .take(3)
            .collect::<Vec<_>>()
            .join("/");
        let main_label = config.main_label.clone();
        let disp_ipc = dispatcher.clone();
        let proxy_ipc = proxy.clone();
        let rt_ipc = rt.clone();
        let ota_proto = ota.clone();
        let host_nav = dispatcher.host().clone();
        let nav_label = main_label.clone();

        let main_webview = WebViewBuilder::new_with_web_context(&mut main_ctx)
            .with_devtools(config.devtools)
            .with_initialization_script(&init_js)
            .with_custom_protocol("kxed-app".to_owned(), move |_id, req| {
                serve_webview_request(&ota_proto, &req.uri().to_string()).map(Cow::Owned)
            })
            .with_on_page_load_handler(move |event, _url| {
                if matches!(event, PageLoadEvent::Started) {
                    host_nav.cancel_webview(&nav_label);
                }
            })
            .with_ipc_handler(move |req| {
                let body = req.body().clone();
                let disp = disp_ipc.clone();
                let proxy = proxy_ipc.clone();
                let label = main_label.clone();
                let origin = main_origin.clone();
                let sink: Arc<dyn Fn(IpcOutbound) -> bool + Send + Sync> = Arc::new(move |out| {
                    proxy
                        .send_event(ShellEvent::EvalMain(out.to_dispatch_script()))
                        .is_ok()
                });
                rt_ipc.spawn(async move {
                    disp.dispatch_raw(&label, &origin, &body, sink).await;
                });
            })
            .with_url(&config.entry_url)
            .build(&window)
            .map_err(|e| e.to_string())?;

        let mut container = MultiWebviewContainer::new(config.data_dir.clone());
        event_loop.run(move |event, _, control_flow| {
            *control_flow = ControlFlow::Wait;
            match event {
                Event::WindowEvent {
                    event: WindowEvent::CloseRequested,
                    ..
                } => {
                    dispatcher.host().cancel_webview(&config.main_label);
                    *control_flow = ControlFlow::Exit;
                }
                Event::UserEvent(ShellEvent::EvalMain(script)) => {
                    let _ = main_webview.evaluate_script(&script);
                }
                Event::UserEvent(ShellEvent::EvalSubApp { app_id, script }) => {
                    container.eval_child(&app_id, &script);
                }
                Event::UserEvent(ShellEvent::OpenSubApp { app_id, bounds }) => {
                    let _ = container.open_child(
                        &window,
                        ChildHostContext {
                            ota: ota.clone(),
                            manager: subapps.clone(),
                            proxy: proxy.clone(),
                            rt: rt.clone(),
                        },
                        &app_id,
                        bounds,
                    );
                }
                Event::UserEvent(ShellEvent::CloseSubApp { app_id }) => {
                    container.close_child(&app_id);
                    let mgr = subapps.clone();
                    rt.spawn(async move {
                        mgr.close_child(&app_id).await;
                    });
                }
                _ => {}
            }
        });
    }
}
