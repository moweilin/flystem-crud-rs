// 显式链接各领域 crate，触发其内部 `inventory::submit!` 链接期自注册。
extern crate flystem_example_catalog;
extern crate flystem_demo_member;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    flystem_axum::FlystemApp::from_config()?
        // 挂载跨 crate 关联查询接口：GET /api/member/{id}/borrowed-books
        .with_api_router(flystem_demo_member::relation_api::router())
        .run()
        .await
}
