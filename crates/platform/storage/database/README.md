# BurnCloud Database

BurnCloud's shared database crate. Application code uses a file-backed SQLite database by default and can pass an explicit database URL for isolated tests or a managed deployment.

## Default user data path

| Operating system | Database file |
|---|---|
| macOS | `~/Library/Application Support/BurnCloud/data.db` |
| Windows | `%LOCALAPPDATA%/BurnCloud/data.db` |
| Linux | `~/.local/share/BurnCloud/data.db` |

The containing BurnCloud directory is created with owner-only permissions on Unix. The GUI database is separate from the terminal profile database at `BurnCloud/terminal/terminal.sqlite`; those databases are not merged.

On macOS and Linux, first startup can copy the previous `~/.burncloud/data.db` into the new standard location when the destination does not exist. It uses SQLite's online backup operation, verifies the destination, retains the original file, and never replaces an existing destination. A failed or corrupt backup stops startup instead of silently opening an empty database.

The model files remain under the same BurnCloud data root:

- `models/` for verified model artifacts;
- `runtimes/` for managed inference runtimes;
- `logs/` for BurnCloud's rotating application logs;
- `terminal/` for terminal profile, history, and its independent database;
- `archive/` for retained history and recovered test data.

## Application usage

```rust
use burncloud_database::{create_default_database, Database};

# async fn example() -> Result<(), Box<dyn std::error::Error>> {
let db = Database::new().await?;
db.execute_query("SELECT 1").await?;
db.close().await?;

let db = create_default_database().await?;
db.close().await?;
# Ok(())
# }
```

Use `create_database_with_url` with a unique temporary SQLite URL in tests. Tests must not call the default factory against a developer's user database.

## Safety and migration

- `BURNCLOUD_DATABASE_URL` remains available for explicitly managed deployments and isolated test processes.
- The normal GUI removes database/test overrides and uses the platform's BurnCloud user data directory.
- `BURNCLOUD_FRESH_DB=1` is a development/test override only; the desktop GUI clears it so it cannot erase a user's database.
- The database layer never removes or renames the legacy source. Any later archival or cleanup must be a separate, verified data-management step.
