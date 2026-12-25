use crate::web_ssr::{
    KxedSsrContext, KxedSsrRequest, KxedSsrServerOnly, KxedSsrViewer, SsrRenderConfig, SsrRenderer,
};
use std::collections::BTreeMap;

fn simple_req() -> KxedSsrRequest {
    KxedSsrRequest {
        url: "https://site.test/".to_owned(),
        method: "GET".to_owned(),
        headers: BTreeMap::new(),
        cookies: BTreeMap::new(),
        context: KxedSsrContext {
            locale: "en".to_owned(),
            fallback_locale: "en".to_owned(),
            tenant: None,
            viewer: KxedSsrViewer::default(),
            flags: BTreeMap::new(),
            trace_id: "sec-reg".to_owned(),
            build_id: "sec-reg".to_owned(),
            api_version: 1,
            server_only: KxedSsrServerOnly::default(),
            plugins: BTreeMap::new(),
        },
    }
}

async fn run_official_poc(body: &str, max_stack_bytes: Option<usize>) -> Result<String, String> {
    let script = format!(
        r#"
function assert(actual, expected) {{
    if (arguments.length === 1) {{
        if (!actual) throw new Error('assertion failed');
        return;
    }}
    if (actual !== expected) {{
        throw new Error('assertion failed: got ' + String(actual) + ' expected ' + String(expected));
    }}
}}
function gc() {{
    const arr = [];
    for (let i = 0; i < 6000; i++) arr.push({{ a: i, b: [i, i + 1, i + 2, i + 3] }});
    arr.length = 0;
}}
export async function render(req) {{
{body}
    return {{ status: 200, html: 'ok' }};
}}
"#
    );
    let mut cfg = SsrRenderConfig::default().with_pool_size(1);
    if let Some(stack) = max_stack_bytes {
        cfg = cfg.with_max_stack_bytes(stack);
    }
    let renderer = SsrRenderer::new(cfg)
        .await
        .map_err(|e| format!("renderer: {e}"))?;
    let template = renderer
        .compile(&script)
        .await
        .map_err(|e| format!("compile: {e}"))?;
    let out = template
        .render(simple_req())
        .await
        .map_err(|e| format!("render: {e}"))?;
    Ok(out.html)
}

/// RUSTSEC-2026-0709 #1 (b15a5f1 / quickjs bug1907.js): Map/Set.prototype.clear UAF
/// 旧版 rquickjs-sys 0.11.0 子进程实测 SIGSEGV (exit=139)。
#[tokio::test]
async fn rustsec_2026_0709_map_and_set_clear_uaf_safe() {
    let body = r#"
        {
            const m = new Map();
            m.set("a", 0);
            m.set("b", 0);
            let it = m.keys();
            it.next();
            it.next();
            m.delete("b");
            m.set("a", it);
            it = null;
            m.clear();
            assert(m.size, 0);
        }
        {
            const s = new Set();
            let h = {};
            s.add(h);
            s.add("b");
            let it = s.values();
            it.next();
            it.next();
            s.delete("b");
            h.it = it;
            h = it = null;
            s.clear();
            assert(s.size, 0);
        }
        {
            const m = new Map([["a", 0], ["b", 1], ["c", 2], ["d", 3]]);
            let it = m.entries();
            it.next();
            it.next();
            m.delete("b");
            m.delete("c");
            m.set("a", it);
            it = null;
            m.clear();
            assert(m.size, 0);
        }
    "#;
    assert_eq!(run_official_poc(body, None).await.expect("bug1907"), "ok");
}

/// RUSTSEC-2026-0709 #2 (b3f3934 / finalization-registry-unregister.js): FinalizationRegistry UAF
/// 旧版 rquickjs-sys 0.11.0 子进程实测 SIGSEGV (exit=139)。
#[tokio::test]
async fn rustsec_2026_0709_finalization_registry_unregister_uaf_safe() {
    let body = r#"
        {
            const registry = new FinalizationRegistry(() => {});
            const token = {};
            const first = {};
            let second = {};
            registry.register(first, second, token);
            registry.register(second, 42, token);
            second = undefined;
            assert(registry.unregister(token), true);
            assert(registry.unregister(token), false);
        }
        {
            const registry = new FinalizationRegistry(() => {});
            const token = {};
            const first = {};
            let a = {}, b = {}, c = Symbol("c");
            registry.register(first, a, token);
            registry.register(a, b, token);
            registry.register(b, c, token);
            registry.register(c, 42, token);
            a = b = c = undefined;
            assert(registry.unregister(token), true);
            assert(registry.unregister(token), false);
        }
    "#;
    assert_eq!(
        run_official_poc(body, None)
            .await
            .expect("finalization-registry-unregister"),
        "ok"
    );
}

