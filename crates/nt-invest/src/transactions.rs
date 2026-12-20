//! Importing Trade Republic's transactions export (a CSV from the app or
//! the web: `transactions_<from>_<to>.csv`).
//!
//! Each buy and sell becomes a `[[buy]]` / `[[sell]]` with its date, shares,
//! price and fees (keyed by ISIN: the ticker is looked up), dividends a
//! `[[dividend]]`, interest on cash an `[[interest]]` (after tax), and the
//! cash balance a `[[cash]]`: the sum of every movement in the file, which
//! is the account's balance when the export starts from its opening.
//!
//! They replace the Trade Republic block of the portfolio file (a statement
//! import too: the trades give the same positions, with their cost).
//! Names, IBANs and card payments aren't copied.

use std::path::Path;

use anyhow::{Context as _, bail};

use crate::statement::{ACCOUNT, BLOCK_END, BLOCK_START, quoted, read_or_create, replace_block};

/// What a file holds.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Transactions {
    pub trades: Vec<CsvTrade>,
    pub dividends: Vec<(String, String, f64)>,
    /// (date, amount after tax).
    pub interest: Vec<(String, f64)>,
    /// The sum of every cash movement.
    pub cash: f64,
    /// The first and last dates.
    pub period: Option<(String, String)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CsvTrade {
    pub buy: bool,
    pub date: String,
    pub isin: String,
    pub name: String,
    pub shares: f64,
    pub price: f64,
    /// Fees and taxes, positive.
    pub fees: f64,
    /// What the price and fees are in ("EUR").
    pub currency: String,
}

/// Splits CSV text into rows of fields (quotes and `""` handled).
fn rows(text: &str) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match (c, quoted) {
            ('"', true) if chars.peek() == Some(&'"') => {
                field.push('"');
                chars.next();
            }
            ('"', true) => quoted = false,
            ('"', false) if field.is_empty() => quoted = true,
            (',', false) => row.push(std::mem::take(&mut field)),
            ('\n', false) => {
                row.push(std::mem::take(&mut field));
                rows.push(std::mem::take(&mut row));
            }
            ('\r', false) => {}
            (c, _) => field.push(c),
        }
    }
    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }
    rows.retain(|row| row.iter().any(|field| !field.is_empty()));
    rows
}

/// Reads the CSV's text.
pub fn parse(text: &str) -> anyhow::Result<Transactions> {
    let rows = rows(text.trim_start_matches('\u{feff}'));
    let Some((header, records)) = rows.split_first() else { bail!("the file is empty") };
    let column = |name: &str| header.iter().position(|title| title == name);
    let (Some(date), Some(kind), Some(amount)) = (column("date"), column("type"), column("amount")) else {
        bail!("not a Trade Republic transactions export (no date, type and amount columns)");
    };
    let currency = column("currency");
    let (category, symbol, name, shares, price, fee, tax) = (
        column("category"),
        column("symbol"),
        column("name"),
        column("shares"),
        column("price"),
        column("fee"),
        column("tax"),
    );
    let field = |record: &Vec<String>, index: Option<usize>| -> String {
        index.and_then(|index| record.get(index)).map(|text| text.trim().to_string()).unwrap_or_default()
    };
    let number = |record: &Vec<String>, index: Option<usize>| -> f64 { field(record, index).parse().unwrap_or(0.0) };

    let mut found = Transactions::default();
    let mut dates: Vec<String> = Vec::new();
    for record in records {
        let day = field(record, Some(date));
        let kind = field(record, Some(kind)).to_uppercase();
        let amount = number(record, Some(amount));
        let (fee, tax) = (number(record, fee), number(record, tax));
        // Every movement changes the cash (fees and taxes are separate).
        found.cash += amount + fee + tax;
        if !day.is_empty() {
            dates.push(day.clone());
        }
        let isin = field(record, symbol);
        let shares = number(record, shares).abs();
        let is_trading = field(record, category).eq_ignore_ascii_case("TRADING") || kind.contains("BUY") || kind.contains("SELL");
        if kind.contains("INTEREST") {
            found.interest.push((day, amount + tax));
        } else if kind.contains("DIVIDEND") || kind.contains("DISTRIBUTION") {
            if !isin.is_empty() {
                found.dividends.push((day, isin, amount + tax));
            }
        } else if is_trading && shares > 0.0 && !isin.is_empty() {
            // Buys take money (negative amounts); savings plans are buys.
            let buy = if kind.contains("SELL") {
                false
            } else if kind.contains("BUY") || kind.contains("SAVINGS") {
                true
            } else {
                amount < 0.0
            };
            let mut price = number(record, price);
            if price <= 0.0 {
                price = amount.abs() / shares;
            }
            found.trades.push(CsvTrade {
                buy,
                date: day,
                isin,
                name: field(record, name),
                shares,
                price,
                fees: fee.abs() + tax.abs(),
                currency: Some(field(record, currency)).filter(|code| !code.is_empty()).unwrap_or_else(|| "EUR".into()),
            });
        }
    }
    dates.sort();
    found.period = dates.first().zip(dates.last()).map(|(first, last)| (first.clone(), last.clone()));
    found.cash = (found.cash * 100.0).round() / 100.0;
    if found.trades.is_empty() && found.interest.is_empty() && records.is_empty() {
        bail!("no transactions in the file");
    }
    Ok(found)
}

