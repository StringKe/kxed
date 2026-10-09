# Starting point

This page builds the smallest kxed process from an empty directory: one binary with one HTTP route.

## Write the code

kxed is pinned to Rust `1.98.1`. In an empty directory, create `Cargo.toml`:

```toml
[package]
name = "guide-start"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git" }
```

`edition` is 2024 and `rust-version` is the version kxed is pinned to. When you create the project with `cargo new guide-start`, replace the generated `Cargo.toml` with the content above.

`src/main.rs`:

```rust
use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .routes(|router| {
            router.route("/", get(index));
        })
        .run()
        .await
}

async fn index() -> &'static str {
    "chat backend\n"
}
```

There is one way to write the entry point: `#[kxed::main] async fn main() -> kxed::Result<()>`. It builds its own multi-threaded Tokio runtime, and applications that use `spawn_blocking`, `tokio::fs` or TLS write it the same way.

Code writes `use kxed::prelude::*;`. Names outside the prelude live in topic modules such as `kxed::task`, `kxed::config` and `kxed::http`; the only types at the root path are `App`, `AppCtx`, `AppErr`, `Result`, `CallFailure` and the attribute macros, next to the topic modules and the re-exported dependency crates (`kxed::serde_json`, `kxed::tracing`, `kxed::axum` and so on). The module table is in [SPEC section 2](../../SPEC.md#2-应用依赖和入口).

The application usually declares only the `kxed` dependency and takes Tokio, axum, serde and metrics from the facade, for example `kxed::serde_json::json!` and `kxed::metrics::counter!`. There are two exceptions: an application that enables the `validate` feature and writes `#[derive(garde::Validate)]` depends directly on `garde` at the same version as kxed's root `Cargo.toml` (see [request validation](02-http.md)); a type with generic parameters cannot use the prelude's `Deserialize` and uses `kxed::serde::Deserialize` with `#[serde(crate = "kxed::serde")]` instead.

`App::new()` is the composition root and assembles the built-in capabilities such as Task, Event and Resident together with the HTTP and WebSocket listeners automatically. `run()` starts the process and, on SIGINT or SIGTERM, shuts down in reverse order.

With zero configuration HTTP listens on `127.0.0.1:8080`; changing ports is covered in [Configuration](08-config.md). `/healthz`, `/readyz` and `/metrics` are reserved by the framework, and registering any of these paths makes startup fail. Process-level defaults such as the logging variables, `kxed::Result`, the listeners and the panic strategy are in the [configuration reference's process defaults](../../CONFIGURATION.md#进程缺省行为); the pages run without reading it.

## Verification

```bash run
cargo run
```

In another terminal:

```bash exec
curl --fail http://127.0.0.1:8080/
curl --fail --silent http://127.0.0.1:8080/healthz; echo
curl --fail --silent http://127.0.0.1:8080/readyz; echo
```

Expected output:

```text output
chat backend
ok
ready
```

## Dependencies and features

kxed is not published on crates.io, so the dependency is the git dependency from the [README quick start](../README.md#quick-start). Official plugins are selected through features on the git dependency, for example `kxed = { git = "https://github.com/StringKe/kxed.git", features = ["security", "session"] }`; the feature names and configuration entry points of every official plugin are in the [official plugin index](../../../plugins/README.md).

The guide pages use SQLite only and need no patch table. Switching to a PostgreSQL or MySQL feature requires copying the `[patch.crates-io]` table from [Dependency patches](../README.md#dependency-patches), and without it the build fails with `REQUIRES_KXED_PATCH_CRATES_IO_IN_ROOT_CARGO_TOML`. Each page lists the features it uses in its own `Cargo.toml`.

## Reference

- [SPEC section 2](../../SPEC.md#2-应用依赖和入口): the prelude and the topic module table
- [Configuration reference: process defaults](../../CONFIGURATION.md#进程缺省行为)
- [Official plugin index](../../../plugins/README.md)
