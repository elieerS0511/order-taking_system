use std::collections::HashMap;

use askama::Template;
use axum::{
    Form,
    extract::{Path, State},
    http::Uri,
    response::{Html, IntoResponse, Redirect, Response},
};
use rust_decimal::Decimal;
use serde::Deserialize;
use uuid::Uuid;

use crate::{
    auth::AuthUser,
    error::{AppError, AppResult},
    format::qty,
    services::orders,
    state::AppState,
    web::{PageBase, base, render},
};

struct Ticket {
    order_id: String,
    number: i64,
    table_number: i32,
    status: String,
    is_modified: bool,
    opened_at: String,
    pending: Vec<TicketItem>,
    ready: Vec<TicketItem>,
    removed: Vec<TicketItem>,
    changes: Vec<String>,
}

struct TicketItem {
    id: String,
    name: String,
    quantity: String,
    notes: String,
    ready_at: String,
}

#[derive(Template)]
#[template(path = "kitchen/board.html")]
struct KitchenTemplate {
    base: PageBase,
    tickets: Vec<Ticket>,
    pending_orders: i64,
    pending_items: i64,
    can_mark: bool,
    csrf: String,
}

#[derive(Template)]
#[template(path = "kitchen/fragment.html")]
struct KitchenFragment {
    tickets: Vec<Ticket>,
    can_mark: bool,
    pending_orders: i64,
    pending_items: i64,
    csrf: String,
}

#[derive(sqlx::FromRow)]
struct TicketRow {
    id: Uuid,
    number: i64,
    table_number: i32,
    status: String,
    is_modified: bool,
    opened_at: String,
}

#[derive(sqlx::FromRow)]
struct TicketItemRow {
    id: Uuid,
    order_id: Uuid,
    name: String,
    quantity: Decimal,
    notes: String,
    status: String,
    created_version: i32,
    cancelled_version: Option<i32>,
    ready_at: String,
}

async fn load_tickets(db: &sqlx::PgPool) -> sqlx::Result<Vec<Ticket>> {
    let orders: Vec<TicketRow> = sqlx::query_as(
        r#"
        select o.id, o.number, t.number as table_number, o.status, o.is_modified,
               to_char(o.created_at, 'HH24:MI') as opened_at
        from orders o
        join dining_tables t on t.id = o.table_id
        where o.status in ('confirmed', 'preparing')
           or (o.status = 'ready' and o.updated_at > now() - interval '3 hours')
        order by o.created_at
        "#,
    )
    .fetch_all(db)
    .await?;

    if orders.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<Uuid> = orders.iter().map(|o| o.id).collect();

    let items: Vec<TicketItemRow> = sqlx::query_as(
        "select i.id, i.order_id, i.product_name as name, i.quantity,
                coalesce(i.notes,'') as notes, i.status, i.created_version,
                i.cancelled_version,
                coalesce(to_char(i.ready_at, 'HH24:MI'), '') as ready_at
         from order_items i
         where i.order_id = any($1)
         order by i.created_at",
    )
    .bind(&ids)
    .fetch_all(db)
    .await?;

    let mods: Vec<(Uuid, String, String, Option<Decimal>)> = sqlx::query_as(
        "select order_id, change_type, item_name, quantity
         from order_modifications
         where order_id = any($1) and change_type in ('add','remove')
         order by created_at",
    )
    .bind(&ids)
    .fetch_all(db)
    .await?;

    let mut by_order: HashMap<Uuid, Vec<TicketItemRow>> = HashMap::new();
    for item in items {
        by_order.entry(item.order_id).or_default().push(item);
    }
    let mut mods_by_order: HashMap<Uuid, Vec<(String, String, Option<Decimal>)>> = HashMap::new();
    for (order_id, kind, name, quantity) in mods {
        mods_by_order
            .entry(order_id)
            .or_default()
            .push((kind, name, quantity));
    }

    let mut tickets = Vec::with_capacity(orders.len());
    for o in orders {
        let rows = by_order.remove(&o.id).unwrap_or_default();
        let mut pending = Vec::new();
        let mut ready = Vec::new();
        let mut removed = Vec::new();

        for item in rows {
            let view = TicketItem {
                id: item.id.to_string(),
                name: item.name,
                quantity: qty(item.quantity),
                notes: item.notes,
                ready_at: item.ready_at,
            };
            match item.status.as_str() {
                "cancelled" => {
                    if item.cancelled_version.unwrap_or(1) > 1 {
                        removed.push(view);
                    }
                }
                "pending" | "preparing" => pending.push(view),
                _ => ready.push(view),
            }
        }

        let changes = mods_by_order
            .remove(&o.id)
            .unwrap_or_default()
            .into_iter()
            .map(|(kind, name, quantity)| {
                let sign = if kind == "add" { "+" } else { "−" };
                match quantity {
                    Some(q) => format!("{sign} {} {}", qty(q), name),
                    None => format!("{sign} {name}"),
                }
            })
            .collect();

        tickets.push(Ticket {
            order_id: o.id.to_string(),
            number: o.number,
            table_number: o.table_number,
            status: o.status,
            is_modified: o.is_modified,
            opened_at: o.opened_at,
            pending,
            ready,
            removed,
            changes,
        });
    }

    // Los más antiguos primero: el cocinero atiende por orden de llegada.
    Ok(tickets)
}

