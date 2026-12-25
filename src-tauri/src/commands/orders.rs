use crate::models::{
    CreateOrder, Order, OrderDetail, OrderLine, PaymentSummary, TodayStats, MAX_PRICE, MAX_QTY,
};
use sqlx::{Row, SqlitePool};
use tauri::State;
use uuid::Uuid;

fn uid() -> String {
    Uuid::new_v4().to_string()
}

#[tauri::command]
pub async fn create_order(db: State<'_, SqlitePool>, order: CreateOrder) -> Result<Order, String> {
    save_order(&db, order).await.map(|(saved, _)| saved)
}

async fn find_order(db: &SqlitePool, id: &str) -> Result<Option<Order>, String> {
    sqlx::query_as::<_, Order>(
        "SELECT id, total, status, payment, note, created_at, paid FROM orders WHERE id = ?",
    )
    .bind(id)
    .fetch_optional(db)
    .await
    .map_err(|e| e.to_string())
}

/// An order with this id is already stored: the cashier screen is retrying.
fn already_saved(order: Order, total: i64) -> Result<(Order, bool), String> {
    if order.total != total {
        return Err("Nomor order sudah dipakai order lain".into());
    }
    Ok((order, false))
}

/// Validate and store an order. Returns the order and whether it was newly created.
pub async fn save_order(db: &SqlitePool, body: CreateOrder) -> Result<(Order, bool), String> {
    let bad = |msg: &str| Err(msg.to_string());

    if body.lines.is_empty() {
        return bad("Keranjang kosong");
    }
    if !["tunai", "qris", "transfer"].contains(&body.payment.as_str()) {
        return bad("Metode pembayaran tidak valid");
    }
    let mut total: i64 = 0;
    for line in &body.lines {
        if !(1..=MAX_QTY).contains(&line.qty) {
            return bad("Jumlah barang tidak valid");
        }
        if !(0..=MAX_PRICE).contains(&line.unit_price) {
            return bad("Harga barang tidak valid");
        }
        total += line.qty * line.unit_price;
    }

    let order_id = match body.id {
        Some(id) => {
            let ok = (1..=64).contains(&id.len())
                && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
            if !ok {
                return bad("Nomor order tidak valid");
            }
            // Before the price check: a retry must succeed even if prices changed since.
            if let Some(order) = find_order(db, &id).await? {
                return already_saved(order, total);
            }
            id
        }
        None => uid(),
    };

    // A live sale must match the catalog, otherwise the receipt and the books differ.
    // An offline sale is already done, so its receipt is the truth.
    if !body.offline {
        for line in &body.lines {
            let price: Option<i64> = sqlx::query_scalar("SELECT price FROM items WHERE id = ?")
                .bind(&line.item_id)
                .fetch_optional(db)
                .await
                .map_err(|e| e.to_string())?;
            if price.is_some_and(|p| p != line.unit_price) {
                return Err(format!(
                    "Harga {} sudah berubah. Cek total, lalu bayar lagi.",
                    line.name
                ));
            }
        }
    }

    let paid = if body.payment == "tunai" { body.paid } else { None };
    if paid.is_some_and(|p| p < total) {
        return bad("Uang diterima kurang dari total");
    }

    let now = chrono::Local::now();
    let created_at = match body.created_at.filter(|_| body.offline) {
        Some(s) => match chrono::DateTime::parse_from_rfc3339(&s) {
            // A device clock running ahead must not put sales in the future.
            Ok(t) => t.with_timezone(&chrono::Local).min(now),
            Err(_) => return bad("Waktu transaksi tidak valid"),
        },
        None => now,
    }
    .to_rfc3339();

    let mut tx = db.begin().await.map_err(|e| e.to_string())?;
    let inserted = sqlx::query(
        "INSERT INTO orders (id, total, status, payment, note, created_at, paid) \
         VALUES (?,?,'paid',?,?,?,?) ON CONFLICT(id) DO NOTHING",
    )
    .bind(&order_id)
    .bind(total)
    .bind(&body.payment)
    .bind(&body.note)
    .bind(&created_at)
    .bind(paid)
    .execute(&mut *tx)
    .await
    .map_err(|e| e.to_string())?
    .rows_affected();

    if inserted == 0 {
        // The same order arrived twice at the same moment.
        tx.rollback().await.map_err(|e| e.to_string())?;
        let order = find_order(db, &order_id).await?.ok_or("Order tidak ditemukan")?;
        return already_saved(order, total);
    }

    for line in &body.lines {
        sqlx::query(
            "INSERT INTO order_lines \
             (id, order_id, item_id, name, unit, qty, unit_price, note) \
             VALUES (?,?,?,?,?,?,?,?)",
        )
        .bind(uid())
        .bind(&order_id)
        .bind(&line.item_id)
        .bind(&line.name)
        .bind(&line.unit)
        .bind(line.qty)
        .bind(line.unit_price)
        .bind(&line.note)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
    }
    tx.commit().await.map_err(|e| e.to_string())?;

    let order = Order {
        id: order_id,
        total,
        status: "paid".into(),
        payment: body.payment,
        note: body.note,
        created_at,
        paid,
    };
    Ok((order, true))
}

