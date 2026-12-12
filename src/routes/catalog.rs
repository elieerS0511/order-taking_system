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
    state::AppState,
    web::{PageBase, base, ok_redirect, query_map, render},
};

fn checked(value: &Option<String>) -> bool {
    value.is_some()
}

// ---------------------------------------------------------------------------
// Listado de inventario
// ---------------------------------------------------------------------------
#[derive(Template)]
#[template(path = "inventory/index.html")]
struct IndexTemplate {
    base: PageBase,
    products: Vec<ProductCard>,
    categories: Vec<CategoryOption>,
    total_products: i64,
    ingredients: i64,
    low_stock: i64,
    stock_value: String,
    q: String,
    category: String,
    product_type: String,
    currency: String,
}

struct ProductCard {
    id: String,
    name: String,
    category: String,
    kind: String,
    type_label: String,
    price: String,
    stock: String,
    min_stock: String,
    unit: String,
    active: bool,
    low: bool,
    needs_recipe: bool,
    has_recipe: bool,
}

struct CategoryOption {
    id: String,
    name: String,
    kind: String,
    count: i64,
}

#[derive(sqlx::FromRow)]
struct ProductListRow {
    id: Uuid,
    name: String,
    category: String,
    kind: String,
    product_type: String,
    price: Decimal,
    unit: String,
    active: bool,
    quantity: Decimal,
    min_quantity: Decimal,
    has_recipe: bool,
}

#[derive(sqlx::FromRow)]
struct InvStats {
    total_products: i64,
    ingredients: i64,
    low_stock: i64,
    stock_value: Decimal,
}

fn type_label(value: &str) -> &'static str {
    match value {
        "prepared" => "Preparado",
        "ingredient" => "Ingrediente",
        _ => "Simple",
    }
}

pub async fn index(
    State(state): State<AppState>,
    user: AuthUser,
    uri: Uri,
) -> AppResult<Html<String>> {
    user.require(user.can_manage_catalog())?;
    let settings = state.settings_snapshot().await;
    let base = base(&user, &settings, "inventario", &uri);
    let params = query_map(&uri);
    let q = params.get("q").cloned().unwrap_or_default();
    let category = params.get("categoria").cloned().unwrap_or_default();
    let product_type = params.get("tipo").cloned().unwrap_or_default();
    let category_id: Option<Uuid> = category.parse().ok();

    let rows: Vec<ProductListRow> = sqlx::query_as(
        r#"
        select p.id, p.name, coalesce(c.name, 'Sin categoría') as category,
               coalesce(c.kind, 'other') as kind, p.product_type, p.price, p.unit, p.active,
               coalesce(s.quantity, 0) as quantity,
               coalesce(s.min_quantity, 0) as min_quantity,
               exists (select 1 from recipes r where r.product_id = p.id and r.active) as has_recipe
        from products p
        left join categories c on c.id = p.category_id
        left join stocks s on s.product_id = p.id
        where ($1 = '' or p.name ilike '%' || $1 || '%' or coalesce(p.sku,'') ilike '%' || $1 || '%')
          and ($2::uuid is null or p.category_id = $2)
          and ($3 = '' or p.product_type = $3)
        order by p.active desc, c.sort_order nulls last, p.name
        "#,
    )
    .bind(&q)
    .bind(category_id)
    .bind(&product_type)
    .fetch_all(&state.db)
    .await?;

    let cats: Vec<(Uuid, String, String, i64)> = sqlx::query_as(
        "select c.id, c.name, c.kind,
                (select count(*) from products p where p.category_id = c.id) as count
         from categories c where c.active order by c.sort_order, c.name",
    )
    .fetch_all(&state.db)
    .await?;

    let stats: InvStats = sqlx::query_as(
        r#"
        select
            (select count(*) from products where active) as total_products,
            (select count(*) from products where active and product_type = 'ingredient') as ingredients,
            (select count(*) from stocks s join products p on p.id = s.product_id
             where p.active and s.min_quantity > 0 and s.quantity <= s.min_quantity) as low_stock,
            (select coalesce(sum(s.quantity * s.unit_cost), 0) from stocks s
             join products p on p.id = s.product_id where p.active) as stock_value
        "#,
    )
    .fetch_one(&state.db)
    .await?;

    let products = rows
        .into_iter()
        .map(|p| {
            let low = p.min_quantity > Decimal::ZERO && p.quantity <= p.min_quantity;
            ProductCard {
                id: p.id.to_string(),
                name: p.name,
                category: p.category,
                kind: p.kind,
                type_label: type_label(&p.product_type).to_string(),
                price: money(p.price),
                stock: qty(p.quantity),
                min_stock: qty(p.min_quantity),
                unit: p.unit,
                active: p.active,
                low,
                needs_recipe: p.product_type == "prepared",
                has_recipe: p.has_recipe,
            }
        })
        .collect();

    render(IndexTemplate {
        base,
        products,
        categories: cats
            .into_iter()
            .map(|(id, name, kind, count)| CategoryOption {
                id: id.to_string(),
                name,
                kind,
                count,
            })
            .collect(),
        total_products: stats.total_products,
        ingredients: stats.ingredients,
        low_stock: stats.low_stock,
        stock_value: money(stats.stock_value),
        q,
        category,
        product_type,
        currency: settings.currency_symbol,
    })
}

