use rust_decimal::Decimal;
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

use crate::{
    audit,
    auth::AuthUser,
    error::{AppError, AppResult},
};

/// Aplica consumo (+) o reposición (-) de stock para una línea de comanda.
/// direction = -1 descuenta, +1 devuelve.
#[allow(clippy::too_many_arguments)]
pub async fn apply_order_line(
    tx: &mut Transaction<'_, Postgres>,
    product_id: Uuid,
    quantity: Decimal,
    direction: i16,
    movement_type: &str,
    order_id: Uuid,
    user_id: Option<Uuid>,
    strict: bool,
) -> AppResult<()> {
    #[derive(sqlx::FromRow)]
    struct ProductInfo {
        name: String,
        product_type: String,
        track_stock: bool,
    }

    let product: Option<ProductInfo> =
        sqlx::query_as("select name, product_type, track_stock from products where id = $1")
            .bind(product_id)
            .fetch_optional(&mut **tx)
            .await?;

    let Some(product) = product else {
        return Ok(());
    };
    if !should_apply_stock(
        &product.product_type,
        product.track_stock,
        strict,
        direction,
    ) {
        return Ok(());
    }

    match product.product_type.as_str() {
        "prepared" => {
            if direction > 0 && movement_type == "return" {
                let was_finished_stock_sale: bool = sqlx::query_scalar(
                    "select exists (
                        select 1 from stock_movements
                        where product_id = $1 and reference_type = 'order'
                          and reference_id = $2 and movement_type = 'sale'
                    )",
                )
                .bind(product_id)
                .bind(order_id)
                .fetch_one(&mut **tx)
                .await?;

                if !was_finished_stock_sale {
                    apply_recipe_ingredients(
                        tx, product_id, quantity, direction, "return", order_id, user_id, strict,
                    )
                    .await?;
                    return Ok(());
                }
            }

            let delta = quantity.round_dp(3) * Decimal::from(direction);
            apply_delta(
                tx,
                product_id,
                delta,
                movement_type,
                "order",
                order_id,
                user_id,
                strict,
            )
            .await?;
        }
        "simple" => {
            let delta = quantity.round_dp(3) * Decimal::from(direction);
            apply_delta(
                tx,
                product_id,
                delta,
                movement_type,
                "order",
                order_id,
                user_id,
                strict,
            )
            .await?;
        }
        _ => {}
    }

    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn apply_recipe_ingredients(
    tx: &mut Transaction<'_, Postgres>,
    product_id: Uuid,
    quantity: Decimal,
    direction: i16,
    movement_type: &str,
    reference_id: Uuid,
    user_id: Option<Uuid>,
    strict: bool,
) -> AppResult<()> {
    let recipe: Option<(Uuid, Decimal)> =
        sqlx::query_as("select id, yield_quantity from recipes where product_id = $1 and active")
            .bind(product_id)
            .fetch_optional(&mut **tx)
            .await?;
    let Some((recipe_id, yield_quantity)) = recipe else {
        let name: String = sqlx::query_scalar("select name from products where id = $1")
            .bind(product_id)
            .fetch_one(&mut **tx)
            .await?;
        return Err(AppError::bad(format!(
            "El producto «{}» está marcado como preparado pero no tiene receta activa.",
            name
        )));
    };

    let ingredients: Vec<(Uuid, Decimal)> = sqlx::query_as(
        "select ingredient_id, quantity from recipe_items
         where recipe_id = $1 order by ingredient_id",
    )
    .bind(recipe_id)
    .fetch_all(&mut **tx)
    .await?;
    if ingredients.is_empty() {
        return Err(AppError::bad(
            "No se puede procesar el preparado: su receta no tiene ingredientes.",
        ));
    }

    let factor = quantity / yield_quantity;
    for (ingredient_id, ingredient_quantity) in ingredients {
        let delta = (ingredient_quantity * factor).round_dp(3) * Decimal::from(direction);
        apply_delta(
            tx,
            ingredient_id,
            delta,
            movement_type,
            "order",
            reference_id,
            user_id,
            strict,
        )
        .await?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub async fn apply_delta(
    tx: &mut Transaction<'_, Postgres>,
    product_id: Uuid,
    delta: Decimal,
    movement_type: &str,
    reference_type: &str,
    reference_id: Uuid,
    user_id: Option<Uuid>,
    strict: bool,
) -> AppResult<()> {
    if delta.is_zero() {
        return Ok(());
    }

    sqlx::query("insert into stocks (product_id) values ($1) on conflict (product_id) do nothing")
        .bind(product_id)
        .execute(&mut **tx)
        .await?;

    #[derive(sqlx::FromRow)]
    struct StockRow {
        quantity: Decimal,
        name: String,
    }

    let current: Option<StockRow> = sqlx::query_as(
        "select s.quantity, p.name from stocks s join products p on p.id = s.product_id
         where s.product_id = $1 for update of s",
    )
    .bind(product_id)
    .fetch_optional(&mut **tx)
    .await?;

    let Some(current) = current else {
        return Ok(());
    };

    if insufficient_stock(strict, current.quantity, delta) {
        return Err(AppError::bad(format!(
            "Stock insuficiente de «{}»: disponible {}, requerido {}.",
            current.name,
            crate::format::qty(current.quantity),
            crate::format::qty(-delta)
        )));
    }

    sqlx::query(
        "update stocks set quantity = quantity + $2, updated_at = now() where product_id = $1",
    )
    .bind(product_id)
    .bind(delta)
    .execute(&mut **tx)
    .await?;

    sqlx::query(
        "insert into stock_movements
            (product_id, movement_type, quantity, reference_type, reference_id, created_by)
         values ($1, $2, $3, $4, $5, $6)",
    )
    .bind(product_id)
    .bind(movement_type)
    .bind(delta)
    .bind(reference_type)
    .bind(reference_id)
    .bind(user_id)
    .execute(&mut **tx)
    .await?;

    Ok(())
}

pub async fn produce_prepared(
    db: &PgPool,
    product_id: Uuid,
    quantity: Decimal,
    notes: &str,
    user: &AuthUser,
) -> AppResult<Uuid> {
    if quantity <= Decimal::ZERO || quantity > Decimal::from(999) {
        return Err(AppError::bad(
            "La cantidad a producir debe ser mayor a cero y no superar 999.",
        ));
    }

    let mut tx = db.begin().await?;
    #[derive(sqlx::FromRow)]
    struct Product {
        name: String,
        product_type: String,
        active: bool,
    }
    let product: Option<Product> =
        sqlx::query_as("select name, product_type, active from products where id = $1 for update")
            .bind(product_id)
            .fetch_optional(&mut *tx)
            .await?;
    let Some(product) = product else {
        return Err(AppError::NotFound("el producto"));
    };
    if product.product_type != "prepared" || !product.active {
        return Err(AppError::bad(
            "Solo se pueden producir productos preparados activos.",
        ));
    }

    let recipe: Option<(Uuid, Decimal)> =
        sqlx::query_as("select id, yield_quantity from recipes where product_id = $1 and active")
            .bind(product_id)
            .fetch_optional(&mut *tx)
            .await?;
    let Some((recipe_id, yield_quantity)) = recipe else {
        return Err(AppError::bad(
            "Configura una receta activa antes de producir este producto.",
        ));
    };
    let ingredients: Vec<(Uuid, Decimal)> = sqlx::query_as(
        "select ingredient_id, quantity from recipe_items
         where recipe_id = $1 order by ingredient_id",
    )
    .bind(recipe_id)
    .fetch_all(&mut *tx)
    .await?;
    if ingredients.is_empty() {
        return Err(AppError::bad(
            "Agrega ingredientes a la receta antes de producir este producto.",
        ));
    }

    let batch_id = Uuid::new_v4();
    sqlx::query(
        "insert into production_batches (id, product_id, quantity, created_by, notes)
         values ($1, $2, $3, $4, nullif($5, ''))",
    )
    .bind(batch_id)
    .bind(product_id)
    .bind(quantity)
    .bind(user.id)
    .bind(notes.trim().chars().take(500).collect::<String>())
    .execute(&mut *tx)
    .await?;

    let factor = quantity / yield_quantity;
    for (ingredient_id, ingredient_quantity) in &ingredients {
        let consumed = (ingredient_quantity * factor).round_dp(3);
        apply_delta(
            &mut tx,
            *ingredient_id,
            -consumed,
            "production",
            "production",
            batch_id,
            Some(user.id),
            true,
        )
        .await?;
    }
    apply_delta(
        &mut tx,
        product_id,
        quantity,
        "production",
        "production",
        batch_id,
        Some(user.id),
        true,
    )
    .await?;

    audit::log_tx(
        &mut tx,
        Some(user),
        "inventario.produccion",
        "production_batch",
        batch_id,
        serde_json::json!({
            "producto": product.name,
            "cantidad": quantity.to_string(),
            "ingredientes": ingredients.len()
        }),
    )
    .await?;
    tx.commit().await?;
    Ok(batch_id)
}

fn insufficient_stock(strict: bool, current: Decimal, delta: Decimal) -> bool {
    strict && delta.is_sign_negative() && current + delta < Decimal::ZERO
}

fn should_apply_stock(product_type: &str, track_stock: bool, strict: bool, direction: i16) -> bool {
    product_type == "prepared" || track_stock || (strict && direction < 0)
}

/// Ajuste manual de inventario (positivo o negativo) con motivo.
pub async fn adjust_stock(
    db: &PgPool,
    product_id: Uuid,
    delta: Decimal,
    reason: &str,
    user_id: Uuid,
) -> AppResult<()> {
    if delta.is_zero() {
        return Err(AppError::bad("La cantidad del ajuste no puede ser cero."));
    }
    let mut tx = db.begin().await?;

    sqlx::query("insert into stocks (product_id) values ($1) on conflict (product_id) do nothing")
        .bind(product_id)
        .execute(&mut *tx)
        .await?;

    sqlx::query(
        "update stocks set quantity = quantity + $2, updated_at = now() where product_id = $1",
    )
    .bind(product_id)
    .bind(delta)
    .execute(&mut *tx)
    .await?;

    sqlx::query(
        "insert into stock_movements
            (product_id, movement_type, quantity, reference_type, note, created_by)
         values ($1, 'adjustment', $2, 'manual', $3, $4)",
    )
    .bind(product_id)
    .bind(delta)
    .bind(reason)
    .bind(user_id)
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(())
}

/// Entrada de mercancía por compra: sube stock y actualiza costo unitario.
pub async fn receive_purchase_line(
    tx: &mut Transaction<'_, Postgres>,
    product_id: Uuid,
    quantity: Decimal,
    unit_cost: Decimal,
    purchase_id: Uuid,
    user_id: Uuid,
) -> AppResult<()> {
    sqlx::query(
        "insert into stocks (product_id, quantity, unit_cost)
         values ($1, $2, $3)
         on conflict (product_id) do update
            set quantity = stocks.quantity + excluded.quantity,
                unit_cost = excluded.unit_cost,
                updated_at = now()",
    )
    .bind(product_id)
    .bind(quantity)
    .bind(unit_cost)
    .execute(&mut **tx)
    .await?;

    sqlx::query(
        "insert into stock_movements
            (product_id, movement_type, quantity, unit_cost, reference_type, reference_id, created_by)
         values ($1, 'purchase', $2, $3, 'purchase', $4, $5)",
    )
    .bind(product_id)
    .bind(quantity)
    .bind(unit_cost)
    .bind(purchase_id)
    .bind(user_id)
    .execute(&mut **tx)
    .await?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{insufficient_stock, should_apply_stock};
    use rust_decimal::Decimal;

    #[test]
    fn strict_stock_rejects_sales_below_zero_but_allows_exact_balance() {
        assert!(insufficient_stock(true, Decimal::ZERO, Decimal::from(-1)));
        assert!(!insufficient_stock(
            true,
            Decimal::from(2),
            Decimal::from(-2)
        ));
        assert!(!insufficient_stock(false, Decimal::ZERO, Decimal::from(-1)));
    }

    #[test]
    fn strict_stock_enforces_untracked_sales_without_creating_stock_on_return() {
        assert!(should_apply_stock("simple", false, true, -1));
        assert!(!should_apply_stock("simple", false, true, 1));
        assert!(!should_apply_stock("simple", false, false, -1));
        assert!(should_apply_stock("simple", true, false, 1));
    }

    #[test]
    fn prepared_products_always_use_finished_stock() {
        assert!(should_apply_stock("prepared", true, false, -1));
        assert!(should_apply_stock("prepared", false, true, -1));
        assert!(should_apply_stock("prepared", false, true, 1));
    }
}
