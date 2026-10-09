# Result dispatch: waiting for one function result

This page adds moderation to chat messages: a function declared with `#[dispatch]` returns its result to the caller on the spot, and a message containing a blocked word returns the business error `text_blocked`.

## Write the code

Create `Cargo.toml`:

```toml
[package]
name = "guide-dispatch"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git" }
```

Create `src/review.rs`:

```rust
use kxed::prelude::*;

const BLOCKED: [&str; 2] = ["spam", "scam"];

#[derive(Serialize, Deserialize)]
pub(crate) struct Review {
    words: usize,
    reviewed_by: u32,
}

/// A business error is a settled outcome of an executed function, so a resend gives the same result; framework errors keep the `DispatchError` classification.
#[derive(Debug, Serialize, Deserialize, kxed::CallFailure)]
pub(crate) enum ReviewError {
    #[call_failure(code = "text_blocked", status = 422, message = "text contains {word}")]
    Blocked { word: String },
    #[call_failure(transparent, from)]
    Dispatch(DispatchError),
}

/// A read-only check: running it again has no side effects, so callers may resend it after a timeout.
#[dispatch]
pub(crate) async fn review(_ctx: &AppCtx, text: String) -> Result<Review, ReviewError> {
    if let Some(word) = text.split_whitespace().find(|word| BLOCKED.contains(word)) {
        return Err(ReviewError::Blocked {
            word: word.to_owned(),
        });
    }
    Ok(Review {
        words: text.split_whitespace().count(),
        reviewed_by: std::process::id(),
    })
}

#[derive(Deserialize)]
pub(crate) struct ReviewRequest {
    text: String,
}

pub(crate) async fn check(
    ctx: AppCtx,
    Json(request): Json<ReviewRequest>,
) -> Result<Json<Review>, AppErr> {
    Ok(Json(review(&ctx, request.text).await?))
}
```

`src/main.rs`:

```rust
mod review;

use kxed::prelude::*;

#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .routes(|router| {
            router.route("/review", post(review::check));
        })
        .run()
        .await
}
```

`Review::reviewed_by` records the pid of the executing process, to observe which process ran the call.

## Verification

```bash exec
curl --fail -H 'content-type: application/json' -d '{"text":"see you at noon"}' http://127.0.0.1:8080/review; echo
curl --silent -H 'content-type: application/json' -d '{"text":"cheap spam here"}' http://127.0.0.1:8080/review; echo
```

Expected output (`<n>` is the pid of the executing process, which is this process when there is only one):

```text output
{"words":4,"reviewed_by":<n>}
{"error":"text_blocked","message":"text contains spam"}
```

With two processes started as in [Running several processes](10-cluster.md), a review sent to 8080 may run on process B, and `reviewed_by` is then B's pid; the business error of the second request is still the same `text_blocked` across processes. Deployments where a gateway only makes calls and workers do the executing, and the complete code that resends by code, are in the [result-dispatch example](../../../examples/result-dispatch/README.md).

## When to use dispatch

Some computations need a result on the spot but should not occupy the accepting process, for example message moderation, quoting and risk scoring.

| Need | Choice |
|---|---|
| Wait for one function result and know why it failed | Result dispatch |
| Run in the background with query, cancel, retry and persistence | Task ([Background tasks](04-tasks.md)) |
| Notify without waiting for a result | Event ([Event subscriptions](07-events.md)) |
| Modify the state of one entity in only one process | Resident ([Resident](06-resident.md)) |

## Function signature

`#[dispatch]` goes on an `async fn`, and calling the function is one dispatch. The first parameter must be the context `ctx: &AppCtx` (any parameter name; the type path may carry a prefix such as `&kxed::AppCtx`, its last segment must be `AppCtx`, and a type alias is rejected).

`async fn f(ctx: &AppCtx, x: T)` is called as `f(&ctx, x).await`; the generated public function takes `&impl AsRef<AppCtx>` as its first parameter, so `Ws`, `Tcp`, `Udp`, `TaskCtx`, `MapCtx`, `ReduceCtx` and `ResidentCtx` can be passed directly, the other parameters match the declaration, and the function cannot be taken as a fn pointer.

A missing first parameter fails compilation with `#[dispatch] requires the first parameter to be the context; write ctx: &AppCtx`; a first parameter passed by value, a `&mut`, a type alias, or one whose last segment is not `AppCtx` fails with ``#[dispatch] first parameter must be `&AppCtx`, found `<actual type>`; the type path must end in `AppCtx`, a type alias is not accepted``.

