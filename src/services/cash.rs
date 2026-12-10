use rust_decimal::Decimal;
use serde::Deserialize;
use serde_json::json;
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use crate::{
    audit,
    auth::AuthUser,
    error::{AppError, AppResult},
    state::AppState,
};

#[derive(sqlx::FromRow)]
pub struct OpenSession {
    pub id: Uuid,
    pub opened_at: String,
    pub opening_amount: Decimal,
    pub opened_by: Option<String>,
}

pub async fn current_session(db: &sqlx::PgPool) -> sqlx::Result<Option<OpenSession>> {
    sqlx::query_as(
        r#"
        select c.id,
               to_char(c.opened_at, 'DD/MM/YYYY HH24:MI') as opened_at,
               c.opening_amount,
               u.full_name as opened_by
        from cash_sessions c
        left join users u on u.id = c.opened_by
        where c.status = 'open'
        "#,
    )
    .fetch_optional(db)
    .await
}

pub async fn open_session(
    state: &AppState,
    user: &AuthUser,
    opening_amount: Decimal,
    notes: &str,
) -> AppResult<Uuid> {
    if opening_amount < Decimal::ZERO {
        return Err(AppError::bad("El fondo inicial no puede ser negativo."));
    }

    let mut tx = state.db.begin().await?;
    let exists: Option<Uuid> =
        sqlx::query_scalar("select id from cash_sessions where status = 'open' for update")
            .fetch_optional(&mut *tx)
            .await?;
    if exists.is_some() {
        return Err(AppError::bad("Ya hay una caja abierta."));
    }

    let id: Uuid = sqlx::query_scalar(
        "insert into cash_sessions (opened_by, opening_amount, notes)
         values ($1, $2, $3) returning id",
    )
    .bind(user.id)
    .bind(opening_amount)
    .bind(non_empty(notes))
    .fetch_one(&mut *tx)
    .await?;

    audit::log_tx(
        &mut tx,
        Some(user),
        "caja.abierta",
        "cash_session",
        id,
        json!({ "fondo": opening_amount.to_string() }),
    )
    .await?;
    tx.commit().await?;
    Ok(id)
}

#[derive(sqlx::FromRow)]
pub struct SessionSummary {
    pub id: Uuid,
    pub opened_at: String,
    pub opened_by: Option<String>,
    pub opening_amount: Decimal,
    pub cash_sales: Decimal,
    pub card_sales: Decimal,
    pub transfer_sales: Decimal,
    pub mobile_sales: Decimal,
    pub other_sales: Decimal,
    pub total_sales: Decimal,
    pub payment_count: i64,
}

pub async fn session_summary(db: &sqlx::PgPool, session_id: Uuid) -> sqlx::Result<SessionSummary> {
    sqlx::query_as(
        r#"
        select c.id,
               to_char(c.opened_at, 'DD/MM/YYYY HH24:MI') as opened_at,
               u.full_name as opened_by,
               c.opening_amount,
               coalesce(sum(p.amount) filter (where p.method = 'cash'), 0) as cash_sales,
               coalesce(sum(p.amount) filter (where p.method = 'card'), 0) as card_sales,
               coalesce(sum(p.amount) filter (where p.method = 'transfer'), 0) as transfer_sales,
               coalesce(sum(p.amount) filter (where p.method = 'mobile_payment'), 0) as mobile_sales,
               coalesce(sum(p.amount) filter (where p.method = 'other'), 0) as other_sales,
               coalesce(sum(p.amount), 0) as total_sales,
               count(p.id) as payment_count
        from cash_sessions c
        left join users u on u.id = c.opened_by
        left join payments p on p.cash_session_id = c.id and p.status = 'paid'
        where c.id = $1
        group by c.id, u.full_name
        "#,
    )
    .bind(session_id)
    .fetch_one(db)
    .await
}

pub async fn close_session(
    state: &AppState,
    user: &AuthUser,
    counted_amount: Decimal,
    notes: &str,
) -> AppResult<Uuid> {
    if counted_amount < Decimal::ZERO {
        return Err(AppError::bad("El monto contado no puede ser negativo."));
    }

    let mut tx = state.db.begin().await?;
    let session: Option<(Uuid, Decimal)> = sqlx::query_as(
        "select id, opening_amount from cash_sessions where status = 'open' for update",
    )
    .fetch_optional(&mut *tx)
    .await?;
    let Some((session_id, opening_amount)) = session else {
        return Err(AppError::bad("No hay ninguna caja abierta."));
    };

    let cash_sales: Decimal = sqlx::query_scalar(
        "select coalesce(sum(amount), 0) from payments
         where cash_session_id = $1 and status = 'paid' and method = 'cash'",
    )
    .bind(session_id)
    .fetch_one(&mut *tx)
    .await?;

    let expected = (opening_amount + cash_sales).round_dp(2);
    let difference = (counted_amount - expected).round_dp(2);

    sqlx::query(
        "update cash_sessions
         set status = 'closed', closed_by = $2, closed_at = now(),
             counted_amount = $3, expected_amount = $4, difference = $5, notes = coalesce($6, notes)
         where id = $1",
    )
    .bind(session_id)
    .bind(user.id)
    .bind(counted_amount)
    .bind(expected)
    .bind(difference)
    .bind(non_empty(notes))
    .execute(&mut *tx)
    .await?;

    audit::log_tx(
        &mut tx,
        Some(user),
        "caja.cerrada",
        "cash_session",
        session_id,
        json!({
            "esperado": expected.to_string(),
            "contado": counted_amount.to_string(),
            "diferencia": difference.to_string()
        }),
    )
    .await?;

    tx.commit().await?;
    Ok(session_id)
}

