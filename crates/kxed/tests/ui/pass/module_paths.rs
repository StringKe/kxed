//! 每个公开名字只有一条模块路径；只写 `use kxed::prelude::*` 就能写出 handler、Task、Event、Resident、Socket 与配置；原始 `Ws` 在 `kxed::net`。

#[allow(unused_imports)]
mod paths {
    use kxed::{dispatch, event, handles, main, mutation, on, query, resident, subscription, task};
    use kxed::{App, AppCtx, AppErr, CallFailure, Result};

    mod procedure {
        use kxed::procedure::{
            AppCtxProcedures, AppCtxPublish, HttpMethod, HttpRoute, Id, ListInput, Position,
            Procedure, ProcedureBind, ProcedureDescriptor, ProcedureKind, ProcedureLayers,
            ProcedurePlugin, RpcConfig, Session, Streamed, UploadRef, UploadService, UploadTicket,
            WithId,
        };
    }

    mod app {
        use kxed::app::{AddrFile, AppCtxAccess, PluginSet, Running, Supervised};
    }

    mod config {
        use kxed::config::{
            config_schema_error, ConfigError, ConfigLoader, ConfigReport, ConfigRepository,
            ConfigSection, ConfigSources, DeclaredName, EnvironmentOrigin, ExposeSecret, NameKind,
            Secret, SecretString,
        };
    }

    mod http {
        use kxed::http::extract::{Form, HostCaptures, Json, Path, Query, RawRequestUri};
        use kxed::http::{
            sse, HttpDrainSignal, RequestContext, Router, SiteAuthPolicy, SiteCsrfPolicy,
            SiteLocalePolicy, SitePolicy, SiteSameSite, SiteSecurityPolicy,
            SiteSessionCookieOverride, SiteSessionPolicy, SiteTemplatePolicy, StatusCode,
        };
    }

    mod net {
        use kxed::net::codec::{
            AnyDelimiterCodec, BytesCodec, Decoder, Encoder, LengthDelimitedCodec, LinesCodec,
        };
        use kxed::net::{
            Conn, ConnectionSink, EventCx, FromConn, Msg, Socket, Tcp, TcpService, Topic, Udp,
            UdpService, Uid, Ws, WsExt, WsFrame, WsRoutes,
        };
    }

    mod identity {
        use kxed::identity::{
            Authenticated, Guard, GuardName, GuardNameError, Identity, IdentityError, IdentitySet,
            IdentitySetError,
        };
    }

    mod error {
        use kxed::dispatch::DispatchError;
        use kxed::error::{call_failure_error_of, CallRetry, FailureClass, Reject, Retried};
    }

    mod presence {
        use kxed::presence::{
            AppCtxPresence, AppCtxPush, BroadcastError, PushError, TopicMembers, TopicMembersError,
        };
    }

    mod events {
        use kxed::event::{AppCtxEvent, Emit, EmitError, Event};
    }

    mod residents {
        use kxed::resident::{
            AppCtxResidents, DeactivateReason, DeclaredResident, Handles, OwnershipToken,
            PlacementMetricsSnapshot, PlacementWatch, Resident, ResidentCallError,
            ResidentCallFuture, ResidentCtx, ResidentError, ResidentId, ResidentIdError,
            ResidentMetricsSnapshot, ResidentNotifyFuture, ResidentRef, ResidentService,
        };
    }

    mod tasks {
        use kxed::task::storage;
        use kxed::task::{AfterTrigger, AtTrigger, InstanceTrigger, TriggerError};
        use kxed::task::{
            AppCtxTasks, CancellationToken, ChildKey, ChildOutcomeOf, MapChildOutcome, MapCtx,
            MapEmitError, MapReduceTask, MapReport, MapTask, NormalTask, ReduceCtx, TaskCtx,
            TaskMode, TaskOrigin, TaskSpec,
        };
        use kxed::task::{
            CancelOutcome, DeadLetter, DeadLetterCursor, DeadLetterPage, DeadLetterQuery,
            ParseTaskIdError, ResultReadError, Submit, TaskBacklog, TaskControlError, TaskFailure,
            TaskHandle, TaskId, TaskKeyError, TaskLookupError, TaskOutcome, TaskOutputError,
            TaskResult, TaskService, TaskStatus, TaskStatusError, TaskSubmitError,
        };
        use kxed::task::{
            CronCancelOutcome, CronControlError, CronHandle, CronLookupError, CronMisfire,
            CronOccurrence, CronOccurrenceCursor, CronOccurrenceId, CronOverlap, CronReadError,
            CronSchedule, CronScheduleError, CronScheduleId, CronScheduleInfo, IntoCronSchedule,
            ParseCronOccurrenceIdError, ParseCronScheduleIdError,
        };
        use kxed::task::{
            IdempotencyKey, RetryPolicy, TaskAffinity, TaskOptionsError, TaskPriority,
        };
    }

