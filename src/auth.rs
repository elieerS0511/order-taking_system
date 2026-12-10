use axum::{
    Form,
    body::Body,
    extract::{FromRequestParts, State},
    http::{HeaderMap, HeaderValue, StatusCode, header, request::Parts},
    response::{Html, IntoResponse, Redirect, Response},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::{
    error::{AppError, AppResult},
    roles::Role,
    state::AppState,
};

pub const SESSION_COOKIE: &str = "comandera_session";

#[derive(Debug, Clone)]
pub struct AuthUser {
    pub id: Uuid,
    pub full_name: String,
    pub email: String,
    pub role: Role,
    pub csrf: String,
    pub token_hash: String,
}

impl AuthUser {
    pub fn require(&self, allowed: bool) -> AppResult<()> {
        if allowed {
            Ok(())
        } else {
            Err(AppError::Forbidden)
        }
    }

    pub fn check_csrf(&self, provided: &str) -> AppResult<()> {
        if provided.is_empty() || provided != self.csrf {
            return Err(AppError::bad(
                "La sesión expiró o el formulario es inválido. Recarga la página.",
            ));
        }
        Ok(())
    }
}

#[derive(sqlx::FromRow)]
struct SessionRow {
    id: Uuid,
    full_name: String,
    email: String,
    role: String,
    csrf_token: String,
    token_hash: String,
}

impl FromRequestParts<AppState> for AuthUser {
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let token = cookie_value(&parts.headers, SESSION_COOKIE).ok_or(AppError::Unauthorized)?;
        let token_hash = hash_token(&token);

        let row: Option<SessionRow> = sqlx::query_as(
            r#"
            select u.id, u.full_name, u.email, u.role, s.csrf_token, s.token_hash
            from sessions s
            join users u on u.id = s.user_id
            where s.token_hash = $1 and s.expires_at > now() and u.active
            "#,
        )
        .bind(&token_hash)
        .fetch_optional(&state.db)
        .await?;

        let row = row.ok_or(AppError::Unauthorized)?;
        let role = Role::parse(&row.role).ok_or(AppError::Unauthorized)?;

        Ok(AuthUser {
            id: row.id,
            full_name: row.full_name,
            email: row.email,
            role,
            csrf: row.csrf_token,
            token_hash: row.token_hash,
        })
    }
}

pub fn cookie_value(headers: &HeaderMap, name: &str) -> Option<String> {
    let header = headers.get(header::COOKIE)?.to_str().ok()?;
    header
        .split(';')
        .filter_map(|part| part.trim().split_once('='))
        .find(|(k, _)| *k == name)
        .map(|(_, v)| v.to_string())
}

pub fn new_token() -> String {
    let bytes: [u8; 32] = rand::random();
    URL_SAFE_NO_PAD.encode(bytes)
}

pub fn hash_token(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

pub fn hash_password(password: &str) -> AppResult<String> {
    use argon2::password_hash::{PasswordHasher, phc::PasswordHash};
    let hash = argon2::Argon2::default()
        .hash_password(password.as_bytes())
        .map_err(|e| AppError::Internal(format!("no se pudo cifrar la contraseña: {e}")))?;
    Ok(PasswordHash::to_string(&hash))
}

pub fn verify_password(password: &str, stored: &str) -> bool {
    use argon2::password_hash::{PasswordVerifier, phc::PasswordHash};
    let Ok(parsed) = PasswordHash::new(stored) else {
        return false;
    };
    argon2::Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok()
}

fn session_cookie(token: &str, hours: i64, secure: bool) -> String {
    let mut cookie = format!(
        "{SESSION_COOKIE}={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age={}",
        hours * 3600
    );
    if secure {
        cookie.push_str("; Secure");
    }
    cookie
}

fn clear_cookie() -> String {
    format!("{SESSION_COOKIE}=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0")
}

async fn create_session(
    db: &PgPool,
    user_id: Uuid,
    hours: i64,
    headers: &HeaderMap,
) -> AppResult<(String, String)> {
    let token = new_token();
    let csrf = new_token();
    let expires = OffsetDateTime::now_utc() + Duration::hours(hours);
    let ip = headers
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(',').next())
        .map(str::trim)
        .map(str::to_string);
    let ua = headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.chars().take(250).collect::<String>());

    sqlx::query(
        "insert into sessions (token_hash, csrf_token, user_id, expires_at, ip, user_agent)
         values ($1, $2, $3, $4, $5, $6)",
    )
    .bind(hash_token(&token))
    .bind(&csrf)
    .bind(user_id)
    .bind(expires)
    .bind(ip)
    .bind(ua)
    .execute(db)
    .await?;

    Ok((token, csrf))
}

