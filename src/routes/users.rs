use askama::Template;
use axum::{
    Form,
    extract::{Path, State},
    http::Uri,
    response::{Html, IntoResponse, Response},
};
use serde::Deserialize;
use uuid::Uuid;

use crate::{
    audit,
    auth::{AuthUser, hash_password},
    error::{AppError, AppResult},
    roles::{Permissions, Role},
    state::AppState,
    web::{PageBase, base, ok_redirect, render},
};

#[derive(Template)]
#[template(path = "users/index.html")]
struct UsersTemplate {
    base: PageBase,
    users: Vec<UserRow>,
}

struct UserRow {
    id: String,
    full_name: String,
    email: String,
    role: String,
    role_label: String,
    active: bool,
    created_at: String,
    last_login: String,
}

#[derive(Template)]
#[template(path = "users/form.html")]
struct UserFormTemplate {
    base: PageBase,
    is_edit: bool,
    user_id: String,
    full_name: String,
    email: String,
    role: String,
    permissions: Permissions,
    active: bool,
    error: String,
}

pub async fn index(
    State(state): State<AppState>,
    user: AuthUser,
    uri: Uri,
) -> AppResult<Html<String>> {
    user.require(user.can_manage_users())?;
    let settings = state.settings_snapshot().await;
    let base = base(&user, &settings, "usuarios", &uri);

    let rows: Vec<(Uuid, String, String, String, bool, String, String)> = sqlx::query_as(
        "select u.id, u.full_name, u.email, u.role, u.active,
                to_char(u.created_at, 'DD/MM/YYYY') as created_at,
                coalesce(to_char((select max(s.created_at) from sessions s where s.user_id = u.id),
                          'DD/MM/YYYY HH24:MI'), '—') as last_login
         from users u order by u.active desc, u.role, u.full_name",
    )
    .fetch_all(&state.db)
    .await?;

    render(UsersTemplate {
        base,
        users: rows
            .into_iter()
            .map(
                |(id, full_name, email, role, active, created_at, last_login)| UserRow {
                    id: id.to_string(),
                    full_name,
                    email,
                    role_label: Role::parse(&role)
                        .map(|r| r.label())
                        .unwrap_or("—")
                        .to_string(),
                    role,
                    active,
                    created_at,
                    last_login,
                },
            )
            .collect(),
    })
}

pub async fn user_new(
    State(state): State<AppState>,
    user: AuthUser,
    uri: Uri,
) -> AppResult<Html<String>> {
    user.require(user.can_manage_users())?;
    let settings = state.settings_snapshot().await;
    let base = base(&user, &settings, "usuarios", &uri);
    let flash = crate::web::Flash::from_uri(&uri);

    render(UserFormTemplate {
        base,
        is_edit: false,
        user_id: String::new(),
        full_name: String::new(),
        email: String::new(),
        role: "supervisor".into(),
        permissions: Permissions::default(),
        active: true,
        error: flash.error,
    })
}

pub async fn user_edit(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    uri: Uri,
) -> AppResult<Html<String>> {
    user.require(user.can_manage_users())?;
    let settings = state.settings_snapshot().await;
    let base = base(&user, &settings, "usuarios", &uri);
    let flash = crate::web::Flash::from_uri(&uri);

    let row: Option<(String, String, String, bool, sqlx::types::Json<Permissions>)> =
        sqlx::query_as(
            "select full_name, email, role, active, permissions from users where id = $1",
        )
        .bind(id)
        .fetch_optional(&state.db)
        .await?;
    let Some((full_name, email, role, active, permissions)) = row else {
        return Err(AppError::NotFound("el usuario"));
    };
    let parsed_role = Role::parse(&role).ok_or_else(|| AppError::bad("Rol inválido."))?;

    render(UserFormTemplate {
        base,
        is_edit: true,
        user_id: id.to_string(),
        full_name,
        email,
        role,
        permissions: if parsed_role.is_admin() {
            Permissions::default()
        } else {
            permissions.0
        },
        active,
        error: flash.error,
    })
}

#[derive(Deserialize)]
pub struct UserForm {
    #[serde(default)]
    pub csrf: String,
    #[serde(default)]
    pub full_name: String,
    #[serde(default)]
    pub email: String,
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub active: Option<String>,
    #[serde(default)]
    pub password: String,
    #[serde(default)]
    pub password_confirm: String,
    #[serde(default)]
    pub view_dashboard: Option<String>,
    #[serde(default)]
    pub view_pos: Option<String>,
    #[serde(default)]
    pub create_orders: Option<String>,
    #[serde(default)]
    pub cancel_orders: Option<String>,
    #[serde(default)]
    pub manage_inventory: Option<String>,
    #[serde(default)]
    pub manage_payments: Option<String>,
    #[serde(default)]
    pub create_requisitions: Option<String>,
    #[serde(default)]
    pub manage_purchases: Option<String>,
    #[serde(default)]
    pub view_kitchen: Option<String>,
    #[serde(default)]
    pub mark_kitchen_ready: Option<String>,
}