    mod rest {
        use kxed::bytes::{Bytes, BytesMut};
        use kxed::http::{HttpListenerBindPolicy, HttpListenerService};
        use kxed::limits::{
            DEFAULT_TASK_QUEUE, MAX_CONCURRENT_TOPIC_MEMBER_QUERIES, MAX_CRON_NAME_BYTES,
            MAX_RESIDENT_ID_BYTES, MAX_TASK_INPUT_BYTES, MAX_TOPIC_MEMBERS,
        };
        use kxed::logging::{LogDropCounter, LogFormat, LogGuard, Logging, LoggingError};
        use kxed::plugin::{
            AppState, BackgroundBatchGuard, BackgroundDrain, BatchLoop, BatchLoopControl,
            BatchLoopCtx, BatchLoopOptions, BatchLoopSchedule, ExtraHttpListeners,
            HttpListenerBindPolicy as PluginHttpListenerBindPolicy, IntoBatchLoopControl, Plugin,
        };
        use kxed::{audit, auth, plugins, tokio};
    }
}

use kxed::net::{Ws, WsFrame};
use kxed::prelude::*;

#[derive(Deserialize, ConfigSection)]
struct GreetingConfig {
    #[config(default = 1)]
    repeat: usize,
}

#[event]
struct Greeted {
    name: String,
}

#[on(Greeted)]
async fn count_greeting(ctx: &AppCtx, _event: Greeted) {
    let _ = ctx.state::<u64>();
}

#[derive(Serialize, Deserialize)]
struct Greeting {
    name: String,
}

#[task]
impl NormalTask for Greeting {
    async fn run(self, ctx: &TaskCtx) -> Result<String, AppErr> {
        let repeat = ctx.config::<GreetingConfig>()?.repeat;
        let _ = ctx.delivery_key();
        Ok(format!("hello {}", self.name).repeat(repeat))
    }
}

struct Tally {
    total: u64,
}

#[derive(Serialize, Deserialize)]
struct Add(u64);

#[resident]
impl Resident for Tally {
    async fn activate(_ctx: &ResidentCtx) -> Result<Self, AppErr> {
        Ok(Tally { total: 0 })
    }
}

#[handles]
impl Handles<Add> for Tally {
    type Reply = u64;

    async fn handle(&mut self, call: Add, _ctx: &ResidentCtx) -> Result<u64, AppErr> {
        self.total += call.0;
        Ok(self.total)
    }
}

async fn greet(ctx: AppCtx, Path(name): Path<String>) -> Result<Json<String>, AppErr> {
    ctx.emit(Greeted { name: name.clone() }).await?;
    let count = ctx.resident::<Tally>(name.as_str()).call(Add(1)).await?;
    let text = ctx.submit(Greeting { name }).await?.output().await?;
    Ok(Json(format!("{text} #{count}")))
}

async fn echo(mut ws: Ws) -> Result<(), AppErr> {
    while let Some(frame) = ws.recv().await? {
        if let WsFrame::Text(text) = frame {
            ws.send(Greeted {
                name: text.as_str().to_owned(),
            })?;
        }
    }
    Ok(())
}

fn app() -> App {
    App::new()
        .routes(|router| {
            router.route("/greet/{name}", get(greet));
        })
        .ws("/ws", echo)
        .cron(
            "0 0 * * * *",
            Greeting {
                name: "cron".to_owned(),
            },
        )
}

#[test]
fn the_prelude_covers_everyday_declarations() {
    let _ = app;
    let _ = count_greeting;
}
