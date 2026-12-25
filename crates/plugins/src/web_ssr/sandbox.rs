use crate::web_ssr::bridge::SsrRequestBridge;
use crate::web_ssr::failure::format_js_value;
use crate::web_ssr::intl::install_intl;
use crate::web_ssr::timers::{TimerGuard, install_controlled_timers};
use rquickjs::loader::{ImportAttributes, Loader, Resolver};
use rquickjs::module::ModuleDef;
use rquickjs::prelude::{Func, Opt, Rest};
use rquickjs::promise::Promised;
use rquickjs::{Ctx, Error, Exception, Module, Object, Result, Value};
use std::collections::HashMap;
use std::time::Instant;

const WHITELISTED_MODULES: &[&str] = &["url", "buffer", "crypto", "events", "stream/web", "util"];

type LoadFn = for<'js> fn(Ctx<'js>, Vec<u8>) -> Result<Module<'js>>;

/// 严格白名单模块解析器：仅允许纯 Web 标准模块，绝对拒绝 `fs`/`net`/`http`/`os`/`child_process`/`tls`/`dns` 等。
#[derive(Debug, Default)]
pub struct WhitelistResolver;

impl Resolver for WhitelistResolver {
    fn resolve<'js>(
        &mut self,
        _ctx: &Ctx<'js>,
        base: &str,
        name: &str,
        _attributes: Option<ImportAttributes<'js>>,
    ) -> Result<String> {
        let stripped = name.strip_prefix("node:").unwrap_or(name);
        let normalized = stripped.trim_end_matches('/');
        if WHITELISTED_MODULES.contains(&normalized) {
            Ok(normalized.to_owned())
        } else {
            Err(Error::new_resolving(base, name))
        }
    }
}

/// 严格白名单模块加载器：不消耗模块注册表，供同 Runtime 内多隔离 Context 重复导入。
pub struct WhitelistLoader {
    modules: HashMap<&'static str, LoadFn>,
}

impl Default for WhitelistLoader {
    fn default() -> Self {
        Self::new()
    }
}

impl WhitelistLoader {
    pub fn new() -> Self {
        let mut modules: HashMap<&'static str, LoadFn> = HashMap::new();
        modules.insert("url", load_module::<kxed_llrt::llrt_url::UrlModule>);
        modules.insert(
            "buffer",
            load_module::<kxed_llrt::llrt_buffer::BufferModule>,
        );
        modules.insert(
            "crypto",
            load_module::<kxed_llrt::llrt_crypto::CryptoModule>,
        );
        modules.insert(
            "events",
            load_module::<kxed_llrt::llrt_events::EventsModule>,
        );
        modules.insert(
            "stream/web",
            load_module::<kxed_llrt::llrt_stream_web::StreamWebModule>,
        );
        modules.insert("util", load_module::<kxed_llrt::llrt_util::UtilModule>);
        Self { modules }
    }
}

fn load_module<'js, D: ModuleDef>(ctx: Ctx<'js>, name: Vec<u8>) -> Result<Module<'js>> {
    Module::declare_def::<D, _>(ctx, name)
}

impl Loader for WhitelistLoader {
    fn load<'js>(
        &mut self,
        ctx: &Ctx<'js>,
        path: &str,
        _attributes: Option<ImportAttributes<'js>>,
    ) -> Result<Module<'js>> {
        let load = self
            .modules
            .get(path)
            .copied()
            .ok_or_else(|| Error::new_loading(path))?;
        load(ctx.clone(), Vec::from(path))
    }
}

/// 为当前隔离 `AsyncContext` 挂载白名单 Web 全局、受控定时器、诊断陷阱与 4 宿主原语。
pub fn install_sandbox_globals<'js>(
    ctx: &Ctx<'js>,
    bridge: SsrRequestBridge,
    timer_guard: TimerGuard,
    deadline: Instant,
) -> Result<()> {
    kxed_llrt::llrt_events::init(ctx)?;
    kxed_llrt::llrt_abort::init(ctx)?;
    kxed_llrt::llrt_buffer::init(ctx)?;
    kxed_llrt::llrt_crypto::init(ctx)?;
    kxed_llrt::llrt_stream_web::init(ctx)?;
    kxed_llrt::llrt_url::init(ctx)?;
    kxed_llrt::llrt_util::init(ctx)?;
    install_intl(ctx)?;

    install_controlled_timers(ctx, timer_guard.clone(), deadline)?;
    install_console(ctx, bridge.clone())?;
    install_ssr_primitives(ctx, bridge, timer_guard)?;
    Ok(())
}

fn install_console<'js>(ctx: &Ctx<'js>, bridge: SsrRequestBridge) -> Result<()> {
    let console = Object::new(ctx.clone())?;
    for level in ["log", "info", "debug", "warn", "error"] {
        let b = bridge.clone();
        let lvl = level;
        console.set(
            level,
            Func::from(move |ctx: Ctx<'js>, args: Rest<Value<'js>>| -> Result<()> {
                let mut parts = Vec::with_capacity(args.0.len());
                for val in args.0 {
                    parts.push(format_js_value(&ctx, val));
                }
                b.log_console(lvl, &parts.join(" "));
                Ok(())
            }),
        )?;
    }
    ctx.globals().set("console", console)?;
    Ok(())
}

fn install_ssr_primitives<'js>(
    ctx: &Ctx<'js>,
    bridge: SsrRequestBridge,
    timer_guard: TimerGuard,
) -> Result<()> {
    let globals = ctx.globals();

    let call_bridge = bridge.clone();
    globals.set(
        "__kxed_ssr_call",
        Func::from(
            move |ctx: Ctx<'js>,
                  name: String,
                  input_json: Opt<String>,
                  meta_json: Opt<String>|
                  -> Result<Promised<_>> {
                let bridge = call_bridge.clone();
                let guard = timer_guard.clone();
                let input = input_json.0.unwrap_or_default();
                let meta = meta_json.0.unwrap_or_default();
                let ctx_err = ctx.clone();
                Ok(Promised(async move {
                    tokio::select! {
                        biased;
                        () = guard.wait_cancelled() => Err(Exception::throw_message(&ctx_err, "web_ssr render cancelled")),
                        res = bridge.ssr_call(name, input, meta) => res.map_err(|msg| Exception::throw_message(&ctx_err, &msg)),
                    }
                }))
            },
        ),
    )?;

    let resp_bridge = bridge;
    globals.set(
        "__kxed_ssr_response",
        Func::from(move |ctx: Ctx<'js>, meta_json: String| -> Result<()> {
            resp_bridge
                .set_response_meta(&meta_json)
                .map_err(|msg| Exception::throw_message(&ctx, &msg))
        }),
    )?;

    Ok(())
}
