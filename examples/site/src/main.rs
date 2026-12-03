//! kxed.dev：首页、文档与示例目录。启动时读入发布的 Markdown，之后所有页面只读内存。

mod assets;
mod brand;
mod busy;
mod catalog;
mod config;
mod demos;
mod layout;
mod legacy;
mod library;
mod live;
mod llms;
mod markdown;
mod meta;
mod not_found;
mod pages;
mod part_names;
mod seo;

use catalog::Catalog;
use config::{NavConfig, SiteConfig};
use kxed::plugins::livecell::{
    AssetSource, Layout, LivecellAppCtx, LivecellPlugin, Script, ScriptOrder, Style,
};
use kxed::plugins::security::SecurityPlugin;
use kxed::prelude::*;
use legacy::LegacyRoutes;
use library::Library;
use live::{Backend, Live};
use pages::{
    components::ComponentsPage, docs::DocPage, examples::ExamplePage, examples::ExamplesPage,
    home::HomePage, missing::MissingPage, Site,
};
use part_names::PartsConfig;
use std::sync::Arc;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    // 配置根取编译期 crate 目录只为仓库内从任意目录启动；镜像里由 KXED_CONFIG_DIR 指定。
    let loader = || ConfigLoader::new().root(env!("CARGO_MANIFEST_DIR"));
    let loaded = loader().load()?;
    let plugin = LivecellPlugin::new();
    let site = load(
        &*loaded.config::<SiteConfig>()?,
        &*loaded.config::<NavConfig>()?,
        &*loaded.config::<PartsConfig>()?,
        plugin.app_ctx(),
    )?;
    let legacy = LegacyRoutes::new(site.library.moved());
    let markdown_mirror = markdown::MarkdownMirrorPlugin(site.library.clone());
    let library = site.library.clone();
    let errors = busy::links(&library);
    let home = site.clone();
    let docs = site.clone();
    let components = site.clone();
    let examples = site.clone();
    let missing = site.clone();
    let live = site.backend.live.clone();
    let example = site;
    let plugin = plugin
        .with_layout(layout())
        .with_upload_handler(demos::upload_handler())
        .cacheable_page("/", move || HomePage::new(&home))?
        .cacheable_page("/components", move || {
            ComponentsPage::new(components.clone())
        })?
        .cacheable_page("/docs", {
            let docs = docs.clone();
            move || DocPage::new(docs.clone())
        })?
        .cacheable_page("/plugins", {
            let docs = docs.clone();
            move || DocPage::new(docs.clone())
        })?
        .cacheable_page("/docs/{*path}", move || DocPage::new(docs.clone()))?
        .cacheable_page("/examples", move || ExamplesPage::new(examples.clone()))?
        .cacheable_page("/examples/{name}", move || {
            ExamplePage::new(example.clone())
        })?
        .cacheable_page(not_found::CATCH_ALL, move || {
            MissingPage::new(missing.clone())
        })?;
    let app = App::new()
        .config(loader())
        .routes(move |router| {
            brand::routes(router);
            assets::routes(router);
            seo::routes(router, &library);
            llms::routes(router, &library);
        })
        .plugin(SecurityPlugin::new())
        .plugin(legacy)
        .plugin(markdown_mirror)
        .plugin(not_found::ErrorPagesPlugin(errors))
        .plugin(plugin);
    demos::backend(app, &live).run().await
}

/// 站点自己的样式与脚本在 Layout 里各登记一个（`build.rs` 把 `assets/` 下的源文件拼成它们），随每个首屏的 head 加载，不在每次渲染时再逐个收集。
fn layout() -> Layout {
    let style = Style {
        source: AssetSource::File {
            logical_path: "assets/site.css",
            content: include_str!(concat!(env!("OUT_DIR"), "/site.css")),
        },
    };
    let script = Script {
        source: AssetSource::File {
            logical_path: "assets/site.js",
            content: include_str!(concat!(env!("OUT_DIR"), "/site.js")),
        },
        defer: true,
        module: false,
        order: ScriptOrder::BeforeAlpine,
    };
    Layout::new()
        .with_head(brand::head_tags)
        .with_styles([style])
        .with_scripts([script])
}

