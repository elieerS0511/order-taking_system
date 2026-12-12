use askama::Template;
use axum::{
    http::StatusCode,
    response::{Html, IntoResponse, Redirect, Response},
};

impl From<askama::Error> for AppError {
    fn from(err: askama::Error) -> Self {
        AppError::Internal(format!("plantilla: {err}"))
    }
}

impl From<serde_json::Error> for AppError {
    fn from(err: serde_json::Error) -> Self {
        AppError::BadRequest(format!("datos inválidos: {err}"))
    }
}

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("error de base de datos: {0}")]
    Db(#[from] sqlx::Error),
    #[error("no encontrado: {0}")]
    NotFound(&'static str),
    #[error("{0}")]
    BadRequest(String),
    #[error("debes iniciar sesión")]
    Unauthorized,
    #[error("no tienes permisos para esta acción")]
    Forbidden,
    #[error("{0}")]
    Internal(String),
}

pub type AppResult<T> = Result<T, AppError>;

impl AppError {
    pub fn bad(msg: impl Into<String>) -> Self {
        AppError::BadRequest(msg.into())
    }

    pub fn forbidden() -> Self {
        AppError::Forbidden
    }
}

#[derive(Template)]
#[template(path = "error.html")]
struct ErrorTemplate {
    status: u16,
    title: String,
    message: String,
    back: String,
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        if matches!(self, AppError::Unauthorized) {
            return Redirect::to("/login").into_response();
        }

        let (status, title, message) = match &self {
            AppError::Db(err) => {
                tracing::error!(error = %err, "error de base de datos");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Error interno",
                    "Ocurrió un problema al consultar la base de datos.".to_string(),
                )
            }
            AppError::NotFound(what) => (
                StatusCode::NOT_FOUND,
                "No encontrado",
                format!("No se encontró {what}."),
            ),
            AppError::BadRequest(msg) => (StatusCode::BAD_REQUEST, "Datos inválidos", msg.clone()),
            AppError::Forbidden => (
                StatusCode::FORBIDDEN,
                "Acceso denegado",
                "Tu usuario no tiene permisos para realizar esta acción.".to_string(),
            ),
            AppError::Internal(msg) => {
                tracing::error!(error = %msg, "error interno");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Error interno",
                    "Ocurrió un error inesperado.".to_string(),
                )
            }
            AppError::Unauthorized => unreachable!(),
        };

        let template = ErrorTemplate {
            status: status.as_u16(),
            title: title.to_string(),
            message,
            back: "/".to_string(),
        };

        match template.render() {
            Ok(html) => (status, Html(html)).into_response(),
            Err(_) => (status, "Error").into_response(),
        }
    }
}
