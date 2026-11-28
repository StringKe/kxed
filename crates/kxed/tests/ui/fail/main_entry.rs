mod sync_main {
    #[kxed::main]
    fn main() -> kxed::Result<()> {
        Ok(())
    }
}

mod with_arguments {
    #[kxed::main(flavor = "current_thread")]
    async fn main() -> kxed::Result<()> {
        Ok(())
    }
}

mod with_parameters {
    #[kxed::main]
    async fn main(_args: Vec<String>) -> kxed::Result<()> {
        Ok(())
    }
}

mod without_result {
    #[kxed::main]
    async fn main() {}
}

fn main() {}
