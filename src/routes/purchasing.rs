use std::collections::HashMap;

use askama::Template;
use axum::{
    Form,
    extract::{Path, State},
    http::Uri,
    response::{Html, IntoResponse, Response},
};
use rust_decimal::Decimal;
use serde::Deserialize;
use uuid::Uuid;

use crate::{
    audit,
    auth::AuthUser,
    error::{AppError, AppResult},
    format::{money, parse_decimal, qty},
    services::stock,
    state::AppState,
    web::{PageBase, base, ok_redirect, query_map, render},
};

fn req_status_label(status: &str) -> &'static str {
    match status {
        "approved" => "Aprobada",
        "rejected" => "Rechazada",
        "purchased" => "Comprada",
        "received" => "Recibida",
        "cancelled" => "Cancelada",
        _ => "Pendiente",
    }
}

// ---------------------------------------------------------------------------
// Panel de compras
// ---------------------------------------------------------------------------
#[derive(Template)]
#[template(path = "purchasing/index.html")]
struct IndexTemplate {
    base: PageBase,
    requisitions: Vec<ReqRow>,
    purchases: Vec<PurchaseRow>,
    pending: i64,
    can_approve: bool,
    can_create: bool,
    currency: String,
}

struct ReqRow {
    id: String,
    number: i64,
    status: String,
    status_label: String,
    priority: String,
    requested_by: String,
    items_count: i64,
    created_at: String,
}

struct PurchaseRow {
    id: String,
    number: i64,
    supplier: String,
    invoice_ref: String,
    total: String,
    received_at: String,
    received_by: String,
    items_count: i64,
}

pub async fn index(
    State(state): State<AppState>,
    user: AuthUser,
    uri: Uri,
) -> AppResult<Html<String>> {
    user.require(user.can_access_purchasing())?;
    let settings = state.settings_snapshot().await;
    let base = base(&user, &settings, "compras", &uri);
    let can_approve = user.can_approve_requisitions();
    let can_create = user.can_create_requisitions();

    let reqs: Vec<(Uuid, i64, String, String, String, i64, String)> = sqlx::query_as(
        r#"
        select r.id, r.number, r.status, r.priority,
               coalesce(u.full_name,'—') as requested_by,
               (select count(*) from requisition_items i where i.requisition_id = r.id) as items_count,
               to_char(r.created_at, 'DD/MM/YYYY HH24:MI') as created_at
        from requisitions r left join users u on u.id = r.requested_by
        where ($1 or r.requested_by = $2)
        order by case r.status when 'pending' then 0 else 1 end, r.created_at desc
        limit 30
        "#,
    )
    .bind(can_approve)
    .bind(user.id)
    .fetch_all(&state.db)
    .await?;

    let purchases: Vec<(Uuid, i64, String, String, Decimal, String, String, i64)> = if can_approve {
        sqlx::query_as(
            r#"
        select p.id, p.number, coalesce(s.name,'Sin proveedor') as supplier,
               coalesce(p.invoice_ref,'') as invoice_ref, p.total,
               coalesce(to_char(p.received_at, 'DD/MM/YYYY HH24:MI'), '') as received_at,
               coalesce(u.full_name,'—') as received_by,
               (select count(*) from purchase_items i where i.purchase_id = p.id) as items_count
        from purchases p
        left join suppliers s on s.id = p.supplier_id
        left join users u on u.id = p.received_by
        order by p.created_at desc limit 20
        "#,
        )
        .fetch_all(&state.db)
        .await?
    } else {
        Vec::new()
    };

    let pending = reqs.iter().filter(|r| r.2 == "pending").count() as i64;

    render(IndexTemplate {
        base,
        pending,
        can_approve,
        can_create,
        requisitions: reqs
            .into_iter()
            .map(
                |(id, number, status, priority, requested_by, items_count, created_at)| ReqRow {
                    id: id.to_string(),
                    number,
                    status_label: req_status_label(&status).to_string(),
                    status,
                    priority,
                    requested_by,
                    items_count,
                    created_at,
                },
            )
            .collect(),
        purchases: purchases
            .into_iter()
            .map(
                |(
                    id,
                    number,
                    supplier,
                    invoice_ref,
                    total,
                    received_at,
                    received_by,
                    items_count,
                )| {
                    PurchaseRow {
                        id: id.to_string(),
                        number,
                        supplier,
                        invoice_ref,
                        total: money(total),
                        received_at,
                        received_by,
                        items_count,
                    }
                },
            )
            .collect(),
        currency: settings.currency_symbol,
    })
}