// ---------------------------------------------------------------------------
// Formulario de producto
// ---------------------------------------------------------------------------
#[derive(Template)]
#[template(path = "inventory/product_form.html")]
struct ProductFormTemplate {
    base: PageBase,
    is_edit: bool,
    product_id: String,
    name: String,
    sku: String,
    description: String,
    category_id: String,
    product_type: String,
    price: String,
    unit: String,
    is_sellable: bool,
    track_stock: bool,
    active: bool,
    quantity: String,
    min_quantity: String,
    unit_cost: String,
    categories: Vec<CategoryOption>,
    has_recipe: bool,
    recent_movements: Vec<MovementRow>,
    currency: String,
}

pub struct MovementRow {
    pub id: String,
    pub product: String,
    pub kind: String,
    pub quantity: String,
    pub note: String,
    pub user: String,
    pub time: String,
}

#[derive(sqlx::FromRow)]
struct MovementDb {
    id: Uuid,
    product: String,
    movement_type: String,
    quantity: Decimal,
    note: String,
    user_name: String,
    time: String,
}

async fn load_categories(db: &sqlx::PgPool) -> sqlx::Result<Vec<CategoryOption>> {
    let rows: Vec<(Uuid, String, String, i64)> = sqlx::query_as(
        "select c.id, c.name, c.kind,
                (select count(*) from products p where p.category_id = c.id) as count
         from categories c where c.active order by c.sort_order, c.name",
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, name, kind, count)| CategoryOption {
            id: id.to_string(),
            name,
            kind,
            count,
        })
        .collect())
}

fn movement_label(kind: &str) -> String {
    match kind {
        "purchase" => "Compra",
        "sale" => "Venta",
        "adjustment" => "Ajuste",
        "production" => "Producción",
        "waste" => "Merma",
        "return" => "Devolución",
        "initial" => "Inicial",
        _ => kind,
    }
    .to_string()
}

pub async fn product_new(
    State(state): State<AppState>,
    user: AuthUser,
    uri: Uri,
) -> AppResult<Html<String>> {
    user.require(user.can_manage_catalog())?;
    let settings = state.settings_snapshot().await;
    let base = base(&user, &settings, "inventario", &uri);

    render(ProductFormTemplate {
        base,
        is_edit: false,
        product_id: String::new(),
        name: String::new(),
        sku: String::new(),
        description: String::new(),
        category_id: String::new(),
        product_type: "simple".into(),
        price: "0.00".into(),
        unit: "unidad".into(),
        is_sellable: true,
        track_stock: true,
        active: true,
        quantity: "0".into(),
        min_quantity: "0".into(),
        unit_cost: "0".into(),
        categories: load_categories(&state.db).await?,
        has_recipe: false,
        recent_movements: Vec::new(),
        currency: settings.currency_symbol,
    })
}

#[derive(Deserialize)]
pub struct ProductForm {
    #[serde(default)]
    pub csrf: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub sku: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub category_id: String,
    #[serde(default)]
    pub product_type: String,
    #[serde(default)]
    pub price: String,
    #[serde(default)]
    pub unit: String,
    #[serde(default)]
    pub is_sellable: Option<String>,
    #[serde(default)]
    pub track_stock: Option<String>,
    #[serde(default)]
    pub active: Option<String>,
    #[serde(default)]
    pub quantity: String,
    #[serde(default)]
    pub min_quantity: String,
    #[serde(default)]
    pub unit_cost: String,
}

struct ProductData {
    name: String,
    sku: Option<String>,
    description: Option<String>,
    category_id: Option<Uuid>,
    product_type: String,
    price: Decimal,
    unit: String,
    is_sellable: bool,
    track_stock: bool,
    active: bool,
    quantity: Decimal,
    min_quantity: Decimal,
    unit_cost: Decimal,
}