/// The portfolio entries for `found`.
fn block(found: &Transactions, source: &str) -> String {
    let period = found.period.as_ref().map(|(from, to)| format!(" ({from} to {to})")).unwrap_or_default();
    let mut text = format!(
        "{BLOCK_START}: imported from {source}{period}.\n\
         # Importing again replaces up to the closing line. The cash is the sum of\n\
         # the file's movements: export from the account's opening to get it right.\n"
    );
    let account = quoted(ACCOUNT);
    for trade in &found.trades {
        text.push_str(&format!(
            "\n[[{}]]\nsymbol = {}\nname = {}\ndate = \"{}\"\nquantity = {:?}\nprice = {:?}\n",
            if trade.buy { "buy" } else { "sell" },
            quoted(&trade.isin),
            quoted(&trade.name),
            trade.date,
            trade.shares,
            trade.price,
        ));
        if trade.fees > 0.0 {
            text.push_str(&format!("fees = {:?}\n", trade.fees));
        }
        // Trade Republic charges in euros, also for US shares.
        text.push_str(&format!("currency = {}\naccount = {account}\n", quoted(&trade.currency)));
    }
    for (date, isin, amount) in &found.dividends {
        text.push_str(&format!(
            "\n[[dividend]]\nsymbol = {}\ndate = \"{date}\"\namount = {amount:?}\naccount = {account}\n",
            quoted(isin)
        ));
    }
    for (date, amount) in &found.interest {
        text.push_str(&format!("\n[[interest]]\ndate = \"{date}\"\namount = {:?}\naccount = {account}\n", (amount * 100.0).round() / 100.0));
    }
    text.push_str(&format!("\n[[cash]]\nname = {account}\namount = {:?}\naccount = {account}\n", found.cash));
    text.push_str(BLOCK_END);
    text.push('\n');
    text
}

/// Puts `found` in the portfolio file at `path`, replacing an earlier
/// Trade Republic import.
pub fn import(path: &Path, found: &Transactions, source: &str) -> anyhow::Result<()> {
    let text = read_or_create(path)?;
    replace_block(path, &text, &block(found, source))
}