// ---------------------------------------------------------------------------
// Nueva requisición (cocina)
// ---------------------------------------------------------------------------
#[derive(Template)]
#[template(path = "purchasing/requisition_new.html")]
struct RequisitionNewTemplate {
    base: PageBase,
    products: Vec<ReqProduct>,
}

struct ReqProduct {
    id: String,
    name: String,
    unit: String,
    stock: String,
    min_stock: String,
    low: bool,
    category: String,
}

pub async fn requisition_new(
    State(state): State<AppState>,
    user: AuthUser,
    uri: Uri,
) -> AppResult<Html<String>> {
    user.require(user.can_create_requisitions())?;
    let settings = state.settings_snapshot().await;
    let base = base(&user, &settings, "compras", &uri);

    let rows: Vec<(Uuid, String, String, Decimal, Decimal, String)> = sqlx::query_as(
        r#"
        select p.id, p.name, p.unit, coalesce(s.quantity,0), coalesce(s.min_quantity,0),
               coalesce(c.name, 'Sin categoría') as category
        from products p
        left join stocks s on s.product_id = p.id
        left join categories c on c.id = p.category_id
        where p.active and p.track_stock and p.product_type <> 'prepared'
        order by c.sort_order nulls last, p.name
        "#,
    )
    .fetch_all(&state.db)
    .await?;

    render(RequisitionNewTemplate {
        base,
        products: rows
            .into_iter()
            .map(|(id, name, unit, stock, min_stock, category)| ReqProduct {
                id: id.to_string(),
                name,
                unit,
                stock: qty(stock),
                min_stock: qty(min_stock),
                low: min_stock > Decimal::ZERO && stock <= min_stock,
                category,
            })
            .collect(),
    })
}

pub async fn requisition_create(
    State(state): State<AppState>,
    user: AuthUser,
    Form(form): Form<HashMap<String, String>>,
) -> AppResult<Response> {
    user.require(user.can_create_requisitions())?;
    user.check_csrf(form.get("csrf").map(String::as_str).unwrap_or(""))?;

    let mut lines = Vec::new();
    for (key, value) in &form {
        let Some(raw_id) = key.strip_prefix("qty_") else {
            continue;
        };
        let value = value.trim();
        if value.is_empty() || value == "0" {
            continue;
        }
        let Ok(product_id) = raw_id.parse::<Uuid>() else {
            continue;
        };
        let quantity = parse_decimal(value).map_err(AppError::bad)?;
        if quantity <= Decimal::ZERO {
            continue;
        }
        lines.push((product_id, quantity));
    }

    if lines.is_empty() {
        return Err(AppError::bad(
            "Indica al menos un ingrediente con cantidad mayor a cero.",
        ));
    }

    let priority = if form.get("priority").map(|v| v == "urgent").unwrap_or(false) {
        "urgent"
    } else {
        "normal"
    };
    let notes = form.get("notes").map(String::as_str).unwrap_or("").trim();

    let mut tx = state.db.begin().await?;
    let req_id: Uuid = sqlx::query_scalar(
        "insert into requisitions (requested_by, priority, notes) values ($1, $2, nullif($3,'')) returning id",
    )
    .bind(user.id)
    .bind(priority)
    .bind(notes)
    .fetch_one(&mut *tx)
    .await?;

    for (product_id, quantity) in &lines {
        #[derive(sqlx::FromRow)]
        struct P {
            name: String,
            unit: String,
        }
        let p: P = sqlx::query_as("select name, unit from products where id = $1")
            .bind(product_id)
            .fetch_one(&mut *tx)
            .await?;

        sqlx::query(
            "insert into requisition_items (requisition_id, product_id, product_name, quantity, unit)
             values ($1, $2, $3, $4, $5)",
        )
        .bind(req_id)
        .bind(product_id)
        .bind(&p.name)
        .bind(quantity)
        .bind(&p.unit)
        .execute(&mut *tx)
        .await?;
    }

    audit::log_tx(
        &mut tx,
        Some(&user),
        "requisicion.creada",
        "requisition",
        req_id,
        serde_json::json!({ "lineas": lines.len(), "prioridad": priority }),
    )
    .await?;
    tx.commit().await?;

    Ok(ok_redirect(
        &format!("/compras/requisiciones/{req_id}"),
        "Solicitud de requisición enviada al supervisor.",
    )
    .into_response())
}

