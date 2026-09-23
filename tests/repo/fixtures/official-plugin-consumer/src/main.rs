mod auth;
mod external;
mod stack;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    stack::verify().await?;
    external::verify().await?;
    auth::verify().await?;
    println!("PASS: direct official plugin composition and fail-closed startup");
    Ok(())
}