fn counts(tickets: &[Ticket]) -> (i64, i64) {
    let pending_orders = tickets.iter().filter(|t| !t.pending.is_empty()).count() as i64;
    let pending_items = tickets.iter().map(|t| t.pending.len() as i64).sum::<i64>();
    (pending_orders, pending_items)
}

pub async fn board(
    State(state): State<AppState>,
    user: AuthUser,
    uri: Uri,
) -> AppResult<Html<String>> {
    user.require(user.role.can_view_kitchen())?;
    let settings = state.settings_snapshot().await;
    let base = base(&user, &settings, "cocina", &uri);
    let tickets = load_tickets(&state.db).await?;
    let (pending_orders, pending_items) = counts(&tickets);

    render(KitchenTemplate {
        base,
        tickets,
        pending_orders,
        pending_items,
        can_mark: can_mark(&user),
        csrf: user.csrf.clone(),
    })
}

pub async fn board_fragment(
    State(state): State<AppState>,
    user: AuthUser,
) -> AppResult<Html<String>> {
    user.require(user.role.can_view_kitchen())?;
    let tickets = load_tickets(&state.db).await?;
    let (pending_orders, pending_items) = counts(&tickets);

    render(KitchenFragment {
        tickets,
        can_mark: can_mark(&user),
        pending_orders,
        pending_items,
        csrf: user.csrf.clone(),
    })
}

fn can_mark(user: &AuthUser) -> bool {
    matches!(
        user.role,
        crate::roles::Role::Cook | crate::roles::Role::Admin
    )
}

#[derive(Deserialize)]
pub struct CsrfForm {
    #[serde(default)]
    pub csrf: String,
}

fn require_mark(user: &AuthUser) -> AppResult<()> {
    if can_mark(user) {
        Ok(())
    } else {
        Err(AppError::forbidden())
    }
}

pub async fn item_ready(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    Form(form): Form<CsrfForm>,
) -> AppResult<Response> {
    require_mark(&user)?;
    user.check_csrf(&form.csrf)?;
    orders::mark_item_ready(&state, &user, id).await?;
    Ok(Redirect::to("/cocina").into_response())
}

pub async fn order_ready(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    Form(form): Form<CsrfForm>,
) -> AppResult<Response> {
    require_mark(&user)?;
    user.check_csrf(&form.csrf)?;
    orders::mark_order_ready(&state, &user, id).await?;
    Ok(Redirect::to("/cocina").into_response())
}
