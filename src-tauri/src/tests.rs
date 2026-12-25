use crate::db::setup;
use crate::commands::{items::check_item, orders::save_order, reports::last_seven_days};
use crate::models::*;
use sqlx::sqlite::{SqlitePool, SqlitePoolOptions};

async fn empty_db() -> SqlitePool {
    // One connection: every ":memory:" connection is its own database.
    SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap()
}

async fn shop() -> SqlitePool {
    let db = empty_db().await;
    setup(&db).await.unwrap();
    sqlx::query("INSERT INTO items (id,name,price,category_id) VALUES ('kopi','Kopi',18000,'minuman')")
        .execute(&db)
        .await
        .unwrap();
    db
}

fn order(id: &str) -> CreateOrder {
    serde_json::from_value(serde_json::json!({
        "id": id,
        "payment": "tunai",
        "paid": 20000,
        "lines": [{"item_id":"kopi","name":"Kopi","unit":"pcs","qty":1,"unit_price":18000}]
    }))
    .unwrap()
}

async fn count(db: &SqlitePool, table: &str) -> i64 {
    sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {table}"))
        .fetch_one(db)
        .await
        .unwrap()
}

async fn set_price(db: &SqlitePool, price: i64) {
    sqlx::query("UPDATE items SET price=?").bind(price).execute(db).await.unwrap();
}

#[tokio::test]
async fn sending_the_same_order_twice_stores_it_once() {
    let db = shop().await;
    let (first, created) = save_order(&db, order("a-1")).await.unwrap();
    assert!(created);
    // Even when the price changed and the retry comes from the offline queue.
    set_price(&db, 25000).await;
    let mut retry = order("a-1");
    retry.offline = true;
    let (second, created) = save_order(&db, retry).await.unwrap();
    assert!(!created);
    assert_eq!((first.id, first.created_at), (second.id, second.created_at));
    assert_eq!((count(&db, "orders").await, count(&db, "order_lines").await), (1, 1));
}

#[tokio::test]
async fn same_id_with_different_content_is_refused() {
    let db = shop().await;
    save_order(&db, order("a-1")).await.unwrap();
    let mut other = order("a-1");
    other.lines[0].qty = 2;
    assert!(save_order(&db, other).await.unwrap_err().contains("sudah dipakai"));
}

#[tokio::test]
async fn live_order_with_outdated_price_is_refused() {
    let db = shop().await;
    set_price(&db, 25000).await;
    assert!(save_order(&db, order("a-1")).await.unwrap_err().contains("sudah berubah"));
    assert_eq!(count(&db, "orders").await, 0);
}

#[tokio::test]
async fn offline_order_keeps_receipt_price_and_time() {
    let db = shop().await;
    set_price(&db, 25000).await;
    let sold = chrono::Local::now() - chrono::Duration::days(2);
    let mut body = order("a-1");
    body.offline = true;
    // Browsers send UTC.
    body.created_at = Some(sold.with_timezone(&chrono::Utc).to_rfc3339());
    let (saved, _) = save_order(&db, body).await.unwrap();
    assert_eq!(saved.total, 18000);
    assert_eq!(saved.created_at, sold.to_rfc3339());
}

#[tokio::test]
async fn offline_order_from_a_fast_clock_is_not_in_the_future() {
    let db = shop().await;
    let mut body = order("a-1");
    body.offline = true;
    body.created_at = Some("2999-01-01T00:00:00Z".into());
    let (saved, _) = save_order(&db, body).await.unwrap();
    let t = chrono::DateTime::parse_from_rfc3339(&saved.created_at).unwrap();
    assert!(t <= chrono::Local::now());
}

