//! `style!` 与 `script!` 的定义。`#[macro_export]` 把它们放到 crate root，
//! 因此这个 module 只负责承载源码，不参与命名空间解析。

#[macro_export]
macro_rules! style {
    (file: $path:literal) => {
        $crate::Style {
            source: $crate::AssetSource::File {
                logical_path: $path,
                content: include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/", $path)),
            },
        }
    };
    (inline: $content:literal) => {
        $crate::Style {
            source: $crate::AssetSource::Inline($content),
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
            source: $crate::AssetSource::File {
                logical_path: $path,
                content: include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/", $path)),
            },
            defer: true,
            module: false,
            order: $crate::ScriptOrder::Application,
        }
    };
    (inline: $content:literal) => {
        $crate::Script {
            source: $crate::AssetSource::Inline($content),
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
