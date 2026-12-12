use askama::Template;
use axum::{extract::State, http::Uri, response::Redirect};
use rust_decimal::Decimal;

use crate::{
    auth::AuthUser,
    error::{AppError, AppResult},
    format::money,
    state::AppState,
    web::{base, render},
};

#[derive(Template)]
#[template(path = "dashboard.html")]
struct DashboardTemplate {
    base: crate::web::PageBase,
    sales_today: String,
    orders_today: i64,
    active_orders: i64,
    occupied_tables: i64,
    total_tables: i64,
    low_stock: i64,
    pending_requisitions: i64,
    kitchen_pending: i64,
    recent_orders: Vec<RecentOrder>,
    low_stock_items: Vec<LowStockItem>,
    today: String,
}

struct RecentOrder {
    id: String,
    number: i64,
    table_number: i32,
    customer: String,
    status: String,
    total: String,
    time: String,
    is_modified: bool,
}

struct LowStockItem {
    name: String,
    quantity: String,
    min_quantity: String,
    unit: String,
}

#[derive(sqlx::FromRow)]
struct Kpis {
    sales_today: Decimal,
    orders_today: i64,
    active_orders: i64,
    occupied_tables: i64,
    total_tables: i64,
    low_stock: i64,
    pending_requisitions: i64,
    kitchen_pending: i64,
}

#[derive(sqlx::FromRow)]
struct RecentRow {
    id: uuid::Uuid,
    number: i64,
    table_number: i32,
    customer: String,
    status: String,
    total: Decimal,
    time: String,
    is_modified: bool,
}

#[derive(sqlx::FromRow)]
struct LowStockRow {
    name: String,
    quantity: Decimal,
    min_quantity: Decimal,
    unit: String,
}

pub async fn index(
    State(state): State<AppState>,
    user: AuthUser,
    uri: Uri,
) -> AppResult<axum::response::Response> {
    if !user.can_view_dashboard() {
        let home = user.home();
        if home == "/" {
            return Err(AppError::Forbidden);
        }
        return Ok(Redirect::to(home).into_response());
    }

    let settings = state.settings_snapshot().await;
    let base = base(&user, &settings, "inicio", &uri);

    let kpis: Kpis = sqlx::query_as(
        r#"
        select
            (select coalesce(sum(amount), 0) from payments
             where status = 'paid' and paid_at >= current_date) as sales_today,
            (select count(*) from orders
             where created_at >= current_date and status <> 'cancelled') as orders_today,
            (select count(*) from orders
             where status not in ('paid', 'cancelled')) as active_orders,
            (select count(distinct table_id) from orders
             where status in ('confirmed', 'preparing', 'ready', 'served', 'payment_pending')) as occupied_tables,
            (select count(*) from dining_tables where active) as total_tables,
            (select count(*) from stocks s join products p on p.id = s.product_id
             where p.active and s.min_quantity > 0 and s.quantity <= s.min_quantity) as low_stock,
            (select count(*) from requisitions where status = 'pending') as pending_requisitions,
            (select count(*) from orders where status in ('confirmed', 'preparing')) as kitchen_pending
        "#,
    )
    .fetch_one(&state.db)
    .await?;

    let recent: Vec<RecentRow> = sqlx::query_as(
        r#"
        select o.id, o.number, t.number as table_number,
               o.customer_first_name || ' ' || o.customer_last_name as customer,
               o.status, o.total,
               to_char(o.created_at, 'HH24:MI') as time,
               o.is_modified
        from orders o join dining_tables t on t.id = o.table_id
        order by o.created_at desc limit 8
        "#,
    )
    .fetch_all(&state.db)
    .await?;

    let low: Vec<LowStockRow> = sqlx::query_as(
        r#"
        select p.name, s.quantity, s.min_quantity, p.unit
        from stocks s join products p on p.id = s.product_id
        where p.active and s.min_quantity > 0 and s.quantity <= s.min_quantity
        order by (s.quantity - s.min_quantity) asc limit 6
        "#,
    )
    .fetch_all(&state.db)
    .await?;

    let recent_orders = recent
        .into_iter()
        .map(|r| RecentOrder {
            id: r.id.to_string(),
            number: r.number,
            table_number: r.table_number,
            customer: r.customer,
            status: r.status,
            total: money(r.total),
            time: r.time,
            is_modified: r.is_modified,
        })
        .collect();

    let low_stock_items = low
        .into_iter()
        .map(|r| LowStockItem {
            name: r.name,
            quantity: crate::format::qty(r.quantity),
            min_quantity: crate::format::qty(r.min_quantity),
            unit: r.unit,
        })
        .collect();

    Ok(render(DashboardTemplate {
        base,
        sales_today: money(kpis.sales_today),
        orders_today: kpis.orders_today,
        active_orders: kpis.active_orders,
        occupied_tables: kpis.occupied_tables,
        total_tables: kpis.total_tables,
        low_stock: kpis.low_stock,
        pending_requisitions: kpis.pending_requisitions,
        kitchen_pending: kpis.kitchen_pending,
        recent_orders,
        low_stock_items,
        today: crate::format::today_label(),
    })?
    .into_response())
}

use axum::response::IntoResponse;
