#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    kxed_runtime::presence::fuzz_entry::peer_frame(data);
});