fn validate_user(
    form: &UserForm,
    is_edit: bool,
) -> AppResult<(String, String, Role, bool, Option<String>, Permissions)> {
    let full_name = form.full_name.trim();
    if full_name.len() < 3 {
        return Err(AppError::bad("El nombre completo es obligatorio."));
    }
    let email = form.email.trim().to_lowercase();
    if !email.contains('@') || !email.contains('.') || email.len() > 160 {
        return Err(AppError::bad("El correo no es válido."));
    }
    let role = Role::parse(&form.role).ok_or_else(|| AppError::bad("Rol inválido."))?;
    let active = form.active.is_some();
    let permissions = if role.is_admin() {
        Permissions::default()
    } else {
        Permissions {
            view_dashboard: form.view_dashboard.is_some(),
            view_pos: form.view_pos.is_some(),
            create_orders: form.create_orders.is_some(),
            cancel_orders: form.cancel_orders.is_some(),
            manage_inventory: form.manage_inventory.is_some(),
            manage_payments: form.manage_payments.is_some(),
            create_requisitions: form.create_requisitions.is_some(),
            manage_purchases: form.manage_purchases.is_some(),
            view_kitchen: form.view_kitchen.is_some(),
            mark_kitchen_ready: form.mark_kitchen_ready.is_some(),
        }
    };

    let password = if form.password.is_empty() && is_edit {
        None
    } else {
        if form.password.len() < 8 {
            return Err(AppError::bad(
                "La contraseña debe tener al menos 8 caracteres.",
            ));
        }
        if form.password != form.password_confirm {
            return Err(AppError::bad("Las contraseñas no coinciden."));
        }
        Some(form.password.clone())
    };

    Ok((
        full_name.chars().take(120).collect(),
        email,
        role,
        active,
        password,
        permissions,
    ))
}

pub async fn user_create(
    State(state): State<AppState>,
    user: AuthUser,
    Form(form): Form<UserForm>,
) -> AppResult<Response> {
    user.require(user.can_manage_users())?;
    user.check_csrf(&form.csrf)?;
    let (full_name, email, role, active, password, permissions) = validate_user(&form, false)?;
    let Some(password) = password else {
        return Err(AppError::bad("La contraseña es obligatoria."));
    };
    let hash = hash_password(&password)?;

    let id: Option<Uuid> = sqlx::query_scalar(
        "insert into users (full_name, email, password_hash, role, active, permissions)
         values ($1, $2, $3, $4, $5, $6)
         on conflict (email) do nothing
         returning id",
    )
    .bind(&full_name)
    .bind(&email)
    .bind(hash)
    .bind(role.as_str())
    .bind(active)
    .bind(sqlx::types::Json(permissions))
    .fetch_optional(&state.db)
    .await?;

    let Some(id) = id else {
        return Err(AppError::bad("Ya existe un usuario con ese correo."));
    };

    audit::log(
        &state.db,
        Some(&user),
        "usuario.creado",
        "user",
        id,
        serde_json::json!({
            "email": email,
            "rol": role.as_str(),
            "permisos": permissions
        }),
    )
    .await;

    Ok(ok_redirect("/usuarios", "Usuario creado.").into_response())
}

pub async fn user_update(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    Form(form): Form<UserForm>,
) -> AppResult<Response> {
    user.require(user.can_manage_users())?;
    user.check_csrf(&form.csrf)?;
    let (full_name, email, role, active, password, permissions) = validate_user(&form, true)?;

    let tx = state.db.begin().await?;
    let mut tx = tx;

    let current: Option<(String, bool)> =
        sqlx::query_as("select role, active from users where id = $1 for update")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
    let Some((current_role, current_active)) = current else {
        return Err(AppError::NotFound("el usuario"));
    };

    if current_role == "admin" && current_active && (role != Role::Admin || !active) {
        let admins: i64 =
            sqlx::query_scalar("select count(*) from users where role = 'admin' and active")
                .fetch_one(&mut *tx)
                .await?;
        if admins <= 1 {
            return Err(AppError::bad(
                "No puedes desactivar o cambiar de rol al último administrador activo.",
            ));
        }
    }

    let password_changed = password.is_some();
    let hash = match password {
        Some(password) => Some(hash_password(&password)?),
        None => None,
    };

    let updated = sqlx::query(
        "update users
         set full_name = $2, email = $3, role = $4, active = $5,
             password_hash = coalesce($6, password_hash), permissions = $7,
             updated_at = now()
         where id = $1",
    )
    .bind(id)
    .bind(&full_name)
    .bind(&email)
    .bind(role.as_str())
    .bind(active)
    .bind(hash)
    .bind(sqlx::types::Json(permissions))
    .execute(&mut *tx)
    .await;

    if let Err(err) = updated {
        return Err(match err {
            sqlx::Error::Database(db) if db.is_unique_violation() => {
                AppError::bad("Ya existe un usuario con ese correo.")
            }
            other => other.into(),
        });
    }

    if !active || password_changed {
        sqlx::query("delete from sessions where user_id = $1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }

    audit::log_tx(
        &mut tx,
        Some(&user),
        "usuario.actualizado",
        "user",
        id,
        serde_json::json!({
            "email": email,
            "rol": role.as_str(),
            "activo": active,
            "permisos": permissions
        }),
    )
    .await?;
    tx.commit().await?;

    Ok(ok_redirect("/usuarios", "Usuario actualizado.").into_response())
}
