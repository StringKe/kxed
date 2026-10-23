use crate::column;
use proc_macro2::Span;
use syn::{
    Attribute, Fields, GenericArgument, Ident, ItemStruct, LitStr, Meta, PathArguments, Type,
};

/// 历史里只记列名的列：`columns` 是 `Column` 变体名，`marked` 是第一个写了 `#[audit(redact)]` 的字段，没写 `history` 时报在它上面。
pub(crate) struct Redacted {
    pub(crate) columns: Vec<Ident>,
    pub(crate) marked: Option<Span>,
}

/// 取走字段上的 `#[audit(redact)]`（留着它 `DeriveEntityModel` 会报未知属性），连同 `Encrypted` 字段一起返回。
/// 历史里存的密文只有写入时的 key 解得开，`db rekey` 之后删掉旧 key 就永久读不出，所以加密列不记值。
pub(crate) fn take(model: &mut ItemStruct) -> syn::Result<Redacted> {
    let mut redacted = Redacted {
        columns: Vec::new(),
        marked: None,
    };
    let Fields::Named(fields) = &mut model.fields else {
        return Ok(redacted);
    };
    for field in &mut fields.named {
        let mut marked = false;
        let mut kept = Vec::with_capacity(field.attrs.len());
        for attr in field.attrs.drain(..) {
            if is_audit(&attr) {
                redact_argument(&attr)?;
                marked = true;
            } else {
                kept.push(attr);
            }
        }
        field.attrs = kept;
        let Some(ident) = &field.ident else {
            continue;
        };
        if marked {
            redacted.marked.get_or_insert(ident.span());
        }
        if marked || encrypted(&field.ty) {
            let name = LitStr::new(&ident.to_string(), ident.span());
            redacted.columns.push(column::variant(&name));
        }
    }
    Ok(redacted)
}

/// `Encrypted<T>` 或 `Option<Encrypted<T>>`，按类型名的最后一段判断。
fn encrypted(ty: &Type) -> bool {
    let Some(last) = last_segment(ty) else {
        return false;
    };
    if last.ident == "Encrypted" {
        return true;
    }
    let PathArguments::AngleBracketed(arguments) = &last.arguments else {
        return false;
    };
    last.ident == "Option"
        && arguments.args.iter().any(|argument| {
            matches!(argument, GenericArgument::Type(inner)
                if last_segment(inner).is_some_and(|segment| segment.ident == "Encrypted"))
        })
}

fn last_segment(ty: &Type) -> Option<&syn::PathSegment> {
    match ty {
        Type::Path(path) => path.path.segments.last(),
        _ => None,
    }
}

fn is_audit(attr: &Attribute) -> bool {
    attr.path()
        .segments
        .last()
        .is_some_and(|segment| segment.ident == "audit")
}

fn redact_argument(attr: &Attribute) -> syn::Result<()> {
    let error = || syn::Error::new_spanned(attr, "a field takes only #[audit(redact)]");
    let Meta::List(list) = &attr.meta else {
        return Err(error());
    };
    let path: syn::Path = list.parse_args().map_err(|_| error())?;
    if path.is_ident("redact") {
        Ok(())
    } else {
        Err(error())
    }
}
