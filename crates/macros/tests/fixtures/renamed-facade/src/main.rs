use backend::prelude::*;

#[event]
struct FacadeEvent {
    value: u8,
}

#[on(FacadeEvent)]
async fn consume(_event: FacadeEvent) {}

fn main() {
    let identity = <FacadeEvent as backend::Event>::IDENTITY;
    assert!(backend::__inventory::iter::<backend::EventCodecReg>
        .into_iter()
        .any(|registration| registration.identity == identity));
    assert!(backend::__inventory::iter::<backend::EventOn>
        .into_iter()
        .any(|registration| registration.identity == identity));
    assert_eq!(
        FacadeEvent { value: 7 }.emit(),
        Err(backend::Reject::Closed)
    );
}

#[test]
fn renamed_dependency_owns_macro_expansion() {
    main();
}
