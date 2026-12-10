use std::env;
use std::io;

#[derive(Debug, Clone)]
pub struct Config {
    pub database_url: String,
    pub max_connections: u32,
    pub bind_addr: String,
    pub cookie_secure: bool,
    pub session_hours: i64,
    pub admin_email: String,
    pub admin_password: String,
    pub admin_name: String,
    pub seed_demo: bool,
    pub demo_password: String,
}

impl Config {
    pub fn from_env() -> Result<Self, io::Error> {
        let app_env = env::var("APP_ENV").unwrap_or_else(|_| "development".into());
        let production = app_env == "production";
        let seed_demo = env::var("SEED_DEMO")
            .ok()
            .map(|v| v == "true" || v == "1")
            .unwrap_or(false);

        Ok(Self {
            database_url: required_env("DATABASE_URL")?,
            max_connections: env::var("DATABASE_MAX_CONNECTIONS")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(10),
            bind_addr: env::var("BIND_ADDR").unwrap_or_else(|_| "0.0.0.0:8080".into()),
            cookie_secure: env::var("COOKIE_SECURE")
                .ok()
                .map(|v| v == "true" || v == "1")
                .unwrap_or(production),
            session_hours: env::var("SESSION_HOURS")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(12),
            admin_email: env::var("ADMIN_EMAIL")
                .unwrap_or_else(|_| "admin@comandera.local".into())
                .to_lowercase(),
            admin_password: required_password("ADMIN_PASSWORD")?,
            admin_name: env::var("ADMIN_NAME").unwrap_or_else(|_| "Administrador".into()),
            seed_demo,
            demo_password: if seed_demo {
                required_password("DEMO_PASSWORD")?
            } else {
                String::new()
            },
        })
    }
}

fn required_env(name: &str) -> Result<String, io::Error> {
    let value = env::var(name).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{name} es obligatoria y debe configurarse fuera del código"),
        )
    })?;
    if value.trim().is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{name} es obligatoria y no puede estar vacía"),
        ));
    }
    Ok(value)
}

fn required_password(name: &str) -> Result<String, io::Error> {
    let password = required_env(name)?;
    validate_password(name, password)
}

fn validate_password(name: &str, password: String) -> Result<String, io::Error> {
    if password.chars().count() < 12 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{name} debe tener al menos 12 caracteres"),
        ));
    }
    Ok(password)
}

#[cfg(test)]
mod tests {
    use super::validate_password;

    #[test]
    fn initialization_password_must_be_at_least_twelve_characters() {
        assert!(validate_password("ADMIN_PASSWORD", "short-pass".into()).is_err());
        assert!(validate_password("ADMIN_PASSWORD", "long-enough-pass".into()).is_ok());
    }
}
