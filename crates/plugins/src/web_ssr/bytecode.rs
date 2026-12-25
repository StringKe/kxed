use crate::web_ssr::error::WebSsrError;
use crate::web_ssr::failure::{ScriptError, format_caught_error};
use parking_lot::Mutex as SyncMutex;
use rquickjs::prelude::Func;
use rquickjs::{
    AsyncContext, AsyncRuntime, CatchResultExt, Ctx, Function, Module, Value, WriteOptions,
};
use std::sync::Arc;
use tokio::sync::oneshot;

const RUNNER_JS: &str = r#"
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

export function run(evalPromise, ns, reqJson, resolveFn, rejectFn) {
    const rejectWith = (err) => {
        let siteStack = '';
        const hasStack = err !== null && (typeof err === 'object' || typeof err === 'function')
            && typeof err.stack === 'string' && err.stack.trim() !== '';
        if (!hasStack) {
            try { siteStack = new Error().stack || ''; } catch {}
        }
        rejectFn(err, siteStack);
    };
    const fail = (message) => rejectWith(new Error(message));
    Promise.resolve(evalPromise).then(() => {
        try {
            const fn = ns?.render ?? ns?.default?.render ?? globalThis.render;
            if (typeof fn !== 'function') {
                fail('server/ssr.js must export async function render(req)');
                return;
            }
            const req = JSON.parse(reqJson);
            return Promise.resolve(fn(req)).then(
                (res) => {
                    try { resolveFn(JSON.stringify(res ?? {})); }
                    catch (serErr) { rejectWith(serErr); }
                },
                (err) => rejectWith(err)
            );
        } catch (syncErr) {
            rejectWith(syncErr);
        }
    }, (evalErr) => rejectWith(evalErr));
}
"#;

#[derive(Clone)]
pub(crate) struct CompiledBundle {
    pub ssr_bytecode: Arc<[u8]>,
    pub runner_bytecode: Arc<[u8]>,
}

pub(crate) type RenderResultSender =
    Arc<SyncMutex<Option<oneshot::Sender<Result<String, ScriptError>>>>>;

pub(crate) async fn compile_bundle(
    runtime: &AsyncRuntime,
    source: &str,
) -> Result<CompiledBundle, WebSsrError> {
    let ctx = AsyncContext::full(runtime)
        .await
        .map_err(|err| WebSsrError::Runtime(format!("create warmup AsyncContext failed: {err}")))?;
    let src = source.to_owned();
    let compiled = ctx
        .with(move |ctx| {
            let ssr_mod = Module::declare(ctx.clone(), "ssr.js", src.into_bytes())
                .catch(&ctx)
                .map_err(|err| format_caught_error(&err))?;
            let ssr_bytes = ssr_mod
                .write(WriteOptions::default())
                .catch(&ctx)
                .map_err(|err| format_caught_error(&err))?;
            let runner_mod = Module::declare(ctx.clone(), "__kxed_runner.js", RUNNER_JS.as_bytes())
                .catch(&ctx)
                .map_err(|err| format_caught_error(&err))?;
            let runner_bytes = runner_mod
                .write(WriteOptions::default())
                .catch(&ctx)
                .map_err(|err| format_caught_error(&err))?;
            Ok::<_, String>((ssr_bytes, runner_bytes))
        })
        .await;
    drop(ctx);
    let _ = crate::web_ssr::runtime_worker::drain_idle(runtime, "compile_bundle").await;
    let (ssr_bytes, runner_bytes) = compiled.map_err(WebSsrError::Runtime)?;
    Ok(CompiledBundle {
        ssr_bytecode: Arc::from(ssr_bytes),
        runner_bytecode: Arc::from(runner_bytes),
    })
}

pub(crate) fn dispatch_render<'js>(
    ctx: &Ctx<'js>,
    bundle: &CompiledBundle,
    req_json: &str,
    shared_tx: RenderResultSender,
) -> Result<(), ScriptError> {
    #[allow(unsafe_code)]
    // SAFETY: `ssr_bytecode` 与 `runner_bytecode` 均由同进程 `Module::write(WriteOptions::default())` 校验生成。
    let (runner_mod, module) = unsafe {
        let runner = Module::load(ctx.clone(), &bundle.runner_bytecode)
            .catch(ctx)
            .map_err(|err| ScriptError::from_caught(&err))?;
        let ssr = Module::load(ctx.clone(), &bundle.ssr_bytecode)
            .catch(ctx)
            .map_err(|err| ScriptError::from_caught(&err))?;
        (runner, ssr)
    };
    let (runner_eval, _) = runner_mod
        .eval()
        .catch(ctx)
        .map_err(|err| ScriptError::from_caught(&err))?;
    let runner: Function = runner_eval
        .get("run")
        .catch(ctx)
        .map_err(|err| ScriptError::from_caught(&err))?;
    let (evaluated, eval_promise) = module
        .eval()
        .catch(ctx)
        .map_err(|err| ScriptError::from_caught(&err))?;
    let ns = evaluated
        .namespace()
        .catch(ctx)
        .map_err(|err| ScriptError::from_caught(&err))?;

    let ok_tx = Arc::clone(&shared_tx);
    let resolve_fn = Func::from(move |json: String| -> rquickjs::Result<()> {
        if let Some(tx) = ok_tx.lock().take() {
            let _ = tx.send(Ok(json));
        }
        Ok(())
    });
    let err_tx = shared_tx;
    let reject_fn = Func::from(
        move |val: Value<'_>, fallback_stack: Option<String>| -> rquickjs::Result<()> {
            if let Some(tx) = err_tx.lock().take() {
                let mut failure = ScriptError::from_js_value(&val);
                if failure.stack.trim().is_empty() {
                    failure.stack = fallback_stack.unwrap_or_default();
                }
                let _ = tx.send(Err(failure));
            }
            Ok(())
        },
    );

    runner
        .call::<_, ()>((eval_promise, ns, req_json, resolve_fn, reject_fn))
        .catch(ctx)
        .map_err(|err| ScriptError::from_caught(&err))
}
