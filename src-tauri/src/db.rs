use sqlx::sqlite::SqlitePool;

// Default categories for a brand-new database.
// Note: "Tanpa Kategori" is NOT seeded here — it is created on demand when a
// category is deleted while still holding items.
const DEFAULT_CATEGORIES: &str = "\
INSERT OR IGNORE INTO categories (id, name, kind) VALUES \
  ('minuman','Minuman','umum'), \
  ('makanan','Makanan','umum'), \
  ('snack','Snack','umum'), \
  ('perlengkapan','Perlengkapan','umum')";

pub async fn init(path: &str) -> SqlitePool {
    // mode=rwc: create the file if it does not exist, read-write.
    let url = if path.contains("mode=") {
        format!("sqlite://{}", path)
    } else {
        format!("sqlite://{}?mode=rwc", path)
    };
    let pool = SqlitePool::connect(&url)
        .await
        .expect("failed to connect to sqlite");
    setup(&pool).await.expect("failed to set up database");
    pool
}

/// Create the schema, upgrade older databases, and fill in the defaults.
/// Defaults go into a brand-new database only, so deleted data stays deleted.
pub async fn setup(pool: &SqlitePool) -> Result<(), sqlx::Error> {
    let tables: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='items'")
            .fetch_one(pool)
            .await?;
    let is_new = tables == 0;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS categories (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            kind TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS items (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            price INTEGER NOT NULL,
            category_id TEXT NOT NULL,
            unit TEXT NOT NULL DEFAULT 'pcs',
            is_service INTEGER NOT NULL DEFAULT 0,
            pinned INTEGER NOT NULL DEFAULT 0,
            FOREIGN KEY (category_id) REFERENCES categories(id)
        );
        CREATE TABLE IF NOT EXISTS orders (
            id TEXT PRIMARY KEY,
            total INTEGER NOT NULL DEFAULT 0,
            status TEXT NOT NULL DEFAULT 'paid',
            payment TEXT NOT NULL DEFAULT 'tunai',
            note TEXT NOT NULL DEFAULT '',
            created_at TEXT NOT NULL,
            paid INTEGER
        );
        CREATE TABLE IF NOT EXISTS order_lines (
            id TEXT PRIMARY KEY,
            order_id TEXT NOT NULL,
            item_id TEXT NOT NULL,
            name TEXT NOT NULL,
            unit TEXT NOT NULL,
            qty INTEGER NOT NULL,
            unit_price INTEGER NOT NULL,
            note TEXT NOT NULL DEFAULT '',
            FOREIGN KEY (order_id) REFERENCES orders(id)
        );
        "#,
    )
    .execute(pool)
    .await?;

    migrate(pool).await?;

    if is_new {
        sqlx::query(DEFAULT_CATEGORIES).execute(pool).await?;
    }
    Ok(())
}

/// Version 1: cash received per order, no more sample orders, local timestamps.
async fn migrate(pool: &SqlitePool) -> Result<(), sqlx::Error> {
    let version: i64 = sqlx::query_scalar("PRAGMA user_version")
        .fetch_one(pool)
        .await?;
    if version >= 1 {
        return Ok(());
    }

    let mut tx = pool.begin().await?;

    let has_paid: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM pragma_table_info('orders') WHERE name='paid'")
            .fetch_one(&mut *tx)
            .await?;
    if has_paid == 0 {
        sqlx::query("ALTER TABLE orders ADD COLUMN paid INTEGER")
            .execute(&mut *tx)
            .await?;
    }

    // Older versions seeded sample orders 'o-1'..'o-14' into every database. They are
    // the only rows written with SQLite's "YYYY-MM-DD HH:MM:SS" format; real orders
    // use RFC 3339 (with a 'T') and UUIDs.
    for i in 1..=14 {
        let id = format!("o-{i}");
        sqlx::query(
            "DELETE FROM order_lines WHERE order_id IN \
             (SELECT id FROM orders WHERE id=? AND created_at NOT LIKE '%T%')",
        )
        .bind(&id)
        .execute(&mut *tx)
        .await?;
        sqlx::query("DELETE FROM orders WHERE id=? AND created_at NOT LIKE '%T%'")
            .bind(&id)
            .execute(&mut *tx)
            .await?;
    }

    // Reports group by the date part of created_at. Rewrite timestamps saved while the
    // device was set to another time zone as the same instant in local time.
    let rows: Vec<(String, String)> = sqlx::query_as("SELECT id, created_at FROM orders")
        .fetch_all(&mut *tx)
        .await?;
    for (id, created_at) in rows {
        let Ok(t) = chrono::DateTime::parse_from_rfc3339(&created_at) else {
            continue;
        };
        let local = t.with_timezone(&chrono::Local);
        if local.offset().local_minus_utc() != t.offset().local_minus_utc() {
            sqlx::query("UPDATE orders SET created_at=? WHERE id=?")
                .bind(local.to_rfc3339())
                .bind(&id)
                .execute(&mut *tx)
                .await?;
        }
    }

    sqlx::query("PRAGMA user_version = 1")
        .execute(&mut *tx)
        .await?;
    tx.commit().await
}
