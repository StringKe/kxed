#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    kxed_fuzz::wire::app_err_wire(data);
});
