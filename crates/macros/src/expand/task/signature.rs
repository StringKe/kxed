use syn::ext::IdentExt;
use syn::{
    GenericArgument, Ident, ImplItem, ImplItemFn, ItemImpl, PathArguments, ReturnType, Type,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Normal,
    Map,
    MapReduce,
}

impl Mode {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Map => "map",
            Self::MapReduce => "map_reduce",
        }
    }
}

/// 从 impl 块读出的 Task 形状；`output` 为 `None` 表示 map 模式固定的 `MapReport`，`error` 为 `None` 表示返回类型是单参数别名，错误类型从 `result` 取。
pub(super) struct TaskImpl {
    pub(super) self_ty: Type,
    pub(super) ident: Ident,
    pub(super) mode: Mode,
    pub(super) output: Option<Type>,
    pub(super) error: Option<Type>,
    pub(super) result: Type,
    pub(super) child: Option<Type>,
    /// NormalTask 的 impl 块写了 `failed`：稳定版探测不到默认方法是否被覆盖，只能在这里看。
    pub(super) failed_hook: bool,
}

const USAGE: &str = "#[task] goes on `impl NormalTask for T`, `impl MapTask for T` or `impl MapReduceTask for T`; derive Serialize and Deserialize on the struct itself";

pub(super) fn inspect(input: &ItemImpl) -> syn::Result<TaskImpl> {
    if !input.generics.params.is_empty() || input.generics.where_clause.is_some() {
        return Err(syn::Error::new_spanned(
            &input.generics,
            "#[task] requires a non-generic impl block; move the type parameter into a concrete field type",
        ));
    }
    let Some((path, _)) = &input.trait_ else {
        return Err(syn::Error::new_spanned(input, USAGE));
    };
    let mode = match path
        .segments
        .last()
        .map(|segment| segment.ident.to_string())
    {
        Some(name) if name == "NormalTask" => Mode::Normal,
        Some(name) if name == "MapTask" => Mode::Map,
        Some(name) if name == "MapReduceTask" => Mode::MapReduce,
        _ => return Err(syn::Error::new_spanned(path, USAGE)),
    };
    let ident = type_ident(&input.self_ty)?;
    let child = input.items.iter().find_map(|item| match item {
        ImplItem::Type(alias) if alias.ident == "Child" => Some(alias.ty.clone()),
        _ => None,
    });
    let finishing = match mode {
        Mode::Normal => "run",
        Mode::Map => "map",
        Mode::MapReduce => "reduce",
    };
    let (output, error, result) = result_types(method(input, finishing)?)?;
    if mode == Mode::MapReduce {
        method(input, "map")?;
    }
    if mode != Mode::Normal && child.is_none() {
        return Err(syn::Error::new_spanned(
            input,
            format!(
                "#[task] {} needs `type Child = MyChild;` in the impl block",
                mode.name()
            ),
        ));
    }
    let failed_hook = mode == Mode::Normal
        && input
            .items
            .iter()
            .any(|item| matches!(item, ImplItem::Fn(function) if function.sig.ident == "failed"));
    Ok(TaskImpl {
        self_ty: (*input.self_ty).clone(),
        ident,
        mode,
        output: (mode != Mode::Map).then_some(output),
        error,
        result,
        child,
        failed_hook,
    })
}

fn type_ident(self_ty: &Type) -> syn::Result<Ident> {
    match self_ty {
        Type::Path(path) if path.qself.is_none() => match path.path.segments.last() {
            Some(segment) if segment.arguments.is_none() => Ok(segment.ident.unraw()),
            _ => Err(syn::Error::new_spanned(
                self_ty,
                "#[task] requires a plain type name without generic arguments",
            )),
        },
        _ => Err(syn::Error::new_spanned(
            self_ty,
            "#[task] requires a plain type name",
        )),
    }
}

fn method<'a>(input: &'a ItemImpl, name: &str) -> syn::Result<&'a ImplItemFn> {
    let found = input.items.iter().find_map(|item| match item {
        ImplItem::Fn(function) if function.sig.ident == name => Some(function),
        _ => None,
    });
    let Some(function) = found else {
        return Err(syn::Error::new_spanned(
            input,
            format!("#[task] needs `async fn {name}` in the impl block"),
        ));
    };
    if function.sig.asyncness.is_none() {
        return Err(syn::Error::new_spanned(
            &function.sig,
            format!(
                "#[task] reads output and error from `async fn {name}`; write it as `async fn`"
            ),
        ));
    }
    Ok(function)
}

/// `Result<O, E>` 取两参；`Result<O>` 是应用自己的别名，错误类型留给展开处按别名解析。
fn result_types(function: &ImplItemFn) -> syn::Result<(Type, Option<Type>, Type)> {
    let hint = || {
        syn::Error::new_spanned(
            &function.sig.output,
            format!(
                "#[task] reads output and error from the return type of `{}`; write `-> Result<Output, Error>`",
                function.sig.ident
            ),
        )
    };
    let ReturnType::Type(_, ty) = &function.sig.output else {
        return Err(hint());
    };
    let Type::Path(path) = &**ty else {
        return Err(hint());
    };
    let segment = path.path.segments.last().ok_or_else(hint)?;
    let PathArguments::AngleBracketed(arguments) = &segment.arguments else {
        return Err(hint());
    };
    if segment.ident != "Result" {
        return Err(hint());
    }
    let mut types = arguments.args.iter().map(|argument| match argument {
        GenericArgument::Type(Type::Path(path)) if path.qself.is_none() && path.path.segments.first().is_some_and(|segment| segment.ident == "Self") => Err(syn::Error::new_spanned(
            path,
            "#[task] takes Output and Error from this signature; write the concrete types, for example `Result<u32, AppErr>`",
        )),
        GenericArgument::Type(ty) => Ok(ty.clone()),
        _ => Err(hint()),
    });
    match (types.next(), types.next(), types.next()) {
        (Some(output), None, None) => Ok((output?, None, (**ty).clone())),
        (Some(output), Some(error), None) => Ok((output?, Some(error?), (**ty).clone())),
        _ => Err(hint()),
    }
}
