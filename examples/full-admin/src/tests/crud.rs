//! 商品的增删改查：经店铺 service 写入，再从登录后的列表与详情页读回；有库存流水的商品只能下架。

use super::{runtime, Demo};
use crate::admin::page::PageCtx;
use crate::admin::products::Products;
use crate::shop::catalog::{ProductDraft, SkuDraft};
use crate::shop::{Members, Shop};
use kxed::plugins::livecell::fly::{ResourceContract, ResourceErrorKind};
use kxed::plugins::livecell::sdui::{MountReason, Viewer};
use kxed::plugins::livecell::FlyAccounts;
use kxed::plugins::seaorm::AppCtxDatabase;
use kxed::serde_json::{json, Map};

fn draft(name: &str, price: i64) -> ProductDraft {
    ProductDraft {
        code: "P9001".to_owned(),
        name: name.to_owned(),
        category_id: 2,
        status: "draft".to_owned(),
        description: "测试商品".to_owned(),
        image: "/media/products/1.svg".to_owned(),
        attributes: Map::from_iter([("材质".to_owned(), json!("铝合金"))]),
        tags: vec!["新品".to_owned()],
        low_stock: 5,
        skus: vec![SkuDraft {
            id: None,
            code: "P9001-01".to_owned(),
            spec: "银色".to_owned(),
            price,
            stock: 0,
        }],
    }
}

#[test]
fn a_product_is_created_listed_updated_and_deleted() {
    runtime().block_on(async {
        let demo = Demo::start().await;
        let shop = Shop::new(demo.app.app().db().unwrap().as_ref().clone());
        let client = demo.signed_in().await;

        let id = shop
            .create_product(&draft("铝合金桌面支架", 12_900), "测试")
            .await
            .unwrap();
        client
            .get("/admin/products?search=P9001")
            .await
            .assert_status(200)
            .assert_see("铝合金桌面支架");
        let taken = shop
            .create_product(&draft("重复编码", 100), "测试")
            .await
            .unwrap_err();
        assert_eq!(
            (taken.kind(), taken.field()),
            (ResourceErrorKind::Conflict, Some("code"))
        );
        let mut uncoded = draft("没有规格编码", 100);
        uncoded.code = "P9002".to_owned();
        uncoded.skus[0].code = String::new();
        let uncoded = shop.create_product(&uncoded, "测试").await.unwrap_err();
        assert_eq!(uncoded.field(), Some("skus"));

        let mut renamed = draft("铝合金折叠支架", 13_900);
        let stored = shop.product(id).await.unwrap().unwrap();
        renamed.skus[0].id = stored["skus"][0]["sku_id"].as_i64();
        shop.update_product(id, &renamed).await.unwrap();
        let detail = client.get(&format!("/admin/products/{id}")).await;
        detail
            .assert_status(200)
            .assert_see("铝合金折叠支架")
            .assert_see("¥139.00");

        // 编辑表单里已有规格的编码禁用、不进提交面，两个已有规格都以空编码提交。
        let seeded = shop.product(1).await.unwrap().unwrap();
        let mut edited = draft("改名后的商品", 9_900);
        edited.skus = seeded["skus"]
            .as_array()
            .unwrap()
            .iter()
            .map(|sku| SkuDraft {
                id: sku["sku_id"].as_i64(),
                code: String::new(),
                spec: sku["spec"].as_str().unwrap().to_owned(),
                price: 9_900,
                stock: 0,
            })
            .collect();
        assert!(edited.skus.len() > 1);
        shop.update_product(1, &edited).await.unwrap();
        let renamed = shop.product(1).await.unwrap().unwrap();
        assert_eq!(renamed["name"], "改名后的商品");

        shop.delete_product(id).await.unwrap();
        assert!(shop.product(id).await.unwrap().is_none());
        let seeded = shop.delete_product(1).await.unwrap_err();
        assert_eq!(seeded.kind(), ResourceErrorKind::Conflict);
        demo.shutdown().await;
    });
}

#[test]
fn new_product_form_prefills_saved_default_low_stock_while_edit_keeps_record_value() {
    runtime().block_on(async {
        let demo = Demo::start().await;
        let shop = Shop::new(demo.app.app().db().unwrap().as_ref().clone());
        let client = demo.signed_in().await;

        let mut settings = shop.settings().await.unwrap();
        assert_eq!(settings.low_stock_default, 20);
        settings.low_stock_default = 45;
        shop.save_settings(settings).await.unwrap();

        let created_id = shop
            .create_product(&draft("保留原预警线商品", 8_800), "测试")
            .await
            .unwrap();
        let stored = shop.product(created_id).await.unwrap().unwrap();
        assert_eq!(stored["low_stock"], 5);

        // 另一布局使用独立 Shop 实例也能从数据库读回已保存的默认预警线 45。
        let accounts = demo.app.app().require_state::<FlyAccounts>().unwrap();
        let other_shop = Shop::new(demo.app.app().db().unwrap().as_ref().clone());
        let products = Products::new(PageCtx::new(other_shop, Members::new(accounts), "/top"));
        let viewer = Viewer::anonymous();

        let create_form = products
            .mount_form(&viewer, MountReason::Initial, products.blank_form())
            .await
            .unwrap();
        assert_eq!(create_form["low_stock"], 45);
        assert_eq!(products.blank_form()["low_stock"], 45);

        let edit_form = products
            .mount_form(&viewer, MountReason::Initial, stored)
            .await
            .unwrap();
        assert_eq!(edit_form["low_stock"], 5);

        client.get("/top/products/create").await.assert_status(200);
        client
            .get(&format!("/admin/products/{created_id}/edit"))
            .await
            .assert_status(200);

        demo.shutdown().await;
    });
}
