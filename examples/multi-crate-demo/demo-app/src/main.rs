// 显式链接各领域 crate，触发其内部 `inventory::submit!` 链接期自注册。
extern crate flystem_demo_catalog;
extern crate flystem_demo_member;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    flystem_axum::FlystemApp::from_config()?.run().await
}
