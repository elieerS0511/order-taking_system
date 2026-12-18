use askama::Template;
use axum::{
    Form,
    extract::State,
    http::{Uri, header},
    response::{Html, IntoResponse, Response},
};
use serde::Deserialize;

use crate::{
    audit,
    auth::AuthUser,
    error::{AppError, AppResult},
    format::parse_decimal,
    state::{AppState, decode_restaurant_logo, normalize_hex_color},
    web::{PageBase, base, ok_redirect, render},
};

#[derive(Template)]
#[template(path = "settings.html")]
struct SettingsTemplate {
    base: PageBase,
    restaurant_name: String,
    currency_symbol: String,
    tax_rate: String,
    ticket_footer: String,
    strict_stock: bool,
    accent_color: String,
    has_restaurant_logo: bool,
}

pub async fn index(
    State(state): State<AppState>,
    user: AuthUser,
    uri: Uri,
) -> AppResult<Html<String>> {
    user.require(user.role.is_admin())?;
    let settings = state.settings_snapshot().await;
    let base = base(&user, &settings, "ajustes", &uri);

    render(SettingsTemplate {
        base,
        restaurant_name: settings.restaurant_name,
        currency_symbol: settings.currency_symbol,
        tax_rate: settings.tax_rate.to_string(),
        ticket_footer: settings.ticket_footer,
        strict_stock: settings.strict_stock,
        accent_color: settings.accent_color,
        has_restaurant_logo: !settings.restaurant_logo.is_empty(),
    })
}

pub async fn logo(State(state): State<AppState>, _user: AuthUser) -> AppResult<Response> {
    let settings = state.settings_snapshot().await;
    if settings.restaurant_logo.is_empty() {
        return Err(AppError::NotFound("el logo del restaurante"));
    }
    let (content_type, image) = decode_restaurant_logo(&settings.restaurant_logo)
        .map_err(|error| AppError::Internal(error.into()))?;
    let content_type = header::HeaderValue::from_static(content_type);
    Ok((
        [
            (header::CONTENT_TYPE, content_type),
            (
                header::CACHE_CONTROL,
                header::HeaderValue::from_static("no-store"),
            ),
            (
                header::X_CONTENT_TYPE_OPTIONS,
                header::HeaderValue::from_static("nosniff"),
            ),
        ],
        image,
    )
        .into_response())
}

#[derive(Deserialize)]
pub struct SettingsForm {
    #[serde(default)]
    pub csrf: String,
    #[serde(default)]
    pub restaurant_name: String,
    #[serde(default)]
    pub currency_symbol: String,
    #[serde(default)]
    pub tax_rate: String,
    #[serde(default)]
    pub ticket_footer: String,
    #[serde(default)]
    pub strict_stock: Option<String>,
    #[serde(default)]
    pub accent_color: String,
    #[serde(default)]
    pub restaurant_logo: String,
    #[serde(default)]
    pub remove_restaurant_logo: Option<String>,
}

pub async fn save(
    State(state): State<AppState>,
    user: AuthUser,
    Form(form): Form<SettingsForm>,
) -> AppResult<Response> {
    user.require(user.role.is_admin())?;
    user.check_csrf(&form.csrf)?;

    let restaurant_name = form.restaurant_name.trim();
    if restaurant_name.is_empty() {
        return Err(AppError::bad("El nombre del restaurante es obligatorio."));
    }
    let currency = form.currency_symbol.trim();
    if currency.is_empty() || currency.chars().count() > 6 {
        return Err(AppError::bad("El símbolo de moneda no es válido."));
    }
    let tax_rate = if form.tax_rate.trim().is_empty() {
        rust_decimal::Decimal::ZERO
    } else {
        parse_decimal(&form.tax_rate).map_err(AppError::bad)?
    };
    if tax_rate < rust_decimal::Decimal::ZERO || tax_rate > rust_decimal::Decimal::from(100) {
        return Err(AppError::bad(
            "La tasa de impuesto debe estar entre 0 y 100.",
        ));
    }
    let accent_color = normalize_hex_color(form.accent_color.trim())
        .ok_or_else(|| AppError::bad("El color de acento no es válido."))?;
    let restaurant_logo = if form.remove_restaurant_logo.is_some() {
        Some(String::new())
    } else if form.restaurant_logo.trim().is_empty() {
        None
    } else {
        decode_restaurant_logo(&form.restaurant_logo).map_err(AppError::bad)?;
        Some(form.restaurant_logo.trim().to_string())
    };

    let mut values: Vec<(&str, String)> = vec![
        (
            "restaurant_name",
            restaurant_name.chars().take(80).collect(),
        ),
        ("currency_symbol", currency.chars().take(6).collect()),
        ("tax_rate", tax_rate.to_string()),
        (
            "ticket_footer",
            form.ticket_footer.trim().chars().take(200).collect(),
        ),
        (
            "strict_stock",
            if form.strict_stock.is_some() {
                "true"
            } else {
                "false"
            }
            .to_string(),
        ),
        ("accent_color", accent_color.clone()),
    ];
    let logo_changed = restaurant_logo.is_some();
    if let Some(logo) = restaurant_logo {
        values.push(("restaurant_logo", logo));
    }

    let mut tx = state.db.begin().await?;
    for (key, value) in values {
        sqlx::query(
            "insert into settings (key, value) values ($1, $2)
             on conflict (key) do update set value = excluded.value, updated_at = now()",
        )
        .bind(key)
        .bind(value)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;

    state.reload_settings().await?;
    audit::log(
        &state.db,
        Some(&user),
        "ajustes.actualizados",
        "settings",
        "global",
        serde_json::json!({
            "restaurant_name": restaurant_name,
            "accent_color": accent_color,
            "restaurant_logo_changed": logo_changed,
        }),
    )
    .await;

    Ok(ok_redirect("/ajustes", "Ajustes guardados.").into_response())
}
