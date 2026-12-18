use askama::Template;
use axum::{
    Form,
    extract::{Path, Query, State},
    http::{HeaderMap, Uri},
    response::{Html, IntoResponse, Redirect, Response},
};
use rust_decimal::Decimal;
use serde::Deserialize;
use uuid::Uuid;

use crate::{
    audit,
    auth::AuthUser,
    error::{AppError, AppResult},
    format::{money, parse_decimal, qty},
    services::cash,
    state::AppState,
    web::{PageBase, base, hx_redirect, is_hx, ok_redirect, query_map, render},
};

fn method_label(method: &str) -> &'static str {
    match method {
        "cash" => "Efectivo",
        "card" => "Tarjeta",
        "transfer" => "Transferencia",
        "mobile_payment" => "Pago móvil",
        _ => "Otro",
    }
}

// ---------------------------------------------------------------------------
// Caja
// ---------------------------------------------------------------------------
#[derive(Template)]
#[template(path = "payments/cash.html")]
struct CashTemplate {
    base: PageBase,
    has_session: bool,
    session_id: String,
    opened_at: String,
    opened_by: String,
    opening_amount: String,
    cash_sales: String,
    card_sales: String,
    transfer_sales: String,
    mobile_sales: String,
    other_sales: String,
    total_sales: String,
    payment_count: i64,
    expected_cash: String,
    payments: Vec<PaymentRow>,
    currency: String,
}

struct PaymentRow {
    id: String,
    order_id: String,
    order_number: i64,
    table_number: i32,
    customer: String,
    amount: String,
    method: String,
    method_label: String,
    reference: String,
    cashier: String,
    time: String,
    status: String,
}

#[derive(sqlx::FromRow)]
struct PaymentDb {
    id: Uuid,
    order_id: Uuid,
    order_number: i64,
    table_number: i32,
    customer: String,
    amount: Decimal,
    method: String,
    reference: String,
    cashier: String,
    time: String,
    status: String,
}

async fn payments_for_session(db: &sqlx::PgPool, session_id: Uuid) -> sqlx::Result<Vec<PaymentDb>> {
    sqlx::query_as(
        r#"
        select p.id, p.order_id, o.number as order_number, t.number as table_number,
               o.customer_first_name || ' ' || o.customer_last_name as customer,
               p.amount, p.method, coalesce(p.reference,'') as reference,
               coalesce(u.full_name,'—') as cashier,
               to_char(p.paid_at, 'HH24:MI') as time, p.status
        from payments p
        join orders o on o.id = p.order_id
        join dining_tables t on t.id = o.table_id
        left join users u on u.id = p.processed_by
        where p.cash_session_id = $1
        order by p.paid_at desc
        "#,
    )
    .bind(session_id)
    .fetch_all(db)
    .await
}

fn map_payment(p: PaymentDb) -> PaymentRow {
    PaymentRow {
        id: p.id.to_string(),
        order_id: p.order_id.to_string(),
        order_number: p.order_number,
        table_number: p.table_number,
        customer: p.customer,
        amount: money(p.amount),
        method_label: method_label(&p.method).to_string(),
        method: p.method,
        reference: p.reference,
        cashier: p.cashier,
        time: p.time,
        status: p.status,
    }
}

