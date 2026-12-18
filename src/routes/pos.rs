use askama::Template;
use axum::{
    Form,
    extract::{Path, Query, State},
    http::{HeaderMap, Uri},
    response::{Html, IntoResponse, Response},
};
use rust_decimal::Decimal;
use serde::Deserialize;
use uuid::Uuid;

use crate::{
    auth::AuthUser,
    error::{AppError, AppResult},
    format::{money, qty},
    services::orders::{self, CreateOrderInput, ModifyItem, ModifyOrderInput, NewItem},
    state::AppState,
    web::{PageBase, base, err_redirect, hx_redirect, is_hx, ok_redirect, render},
};

fn checked(value: &Option<String>) -> bool {
    value.is_some()
}

// ---------------------------------------------------------------------------
// Tablero de mesas
// ---------------------------------------------------------------------------
#[derive(Template)]
#[template(path = "pos/board.html")]
struct BoardTemplate {
    base: PageBase,
    tables: Vec<TableCard>,
    total: i64,
    occupied: i64,
    waiting: i64,
    free: i64,
    to_pay: i64,
    currency: String,
}

struct TableCard {
    id: String,
    number: i32,
    label: String,
    zone: String,
    capacity: i32,
    status: String,
    order_id: String,
    order_number: String,
    customer: String,
    total: String,
    opened_at: String,
    pending: i64,
    is_modified: bool,
}

#[derive(sqlx::FromRow)]
struct BoardRow {
    id: Uuid,
    number: i32,
    label: String,
    zone: String,
    capacity: i32,
    order_id: Option<Uuid>,
    order_number: Option<i64>,
    customer: String,
    order_status: Option<String>,
    total: Option<Decimal>,
    opened_at: String,
    pending: i64,
    is_modified: bool,
}


#[derive(Template)]
#[template(path = "pos/board_fragment.html")]
struct BoardFragmentTemplate {
    tables: Vec<TableCard>,
    currency: String,
}

#[derive(Deserialize, Default)]
pub struct ModalQuery {
    #[serde(default)]
    pub modal: Option<String>,
}

fn wants_modal(query: &ModalQuery, headers: &HeaderMap) -> bool {
    query.modal.as_deref() == Some("1") || is_hx(headers)
}

pub fn document_label(document_type: &str, document: &str) -> String {
    let document = document.trim();
    if document.is_empty() {
        return String::new();
    }
    match document_type {
        "V" | "E" | "J" => format!("{document_type}-{document}"),
        _ => document.to_string(),
    }
}

async fn board_rows(db: &sqlx::PgPool) -> sqlx::Result<Vec<BoardRow>> {
    sqlx::query_as(
        r#"
        select t.id, t.number, coalesce(t.label, '') as label,
               coalesce(t.zone, 'Salón') as zone, t.capacity,
               o.id as order_id, o.number as order_number,
               coalesce(o.customer_first_name || ' ' || o.customer_last_name, '') as customer,
               o.status as order_status, o.total,
               coalesce(to_char(o.created_at, 'HH24:MI'), '') as opened_at,
               coalesce((select count(*) from order_items oi
                         where oi.order_id = o.id and oi.status in ('pending', 'preparing')), 0) as pending,
               coalesce(o.is_modified, false) as is_modified
        from dining_tables t
        left join lateral (
            select * from orders o
            where o.table_id = t.id and o.status not in ('paid', 'cancelled')
            order by o.created_at desc limit 1
        ) o on true
        where t.active
        order by t.number
        "#,
    )
    .fetch_all(db)
    .await
}

fn build_table_cards(rows: Vec<BoardRow>) -> (Vec<TableCard>, i64, i64, i64, i64) {
    let mut tables = Vec::with_capacity(rows.len());
    let (mut occupied, mut waiting, mut free, mut to_pay) = (0i64, 0i64, 0i64, 0i64);
    for row in rows {
        let status = match row.order_status.as_deref() {
            None => {
                free += 1;
                "free"
            }
            Some("confirmed") | Some("preparing") => {
                occupied += 1;
                "occupied"
            }
            Some("ready") | Some("served") => {
                waiting += 1;
                "waiting"
            }
            Some("payment_pending") => {
                to_pay += 1;
                "to_pay"
            }
            _ => {
                free += 1;
                "free"
            }
        };

        tables.push(TableCard {
            id: row.id.to_string(),
            number: row.number,
            label: if row.label.is_empty() {
                format!("Mesa {}", row.number)
            } else {
                row.label
            },
            zone: row.zone,
            capacity: row.capacity,
            status: status.to_string(),
            order_id: row.order_id.map(|v| v.to_string()).unwrap_or_default(),
            order_number: row.order_number.map(|v| format!("{v}")).unwrap_or_default(),
            customer: row.customer,
            total: row.total.map(money).unwrap_or_else(|| money(Decimal::ZERO)),
            opened_at: row.opened_at,
            pending: row.pending,
            is_modified: row.is_modified,
        });
    }
    (tables, occupied, waiting, free, to_pay)
}
pub async fn board(
    State(state): State<AppState>,
    user: AuthUser,
    uri: Uri,
) -> AppResult<Html<String>> {
    user.require(user.can_view_pos())?;
    let settings = state.settings_snapshot().await;
    let base = base(&user, &settings, "tablero", &uri);

    let rows = board_rows(&state.db).await?;
    let (tables, occupied, waiting, free, to_pay) = build_table_cards(rows);
    let total = tables.len() as i64;
    render(BoardTemplate {
        base,
        tables,
        total,
        occupied,
        waiting,
        free,
        to_pay,
        currency: settings.currency_symbol,
    })
}