// ---------------------------------------------------------------------------
// Detalle de requisición
// ---------------------------------------------------------------------------
#[derive(Template)]
#[template(path = "purchasing/requisition_detail.html")]
struct RequisitionDetailTemplate {
    base: PageBase,
    id: String,
    number: i64,
    status: String,
    status_label: String,
    priority: String,
    notes: String,
    requested_by: String,
    created_at: String,
    reviewed_by: String,
    reviewed_at: String,
    review_notes: String,
    items: Vec<ReqItem>,
    can_review: bool,
    can_purchase: bool,
}

struct ReqItem {
    name: String,
    quantity: String,
    unit: String,
    note: String,
}

pub async fn requisition_detail(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    uri: Uri,
) -> AppResult<Html<String>> {
    user.require(user.can_access_purchasing())?;
    let settings = state.settings_snapshot().await;
    let base = base(&user, &settings, "compras", &uri);

    #[derive(sqlx::FromRow)]
    struct Row {
        number: i64,
        status: String,
        priority: String,
        notes: String,
        requested_by: String,
        created_at: String,
        reviewed_by: String,
        reviewed_at: String,
        review_notes: String,
    }

    let row: Option<Row> = sqlx::query_as(
        r#"
        select r.number, r.status, r.priority, coalesce(r.notes,'') as notes,
               coalesce(u.full_name,'—') as requested_by,
               to_char(r.created_at, 'DD/MM/YYYY HH24:MI') as created_at,
               coalesce(u2.full_name,'') as reviewed_by,
               coalesce(to_char(r.reviewed_at, 'DD/MM/YYYY HH24:MI'), '') as reviewed_at,
               coalesce(r.review_notes,'') as review_notes
        from requisitions r
        left join users u on u.id = r.requested_by
        left join users u2 on u2.id = r.reviewed_by
        where r.id = $1 and ($2 or r.requested_by = $3)
        "#,
    )
    .bind(id)
    .bind(user.can_approve_requisitions())
    .bind(user.id)
    .fetch_optional(&state.db)
    .await?;
    let Some(row) = row else {
        return Err(AppError::NotFound("la requisición"));
    };

    let items: Vec<(String, Decimal, String, String)> = sqlx::query_as(
        "select coalesce(product_name,'—'), quantity, unit, coalesce(note,'')
         from requisition_items where requisition_id = $1 order by product_name",
    )
    .bind(id)
    .fetch_all(&state.db)
    .await?;

    let can_review = user.can_approve_requisitions() && row.status == "pending";
    let can_purchase = user.can_approve_requisitions() && row.status == "approved";

    render(RequisitionDetailTemplate {
        base,
        id: id.to_string(),
        number: row.number,
        status_label: req_status_label(&row.status).to_string(),
        status: row.status,
        priority: row.priority,
        notes: row.notes,
        requested_by: row.requested_by,
        created_at: row.created_at,
        reviewed_by: row.reviewed_by,
        reviewed_at: row.reviewed_at,
        review_notes: row.review_notes,
        items: items
            .into_iter()
            .map(|(name, quantity, unit, note)| ReqItem {
                name,
                quantity: qty(quantity),
                unit,
                note,
            })
            .collect(),
        can_review,
        can_purchase,
    })
}

#[derive(Deserialize)]
pub struct ReviewForm {
    #[serde(default)]
    pub csrf: String,
    #[serde(default)]
    pub review_notes: String,
}

pub async fn requisition_approve(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    Form(form): Form<ReviewForm>,
) -> AppResult<Response> {
    user.require(user.can_approve_requisitions())?;
    user.check_csrf(&form.csrf)?;

    let updated = sqlx::query(
        "update requisitions
         set status = 'approved', reviewed_by = $2, reviewed_at = now(),
             review_notes = nullif($3,''), updated_at = now()
         where id = $1 and status = 'pending'",
    )
    .bind(id)
    .bind(user.id)
    .bind(form.review_notes.trim())
    .execute(&state.db)
    .await?
    .rows_affected();

    if updated == 0 {
        return Err(AppError::bad("La requisición no está pendiente."));
    }

    audit::log(
        &state.db,
        Some(&user),
        "requisicion.aprobada",
        "requisition",
        id,
        serde_json::json!({ "nota": form.review_notes }),
    )
    .await;

    Ok(ok_redirect(
        &format!("/compras/requisiciones/{id}"),
        "Requisición aprobada. Ya puedes registrar la compra.",
    )
    .into_response())
}