fn load(
    config: &SiteConfig,
    nav: &NavConfig,
    parts: &PartsConfig,
    app: LivecellAppCtx,
) -> kxed::Result<Site> {
    let root = config.docs_root();
    let mut library = Library::load(&root, &nav.section, config.repository(), &parts.doc_names())
        .map_err(|error| {
        format!(
            "site: could not read the documents under {}: {error}",
            root.display()
        )
    })?;
    library.add_renamed(parts.renamed())?;
    let examples = std::fs::read_to_string(root.join("examples/README.md")).map_err(|error| {
        format!(
            "site: could not read examples/README.md under {}: {error}",
            root.display()
        )
    })?;
    demos::verify(&library)?;
    if let Some(path) = pages::linked().find(|path| library.route(path).is_none()) {
        return Err(format!(
            "site: the home and landing pages link to {path}, which nav.toml does not publish"
        )
        .into());
    }
    let catalog = Catalog::parse(&examples, &config.demos);
    // 详情页与 sitemap 都按已发布的 README 列示例，目录表漏了哪个，哪个的地址就是 404。
    if let Some(doc) = library
        .pages()
        .iter()
        .find(|doc| doc.section.is_none() && catalog.get(&doc.title).is_none())
    {
        return Err(format!(
            "site: examples/{}/README.md is published but examples/README.md has no table row for it",
            doc.title
        )
        .into());
    }
    let library = Arc::new(library);
    Ok(Site {
        backend: Backend {
            app,
            live: Live::new(library.clone()),
        },
        library,
        catalog: Arc::new(catalog),
        demos: Arc::new(config.demos.clone()),
    })
}

/// 仓库里提交的配置与文档组成的站点，页面测试共用。
#[cfg(test)]
pub(crate) fn checked_in_site() -> Site {
    checked_in_site_with(LivecellAppCtx::default())
}

/// 要经真实 App 调用 kxed 能力的测试带上 `LivecellPlugin::app_ctx()` 的句柄。
#[cfg(test)]
pub(crate) fn checked_in_site_with(app: LivecellAppCtx) -> Site {
    let loaded = ConfigLoader::new()
        .root(env!("CARGO_MANIFEST_DIR"))
        .load()
        .expect("site config loads");
    load(
        &loaded.config::<SiteConfig>().expect("site section"),
        &loaded.config::<NavConfig>().expect("nav section"),
        &loaded.config::<PartsConfig>().expect("parts section"),
        app,
    )
    .expect("every document listed in nav.toml exists and renders")
}

#[cfg(test)]
mod tests {
    use super::checked_in_site;

    #[test]
    fn the_checked_in_navigation_publishes_every_listed_document_with_a_summarized_tutorial() {
        let site = checked_in_site();
        let library = &site.library;
        let tutorial = library
            .section_by_key("tutorial")
            .expect("tutorial section");
        assert_eq!(tutorial.landing, "/docs/guide");
        for section in library.sections() {
            assert!(
                library.doc(&section.landing).is_none()
                    && library.section_with_landing(&section.landing).is_some(),
                "{} has a generated overview page",
                section.key
            );
        }
        assert!(library
            .moved()
            .iter()
            .any(|(old, new)| old == "/docs/MODEL" && new == "/docs/concepts/model"));
        let docs: Vec<_> = library
            .tree(tutorial)
            .flat_map(|(_, docs)| docs.iter().filter(|doc| !doc.is_part()))
            .collect();
        assert!(docs.len() >= 25, "{}", docs.len());
        assert!(
            docs.iter().all(|doc| !doc.summary.is_empty()),
            "every tutorial page needs a summary for the overview"
        );
        assert!(
            library.doc("/docs").is_none(),
            "/docs is the generated home, not the repository README"
        );
        for route in [
            "/docs/guide/frontend-vite",
            "/docs/reference/vite",
            "/docs/reference/game-framework-core",
            "/docs/reference/game-framework-pixi",
            "/docs/reference/game-framework-web",
            "/examples/web-spa",
        ] {
            assert!(
                library.doc(route).is_some(),
                "expected published route {route}"
            );
        }
        assert!(
            site.catalog.get("web-spa").is_some(),
            "expected web-spa in examples catalog"
        );
    }

    #[test]
    fn every_address_is_readable_and_every_old_address_lands_on_a_live_page() {
        let library = checked_in_site().library;
        let unreadable: Vec<_> = library
            .pages()
            .iter()
            .filter(|doc| {
                !doc.route.chars().all(|character| {
                    character.is_ascii_lowercase()
                        || character.is_ascii_digit()
                        || "-/".contains(character)
                })
            })
            .map(|doc| doc.route.as_str())
            .collect();
        assert!(
            unreadable.is_empty(),
            "register an English short name in config/parts.toml for: {unreadable:#?}"
        );
        for (old, new) in library.moved() {
            assert!(
                library.doc(new).is_some(),
                "{old} moves to {new}, which is not published"
            );
            assert!(
                library.doc(old).is_none(),
                "{old} would redirect away from a live page"
            );
        }
    }
}
