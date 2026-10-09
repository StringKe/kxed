/// 运行期配置只由 App 内部加载，自定义配置根写 `App::new().config(ConfigLoader::new().root(..))`。
fn main() {
    let _ = kxed::app::RuntimeConfig::ephemeral;
    let _ = kxed::prelude::RuntimeConfig::ephemeral;
}
