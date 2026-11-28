use proc_macro2::TokenStream as Tokens;
use quote::quote;
use syn::{GenericArgument, PathArguments, Type};

/// utoipa 6 的泛型类型（`Collection<Order>`）在 schema 里引用类型参数，却不把类型参数登记进 components；
/// 这里按签名语法收集出现在尖括号里的命名类型，交给 `kxed-runtime` 的 `procedure::with_generics` 补登记。类型别名里的参数看不见，规范化时以「referenced but not defined」失败，不会静默缺类型。
pub(super) fn arguments(ty: &Type) -> Vec<Tokens> {
    let mut found = Vec::new();
    walk_arguments(ty, &mut found);
    let mut seen = std::collections::BTreeSet::new();
    found.retain(|tokens| seen.insert(tokens.to_string()));
    found
}

/// 根类型是不带泛型参数的命名类型时返回它（`Streamed<T>` 取 `T`），生成器据此给根起名，客户端能按类型名导入；
/// 泛型实例在 utoipa 里只有基名，各实例会撞名，保持内联。
pub(super) fn named_root(ty: &Type) -> Option<&Type> {
    let Type::Path(path) = ty else {
        return None;
    };
    let segment = path.path.segments.last()?;
    if path.qself.is_some() || is_container_or_scalar(&segment.ident.to_string()) {
        return None;
    }
    match &segment.arguments {
        PathArguments::None => Some(ty),
        PathArguments::AngleBracketed(_) if segment.ident == "Streamed" => {
            ok_type(ty).and_then(named_root)
        }
        _ => None,
    }
}

/// `Result<O, AppErr>` 里只取 `O`，`AppErr` 不实现 `ToSchema`。
pub(super) fn ok_type(output: &Type) -> Option<&Type> {
    let Type::Path(path) = output else {
        return None;
    };
    let segment = path.path.segments.last()?;
    let PathArguments::AngleBracketed(arguments) = &segment.arguments else {
        return None;
    };
    arguments.args.iter().find_map(|argument| match argument {
        GenericArgument::Type(ty) => Some(ty),
        _ => None,
    })
}

fn walk_arguments(ty: &Type, found: &mut Vec<Tokens>) {
    let inner = match ty {
        Type::Path(path) if path.qself.is_none() => path,
        Type::Reference(reference) => return walk_arguments(&reference.elem, found),
        Type::Array(array) => return visit(&array.elem, found),
        Type::Slice(slice) => return visit(&slice.elem, found),
        Type::Tuple(tuple) => {
            for element in &tuple.elems {
                visit(element, found);
            }
            return;
        }
        _ => return,
    };
    for segment in &inner.path.segments {
        if let PathArguments::AngleBracketed(arguments) = &segment.arguments {
            for argument in &arguments.args {
                if let GenericArgument::Type(argument) = argument {
                    visit(argument, found);
                }
            }
        }
    }
}

/// 容器与标量本身不进 components，只看它们的参数。
fn visit(ty: &Type, found: &mut Vec<Tokens>) {
    if let Type::Path(path) = ty {
        let named = path.qself.is_none()
            && path
                .path
                .segments
                .last()
                .is_some_and(|segment| !is_container_or_scalar(&segment.ident.to_string()));
        if named {
            found.push(quote!(#ty));
        }
    }
    walk_arguments(ty, found);
}

fn is_container_or_scalar(ident: &str) -> bool {
    matches!(
        ident,
        "Option"
            | "Vec"
            | "VecDeque"
            | "LinkedList"
            | "Box"
            | "Arc"
            | "Rc"
            | "Cow"
            | "HashMap"
            | "BTreeMap"
            | "HashSet"
            | "BTreeSet"
            | "String"
            | "str"
            | "bool"
            | "char"
            | "u8"
            | "u16"
            | "u32"
            | "u64"
            | "u128"
            | "usize"
            | "i8"
            | "i16"
            | "i32"
            | "i64"
            | "i128"
            | "isize"
            | "f32"
            | "f64"
            | "Value"
    )
}
