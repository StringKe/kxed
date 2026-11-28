use super::TestClock;
use crate::crypto::{AppKey, SignatureError, Signer};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

const HOUR: Duration = Duration::from_secs(3_600);
/// 时钟是进程级的，`cargo test` 在同一进程里并行跑这几个用例。
static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(PoisonError::into_inner)
}

#[test]
fn freeze_holds_the_time_and_travel_moves_it() {
    let _serial = serial();
    let clock = TestClock::new();
    let frozen = clock.freeze();
    std::thread::sleep(Duration::from_millis(5));
    assert_eq!(crate::clock::now(), frozen);
    clock.travel(HOUR);
    assert_eq!(crate::clock::now(), frozen + HOUR);
    let monotonic = crate::clock::instant();
    assert_eq!(crate::clock::instant(), monotonic);
    clock.travel_back();
    let real = SystemTime::now();
    let now = crate::clock::now();
    assert!(now >= real && now < real + HOUR);
}

#[test]
fn dropping_the_clock_returns_to_the_system_clock() {
    let _serial = serial();
    let clock = TestClock::new();
    clock.travel_to(SystemTime::UNIX_EPOCH + Duration::from_secs(86_400));
    assert!(crate::clock::now() < SystemTime::UNIX_EPOCH + Duration::from_secs(2 * 86_400));
    drop(clock);
    assert!(crate::clock::now() > SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000));
}

#[test]
fn a_signed_token_expires_after_the_clock_travels_past_its_ttl() {
    let _serial = serial();
    let signer = Signer::new(AppKey::from_bytes(&[7; 64]).expect("a 64-byte key"));
    let clock = TestClock::new();
    clock.freeze();
    let token = signer
        .sign_token("invite", &42_u32, HOUR)
        .expect("sign the token");
    clock.travel(HOUR - Duration::from_secs(1));
    assert_eq!(signer.verify_token::<u32>("invite", &token), Ok(42));
    clock.travel(Duration::from_secs(1));
    assert_eq!(
        signer.verify_token::<u32>("invite", &token),
        Err(SignatureError::Expired)
    );
}