The call passes the caller's context and routes through the runtime it belongs to; when that runtime is not running, the call returns 503 `dispatch_unavailable`, and the call deadline is the `dispatch.timeout` of the selected route. Inside the function body the first parameter is the executing process's context, and neither local nor remote execution carries the caller's request identity. At `N=1` the function runs in this process. At `N>1` the framework picks a process with the execution capability, and a process with `tasks.execution.enabled = false` only makes calls and never executes. Business code contains no node identity.

## Errors and classes

The other parameters and the return value are postcard-encoded, so their types must implement `Serialize` and `Deserialize`. The return value must be `Result<T, E>`, where `E` also implements `From<kxed::DispatchError>`; to resend with `CallRetry` below, `E` also implements `kxed::CallFailure` (together with the `Debug`, `Display` and `std::error::Error` it requires). Errors have two sources:

- A business error is the `Err(E)` the function returns itself. The executing process sends it back unchanged, and the caller gets the same enum value.
- A framework error is a routing, transport or timeout failure of type `DispatchError`, converted into `E` through `From<DispatchError>`.

Declare the classes of an error enum per variant with `#[derive(kxed::CallFailure)]` instead of writing `code`, `class` and `may_have_executed` by hand: a business variant marked `#[call_failure(code = "..")]` defaults to `Settled` with `may_have_executed()` true, because the function only returns it after running; add `executed = false` to a variant rejected before any work, and write `class = not_executed` for one that can be resent.

A variant marked `#[call_failure(transparent, from)]` takes the class of the inner `DispatchError` and generates `From<DispatchError>`. `status = 422` declares the status code used when converting into `AppErr`; once any variant writes it, the derive generates a `From<ReviewError> for AppErr` that keeps the classification, so a handler just uses `?`. `message = ".."` generates `Display` and `std::error::Error`, where `{word}` reads a named field and `{0}` a tuple field.

`E = AppErr` also works: an `AppErr` converted from a framework error keeps the status code, code and class, so the 500 of `dispatch_panic` is still `Indeterminate` with `may_have_executed()` true. A business error the function builds with `AppErr::new` has no such record and is classified by status code.

A 4xx is `Settled` with `may_have_executed()` false; a 500 also has `class()` `Settled`, but its `retry_class()` is `Indeterminate` and `may_have_executed()` is true, because a 500 cannot tell a deterministic error from a failure after side effects were committed.

Use an error enum like the one above when callers must treat business errors as executed; with `status` added, its conversion into `AppErr` keeps that classification too.

When `DispatchError` converts to `AppErr` it carries a code, `dispatch_` plus the snake_case variant name, for example `dispatch_no_executor` for `NoExecutor`. `class()` tells whether the call can be resent:

| `DispatchError` | Status | Class |
|---|---|---|
| `Unavailable`, `NoExecutor` | 503, 503 | `NotExecuted`; resend after backing off. `NoExecutor` means no process accepts new work right now, and a resend succeeds once an executing process joins |
| `TooLarge`, `Encode`, `Decode`, `NotRegistered` | 413, 500, 500, 500 | `Settled`; a resend gives the same result |
| `Timeout`, `Interrupted`, `ReplyUndeliverable`, `ReplyUndecodable`, `ReplyEncode`, `Panic`, `Failed` | 504, 502, 502, 502, 500, 500, 500 | `Indeterminate`; the function may have run, so only idempotent calls can be resent |

## Resending

Resending needs no hand-written loop. `CallRetry` decides by class: `NotExecuted` is always resent, `Indeterminate` only when declared idempotent, and `Settled` never; after the n-th failure it waits `backoff × n`. The constructor is a `const fn`, so it can be a constant:

```rust
const REVIEW_RETRY: kxed::CallRetry = kxed::CallRetry::new(3)
    .backoff(std::time::Duration::from_millis(100))
    .idempotent(true);

let reviewed = REVIEW_RETRY.run(|| review(&ctx, text.clone())).await;
```

`run` returns `Result<Retried<T>, Retried<E>>`, where `Retried` carries the `value` and the number of calls made in `attempts`. The complete version is `QUOTE_RETRY` in the [result-dispatch example](../../../examples/result-dispatch/README.md).

## Reference

- [SPEC section 7.8](../../SPEC.md#78-result-dispatch): the Result dispatch contract
- [SPEC's cross-capability calls at a glance](../../SPEC.md#121-跨能力调用一览): every outbound entry point, its error types and the mapping from class to status code
- [result-dispatch example](../../../examples/result-dispatch/README.md): gateway and worker deployed separately