pub async fn cash_page(
    State(state): State<AppState>,
    user: AuthUser,
    uri: Uri,
) -> AppResult<Html<String>> {
    user.require(user.can_manage_payments())?;
    let settings = state.settings_snapshot().await;
    let base = base(&user, &settings, "caja", &uri);

    let session = cash::current_session(&state.db).await?;
    let Some(session) = session else {
        return render(CashTemplate {
            base,
            has_session: false,
            session_id: String::new(),
            opened_at: String::new(),
            opened_by: String::new(),
            opening_amount: money(Decimal::ZERO),
            cash_sales: money(Decimal::ZERO),
            card_sales: money(Decimal::ZERO),
            transfer_sales: money(Decimal::ZERO),
            mobile_sales: money(Decimal::ZERO),
            other_sales: money(Decimal::ZERO),
            total_sales: money(Decimal::ZERO),
            payment_count: 0,
            expected_cash: money(Decimal::ZERO),
            payments: Vec::new(),
            currency: settings.currency_symbol,
        });
    };

    let summary = cash::session_summary(&state.db, session.id).await?;
    let payments = payments_for_session(&state.db, session.id).await?;
    let expected = summary.opening_amount + summary.cash_sales;

    render(CashTemplate {
        base,
        has_session: true,
        session_id: session.id.to_string(),
        opened_at: summary.opened_at,
        opened_by: summary.opened_by.unwrap_or_else(|| "—".into()),
        opening_amount: money(summary.opening_amount),
        cash_sales: money(summary.cash_sales),
        card_sales: money(summary.card_sales),
        transfer_sales: money(summary.transfer_sales),
        mobile_sales: money(summary.mobile_sales),
        other_sales: money(summary.other_sales),
        total_sales: money(summary.total_sales),
        payment_count: summary.payment_count,
        expected_cash: money(expected),
        payments: payments.into_iter().map(map_payment).collect(),
        currency: settings.currency_symbol,
    })
}

#[derive(Deserialize)]
pub struct CashOpenForm {
    #[serde(default)]
    pub csrf: String,
    #[serde(default)]
    pub opening_amount: String,
    #[serde(default)]
    pub notes: String,
}

pub async fn cash_open(
    State(state): State<AppState>,
    user: AuthUser,
    Form(form): Form<CashOpenForm>,
) -> AppResult<Response> {
    user.require(user.can_manage_payments())?;
    user.check_csrf(&form.csrf)?;
    let amount = if form.opening_amount.trim().is_empty() {
        Decimal::ZERO
    } else {
        parse_decimal(&form.opening_amount).map_err(AppError::bad)?
    };
    cash::open_session(&state, &user, amount, &form.notes).await?;
    Ok(ok_redirect("/caja", "Caja abierta.").into_response())
}

#[derive(Deserialize)]
pub struct CashCloseForm {
    #[serde(default)]
    pub csrf: String,
    #[serde(default)]
    pub counted_amount: String,
    #[serde(default)]
    pub notes: String,
}

pub async fn cash_close(
    State(state): State<AppState>,
    user: AuthUser,
    Form(form): Form<CashCloseForm>,
) -> AppResult<Response> {
    user.require(user.can_manage_payments())?;
    user.check_csrf(&form.csrf)?;
    let counted = parse_decimal(&form.counted_amount).map_err(AppError::bad)?;
    cash::close_session(&state, &user, counted, &form.notes).await?;
    Ok(ok_redirect("/caja/historial", "Caja cerrada correctamente.").into_response())
}

// ---------------------------------------------------------------------------
// Historial de pagos
// ---------------------------------------------------------------------------
#[derive(Template)]
#[template(path = "payments/history.html")]
struct HistoryTemplate {
    base: PageBase,
    payments: Vec<PaymentRow>,
    total: String,
    count: i64,
    q: String,
    currency: String,
}

