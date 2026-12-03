use kxed::command::Table;
use kxed::config::ConfigSection;
use kxed::prelude::*;

struct Plain;

fn needs_resident<T: Resident>() {}
fn needs_procedure<T: kxed_runtime::procedure::Procedure>() {}
fn needs_bind<T: kxed_runtime::procedure::ProcedureBind>() {}
fn needs_config<T: ConfigSection>() {}

fn main() {
    needs_resident::<Plain>();
    needs_procedure::<Plain>();
    needs_bind::<Plain>();
    needs_config::<Plain>();
    let mut table = Table::new(["col"]);
    table.push(Plain);
}
