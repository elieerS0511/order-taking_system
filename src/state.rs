use std::sync::Arc;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use rust_decimal::Decimal;
use sqlx::PgPool;
use tokio::sync::RwLock;

use crate::config::Config;

pub const DEFAULT_ACCENT_COLOR: &str = "#fbbf24";
const MAX_RESTAURANT_LOGO_BYTES: usize = 512 * 1024;

pub fn normalize_hex_color(value: &str) -> Option<String> {
    let digits = value.strip_prefix('#')?;
    if digits.len() != 6 || !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    Some(format!("#{digits}").to_ascii_lowercase())
}

pub fn accent_foreground(color: &str) -> &'static str {
    let Some(normalized) = normalize_hex_color(color) else {
        return "#0b1120";
    };
    let digits = normalized.trim_start_matches('#');
    let channel = |start| {
        let value = u8::from_str_radix(&digits[start..start + 2], 16).unwrap_or(0) as f64 / 255.0;
        if value <= 0.04045 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    let luminance = 0.2126 * channel(0) + 0.7152 * channel(2) + 0.0722 * channel(4);
    if luminance > 0.179 {
        "#0b1120"
    } else {
        "#ffffff"
    }
}

pub fn decode_restaurant_logo(value: &str) -> Result<(&'static str, Vec<u8>), &'static str> {
    let value = value.trim();
    if value.len() > (MAX_RESTAURANT_LOGO_BYTES.div_ceil(3) * 4 + 32) {
        return Err("El logo no puede superar los 512 KB.");
    }
    let (header, encoded) = value
        .split_once(',')
        .ok_or("El archivo de logo no es válido.")?;
    let (content_type, signature) = match header {
        "data:image/png;base64" => ("image/png", b"\x89PNG\r\n\x1a\n".as_slice()),
        "data:image/jpeg;base64" => ("image/jpeg", b"\xff\xd8\xff".as_slice()),
        "data:image/webp;base64" => ("image/webp", b"RIFF".as_slice()),
        _ => return Err("Usa una imagen PNG, JPG o WebP."),
    };
    let bytes = STANDARD
        .decode(encoded)
        .map_err(|_| "El archivo de logo no es válido.")?;
    if bytes.is_empty() || bytes.len() > MAX_RESTAURANT_LOGO_BYTES {
        return Err("El logo no puede superar los 512 KB.");
    }
    let valid_signature = match content_type {
        "image/webp" => bytes.starts_with(signature) && bytes.get(8..12) == Some(&b"WEBP"[..]),
        _ => bytes.starts_with(signature),
    };
    if !valid_signature {
        return Err("El contenido del archivo no coincide con su formato.");
    }
    Ok((content_type, bytes))
}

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
    pub accent_color: String,
    pub restaurant_logo: Arc<str>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            restaurant_name: "Comandera".into(),
            currency_symbol: "$".into(),
            tax_rate: Decimal::ZERO,
            ticket_footer: "¡Gracias por su visita!".into(),
            strict_stock: false,
            accent_color: DEFAULT_ACCENT_COLOR.into(),
            restaurant_logo: Arc::from(""),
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
                "accent_color" => {
                    if let Some(color) = normalize_hex_color(&value) {
                        s.accent_color = color;
                    } else {
                        tracing::warn!("se ignoró un color de acento inválido en ajustes");
                    }
                }
                "restaurant_logo" => {
                    if value.is_empty() || decode_restaurant_logo(&value).is_ok() {
                        s.restaurant_logo = Arc::from(value);
                    } else {
                        tracing::warn!("se ignoró un logo de restaurante inválido en ajustes");
                    }
                }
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

#[cfg(test)]
mod tests {
    use base64::{Engine as _, engine::general_purpose::STANDARD};

    use super::{accent_foreground, decode_restaurant_logo, normalize_hex_color};

    #[test]
    fn normalizes_only_six_digit_hex_colors() {
        assert_eq!(normalize_hex_color("#FBBF24").as_deref(), Some("#fbbf24"));
        assert!(normalize_hex_color("fbbf24").is_none());
        assert!(normalize_hex_color("#fff").is_none());
        assert!(normalize_hex_color("#zzzzzz").is_none());
    }

    #[test]
    fn chooses_legible_text_for_accent_colors() {
        assert_eq!(accent_foreground("#fbbf24"), "#0b1120");
        assert_eq!(accent_foreground("#123456"), "#ffffff");
    }

    #[test]
    fn accepts_only_valid_small_raster_logo_data_urls() {
        let png = b"\x89PNG\r\n\x1a\nimage";
        let data_url = format!("data:image/png;base64,{}", STANDARD.encode(png));
        assert_eq!(decode_restaurant_logo(&data_url).unwrap().0, "image/png");

        let invalid = format!("data:image/png;base64,{}", STANDARD.encode(b"not png"));
        assert!(decode_restaurant_logo(&invalid).is_err());
        assert!(decode_restaurant_logo("data:image/svg+xml;base64,PHN2Zz4=").is_err());

        let mut oversized_png = vec![0; super::MAX_RESTAURANT_LOGO_BYTES + 1];
        oversized_png[..8].copy_from_slice(b"\x89PNG\r\n\x1a\n");
        let oversized = format!("data:image/png;base64,{}", STANDARD.encode(oversized_png));
        assert!(decode_restaurant_logo(&oversized).is_err());
    }
}
