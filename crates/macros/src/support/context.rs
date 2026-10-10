use quote::ToTokens;
use syn::Type;

/// 标准库与 kxed 自己的类型名不会是上下文的别名，报错不提别名，免得把排查方向带偏。
const NOT_ALIASES: &[&str] = &[
    "bool",
    "char",
    "str",
    "String",
    "Vec",
    "Box",
    "Option",
    "Result",
    "u8",
    "u16",
    "u32",
    "u64",
    "u128",
    "usize",
    "i8",
    "i16",
    "i32",
    "i64",
    "i128",
    "isize",
    "f32",
    "f64",
    "Ws",
    "Tcp",
    "Udp",
    "AppCtx",
    "TaskCtx",
    "MapCtx",
    "ReduceCtx",
    "ResidentCtx",
];

/// 宏只看语法，认不出 `type Ctx = AppCtx`；按参数的写法给出最可能的错误。
pub(crate) enum ContextMistake {
    /// 类型名是上下文之一，带上写出的类型名；共享引用的正确写法由调用方先放行，到这里是按值或 `&mut`。
    NamesContext(String),
    /// 单段类型名的共享引用，又不是常见类型或 `known` 里的名字：多半是别名。
    Alias,
    Other,
}

/// `names` 是允许的上下文类型名，`known` 是同一签名里其他已知不是别名的类型名（例如事件类型）。
pub(crate) fn context_mistake(ty: &Type, names: &[&str], known: &[&str]) -> ContextMistake {
    let (shared, inner) = match ty {
        Type::Reference(reference) => (reference.mutability.is_none(), &*reference.elem),
        other => (false, other),
    };
    let Type::Path(path) = inner else {
        return ContextMistake::Other;
    };
    let segments = &path.path.segments;
    let Some(last) = segments.last() else {
        return ContextMistake::Other;
    };
    if path.qself.is_some() || !last.arguments.is_none() {
        return ContextMistake::Other;
    }
    let name = last.ident.to_string();
    if names.contains(&name.as_str()) {
        return ContextMistake::NamesContext(name);
    }
    let common = NOT_ALIASES.contains(&name.as_str()) || known.contains(&name.as_str());
    if shared && segments.len() == 1 && !common {
        return ContextMistake::Alias;
    }
    ContextMistake::Other
}

/// 报错里引用用户写出的类型：去掉 token 之间的空格，`& mut kxed :: AppCtx` 显示为 `&mut kxed::AppCtx`。
pub(crate) fn rendered(tokens: &impl ToTokens) -> String {
    tokens
        .to_token_stream()
        .to_string()
        .replace(" :: ", "::")
        .replace("& mut ", "&mut ")
        .replace("& ", "&")
        .replace(" <", "<")
        .replace("< ", "<")
        .replace(" >", ">")
}
