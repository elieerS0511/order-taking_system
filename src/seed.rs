use rust_decimal::Decimal;
use sqlx::PgPool;
use uuid::Uuid;

use crate::{auth::hash_password, error::AppResult, state::AppState};

pub async fn bootstrap(state: &AppState) -> AppResult<()> {
    let users: i64 = sqlx::query_scalar("select count(*) from users")
        .fetch_one(&state.db)
        .await?;

    if users == 0 {
        create_user(
            &state.db,
            &state.cfg.admin_name,
            &state.cfg.admin_email,
            &state.cfg.admin_password,
            "admin",
        )
        .await?;
        tracing::info!(email = %state.cfg.admin_email, "administrador inicial creado");
    }

    if state.cfg.seed_demo {
        seed_demo(state).await?;
    }

    Ok(())
}

async fn create_user(
    db: &PgPool,
    name: &str,
    email: &str,
    password: &str,
    role: &str,
) -> AppResult<Uuid> {
    let hash = hash_password(password)?;
    let id: Uuid = sqlx::query_scalar(
        "insert into users (full_name, email, password_hash, role)
         values ($1, $2, $3, $4)
         on conflict (email) do nothing
         returning id",
    )
    .bind(name)
    .bind(email.to_lowercase())
    .bind(hash)
    .bind(role)
    .fetch_optional(db)
    .await?
    .ok_or_else(|| crate::error::AppError::bad("el usuario demo ya existe"))?;
    Ok(id)
}

async fn seed_demo(state: &AppState) -> AppResult<()> {
    let db = &state.db;

    let tables: i64 = sqlx::query_scalar("select count(*) from dining_tables")
        .fetch_one(db)
        .await?;
    if tables == 0 {
        for number in 1..=10 {
            sqlx::query(
                "insert into dining_tables (number, label, zone, capacity)
                 values ($1, $2, $3, $4)",
            )
            .bind(number)
            .bind(format!("Mesa {number}"))
            .bind(if number <= 5 { "Salón" } else { "Terraza" })
            .bind(if number % 3 == 0 { 6 } else { 4 })
            .execute(db)
            .await?;
        }
    }

    let categories: i64 = sqlx::query_scalar("select count(*) from categories")
        .fetch_one(db)
        .await?;
    if categories > 0 {
        return Ok(());
    }

    let cat_food = insert_category(db, "Comidas", "food", 1).await?;
    let cat_drinks = insert_category(db, "Bebidas", "drink", 2).await?;
    let cat_desserts = insert_category(db, "Postres", "dessert", 3).await?;
    let cat_ingredients = insert_category(db, "Ingredientes", "ingredient", 4).await?;

    let pan = insert_product(
        db,
        cat_ingredients,
        "Pan de hamburguesa",
        "ingredient",
        "0",
        "unidad",
        false,
        100,
        20,
        "0.50",
    )
    .await?;
    let carne = insert_product(
        db,
        cat_ingredients,
        "Carne de res",
        "ingredient",
        "0",
        "kg",
        false,
        20,
        5,
        "8.00",
    )
    .await?;
    let queso = insert_product(
        db,
        cat_ingredients,
        "Queso amarillo",
        "ingredient",
        "0",
        "kg",
        false,
        5,
        1,
        "6.00",
    )
    .await?;
    let lechuga = insert_product(
        db,
        cat_ingredients,
        "Lechuga",
        "ingredient",
        "0",
        "kg",
        false,
        3,
        1,
        "2.00",
    )
    .await?;
    let fresa = insert_product(
        db,
        cat_ingredients,
        "Fresa",
        "ingredient",
        "0",
        "kg",
        false,
        10,
        2,
        "4.00",
    )
    .await?;
    let azucar = insert_product(
        db,
        cat_ingredients,
        "Azúcar",
        "ingredient",
        "0",
        "kg",
        false,
        15,
        3,
        "1.20",
    )
    .await?;
    let leche = insert_product(
        db,
        cat_ingredients,
        "Leche",
        "ingredient",
        "0",
        "l",
        false,
        20,
        5,
        "1.00",
    )
    .await?;
    let hielo = insert_product(
        db,
        cat_ingredients,
        "Hielo",
        "ingredient",
        "0",
        "kg",
        false,
        8,
        2,
        "0.30",
    )
    .await?;

    insert_product(
        db, cat_drinks, "Refresco", "simple", "1.50", "unidad", true, 48, 12, "0.70",
    )
    .await?;
    insert_product(
        db,
        cat_drinks,
        "Agua mineral",
        "simple",
        "1.00",
        "unidad",
        true,
        60,
        12,
        "0.35",
    )
    .await?;
    insert_product(
        db, cat_drinks, "Malta", "simple", "1.80", "unidad", true, 24, 6, "0.90",
    )
    .await?;
    insert_product(
        db, cat_drinks, "Cerveza", "simple", "2.50", "unidad", true, 36, 12, "1.20",
    )
    .await?;
    insert_product(
        db,
        cat_desserts,
        "Brownie",
        "simple",
        "3.00",
        "unidad",
        true,
        10,
        3,
        "1.10",
    )
    .await?;

    let burguer = insert_product(
        db,
        cat_food,
        "Hamburguesa clásica",
        "prepared",
        "6.50",
        "unidad",
        true,
        0,
        0,
        "0",
    )
    .await?;
    let jugo = insert_product(
        db,
        cat_drinks,
        "Jugo natural de fresa",
        "prepared",
        "2.50",
        "unidad",
        true,
        0,
        0,
        "0",
    )
    .await?;

    insert_recipe(
        db,
        burguer,
        "1",
        &[
            (pan, "1"),
            (carne, "0.15"),
            (queso, "0.03"),
            (lechuga, "0.02"),
        ],
    )
    .await?;
    insert_recipe(
        db,
        jugo,
        "1",
        &[
            (fresa, "0.2"),
            (azucar, "0.05"),
            (leche, "0.05"),
            (hielo, "0.1"),
        ],
    )
    .await?;

    sqlx::query("insert into suppliers (name, contact_name, phone) values ('Distribuidora Central', 'María Pérez', '0414-0000000') on conflict (name) do nothing")
        .execute(db)
        .await?;

    let _ = create_user(
        db,
        "Laura Supervisora",
        "supervisor@comandera.local",
        &state.cfg.demo_password,
        "supervisor",
    )
    .await;
    let _ = create_user(
        db,
        "Carlos Cocinero",
        "cocinero@comandera.local",
        &state.cfg.demo_password,
        "cook",
    )
    .await;

    tracing::info!("datos de demostración cargados");
    Ok(())
}