#[tauri::command]
pub async fn list_orders(db: State<'_, SqlitePool>) -> Result<Vec<Order>, String> {
    sqlx::query_as::<_, Order>(
        "SELECT id, total, status, payment, note, created_at, paid FROM orders ORDER BY created_at DESC",
    )
    .fetch_all(&*db)
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn get_order(db: State<'_, SqlitePool>, id: String) -> Result<OrderDetail, String> {
    let order = find_order(&db, &id).await?.ok_or("Order tidak ditemukan")?;

    let lines = sqlx::query_as::<_, OrderLine>(
        "SELECT id, order_id, item_id, name, unit, qty, unit_price, note FROM order_lines WHERE order_id = ?",
    )
    .bind(&id)
    .fetch_all(&*db)
    .await
    .map_err(|e| e.to_string())?;

    Ok(OrderDetail {
        id: order.id,
        total: order.total,
        status: order.status,
        payment: order.payment,
        note: order.note,
        created_at: order.created_at,
        lines,
    })
}

#[tauri::command]
pub async fn orders_today(db: State<'_, SqlitePool>) -> Result<TodayStats, String> {
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    let yesterday = (chrono::Local::now() - chrono::Duration::days(1))
        .format("%Y-%m-%d")
        .to_string();

    let rows = sqlx::query(
        "SELECT substr(created_at,1,10) AS day, SUM(total) AS omzet, COUNT(*) AS cnt \
         FROM orders WHERE substr(created_at,1,10) IN (?,?) \
         GROUP BY day",
    )
    .bind(&today)
    .bind(&yesterday)
    .fetch_all(&*db)
    .await
    .map_err(|e| e.to_string())?;

    let mut omzet: i64 = 0;
    let mut count: i64 = 0;
    let mut omzet_yesterday: i64 = 0;
    for r in &rows {
        let day: String = r.get("day");
        if day == today {
            omzet = r.get("omzet");
            count = r.get("cnt");
        } else {
            omzet_yesterday = r.get("omzet");
        }
    }

    let top: Option<String> = sqlx::query(
        "SELECT ol.name AS name, SUM(ol.qty) AS q \
         FROM order_lines ol \
         JOIN orders o ON o.id = ol.order_id \
         WHERE substr(o.created_at,1,10) = ? \
         GROUP BY ol.name ORDER BY q DESC LIMIT 1",
    )
    .bind(&today)
    .fetch_optional(&*db)
    .await
    .map_err(|e| e.to_string())?
    .map(|r| r.get::<String, _>("name"));

    let pay_rows = sqlx::query(
        "SELECT payment, SUM(total) AS sum \
         FROM orders WHERE substr(created_at,1,10) = ? \
         GROUP BY payment",
    )
    .bind(&today)
    .fetch_all(&*db)
    .await
    .map_err(|e| e.to_string())?;

    let mut tunai: i64 = 0;
    let mut qris: i64 = 0;
    let mut transfer: i64 = 0;

    for r in &pay_rows {
        let p: String = r.get("payment");
        let s: i64 = r.get("sum");
        match p.to_lowercase().as_str() {
            "tunai" => tunai = s,
            "qris" => qris = s,
            "transfer" => transfer = s,
            _ => {}
        }
    }

    Ok(TodayStats {
        omzet,
        count,
        omzet_yesterday,
        top_item: top.unwrap_or_else(|| "-".into()),
        payments: PaymentSummary {
            tunai,
            qris,
            transfer,
        },
    })
}
