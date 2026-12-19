use burncloud_database::{create_database_with_url, get_default_database_path};
use std::error::Error;

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    println!("=== BurnCloud Database Core - Default Location Example ===\n");

    let default_path = get_default_database_path()?;
    println!(
        "正式数据库路径（只显示，不打开或修改）：{}",
        default_path.display()
    );

    let isolated_url = format!(
        "sqlite:file:burncloud_default_location_example_{}?mode=memory&cache=shared",
        std::process::id()
    );
    let db = create_database_with_url(&isolated_url).await?;
    db.execute_query("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT)")
        .await?;
    db.execute_query("INSERT INTO settings (key, value) VALUES ('app_version', '1.0.0')")
        .await?;
    db.close().await?;

    println!("隔离内存数据库验证通过；正式用户数据库没有被示例写入。");
    Ok(())
}
