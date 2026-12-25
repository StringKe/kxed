// `App::routes` 的路由表没有路由级 state，业务 state 用 `App::provide` 放入、`ctx.state::<T>()` 读取。
use kxed::http::extract::State;
use kxed::prelude::State as PreludeState;

fn main() {}
