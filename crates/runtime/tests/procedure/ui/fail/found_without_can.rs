// `Found<..>` 的绑定不做授权，procedure 必须写 `can`；漏写在这里编译失败。
#[derive(serde::Serialize, serde::Deserialize, garde::Validate, utoipa::ToSchema)]
struct Rename {
    #[garde(length(chars, max = 64))]
    title: String,
}

struct Note(u64);

struct Found<T>(std::marker::PhantomData<T>);

#[kxed_runtime::procedure::mutation]
async fn rename_note(
    _ctx: &kxed_core::AppCtx,
    _note: Found<Note>,
    input: Rename,
) -> Result<String, kxed_core::AppErr> {
    Ok(input.title)
}

fn main() {}
