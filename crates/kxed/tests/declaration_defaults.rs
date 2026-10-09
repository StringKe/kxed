//! 声明宏的缺省值：名字取类型名或函数名，不带 crate 与 module 前缀；`#[task]` 最简只写在 impl 块上。只比较常量与 inventory，不 boot App。

use kxed::event::Event;
use kxed::task::{TaskMode, TaskSpec};

mod relocated {
    use kxed::prelude::*;

    #[derive(Serialize, Deserialize)]
    pub struct Minimal {
        pub value: u32,
    }

    #[task]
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

    #[derive(Serialize, Deserialize)]
    pub struct Minimal {
        pub value: u32,
    }

    #[task(
        name = "contract.explicit-minimal",
        max_input = 16384,
        max_result = 16384
    )]
    impl NormalTask for Minimal {
        async fn run(self, _: &TaskCtx) -> std::result::Result<(), AppErr> {
            let _ = self.value;
            Ok(())
        }
    }
}

/// 缺省名字只含声明名：声明放在子 module 里也不带 crate 与 module 路径，移动 module 或拆分 crate 不改变它。
#[test]
fn default_names_are_the_declared_names() {
    use relocated::{Minimal, Moved};
    assert_eq!(<Minimal as TaskSpec>::IDENTITY, "Minimal");
    assert_eq!(
        <Minimal as TaskSpec>::KEY,
        kxed::__private::key_of("Minimal")
    );
    assert_eq!(<Moved as Event>::NAME, "Moved");
    let declaration = kxed::__private::__inventory::iter::<kxed::__private::TaskDeclaration>
        .into_iter()
        .find(|declaration| declaration.identity == "Minimal")
        .expect("task declaration");
    assert!(!declaration.explicit);
    assert_eq!(
        declaration.source,
        "declaration_defaults::relocated::Minimal"
    );
    let dispatch = kxed::__private::__inventory::iter::<kxed::__private::DispatchReg>
        .into_iter()
        .find(|registration| registration.name == "relocated_call")
        .expect("dispatch registration");
    assert!(!dispatch.explicit);
    assert_eq!(
        dispatch.source,
        "declaration_defaults::relocated::relocated_call"
    );
}

/// 显式 `name` 取代缺省名字，键随之派生。
#[test]
fn an_explicit_name_replaces_the_default() {
    assert_eq!(
        <explicit::Minimal as TaskSpec>::IDENTITY,
        "contract.explicit-minimal"
    );
    assert_eq!(
        <explicit::Minimal as TaskSpec>::KEY,
        kxed::__private::key_of("contract.explicit-minimal")
    );
}

/// `#[task]` 不带参数：mode 取自 trait 名，输出与错误取自 `run` 的签名，输入与结果上限取缺省值；
/// 形状指纹只看 mode、输出与错误，与显式写出上限的同签名声明相同。
#[test]
fn a_bare_task_declaration_takes_the_documented_defaults() {
    use relocated::Minimal;
    assert_eq!(<Minimal as TaskSpec>::MODE, TaskMode::Normal);
    assert_eq!(
        <Minimal as TaskSpec>::MAX_ENCODED_INPUT_BYTES,
        kxed::limits::DEFAULT_TASK_INPUT_BYTES
    );
    assert_eq!(
        <Minimal as TaskSpec>::MAX_ENCODED_RESULT_BYTES,
        kxed::limits::DEFAULT_TASK_RESULT_BYTES
    );
    assert_eq!(
        Minimal::__KXED_TASK_SHAPE,
        explicit::Minimal::__KXED_TASK_SHAPE
    );
}
