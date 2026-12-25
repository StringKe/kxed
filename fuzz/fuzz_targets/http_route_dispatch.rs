#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    kxed::fuzz_entry::http_route_dispatch(data);
});