/// RUSTSEC-2026-0709 #3 (9520aeb / quickjs bug1910.js): generator captured during prologue UAF
/// 旧版 rquickjs-sys 0.11.0 子进程实测 SIGABRT (exit=134, gc_decref_child ref_count > 0)。
#[tokio::test]
async fn rustsec_2026_0709_generator_prologue_capture_safe() {
    let body = r#"
        for (const ctor of [function*() {}.constructor, async function*() {}.constructor]) {
            let args;
            await (async function() {
                const g = ctor("leak", "self", "leak(arguments); self = yield 1; yield 2;");
                const it = g((a) => { args = a; }, 0);
                await it.next();
                await it.next(it);
            })();
            gc();
            const it = args[1];
            assert(typeof it, "object");
            assert(typeof it.next, "function");
        }
        for (const ctor of [function*() {}.constructor, async function*() {}.constructor]) {
            let leaked, ref;
            (function() {
                const gen = ctor("leak", "a = leak(() => this)", "yield 1;");
                const o = { tag: "this" };
                ref = new WeakRef(o);
                o.g = gen.call(o, (f) => { leaked = f; });
            })();
            gc();
            assert(ref.deref() !== undefined, true);
            assert(leaked().tag, "this");
            assert(typeof leaked().g.next, "function");
        }
    "#;
    assert_eq!(run_official_poc(body, None).await.expect("bug1910"), "ok");
}

/// RUSTSEC-2026-0709 #4 (691775b / eval-closure-var-limit.js): direct eval > 65,535 closure vars
/// 旧版 rquickjs-sys 0.11.0 子进程实测未抛 SyntaxError 导致越界 (exit=101)。
#[tokio::test]
async fn rustsec_2026_0709_direct_eval_many_closure_vars_safe() {
    let body = r#"
        const n = 32768;
        const inner = Function("a,".repeat(n - 1) + "a",
            "return function(" + "a,".repeat(1000) + "z," + "a,".repeat(n - 1002) + "a" +
            ") { return eval('z'); }")();
        let threw;
        try {
            inner();
        } catch (e) {
            threw = e;
        }
        assert(threw instanceof SyntaxError, true);
        assert((function(z) { return eval("z"); })(42), 42);
    "#;
    assert_eq!(
        run_official_poc(body, Some(8 * 1024 * 1024))
            .await
            .expect("eval-closure-var-limit"),
        "ok"
    );
}

/// RUSTSEC-2026-0709 #5 (4589fdb / quickjs bug1908.js): direct eval in empty argument scope
/// 旧版 rquickjs-sys 0.11.0 子进程实测 SIGSEGV (exit=139)。
#[tokio::test]
async fn rustsec_2026_0709_direct_eval_empty_arg_scope_safe() {
    let body = r#"
        var outer = 42, seen;
        var f = ({} = eval("1")) => 1;
        assert(f(), 1);
        assert(f({}), 1);
        class C { m([] = eval("[]")) { return 2; } }
        assert(new C().m(), 2);
        function g({} = eval("1")) { return 3; }
        assert(g(), 3);
        var h = (...[{} = eval("1")]) => 4;
        assert(h(), 4);
        var r = ({} = eval("seen = outer + 1")) => seen;
        assert(r(), 43);
        var n = (a, {} = eval("a")) => a;
        assert(n(6), 6);
    "#;
    assert_eq!(run_official_poc(body, None).await.expect("bug1908"), "ok");
}

/// RUSTSEC-2026-0709 #6 (16ae782 / atom-string-slice.js): long substring interned as atom overflow
/// 旧版 rquickjs-sys 0.11.0 子进程实测堆越界读返回 17 而非 1 (exit=101)。
#[tokio::test]
async fn rustsec_2026_0709_long_substring_atom_overflow_safe() {
    let body = r#"
        const parent = "0".repeat(1999) + "1" + "7".repeat(1000);
        const slice = parent.substring(0, 2000);
        const holder = {};
        holder[slice] = 1;
        const desc = Symbol(slice).description;
        assert(desc.length, 2000);
        assert(desc === slice, true);
        assert(parseFloat(desc), 1);
        assert(parseInt(desc, 10), 1);
        assert(Number(desc), 1);
        assert(BigInt(desc), 1n);
        assert(Object.keys(holder)[0] === slice, true);
        assert(parseFloat(Object.keys(holder)[0]), 1);
    "#;
    assert_eq!(
        run_official_poc(body, None)
            .await
            .expect("atom-string-slice"),
        "ok"
    );
}
