use kxed_livecell::{EventCtx, LiveError, LiveResult, MountCtx, Procedures, QueryCtx};
use kxed_runtime::procedure::Procedure;
use serde::de::DeserializeOwned;
use std::future::Future;

/// 组件里类型化地调用 procedure：`ctx.call(rename_note, input).await?`。身份取本页 viewer，流水线与 `/_rpc` 相同。
/// 失败是 `LiveError`，校验失败的字段错误在 `fields()` 里；流式 procedure 不能这样调用。
pub trait LiveProcedures {
    fn call<P>(
        &self,
        procedure: P,
        input: P::Input,
    ) -> impl Future<Output = LiveResult<P::Output>> + Send
    where
        P: Procedure + Into<&'static str>,
        P::Output: DeserializeOwned;
}

fn call<P>(
    procedures: LiveResult<Procedures<'_>>,
    procedure: P,
    input: P::Input,
) -> impl Future<Output = LiveResult<P::Output>> + Send + '_
where
    P: Procedure + Into<&'static str>,
    P::Output: DeserializeOwned,
{
    let encoded = serde_json::to_value(input);
    async move {
        let procedures = procedures?;
        let name: &'static str = procedure.into();
        let input = encoded.map_err(|error| {
            LiveError::internal(format!(
                "procedure `{name}` input does not serialize: {error}"
            ))
        })?;
        let output = procedures.call(name, input).await?;
        serde_json::from_value(output).map_err(|error| {
            LiveError::internal(format!(
                "procedure `{name}` output does not decode: {error}"
            ))
        })
    }
}

macro_rules! live_procedures {
    ($($ctx:ident),*) => {$(
        impl LiveProcedures for $ctx<'_> {
            fn call<P>(&self, procedure: P, input: P::Input) -> impl Future<Output = LiveResult<P::Output>> + Send
            where
                P: Procedure + Into<&'static str>,
                P::Output: DeserializeOwned,
            {
                call(self.procedures(), procedure, input)
            }
        }
    )*};
}

live_procedures!(MountCtx, EventCtx, QueryCtx);
