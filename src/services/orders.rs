use rust_decimal::Decimal;
use serde::Deserialize;
use serde_json::json;
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use crate::{
    audit,
    auth::AuthUser,
    error::{AppError, AppResult},
    services::stock,
    state::AppState,
};

#[derive(Debug, Clone, Deserialize)]
pub struct NewItem {
    pub product_id: Uuid,
    pub quantity: Decimal,
    #[serde(default)]
    pub notes: Option<String>,
}

/// Cambio de nota en una línea ya existente de la comanda.
#[derive(Debug, Clone, Deserialize)]
pub struct ModifyItem {
    pub id: Uuid,
    #[serde(default)]
    pub notes: Option<String>,
}

pub struct CreateOrderInput {
    pub table_id: Uuid,
    pub first_name: String,
    pub last_name: String,
    pub document: String,
    pub document_type: String,
    pub guests: i32,
    pub notes: String,
    pub items: Vec<NewItem>,
}

#[derive(sqlx::FromRow)]
struct ProductRow {
    id: Uuid,
    name: String,
    price: Decimal,
    category_kind: Option<String>,
    is_sellable: bool,
    active: bool,
}

async fn load_sellable_products(
    tx: &mut Transaction<'_, Postgres>,
    items: &[NewItem],
) -> AppResult<Vec<ProductRow>> {
    if items.is_empty() {
        return Err(AppError::bad(
            "La comanda debe tener al menos un plato o bebida.",
        ));
    }
    if items.len() > 100 {
        return Err(AppError::bad("La comanda supera el máximo de 100 líneas."));
    }
    for item in items {
        if item.quantity <= Decimal::ZERO {
            return Err(AppError::bad("Las cantidades deben ser mayores a cero."));
        }
        if item.quantity > Decimal::from(999) {
            return Err(AppError::bad("Una cantidad es demasiado alta."));
        }
    }

    let ids: Vec<Uuid> = items.iter().map(|i| i.product_id).collect();
    let products: Vec<ProductRow> = sqlx::query_as(
        r#"
        select p.id, p.name, p.price, c.kind as category_kind, p.is_sellable, p.active
        from products p
        left join categories c on c.id = p.category_id
        where p.id = any($1)
        "#,
    )
    .bind(&ids)
    .fetch_all(&mut **tx)
    .await?;

    for item in items {
        let Some(p) = products.iter().find(|p| p.id == item.product_id) else {
            return Err(AppError::bad("Uno de los productos ya no existe."));
        };
        if !p.active || !p.is_sellable {
            return Err(AppError::bad(format!(
                "«{}» no está disponible para la venta.",
                p.name
            )));
        }
    }

    Ok(products)
}

fn clean_notes(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.chars().take(500).collect())
    }
}

async fn strict_stock_enabled(tx: &mut Transaction<'_, Postgres>) -> AppResult<bool> {
    Ok(sqlx::query_scalar(
        "select coalesce((select value = 'true' from settings where key = 'strict_stock'), false)",
    )
    .fetch_one(&mut **tx)
    .await?)
}

