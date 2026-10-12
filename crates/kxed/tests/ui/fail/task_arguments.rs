use kxed::prelude::*;
// `MapTask` 与 `MapCtx` 只出现在被拒绝的声明里：引入它们只会多出一条与被测规则无关的未使用警告。

#[derive(Serialize, Deserialize)]
struct Line;

#[task]
impl NormalTask for Line {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), AppErr> {
        Ok(())
    }
}

#[task]
#[derive(Serialize, Deserialize)]
struct OnStruct;

#[derive(Serialize, Deserialize)]
struct ModeArgument;

#[task(mode = "normal")]
impl NormalTask for ModeArgument {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), AppErr> {
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct OutputArgument;

#[task(output = u32, error = String, child = Line)]
impl NormalTask for OutputArgument {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), AppErr> {
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct MapWithoutChild;

#[task]
impl MapTask for MapWithoutChild {
    async fn map(self, _ctx: &MapCtx<Line>) -> Result<(), AppErr> {
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct DuplicateArgument;

#[task(max_input = 64, max_input = 128)]
impl NormalTask for DuplicateArgument {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), AppErr> {
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct UnsupportedArgument;

#[task(retries = 3)]
impl NormalTask for UnsupportedArgument {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), AppErr> {
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct InvalidInteger;

#[task(max_input = -1)]
impl NormalTask for InvalidInteger {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), AppErr> {
        Ok(())
    }
}

struct Generic<T>(T);

#[task]
impl<T: Send + Sync + 'static> NormalTask for Generic<T> {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), AppErr> {
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct RemovedVersion;

#[task(version = 2)]
impl NormalTask for RemovedVersion {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), AppErr> {
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct NotAsync;

#[task]
impl NormalTask for NotAsync {
    fn run(self, _ctx: &TaskCtx) -> impl std::future::Future<Output = Result<(), AppErr>> + Send {
        async { Ok(()) }
    }
}

#[derive(Serialize, Deserialize)]
struct NotResult;

#[task]
impl NormalTask for NotResult {
    async fn run(self, _ctx: &TaskCtx) -> u32 {
        1
    }
}

#[derive(Serialize, Deserialize)]
struct SelfOutput;

#[task]
impl NormalTask for SelfOutput {
    async fn run(self, _ctx: &TaskCtx) -> Result<Self::Output, AppErr> {
        Ok(())
    }
}

fn main() {}
