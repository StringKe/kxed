//! 缺省名字只取类型名，不同 module 的同名声明会撞名；启动前的校验写出两处声明并给出改法。
//! 这些重名声明留在本 binary 的 inventory 里，所以这里的用例都不启动 App。

use kxed::prelude::*;

mod billing {
    use kxed::prelude::*;

    #[event]
    pub struct Invoice {
        pub id: u32,
    }

    pub struct Ledger;

    #[resident]
    impl Resident for Ledger {
        async fn activate(_ctx: &ResidentCtx) -> Result<Self, AppErr> {
            Ok(Ledger)
        }
    }
}

mod archive {
    use kxed::prelude::*;

    #[event]
    pub struct Invoice {
        pub id: u32,
    }

    pub struct Ledger;

    #[resident]
    impl Resident for Ledger {
        async fn activate(_ctx: &ResidentCtx) -> Result<Self, AppErr> {
            Ok(Ledger)
        }
    }
}

#[test]
fn duplicate_event_names_report_both_declarations_and_the_fix() {
    use kxed::event::Event;
    assert_eq!(billing::Invoice::NAME, archive::Invoice::NAME);
    let error = kxed_runtime::event::EventPlugin::validate()
        .expect_err("duplicate event names must be rejected")
        .to_string();
    assert!(
        error.contains("name_collisions::billing::Invoice"),
        "{error}"
    );
    assert!(
        error.contains("name_collisions::archive::Invoice"),
        "{error}"
    );
    assert!(error.contains("#[event(name = \"..\")]"), "{error}");
}

#[test]
fn duplicate_resident_names_report_both_declarations_and_the_fix() {
    assert_eq!(
        <billing::Ledger as Resident>::NAME,
        <archive::Ledger as Resident>::NAME
    );
    let error = kxed::__private::validate_residents()
        .expect_err("duplicate resident names must be rejected")
        .to_string();
    assert!(error.contains("billing::Ledger"), "{error}");
    assert!(error.contains("archive::Ledger"), "{error}");
    assert!(error.contains("#[resident(name = \"..\")]"), "{error}");
}
