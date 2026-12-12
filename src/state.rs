use std::sync::Arc;

use rust_decimal::Decimal;
use sqlx::PgPool;
use tokio::sync::RwLock;

use crate::config::Config;

#[derive(Clone)]
pub struct AppState {
    pub db: PgPool,
    pub cfg: Arc<Config>,
    pub settings: Arc<RwLock<Settings>>,
}

#[derive(Debug, Clone)]
pub struct Settings {
    pub restaurant_name: String,
    pub currency_symbol: String,
    pub tax_rate: Decimal,
    pub ticket_footer: String,
    pub strict_stock: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            restaurant_name: "Comandera".into(),
            currency_symbol: "$".into(),
            tax_rate: Decimal::ZERO,
            ticket_footer: "¡Gracias por su visita!".into(),
            strict_stock: false,
        }
    }
}

impl Settings {
    pub async fn load(db: &PgPool) -> sqlx::Result<Self> {
        let rows: Vec<(String, String)> = sqlx::query_as("select key, value from settings")
            .fetch_all(db)
            .await?;

        let mut s = Settings::default();
        for (key, value) in rows {
            match key.as_str() {
                "restaurant_name" => s.restaurant_name = value,
                "currency_symbol" => s.currency_symbol = value,
                "tax_rate" => s.tax_rate = value.parse().unwrap_or(Decimal::ZERO),
                "ticket_footer" => s.ticket_footer = value,
                "strict_stock" => s.strict_stock = value == "true",
                _ => {}
            }
        }
        Ok(s)
    }
}

impl AppState {
    pub async fn reload_settings(&self) -> sqlx::Result<()> {
        let settings = Settings::load(&self.db).await?;
        *self.settings.write().await = settings;
        Ok(())
    }

    pub async fn settings_snapshot(&self) -> Settings {
        self.settings.read().await.clone()
    }
}
