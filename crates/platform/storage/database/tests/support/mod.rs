use burncloud_database::{create_database_with_url, Database};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_DATABASE_ID: AtomicU64 = AtomicU64::new(0);

/// Create an isolated in-memory database for tests; never opens the developer's default database.
pub(crate) async fn create_test_database() -> burncloud_database::Result<Database> {
    let id = NEXT_DATABASE_ID.fetch_add(1, Ordering::Relaxed);
    let url = format!(
        "sqlite:file:burncloud_test_{}_{}?mode=memory&cache=shared",
        std::process::id(),
        id
    );
    create_database_with_url(&url).await
}
