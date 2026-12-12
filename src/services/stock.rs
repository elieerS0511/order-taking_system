use rust_decimal::Decimal;
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

use crate::error::{AppError, AppResult};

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
    if !product.track_stock {
        return Ok(());
    }

    match product.product_type.as_str() {
        "prepared" => {
            #[derive(sqlx::FromRow)]
            struct RecipeRow {
                yield_quantity: Decimal,
            }
            let recipe: Option<RecipeRow> = sqlx::query_as(
                "select yield_quantity from recipes where product_id = $1 and active",
            )
            .bind(product_id)
            .fetch_optional(&mut **tx)
            .await?;

            let Some(recipe) = recipe else {
                return Err(AppError::bad(format!(
                    "El producto «{}» está marcado como preparado pero no tiene receta activa.",
                    product.name
                )));
            };

            let ingredients: Vec<(Uuid, Decimal)> = sqlx::query_as(
                "select ingredient_id, quantity from recipe_items where recipe_id =
                    (select id from recipes where product_id = $1 and active)",
            )
            .bind(product_id)
            .fetch_all(&mut **tx)
            .await?;

            let factor = quantity / recipe.yield_quantity;
            for (ingredient_id, ingredient_qty) in ingredients {
                let delta = (ingredient_qty * factor).round_dp(3) * Decimal::from(direction);
                apply_delta(
                    tx,
                    ingredient_id,
                    delta,
                    movement_type,
                    order_id,
                    user_id,
                    strict,
                )
                .await?;
            }
        }
        "simple" => {
            let delta = quantity.round_dp(3) * Decimal::from(direction);
            apply_delta(
                tx,
                product_id,
                delta,
                movement_type,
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
pub async fn apply_delta(
    tx: &mut Transaction<'_, Postgres>,
    product_id: Uuid,
    delta: Decimal,
    movement_type: &str,
    order_id: Uuid,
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
         values ($1, $2, $3, 'order', $4, $5)",
    )
    .bind(product_id)
    .bind(movement_type)
    .bind(delta)
    .bind(order_id)
    .bind(user_id)
    .execute(&mut **tx)
    .await?;

    Ok(())
}

fn insufficient_stock(strict: bool, current: Decimal, delta: Decimal) -> bool {
    strict && delta.is_sign_negative() && current + delta < Decimal::ZERO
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
    use super::insufficient_stock;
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
}
