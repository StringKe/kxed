use kxed::prelude::*;

#[query(public, public)]
async fn query_public(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

#[query(internal, internal)]
async fn query_internal(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

#[query(name = "a.one", name = "a.two")]
async fn query_name(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

#[query(rate_limit = 1, rate_limit = 2)]
async fn query_rate_limit(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

#[mutation(public, public)]
async fn mutation_public(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

#[mutation(internal, internal)]
async fn mutation_internal(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

#[mutation(name = "b.one", name = "b.two")]
async fn mutation_name(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

#[mutation(rate_limit = 1, rate_limit = 2)]
async fn mutation_rate_limit(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

#[subscription(public, public)]
async fn subscription_public(_ctx: &AppCtx) -> Result<Streamed<u32>, AppErr> {
    Ok(Streamed::new(futures_util::stream::empty()))
}

#[subscription(internal, internal)]
async fn subscription_internal(_ctx: &AppCtx) -> Result<Streamed<u32>, AppErr> {
    Ok(Streamed::new(futures_util::stream::empty()))
}

#[subscription(name = "c.one", name = "c.two")]
async fn subscription_name(_ctx: &AppCtx) -> Result<Streamed<u32>, AppErr> {
    Ok(Streamed::new(futures_util::stream::empty()))
}

#[subscription(rate_limit = 1, rate_limit = 2)]
async fn subscription_rate_limit(_ctx: &AppCtx) -> Result<Streamed<u32>, AppErr> {
    Ok(Streamed::new(futures_util::stream::empty()))
}

fn main() {}
