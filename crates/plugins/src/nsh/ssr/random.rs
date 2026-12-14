//! 服务端 QuickJS 的 `crypto.getRandomValues` 与 `crypto.randomUUID`：nsh-engine 的 `crypto` feature 要 `rsa` 的 `sha2` feature，webauthn 锁定的 `rsa 0.10.0` 已没有它；
//! 宿主通道的调用只返回 Promise，同步取不到值。所以每次渲染由宿主 CSPRNG 取一池字节写进 bundle 前的同一行脚本，垫片只消费这池字节，不在 JS 里生成随机数。

/// 一次渲染可取的随机字节数，够 256 个 UUID；`getRandomValues` 单次上限按 Web 规范是 65536 字节，但首屏渲染用不到这么多。
const POOL_BYTES: usize = 4096;

/// shortcut: 字节池耗尽即抛错（不退回 `Math.random`）；nsh-engine 的 `crypto` feature 能在锁定的依赖上编译后，改用引擎自带的 `crypto` 并删掉这个垫片。
const SHIM: &str = r#"(()=>{if(globalThis.crypto)return;const p="POOL";let o=0;const take=n=>{if(o+n*2>p.length)throw new Error("nsh SSR random pool exhausted");const b=new Uint8Array(n);for(let i=0;i<n;i++)b[i]=parseInt(p.substr(o+2*i,2),16);o+=2*n;return b};const getRandomValues=a=>{if(!ArrayBuffer.isView(a)||a instanceof DataView||a instanceof Float32Array||a instanceof Float64Array)throw new TypeError("getRandomValues needs an integer typed array");if(a.byteLength>65536)throw new RangeError("getRandomValues takes at most 65536 bytes");new Uint8Array(a.buffer,a.byteOffset,a.byteLength).set(take(a.byteLength));return a};const randomUUID=()=>{const b=take(16);b[6]=b[6]&15|64;b[8]=b[8]&63|128;const h=Array.from(b,x=>x.toString(16).padStart(2,"0")).join("");return h.slice(0,8)+"-"+h.slice(8,12)+"-"+h.slice(12,16)+"-"+h.slice(16,20)+"-"+h.slice(20)};Object.defineProperty(globalThis,"crypto",{value:Object.freeze({getRandomValues,randomUUID}),configurable:true})})();"#;

/// 在 bundle 前接上垫片。垫片与原文第一行同行，堆栈的行号不变。
pub(super) fn with_crypto(source: &str) -> Result<String, String> {
    let mut pool = [0u8; POOL_BYTES];
    getrandom::fill(&mut pool).map_err(|_| "nsh SSR 取随机数失败".to_owned())?;
    let mut out = String::with_capacity(SHIM.len() + POOL_BYTES * 2 + source.len());
    let (head, tail) = SHIM.split_once("POOL").expect("shim has a pool slot");
    out.push_str(head);
    out.push_str(&const_hex::encode(pool));
    out.push_str(tail);
    out.push_str(source);
    Ok(out)
}