pub async fn requisition_reject(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    Form(form): Form<ReviewForm>,
) -> AppResult<Response> {
    user.require(user.can_approve_requisitions())?;
    user.check_csrf(&form.csrf)?;

    let updated = sqlx::query(
        "update requisitions
         set status = 'rejected', reviewed_by = $2, reviewed_at = now(),
             review_notes = nullif($3,''), updated_at = now()
         where id = $1 and status = 'pending'",
    )
    .bind(id)
    .bind(user.id)
    .bind(form.review_notes.trim())
    .execute(&state.db)
    .await?
    .rows_affected();

    if updated == 0 {
        return Err(AppError::bad("La requisición no está pendiente."));
    }

    audit::log(
        &state.db,
        Some(&user),
        "requisicion.rechazada",
        "requisition",
        id,
        serde_json::json!({ "nota": form.review_notes }),
    )
    .await;

    Ok(ok_redirect(
        &format!("/compras/requisiciones/{id}"),
        "Requisición rechazada.",
    )
    .into_response())
}

// ---------------------------------------------------------------------------
// Registrar compra (entrada de inventario)
// ---------------------------------------------------------------------------
#[derive(Template)]
#[template(path = "purchasing/purchase_new.html")]
struct PurchaseNewTemplate {
    base: PageBase,
    suppliers: Vec<SupplierOption>,
    products: Vec<PurchaseLine>,
    requisition_id: String,
    requisition_number: String,
    invoice_ref: String,
}

struct SupplierOption {
    id: String,
    name: String,
}

struct PurchaseLine {
    id: String,
    name: String,
    unit: String,
    stock: String,
    quantity: String,
    unit_cost: String,
    cost_display: String,
}

pub async fn purchase_new(
    State(state): State<AppState>,
    user: AuthUser,
    uri: Uri,
) -> AppResult<Html<String>> {
    user.require(user.can_approve_requisitions())?;
    let settings = state.settings_snapshot().await;
    let base = base(&user, &settings, "compras", &uri);
    let params = query_map(&uri);
    let requisition_id = params.get("requisicion").cloned().unwrap_or_default();

    let mut req_number = String::new();
    let mut preset: HashMap<Uuid, Decimal> = HashMap::new();
    if let Ok(req_id) = requisition_id.parse::<Uuid>() {
        let row: Option<(i64, String)> =
            sqlx::query_as("select number, status from requisitions where id = $1")
                .bind(req_id)
                .fetch_optional(&state.db)
                .await?;
        let Some((number, status)) = row else {
            return Err(AppError::NotFound("la requisición"));
        };
        if status != "approved" {
            return Err(AppError::bad(
                "La requisición debe estar aprobada para comprar.",
            ));
        }
        req_number = number.to_string();
        let items: Vec<(Uuid, Decimal)> = sqlx::query_as(
            "select product_id, quantity from requisition_items where requisition_id = $1",
        )
        .bind(req_id)
        .fetch_all(&state.db)
        .await?;
        for (product_id, quantity) in items {
            preset.insert(product_id, quantity);
        }
    }

    let rows: Vec<(Uuid, String, String, Decimal, Decimal)> = sqlx::query_as(
        r#"
        select p.id, p.name, p.unit, coalesce(s.quantity,0), coalesce(s.unit_cost,0)
        from products p left join stocks s on s.product_id = p.id
        where p.active and p.track_stock and p.product_type <> 'prepared'
        order by p.product_type, p.name
        "#,
    )
    .fetch_all(&state.db)
    .await?;

    let suppliers: Vec<(Uuid, String)> =
        sqlx::query_as("select id, name from suppliers where active order by name")
            .fetch_all(&state.db)
            .await?;

    render(PurchaseNewTemplate {
        base,
        suppliers: suppliers
            .into_iter()
            .map(|(id, name)| SupplierOption {
                id: id.to_string(),
                name,
            })
            .collect(),
        products: rows
            .into_iter()
            .map(|(id, name, unit, stock, unit_cost)| PurchaseLine {
                quantity: preset.get(&id).map(|q| qty(*q)).unwrap_or_default(),
                id: id.to_string(),
                name,
                unit,
                stock: qty(stock),
                cost_display: money(unit_cost),
                unit_cost: format!("{unit_cost:.4}"),
            })
            .collect(),
        requisition_id,
        requisition_number: req_number,
        invoice_ref: String::new(),
    })
}