pub async fn create_order(
    state: &AppState,
    user: &AuthUser,
    input: CreateOrderInput,
) -> AppResult<Uuid> {
    let first_name = input.first_name.trim();
    let last_name = input.last_name.trim();
    if first_name.is_empty() || last_name.is_empty() {
        return Err(AppError::bad(
            "Nombre y apellido del cliente son obligatorios.",
        ));
    }
    if input.guests < 1 {
        return Err(AppError::bad(
            "El número de comensales debe ser al menos 1.",
        ));
    }
    let document = input.document.trim();
    let document_type = input.document_type.trim();
    if !document.is_empty() && !matches!(document_type, "V" | "E" | "J") {
        return Err(AppError::bad(
            "Selecciona si el documento es Venezolano (V), Extranjero (E) o Jurídico (J).",
        ));
    }
    let document = if let Some(prefix) = ["V-", "E-", "J-"]
        .iter()
        .find(|prefix| document.starts_with(**prefix))
    {
        if prefix.trim_end_matches('-') != document_type {
            return Err(AppError::bad(
                "El prefijo del documento no coincide con el tipo seleccionado.",
            ));
        }
        document[2..].trim()
    } else {
        document
    };
    let document = clean_notes(document);
    let document_type = document.as_ref().map(|_| document_type.to_string());

    let mut tx = state.db.begin().await?;
    let strict = strict_stock_enabled(&mut tx).await?;

    let table_number: Option<i32> =
        sqlx::query_scalar("select number from dining_tables where id = $1 and active for update")
            .bind(input.table_id)
            .fetch_optional(&mut *tx)
            .await?;
    let Some(table_number) = table_number else {
        return Err(AppError::bad("La mesa no existe o está inactiva."));
    };

    let existing: Option<i64> = sqlx::query_scalar(
        "select number from orders
         where table_id = $1 and status not in ('paid', 'cancelled')
         limit 1",
    )
    .bind(input.table_id)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(number) = existing {
        return Err(AppError::bad(format!(
            "La mesa {table_number} ya tiene la comanda #{number} activa."
        )));
    }

    let products = load_sellable_products(&mut tx, &input.items).await?;

    let mut total = Decimal::ZERO;
    for item in &input.items {
        let product = products.iter().find(|p| p.id == item.product_id).unwrap();
        total += (product.price * item.quantity).round_dp(2);
    }
    total = total.round_dp(2);

    let (order_id, order_number): (Uuid, i64) = sqlx::query_as(
        r#"
        insert into orders
            (table_id, customer_first_name, customer_last_name, customer_document, customer_document_type,
             guests, status, notes, total, created_by, confirmed_by, confirmed_at)
        values ($1, $2, $3, $4, $5, $6, 'confirmed', $7, $8, $9, $9, now())
        returning id, number
        "#,
    )
    .bind(input.table_id)
    .bind(first_name)
    .bind(last_name)
    .bind(document)
    .bind(document_type)
    .bind(input.guests)
    .bind(clean_notes(&input.notes))
    .bind(total)
    .bind(user.id)
    .fetch_one(&mut *tx)
    .await?;

    for item in &input.items {
        let product = products.iter().find(|p| p.id == item.product_id).unwrap();
        let line_total = (product.price * item.quantity).round_dp(2);
        sqlx::query(
            r#"
            insert into order_items
                (order_id, product_id, product_name, category_kind, unit_price,
                 quantity, line_total, notes, status, created_version, created_by)
            values ($1, $2, $3, $4, $5, $6, $7, $8, 'pending', 1, $9)
            "#,
        )
        .bind(order_id)
        .bind(product.id)
        .bind(&product.name)
        .bind(&product.category_kind)
        .bind(product.price)
        .bind(item.quantity)
        .bind(line_total)
        .bind(item.notes.as_deref().and_then(clean_notes))
        .bind(user.id)
        .execute(&mut *tx)
        .await?;

        stock::apply_order_line(
            &mut tx,
            product.id,
            item.quantity,
            -1,
            "sale",
            order_id,
            Some(user.id),
            strict,
        )
        .await?;
    }

    audit::log_tx(
        &mut tx,
        Some(user),
        "comanda.creada",
        "order",
        order_id,
        json!({ "number": order_number, "mesa": table_number, "total": total.to_string() }),
    )
    .await?;

    tx.commit().await?;
    Ok(order_id)
}

async fn recalc_order(
    tx: &mut Transaction<'_, Postgres>,
    order_id: Uuid,
) -> AppResult<(String, Decimal)> {
    #[derive(sqlx::FromRow)]
    struct Counts {
        pending: i64,
        active: i64,
        total: Option<Decimal>,
    }

    let counts: Counts = sqlx::query_as(
        r#"
        select
            count(*) filter (where status in ('pending', 'preparing')) as pending,
            count(*) filter (where status <> 'cancelled') as active,
            coalesce(sum(line_total) filter (where status <> 'cancelled'), 0) as total
        from order_items where order_id = $1
        "#,
    )
    .bind(order_id)
    .fetch_one(&mut **tx)
    .await?;

    let total = counts.total.unwrap_or(Decimal::ZERO).round_dp(2);
    let status = if counts.active == 0 {
        "cancelled"
    } else if counts.pending > 0 {
        "preparing"
    } else {
        "ready"
    };

    sqlx::query("update orders set status = $2, total = $3, updated_at = now() where id = $1")
        .bind(order_id)
        .bind(status)
        .bind(total)
        .execute(&mut **tx)
        .await?;

    Ok((status.to_string(), total))
}

pub struct ModifyOrderInput {
    pub add: Vec<NewItem>,
    pub remove: Vec<Uuid>,
    pub modify: Vec<ModifyItem>,
}

