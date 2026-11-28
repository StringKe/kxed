#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    kxed_livecell::fly::seaorm::fuzz_entry::table_cursor(data);
});