fn non_empty(value: &str) -> Option<&str> {
    let v = value.trim();
    if v.is_empty() { None } else { Some(v) }
}

pub async fn pay_order(
    state: &AppState,
    user: &AuthUser,
    order_id: Uuid,
    method: &str,
    reference: &str,
) -> AppResult<()> {
    const METHODS: [&str; 5] = ["cash", "card", "transfer", "mobile_payment", "other"];
    if !METHODS.contains(&method) {
        return Err(AppError::bad("Método de pago inválido."));
    }

    let mut tx = state.db.begin().await?;

    #[derive(sqlx::FromRow)]
    struct OrderRow {
        number: i64,
        status: String,
        total: Decimal,
        table_number: i32,
    }

    let order: Option<OrderRow> = sqlx::query_as(
        r#"
        select o.number, o.status, o.total, t.number as table_number
        from orders o join dining_tables t on t.id = o.table_id
        where o.id = $1 for update of o
        "#,
    )
    .bind(order_id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(order) = order else {
        return Err(AppError::NotFound("la comanda"));
    };
    if order.status == "paid" {
        return Err(AppError::bad("Esta comanda ya fue pagada."));
    }
    if order.status == "cancelled" {
        return Err(AppError::bad("No se puede cobrar una comanda cancelada."));
    }
    let total = order.total.round_dp(2);
    if total <= Decimal::ZERO {
        return Err(AppError::bad("La comanda no tiene monto a cobrar."));
    }

    let session_id: Option<Uuid> =
        sqlx::query_scalar("select id from cash_sessions where status = 'open' for update")
            .fetch_optional(&mut *tx)
            .await?;
    let Some(session_id) = session_id else {
        return Err(AppError::bad(
            "Debes abrir la caja antes de registrar pagos.",
        ));
    };

    let payment_id: Uuid = sqlx::query_scalar(
        "insert into payments (order_id, cash_session_id, amount, method, reference, processed_by)
         values ($1, $2, $3, $4, $5, $6) returning id",
    )
    .bind(order_id)
    .bind(session_id)
    .bind(total)
    .bind(method)
    .bind(non_empty(reference))
    .bind(user.id)
    .fetch_one(&mut *tx)
    .await?;

    sqlx::query(
        "insert into cash_movements (cash_session_id, kind, amount, method, reference_type, reference_id, created_by)
         values ($1, 'sale', $2, $3, 'payment', $4, $5)",
    )
    .bind(session_id)
    .bind(total)
    .bind(method)
    .bind(payment_id)
    .bind(user.id)
    .execute(&mut *tx)
    .await?;

    sqlx::query(
        "update orders set status = 'paid', paid_at = now(), updated_at = now() where id = $1",
    )
    .bind(order_id)
    .execute(&mut *tx)
    .await?;

    audit::log_tx(
        &mut tx,
        Some(user),
        "comanda.pagada",
        "order",
        order_id,
        json!({
            "number": order.number,
            "mesa": order.table_number,
            "monto": total.to_string(),
            "metodo": method
        }),
    )
    .await?;

    tx.commit().await?;
    Ok(())
}

pub async fn payment_methods() -> Vec<(&'static str, &'static str)> {
    vec![
        ("cash", "Efectivo"),
        ("card", "Tarjeta"),
        ("transfer", "Transferencia"),
        ("mobile_payment", "Pago móvil"),
        ("other", "Otro"),
    ]
}

#[derive(Deserialize)]
pub struct PayForm {
    #[serde(default)]
    pub csrf: String,
    pub method: String,
    #[serde(default)]
    pub reference: String,
}

#[allow(dead_code)]
pub async fn expire_open_session(tx: &mut Transaction<'_, Postgres>, id: Uuid) -> sqlx::Result<()> {
    sqlx::query("update cash_sessions set status = 'closed', closed_at = now() where id = $1")
        .bind(id)
        .execute(&mut **tx)
        .await?;
    Ok(())
}
