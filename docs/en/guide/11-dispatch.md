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

#[kxed::main]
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
| Modify the state of one entity in only one process | Resident ([Resident](06-residents.md)) |

## Function signature

`#[dispatch]` goes on an `async fn` whose first parameter is `ctx: &AppCtx`, and it is called as `review(&ctx, text).await`. Any context that carries an `AppCtx` can be passed as the first argument; the contexts that qualify are in [SPEC's context table](../../SPEC.md#51-http). A wrong first parameter fails compilation with an error that states the fix, and the full rules are in [SPEC section 7.8](../../SPEC.md#78-result-dispatch).

The caller's context only selects the route; the `ctx` inside the function body is the executing process's context and does not carry the caller's request identity: `ctx.identity()` is always `None`, and [`require_role` and `require_permission`](13-auth.md#roles-and-permissions) always return 401, so authorize in the caller's handler and pass the user id you need as a parameter. At `N=1` the function runs in this process; at `N>1` the framework picks a process with the execution capability, and a process with `tasks.execution.enabled = false` only makes calls. Business code contains no node identity.

After a function is renamed, processes still running the old version cannot find it; when renaming, write `#[dispatch(name = "old_function_name")]`, with the rules in [SPEC's cross-process names and renames](../../SPEC.md#712-跨进程名字与改名).

## Errors and classes

Every parameter except the first and the return value must implement `Serialize` and `Deserialize`; the encoding rules are in [SPEC's payload encoding and compatibility](../../SPEC.md#710-载荷编码与兼容). The return value is `Result<T, E>`, where `E` implements `From<DispatchError>`; a single-parameter alias such as `Result<T>` also compiles. A local call and a cross-process call follow the same encoding and limits and end the same way, see [SPEC section 7.8](../../SPEC.md#78-result-dispatch); to resend with `CallRetry` below, `E` also implements `kxed::CallFailure`. Errors have two sources:

- A business error is the `Err(E)` the function returns itself. The executing process sends it back unchanged, and the caller gets the same enum value.
- A framework error is a routing, transport or timeout failure of type `DispatchError`, converted into `E` through `From<DispatchError>`.

Declare the classes of an error enum per variant with `#[derive(kxed::CallFailure)]` instead of writing `code`, `class` and `may_have_executed` by hand: a business variant marked `#[call_failure(code = "..")]` defaults to `Settled` with `may_have_executed()` true, because the function only returns it after running; add `executed = false` to a variant rejected before any work, and write `class = not_executed` for one that can be resent.

A variant marked `#[call_failure(transparent, from)]` takes the class of the inner `DispatchError` and generates `From<DispatchError>`. `status = 422` declares the status code used when converting into `AppErr`; once any variant writes it, the derive generates a `From<ReviewError> for AppErr` that keeps the classification, so a handler just uses `?`. `message = ".."` generates `Display` and `std::error::Error`, where `{word}` reads a named field and `{0}` a tuple field.

`E = AppErr` also works: an `AppErr` converted from a framework error keeps the status code, code and class. An error the function builds itself with `AppErr::new` records no class, which is derived from the status code: 503 is `NotExecuted`, any other 5xx is `Indeterminate`, and 4xx is `Settled`. Use an error enum like the one above when callers must treat business errors as executed.

When `DispatchError` converts to `AppErr` it carries a code, for example 503 `dispatch_no_executor` for `NoExecutor`. The three common groups:

- `Unavailable` and `NoExecutor` are `NotExecuted`: the function did not run, so resend after backing off. Calling a `#[dispatch]` function in the command process of an operations command always gives `NoExecutor`, see [what each capability does in the command process](09-commands.md#what-each-capability-does-in-the-command-process).
- `TooLarge`, `Encode` and the like are `Settled`: a resend gives the same result, so change the arguments or types.
- `Timeout`, `Panic` and the like are `Indeterminate`: the function may have run, so only idempotent calls can be resent.

The status code, code and class of every variant are in the `DispatchError` table of [SPEC section 5.1](../../SPEC.md#51-http).

## Resending

Resending needs no hand-written loop. `CallRetry` decides by class: `NotExecuted` is always resent, `Indeterminate` only when `.idempotent()` is written, and `Settled` never; after the n-th failure it waits `backoff × n`. The constructor is a `const fn`, so it can be a constant:

```rust
const REVIEW_RETRY: kxed::error::CallRetry = kxed::error::CallRetry::new(3)
    .backoff(std::time::Duration::from_millis(100))
    .idempotent();

let reviewed = REVIEW_RETRY.run(|| review(&ctx, text.clone())).await;
```

`run` returns `Result<T, E>`: the value on success and the last error on failure, with the error type of the called function, so a handler writes `REVIEW_RETRY.run(..).await?` directly. To know how many calls were made use `run_counted`, which returns `Result<Retried<T>, Retried<E>>`, where `Retried` carries `value` and `attempts`. The complete version is `QUOTE_RETRY` in the [result-dispatch example](../../../examples/result-dispatch/README.md).

## Reference

- [SPEC section 7.8](../../SPEC.md#78-result-dispatch): the Result dispatch contract
- [SPEC's cross-capability calls at a glance](../../SPEC.md#121-跨能力调用一览): every outbound entry point, its error types and the mapping from class to status code
- [result-dispatch example](../../../examples/result-dispatch/README.md): gateway and worker deployed separately
