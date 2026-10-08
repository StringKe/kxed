//! 声明宏的缺省值：identity 取 crate 名加声明名，`#[task]` 最简只写在类型上。只比较常量与 inventory，不 boot App。

use kxed::TaskSpec;

mod relocated {
    use kxed::prelude::*;

    #[task]
    pub struct Minimal {
        pub value: u32,
    }

    impl NormalTask for Minimal {
        async fn run(self, _: &TaskCtx) -> std::result::Result<(), AppErr> {
            let _ = self.value;
            Ok(())
        }
    }

    #[event]
    pub struct Moved;

    #[dispatch]
    pub async fn relocated_call(_ctx: &AppCtx) -> std::result::Result<(), AppErr> {
        Ok(())
    }
}

mod explicit {
    use kxed::prelude::*;

    #[task(mode = "normal", output = (), error = AppErr, max_input = 16384, max_result = 16384, identity = "contract.explicit-minimal")]
    pub struct Minimal {
        pub value: u32,
    }

    impl NormalTask for Minimal {
        async fn run(self, _: &TaskCtx) -> std::result::Result<(), AppErr> {
            let _ = self.value;
            Ok(())
        }
    }
}

/// 缺省 identity 只含 crate 名与声明名：声明放在子 module 里也不带 module 路径，移动 module 不改变它。
#[test]
fn default_identities_are_the_crate_name_and_the_declared_name() {
    use relocated::{Minimal, Moved};
    let identity = "declaration_defaults::Minimal";
    assert_eq!(<Minimal as TaskSpec>::IDENTITY, identity);
    assert_eq!(
        <Minimal as TaskSpec>::KEY,
        kxed::__private::key_of(identity)
    );
    assert_eq!(
        <Moved as kxed::Event>::IDENTITY,
        "declaration_defaults::Moved"
    );
    let declaration = kxed::__private::__inventory::iter::<kxed::TaskDeclaration>
        .into_iter()
        .find(|declaration| declaration.identity == identity)
        .expect("task declaration");
    assert_eq!(
        declaration.source,
        "declaration_defaults::relocated::Minimal"
    );
    let dispatch = kxed::__private::__inventory::iter::<kxed::__private::DispatchReg>
        .into_iter()
        .find(|registration| registration.name == "declaration_defaults::relocated_call")
        .expect("dispatch registration");
    assert_eq!(
        dispatch.source,
        "declaration_defaults::relocated::relocated_call"
    );
}

/// `#[task]` 只写在类型上：normal、输出 `()`、错误 `AppErr`、输入与结果上限取缺省值，指纹与显式写出缺省值时相同。
#[test]
fn a_bare_task_declaration_takes_the_documented_defaults() {
    use relocated::Minimal;
    assert_eq!(<Minimal as TaskSpec>::MODE, kxed::TaskMode::Normal);
    assert_eq!(
        <Minimal as TaskSpec>::MAX_ENCODED_INPUT_BYTES,
        kxed::limits::DEFAULT_TASK_INPUT_BYTES
    );
    assert_eq!(
        <Minimal as TaskSpec>::MAX_ENCODED_RESULT_BYTES,
        kxed::limits::DEFAULT_TASK_RESULT_BYTES
    );
    assert_eq!(<Minimal as TaskSpec>::VERSION, 1);
    assert_eq!(
        Minimal::__KXED_TASK_SHAPE,
        explicit::Minimal::__KXED_TASK_SHAPE
    );
}
