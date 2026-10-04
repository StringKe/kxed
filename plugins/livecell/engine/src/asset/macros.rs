//! `style!` 与 `script!` 的定义。`#[macro_export]` 把它们放到 crate root，
//! 因此这个 module 只负责承载源码，不参与命名空间解析。

/// file 资产同时登记进编译期资产表：渲染期才出现的资产在集群里任一节点都能按 URL 取到。
#[doc(hidden)]
#[macro_export]
macro_rules! __file_source {
    ($path:literal) => {{
        const CONTENT: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/", $path));
        $crate::__private::inventory::submit! {
            $crate::__private::CompiledAsset { logical_path: $path, content: CONTENT }
        }
        $crate::AssetSource::File {
            logical_path: $path,
            content: CONTENT,
        }
    }};
}

#[macro_export]
macro_rules! style {
    (file: $path:literal) => {
        $crate::Style {
            source: $crate::__file_source!($path),
        }
    };
    (remote: $url:literal) => {
        $crate::Style {
            source: $crate::AssetSource::Remote($url),
        }
    };
}

#[macro_export]
macro_rules! script {
    (file: $path:literal) => {
        $crate::Script {
            source: $crate::__file_source!($path),
            defer: true,
            module: false,
            order: $crate::ScriptOrder::Application,
        }
    };
    (remote: $url:literal) => {
        $crate::Script {
            source: $crate::AssetSource::Remote($url),
            defer: true,
            module: false,
            order: $crate::ScriptOrder::Application,
        }
    };
}
