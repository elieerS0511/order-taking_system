use axum::{http::StatusCode, response::IntoResponse};

use crate::state::AppState;

pub mod audit_log;
pub mod catalog;
pub mod dashboard;
pub mod kitchen;
pub mod payments;
pub mod pos;
pub mod purchasing;
pub mod settings;
pub mod users;

pub fn router(state: AppState) -> axum::Router {
    use axum::routing::{get, post};
    axum::Router::new()
        .route("/healthz", get(health))
        .route(
            "/login",
            get(crate::auth::login_page).post(crate::auth::login_submit),
        )
        .route("/logout", post(crate::auth::logout))
        .route("/", get(dashboard::index))
        .route("/tablero", get(pos::board))
        .route("/tablero/fragmento", get(pos::board_fragment))
        .route("/mesas", get(pos::tables_page).post(pos::create_table))
        .route("/mesas/{id}", post(pos::update_table))
        .route("/mesas/{id}/comanda/nueva", get(pos::wizard_new))
        .route("/mesas/{id}/comanda", post(pos::create_order))
        .route("/comandas/{id}", get(pos::order_detail))
        .route(
            "/comandas/{id}/editar",
            get(pos::order_edit).post(pos::order_modify),
        )
        .route("/comandas/{id}/cancelar", post(pos::order_cancel))
        .route("/comandas/{id}/precuenta", get(pos::precuenta))
        .route(
            "/comandas/{id}/pagar",
            get(payments::pay_page).post(payments::pay_submit),
        )
        .route("/cocina", get(kitchen::board))
        .route("/cocina/tablero", get(kitchen::board_fragment))
        .route("/cocina/items/{id}/listo", post(kitchen::item_ready))
        .route("/cocina/comandas/{id}/listo", post(kitchen::order_ready))
        .route("/inventario", get(catalog::index))
        .route(
            "/inventario/productos/nuevo",
            get(catalog::product_new).post(catalog::product_create),
        )
        .route(
            "/inventario/productos/{id}",
            get(catalog::product_edit).post(catalog::product_update),
        )
        .route(
            "/inventario/productos/{id}/receta",
            get(catalog::recipe_page).post(catalog::recipe_save),
        )
        .route(
            "/inventario/productos/{id}/producir",
            post(catalog::produce_prepared),
        )
        .route(
            "/inventario/productos/{id}/receta/items",
            post(catalog::recipe_add_item),
        )
        .route(
            "/inventario/productos/{id}/receta/items/{item_id}/eliminar",
            post(catalog::recipe_remove_item),
        )
        .route(
            "/inventario/productos/{id}/stock",
            post(catalog::stock_adjust),
        )
        .route(
            "/inventario/categorias",
            get(catalog::categories_page).post(catalog::category_create),
        )
        .route(
            "/inventario/categorias/{id}",
            post(catalog::category_update),
        )
        .route("/inventario/movimientos", get(catalog::movements_page))
        .route("/compras", get(purchasing::index))
        .route(
            "/compras/requisiciones/nueva",
            get(purchasing::requisition_new).post(purchasing::requisition_create),
        )
        .route(
            "/compras/requisiciones/{id}",
            get(purchasing::requisition_detail),
        )
        .route(
            "/compras/requisiciones/{id}/aprobar",
            post(purchasing::requisition_approve),
        )
        .route(
            "/compras/requisiciones/{id}/rechazar",
            post(purchasing::requisition_reject),
        )
        .route(
            "/compras/ordenes/nueva",
            get(purchasing::purchase_new).post(purchasing::purchase_create),
        )
        .route(
            "/compras/proveedores",
            get(purchasing::suppliers_page).post(purchasing::supplier_create),
        )
        .route(
            "/compras/proveedores/{id}",
            post(purchasing::supplier_update),
        )
        .route("/caja", get(payments::cash_page))
        .route("/caja/abrir", post(payments::cash_open))
        .route("/caja/cerrar", post(payments::cash_close))
        .route("/pagos", get(payments::history))
        .route("/pagos/{id}", get(payments::payment_detail))
        .route("/caja/historial", get(payments::cash_history))
        .route("/usuarios", get(users::index))
        .route(
            "/usuarios/nuevo",
            get(users::user_new).post(users::user_create),
        )
        .route(
            "/usuarios/{id}",
            get(users::user_edit).post(users::user_update),
        )
        .route(
            "/ajustes",
            get(settings::index)
                .post(settings::save)
                .layer(axum::extract::DefaultBodyLimit::max(2_200_000)),
        )
        .route("/restaurant-logo", get(settings::logo))
        .route("/auditoria", get(audit_log::index))
        .with_state(state)
}

async fn health() -> impl IntoResponse {
    (StatusCode::OK, "ok")
}
