use askama::Template;
use axum::{extract::State, http::Uri, response::Html};

use crate::{
    auth::AuthUser,
    error::AppResult,
    state::AppState,
    web::{PageBase, base, query_map, render},
};

#[derive(Template)]
#[template(path = "audit.html")]
struct AuditTemplate {
    base: PageBase,
    rows: Vec<AuditRow>,
    action: String,
    entity: String,
}

struct AuditRow {
    time: String,
    user: String,
    action: String,
    entity: String,
    entity_id: String,
    metadata: String,
    ip: String,
}

pub async fn index(
    State(state): State<AppState>,
    user: AuthUser,
    uri: Uri,
) -> AppResult<Html<String>> {
    user.require(user.role.can_view_audit())?;
    let settings = state.settings_snapshot().await;
    let base = base(&user, &settings, "auditoria", &uri);
    let params = query_map(&uri);
    let action = params.get("accion").cloned().unwrap_or_default();
    let entity = params.get("entidad").cloned().unwrap_or_default();

    let rows: Vec<(
        String,
        String,
        String,
        String,
        String,
        Option<serde_json::Value>,
        String,
    )> = sqlx::query_as(
        r#"
            select to_char(a.created_at, 'DD/MM/YYYY HH24:MI:SS') as time,
                   coalesce(a.user_name, 'sistema') as user_name,
                   a.action, coalesce(a.entity,'') as entity, coalesce(a.entity_id,'') as entity_id,
                   a.metadata, coalesce(a.ip,'') as ip
            from audit_log a
            where ($1 = '' or a.action ilike '%' || $1 || '%')
              and ($2 = '' or a.entity = $2)
            order by a.created_at desc limit 300
            "#,
    )
    .bind(&action)
    .bind(&entity)
    .fetch_all(&state.db)
    .await?;

    render(AuditTemplate {
        base,
        rows: rows
            .into_iter()
            .map(
                |(time, user, action, entity, entity_id, metadata, ip)| AuditRow {
                    time,
                    user,
                    action,
                    entity,
                    entity_id,
                    metadata: metadata.map(|v| v.to_string()).unwrap_or_default(),
                    ip,
                },
            )
            .collect(),
        action,
        entity,
    })
}
