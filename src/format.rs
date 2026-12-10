use rust_decimal::{Decimal, RoundingStrategy};

/// Formatea un monto con dos decimales y separador de miles: 1234.5 -> "1,234.50"
pub fn money(value: Decimal) -> String {
    let negative = value.is_sign_negative();
    let rounded = value
        .abs()
        .round_dp_with_strategy(2, RoundingStrategy::MidpointAwayFromZero);
    let raw = format!("{rounded:.2}");
    let (int_part, dec_part) = raw.split_once('.').unwrap_or((raw.as_str(), "00"));
    let mut grouped = String::new();
    for (i, ch) in int_part.chars().rev().enumerate() {
        if i > 0 && i % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(ch);
    }
    let grouped: String = grouped.chars().rev().collect();
    format!(
        "{}{}.{}",
        if negative { "-" } else { "" },
        grouped,
        dec_part
    )
}

/// Cantidades sin ceros sobrantes: 2.000 -> "2", 0.500 -> "0.5"
pub fn qty(value: Decimal) -> String {
    let mut s = format!("{value:.3}");
    while s.ends_with('0') {
        s.pop();
    }
    if s.ends_with('.') {
        s.pop();
    }
    if s.is_empty() { "0".to_string() } else { s }
}

/// Acepta "12.50", "12,50" y "1.234,56".
pub fn parse_decimal(input: &str) -> Result<Decimal, String> {
    let cleaned: String = input.trim().replace(' ', "");
    if cleaned.is_empty() {
        return Err("El valor es obligatorio".into());
    }
    let normalized = if cleaned.contains(',') {
        cleaned.replace('.', "").replace(',', ".")
    } else {
        cleaned
    };
    normalized
        .parse::<Decimal>()
        .map_err(|_| format!("«{input}» no es un número válido"))
}

pub fn parse_money(input: &str) -> Result<Decimal, String> {
    let value = parse_decimal(input)?;
    if value < Decimal::ZERO {
        return Err("El monto no puede ser negativo".into());
    }
    Ok(value.round_dp(2))
}

pub fn datetime(value: time::OffsetDateTime) -> String {
    let format = time::macros::format_description!("[day]/[month]/[year] [hour]:[minute]");
    value.format(&format).unwrap_or_else(|_| "—".into())
}

pub fn time_only(value: time::OffsetDateTime) -> String {
    let format = time::macros::format_description!("[hour]:[minute]");
    value.format(&format).unwrap_or_else(|_| "—".into())
}

pub fn today_label() -> String {
    let today = time::OffsetDateTime::now_utc() - time::Duration::hours(4);
    let format = time::macros::format_description!("[day]/[month]/[year]");
    today.format(&format).unwrap_or_else(|_| "—".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dec(value: Decimal) -> Decimal {
        value
    }

    #[test]
    fn formatea_miles_y_centavos() {
        assert_eq!(money(dec(Decimal::new(12345, 1))), "1,234.50");
        assert_eq!(money(dec(Decimal::ZERO)), "0.00");
        assert_eq!(money(dec(Decimal::new(-99999, 3))), "-100.00");
    }

    #[test]
    fn limpia_cantidades() {
        assert_eq!(qty(dec(Decimal::new(2000, 3))), "2");
        assert_eq!(qty(dec(Decimal::new(500, 3))), "0.5");
    }

    #[test]
    fn acepta_formatos_decimales() {
        assert_eq!(
            parse_decimal("1.234,56").unwrap(),
            dec(Decimal::new(123456, 2))
        );
        assert_eq!(parse_decimal("12,5").unwrap(), dec(Decimal::new(125, 1)));
        assert_eq!(parse_decimal("10").unwrap(), dec(Decimal::from(10)));
        assert!(parse_decimal("").is_err());
    }
}
