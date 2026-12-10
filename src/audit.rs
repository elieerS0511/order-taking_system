use serde_json::Value;
use sqlx::PgPool;
use uuid::Uuid;

use crate::auth::AuthUser;

pub async fn log(
    db: &PgPool,
    user: Option<&AuthUser>,
    action: &str,
    entity: &str,
    entity_id: impl ToString,
    metadata: Value,
) {
    let (user_id, user_name) = match user {
        Some(u) => (Some(u.id), Some(u.full_name.clone())),
        None => (None, None),
    };

    let result = sqlx::query(
        "insert into audit_log (user_id, user_name, action, entity, entity_id, metadata)
         values ($1, $2, $3, $4, $5, $6)",
    )
    .bind(user_id)
    .bind(user_name)
    .bind(action)
    .bind(entity)
    .bind(entity_id.to_string())
    .bind(metadata)
    .execute(db)
    .await;

    if let Err(err) = result {
        tracing::warn!(error = %err, "no se pudo escribir la auditoría");
    }
}

pub async fn log_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    user: Option<&AuthUser>,
    action: &str,
    entity: &str,
    entity_id: Uuid,
    metadata: Value,
) -> sqlx::Result<()> {
    let (user_id, user_name) = match user {
        Some(u) => (Some(u.id), Some(u.full_name.clone())),
        None => (None, None),
    };

    sqlx::query(
        "insert into audit_log (user_id, user_name, action, entity, entity_id, metadata)
         values ($1, $2, $3, $4, $5, $6)",
    )
    .bind(user_id)
    .bind(user_name)
    .bind(action)
    .bind(entity)
    .bind(entity_id.to_string())
    .bind(metadata)
    .execute(&mut **tx)
    .await?;

    Ok(())
}
