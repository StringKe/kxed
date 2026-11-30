//! 编译期生成站点嵌入的清单：`docs/images/` 的图片（同源提供，镜像不必带文件）；
//! 首页截图的内容哈希（换图后地址随之改变，浏览器与 CDN 不会继续用旧图）；
//! 首页多实例集群示意图取 `docs/guide/16-cluster.md` 的第一个 mermaid 块，首页与教程用同一份源。

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::{env, fs, io};

const SCREENS: [(&str, &str); 2] = [
    ("SCREEN_LIGHT", "fly-analysis-light.jpg"),
    ("SCREEN_DARK", "fly-analysis-dark.jpg"),
];

/// 站点自己的样式与脚本按这个顺序拼成各一个文件，每页只多两个请求；源文件仍按职责分开维护。
const BUNDLES: [(&str, &[&str]); 2] = [
    (
        "site.css",
        &[
            "site.css",
            "footer.css",
            "sidebar.css",
            "search.css",
            "search-suggest.css",
            "prose.css",
            "code.css",
            "alerts.css",
            "tables.css",
            "parts.css",
            "diagrams.css",
            "landing.css",
            "highlight.css",
            "examples.css",
            "home.css",
            "features.css",
            "showcase.css",
            "art.css",
            "demos.css",
            "components.css",
            "live.css",
        ],
    ),
    (
        "site.js",
        &[
            "site.js",
            "anchors.js",
            "search.js",
            "diagrams.js",
            "live-presence.js",
            "live.js",
        ],
    ),
];

fn main() -> io::Result<()> {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").map_err(io::Error::other)?);
    let out = PathBuf::from(env::var("OUT_DIR").map_err(io::Error::other)?);
    fs::write(out.join("doc_images.rs"), doc_images(&manifest)?)?;
    fs::write(out.join("screens.rs"), screens(&manifest)?)?;
    fs::write(out.join("cluster_diagram.rs"), cluster_diagram(&manifest)?)?;
    for (name, parts) in BUNDLES {
        fs::write(out.join(name), bundle(&manifest, parts)?)?;
    }
    Ok(())
}

/// 按顺序拼接 `assets/` 下的文件；脚本之间的分号由各文件开头的 `;(function` 保证。
fn bundle(manifest: &Path, parts: &[&str]) -> io::Result<String> {
    let mut body = String::new();
    for part in parts {
        let path = manifest.join("assets").join(part);
        println!("cargo:rerun-if-changed={}", path.display());
        body.push_str(&fs::read_to_string(&path)?);
        if !body.ends_with('\n') {
            body.push('\n');
        }
    }
    Ok(body)
}

fn doc_images(manifest: &Path) -> io::Result<String> {
    let images = manifest.join("../../docs/images");
    println!("cargo:rerun-if-changed={}", images.display());
    let mut found = Vec::new();
    if images.is_dir() {
        collect(&images, &images, &mut found)?;
    }
    found.sort();
    let mut table = String::from("pub const DOC_IMAGES: &[(&str, &[u8])] = &[\n");
    for (name, path) in found {
        let _ = writeln!(
            table,
            "    ({name:?}, include_bytes!({:?})),",
            path.display().to_string()
        );
    }
    table.push_str("];\n");
    Ok(table)
}

/// 每张截图生成一个带哈希的地址常量，`SCREEN_FILES` 把地址里的文件名对回嵌入的字节。
fn screens(manifest: &Path) -> io::Result<String> {
    let mut table = String::new();
    let mut files = String::from("pub const SCREEN_FILES: &[(&str, &[u8])] = &[\n");
    for (constant, file) in SCREENS {
        let path = manifest.join("assets").join(file);
        println!("cargo:rerun-if-changed={}", path.display());
        let hashed = hashed_name(file, &fs::read(&path)?);
        let _ = writeln!(table, "pub const {constant}: &str = \"/screens/{hashed}\";");
        let _ = writeln!(
            files,
            "    ({hashed:?}, include_bytes!({:?})),",
            path.canonicalize()?.display().to_string()
        );
    }
    files.push_str("];\n");
    Ok(table + &files)
}

/// `name.ext` 加内容的 FNV-1a 64 位哈希：`name.<16 位十六进制>.ext`。
fn hashed_name(file: &str, body: &[u8]) -> String {
    let hash = body.iter().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
    });
    match file.rsplit_once('.') {
        Some((stem, extension)) => format!("{stem}.{hash:016x}.{extension}"),
        None => format!("{file}.{hash:016x}"),
    }
}

fn cluster_diagram(manifest: &Path) -> io::Result<String> {
    let path = manifest.join("../../docs/guide/16-cluster.md");
    println!("cargo:rerun-if-changed={}", path.display());
    let source = fs::read_to_string(&path)?;
    let body = source
        .split_once("```mermaid\n")
        .and_then(|(_, rest)| rest.split_once("```"))
        .map(|(body, _)| body)
        .ok_or_else(|| io::Error::other("docs/guide/16-cluster.md has no mermaid block"))?;
    Ok(format!("pub const CLUSTER_DIAGRAM: &str = {body:?};\n"))
}

/// 递归收集图片，名字是相对 `docs/images/` 的路径，与文档里 `docs/images/<名字>` 的写法一一对应。
fn collect(root: &Path, directory: &Path, found: &mut Vec<(String, PathBuf)>) -> io::Result<()> {
    for entry in fs::read_dir(directory)? {
        let path = entry?.path();
        if path.is_dir() {
            collect(root, &path, found)?;
        } else if path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| EXTENSIONS.contains(&extension))
        {
            let name = path.strip_prefix(root).map_err(io::Error::other)?;
            found.push((
                name.to_string_lossy().replace('\\', "/"),
                path.canonicalize()?,
            ));
        }
    }
    Ok(())
}

/// 与 `src/assets.rs` 能给出 `Content-Type` 的扩展名一致。
const EXTENSIONS: [&str; 6] = ["svg", "png", "jpg", "jpeg", "webp", "gif"];