/// Reads the CSV file.
pub fn read(path: &Path) -> anyhow::Result<Transactions> {
    let text = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    parse(&text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Portfolio;

    /// Made up, with the export's columns.
    const CSV: &str = "\"datetime\",\"date\",\"account_type\",\"category\",\"type\",\"asset_class\",\"name\",\"symbol\",\"shares\",\"price\",\"amount\",\"fee\",\"tax\",\"currency\",\"original_amount\",\"original_currency\",\"fx_rate\",\"description\",\"transaction_id\",\"counterparty_name\",\"counterparty_iban\",\"payment_reference\",\"mcc_code\"
\"2026-10-13T19:30:33Z\",\"2026-10-13\",\"DEFAULT\",\"CASH\",\"TRANSFER_INSTANT_INBOUND\",\"\",\"MARIO ROSSI\",\"\",\"\",\"\",\"5000.000000\",\"\",\"\",\"EUR\",\"\",\"\",\"\",\"Incoming transfer from MARIO ROSSI (IT00X0000000000000000000000)\",\"a1\",\"MARIO ROSSI\",\"IT00X0000000000000000000000\",\"\",\"\"
\"2026-10-14T09:00:00Z\",\"2026-10-14\",\"DEFAULT\",\"TRADING\",\"BUY\",\"FUND\",\"FTSE All-World USD (Acc)\",\"IE00BK5BQT80\",\"10.0000000000\",\"150.0000000000\",\"-1500.00\",\"-1.00\",\"\",\"EUR\",\"\",\"\",\"\",\"Buy, \"\"quoted\"\"\",\"a2\",\"\",\"\",\"\",\"\"
\"2026-10-16T12:00:00Z\",\"2026-10-16\",\"DEFAULT\",\"CASH\",\"CARD_TRANSACTION\",\"\",\"A RESTAURANT\",\"\",\"\",\"\",\"-32.000000\",\"\",\"\",\"EUR\",\"\",\"\",\"\",\"\",\"a3\",\"\",\"\",\"\",\"5812\"
\"2026-11-01T00:00:00Z\",\"2026-11-01\",\"DEFAULT\",\"CASH\",\"INTEREST_PAYMENT\",\"\",\"\",\"\",\"\",\"\",\"10.000000\",\"\",\"-2.60\",\"EUR\",\"\",\"\",\"\",\"\",\"a4\",\"\",\"\",\"\",\"\"
\"2026-11-20T09:00:00Z\",\"2026-11-20\",\"DEFAULT\",\"TRADING\",\"SELL\",\"FUND\",\"FTSE All-World USD (Acc)\",\"IE00BK5BQT80\",\"4.0000000000\",\"160.0000000000\",\"640.00\",\"-1.00\",\"-2.50\",\"EUR\",\"\",\"\",\"\",\"\",\"a5\",\"\",\"\",\"\",\"\"
";

    #[test]
    fn reads_the_export() {
        let found = parse(CSV).unwrap();
        assert_eq!(found.trades.len(), 2);
        let buy = &found.trades[0];
        assert!(buy.buy);
        assert_eq!((buy.isin.as_str(), buy.shares, buy.price, buy.fees), ("IE00BK5BQT80", 10.0, 150.0, 1.0));
        assert_eq!(buy.name, "FTSE All-World USD (Acc)");
        assert_eq!(buy.currency, "EUR");
        let sell = &found.trades[1];
        assert!(!sell.buy);
        assert_eq!(sell.fees, 3.5, "fee and tax");
        assert_eq!(found.interest, [("2026-11-01".to_string(), 7.4)]);
        // 5000 - 1500 - 1 - 32 + 10 - 2.60 + 640 - 1 - 2.50
        assert_eq!(found.cash, 4110.9);
        assert_eq!(found.period, Some(("2026-10-13".into(), "2026-11-20".into())));
        assert!(parse("a,b\n1,2\n").is_err());
    }

    #[test]
    fn imports_into_the_trade_republic_block() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("portfolio.toml");
        // An earlier statement import is replaced.
        std::fs::write(
            &path,
            format!("base_currency = \"EUR\"\n\n{BLOCK_START}: old\n[[holding]]\nisin = \"IE00BK5BQT80\"\nquantity = 1.0\n{BLOCK_END}\n"),
        )
        .unwrap();
        import(&path, &parse(CSV).unwrap(), "transactions.csv").unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("MARIO") && !text.contains("IT00X") && !text.contains("RESTAURANT"), "{text}");
        let portfolio = Portfolio::load(&path).unwrap();
        assert!(portfolio.holding.is_empty());
        assert_eq!(portfolio.buy.len(), 1);
        assert_eq!(portfolio.sell.len(), 1);
        assert_eq!(portfolio.interest.len(), 1);
        assert_eq!(portfolio.cash[0].amount, 4110.9);
        assert_eq!(portfolio.buy[0].account.as_deref(), Some(ACCOUNT));
        assert_eq!(portfolio.isins_to_resolve(), ["IE00BK5BQT80"]);

        let (positions, summary) = crate::positions::positions(&portfolio, &Default::default());
        assert_eq!(positions[0].quantity, 6.0);
        assert!((positions[0].average_cost - 150.1).abs() < 1e-9);
        // Sold 4 at 160 - 3.5 costs, bought at 150.1: 36.1; interest 7.4.
        assert!((summary.realized - (36.1 + 7.4)).abs() < 1e-9, "{}", summary.realized);
    }

    /// Reads a real export and prints its totals (nothing is written):
    /// `NT_TRANSACTIONS=path cargo test -p nt-invest real_transactions -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_transactions() {
        let path = std::env::var("NT_TRANSACTIONS").expect("set NT_TRANSACTIONS");
        let found = read(Path::new(&path)).unwrap();
        let mut held: std::collections::BTreeMap<&str, f64> = Default::default();
        for trade in &found.trades {
            *held.entry(&trade.isin).or_default() += if trade.buy { trade.shares } else { -trade.shares };
        }
        println!("trades {} · interest {} · cash {} · period {:?}", found.trades.len(), found.interest.len(), found.cash, found.period);
        println!("shares: {held:?}");
    }

    /// The gains of a real export at live prices (needs the network;
    /// nothing is written): `NT_TRANSACTIONS=path cargo test -p nt-invest real_gains -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_gains() {
        let path = std::env::var("NT_TRANSACTIONS").expect("set NT_TRANSACTIONS");
        let dir = tempfile::tempdir().unwrap();
        let portfolio_path = dir.path().join("portfolio.toml");
        import(&portfolio_path, &read(Path::new(&path)).unwrap(), "real.csv").unwrap();
        let portfolio = Portfolio::load(&portfolio_path).unwrap();
        let mut prices = crate::quotes::Prices::default();
        let errors = prices.refresh(&portfolio.symbols(), &portfolio.isins_to_resolve(), "EUR", true);
        println!("errors: {errors:?}; tickers: {:?}", prices.isin_symbols);
        let (list, summary) = crate::positions::positions(&portfolio, &prices);
        for p in &list {
            println!(
                "{} {}: qty {:.6} avg €{:.2} price {:?} {} value €{:.2} cost €{:.2} gain €{:.2} ({:+.2}%) day {:?}",
                p.symbol, p.name, p.quantity, p.average_cost, p.price, p.currency, p.value.unwrap_or(0.0), p.cost,
                p.gain.unwrap_or(0.0), p.gain_fraction().unwrap_or(0.0) * 100.0, p.day_change,
            );
        }
        println!(
            "total €{:.2} cash €{:.2} gain €{:.2} ({:+.2}%) realised €{:.2} (interest €{:.2})",
            summary.value, summary.cash, summary.gain, summary.gain_fraction().unwrap_or(0.0) * 100.0, summary.realized, summary.interest
        );
    }
}
