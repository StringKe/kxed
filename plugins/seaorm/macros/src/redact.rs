use crate::column;
use proc_macro2::Span;
use syn::{Attribute, Fields, Ident, ItemStruct, LitStr, Meta, Type};

/// 历史里只记列名的列：`columns` 是写了 `#[audit(redact)]` 的 `Column` 变体，`marked` 是其中第一个字段，没写 `history` 时报在它上面；
/// `fields` 是全部列的变体与字段类型，由生成的 `Audited::encrypted` 按真实类型判断加密列。
pub(crate) struct Redacted {
    pub(crate) columns: Vec<Ident>,
    pub(crate) marked: Option<Span>,
    pub(crate) fields: Vec<(Ident, Type)>,
}

/// 取走字段上的 `#[audit(redact)]`（留着它 `DeriveEntityModel` 会报未知属性）。
/// 加密列不在这里按类型名认：经类型别名声明时字段上看不到 `Encrypted`，所以交给类型检查。
pub(crate) fn take(model: &mut ItemStruct) -> syn::Result<Redacted> {
    let mut redacted = Redacted {
        columns: Vec::new(),
        marked: None,
        fields: Vec::new(),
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
        let variant = column::variant(&LitStr::new(&ident.to_string(), ident.span()));
        if marked {
            redacted.marked.get_or_insert(ident.span());
            redacted.columns.push(variant.clone());
        }
        if !ignored(&field.attrs) {
            redacted.fields.push((variant, field.ty.clone()));
        }
    }
    Ok(redacted)
}

/// `#[sea_orm(ignore)]` 的字段没有 `Column` 变体。
fn ignored(attrs: &[Attribute]) -> bool {
    attrs
        .iter()
        .filter(|attr| attr.path().is_ident("sea_orm"))
        .any(|attr| {
            let mut ignore = false;
            let _ = attr.parse_nested_meta(|meta| {
                ignore |= meta.path.is_ident("ignore");
                if meta.input.peek(syn::Token![=]) {
                    meta.value()?.parse::<syn::Expr>()?;
                }
                Ok(())
            });
            ignore
        })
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
