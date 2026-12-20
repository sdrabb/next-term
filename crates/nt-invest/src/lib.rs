//! Investments for next-term's Investments view: what you hold, what it's
//! worth, and how it's doing. No UI code.
//!
//! - [`portfolio`]: the portfolio file, `~/.config/next-term/portfolio.toml`
//!   (buys, sells, dividends, cash, alerts), kept outside every project.
//! - [`quotes`]: prices and a year of daily closes from Yahoo Finance
//!   (tickers like `VWCE.DE` on Xetra, `SWDA.MI` in Milan), cached.
//! - [`statement`], [`transactions`]: importing Trade Republic's net worth
//!   statement (PDF) or transactions export (CSV).
//! - [`positions`]: holdings with average cost, gains and the portfolio's
//!   value over time.
//!
//! Only tickers, ISINs and fund names (to find a fund's Xetra or Milan
//! listing) are sent over the network; never quantities or amounts.

pub mod portfolio;
pub mod positions;
pub mod quotes;
pub mod statement;
pub mod transactions;

pub use portfolio::Portfolio;
pub use positions::{Position, Summary, value_history};
pub use quotes::Quote;

/// "€", "$", or the code, for showing amounts.
pub fn currency_symbol(code: &str) -> String {
    match code {
        "EUR" => "€".into(),
        "USD" => "$".into(),
        "GBP" => "£".into(),
        "CHF" => "CHF ".into(),
        "JPY" => "¥".into(),
        other => format!("{other} "),
    }
}

/// `1234567.891` → "1,234,567.89".
pub fn format_amount(value: f64) -> String {
    let negative = value < 0.0;
    let text = format!("{:.2}", value.abs());
    let (whole, decimals) = text.split_once('.').unwrap_or((&text, "00"));
    let mut grouped = String::new();
    for (index, digit) in whole.chars().enumerate() {
        if index > 0 && (whole.len() - index) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    format!("{}{grouped}.{decimals}", if negative { "-" } else { "" })
}

/// `0.0123` → "+1.23%".
pub fn format_percent(fraction: f64) -> String {
    format!("{:+.2}%", fraction * 100.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats() {
        assert_eq!(format_amount(1234567.891), "1,234,567.89");
        assert_eq!(format_amount(-12.5), "-12.50");
        assert_eq!(format_amount(999.999), "1,000.00");
        assert_eq!(format_percent(0.0123), "+1.23%");
        assert_eq!(format_percent(-0.5), "-50.00%");
        assert_eq!(currency_symbol("EUR"), "€");
    }
}