#[tokio::test]
async fn invalid_orders_are_refused() {
    let db = shop().await;
    let cases: [fn(&mut CreateOrder); 6] = [
        |o| o.paid = Some(5000),
        |o| o.payment = "kasbon".into(),
        |o| o.lines.clear(),
        |o| o.lines[0].qty = 0,
        |o| o.lines[0].unit_price = -1,
        |o| o.lines[0].qty = i64::MAX,
    ];
    for (i, change) in cases.iter().enumerate() {
        let mut body = order("a-1");
        change(&mut body);
        let res = save_order(&db, body).await;
        assert!(res.is_err(), "case {i}: {res:?}");
    }
    assert_eq!(count(&db, "orders").await, 0);
}

#[tokio::test]
async fn invalid_items_are_refused() {
    let db = shop().await;
    for (name, price, cat, unit) in [
        ("  ", 1000, "minuman", "pcs"),
        ("Teh", -1, "minuman", "pcs"),
        ("Teh", 1000, "tidak-ada", "pcs"),
        ("Teh", 1000, "minuman", "lusin"),
    ] {
        let body = CreateItem {
            name: name.into(),
            price,
            category_id: cat.into(),
            unit: unit.into(),
            is_service: false,
            pinned: false,
        };
        assert!(check_item(&db, &body).await.is_err());
    }
}

#[tokio::test]
async fn new_database_has_no_sample_data_and_deleted_items_stay_deleted() {
    let db = empty_db().await;
    setup(&db).await.unwrap();
    assert_eq!((count(&db, "items").await, count(&db, "orders").await), (0, 0));

    let db = shop().await;
    sqlx::query("DELETE FROM items").execute(&db).await.unwrap();
    setup(&db).await.unwrap();
    assert_eq!((count(&db, "items").await, count(&db, "orders").await), (0, 0));
}

#[tokio::test]
async fn upgrade_removes_only_sample_orders_and_keeps_real_ones() {
    let db = shop().await;
    // Back to the old layout, with one sample order and one real order.
    for sql in [
        "ALTER TABLE orders DROP COLUMN paid",
        "PRAGMA user_version = 0",
        "INSERT INTO orders (id,total,created_at) VALUES ('o-1',96000,'2026-08-24 09:00:00')",
        "INSERT INTO order_lines (id,order_id,item_id,name,unit,qty,unit_price) \
         VALUES ('ol-1','o-1','kopi','Kopi','pcs',1,96000)",
        "INSERT INTO orders (id,total,created_at) VALUES ('real',18000,'2026-08-30T23:30:00+00:00')",
        "INSERT INTO order_lines (id,order_id,item_id,name,unit,qty,unit_price) \
         VALUES ('x','real','kopi','Kopi','pcs',1,18000)",
    ] {
        sqlx::query(sql).execute(&db).await.unwrap();
    }
    setup(&db).await.unwrap();

    let rows: Vec<(String, String)> = sqlx::query_as("SELECT id, created_at FROM orders")
        .fetch_all(&db)
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!((rows[0].0.as_str(), count(&db, "order_lines").await), ("real", 1));
    let expected = chrono::DateTime::parse_from_rfc3339("2026-08-30T23:30:00+00:00")
        .unwrap()
        .with_timezone(&chrono::Local);
    let stored = chrono::DateTime::parse_from_rfc3339(&rows[0].1).unwrap();
    assert_eq!(stored, expected);
    assert_eq!(rows[0].1[..10], expected.to_rfc3339()[..10]);
    save_order(&db, order("a-1")).await.unwrap();
}

#[tokio::test]
async fn weekly_report_covers_seven_full_local_days() {
    let db = shop().await;
    let midnight = chrono::Local::now().format("%Y-%m-%d").to_string();
    let today = chrono::NaiveDate::parse_from_str(&midnight, "%Y-%m-%d").unwrap();
    for ago in [0, 6, 7] {
        let day = today - chrono::Duration::days(ago);
        sqlx::query("INSERT INTO orders (id,total,created_at) VALUES (?,1000,?)")
            .bind(format!("d{ago}"))
            .bind(format!("{day}T00:00:01+07:00"))
            .execute(&db)
            .await
            .unwrap();
    }
    let rows = last_seven_days(&db).await.unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].date, (today - chrono::Duration::days(6)).to_string());
}