pub async fn history(
    State(state): State<AppState>,
    user: AuthUser,
    uri: Uri,
) -> AppResult<Html<String>> {
    user.require(user.can_manage_payments())?;
    let settings = state.settings_snapshot().await;
    let base = base(&user, &settings, "pagos", &uri);
    let params = query_map(&uri);
    let q = params.get("q").cloned().unwrap_or_default();

    let rows: Vec<PaymentDb> = sqlx::query_as(
        r#"
        select p.id, p.order_id, o.number as order_number, t.number as table_number,
               o.customer_first_name || ' ' || o.customer_last_name as customer,
               p.amount, p.method, coalesce(p.reference,'') as reference,
               coalesce(u.full_name,'—') as cashier,
               to_char(p.paid_at, 'DD/MM/YYYY HH24:MI') as time, p.status
        from payments p
        join orders o on o.id = p.order_id
        join dining_tables t on t.id = o.table_id
        left join users u on u.id = p.processed_by
        where ($1 = '' or o.customer_first_name ilike '%' || $1 || '%'
               or o.customer_last_name ilike '%' || $1 || '%'
               or cast(o.number as text) = $1)
        order by p.paid_at desc limit 200
        "#,
    )
    .bind(&q)
    .fetch_all(&state.db)
    .await?;

    let total: Decimal = rows
        .iter()
        .filter(|p| p.status == "paid")
        .map(|p| p.amount)
        .sum();

    render(HistoryTemplate {
        base,
        count: rows.len() as i64,
        payments: rows.into_iter().map(map_payment).collect(),
        total: money(total),
        q,
        currency: settings.currency_symbol,
    })
}

#[derive(sqlx::FromRow)]
struct PaymentDetailDb {
    id: Uuid,
    order_id: Uuid,
    order_number: i64,
    table_number: i32,
    customer: String,
    amount: Decimal,
    method: String,
    reference: String,
    cashier: String,
    time: String,
    status: String,
    notes: String,
}

#[derive(Template)]
#[template(path = "payments/detail.html")]
struct PaymentDetailTemplate {
    base: PageBase,
    payment: PaymentRow,
    order_total: String,
    notes: String,
    session_opened: String,
    currency: String,
}