/// Agrega y/o quita líneas de una comanda ya confirmada. Cada cambio sube la
/// versión y deja la etiqueta MODIFICADA con el detalle para cocina.
pub async fn modify_order(
    state: &AppState,
    user: &AuthUser,
    order_id: Uuid,
    input: ModifyOrderInput,
) -> AppResult<()> {
    if input.add.is_empty() && input.remove.is_empty() && input.modify.is_empty() {
        return Err(AppError::bad("No hay cambios para aplicar."));
    }

    let mut tx = state.db.begin().await?;
    let strict = strict_stock_enabled(&mut tx).await?;

    #[derive(sqlx::FromRow)]
    struct OrderRow {
        number: i64,
        status: String,
        version: i32,
        table_number: i32,
    }

    let order: Option<OrderRow> = sqlx::query_as(
        r#"
        select o.number, o.status, o.version, t.number as table_number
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
    if order.status == "paid" || order.status == "cancelled" {
        return Err(AppError::bad(
            "La comanda ya está pagada o cancelada y no puede modificarse.",
        ));
    }

    let new_version = order.version + 1;

    // Quitar líneas
    for item_id in &input.remove {
        #[derive(sqlx::FromRow)]
        struct ItemRow {
            id: Uuid,
            product_id: Option<Uuid>,
            product_name: String,
            quantity: Decimal,
            status: String,
        }

        let item: Option<ItemRow> = sqlx::query_as(
            "select id, product_id, product_name, quantity, status
             from order_items where id = $1 and order_id = $2 for update",
        )
        .bind(item_id)
        .bind(order_id)
        .fetch_optional(&mut *tx)
        .await?;

        let Some(item) = item else { continue };
        if item.status == "cancelled" {
            continue;
        }

        sqlx::query(
            "update order_items
             set status = 'cancelled', cancelled_version = $2,
                 cancel_reason = 'Eliminado en modificación', updated_at = now()
             where id = $1",
        )
        .bind(item.id)
        .bind(new_version)
        .execute(&mut *tx)
        .await?;

        if let Some(product_id) = item.product_id {
            stock::apply_order_line(
                &mut tx,
                product_id,
                item.quantity,
                1,
                "return",
                order_id,
                Some(user.id),
                strict,
            )
            .await?;
        }

        sqlx::query(
            "insert into order_modifications
                (order_id, version, change_type, item_name, quantity, note, created_by)
             values ($1, $2, 'remove', $3, $4, 'Quitado de la comanda', $5)",
        )
        .bind(order_id)
        .bind(new_version)
        .bind(&item.product_name)
        .bind(item.quantity)
        .bind(user.id)
        .execute(&mut *tx)
        .await?;
    }

    // Modificar notas de líneas existentes
    for item in &input.modify {
        #[derive(sqlx::FromRow)]
        struct ItemNoteRow {
            product_name: String,
            notes: Option<String>,
        }

        let row: Option<ItemNoteRow> = sqlx::query_as(
            "select product_name, notes from order_items where id = $1 and order_id = $2 for update",
        )
        .bind(item.id)
        .bind(order_id)
        .fetch_optional(&mut *tx)
        .await?;
        let Some((product_name, current_notes)) = row.map(|r| (r.product_name, r.notes)) else {
            continue;
        };

        let new_notes = item.notes.as_deref().and_then(clean_notes);
        let current = current_notes.as_deref().unwrap_or("");
        let next = new_notes.as_deref().unwrap_or("").to_string();
        if current == next {
            continue;
        }

        sqlx::query(
            "update order_items
             set notes = $1, updated_at = now()
             where id = $2",
        )
        .bind(new_notes)
        .bind(item.id)
        .execute(&mut *tx)
        .await?;

        sqlx::query(
            "insert into order_modifications
                (order_id, version, change_type, item_name, quantity, note, created_by)
             values ($1, $2, 'note', $3, null, $4, $5)",
        )
        .bind(order_id)
        .bind(new_version)
        .bind(&product_name)
        .bind(format!("Nota: {}", next))
        .bind(user.id)
        .execute(&mut *tx)
        .await?;
    }

    // Agregar líneas nuevas
    if !input.add.is_empty() {
        let products = load_sellable_products(&mut tx, &input.add).await?;

        for item in &input.add {
            let product = products.iter().find(|p| p.id == item.product_id).unwrap();
            let line_total = (product.price * item.quantity).round_dp(2);

            sqlx::query(
                r#"
                insert into order_items
                    (order_id, product_id, product_name, category_kind, unit_price,
                     quantity, line_total, notes, status, created_version, created_by)
                values ($1, $2, $3, $4, $5, $6, $7, $8, 'pending', $9, $10)
                "#,
            )
            .bind(order_id)
            .bind(product.id)
            .bind(&product.name)
            .bind(&product.category_kind)
            .bind(product.price)
            .bind(item.quantity)
            .bind(line_total)
            .bind(item.notes.as_deref().and_then(clean_notes))
            .bind(new_version)
            .bind(user.id)
            .execute(&mut *tx)
            .await?;

            stock::apply_order_line(
                &mut tx,
                product.id,
                item.quantity,
                -1,
                "sale",
                order_id,
                Some(user.id),
                strict,
            )
            .await?;

            sqlx::query(
                "insert into order_modifications
                    (order_id, version, change_type, item_name, quantity, note, created_by)
                 values ($1, $2, 'add', $3, $4, 'Agregado a la comanda', $5)",
            )
            .bind(order_id)
            .bind(new_version)
            .bind(&product.name)
            .bind(item.quantity)
            .bind(user.id)
            .execute(&mut *tx)
            .await?;
        }
    }

    let (status, total) = recalc_order(&mut tx, order_id).await?;
    if status == "cancelled" {
        // Se quitaron todas las líneas: se reactiva la comanda vacía en lugar de
        // dejarla en un estado inconsistente.
        sqlx::query("update orders set status = 'confirmed' where id = $1")
            .bind(order_id)
            .execute(&mut *tx)
            .await?;
    }

    sqlx::query(
        "update orders
         set version = $2, is_modified = true, modified_at = now(), updated_at = now()
         where id = $1",
    )
    .bind(order_id)
    .bind(new_version)
    .execute(&mut *tx)
    .await?;

    audit::log_tx(
        &mut tx,
        Some(user),
        "comanda.modificada",
        "order",
        order_id,
        json!({
            "number": order.number,
            "mesa": order.table_number,
            "version": new_version,
            "agregados": input.add.len(),
            "quitados": input.remove.len(),
            "total": total.to_string()
        }),
    )
    .await?;

    tx.commit().await?;
    Ok(())
}

pub async fn cancel_order(
    state: &AppState,
    user: &AuthUser,
    order_id: Uuid,
    reason: &str,
) -> AppResult<()> {
    let strict = state.settings.read().await.strict_stock;
    let mut tx = state.db.begin().await?;

    #[derive(sqlx::FromRow)]
    struct OrderRow {
        number: i64,
        status: String,
        version: i32,
        table_number: i32,
    }

    let order: Option<OrderRow> = sqlx::query_as(
        r#"
        select o.number, o.status, o.version, t.number as table_number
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
        return Err(AppError::bad("No se puede cancelar una comanda pagada."));
    }
    if order.status == "cancelled" {
        return Err(AppError::bad("La comanda ya está cancelada."));
    }

    #[derive(sqlx::FromRow)]
    struct ItemRow {
        product_id: Option<Uuid>,
        quantity: Decimal,
    }

    let items: Vec<ItemRow> = sqlx::query_as(
        "select product_id, quantity from order_items
         where order_id = $1 and status <> 'cancelled' for update",
    )
    .bind(order_id)
    .fetch_all(&mut *tx)
    .await?;

    for item in &items {
        if let Some(product_id) = item.product_id {
            stock::apply_order_line(
                &mut tx,
                product_id,
                item.quantity,
                1,
                "return",
                order_id,
                Some(user.id),
                strict,
            )
            .await?;
        }
    }

    sqlx::query(
        "update order_items
         set status = 'cancelled', cancelled_version = $2,
             cancel_reason = 'Comanda cancelada', updated_at = now()
         where order_id = $1 and status <> 'cancelled'",
    )
    .bind(order_id)
    .bind(order.version + 1)
    .execute(&mut *tx)
    .await?;

    sqlx::query(
        "update orders
         set status = 'cancelled', cancelled_at = now(), cancel_reason = $2,
             version = version + 1, updated_at = now()
         where id = $1",
    )
    .bind(order_id)
    .bind(clean_notes(reason))
    .execute(&mut *tx)
    .await?;

    sqlx::query(
        "insert into order_modifications
            (order_id, version, change_type, item_name, note, created_by)
         values ($1, $2, 'cancel', 'Comanda completa', $3, $4)",
    )
    .bind(order_id)
    .bind(order.version + 1)
    .bind(clean_notes(reason))
    .bind(user.id)
    .execute(&mut *tx)
    .await?;

    audit::log_tx(
        &mut tx,
        Some(user),
        "comanda.cancelada",
        "order",
        order_id,
        json!({ "number": order.number, "mesa": order.table_number, "motivo": reason }),
    )
    .await?;

    tx.commit().await?;
    Ok(())
}

pub async fn mark_item_ready(state: &AppState, user: &AuthUser, item_id: Uuid) -> AppResult<Uuid> {
    let mut tx = state.db.begin().await?;

    #[derive(sqlx::FromRow)]
    struct ItemRow {
        order_id: Uuid,
        status: String,
        order_status: String,
    }

    let item: Option<ItemRow> = sqlx::query_as(
        r#"
        select i.order_id, i.status, o.status as order_status
        from order_items i join orders o on o.id = i.order_id
        where i.id = $1 for update of i
        "#,
    )
    .bind(item_id)
    .fetch_optional(&mut *tx)
    .await?;

    let Some(item) = item else {
        return Err(AppError::NotFound("la línea de la comanda"));
    };
    if item.status == "cancelled" {
        return Err(AppError::bad("Esta línea fue cancelada."));
    }
    if item.order_status == "cancelled" || item.order_status == "paid" {
        return Err(AppError::bad("La comanda ya está cerrada."));
    }

    sqlx::query(
        "update order_items set status = 'ready', ready_by = $2, ready_at = now(), updated_at = now()
         where id = $1",
    )
    .bind(item_id)
    .bind(user.id)
    .execute(&mut *tx)
    .await?;

    #[derive(sqlx::FromRow)]
    struct Counts {
        pending: i64,
        active: i64,
    }
    let counts: Counts = sqlx::query_as(
        "select
            count(*) filter (where status in ('pending', 'preparing')) as pending,
            count(*) filter (where status <> 'cancelled') as active
         from order_items where order_id = $1",
    )
    .bind(item.order_id)
    .fetch_one(&mut *tx)
    .await?;

    let next_status = if counts.pending > 0 {
        "preparing"
    } else if counts.active > 0 {
        "ready"
    } else {
        "cancelled"
    };

    sqlx::query(
        "update orders set status = $2, updated_at = now() where id = $1
                 and status not in ('payment_pending', 'paid', 'cancelled')",
    )
    .bind(item.order_id)
    .bind(next_status)
    .execute(&mut *tx)
    .await?;

    audit::log_tx(
        &mut tx,
        Some(user),
        "cocina.linea_lista",
        "order",
        item.order_id,
        json!({ "item_id": item_id.to_string() }),
    )
    .await?;

    tx.commit().await?;
    Ok(item.order_id)
}

pub async fn mark_order_ready(state: &AppState, user: &AuthUser, order_id: Uuid) -> AppResult<()> {
    let mut tx = state.db.begin().await?;

    let updated = sqlx::query(
        "update order_items set status = 'ready', ready_by = $2, ready_at = now(), updated_at = now()
         where order_id = $1 and status in ('pending', 'preparing')",
    )
    .bind(order_id)
    .bind(user.id)
    .execute(&mut *tx)
    .await?
    .rows_affected();

    #[derive(sqlx::FromRow)]
    struct Counts {
        active: i64,
    }
    let counts: Counts = sqlx::query_as(
        "select count(*) filter (where status <> 'cancelled') as active
         from order_items where order_id = $1",
    )
    .bind(order_id)
    .fetch_one(&mut *tx)
    .await?;

    if counts.active > 0 {
        sqlx::query(
            "update orders set status = 'ready', updated_at = now() where id = $1
                     and status not in ('payment_pending', 'paid', 'cancelled')",
        )
        .bind(order_id)
        .execute(&mut *tx)
        .await?;
    }

    audit::log_tx(
        &mut tx,
        Some(user),
        "cocina.comanda_lista",
        "order",
        order_id,
        json!({ "lineas": updated }),
    )
    .await?;

    tx.commit().await?;
    Ok(())
}

/// Marca la comanda como lista para cobro (precuenta emitida).
pub async fn mark_payment_pending(
    state: &AppState,
    user: &AuthUser,
    order_id: Uuid,
) -> AppResult<()> {
    let mut tx = state.db.begin().await?;
    let status: Option<String> =
        sqlx::query_scalar("select status from orders where id = $1 for update")
            .bind(order_id)
            .fetch_optional(&mut *tx)
            .await?;
    let Some(status) = status else {
        return Err(AppError::NotFound("la comanda"));
    };
    if status == "paid" || status == "cancelled" {
        return Err(AppError::bad("La comanda ya está cerrada."));
    }

    sqlx::query("update orders set status = 'payment_pending', updated_at = now() where id = $1")
        .bind(order_id)
        .execute(&mut *tx)
        .await?;

    audit::log_tx(
        &mut tx,
        Some(user),
        "comanda.precuenta",
        "order",
        order_id,
        json!({ "estado_anterior": status }),
    )
    .await?;

    tx.commit().await?;
    Ok(())
}
