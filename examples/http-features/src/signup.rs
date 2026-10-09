use kxed::http::extract::Valid;
use kxed::prelude::*;

#[derive(Deserialize, garde::Validate)]
pub(crate) struct Signup {
    #[garde(length(min = 3, max = 16))]
    username: String,
    #[garde(range(min = 13))]
    age: u8,
}

/// 校验失败回 422：`fields` 是按请求语言渲染的文案，`violations` 带规则 code 与参数，客户端按 code 判断。
pub(crate) async fn signup(Valid(Json(signup)): Valid<Json<Signup>>) -> String {
    format!("{} ({})", signup.username, signup.age)
}