async fn insert_category(db: &PgPool, name: &str, kind: &str, sort: i32) -> AppResult<Uuid> {
    let id: Uuid = sqlx::query_scalar(
        "insert into categories (name, kind, sort_order) values ($1, $2, $3)
         on conflict (name) do update set kind = excluded.kind returning id",
    )
    .bind(name)
    .bind(kind)
    .bind(sort)
    .fetch_one(db)
    .await?;
    Ok(id)
}

#[allow(clippy::too_many_arguments)]
async fn insert_product(
    db: &PgPool,
    category: Uuid,
    name: &str,
    kind: &str,
    price: &str,
    unit: &str,
    sellable: bool,
    stock: i64,
    min_stock: i64,
    cost: &str,
) -> AppResult<Uuid> {
    let price: Decimal = price.parse().unwrap_or_default();
    let cost: Decimal = cost.parse().unwrap_or_default();
    let quantity = Decimal::from(stock);
    let min_quantity = Decimal::from(min_stock);

    let id: Uuid = sqlx::query_scalar(
        "insert into products (category_id, name, product_type, price, unit, is_sellable, track_stock)
         values ($1, $2, $3, $4, $5, $6, true) returning id",
    )
    .bind(category)
    .bind(name)
    .bind(kind)
    .bind(price)
    .bind(unit)
    .bind(sellable)
    .fetch_one(db)
    .await?;

    sqlx::query(
        "insert into stocks (product_id, quantity, min_quantity, unit_cost) values ($1, $2, $3, $4)",
    )
    .bind(id)
    .bind(quantity)
    .bind(min_quantity)
    .bind(cost)
    .execute(db)
    .await?;

    if quantity > Decimal::ZERO {
        sqlx::query(
            "insert into stock_movements (product_id, movement_type, quantity, unit_cost, reference_type, note)
             values ($1, 'initial', $2, $3, 'manual', 'Carga demo')",
        )
        .bind(id)
        .bind(quantity)
        .bind(cost)
        .execute(db)
        .await?;
    }

    Ok(id)
}

async fn insert_recipe(
    db: &PgPool,
    product: Uuid,
    yield_quantity: &str,
    items: &[(Uuid, &str)],
) -> AppResult<()> {
    let yield_quantity: Decimal = yield_quantity.parse().unwrap_or(Decimal::ONE);
    let recipe: Uuid = sqlx::query_scalar(
        "insert into recipes (product_id, yield_quantity) values ($1, $2) returning id",
    )
    .bind(product)
    .bind(yield_quantity)
    .fetch_one(db)
    .await?;

    for (ingredient, quantity) in items {
        let quantity: Decimal = quantity.parse().unwrap_or_default();
        sqlx::query(
            "insert into recipe_items (recipe_id, ingredient_id, quantity) values ($1, $2, $3)",
        )
        .bind(recipe)
        .bind(ingredient)
        .bind(quantity)
        .execute(db)
        .await?;
    }
    Ok(())
}
