//! 执行位置的展开：复用 `#[dispatch]`、`#[task]` 与 `#[handles]`，所以 `./app task`、死信与改名规则只有一套。
//! 接收进程在 `invoke` 里做完入口检查与记录预检后发送，执行进程经 `admit_delegated` 重跑授权再进函数体。

use super::attrs::Position;
use super::signature::Parts;
use super::Kind;
use crate::support::facade_path;
use proc_macro2::{Span, TokenStream as Tokens};
use quote::{quote, quote_spanned};
use syn::spanned::Spanned;

pub(super) struct Placed {
    pub(super) items: Tokens,
    pub(super) invoke: Tokens,
    pub(super) output: Tokens,
    pub(super) wrapped: bool,
}

pub(super) fn expand(
    position: Option<&Position>,
    kind: Kind,
    name: &str,
    parts: &Parts<'_>,
) -> syn::Result<Placed> {
    let Some(position) = position else {
        return Ok(Placed {
            items: Tokens::new(),
            invoke: quote!(::std::boxed::Box::pin(__kxed_run(
                __kxed_ctx, input, checks
            ))),
            output: quote!(__KxedBody),
            wrapped: false,
        });
    };
    let facade = facade_path().map_err(|_| {
        syn::Error::new(
            Span::call_site(),
            "execution positions (dispatch, task, resident) need the kxed facade in [dependencies]",
        )
    })?;
    let fp = &facade.private;
    let serde = facade.serde();
    let wire = format!("procedure.{name}");
    let precheck = precheck(parts);
    let mut placed = match position {
        Position::Dispatch => {
            let send = match kind {
                Kind::Query => quote! {
                    __p::retry_idempotent(input, |input| __kxed_dispatched(__kxed_ctx, input, delegated.clone())).await
                },
                _ => quote!(__kxed_dispatched(__kxed_ctx, input, delegated).await),
            };
            Placed {
                items: quote! {
                    #[#fp::dispatch(name = #wire)]
                    async fn __kxed_dispatched(
                        ctx: &#fp::AppCtx,
                        input: __KxedInput,
                        delegated: __p::DelegatedCaller,
                    ) -> ::core::result::Result<__KxedBody, #fp::AppErr> {
                        let scope = __p::admit_delegated(ctx, &__KXED_DESCRIPTOR, delegated).await?;
                        scope.run(__kxed_run(&scope.scope, input, scope.checks)).await
                    }
                },
                invoke: quote! {
                    ::std::boxed::Box::pin(async move {
                        #precheck
                        let delegated = __p::delegate(__kxed_ctx)?;
                        #send
                    })
                },
                output: quote!(__KxedBody),
                wrapped: false,
            }
        }
        Position::Task(arguments) => {
            let arguments = match arguments.is_empty() {
                true => Tokens::new(),
                false => quote!(, #arguments),
            };
            Placed {
                items: quote! {
                    #[derive(#fp::__serde::Serialize, #fp::__serde::Deserialize)]
                    #[serde(crate = #serde)]
                    struct __KxedTask {
                        input: __KxedInput,
                        delegated: __p::DelegatedCaller,
                    }

                    #[#fp::task(name = #wire, __fields_in = input #arguments)]
                    impl #fp::NormalTask for __KxedTask {
                        async fn run(self, ctx: &#fp::TaskCtx) -> ::core::result::Result<__KxedBody, #fp::AppErr> {
                            let ctx: &#fp::AppCtx = ::core::convert::AsRef::as_ref(ctx);
                            let scope = __p::admit_delegated(ctx, &__KXED_DESCRIPTOR, self.delegated).await?;
                            scope.run(__kxed_run(&scope.scope, self.input, scope.checks)).await
                        }
                    }

                    #fp::inventory::submit! {
                        #fp::ProcedureTask {
                            procedure: #name,
                            status: #fp::procedure_task_status::<__KxedTask>,
                            cancel: #fp::procedure_task_cancel::<__KxedTask>,
                        }
                    }
                },
                invoke: quote! {
                    ::std::boxed::Box::pin(async move {
                        #precheck
                        let signer = __p::TaskRef::<__KxedBody>::signer(__kxed_ctx)?;
                        let delegated = __p::delegate(__kxed_ctx)?;
                        let key = __p::idempotency_key(__kxed_ctx)?;
                        let id = #fp::submit_procedure_task(__kxed_ctx, __KxedTask { input, delegated }, key).await?;
                        __p::TaskRef::sign(&signer, __kxed_ctx, &id, #name)
                    })
                },
                output: quote!(__p::TaskRef<__KxedBody>),
                wrapped: true,
            }
        }
        Position::Resident { ty, key } => Placed {
            items: quote! {
                #[derive(#fp::__serde::Serialize, #fp::__serde::Deserialize)]
                #[serde(crate = #serde)]
                struct __KxedResidentCall {
                    input: __KxedInput,
                    delegated: __p::DelegatedCaller,
                }

                #[#fp::handles(name = #wire)]
                impl #fp::Handles<__KxedResidentCall> for #ty {
                    type Reply = __KxedBody;

                    async fn handle(
                        &mut self,
                        call: __KxedResidentCall,
                        ctx: &#fp::ResidentCtx,
                    ) -> ::core::result::Result<__KxedBody, <#ty as #fp::Resident>::Error> {
                        let ctx: &#fp::AppCtx = ::core::convert::AsRef::as_ref(ctx);
                        let scope = __p::admit_delegated(ctx, &__KXED_DESCRIPTOR, call.delegated).await?;
                        scope.run(__kxed_run(&scope.scope, self, call.input, scope.checks)).await.map_err(<<#ty as #fp::Resident>::Error as ::core::convert::From<#fp::AppErr>>::from)
                    }
                }
            },
            invoke: quote! {
                ::std::boxed::Box::pin(async move {
                    #precheck
                    let delegated = __p::delegate(__kxed_ctx)?;
                    let id = #fp::procedure_resident_id(__kxed_ctx, &input.#key)?;
                    #fp::procedure_resident_call::<#ty, __KxedResidentCall>(
                        __kxed_ctx,
                        id,
                        __KxedResidentCall { input, delegated },
                    )
                    .await
                })
            },
            output: quote!(__KxedBody),
            wrapped: false,
        },
    };
    let items = &placed.items;
    let output_guard = quote_spanned! {parts.output.span()=>
        #[allow(dead_code)]
        struct __KxedPositionedMustNotStream<T: __p::PositionedOutput>(T);
        #[allow(dead_code)]
        struct __KxedPositionedGuard(__KxedPositionedMustNotStream<__KxedBody>);
    };
    placed.items = quote! {
        #output_guard
        #items
    };
    Ok(placed)
}

/// 接收进程先取一次记录并判 `can`，拒绝同步返回，不占用执行节点与 worker。
fn precheck(parts: &Parts<'_>) -> Tokens {
    match (&parts.bound, &parts.input) {
        (Some((_, bound)), None) => quote! {
            __p::precheck_bound::<#bound>(__kxed_ctx, &input.0, __KXED_CAN, checks).await?;
        },
        (Some((_, bound)), Some(_)) => quote! {
            __p::precheck_bound::<#bound>(__kxed_ctx, &input.id, __KXED_CAN, checks).await?;
        },
        _ => quote!(let _ = checks;),
    }
}
