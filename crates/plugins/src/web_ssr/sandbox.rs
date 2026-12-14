use crate::web_ssr::bridge::SsrRequestBridge;
use crate::web_ssr::timers::{install_controlled_timers, TimerGuard};
use rquickjs::loader::{Loader, Resolver};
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
    fn resolve<'js>(&mut self, _ctx: &Ctx<'js>, base: &str, name: &str) -> Result<String> {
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
        modules.insert("url", load_module::<llrt_url::UrlModule>);
        modules.insert("buffer", load_module::<llrt_buffer::BufferModule>);
        modules.insert("crypto", load_module::<llrt_crypto::CryptoModule>);
        modules.insert("events", load_module::<llrt_events::EventsModule>);
        modules.insert(
            "stream/web",
            load_module::<llrt_stream_web::StreamWebModule>,
        );
        modules.insert("util", load_module::<llrt_util::UtilModule>);
        Self { modules }
    }
}

fn load_module<'js, D: ModuleDef>(ctx: Ctx<'js>, name: Vec<u8>) -> Result<Module<'js>> {
    Module::declare_def::<D, _>(ctx, name)
}

impl Loader for WhitelistLoader {
    fn load<'js>(&mut self, ctx: &Ctx<'js>, path: &str) -> Result<Module<'js>> {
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
    llrt_events::init(ctx)?;
    llrt_abort::init(ctx)?;
    llrt_buffer::init(ctx)?;
    llrt_crypto::init(ctx)?;
    llrt_stream_web::init(ctx)?;
    llrt_url::init(ctx)?;
    llrt_util::init(ctx)?;
    llrt_intl::init(ctx)?;

    install_controlled_timers(ctx, timer_guard.clone(), deadline)?;
    install_console(ctx, bridge.clone())?;
    install_browser_diagnostics(ctx)?;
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

fn format_js_value<'js>(ctx: &Ctx<'js>, val: Value<'js>) -> String {
    if let Ok(s) = val.get::<String>() {
        return s;
    }
    if val.is_undefined() {
        return "undefined".to_owned();
    }
    if val.is_null() {
        return "null".to_owned();
    }
    if let Ok(Some(json)) = ctx.json_stringify(val.clone()) {
        if let Ok(s) = json.to_string() {
            return s;
        }
    }
    format!("{val:?}")
}

fn install_browser_diagnostics<'js>(ctx: &Ctx<'js>) -> Result<()> {
    ctx.eval::<(), _>(
        r#"
        (() => {
          const makeStorage = (name) => new Proxy({}, {
            get(_, prop) {
              throw new Error(`kxed web_ssr: browser global '${name}.${String(prop)}' is not available during SSR; read cookies via req.cookies or guard client code with isServer/<ClientOnly>`);
            },
            set(_, prop) {
              throw new Error(`kxed web_ssr: browser global '${name}.${String(prop)}' cannot be mutated during SSR`);
            }
          });
          globalThis.localStorage = makeStorage('localStorage');
          globalThis.sessionStorage = makeStorage('sessionStorage');
          globalThis.indexedDB = makeStorage('indexedDB');
          globalThis.fetch = () => {
            throw new Error("kxed web_ssr: global 'fetch' is disabled in SSR sandbox; use rpc / __kxed_ssr_call instead");
          };
          globalThis.XMLHttpRequest = function() {
            throw new Error("kxed web_ssr: 'XMLHttpRequest' is disabled in SSR sandbox; use rpc / __kxed_ssr_call instead");
          };
          globalThis.WebSocket = function() {
            throw new Error("kxed web_ssr: 'WebSocket' is disabled in SSR sandbox");
          };
          for (const fnName of ['alert', 'confirm', 'prompt']) {
            globalThis[fnName] = () => {
              throw new Error(`kxed web_ssr: browser global '${fnName}' is not available during SSR`);
            };
          }
          globalThis.require = (id) => {
            throw new Error(`kxed web_ssr: dynamic require('${id}') is disabled in SSR sandbox`);
          };
        })();
        "#,
    )?;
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
