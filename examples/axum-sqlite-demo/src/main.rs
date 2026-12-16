mod crud;
mod entity;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    flystem_axum::FlystemApp::from_config()?.run().await
}
