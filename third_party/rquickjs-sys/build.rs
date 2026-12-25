#![allow(clippy::uninlined_format_args)]
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{self},
};

// WASI logic lifted from https://github.com/bytecodealliance/javy/blob/61616e1507d2bf896f46dc8d72687273438b58b2/crates/quickjs-wasm-sys/build.rs#L18

const WASI_SDK_VERSION_MAJOR: usize = 24;
const WASI_SDK_VERSION_MINOR: usize = 0;

fn download_wasi_sdk() -> PathBuf {
    let mut wasi_sdk_dir: PathBuf = env::var("OUT_DIR").unwrap().into();
    wasi_sdk_dir.push("wasi-sdk");

    fs::create_dir_all(&wasi_sdk_dir).unwrap();

    let major_version = WASI_SDK_VERSION_MAJOR;
    let minor_version = WASI_SDK_VERSION_MINOR;

    let mut archive_path = wasi_sdk_dir.clone();
    archive_path.push(format!("wasi-sdk-{major_version}-{minor_version}.tar.gz"));

    println!("SDK tar: {archive_path:?}");

    // Download archive if necessary
    if !archive_path.try_exists().unwrap() {
        let file_suffix = match (env::consts::OS, env::consts::ARCH) {
            ("linux", "x86") | ("linux", "x86_64") => "x86_64-linux",
            ("linux", "aarch64") => "arm64-linux",
            ("macos", "x86") | ("macos", "x86_64") => "x86_64-macos",
            ("macos", "aarch64") => "arm64-macos",
            ("windows", "x86") | ("windows", "x86_64") => "x86_64-windows",
            ("windows", "aarch64") => "arm64-windows",
            other => panic!("Unsupported platform tuple {:?}", other),
        };

        let uri = format!("https://github.com/WebAssembly/wasi-sdk/releases/download/wasi-sdk-{major_version}/wasi-sdk-{major_version}.{minor_version}-{file_suffix}.tar.gz");

        println!("Downloading WASI SDK archive from {uri} to {archive_path:?}");

        let output = process::Command::new("curl")
            .args([
                "--location",
                "-o",
                archive_path.to_string_lossy().as_ref(),
                uri.as_ref(),
            ])
            .output()
            .expect("failed to download the WASI SDK with curl");
        println!("curl output: {}", String::from_utf8_lossy(&output.stdout));
        println!("curl err: {}", String::from_utf8_lossy(&output.stderr));
        if !output.status.success() {
            panic!(
                "curl WASI SDK failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
    }

    let mut test_binary = wasi_sdk_dir.clone();
    test_binary.extend(["bin", "wasm-ld"]);
    // Extract archive if necessary
    if !test_binary.try_exists().unwrap() {
        println!("Extracting WASI SDK archive {archive_path:?}");
        let output = process::Command::new("tar")
            .args([
                "-zxf",
                archive_path.to_string_lossy().as_ref(),
                "--strip-components",
                "1",
            ])
            .current_dir(&wasi_sdk_dir)
            .output()
            .unwrap();
        if !output.status.success() {
            panic!(
                "Unpacking WASI SDK failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
    }

    wasi_sdk_dir
}

fn get_wasi_sdk_path() -> PathBuf {
    std::env::var_os("WASI_SDK")
        .map(PathBuf::from)
        .unwrap_or_else(download_wasi_sdk)
}

fn main() {
    #[cfg(feature = "logging")]
    pretty_env_logger::init();

    let features = [
        "bindgen",
        "update-bindings",
        "dump-bytecode",
        "dump-gc",
        "dump-gc-free",
        "dump-free",
        "dump-leaks",
        "dump-mem",
        "dump-objects",
        "dump-atoms",
        "dump-shapes",
        "dump-module-resolve",
        "dump-promise",
        "dump-read-object",
        "disable-assertions",
    ];

    for feature in &features {
        println!("cargo:rerun-if-env-changed={}", feature_to_cargo(feature));
    }
    println!("cargo:rerun-if-env-changed=CARGO_CFG_SANITIZE");

    let src_dir = Path::new("quickjs");

    let out_dir = env::var("OUT_DIR").expect("No OUT_DIR env var is set by cargo");
    let out_dir = Path::new(&out_dir);

    let header_files = [
        "builtin-array-fromasync.h",
        "builtin-iterator-zip-keyed.h",
        "builtin-iterator-zip.h",
        "cutils.h",
        "dtoa.h",
        "libregexp-opcode.h",
        "libregexp.h",
        "libunicode-table.h",
        "libunicode.h",
        "list.h",
        "quickjs-atom.h",
        "quickjs-opcode.h",
        "quickjs-c-atomics.h",
        "quickjs.h",
    ];

    let source_files = ["libregexp.c", "libunicode.c", "quickjs.c", "dtoa.c"];

    let mut defines: Vec<(String, Option<&str>)> = vec![("_GNU_SOURCE".into(), None)];

    #[cfg(feature = "disable-assertions")]
    defines.push(("NDEBUG".into(), None));

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap();

    let mut builder = cc::Build::new();
    builder
        .extra_warnings(false)
        .flag_if_supported("-Wno-implicit-const-int-float-conversion")
        //.flag("-Wno-array-bounds")
        //.flag("-Wno-format-truncation")
        ;

    match env::var("CARGO_CFG_SANITIZE").as_deref() {
        Ok("address") => {
            builder
                .flag("-fsanitize=address")
                .flag("-fno-sanitize-recover=all")
                .flag("-fno-omit-frame-pointer");
        }
        Ok("memory") => {
            builder
                .flag("-fsanitize=memory")
                .flag("-fno-sanitize-recover=all")
                .flag("-fno-omit-frame-pointer");
        }
        Ok("thread") => {
            builder
                .flag("-fsanitize=thread")
                .flag("-fno-sanitize-recover=all")
                .flag("-fno-omit-frame-pointer");
        }
        Ok(x) => println!("cargo:warning=Unsupported sanitize_option: '{x}'"),
        _ => {}
    }

    let mut bindgen_cflags = vec![];

    if target_os == "windows" {
        // The flags follow the compiler, not the target: plain clang targeting MSVC (`CC=clang`)
        // takes GNU-style flags, and reads `/std:c11` as a file name.
        builder.define("WIN32_LEAN_AND_MEAN", None);
        if builder.get_compiler().is_like_msvc() {
            builder.flag("/std:c11").flag("/experimental:c11atomics");
        } else {
            builder.flag("-std=c11");
        }
    }

    // wasm32-unknown-unknown takes the same emscripten-flavoured config as
    // wasi, but ships no libc: headers and the prebuilt libc.a come from
    // vendor/wasi-libc (see scripts/vendor-wasm-libc.sh), and the OS tail
    // (clock, stdio, abort) is supplied by wasm-shim/shim.c.
    let target_arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap();
    let is_wasm_unknown = target_arch == "wasm32" && target_os == "unknown";

    if target_os == "wasi" || is_wasm_unknown {
        // pretend we're emscripten - there are already ifdefs that match
        // also, wasi doesn't ahve FE_DOWNWARD or FE_UPWARD
        defines.push(("EMSCRIPTEN".into(), Some("1")));
        defines.push(("FE_DOWNWARD".into(), Some("0")));
        defines.push(("FE_UPWARD".into(), Some("0")));
    }

    if is_wasm_unknown {
        println!("cargo:rerun-if-changed=vendor/wasi-libc/include");
        let vendor_include = Path::new("vendor/wasi-libc/include")
            .canonicalize()
            .expect("vendor/wasi-libc/include is missing; run scripts/vendor-wasm-libc.sh");
        let flag = format!("-isystem{}", vendor_include.display());
        builder.flag(&flag);
        bindgen_cflags.push(flag);

        // quickjs now includes <fcntl.h> unconditionally; the vendored wasi-libc
        // headers have no such header and no O_* flags are used under EMSCRIPTEN.
        println!("cargo:rerun-if-changed=wasm-shim/include");
        let shim_include = Path::new("wasm-shim/include")
            .canonicalize()
            .expect("wasm-shim/include is missing");
        let flag = format!("-isystem{}", shim_include.display());
        builder.flag(&flag);
        bindgen_cflags.push(flag);
    }

    // kxed patch: generate symbol prefix header and inject it into compiled C sources.
    let mut prefix_header = String::new();
    for sym in PREFIXED_SYMBOLS {
        prefix_header.push_str(&format!("#define {sym} kxed_rquickjs_{sym}\n"));
    }
    fs::write(out_dir.join("kxed_rquickjs_prefix.h"), prefix_header)
        .expect("Unable to write kxed_rquickjs_prefix.h");

    for file in &source_files {
        let content = fs::read_to_string(src_dir.join(file))
            .expect("Unable to read source; try 'git submodule update --init'");
        let prefixed = format!("#include \"kxed_rquickjs_prefix.h\"\n{content}");
        fs::write(out_dir.join(file), prefixed).expect("Unable to write prefixed source");
    }
    for file in &header_files {
        fs::copy(src_dir.join(file), out_dir.join(file))
            .expect("Unable to copy source; try 'git submodule update --init'");
    }
    fs::copy("quickjs.bind.h", out_dir.join("quickjs.bind.h")).expect("Unable to copy source");

    if target_os == "wasi" && !matches!(env::var("RQUICKJS_SYS_NO_WASI_SDK").as_deref(), Ok("1")) {
        let wasi_sdk_path = get_wasi_sdk_path();
        if !wasi_sdk_path.try_exists().unwrap() {
            panic!(
                "wasi-sdk not installed in specified path of {}",
                wasi_sdk_path.display()
            );
        }
        env::set_var("CC", wasi_sdk_path.join("bin/clang").to_str().unwrap());
        env::set_var("AR", wasi_sdk_path.join("bin/ar").to_str().unwrap());
        let sysroot = format!(
            "--sysroot={}",
            wasi_sdk_path.join("share/wasi-sysroot").display()
        );
        env::set_var("CFLAGS", &sysroot);
        bindgen_cflags.push(sysroot);
    }

    // generating bindings
    bindgen(
        out_dir,
        out_dir.join("quickjs.bind.h"),
        &defines,
        bindgen_cflags,
    );

    for (name, value) in &defines {
        builder.define(name, *value);
    }

    for src in &source_files {
        builder.file(out_dir.join(src));
    }

    if is_wasm_unknown {
        // The shim goes into libquickjs.a rather than its own archive: lld
        // resolves an archive to a fixpoint, so every definition here is
        // picked up before libc.a is reached and the matching libc.a member
        // (and whatever WASI import it would have needed) is never
        // extracted.
        println!("cargo:rerun-if-changed=wasm-shim/shim.c");
        builder.file("wasm-shim/shim.c");
    }

    // kxed patch: avoid colliding with libquickjs.a from quickjs-jit-sys
    builder.compile("kxed_rquickjs_sys");

    // Emitted after `compile` so `-lquickjs` precedes `-lc` on the link line.
    if is_wasm_unknown {
        println!("cargo:rerun-if-changed=vendor/wasi-libc/lib/libc.a");
        let vendor_lib = Path::new("vendor/wasi-libc/lib")
            .canonicalize()
            .expect("vendor/wasi-libc/lib is missing; run scripts/vendor-wasm-libc.sh");
        println!("cargo:rustc-link-search=native={}", vendor_lib.display());
        println!("cargo:rustc-link-lib=static=c");
    }

    // On targets without 64-bit atomics (e.g. armhf), emit `-latomic`,
    // otherwise __atomic_fetch_sub_8 and friends are undefined.
    let has_atomic64 = env::var("CARGO_CFG_TARGET_HAS_ATOMIC")
        .map(|v| v.split(',').any(|s| s == "64"))
        .unwrap_or(false);
    if !has_atomic64 && target_os == "linux" {
        println!("cargo:rustc-link-lib=atomic");
    }
}

// kxed patch: 325 exported symbols from rquickjs-sys 0.15.0 (union of nm -gU and src/bindings/*.rs)
const PREFIXED_SYMBOLS: &[&str] = &[
    "JS_AddIntrinsicAToB",
    "JS_AddIntrinsicBaseObjects",
    "JS_AddIntrinsicBigInt",
    "JS_AddIntrinsicDOMException",
    "JS_AddIntrinsicDate",
    "JS_AddIntrinsicEval",
    "JS_AddIntrinsicJSON",
    "JS_AddIntrinsicMapSet",
    "JS_AddIntrinsicPromise",
    "JS_AddIntrinsicProxy",
    "JS_AddIntrinsicRegExp",
    "JS_AddIntrinsicRegExpCompiler",
    "JS_AddIntrinsicTypedArrays",
    "JS_AddIntrinsicWeakRef",
    "JS_AddModuleExport",
    "JS_AddModuleExportList",
    "JS_AddPerformance",
    "JS_AddRuntimeFinalizer",
    "JS_AtomToCStringLen",
    "JS_AtomToString",
    "JS_AtomToValue",
    "JS_Call",
    "JS_CallConstructor",
    "JS_CallConstructor2",
    "JS_ClearUncatchableError",
    "JS_ComputeMemoryUsage",
    "JS_DefineProperty",
    "JS_DefinePropertyGetSet",
    "JS_DefinePropertyValue",
    "JS_DefinePropertyValueInt64",
    "JS_DefinePropertyValueStr",
    "JS_DefinePropertyValueUint32",
    "JS_DefinePropertyValueValue",
    "JS_DeleteProperty",
    "JS_DeletePropertyInt64",
    "JS_DetachArrayBuffer",
    "JS_DetectModule",
    "JS_DumpMemoryUsage",
    "JS_DupAtom",
    "JS_DupAtomRT",
    "JS_DupContext",
    "JS_DupValue",
    "JS_DupValueRT",
    "JS_EnqueueJob",
    "JS_Eval",
    "JS_Eval2",
    "JS_EvalFunction",
    "JS_EvalThis",
    "JS_EvalThis2",
    "JS_ExecutePendingJob",
    "JS_FinishDynamicImport",
    "JS_FreeAtom",
    "JS_FreeAtomRT",
    "JS_FreeCString",
    "JS_FreeCStringRT",
    "JS_FreeCStringRT_UTF16",
    "JS_FreeCStringUTF16",
    "JS_FreeContext",
    "JS_FreePropertyEnum",
    "JS_FreeRuntime",
    "JS_FreeValue",
    "JS_FreeValueRT",
    "JS_FreezeObject",
    "JS_GetAnyOpaque",
    "JS_GetArrayBuffer",
    "JS_GetClassID",
    "JS_GetClassName",
    "JS_GetClassProto",
    "JS_GetContextOpaque",
    "JS_GetDumpFlags",
    "JS_GetException",
    "JS_GetFunctionProto",
    "JS_GetGCThreshold",
    "JS_GetGlobalObject",
    "JS_GetImportMeta",
    "JS_GetLength",
    "JS_GetModuleName",
    "JS_GetModuleNamespace",
    "JS_GetModulePrivateValue",
    "JS_GetOpaque",
    "JS_GetOpaque2",
    "JS_GetOwnProperty",
    "JS_GetOwnPropertyNames",
    "JS_GetPendingJobContext",
    "JS_GetProperty",
    "JS_GetPropertyInt64",
    "JS_GetPropertyStr",
    "JS_GetPropertyUint32",
    "JS_GetPropertyValue",
    "JS_GetPrototype",
    "JS_GetProxyHandler",
    "JS_GetProxyTarget",
    "JS_GetRuntime",
    "JS_GetRuntimeOpaque",
    "JS_GetScriptOrModuleName",
    "JS_GetTypedArrayBuffer",
    "JS_GetTypedArrayType",
    "JS_GetUint8Array",
    "JS_GetVersion",
    "JS_HasException",
    "JS_HasProperty",
    "JS_Invoke",
    "JS_IsArray",
    "JS_IsArrayBuffer",
    "JS_IsAsyncFunction",
    "JS_IsConstructor",
    "JS_IsDataView",
    "JS_IsDate",
    "JS_IsEqual",
    "JS_IsError",
    "JS_IsExtensible",
    "JS_IsFunction",
    "JS_IsImmutableArrayBuffer",
    "JS_IsInstanceOf",
    "JS_IsJobPending",
    "JS_IsLiveObject",
    "JS_IsMap",
    "JS_IsPromise",
    "JS_IsProxy",
    "JS_IsRegExp",
    "JS_IsRegisteredClass",
    "JS_IsSameValue",
    "JS_IsSameValueZero",
    "JS_IsSet",
    "JS_IsStrictEqual",
    "JS_IsUncatchableError",
    "JS_IsWeakMap",
    "JS_IsWeakRef",
    "JS_IsWeakSet",
    "JS_JSONStringify",
    "JS_LoadModule",
    "JS_MarkValue",
    "JS_NewArray",
    "JS_NewArrayBuffer",
    "JS_NewArrayBufferCopy",
    "JS_NewArrayFrom",
    "JS_NewAtom",
    "JS_NewAtomLen",
    "JS_NewAtomString",
    "JS_NewAtomUInt32",
    "JS_NewBigInt64",
    "JS_NewBigUint64",
    "JS_NewCClosure",
    "JS_NewCFunction2",
    "JS_NewCFunction3",
    "JS_NewCFunctionData",
    "JS_NewCFunctionData2",
    "JS_NewCModule",
    "JS_NewClass",
    "JS_NewClassID",
    "JS_NewContext",
    "JS_NewContextRaw",
    "JS_NewDate",
    "JS_NewError",
    "JS_NewInternalError",
    "JS_NewNumber",
    "JS_NewObject",
    "JS_NewObjectClass",
    "JS_NewObjectFrom",
    "JS_NewObjectFromStr",
    "JS_NewObjectProto",
    "JS_NewObjectProtoClass",
    "JS_NewPlainError",
    "JS_NewPrivateSymbol",
    "JS_NewPromiseCapability",
    "JS_NewProxy",
    "JS_NewRangeError",
    "JS_NewReferenceError",
    "JS_NewRuntime",
    "JS_NewRuntime2",
    "JS_NewRuntime3",
    "JS_NewSettledPromise",
    "JS_NewStringLen",
    "JS_NewStringUTF16",
    "JS_NewSymbol",
    "JS_NewSyntaxError",
    "JS_NewTypeError",
    "JS_NewTypedArray",
    "JS_NewUint8Array",
    "JS_NewUint8ArrayCopy",
    "JS_ParseJSON",
    "JS_PreventExtensions",
    "JS_PromiseMarkAsHandled",
    "JS_PromiseResult",
    "JS_PromiseState",
    "JS_PromiseThen",
    "JS_ReadObject",
    "JS_ReadObject2",
    "JS_ResetUncatchableError",
    "JS_ResolveModule",
    "JS_RunGC",
    "JS_SealObject",
    "JS_SetCanBlock",
    "JS_SetClassProto",
    "JS_SetConstructor",
    "JS_SetConstructorBit",
    "JS_SetContextOpaque",
    "JS_SetDumpFlags",
    "JS_SetDynamicImportFunc",
    "JS_SetGCThreshold",
    "JS_SetHostPromiseRejectionTracker",
    "JS_SetImmutableArrayBuffer",
    "JS_SetInterruptHandler",
    "JS_SetIsHTMLDDA",
    "JS_SetLength",
    "JS_SetMaxStackSize",
    "JS_SetMemoryLimit",
    "JS_SetModuleExport",
    "JS_SetModuleExportList",
    "JS_SetModuleLoaderFunc",
    "JS_SetModuleLoaderFunc2",
    "JS_SetModuleNormalizeFunc2",
    "JS_SetModulePrivateValue",
    "JS_SetOpaque",
    "JS_SetPromiseHook",
    "JS_SetProperty",
    "JS_SetPropertyFunctionList",
    "JS_SetPropertyInt64",
    "JS_SetPropertyStr",
    "JS_SetPropertyUint32",
    "JS_SetPropertyValue",
    "JS_SetPrototype",
    "JS_SetRuntimeInfo",
    "JS_SetRuntimeOpaque",
    "JS_SetSharedArrayBufferFunctions",
    "JS_SetUncatchableError",
    "JS_Throw",
    "JS_ThrowDOMException",
    "JS_ThrowInternalError",
    "JS_ThrowOutOfMemory",
    "JS_ThrowPlainError",
    "JS_ThrowRangeError",
    "JS_ThrowReferenceError",
    "JS_ThrowSyntaxError",
    "JS_ThrowTypeError",
    "JS_ToBigInt64",
    "JS_ToBigUint64",
    "JS_ToBool",
    "JS_ToCStringLen2",
    "JS_ToCStringLenUTF16",
    "JS_ToFloat64",
    "JS_ToIndex",
    "JS_ToInt32",
    "JS_ToInt64",
    "JS_ToInt64Clamp",
    "JS_ToInt64Ext",
    "JS_ToInt64Sat",
    "JS_ToNumber",
    "JS_ToObject",
    "JS_ToObjectString",
    "JS_ToPropertyKey",
    "JS_ToString",
    "JS_UpdateStackTop",
    "JS_ValueToAtom",
    "JS_WriteObject",
    "JS_WriteObject2",
    "cr_copy",
    "cr_free",
    "cr_init",
    "cr_invert",
    "cr_op",
    "cr_op1",
    "cr_realloc",
    "cr_regexp_canonicalize",
    "i32toa",
    "i64toa",
    "i64toa_radix",
    "js_atod",
    "js_calloc",
    "js_calloc_rt",
    "js_dtoa",
    "js_dtoa_max_len",
    "js_free",
    "js_free_rt",
    "js_malloc",
    "js_malloc_rt",
    "js_malloc_usable_size",
    "js_malloc_usable_size_rt",
    "js_mallocz",
    "js_mallocz_rt",
    "js_parse_error",
    "js_realloc",
    "js_realloc2",
    "js_realloc_rt",
    "js_std_cmd",
    "js_strdup",
    "js_string_codePointRange",
    "js_strndup",
    "lre_canonicalize",
    "lre_case_conv",
    "lre_check_bytecode",
    "lre_check_stack_overflow",
    "lre_check_timeout",
    "lre_compile",
    "lre_ctype_bits",
    "lre_exec",
    "lre_get_alloc_count",
    "lre_get_capture_count",
    "lre_get_flags",
    "lre_get_groupnames",
    "lre_hash_key",
    "lre_id_continue_table_ascii",
    "lre_id_start_table_ascii",
    "lre_is_case_ignorable",
    "lre_is_cased",
    "lre_is_id_continue",
    "lre_is_id_start",
    "lre_is_space_non_ascii",
    "lre_is_white_space",
    "lre_parse_escape",
    "lre_realloc",
    "qjsc_builtin_array_fromasync",
    "qjsc_builtin_array_fromasync_size",
    "qjsc_builtin_iterator_zip",
    "qjsc_builtin_iterator_zip_keyed",
    "qjsc_builtin_iterator_zip_keyed_size",
    "qjsc_builtin_iterator_zip_size",
    "u32toa",
    "u64toa",
    "u64toa_radix",
    "unicode_general_category",
    "unicode_normalize",
    "unicode_prop",
    "unicode_script",
    "unicode_sequence_prop",
];

fn rewrite_bindings(source: &str) -> String {
    let mut out = String::with_capacity(source.len() + 4096);
    let mut extern_depth: usize = 0;

    for line in source.lines() {
        let trimmed = line.trim();
        let opens = line.bytes().filter(|&b| b == b'{').count();
        let closes = line.bytes().filter(|&b| b == b'}').count();

        if extern_depth == 0 {
            if trimmed.starts_with("unsafe extern \"C\"") || trimmed.starts_with("extern \"C\"") {
                extern_depth = opens.saturating_sub(closes);
            }
            out.push_str(line);
            out.push('\n');
            continue;
        }

        if let Some(sym) = extract_extern_symbol(trimmed) {
            if PREFIXED_SYMBOLS.binary_search(&sym).is_ok() {
                let indent_len = line.len() - line.trim_start().len();
                let indent = &line[..indent_len];
                out.push_str(&format!("{indent}#[link_name = \"kxed_rquickjs_{sym}\"]\n"));
            }
        }
        out.push_str(line);
        out.push('\n');
        extern_depth = extern_depth.saturating_add(opens).saturating_sub(closes);
    }

    out
}

fn extract_extern_symbol(trimmed: &str) -> Option<&str> {
    let rest = trimmed
        .strip_prefix("pub fn ")
        .or_else(|| trimmed.strip_prefix("pub static "))?;
    let end = rest.find(['(', ':', ' ']).unwrap_or(rest.len());
    let ident = &rest[..end];
    (!ident.is_empty()).then_some(ident)
}

fn feature_to_cargo(name: impl AsRef<str>) -> String {
    format!("CARGO_FEATURE_{}", feature_to_define(name))
}

fn feature_to_define(name: impl AsRef<str>) -> String {
    name.as_ref().to_uppercase().replace('-', "_")
}

#[cfg(not(feature = "bindgen"))]
fn bindgen<'a, D, H, X, K, V>(out_dir: D, _header_file: H, _defines: X, _add_cflags: Vec<String>)
where
    D: AsRef<Path>,
    H: AsRef<Path>,
    X: IntoIterator<Item = &'a (K, Option<V>)>,
    K: AsRef<str> + 'a,
    V: AsRef<str> + 'a,
{
    let target = env::var("TARGET").unwrap();

    let prebuilt_path = Path::new("src")
        .join("bindings")
        .join(format!("{target}.rs"));
    println!("cargo:rerun-if-changed={}", prebuilt_path.display());

    if !prebuilt_path
        .canonicalize()
        .map(|x| x.exists())
        .unwrap_or(false)
    {
        println!(
            "cargo:warning=rquickjs probably doesn't ship bindings for platform `{}({})`. try the `bindgen` feature instead.",
            target,
            env::var("BUILD_TARGET").unwrap_or("n/a".into())
        );
    }

    let raw_bindings = fs::read_to_string(&prebuilt_path)
        .unwrap_or_else(|e| panic!("Unable to read {}: {e}", prebuilt_path.display()));
    let rewritten = rewrite_bindings(&raw_bindings);

    let bindings_file = out_dir.as_ref().join("bindings.rs");
    fs::write(bindings_file, rewritten).unwrap();
}

#[cfg(feature = "bindgen")]
fn bindgen<'a, D, H, X, K, V>(out_dir: D, header_file: H, defines: X, add_cflags: Vec<String>)
where
    D: AsRef<Path>,
    H: AsRef<Path>,
    X: IntoIterator<Item = &'a (K, Option<V>)>,
    K: AsRef<str> + 'a,
    V: AsRef<str> + 'a,
{
    let out_dir = out_dir.as_ref();
    let header_file = header_file.as_ref();

    let target = env::var("TARGET").unwrap();
    let host = env::var("HOST").unwrap();

    // When cross-compiling with the `macro` feature, sys also gets built for the host.
    // If LIBCLANG_PATH points at the cross toolchain (e.g. Android NDK), that host build
    // generates mismatched bindings, so reuse the bundled binding for the host instead.
    // `update-bindings` still regenerates.
    if target == host && env::var("CARGO_FEATURE_UPDATE_BINDINGS").is_err() {
        let bundled = Path::new("src")
            .join("bindings")
            .join(format!("{}.rs", target));
        if bundled.exists() {
            println!(
                "cargo:warning=using bundled bindings for host target `{}` instead of running bindgen (enable the `update-bindings` feature to regenerate)",
                target
            );
            println!("cargo:rerun-if-changed={}", bundled.display());
            // kxed patch: rewrite bundled bindings into OUT_DIR/bindings.rs with kxed_rquickjs_ link names
            let raw_bindings = fs::read_to_string(&bundled)
                .unwrap_or_else(|e| panic!("Unable to read {}: {e}", bundled.display()));
            fs::write(out_dir.join("bindings.rs"), rewrite_bindings(&raw_bindings))
                .expect("Unable to write rewritten bundled bindings");
            return;
        }
    }

    let mut cflags = add_cflags;

    //format!("-I{}", out_dir.parent().display()),

    for (name, value) in defines {
        cflags.push(if let Some(value) = value {
            format!("-D{}={}", name.as_ref(), value.as_ref())
        } else {
            format!("-D{}", name.as_ref())
        });
    }

    let mut builder = bindgen_rs::Builder::default()
        .use_core()
        .detect_include_paths(true)
        .clang_arg("-xc")
        .clang_arg("-v")
        .clang_args(cflags)
        .size_t_is_usize(false)
        .header(header_file.display().to_string())
        .allowlist_type("JS.*")
        .allowlist_function("js.*")
        .allowlist_function("JS.*")
        .allowlist_function("__JS.*")
        .allowlist_var("JS.*")
        .opaque_type("FILE")
        .blocklist_type("FILE")
        .blocklist_function("JS_DumpMemoryUsage");

    if env::var("CARGO_CFG_TARGET_OS").unwrap() == "wasi" {
        builder = builder.clang_arg("-fvisibility=default");
    }

    let bindings = builder.generate().expect("Unable to generate bindings");

    let bindings_file = out_dir.join("bindings.rs");

    bindings
        .write_to_file(&bindings_file)
        .expect("Couldn't write bindings");

    // Special case to support bundled bindings (kept unprefixed)
    if env::var("CARGO_FEATURE_UPDATE_BINDINGS").is_ok() {
        let dest_dir = Path::new("src").join("bindings");
        fs::create_dir_all(&dest_dir).unwrap();

        let dest_file = format!("{}.rs", env::var("TARGET").unwrap());
        fs::copy(&bindings_file, dest_dir.join(dest_file)).unwrap();
    }

    // kxed patch: rewrite OUT_DIR/bindings.rs with kxed_rquickjs_ link names
    let raw_bindings = fs::read_to_string(&bindings_file).expect("Couldn't read bindings");
    fs::write(&bindings_file, rewrite_bindings(&raw_bindings))
        .expect("Couldn't rewrite bindings");
}
