use crate::column;
use syn::{Attribute, Fields, Ident, ItemStruct, LitStr, Meta};

/// 取走字段上的 `#[audit(redact)]` 并返回这些字段的 `Column` 变体名；留着它 `DeriveEntityModel` 会报未知属性。
pub(crate) fn take(model: &mut ItemStruct) -> syn::Result<Vec<Ident>> {
    let Fields::Named(fields) = &mut model.fields else {
        return Ok(Vec::new());
    };
    let mut redacted = Vec::new();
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
        if let (true, Some(ident)) = (marked, &field.ident) {
            let name = LitStr::new(&ident.to_string(), ident.span());
            redacted.push(column::variant(&name));
        }
    }
    Ok(redacted)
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
