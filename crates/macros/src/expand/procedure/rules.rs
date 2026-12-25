use super::{Kind, attrs, generics, signature};
use syn::ItemFn;

/// 返回类型的 Ok 一侧按类型末段认出 `Streamed`，与 `Found` 的识别方式一致，类型别名认不出，由 `position.rs` 生成的 const 断言按 `OutputShape::STREAM` 兜底。
fn returns_stream(output: &syn::Type) -> bool {
    generics::ok_type(output).is_some_and(|ok| {
        matches!(ok, syn::Type::Path(path) if path.path.segments.last().is_some_and(|segment| segment.ident == "Streamed"))
    })
}

/// 模板仅含单个非空 `{field}` 占位符，不含多余花括号。
fn single_placeholder(template: &str) -> bool {
    let Some(open) = template.find('{') else {
        return false;
    };
    let Some(close) = template[open..].find('}').map(|at| at + open) else {
        return false;
    };
    let rest = &template[close + 1..];
    close > open + 1 && !rest.contains('{') && !rest.contains('}')
}

/// 属性之间与属性和签名之间的组合规则，违反时在函数名上报编译错误。
pub(super) fn check(
    kind: Kind,
    args: &attrs::Args,
    parts: &signature::Parts<'_>,
    function: &ItemFn,
) -> syn::Result<()> {
    let label = kind.attribute();
    let span = function.sig.ident.span();
    let fail = |message: String| Err(syn::Error::new(span, message));
    if let Some(position) = &args.position {
        if args.public {
            return fail(format!(
                "#[{label}(public)] has no caller to carry to another process; drop public or the execution position"
            ));
        }
        if kind == Kind::Subscription {
            return fail(format!(
                "#[{label}] streams stay in the receiving process; drop the execution position"
            ));
        }
        if kind == Kind::Query && matches!(position, attrs::Position::Task(_)) {
            return fail("#[query] reads and has no side effect to persist; a durable job is a #[mutation(task)]. A query that computes elsewhere takes dispatch".to_owned());
        }
        if returns_stream(parts.output) {
            return fail(format!(
                "#[{label}] returns Streamed<T>, which stays in the receiving process and is pushed to the caller as it is produced; drop dispatch, task and resident, and run the work behind the stream in the body (for a job that must survive a disconnect, return its TaskRef from a #[mutation(task)] instead)"
            ));
        }
        if let attrs::Position::Resident { .. } = position {
            if parts.bound.is_some() || parts.input.is_none() {
                return fail(format!(
                    "#[{label}(resident(..))] takes `ctx: &AppCtx, state: &mut Type, input: Input` and picks the resident by the input field named in key"
                ));
            }
        }
    }
    if args.public
        && (!args.roles.is_empty() || !args.permissions.is_empty() || !args.can.is_empty())
    {
        return fail(format!(
            "#[{label}(public)] allows anonymous callers, so it cannot also require role, permission or can"
        ));
    }
    if args.public && args.internal {
        return fail(format!("#[{label}] cannot be both public and internal"));
    }
    if args.idempotent && kind != Kind::Mutation {
        return fail(format!(
            "#[{label}] is already safe to repeat; idempotent only marks a #[mutation]"
        ));
    }
    if args.delivery.is_some() && kind != Kind::Subscription && !returns_stream(parts.output) {
        return fail(format!(
            "#[{label}(delivery = ..)] describes how stream frames are delivered; it only applies to a #[subscription] or a Streamed<T> return"
        ));
    }
    if args.recent_auth.is_some() && (args.public || args.internal) {
        return fail(format!(
            "#[{label}(recent_auth = ..)] checks a signed-in caller's password confirmation, so it cannot be public or internal"
        ));
    }
    if args.topic.is_some() && kind != Kind::Subscription {
        return fail(format!(
            "#[{label}(topic = ..)] declares where a #[subscription] publishes its events; only a #[subscription] takes it"
        ));
    }
    if args.emits.is_some() && args.topic.is_none() {
        return fail(format!(
            "#[{label}(emits = ..)] names the event type published on a topic; add topic = \"..\""
        ));
    }
    if args.snapshot.is_some() && kind != Kind::Subscription {
        return fail(format!(
            "#[{label}(snapshot = ..)] reads the state a subscriber starts from after its subscription is live; only a #[subscription] takes it"
        ));
    }
    if let Some(topic) = &args.topic {
        if !single_placeholder(&topic.value()) {
            return fail(format!(
                "#[{label}(topic = ..)] takes exactly one {{field}} placeholder, such as \"order.{{id}}\""
            ));
        }
    }
    if args.dry_run && kind == Kind::Subscription {
        return fail(format!(
            "#[{label}(dry_run)] only applies to #[query] and #[mutation]"
        ));
    }
    if let Some(group) = &args.group {
        if group.value().trim().is_empty() {
            return Err(syn::Error::new_spanned(
                group,
                format!("#[{label}(group = ..)] must not be empty"),
            ));
        }
    }
    if let Some(binding) = &args.http {
        super::http::check(
            kind,
            binding,
            args.internal,
            parts.bound.is_some(),
            parts.input.is_some(),
        )?;
    }
    match (parts.bound.is_some(), args.can.is_empty()) {
        (true, true) => fail(format!(
            "#[{label}] binds a record with `Found<..>`, which does no authorization; add can = \"<action>\" so the Policy judges the record"
        )),
        (false, false) => fail(format!(
            "#[{label}(can = ..)] judges a bound record; add a `Found<E>` parameter right after `&AppCtx`"
        )),
        _ => Ok(()),
    }
}