pub async fn payment_detail(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    uri: Uri,
) -> AppResult<Html<String>> {
    user.require(user.can_manage_payments())?;
    let settings = state.settings_snapshot().await;
    let base = base(&user, &settings, "pagos", &uri);

    let row: Option<PaymentDetailDb> = sqlx::query_as(
        r#"
        select p.id, p.order_id, o.number as order_number, t.number as table_number,
               o.customer_first_name || ' ' || o.customer_last_name as customer,
               p.amount, p.method, coalesce(p.reference,'') as reference,
               coalesce(u.full_name,'—') as cashier,
               to_char(p.paid_at, 'DD/MM/YYYY HH24:MI') as time, p.status,
               coalesce(p.notes,'') as notes
        from payments p
        join orders o on o.id = p.order_id
        join dining_tables t on t.id = o.table_id
        left join users u on u.id = p.processed_by
        where p.id = $1
        "#,
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await?;
    let Some(row) = row else {
        return Err(AppError::NotFound("el pago"));
    };

    let (order_total,): (Decimal,) = sqlx::query_as("select total from orders where id = $1")
        .bind(row.order_id)
        .fetch_one(&state.db)
        .await?;

    let session_opened: Option<String> = sqlx::query_scalar(
        "select to_char(c.opened_at, 'DD/MM/YYYY HH24:MI')
         from cash_sessions c join payments p on p.cash_session_id = c.id
         where p.id = $1",
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await?;

    render(PaymentDetailTemplate {
        base,
        payment: map_payment(PaymentDb {
            id: row.id,
            order_id: row.order_id,
            order_number: row.order_number,
            table_number: row.table_number,
            customer: row.customer,
            amount: row.amount,
            method: row.method,
            reference: row.reference,
            cashier: row.cashier,
            time: row.time,
            status: row.status,
        }),
        order_total: money(order_total),
        notes: row.notes,
        session_opened: session_opened.unwrap_or_default(),
        currency: settings.currency_symbol,
    })
}

// ---------------------------------------------------------------------------
// Cobro de comanda
// ---------------------------------------------------------------------------
#[derive(Deserialize, Default)]
pub struct ModalQuery {
    #[serde(default)]
    pub modal: Option<String>,
}

fn wants_modal(query: &ModalQuery, headers: &HeaderMap) -> bool {
    query.modal.as_deref() == Some("1") || is_hx(headers)
}

#[derive(Template)]
#[template(path = "payments/pay.html")]
struct PayTemplate {
    base: PageBase,
    order_id: String,
    order_number: i64,
    table_number: i32,
    customer: String,
    document: String,
    items: Vec<PayItem>,
    total: String,
    has_session: bool,
    methods: Vec<MethodOption>,
    currency: String,
}

#[derive(Template)]
#[template(path = "payments/pay_modal.html")]
struct PayModalTemplate {
    base: PageBase,
    order_id: String,
    order_number: i64,
    table_number: i32,
    customer: String,
    document: String,
    items: Vec<PayItem>,
    total: String,
    has_session: bool,
    methods: Vec<MethodOption>,
    currency: String,
}

#[derive(Clone)]
struct MethodOption {
    value: String,
    label: String,
}

#[derive(Clone)]
struct PayItem {
    name: String,
    quantity: String,
    line_total: String,
}

pub async fn pay_page(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    Query(query): Query<ModalQuery>,
    headers: HeaderMap,
    uri: Uri,
) -> AppResult<Html<String>> {
    user.require(user.can_manage_payments())?;
    let settings = state.settings_snapshot().await;
    let base = base(&user, &settings, "caja", &uri);

    #[derive(sqlx::FromRow)]
    struct Row {
        number: i64,
        table_number: i32,
        customer: String,
        document: String,
        document_type: String,
        total: Decimal,
        status: String,
    }

    let order: Option<Row> = sqlx::query_as(
        r#"
        select o.number, t.number as table_number,
               o.customer_first_name || ' ' || o.customer_last_name as customer,
               coalesce(o.customer_document,'') as document,
               coalesce(o.customer_document_type,'') as document_type,
               o.total, o.status
        from orders o join dining_tables t on t.id = o.table_id
        where o.id = $1
        "#,
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await?;
    let Some(order) = order else {
        return Err(AppError::NotFound("la comanda"));
    };
    if order.status == "paid" {
        return Err(AppError::bad("Esta comanda ya está pagada."));
    }
    if order.status == "cancelled" {
        return Err(AppError::bad("La comanda está cancelada."));
    }

    let items: Vec<(String, Decimal, Decimal)> = sqlx::query_as(
        "select product_name, quantity, line_total from order_items
         where order_id = $1 and status <> 'cancelled' order by created_at",
    )
    .bind(id)
    .fetch_all(&state.db)
    .await?;

    let session = cash::current_session(&state.db).await?;
    let methods = vec![
        MethodOption { value: "cash".into(), label: "Efectivo".into() },
        MethodOption { value: "card".into(), label: "Tarjeta".into() },
        MethodOption { value: "transfer".into(), label: "Transferencia".into() },
        MethodOption { value: "mobile_payment".into(), label: "Pago móvil".into() },
        MethodOption { value: "other".into(), label: "Otro".into() },
    ];
    let items: Vec<PayItem> = items
        .into_iter()
        .map(|(name, quantity, line_total)| PayItem {
            name,
            quantity: qty(quantity),
            line_total: money(line_total),
        })
        .collect();
    let total = money(order.total);
    let has_session = session.is_some();

    if wants_modal(&query, &headers) {
        return render(PayModalTemplate {
            base,
            order_id: id.to_string(),
            order_number: order.number,
            table_number: order.table_number,
            customer: order.customer.clone(),
            document: crate::routes::pos::document_label(&order.document_type, &order.document),
            items: items.clone(),
            total: total.clone(),
            has_session,
            methods: methods.clone(),
            currency: settings.currency_symbol.clone(),
        });
    }

    render(PayTemplate {
        base,
        order_id: id.to_string(),
        order_number: order.number,
        table_number: order.table_number,
        customer: order.customer,
        document: crate::routes::pos::document_label(&order.document_type, &order.document),
        items,
        total,
        has_session,
        methods,
        currency: settings.currency_symbol,
    })
}

#[derive(Deserialize)]
pub struct PayForm {
    #[serde(default)]
    pub csrf: String,
    #[serde(default)]
    pub method: String,
    #[serde(default)]
    pub reference: String,
}

pub async fn pay_submit(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    Query(query): Query<ModalQuery>,
    headers: HeaderMap,
    Form(form): Form<PayForm>,
) -> AppResult<Response> {
    user.require(user.can_manage_payments())?;
    user.check_csrf(&form.csrf)?;
    cash::pay_order(&state, &user, id, &form.method, &form.reference).await?;
    audit::log(
        &state.db,
        Some(&user),
        "pago.confirmado",
        "order",
        id,
        serde_json::json!({"metodo": form.method}),
    )
    .await;

    if wants_modal(&query, &headers) {
        return Ok(hx_redirect("/tablero?ok=Pago+registrado.+Mesa+liberada."));
    }
    Ok(Redirect::to(&format!(
        "/comandas/{id}?ok={}",
        urlencode("Pago registrado. Mesa liberada.")
    ))
    .into_response())
}

fn urlencode(value: &str) -> String {
    serde_urlencoded::to_string([("v", value)])
        .map(|s| s.trim_start_matches("v=").to_string())
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------
// Historial de cierres
// ---------------------------------------------------------------------------
#[derive(Template)]
#[template(path = "payments/cash_history.html")]
struct CashHistoryTemplate {
    base: PageBase,
    sessions: Vec<SessionRow>,
    currency: String,
}

struct SessionRow {
    id: String,
    opened_at: String,
    closed_at: String,
    opened_by: String,
    closed_by: String,
    opening_amount: String,
    expected_amount: String,
    counted_amount: String,
    difference: String,
    status: String,
    payment_count: i64,
}

pub async fn cash_history(
    State(state): State<AppState>,
    user: AuthUser,
    uri: Uri,
) -> AppResult<Html<String>> {
    user.require(user.can_manage_payments())?;
    let settings = state.settings_snapshot().await;
    let base = base(&user, &settings, "caja", &uri);

    #[derive(sqlx::FromRow)]
    struct Row {
        id: Uuid,
        opened_at: String,
        closed_at: String,
        opened_by: String,
        closed_by: String,
        opening_amount: Decimal,
        expected_amount: Option<Decimal>,
        counted_amount: Option<Decimal>,
        difference: Option<Decimal>,
        status: String,
        payment_count: i64,
    }

    let rows: Vec<Row> = sqlx::query_as(
        r#"
        select c.id,
               to_char(c.opened_at, 'DD/MM/YYYY HH24:MI') as opened_at,
               coalesce(to_char(c.closed_at, 'DD/MM/YYYY HH24:MI'), '') as closed_at,
               coalesce(u1.full_name, '—') as opened_by,
               coalesce(u2.full_name, '') as closed_by,
               c.opening_amount, c.expected_amount, c.counted_amount, c.difference,
               c.status,
               (select count(*) from payments p where p.cash_session_id = c.id) as payment_count
        from cash_sessions c
        left join users u1 on u1.id = c.opened_by
        left join users u2 on u2.id = c.closed_by
        order by c.opened_at desc limit 50
        "#,
    )
    .fetch_all(&state.db)
    .await?;

    render(CashHistoryTemplate {
        base,
        sessions: rows
            .into_iter()
            .map(|r| SessionRow {
                id: r.id.to_string(),
                opened_at: r.opened_at,
                closed_at: r.closed_at,
                opened_by: r.opened_by,
                closed_by: r.closed_by,
                opening_amount: money(r.opening_amount),
                expected_amount: r.expected_amount.map(money).unwrap_or_else(|| "—".into()),
                counted_amount: r.counted_amount.map(money).unwrap_or_else(|| "—".into()),
                difference: r.difference.map(money).unwrap_or_else(|| "—".into()),
                status: r.status,
                payment_count: r.payment_count,
            })
            .collect(),
        currency: settings.currency_symbol,
    })
}