fn parse_product(form: &ProductForm) -> AppResult<ProductData> {
    let name = form.name.trim();
    if name.is_empty() {
        return Err(AppError::bad("El nombre del producto es obligatorio."));
    }
    let product_type = match form.product_type.as_str() {
        "simple" | "prepared" | "ingredient" => form.product_type.clone(),
        _ => return Err(AppError::bad("Tipo de producto inválido.")),
    };
    let price = if form.price.trim().is_empty() {
        Decimal::ZERO
    } else {
        parse_decimal(&form.price).map_err(AppError::bad)?
    };
    if price < Decimal::ZERO {
        return Err(AppError::bad("El precio no puede ser negativo."));
    }
    let quantity = if form.quantity.trim().is_empty() {
        Decimal::ZERO
    } else {
        parse_decimal(&form.quantity).map_err(AppError::bad)?
    };
    let min_quantity = if form.min_quantity.trim().is_empty() {
        Decimal::ZERO
    } else {
        parse_decimal(&form.min_quantity).map_err(AppError::bad)?
    };
    let unit_cost = if form.unit_cost.trim().is_empty() {
        Decimal::ZERO
    } else {
        parse_decimal(&form.unit_cost).map_err(AppError::bad)?
    };
    for value in [quantity, min_quantity, unit_cost] {
        if value < Decimal::ZERO {
            return Err(AppError::bad(
                "Las cantidades y costos no pueden ser negativos.",
            ));
        }
    }

    let category_id = if form.category_id.trim().is_empty() {
        None
    } else {
        Some(
            form.category_id
                .parse::<Uuid>()
                .map_err(|_| AppError::bad("Categoría inválida."))?,
        )
    };
    let unit = if form.unit.trim().is_empty() {
        "unidad".to_string()
    } else {
        form.unit.trim().chars().take(20).collect()
    };

    let mut is_sellable = checked(&form.is_sellable);
    if product_type == "ingredient" {
        is_sellable = false;
    }

    Ok(ProductData {
        name: name.chars().take(120).collect(),
        sku: non_empty(&form.sku),
        description: non_empty(&form.description),
        category_id,
        product_type,
        price: price.round_dp(2),
        unit,
        is_sellable,
        track_stock: checked(&form.track_stock),
        active: checked(&form.active),
        quantity,
        min_quantity,
        unit_cost,
    })
}

fn non_empty(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.chars().take(250).collect())
    }
}

pub async fn product_create(
    State(state): State<AppState>,
    user: AuthUser,
    Form(form): Form<ProductForm>,
) -> AppResult<Response> {
    user.require(user.can_manage_catalog())?;
    user.check_csrf(&form.csrf)?;
    let data = parse_product(&form)?;

    let mut tx = state.db.begin().await?;
    let product_id: Uuid = sqlx::query_scalar(
        r#"
        insert into products (category_id, name, sku, description, product_type,
                              price, unit, is_sellable, track_stock, active)
        values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
        returning id
        "#,
    )
    .bind(data.category_id)
    .bind(&data.name)
    .bind(&data.sku)
    .bind(&data.description)
    .bind(&data.product_type)
    .bind(data.price)
    .bind(&data.unit)
    .bind(data.is_sellable)
    .bind(data.track_stock)
    .bind(data.active)
    .fetch_one(&mut *tx)
    .await
    .map_err(|err| match err {
        sqlx::Error::Database(db) if db.is_unique_violation() => {
            AppError::bad("Ya existe un producto con ese SKU.")
        }
        other => other.into(),
    })?;

    if data.track_stock {
        sqlx::query(
            "insert into stocks (product_id, quantity, min_quantity, unit_cost)
             values ($1, $2, $3, $4)",
        )
        .bind(product_id)
        .bind(data.quantity)
        .bind(data.min_quantity)
        .bind(data.unit_cost)
        .execute(&mut *tx)
        .await?;

        if data.quantity > Decimal::ZERO {
            sqlx::query(
                "insert into stock_movements
                    (product_id, movement_type, quantity, unit_cost, reference_type, note, created_by)
                 values ($1, 'initial', $2, $3, 'manual', 'Carga inicial', $4)",
            )
            .bind(product_id)
            .bind(data.quantity)
            .bind(data.unit_cost)
            .bind(user.id)
            .execute(&mut *tx)
            .await?;
        }
    }

    audit::log_tx(
        &mut tx,
        Some(&user),
        "producto.creado",
        "product",
        product_id,
        serde_json::json!({ "name": data.name, "tipo": data.product_type }),
    )
    .await?;
    tx.commit().await?;

    Ok(ok_redirect(
        &format!("/inventario/productos/{product_id}"),
        "Producto creado. Si es preparado, configura su receta.",
    )
    .into_response())
}