pub async fn purchase_create(
    State(state): State<AppState>,
    user: AuthUser,
    Form(form): Form<HashMap<String, String>>,
) -> AppResult<Response> {
    user.require(user.can_approve_requisitions())?;
    user.check_csrf(form.get("csrf").map(String::as_str).unwrap_or(""))?;

    let mut lines: Vec<(Uuid, Decimal, Decimal)> = Vec::new();
    for (key, value) in &form {
        let Some(raw_id) = key.strip_prefix("qty_") else {
            continue;
        };
        if value.trim().is_empty() {
            continue;
        }
        let Ok(product_id) = raw_id.parse::<Uuid>() else {
            continue;
        };
        let quantity = parse_decimal(value).map_err(AppError::bad)?;
        if quantity <= Decimal::ZERO {
            continue;
        }
        let cost_raw = form
            .get(&format!("cost_{raw_id}"))
            .map(String::as_str)
            .unwrap_or("0");
        let unit_cost = parse_decimal(cost_raw).map_err(AppError::bad)?;
        if unit_cost < Decimal::ZERO {
            return Err(AppError::bad("El costo unitario no puede ser negativo."));
        }
        lines.push((product_id, quantity, unit_cost));
    }

    if lines.is_empty() {
        return Err(AppError::bad("Registra al menos un producto con cantidad."));
    }

    let requisition_id: Option<Uuid> = form
        .get("requisition_id")
        .filter(|v| !v.trim().is_empty())
        .and_then(|v| v.parse().ok());
    let supplier_id: Option<Uuid> = form
        .get("supplier_id")
        .filter(|v| !v.trim().is_empty())
        .and_then(|v| v.parse().ok());
    let invoice_ref = form
        .get("invoice_ref")
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty());

    if let Some(req_id) = requisition_id {
        let status: Option<String> =
            sqlx::query_scalar("select status from requisitions where id = $1")
                .bind(req_id)
                .fetch_optional(&state.db)
                .await?;
        if status.as_deref() != Some("approved") {
            return Err(AppError::bad(
                "La requisición ya no está disponible para compra.",
            ));
        }
    }

    let mut total = Decimal::ZERO;
    for (_, quantity, unit_cost) in &lines {
        total += (quantity * unit_cost).round_dp(2);
    }

    let mut tx = state.db.begin().await?;
    let purchase_id: Uuid = sqlx::query_scalar(
        "insert into purchases (requisition_id, supplier_id, invoice_ref, status, total, received_by, received_at)
         values ($1, $2, $3, 'received', $4, $5, now()) returning id",
    )
    .bind(requisition_id)
    .bind(supplier_id)
    .bind(&invoice_ref)
    .bind(total)
    .bind(user.id)
    .fetch_one(&mut *tx)
    .await?;

    for (product_id, quantity, unit_cost) in &lines {
        #[derive(sqlx::FromRow)]
        struct P {
            name: String,
        }
        let p: P = sqlx::query_as("select name from products where id = $1")
            .bind(product_id)
            .fetch_one(&mut *tx)
            .await?;
        let line_total = (quantity * unit_cost).round_dp(2);

        sqlx::query(
            "insert into purchase_items (purchase_id, product_id, product_name, quantity, unit_cost, line_total)
             values ($1, $2, $3, $4, $5, $6)",
        )
        .bind(purchase_id)
        .bind(product_id)
        .bind(&p.name)
        .bind(quantity)
        .bind(unit_cost)
        .bind(line_total)
        .execute(&mut *tx)
        .await?;

        stock::receive_purchase_line(
            &mut tx,
            *product_id,
            *quantity,
            *unit_cost,
            purchase_id,
            user.id,
        )
        .await?;
    }

    if let Some(req_id) = requisition_id {
        sqlx::query(
            "update requisitions set status = 'received', updated_at = now() where id = $1",
        )
        .bind(req_id)
        .execute(&mut *tx)
        .await?;
    }

    audit::log_tx(
        &mut tx,
        Some(&user),
        "compra.registrada",
        "purchase",
        purchase_id,
        serde_json::json!({ "total": total.to_string(), "lineas": lines.len() }),
    )
    .await?;
    tx.commit().await?;

    Ok(ok_redirect("/compras", "Compra registrada y stock actualizado.").into_response())
}

