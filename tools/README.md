# tools

仓库自动化。全部用 Rust 写，入口是 `cargo xtask`。

不引入 Python 或 Ruby 脚手架：门禁脚本与被验证的代码用同一个工具链、同一份 `Cargo.lock`，门禁不需要第二套运行时。

- [`xtask/`](xtask/) -- 唯一的自动化 binary，提供形状门禁、完整门禁、契约校验、打包、三个 smoke 与六个故障场景，命令表见它的 README。