pub async fn board_fragment(
    State(state): State<AppState>,
    user: AuthUser,
) -> AppResult<Html<String>> {
    user.require(user.can_view_pos())?;
    let settings = state.settings_snapshot().await;
    let rows = board_rows(&state.db).await?;
    let (tables, _, _, _, _) = build_table_cards(rows);
    render(BoardFragmentTemplate {
        tables,
        currency: settings.currency_symbol,
    })
}

// ---------------------------------------------------------------------------
// Configuración de mesas
// ---------------------------------------------------------------------------
#[derive(Template)]
#[template(path = "pos/tables.html")]
struct TablesTemplate {
    base: PageBase,
    tables: Vec<AdminTableRow>,
}

struct AdminTableRow {
    id: String,
    number: i32,
    label: String,
    zone: String,
    capacity: i32,
    active: bool,
    orders_count: i64,
}

#[derive(sqlx::FromRow)]
struct AdminTableDb {
    id: Uuid,
    number: i32,
    label: String,
    zone: String,
    capacity: i32,
    active: bool,
    orders_count: i64,
}

pub async fn tables_page(
    State(state): State<AppState>,
    user: AuthUser,
    uri: Uri,
) -> AppResult<Html<String>> {
    user.require(user.can_manage_catalog())?;
    let settings = state.settings_snapshot().await;
    let base = base(&user, &settings, "mesas", &uri);

    let rows: Vec<AdminTableDb> = sqlx::query_as(
        "select t.id, t.number, coalesce(t.label,'') as label, coalesce(t.zone,'') as zone,
                t.capacity, t.active,
                (select count(*) from orders o where o.table_id = t.id) as orders_count
         from dining_tables t order by t.number",
    )
    .fetch_all(&state.db)
    .await?;

    render(TablesTemplate {
        base,
        tables: rows
            .into_iter()
            .map(|r| AdminTableRow {
                id: r.id.to_string(),
                number: r.number,
                label: r.label,
                zone: r.zone,
                capacity: r.capacity,
                active: r.active,
                orders_count: r.orders_count,
            })
            .collect(),
    })
}

#[derive(Deserialize)]
pub struct TableForm {
    #[serde(default)]
    pub csrf: String,
    #[serde(default)]
    pub number: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub zone: String,
    #[serde(default)]
    pub capacity: String,
    #[serde(default)]
    pub active: Option<String>,
}

fn parse_table(form: &TableForm) -> AppResult<(i32, String, String, i32, bool)> {
    let number: i32 = form
        .number
        .trim()
        .parse()
        .map_err(|_| AppError::bad("El número de mesa debe ser un entero."))?;
    if number < 1 {
        return Err(AppError::bad("El número de mesa debe ser mayor a cero."));
    }
    let capacity: i32 = if form.capacity.trim().is_empty() {
        4
    } else {
        form.capacity
            .trim()
            .parse()
            .map_err(|_| AppError::bad("La capacidad debe ser un entero."))?
    };
    if capacity < 1 {
        return Err(AppError::bad("La capacidad debe ser al menos 1."));
    }
    Ok((
        number,
        form.label.trim().chars().take(60).collect(),
        form.zone.trim().chars().take(40).collect(),
        capacity,
        checked(&form.active),
    ))
}