pub async fn product_edit(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    uri: Uri,
) -> AppResult<Html<String>> {
    user.require(user.can_manage_catalog())?;
    let settings = state.settings_snapshot().await;
    let base = base(&user, &settings, "inventario", &uri);

    #[derive(sqlx::FromRow)]
    struct Row {
        name: String,
        sku: String,
        description: String,
        category_id: Option<Uuid>,
        product_type: String,
        price: Decimal,
        unit: String,
        is_sellable: bool,
        track_stock: bool,
        active: bool,
        quantity: Decimal,
        min_quantity: Decimal,
        unit_cost: Decimal,
        has_recipe: bool,
    }

    let row: Option<Row> = sqlx::query_as(
        r#"
        select p.name, coalesce(p.sku,'') as sku, coalesce(p.description,'') as description,
               p.category_id, p.product_type, p.price, p.unit, p.is_sellable, p.track_stock,
               p.active, coalesce(s.quantity,0) as quantity,
               coalesce(s.min_quantity,0) as min_quantity,
               coalesce(s.unit_cost,0) as unit_cost,
               exists (select 1 from recipes r where r.product_id = p.id) as has_recipe
        from products p left join stocks s on s.product_id = p.id
        where p.id = $1
        "#,
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await?;
    let Some(row) = row else {
        return Err(AppError::NotFound("el producto"));
    };

    let movements: Vec<MovementDb> = sqlx::query_as(
        "select m.id, p.name as product, m.movement_type, m.quantity,
                coalesce(m.note,'') as note, coalesce(u.full_name,'—') as user_name,
                to_char(m.created_at, 'DD/MM/YYYY HH24:MI') as time
         from stock_movements m
         join products p on p.id = m.product_id
         left join users u on u.id = m.created_by
         where m.product_id = $1 order by m.created_at desc limit 10",
    )
    .bind(id)
    .fetch_all(&state.db)
    .await?;

    render(ProductFormTemplate {
        base,
        is_edit: true,
        product_id: id.to_string(),
        name: row.name,
        sku: row.sku,
        description: row.description,
        category_id: row.category_id.map(|v| v.to_string()).unwrap_or_default(),
        product_type: row.product_type,
        price: format!("{:.2}", row.price),
        unit: row.unit,
        is_sellable: row.is_sellable,
        track_stock: row.track_stock,
        active: row.active,
        quantity: qty(row.quantity),
        min_quantity: qty(row.min_quantity),
        unit_cost: format!("{:.4}", row.unit_cost),
        categories: load_categories(&state.db).await?,
        has_recipe: row.has_recipe,
        recent_movements: movements
            .into_iter()
            .map(|m| MovementRow {
                id: m.id.to_string(),
                product: m.product,
                kind: movement_label(&m.movement_type).to_string(),
                quantity: qty(m.quantity),
                note: m.note,
                user: m.user_name,
                time: m.time,
            })
            .collect(),
        currency: settings.currency_symbol,
    })
}

pub async fn product_update(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    Form(form): Form<ProductForm>,
) -> AppResult<Response> {
    user.require(user.can_manage_catalog())?;
    user.check_csrf(&form.csrf)?;
    let data = parse_product(&form)?;

    let mut tx = state.db.begin().await?;
    sqlx::query(
        r#"
        update products
        set category_id = $2, name = $3, sku = $4, description = $5, product_type = $6,
            price = $7, unit = $8, is_sellable = $9, track_stock = $10, active = $11,
            updated_at = now()
        where id = $1
        "#,
    )
    .bind(id)
    .bind(data.category_id)
    .bind(&data.name)
    .bind(&data.sku)
    .bind(&data.description)
    .bind(&data.product_type)
    .bind(data.price)
    .bind(&data.unit)
    .bind(data.is_sellable)
    .bind(data.track_stock)
    .bind(data.active)
    .execute(&mut *tx)
    .await
    .map_err(|err| match err {
        sqlx::Error::Database(db) if db.is_unique_violation() => {
            AppError::bad("Ya existe un producto con ese SKU.")
        }
        other => other.into(),
    })?;

    sqlx::query(
        "insert into stocks (product_id, min_quantity, unit_cost)
         values ($1, $2, $3)
         on conflict (product_id) do update
            set min_quantity = excluded.min_quantity,
                unit_cost = excluded.unit_cost,
                updated_at = now()",
    )
    .bind(id)
    .bind(data.min_quantity)
    .bind(data.unit_cost)
    .execute(&mut *tx)
    .await?;

    audit::log_tx(
        &mut tx,
        Some(&user),
        "producto.actualizado",
        "product",
        id,
        serde_json::json!({ "name": data.name, "precio": data.price.to_string() }),
    )
    .await?;
    tx.commit().await?;

    Ok(ok_redirect(
        &format!("/inventario/productos/{id}"),
        "Producto actualizado.",
    )
    .into_response())
}

// ---------------------------------------------------------------------------
// Receta
// ---------------------------------------------------------------------------
#[derive(Template)]
#[template(path = "inventory/recipe.html")]
struct RecipeTemplate {
    base: PageBase,
    product_id: String,
    product_name: String,
    product_price: String,
    yield_quantity: String,
    notes: String,
    items: Vec<RecipeItem>,
    ingredients: Vec<IngredientOption>,
    cost: String,
    margin: String,
    currency: String,
    is_prepared: bool,
    finished_stock: String,
    can_produce: bool,
}

struct RecipeItem {
    id: String,
    name: String,
    quantity: String,
    unit: String,
    unit_cost: String,
    line_cost: String,
}

struct IngredientOption {
    id: String,
    name: String,
    unit: String,
}

pub async fn recipe_page(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    uri: Uri,
) -> AppResult<Html<String>> {
    user.require(user.can_manage_catalog())?;
    let settings = state.settings_snapshot().await;
    let base = base(&user, &settings, "inventario", &uri);

    #[derive(sqlx::FromRow)]
    struct ProductRow {
        name: String,
        price: Decimal,
        product_type: String,
        stock_quantity: Decimal,
    }
    let product: Option<ProductRow> = sqlx::query_as(
        "select p.name, p.price, p.product_type, coalesce(s.quantity, 0) as stock_quantity
         from products p left join stocks s on s.product_id = p.id where p.id = $1",
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await?;
    let Some(product) = product else {
        return Err(AppError::NotFound("el producto"));
    };
    if product.product_type != "prepared" {
        return Err(AppError::bad(
            "Solo los productos de tipo «Preparado» usan receta. Cambia el tipo del producto primero.",
        ));
    }

    let recipe: Option<(Uuid, Decimal, String, bool)> = sqlx::query_as(
        "select id, yield_quantity, coalesce(notes,''), active from recipes where product_id = $1",
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await?;

    let mut items = Vec::new();
    let mut yield_quantity = "1".to_string();
    let mut notes = String::new();
    let mut cost = Decimal::ZERO;
    let mut recipe_active = false;

    if let Some((recipe_id, recipe_yield, recipe_notes, active)) = &recipe {
        yield_quantity = qty(*recipe_yield);
        notes = recipe_notes.clone();
        recipe_active = *active;

        #[derive(sqlx::FromRow)]
        struct ItemRow {
            id: Uuid,
            name: String,
            quantity: Decimal,
            unit: String,
            unit_cost: Decimal,
        }
        let rows: Vec<ItemRow> = sqlx::query_as(
            "select ri.id, p.name, ri.quantity, p.unit,
                    coalesce(s.unit_cost, 0) as unit_cost
             from recipe_items ri
             join products p on p.id = ri.ingredient_id
             left join stocks s on s.product_id = p.id
             where ri.recipe_id = $1 order by p.name",
        )
        .bind(recipe_id)
        .fetch_all(&state.db)
        .await?;

        for row in rows {
            let line_cost = (row.quantity * row.unit_cost).round_dp(2);
            cost += line_cost;
            items.push(RecipeItem {
                id: row.id.to_string(),
                name: row.name,
                quantity: qty(row.quantity),
                unit: row.unit,
                unit_cost: money(row.unit_cost),
                line_cost: money(line_cost),
            });
        }
    }

    let ingredient_rows: Vec<(Uuid, String, String)> = sqlx::query_as(
        "select id, name, unit from products
         where active and track_stock and id <> $1
         order by product_type, name",
    )
    .bind(id)
    .fetch_all(&state.db)
    .await?;

    let margin = (product.price - cost).round_dp(2);
    let can_produce = recipe_active && !items.is_empty();

    render(RecipeTemplate {
        base,
        product_id: id.to_string(),
        product_name: product.name,
        product_price: money(product.price),
        yield_quantity,
        notes,
        items,
        ingredients: ingredient_rows
            .into_iter()
            .map(|(id, name, unit)| IngredientOption {
                id: id.to_string(),
                name,
                unit,
            })
            .collect(),
        cost: money(cost),
        margin: money(margin),
        currency: settings.currency_symbol,
        is_prepared: true,
        finished_stock: qty(product.stock_quantity),
        can_produce,
    })
}

#[derive(Deserialize)]
pub struct ProductionForm {
    #[serde(default)]
    pub csrf: String,
    #[serde(default)]
    pub quantity: String,
    #[serde(default)]
    pub notes: String,
}

pub async fn produce_prepared(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    Form(form): Form<ProductionForm>,
) -> AppResult<Response> {
    user.require(user.can_manage_stock())?;
    user.check_csrf(&form.csrf)?;
    let quantity = parse_decimal(&form.quantity).map_err(AppError::bad)?;
    crate::services::stock::produce_prepared(&state.db, id, quantity, &form.notes, &user).await?;

    Ok(ok_redirect(
        &format!("/inventario/productos/{id}/receta"),
        "Producción registrada; ingredientes descontados y stock terminado actualizado.",
    )
    .into_response())
}

#[derive(Deserialize)]
pub struct RecipeForm {
    #[serde(default)]
    pub csrf: String,
    #[serde(default)]
    pub yield_quantity: String,
    #[serde(default)]
    pub notes: String,
}

pub async fn recipe_save(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    Form(form): Form<RecipeForm>,
) -> AppResult<Response> {
    user.require(user.can_manage_catalog())?;
    user.check_csrf(&form.csrf)?;

    let product_type: Option<String> =
        sqlx::query_scalar("select product_type from products where id = $1")
            .bind(id)
            .fetch_optional(&state.db)
            .await?;
    if product_type.as_deref() != Some("prepared") {
        return Err(AppError::bad(
            "Solo los productos preparados pueden tener receta.",
        ));
    }

    let yield_quantity = if form.yield_quantity.trim().is_empty() {
        Decimal::ONE
    } else {
        parse_decimal(&form.yield_quantity).map_err(AppError::bad)?
    };
    if yield_quantity <= Decimal::ZERO {
        return Err(AppError::bad("El rendimiento debe ser mayor a cero."));
    }

    sqlx::query(
        "insert into recipes (product_id, yield_quantity, notes)
         values ($1, $2, $3)
         on conflict (product_id) do update
            set yield_quantity = excluded.yield_quantity,
                notes = excluded.notes,
                updated_at = now()",
    )
    .bind(id)
    .bind(yield_quantity)
    .bind(non_empty(&form.notes))
    .execute(&state.db)
    .await?;

    audit::log(
        &state.db,
        Some(&user),
        "receta.guardada",
        "product",
        id,
        serde_json::json!({ "rendimiento": yield_quantity.to_string() }),
    )
    .await;

    Ok(ok_redirect(
        &format!("/inventario/productos/{id}/receta"),
        "Receta guardada.",
    )
    .into_response())
}

#[derive(Deserialize)]
pub struct RecipeItemForm {
    #[serde(default)]
    pub csrf: String,
    #[serde(default)]
    pub ingredient_id: String,
    #[serde(default)]
    pub quantity: String,
}

pub async fn recipe_add_item(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    Form(form): Form<RecipeItemForm>,
) -> AppResult<Response> {
    user.require(user.can_manage_catalog())?;
    user.check_csrf(&form.csrf)?;

    let recipe_id: Option<Uuid> =
        sqlx::query_scalar("select id from recipes where product_id = $1")
            .bind(id)
            .fetch_optional(&state.db)
            .await?;
    let Some(recipe_id) = recipe_id else {
        return Err(AppError::bad("Primero guarda la receta (rendimiento)."));
    };

    let ingredient_id: Uuid = form
        .ingredient_id
        .parse()
        .map_err(|_| AppError::bad("Ingrediente inválido."))?;
    if ingredient_id == id {
        return Err(AppError::bad(
            "Un producto no puede ser ingrediente de sí mismo.",
        ));
    }
    let quantity = parse_decimal(&form.quantity).map_err(AppError::bad)?;
    if quantity <= Decimal::ZERO {
        return Err(AppError::bad("La cantidad debe ser mayor a cero."));
    }

    sqlx::query(
        "insert into recipe_items (recipe_id, ingredient_id, quantity)
         values ($1, $2, $3)
         on conflict (recipe_id, ingredient_id) do update set quantity = excluded.quantity",
    )
    .bind(recipe_id)
    .bind(ingredient_id)
    .bind(quantity)
    .execute(&state.db)
    .await?;

    audit::log(&state.db, Some(&user), "receta.item", "product", id,
        serde_json::json!({ "ingrediente": ingredient_id.to_string(), "cantidad": quantity.to_string() })).await;

    Ok(ok_redirect(
        &format!("/inventario/productos/{id}/receta"),
        "Ingrediente agregado a la receta.",
    )
    .into_response())
}

pub async fn recipe_remove_item(
    State(state): State<AppState>,
    user: AuthUser,
    Path((id, item_id)): Path<(Uuid, Uuid)>,
    Form(form): Form<CsrfForm>,
) -> AppResult<Response> {
    user.require(user.can_manage_catalog())?;
    user.check_csrf(&form.csrf)?;

    sqlx::query(
        "delete from recipe_items
         where id = $1 and recipe_id = (select id from recipes where product_id = $2)",
    )
    .bind(item_id)
    .bind(id)
    .execute(&state.db)
    .await?;

    Ok(ok_redirect(
        &format!("/inventario/productos/{id}/receta"),
        "Ingrediente eliminado de la receta.",
    )
    .into_response())
}

#[derive(Deserialize)]
pub struct CsrfForm {
    #[serde(default)]
    pub csrf: String,
}

// ---------------------------------------------------------------------------
// Ajuste de stock
// ---------------------------------------------------------------------------
#[derive(Deserialize)]
pub struct StockForm {
    #[serde(default)]
    pub csrf: String,
    #[serde(default)]
    pub quantity: String,
    #[serde(default)]
    pub direction: String,
    #[serde(default)]
    pub reason: String,
}

pub async fn stock_adjust(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    Form(form): Form<StockForm>,
) -> AppResult<Response> {
    user.require(user.can_manage_stock())?;
    user.check_csrf(&form.csrf)?;

    let quantity = parse_decimal(&form.quantity).map_err(AppError::bad)?;
    if quantity <= Decimal::ZERO {
        return Err(AppError::bad(
            "La cantidad del ajuste debe ser mayor a cero.",
        ));
    }
    let delta = if form.direction == "out" {
        -quantity
    } else {
        quantity
    };
    let reason = if form.reason.trim().is_empty() {
        "Ajuste manual"
    } else {
        form.reason.trim()
    };

    crate::services::stock::adjust_stock(&state.db, id, delta, reason, user.id).await?;
    audit::log(
        &state.db,
        Some(&user),
        "stock.ajuste",
        "product",
        id,
        serde_json::json!({ "delta": delta.to_string(), "motivo": reason }),
    )
    .await;

    Ok(ok_redirect(
        &format!("/inventario/productos/{id}"),
        "Inventario ajustado.",
    )
    .into_response())
}

// ---------------------------------------------------------------------------
// Categorías
// ---------------------------------------------------------------------------
#[derive(Template)]
#[template(path = "inventory/categories.html")]
struct CategoriesTemplate {
    base: PageBase,
    categories: Vec<CategoryAdmin>,
}

struct CategoryAdmin {
    id: String,
    name: String,
    kind: String,
    kind_label: String,
    sort_order: i32,
    active: bool,
    count: i64,
}

pub async fn categories_page(
    State(state): State<AppState>,
    user: AuthUser,
    uri: Uri,
) -> AppResult<Html<String>> {
    user.require(user.can_manage_catalog())?;
    let settings = state.settings_snapshot().await;
    let base = base(&user, &settings, "inventario", &uri);

    let rows: Vec<(Uuid, String, String, i32, bool, i64)> = sqlx::query_as(
        "select c.id, c.name, c.kind, c.sort_order, c.active,
                (select count(*) from products p where p.category_id = c.id) as count
         from categories c order by c.sort_order, c.name",
    )
    .fetch_all(&state.db)
    .await?;

    render(CategoriesTemplate {
        base,
        categories: rows
            .into_iter()
            .map(
                |(id, name, kind, sort_order, active, count)| CategoryAdmin {
                    id: id.to_string(),
                    name,
                    kind_label: match kind.as_str() {
                        "drink" => "Bebidas",
                        "dessert" => "Postres",
                        "ingredient" => "Ingredientes",
                        "other" => "Otros",
                        _ => "Comidas",
                    }
                    .into(),
                    kind,
                    sort_order,
                    active,
                    count,
                },
            )
            .collect(),
    })
}

#[derive(Deserialize)]
pub struct CategoryForm {
    #[serde(default)]
    pub csrf: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub sort_order: String,
    #[serde(default)]
    pub active: Option<String>,
}

fn parse_category(form: &CategoryForm) -> AppResult<(String, String, i32, bool)> {
    let name = form.name.trim();
    if name.is_empty() {
        return Err(AppError::bad("El nombre de la categoría es obligatorio."));
    }
    let kind = match form.kind.as_str() {
        "food" | "drink" | "dessert" | "ingredient" | "other" => form.kind.clone(),
        _ => return Err(AppError::bad("Tipo de categoría inválido.")),
    };
    let sort_order: i32 = if form.sort_order.trim().is_empty() {
        0
    } else {
        form.sort_order
            .trim()
            .parse()
            .map_err(|_| AppError::bad("El orden debe ser un entero."))?
    };
    Ok((
        name.chars().take(80).collect(),
        kind,
        sort_order,
        checked(&form.active),
    ))
}

pub async fn category_create(
    State(state): State<AppState>,
    user: AuthUser,
    Form(form): Form<CategoryForm>,
) -> AppResult<Response> {
    user.require(user.can_manage_catalog())?;
    user.check_csrf(&form.csrf)?;
    let (name, kind, sort_order, active) = parse_category(&form)?;

    sqlx::query("insert into categories (name, kind, sort_order, active) values ($1, $2, $3, $4)")
        .bind(&name)
        .bind(&kind)
        .bind(sort_order)
        .bind(active)
        .execute(&state.db)
        .await
        .map_err(|err| match err {
            sqlx::Error::Database(db) if db.is_unique_violation() => {
                AppError::bad("Ya existe una categoría con ese nombre.")
            }
            other => other.into(),
        })?;

    audit::log(
        &state.db,
        Some(&user),
        "categoria.creada",
        "category",
        &name,
        serde_json::json!({ "name": name, "kind": kind }),
    )
    .await;

    Ok(ok_redirect("/inventario/categorias", "Categoría creada.").into_response())
}

pub async fn category_update(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    Form(form): Form<CategoryForm>,
) -> AppResult<Response> {
    user.require(user.can_manage_catalog())?;
    user.check_csrf(&form.csrf)?;
    let (name, kind, sort_order, active) = parse_category(&form)?;

    sqlx::query(
        "update categories set name = $2, kind = $3, sort_order = $4, active = $5 where id = $1",
    )
    .bind(id)
    .bind(&name)
    .bind(&kind)
    .bind(sort_order)
    .bind(active)
    .execute(&state.db)
    .await
    .map_err(|err| match err {
        sqlx::Error::Database(db) if db.is_unique_violation() => {
            AppError::bad("Ya existe una categoría con ese nombre.")
        }
        other => other.into(),
    })?;

    audit::log(
        &state.db,
        Some(&user),
        "categoria.actualizada",
        "category",
        id,
        serde_json::json!({ "name": name }),
    )
    .await;

    Ok(ok_redirect("/inventario/categorias", "Categoría actualizada.").into_response())
}

// ---------------------------------------------------------------------------
// Movimientos
// ---------------------------------------------------------------------------
#[derive(Template)]
#[template(path = "inventory/movements.html")]
struct MovementsTemplate {
    base: PageBase,
    movements: Vec<MovementRow>,
    products: Vec<IngredientOption>,
    product_filter: String,
}

pub async fn movements_page(
    State(state): State<AppState>,
    user: AuthUser,
    uri: Uri,
) -> AppResult<Html<String>> {
    user.require(user.can_manage_catalog())?;
    let settings = state.settings_snapshot().await;
    let base = base(&user, &settings, "inventario", &uri);
    let params = query_map(&uri);
    let product_filter = params.get("producto").cloned().unwrap_or_default();
    let product_id: Option<Uuid> = product_filter.parse().ok();

    let rows: Vec<MovementDb> = sqlx::query_as(
        "select m.id, p.name as product, m.movement_type, m.quantity,
                coalesce(m.note,'') as note, coalesce(u.full_name,'—') as user_name,
                to_char(m.created_at, 'DD/MM/YYYY HH24:MI') as time
         from stock_movements m
         join products p on p.id = m.product_id
         left join users u on u.id = m.created_by
         where ($1::uuid is null or m.product_id = $1)
         order by m.created_at desc limit 200",
    )
    .bind(product_id)
    .fetch_all(&state.db)
    .await?;

    let products: Vec<(Uuid, String, String)> =
        sqlx::query_as("select id, name, unit from products where active order by name")
            .fetch_all(&state.db)
            .await?;

    render(MovementsTemplate {
        base,
        movements: rows
            .into_iter()
            .map(|m| MovementRow {
                id: m.id.to_string(),
                product: m.product,
                kind: movement_label(&m.movement_type).to_string(),
                quantity: qty(m.quantity),
                note: m.note,
                user: m.user_name,
                time: m.time,
            })
            .collect(),
        products: products
            .into_iter()
            .map(|(id, name, unit)| IngredientOption {
                id: id.to_string(),
                name,
                unit,
            })
            .collect(),
        product_filter,
    })
}
