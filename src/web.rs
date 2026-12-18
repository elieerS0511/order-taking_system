use std::collections::HashMap;

use askama::Template;
use axum::{
    http::{HeaderMap, Uri},
    response::{Html, Redirect},
};
use serde::Deserialize;

use crate::{auth::AuthUser, error::AppResult, roles::Role, state::Settings};

pub fn render<T: Template>(template: T) -> AppResult<Html<String>> {
    Ok(Html(template.render()?))
}

/// Campos comunes de toda página (sidebar + mensajes flash).
pub struct PageBase {
    pub nav: Nav,
    pub flash: Flash,
}

pub struct Nav {
    pub user_name: String,
    pub initial: String,
    pub role: &'static str,
    pub role_label: &'static str,
    pub active: String,
    pub restaurant: String,
    pub restaurant_initial: String,
    pub has_restaurant_logo: bool,
    pub accent_color: String,
    pub accent_foreground: &'static str,
    pub currency: String,
    pub is_admin: bool,
    pub is_supervisor: bool,
    pub is_cook: bool,
    pub can_view_dashboard: bool,
    pub can_pos: bool,
    pub can_create_orders: bool,
    pub can_manage_catalog: bool,
    pub can_manage_stock: bool,
    pub can_manage_payments: bool,
    pub can_approve_requisitions: bool,
    pub can_access_purchasing: bool,
    pub can_view_kitchen: bool,
    pub can_manage_users: bool,
    pub can_view_audit: bool,
    pub csrf: String,
}

impl Nav {
    pub fn new(user: &AuthUser, settings: &Settings, active: &str) -> Self {
        let role = user.role;
        Self {
            user_name: user.full_name.clone(),
            initial: user
                .full_name
                .chars()
                .next()
                .map(|c| c.to_uppercase().to_string())
                .unwrap_or_else(|| "U".into()),
            role: role.as_str(),
            role_label: role.label(),
            active: active.to_string(),
            restaurant: settings.restaurant_name.clone(),
            restaurant_initial: settings
                .restaurant_name
                .chars()
                .find(|character| character.is_alphanumeric())
                .map(|character| character.to_uppercase().to_string())
                .unwrap_or_else(|| "R".into()),
            has_restaurant_logo: !settings.restaurant_logo.is_empty(),
            accent_color: settings.accent_color.clone(),
            accent_foreground: crate::state::accent_foreground(&settings.accent_color),
            currency: settings.currency_symbol.clone(),
            is_admin: role == Role::Admin,
            is_supervisor: role == Role::Supervisor,
            is_cook: role == Role::Cook,
            can_view_dashboard: user.can_view_dashboard(),
            can_pos: user.can_view_pos(),
            can_create_orders: user.can_create_orders(),
            can_manage_catalog: user.can_manage_catalog(),
            can_manage_stock: user.can_manage_stock(),
            can_manage_payments: user.can_manage_payments(),
            can_approve_requisitions: user.can_approve_requisitions(),
            can_access_purchasing: user.can_access_purchasing(),
            can_view_kitchen: user.can_view_kitchen(),
            can_manage_users: role.is_admin(),
            can_view_audit: role.is_admin(),
            csrf: user.csrf.clone(),
        }
    }
}

#[derive(Default)]
pub struct Flash {
    pub ok: String,
    pub error: String,
}

impl Flash {
    pub fn from_uri(uri: &Uri) -> Self {
        let params = query_map(uri);
        Self {
            ok: params.get("ok").cloned().unwrap_or_default(),
            error: params.get("error").cloned().unwrap_or_default(),
        }
    }
}

pub fn query_map(uri: &Uri) -> HashMap<String, String> {
    uri.query()
        .and_then(|q| serde_urlencoded::from_str(q).ok())
        .unwrap_or_default()
}

pub fn is_hx(headers: &HeaderMap) -> bool {
    headers.get("hx-request").is_some_and(|v| v == "true")
}

pub fn base(user: &AuthUser, settings: &Settings, active: &str, uri: &Uri) -> PageBase {
    PageBase {
        nav: Nav::new(user, settings, active),
        flash: Flash::from_uri(uri),
    }
}

/// Redirige agregando parámetros de consulta (mensajes, filtros).
pub fn redirect_with(path: &str, params: &[(&str, String)]) -> Redirect {
    if params.is_empty() {
        return Redirect::to(path);
    }
    match serde_urlencoded::to_string(params) {
        Ok(qs) => Redirect::to(&format!("{path}?{qs}")),
        Err(_) => Redirect::to(path),
    }
}

pub fn ok_redirect(path: &str, message: &str) -> Redirect {
    redirect_with(path, &[("ok", message.to_string())])
}

pub fn err_redirect(path: &str, message: &str) -> Redirect {
    redirect_with(path, &[("error", message.to_string())])
}

pub fn hx_redirect(path: &str) -> axum::response::Response {
    use axum::response::IntoResponse;
    ([(axum::http::header::HeaderName::from_static("hx-redirect"), path.to_string())], "").into_response()
}

#[derive(Debug, Deserialize)]
pub struct EmptyQuery {}
