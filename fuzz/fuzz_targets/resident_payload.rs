#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    kxed_resident::fuzz_entry::payload(data);
});
