/// 查询参数里的恶意回跳地址（百分号编码），解码后都应被 [`local_return_path`](crate::local_return_path) 拒绝：
/// 站外绝对地址、协议相对地址、反斜杠，以及浏览器删掉 TAB、LF、CR 后变成 `//host` 的写法。
pub const HOSTILE_RETURN_PATHS: &[&str] = &[
    "https%3A%2F%2Fevil.example%2F",
    "http%3Aevil.example",
    "javascript%3Aalert(1)",
    "%2F%2Fevil.example%2Fwork",
    "%2F%5Cevil.example",
    "%5C%5Cevil.example",
    "%2F%09%2Fevil.example",
    "%2F%0A%2Fevil.example",
    "%2F%0D%2Fevil.example",
    "%2Forders%0D%0ASet-Cookie%3Ax%3D1",
];