// ---------------------------------------------------------------------------
// Proveedores
// ---------------------------------------------------------------------------
#[derive(Template)]
#[template(path = "purchasing/suppliers.html")]
struct SuppliersTemplate {
    base: PageBase,
    suppliers: Vec<SupplierRow>,
}

struct SupplierRow {
    id: String,
    name: String,
    contact_name: String,
    phone: String,
    email: String,
    notes: String,
    active: bool,
}

pub async fn suppliers_page(
    State(state): State<AppState>,
    user: AuthUser,
    uri: Uri,
) -> AppResult<Html<String>> {
    user.require(user.can_approve_requisitions())?;
    let settings = state.settings_snapshot().await;
    let base = base(&user, &settings, "compras", &uri);

    let rows: Vec<(Uuid, String, String, String, String, String, bool)> = sqlx::query_as(
        "select id, name, coalesce(contact_name,''), coalesce(phone,''),
                coalesce(email,''), coalesce(notes,''), active
         from suppliers order by active desc, name",
    )
    .fetch_all(&state.db)
    .await?;

    render(SuppliersTemplate {
        base,
        suppliers: rows
            .into_iter()
            .map(
                |(id, name, contact_name, phone, email, notes, active)| SupplierRow {
                    id: id.to_string(),
                    name,
                    contact_name,
                    phone,
                    email,
                    notes,
                    active,
                },
            )
            .collect(),
    })
}

#[derive(Deserialize)]
pub struct SupplierForm {
    #[serde(default)]
    pub csrf: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub contact_name: String,
    #[serde(default)]
    pub phone: String,
    #[serde(default)]
    pub email: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub active: Option<String>,
}

fn supplier_values(
    form: &SupplierForm,
) -> AppResult<(
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    bool,
)> {
    let name = form.name.trim();
    if name.is_empty() {
        return Err(AppError::bad("El nombre del proveedor es obligatorio."));
    }
    let clean = |v: &str| {
        let v = v.trim();
        if v.is_empty() {
            None
        } else {
            Some(v.chars().take(120).collect::<String>())
        }
    };
    Ok((
        name.chars().take(120).collect(),
        clean(&form.contact_name),
        clean(&form.phone),
        clean(&form.email),
        if form.notes.trim().is_empty() {
            None
        } else {
            Some(form.notes.trim().chars().take(500).collect())
        },
        form.active.is_some(),
    ))
}

pub async fn supplier_create(
    State(state): State<AppState>,
    user: AuthUser,
    Form(form): Form<SupplierForm>,
) -> AppResult<Response> {
    user.require(user.can_approve_requisitions())?;
    user.check_csrf(&form.csrf)?;
    let (name, contact, phone, email, notes, active) = supplier_values(&form)?;

    sqlx::query(
        "insert into suppliers (name, contact_name, phone, email, notes, active)
         values ($1, $2, $3, $4, $5, $6)",
    )
    .bind(&name)
    .bind(contact)
    .bind(phone)
    .bind(email)
    .bind(notes)
    .bind(active)
    .execute(&state.db)
    .await
    .map_err(|err| match err {
        sqlx::Error::Database(db) if db.is_unique_violation() => {
            AppError::bad("Ya existe un proveedor con ese nombre.")
        }
        other => other.into(),
    })?;

    audit::log(
        &state.db,
        Some(&user),
        "proveedor.creado",
        "supplier",
        &name,
        serde_json::json!({ "name": name }),
    )
    .await;

    Ok(ok_redirect("/compras/proveedores", "Proveedor creado.").into_response())
}

pub async fn supplier_update(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    Form(form): Form<SupplierForm>,
) -> AppResult<Response> {
    user.require(user.can_approve_requisitions())?;
    user.check_csrf(&form.csrf)?;
    let (name, contact, phone, email, notes, active) = supplier_values(&form)?;

    sqlx::query(
        "update suppliers set name = $2, contact_name = $3, phone = $4, email = $5,
                notes = $6, active = $7 where id = $1",
    )
    .bind(id)
    .bind(&name)
    .bind(contact)
    .bind(phone)
    .bind(email)
    .bind(notes)
    .bind(active)
    .execute(&state.db)
    .await
    .map_err(|err| match err {
        sqlx::Error::Database(db) if db.is_unique_violation() => {
            AppError::bad("Ya existe un proveedor con ese nombre.")
        }
        other => other.into(),
    })?;

    Ok(ok_redirect("/compras/proveedores", "Proveedor actualizado.").into_response())
}