pub async fn create_table(
    State(state): State<AppState>,
    user: AuthUser,
    Form(form): Form<TableForm>,
) -> AppResult<Response> {
    user.require(user.can_manage_catalog())?;
    user.check_csrf(&form.csrf)?;
    let (number, label, zone, capacity, active) = parse_table(&form)?;

    let result = sqlx::query(
        "insert into dining_tables (number, label, zone, capacity, active)
         values ($1, nullif($2,''), nullif($3,''), $4, $5)",
    )
    .bind(number)
    .bind(&label)
    .bind(&zone)
    .bind(capacity)
    .bind(active)
    .execute(&state.db)
    .await;

    match result {
        Ok(_) => {
            crate::audit::log(
                &state.db,
                Some(&user),
                "mesa.creada",
                "table",
                number,
                serde_json::json!({"numero": number}),
            )
            .await;
            Ok(ok_redirect("/mesas", "Mesa creada.").into_response())
        }
        Err(sqlx::Error::Database(db)) if db.is_unique_violation() => {
            Ok(err_redirect("/mesas", "Ya existe una mesa con ese número.").into_response())
        }
        Err(err) => Err(err.into()),
    }
}

pub async fn update_table(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    Form(form): Form<TableForm>,
) -> AppResult<Response> {
    user.require(user.can_manage_catalog())?;
    user.check_csrf(&form.csrf)?;
    let (number, label, zone, capacity, active) = parse_table(&form)?;

    sqlx::query(
        "update dining_tables
         set number = $2, label = nullif($3,''), zone = nullif($4,''), capacity = $5, active = $6
         where id = $1",
    )
    .bind(id)
    .bind(number)
    .bind(&label)
    .bind(&zone)
    .bind(capacity)
    .bind(active)
    .execute(&state.db)
    .await
    .map_err(|err| match err {
        sqlx::Error::Database(db) if db.is_unique_violation() => {
            AppError::bad("Ya existe una mesa con ese número.")
        }
        other => other.into(),
    })?;

    crate::audit::log(
        &state.db,
        Some(&user),
        "mesa.actualizada",
        "table",
        id,
        serde_json::json!({"numero": number, "activa": active}),
    )
    .await;
    Ok(ok_redirect("/mesas", "Mesa actualizada.").into_response())
}

// ---------------------------------------------------------------------------
// Wizard de comanda (nueva / modificación)
// ---------------------------------------------------------------------------
#[derive(Template)]
#[template(path = "pos/wizard.html")]
struct WizardTemplate {
    base: PageBase,
    is_edit: bool,
    table_id: String,
    order_id: String,
    table_number: i32,
    table_label: String,
    order_number: String,
    first_name: String,
    last_name: String,
    document: String,
    document_type: String,
    guests: i32,
    notes: String,
    categories: Vec<CategoryOption>,
    catalog_json: String,
    initial_cart_json: String,
    order_version: i32,
    currency: String,
}

struct CategoryOption {
    id: String,
    name: String,
    kind: String,
    count: i64,
}

#[derive(sqlx::FromRow)]
struct CategoryRow {
    id: Uuid,
    name: String,
    kind: String,
    count: i64,
}

#[derive(sqlx::FromRow, serde::Serialize)]
struct CatalogProduct {
    id: Uuid,
    name: String,
    price: Decimal,
    category_id: Uuid,
    category: String,
    kind: String,
    product_type: String,
    unit: String,
    stock: Decimal,
}

#[derive(serde::Serialize)]
struct CatalogJson {
    id: String,
    name: String,
    price: String,
    price_raw: String,
    category_id: String,
    category: String,
    kind: String,
    prepared: bool,
    stock: String,
    unit: String,
}

async fn load_catalog(db: &sqlx::PgPool) -> AppResult<(Vec<CategoryOption>, Vec<CatalogProduct>)> {
    let cats: Vec<CategoryRow> = sqlx::query_as(
        "select c.id, c.name, c.kind,
                (select count(*) from products p
                 where p.category_id = c.id and p.active and p.is_sellable) as count
         from categories c where c.active order by c.sort_order, c.name",
    )
    .fetch_all(db)
    .await?;

    let products: Vec<CatalogProduct> = sqlx::query_as(
        r#"
        select p.id, p.name, p.price,
               coalesce(p.category_id, '00000000-0000-0000-0000-000000000000'::uuid) as category_id,
               coalesce(c.name, 'Sin categoría') as category,
               coalesce(c.kind, 'other') as kind,
               p.product_type, p.unit,
               coalesce(s.quantity, 0) as stock
        from products p
        left join categories c on c.id = p.category_id
        left join stocks s on s.product_id = p.id
        where p.active and p.is_sellable
        order by c.sort_order nulls last, p.name
        "#,
    )
    .fetch_all(db)
    .await?;

    let categories = cats
        .into_iter()
        .map(|c| CategoryOption {
            id: c.id.to_string(),
            name: c.name,
            kind: c.kind,
            count: c.count,
        })
        .collect();

    Ok((categories, products))
}

