#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    kxed_livecell_fly::resource::transfer::fuzz_entry::import_csv(data);
});