#[derive(Template)]
#[template(path = "login.html")]
struct LoginTemplate {
    restaurant: String,
    email: String,
    error: String,
    notice: String,
}

use askama::Template;

pub async fn login_page(State(state): State<AppState>, uri: axum::http::Uri) -> Response {
    let settings = state.settings_snapshot().await;
    let flash = crate::web::Flash::from_uri(&uri);
    let html = LoginTemplate {
        restaurant: settings.restaurant_name,
        email: String::new(),
        error: flash.error,
        notice: flash.ok,
    }
    .render()
    .unwrap_or_default();
    Html(html).into_response()
}

#[derive(Deserialize)]
pub struct LoginForm {
    pub email: String,
    pub password: String,
}

#[derive(sqlx::FromRow)]
struct LoginRow {
    id: Uuid,
    password_hash: String,
    role: String,
    active: bool,
}

pub async fn login_submit(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<LoginForm>,
) -> Response {
    let settings = state.settings_snapshot().await;
    let email = form.email.trim().to_lowercase();

    let row: Option<LoginRow> =
        sqlx::query_as("select id, password_hash, role, active from users where email = $1")
            .bind(&email)
            .fetch_optional(&state.db)
            .await
            .ok()
            .flatten();

    let render_error = |message: &str, email: &str| -> Response {
        let html = LoginTemplate {
            restaurant: settings.restaurant_name.clone(),
            email: email.to_string(),
            error: message.to_string(),
            notice: String::new(),
        }
        .render()
        .unwrap_or_default();
        (StatusCode::UNAUTHORIZED, Html(html)).into_response()
    };

    let Some(row) = row else {
        return render_error("Correo o contraseña incorrectos.", &email);
    };
    if !row.active {
        return render_error("Este usuario está desactivado.", &email);
    }
    if !verify_password(&form.password, &row.password_hash) {
        return render_error("Correo o contraseña incorrectos.", &email);
    }
    let Some(role) = Role::parse(&row.role) else {
        return render_error("El usuario tiene un rol inválido.", &email);
    };

    match create_session(&state.db, row.id, state.cfg.session_hours, &headers).await {
        Ok((token, _csrf)) => {
            sqlx::query(
                "insert into audit_log (user_id, action, entity, metadata)
                 select $1, 'login', 'session', jsonb_build_object('email', $2)",
            )
            .bind(row.id)
            .bind(&email)
            .execute(&state.db)
            .await
            .ok();

            let cookie = session_cookie(&token, state.cfg.session_hours, state.cfg.cookie_secure);
            let mut response = Redirect::to(role.home()).into_response();
            if let Ok(value) = HeaderValue::from_str(&cookie) {
                response.headers_mut().append(header::SET_COOKIE, value);
            }
            response
        }
        Err(err) => render_error(&format!("No se pudo iniciar sesión: {err}"), &email),
    }
}

#[derive(Deserialize)]
pub struct LogoutForm {
    #[serde(default)]
    pub csrf: String,
}

pub async fn logout(
    State(state): State<AppState>,
    user: AuthUser,
    Form(form): Form<LogoutForm>,
) -> Response {
    let _ = user.check_csrf(&form.csrf);
    sqlx::query("delete from sessions where token_hash = $1")
        .bind(&user.token_hash)
        .execute(&state.db)
        .await
        .ok();

    let mut response = Redirect::to("/login").into_response();
    if let Ok(value) = HeaderValue::from_str(&clear_cookie()) {
        response.headers_mut().append(header::SET_COOKIE, value);
    }
    response
}

// Pequeño helper para respuestas vacías usadas por HTMX.
pub fn empty() -> Response {
    Body::empty().into_response()
}

#[allow(dead_code)]
pub fn no_content() -> Response {
    StatusCode::NO_CONTENT.into_response()
}

#[allow(dead_code)]
pub fn see_other(path: &str) -> Response {
    Redirect::to(path).into_response()
}