fn catalog_json(products: &[CatalogProduct]) -> String {
    let items: Vec<CatalogJson> = products
        .iter()
        .map(|p| CatalogJson {
            id: p.id.to_string(),
            name: p.name.clone(),
            price: money(p.price),
            price_raw: p.price.to_string(),
            category_id: if p.category_id.is_nil() {
                String::new()
            } else {
                p.category_id.to_string()
            },
            category: p.category.clone(),
            kind: p.kind.clone(),
            prepared: p.product_type == "prepared",
            stock: qty(p.stock),
            unit: p.unit.clone(),
        })
        .collect();
    serde_json::to_string(&items)
        .unwrap_or_else(|_| "[]".into())
        .replace('<', "\\u003c")
}

#[derive(Template)]
#[template(path = "pos/wizard_modal.html")]
struct WizardModalTemplate {
    base: PageBase,
    is_edit: bool,
    table_id: String,
    order_id: String,
    table_number: i32,
    table_label: String,
    order_number: String,
    first_name: String,
    last_name: String,
    document: String,
    document_type: String,
    guests: i32,
    notes: String,
    catalog_json: String,
    initial_cart_json: String,
    order_version: i32,
    currency: String,
}

pub async fn wizard_new(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    Query(query): Query<ModalQuery>,
    headers: HeaderMap,
) -> AppResult<Html<String>> {
    user.require(user.can_create_orders())?;
    let settings = state.settings_snapshot().await;
    let uri = "/tablero".parse().unwrap();
    let base = base(&user, &settings, "tablero", &uri);

    #[derive(sqlx::FromRow)]
    struct TableInfo {
        number: i32,
        label: String,
    }
    let table: Option<TableInfo> = sqlx::query_as(
        "select number, coalesce(label,'') as label from dining_tables where id = $1 and active",
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await?;
    let Some(table) = table else {
        return Err(AppError::NotFound("la mesa"));
    };

    let active: Option<String> = sqlx::query_scalar(
        "select status from orders where table_id = $1 and status not in ('paid','cancelled') limit 1",
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await?;
    if active.is_some() {
        return Err(AppError::bad(
            "La mesa ya tiene una comanda activa. Ábrela desde el tablero.",
        ));
    }

    let (categories, products) = load_catalog(&state.db).await?;

    if wants_modal(&query, &headers) {
        return render(WizardModalTemplate {
            base,
            is_edit: false,
            table_id: id.to_string(),
            order_id: String::new(),
            table_number: table.number,
            table_label: if table.label.is_empty() { format!("Mesa {}", table.number) } else { table.label.clone() },
            order_number: String::new(),
            first_name: String::new(),
            last_name: String::new(),
            document: String::new(),
            document_type: String::new(),
            guests: 2,
            notes: String::new(),
            catalog_json: catalog_json(&products),
            initial_cart_json: "[]".into(),
            order_version: 0,
            currency: settings.currency_symbol.clone(),
        });
    }

    render(WizardTemplate {
        base,
        is_edit: false,
        table_id: id.to_string(),
        order_id: String::new(),
        table_number: table.number,
        table_label: table.label,
        order_number: String::new(),
        first_name: String::new(),
        last_name: String::new(),
        document: String::new(),
        document_type: String::new(),
        guests: 2,
        notes: String::new(),
        categories,
        catalog_json: catalog_json(&products),
        initial_cart_json: "[]".into(),
        order_version: 0,
        currency: settings.currency_symbol,
    })
}

#[derive(Deserialize)]
pub struct CreateOrderForm {
    #[serde(default)]
    pub csrf: String,
    #[serde(default)]
    pub first_name: String,
    #[serde(default)]
    pub last_name: String,
    #[serde(default)]
    pub document: String,
    #[serde(default)]
    pub document_type: String,
    #[serde(default)]
    pub guests: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub items: String,
}

fn parse_items(raw: &str) -> AppResult<Vec<NewItem>> {
    let items: Vec<NewItem> = serde_json::from_str(raw)
        .map_err(|_| AppError::bad("El carrito de la comanda no es válido."))?;
    Ok(items)
}

pub async fn create_order(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    Query(query): Query<ModalQuery>,
    headers: HeaderMap,
    Form(form): Form<CreateOrderForm>,
) -> AppResult<Response> {
    user.require(user.can_create_orders())?;
    user.check_csrf(&form.csrf)?;

    let guests: i32 = form.guests.trim().parse().unwrap_or(1);
    let items = parse_items(&form.items)?;
    let order_id = orders::create_order(
        &state,
        &user,
        CreateOrderInput {
            table_id: id,
            first_name: form.first_name,
            last_name: form.last_name,
            document: form.document,
            document_type: form.document_type,
            guests,
            notes: form.notes,
            items,
        },
    )
    .await?;

    if wants_modal(&query, &headers) {
        return Ok(hx_redirect(&format!("/tablero?ok=Comanda+confirmada+y+enviada+a+cocina.")));
    }
    Ok(ok_redirect(
        &format!("/comandas/{order_id}"),
        "Comanda confirmada y enviada a cocina.",
    )
    .into_response())
}

pub async fn order_edit(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    Query(query): Query<ModalQuery>,
    headers: HeaderMap,
) -> AppResult<Html<String>> {
    user.require(user.can_create_orders())?;
    let settings = state.settings_snapshot().await;
    let uri = "/tablero".parse().unwrap();
    let base = base(&user, &settings, "tablero", &uri);

    #[derive(sqlx::FromRow)]
    struct OrderRow {
        number: i64,
        table_id: Uuid,
        table_number: i32,
        table_label: String,
        first_name: String,
        last_name: String,
        document: String,
        document_type: String,
        guests: i32,
        notes: String,
        status: String,
        version: i32,
    }

    let order: Option<OrderRow> = sqlx::query_as(
        r#"
        select o.number, o.table_id, t.number as table_number,
               coalesce(t.label,'') as table_label,
               o.customer_first_name as first_name, o.customer_last_name as last_name,
               coalesce(o.customer_document,'') as document,
               coalesce(o.customer_document_type,'') as document_type, o.guests,
               coalesce(o.notes,'') as notes, o.status, o.version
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
    if order.status == "paid" || order.status == "cancelled" {
        return Err(AppError::bad("La comanda ya está cerrada."));
    }

    #[derive(sqlx::FromRow, serde::Serialize)]
    struct ExistingItem {
        id: Uuid,
        name: String,
        price: Decimal,
        quantity: Decimal,
        notes: String,
        status: String,
        created_version: i32,
    }

    let items: Vec<ExistingItem> = sqlx::query_as(
        "select id, product_name as name, unit_price as price, quantity,
                coalesce(notes,'') as notes, status, created_version
         from order_items where order_id = $1 and status <> 'cancelled'
         order by created_at",
    )
    .bind(id)
    .fetch_all(&state.db)
    .await?;

    let initial: Vec<serde_json::Value> = items
        .iter()
        .map(|i| {
            serde_json::json!({
                "item_id": i.id.to_string(),
                "name": i.name,
                "price_raw": i.price.to_string(),
                "price": money(i.price),
                "quantity": i.quantity.to_string(),
                "notes": i.notes,
                "status": i.status,
                "is_new": i.created_version > 1
            })
        })
        .collect();
    let initial_json = serde_json::to_string(&initial)
        .unwrap_or_else(|_| "[]".into())
        .replace('<', "\\u003c");

    let (categories, products) = load_catalog(&state.db).await?;
    let table_label = if order.table_label.is_empty() { format!("Mesa {}", order.table_number) } else { order.table_label.clone() };

    if wants_modal(&query, &headers) {
        return render(WizardModalTemplate {
            base,
            is_edit: true,
            table_id: order.table_id.to_string(),
            order_id: id.to_string(),
            table_number: order.table_number,
            table_label: table_label.clone(),
            order_number: order.number.to_string(),
            first_name: order.first_name.clone(),
            last_name: order.last_name.clone(),
            document: order.document.clone(),
            document_type: order.document_type.clone(),
            guests: order.guests,
            notes: order.notes.clone(),
            catalog_json: catalog_json(&products),
            initial_cart_json: initial_json.clone(),
            order_version: order.version,
            currency: settings.currency_symbol.clone(),
        });
    }

    render(WizardTemplate {
        base,
        is_edit: true,
        table_id: order.table_id.to_string(),
        order_id: id.to_string(),
        table_number: order.table_number,
        table_label,
        order_number: order.number.to_string(),
        first_name: order.first_name,
        last_name: order.last_name,
        document: order.document,
        document_type: order.document_type,
        guests: order.guests,
        notes: order.notes,
        categories,
        catalog_json: catalog_json(&products),
        initial_cart_json: initial_json,
        order_version: order.version,
        currency: settings.currency_symbol,
    })
}

#[derive(Deserialize)]
pub struct ModifyOrderForm {
    #[serde(default)]
    pub csrf: String,
    #[serde(default)]
    pub items: String,
    #[serde(default)]
    pub remove: String,
    #[serde(default)]
    pub modify: String,
}

pub async fn order_modify(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    Query(query): Query<ModalQuery>,
    headers: HeaderMap,
    Form(form): Form<ModifyOrderForm>,
) -> AppResult<Response> {
    user.require(user.can_create_orders())?;
    user.check_csrf(&form.csrf)?;

    let add = if form.items.trim().is_empty() {
        Vec::new()
    } else {
        parse_items(&form.items)?
    };
    let remove: Vec<Uuid> = form
        .remove
        .split(',')
        .filter_map(|s| s.trim().parse::<Uuid>().ok())
        .collect();
    let modify: Vec<ModifyItem> = if form.modify.trim().is_empty() {
        Vec::new()
    } else {
        serde_json::from_str(&form.modify)
            .map_err(|_| AppError::bad("Las notas de modificación no son válidas."))?
    };

    orders::modify_order(
        &state,
        &user,
        id,
        ModifyOrderInput {
            add,
            remove,
            modify,
        },
    )
    .await?;

    if wants_modal(&query, &headers) {
        return Ok(hx_redirect(&format!("/tablero?ok=Comanda+modificada.+Cocina+recibira+la+etiqueta+MODIFICADA.")));
    }
    Ok(ok_redirect(
        &format!("/comandas/{id}"),
        "Comanda modificada. Cocina recibirá la etiqueta MODIFICADA.",
    )
    .into_response())
}

#[derive(Deserialize)]
pub struct CancelOrderForm {
    #[serde(default)]
    pub csrf: String,
    #[serde(default)]
    pub reason: String,
}

pub async fn order_cancel(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    Query(query): Query<ModalQuery>,
    headers: HeaderMap,
    Form(form): Form<CancelOrderForm>,
) -> AppResult<Response> {
    user.require(user.can_cancel_orders())?;
    user.check_csrf(&form.csrf)?;
    let reason = if form.reason.trim().is_empty() {
        "Cancelada por el supervisor"
    } else {
        form.reason.trim()
    };
    orders::cancel_order(&state, &user, id, reason).await?;
    if wants_modal(&query, &headers) {
        return Ok(hx_redirect("/tablero?ok=Comanda+cancelada+y+mesa+liberada."));
    }
    Ok(ok_redirect("/tablero", "Comanda cancelada y mesa liberada.").into_response())
}

// ---------------------------------------------------------------------------
// Detalle de comanda
// ---------------------------------------------------------------------------
#[derive(Template)]
#[template(path = "pos/order.html")]
struct OrderTemplate {
    base: PageBase,
    order: OrderHeader,
    items: Vec<DetailItem>,
    modifications: Vec<ModRow>,
    has_payment: bool,
    payment_method: String,
    payment_reference: String,
    payment_cashier: String,
    payment_time: String,
    can_edit: bool,
    can_pay: bool,
    currency: String,
}

struct OrderHeader {
    id: String,
    number: i64,
    table_number: i32,
    table_label: String,
    customer: String,
    document: String,
    guests: i32,
    notes: String,
    status: String,
    total: String,
    created_at: String,
    created_by: String,
    modified_at: String,
    is_modified: bool,
    version: i32,
    pending: i64,
    active_items: i64,
    ready_items: i64,
}

struct DetailItem {
    id: String,
    name: String,
    quantity: String,
    unit_price: String,
    line_total: String,
    notes: String,
    status: String,
    is_new: bool,
    ready_at: String,
}

struct ModRow {
    version: i32,
    kind: String,
    item_name: String,
    quantity: String,
    note: String,
    user: String,
    time: String,
}

#[derive(Template)]
#[template(path = "pos/order_modal.html")]
struct OrderModalTemplate {
    base: PageBase,
    order: OrderHeader,
    items: Vec<DetailItem>,
    modifications: Vec<ModRow>,
    has_payment: bool,
    payment_method: String,
    payment_reference: String,
    payment_cashier: String,
    payment_time: String,
    can_edit: bool,
    can_pay: bool,
    currency: String,
}

#[derive(sqlx::FromRow)]
struct OrderDb {
    id: Uuid,
    number: i64,
    table_number: i32,
    table_label: String,
    first_name: String,
    last_name: String,
    document: String,
    document_type: String,
    guests: i32,
    notes: String,
    status: String,
    total: Decimal,
    created_at: String,
    created_by: String,
    modified_at: String,
    is_modified: bool,
    version: i32,
    pending: i64,
    active_items: i64,
    ready_items: i64,
}

#[derive(sqlx::FromRow)]
struct ItemDb {
    id: Uuid,
    name: String,
    quantity: Decimal,
    unit_price: Decimal,
    line_total: Decimal,
    notes: String,
    status: String,
    created_version: i32,
    ready_at: String,
}

#[derive(sqlx::FromRow)]
struct ModDb {
    version: i32,
    change_type: String,
    item_name: String,
    quantity: Option<Decimal>,
    note: String,
    user_name: String,
    time: String,
}

async fn load_order(db: &sqlx::PgPool, id: Uuid) -> AppResult<(OrderDb, Vec<ItemDb>, Vec<ModDb>)> {
    let order: Option<OrderDb> = sqlx::query_as(
        r#"
        select o.id, o.number, t.number as table_number, coalesce(t.label,'') as table_label,
               o.customer_first_name as first_name, o.customer_last_name as last_name,
               coalesce(o.customer_document,'') as document,
               coalesce(o.customer_document_type,'') as document_type, o.guests,
               coalesce(o.notes,'') as notes, o.status, o.total,
               to_char(o.created_at, 'DD/MM/YYYY HH24:MI') as created_at,
               coalesce(u.full_name, '—') as created_by,
               coalesce(to_char(o.modified_at, 'DD/MM/YYYY HH24:MI'), '') as modified_at,
               o.is_modified, o.version,
               (select count(*) from order_items i where i.order_id = o.id and i.status in ('pending','preparing')) as pending,
               (select count(*) from order_items i where i.order_id = o.id and i.status <> 'cancelled') as active_items,
               (select count(*) from order_items i where i.order_id = o.id and i.status = 'ready') as ready_items
        from orders o
        join dining_tables t on t.id = o.table_id
        left join users u on u.id = o.created_by
        where o.id = $1
        "#,
    )
    .bind(id)
    .fetch_optional(db)
    .await?;
    let Some(order) = order else {
        return Err(AppError::NotFound("la comanda"));
    };

    let items: Vec<ItemDb> = sqlx::query_as(
        "select id, product_name as name, quantity, unit_price, line_total,
                coalesce(notes,'') as notes, status, created_version,
                coalesce(to_char(ready_at, 'HH24:MI'), '') as ready_at
         from order_items where order_id = $1 order by created_at",
    )
    .bind(id)
    .fetch_all(db)
    .await?;

    let mods: Vec<ModDb> = sqlx::query_as(
        "select m.version, m.change_type, m.item_name, m.quantity,
                coalesce(m.note,'') as note, coalesce(u.full_name,'—') as user_name,
                to_char(m.created_at, 'DD/MM/YYYY HH24:MI') as time
         from order_modifications m
         left join users u on u.id = m.created_by
         where m.order_id = $1 order by m.created_at, m.version",
    )
    .bind(id)
    .fetch_all(db)
    .await?;

    Ok((order, items, mods))
}

pub async fn order_detail(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    Query(query): Query<ModalQuery>,
    headers: HeaderMap,
    uri: Uri,
) -> AppResult<Html<String>> {
    user.require(user.can_view_pos())?;
    let settings = state.settings_snapshot().await;
    let base = base(&user, &settings, "tablero", &uri);
    let (order, items, mods) = load_order(&state.db, id).await?;

    #[derive(sqlx::FromRow)]
    struct PayRow {
        method: String,
        reference: String,
        cashier: String,
        time: String,
    }
    let payment: Option<PayRow> = sqlx::query_as(
        "select p.method, coalesce(p.reference,'') as reference,
                coalesce(u.full_name,'—') as cashier,
                to_char(p.paid_at, 'DD/MM/YYYY HH24:MI') as time
         from payments p left join users u on u.id = p.processed_by
         where p.order_id = $1 and p.status = 'paid'
         order by p.paid_at desc limit 1",
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await?;

    let can_edit =
        user.can_create_orders() && order.status != "paid" && order.status != "cancelled";
    let can_pay = user.can_manage_payments() && order.status != "paid" && order.status != "cancelled";

    let items: Vec<DetailItem> = items
        .into_iter()
        .map(|i| DetailItem {
            id: i.id.to_string(),
            name: i.name,
            quantity: qty(i.quantity),
            unit_price: money(i.unit_price),
            line_total: money(i.line_total),
            notes: i.notes,
            status: i.status,
            is_new: i.created_version > 1,
            ready_at: i.ready_at,
        })
        .collect();

    let modifications: Vec<ModRow> = mods
        .into_iter()
        .map(|m| ModRow {
            version: m.version,
            kind: m.change_type,
            item_name: m.item_name,
            quantity: m.quantity.map(qty).unwrap_or_default(),
            note: m.note,
            user: m.user_name,
            time: m.time,
        })
        .collect();

    let order_header = OrderHeader {
        id: order.id.to_string(),
        number: order.number,
        table_number: order.table_number,
        table_label: if order.table_label.is_empty() {
            format!("Mesa {}", order.table_number)
        } else {
            order.table_label
        },
        customer: format!("{} {}", order.first_name, order.last_name),
        document: document_label(&order.document_type, &order.document),
        guests: order.guests,
        notes: order.notes,
        status: order.status.clone(),
        total: money(order.total),
        created_at: order.created_at,
        created_by: order.created_by,
        modified_at: order.modified_at,
        is_modified: order.is_modified,
        version: order.version,
        pending: order.pending,
        active_items: order.active_items,
        ready_items: order.ready_items,
    };

    let has_payment = payment.is_some();
    let payment_method = payment.as_ref().map(|p| p.method.clone()).unwrap_or_default();
    let payment_reference = payment.as_ref().map(|p| p.reference.clone()).unwrap_or_default();
    let payment_cashier = payment.as_ref().map(|p| p.cashier.clone()).unwrap_or_default();
    let payment_time = payment.as_ref().map(|p| p.time.clone()).unwrap_or_default();
    let currency = settings.currency_symbol.clone();

    if wants_modal(&query, &headers) {
        return render(OrderModalTemplate {
            base,
            order: order_header,
            items,
            modifications,
            has_payment,
            payment_method,
            payment_reference,
            payment_cashier,
            payment_time,
            can_edit,
            can_pay,
            currency,
        });
    }

    render(OrderTemplate {
        base,
        order: order_header,
        items,
        modifications,
        has_payment,
        payment_method,
        payment_reference,
        payment_cashier,
        payment_time,
        can_edit,
        can_pay,
        currency,
    })
}

// ---------------------------------------------------------------------------
// Precuenta / ticket imprimible
// ---------------------------------------------------------------------------
#[derive(Template)]
#[template(path = "pos/precuenta.html")]
struct PrecuentaTemplate {
    restaurant: String,
    footer: String,
    currency: String,
    order_id: String,
    order_number: i64,
    table_number: i32,
    table_label: String,
    customer: String,
    document: String,
    notes: String,
    created_at: String,
    cashier: String,
    items: Vec<DetailItem>,
    total: String,
    status: String,
    is_paid: bool,
    payment_method: String,
    payment_reference: String,
    payment_time: String,
    is_modified: bool,
}

pub async fn precuenta(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
) -> AppResult<Html<String>> {
    user.require(user.can_view_pos())?;
    let settings = state.settings_snapshot().await;
    let (order, items, _mods) = load_order(&state.db, id).await?;

    if order.status == "cancelled" {
        return Err(AppError::bad("La comanda está cancelada."));
    }
    if order.status != "paid" && order.status != "payment_pending" {
        orders::mark_payment_pending(&state, &user, id).await?;
    }

    let payment: Option<(String, String, String, String)> = sqlx::query_as(
        "select p.method, coalesce(p.reference,''), to_char(p.paid_at, 'DD/MM/YYYY HH24:MI'),
                coalesce(u.full_name,'—')
         from payments p left join users u on u.id = p.processed_by
         where p.order_id = $1 and p.status = 'paid'
         order by p.paid_at desc limit 1",
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await?;

    let items = items
        .into_iter()
        .filter(|i| i.status != "cancelled")
        .map(|i| DetailItem {
            id: i.id.to_string(),
            name: i.name,
            quantity: qty(i.quantity),
            unit_price: money(i.unit_price),
            line_total: money(i.line_total),
            notes: i.notes,
            status: i.status,
            is_new: i.created_version > 1,
            ready_at: i.ready_at,
        })
        .collect();

    render(PrecuentaTemplate {
        restaurant: settings.restaurant_name,
        footer: settings.ticket_footer,
        currency: settings.currency_symbol,
        order_id: order.id.to_string(),
        order_number: order.number,
        table_number: order.table_number,
        table_label: if order.table_label.is_empty() {
            format!("Mesa {}", order.table_number)
        } else {
            order.table_label
        },
        customer: format!("{} {}", order.first_name, order.last_name),
        document: document_label(&order.document_type, &order.document),
        notes: order.notes,
        created_at: order.created_at,
        cashier: user.full_name.clone(),
        items,
        total: money(order.total),
        status: order.status.clone(),
        is_paid: order.status == "paid",
        payment_method: payment.as_ref().map(|p| p.0.clone()).unwrap_or_default(),
        payment_reference: payment.as_ref().map(|p| p.1.clone()).unwrap_or_default(),
        payment_time: payment.as_ref().map(|p| p.2.clone()).unwrap_or_default(),
        is_modified: order.is_modified,
    })
}

#[cfg(test)]
mod tests {
    use super::document_label;

    #[test]
    fn document_label_includes_known_type_and_preserves_legacy_values() {
        assert_eq!(document_label("V", "12345678"), "V-12345678");
        assert_eq!(document_label("J", "  12345678  "), "J-12345678");
        assert_eq!(document_label("", "V-12345678"), "V-12345678");
        assert_eq!(document_label("E", ""), "");
    }
}
