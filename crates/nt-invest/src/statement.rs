//! Importing a Trade Republic net worth statement ("Estratto del
//! patrimonio netto" / "Vermögensaufstellung" / "Net worth statement",
//! a PDF from the app: Profile → Documents, or Settings → Statements).
//!
//! The PDF becomes text with `pdftotext -layout` (poppler, installed with
//! Ubuntu's desktop), then each position gives a `[[holding]]` (quantity,
//! name, ISIN, the statement's price and date) and the cash a `[[cash]]`.
//! They go in the portfolio file between two marker lines; importing a
//! newer statement replaces them, keeping the `average_price` and `symbol`
//! lines you added. The statement has no buy prices: add the app's
//! average price (`average_price`) for gains.
//!
//! Numbers are read as the statement writes them: `1.234,56` (Italian,
//! German) or `1,234.56` (English).

use std::path::Path;
use std::process::Command;

use anyhow::{Context as _, bail};
use jiff::civil::Date;

use crate::portfolio::Portfolio;

/// The account name used for imported entries.
pub const ACCOUNT: &str = "Trade Republic";
pub(crate) const BLOCK_START: &str = "# >>> Trade Republic";
pub(crate) const BLOCK_END: &str = "# <<< Trade Republic";

/// A position on the statement.
#[derive(Debug, Clone, PartialEq)]
pub struct StatementPosition {
    pub quantity: f64,
    pub name: String,
    pub isin: Option<String>,
    /// Per share, in EUR.
    pub price: f64,
    pub price_date: Option<Date>,
    /// In EUR.
    pub value: f64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Statement {
    pub date: Option<Date>,
    pub positions: Vec<StatementPosition>,
    pub cash: Option<f64>,
}

/// Reads a statement's text (from `pdftotext -layout`).
pub fn parse(text: &str) -> anyhow::Result<Statement> {
    let comma_decimal = uses_decimal_comma(text);
    let number = |word: &str| parse_number(word, comma_decimal);
    let position = regex(
        r"(?i)^\s*([\d.,]+)\s+(?:pezzi|pz\.?|stk\.?|stück|shares?|pcs\.?|units?|titres?|parts?|uds\.?|unidades|acciones|aandelen|stuks)\s+(.+?)\s{2,}([\d.,]+)\s{2,}([\d.,]+)\s*$",
    );
    let isin = regex(r"\bISIN:?\s*([A-Z]{2}[A-Z0-9]{9}[0-9])\b");
    let date = regex(r"\b(\d{2})\.(\d{2})\.(\d{4})\b");
    let cash = regex(
        r"(?i)^\s*(?:liquidità|liquidita|cash|guthaben|liquidität|efectivo|liquidités|espèces|contanti)\s{2,}([\d.,]+)",
    );
    let statement_date = regex(r"(?i)\b(?:al giorno|as of|as at|on|zum|stand|au|al|DATA|DATE|DATUM)\s+(\d{2})\.(\d{2})\.(\d{4})\b");

    let to_date = |captures: &regex::Captures| -> Option<Date> {
        let part = |index: usize| captures.get(index)?.as_str().parse::<i16>().ok();
        Date::new(part(3)?, part(2)? as i8, part(1)? as i8).ok()
    };

    let mut statement = Statement {
        date: statement_date.captures(text).and_then(|captures| to_date(&captures)),
        ..Statement::default()
    };
    let lines: Vec<&str> = text.lines().collect();
    for (index, line) in lines.iter().enumerate() {
        if statement.cash.is_none()
            && let Some(captures) = cash.captures(line)
        {
            statement.cash = number(&captures[1]);
        }
        let Some(captures) = position.captures(line) else { continue };
        let (Some(quantity), Some(price), Some(value)) = (number(&captures[1]), number(&captures[3]), number(&captures[4])) else {
            continue;
        };
        // The ISIN and the price's date are on the next lines, before the
        // next position.
        let mut found = StatementPosition {
            quantity,
            name: captures[2].trim().to_string(),
            isin: None,
            price,
            price_date: None,
            value,
        };
        for next in lines.iter().skip(index + 1).take(6) {
            if position.is_match(next) {
                break;
            }
            if found.isin.is_none()
                && let Some(isin) = isin.captures(next)
            {
                found.isin = Some(isin[1].to_string());
            }
            if found.price_date.is_none()
                && let Some(captures) = date.captures(next)
            {
                found.price_date = to_date(&captures);
            }
        }
        statement.positions.push(found);
    }
    if statement.positions.is_empty() && statement.cash.is_none() {
        bail!("no positions or cash found: is it a Trade Republic net worth statement?");
    }
    Ok(statement)
}

fn regex(pattern: &str) -> regex::Regex {
    regex::Regex::new(pattern).expect("valid statement pattern")
}

/// Whether the text writes `1.234,56` (else `1,234.56`): which kind of
/// two-decimal amount is more common, dates left out.
fn uses_decimal_comma(text: &str) -> bool {
    let without_dates = regex(r"\d{2}\.\d{2}\.\d{4}").replace_all(text, " ");
    let comma = regex(r"\d,\d{2}\b").find_iter(&without_dates).count();
    let dot = regex(r"\d\.\d{2}\b").find_iter(&without_dates).count();
    comma >= dot && comma > 0
}

fn parse_number(word: &str, comma_decimal: bool) -> Option<f64> {
    let plain = if comma_decimal {
        word.replace('.', "").replace(',', ".")
    } else {
        word.replace(',', "")
    };
    plain.parse().ok()
}

/// Converts the PDF to text with `pdftotext`.
pub fn pdf_text(path: &Path) -> anyhow::Result<String> {
    let output = Command::new("pdftotext")
        .args(["-layout", "-enc", "UTF-8"])
        .arg(path)
        .arg("-")
        .output()
        .context("couldn't run pdftotext (install poppler-utils)")?;
    if !output.status.success() {
        bail!("pdftotext: {}", String::from_utf8_lossy(&output.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// A string for TOML.
pub(crate) fn quoted(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

/// The entries for `statement`, keeping `average_price` and `symbol` of
/// holdings already in `existing` (same ISIN, imported before).
fn block(statement: &Statement, existing: &Portfolio, source: &str) -> String {
    let date = statement.date.map(|date| format!(" (of {date})")).unwrap_or_default();
    let mut text = format!(
        "{BLOCK_START}: imported from {source}{date}.\n\
         # Importing a newer statement replaces up to the closing line; average_price\n\
         # and symbol lines you add are kept. average_price: the app's average buy\n\
         # price (\"Prezzo medio\" / \"Kaufkurs\"), for gains.\n"
    );
    for position in &statement.positions {
        let before = existing.holding.iter().find(|holding| {
            holding.account.as_deref() == Some(ACCOUNT) && holding.isin.is_some() && holding.isin == position.isin
        });
        text.push_str("\n[[holding]]\n");
        text.push_str(&format!("name = {}\n", quoted(&position.name)));
        if let Some(isin) = &position.isin {
            text.push_str(&format!("isin = {}\n", quoted(isin)));
        }
        if let Some(symbol) = before.and_then(|holding| holding.symbol.as_ref()) {
            text.push_str(&format!("symbol = {}\n", quoted(symbol)));
        }
        text.push_str(&format!("quantity = {:?}\n", position.quantity));
        match before.and_then(|holding| holding.average_price) {
            Some(average) => text.push_str(&format!("average_price = {average:?}\n")),
            None => text.push_str("# average_price = 0.0\n"),
        }
        text.push_str(&format!("price = {:?}\n", position.price));
        if let Some(date) = position.price_date.or(statement.date) {
            text.push_str(&format!("price_date = \"{date}\"\n"));
        }
        text.push_str(&format!("account = {}\n", quoted(ACCOUNT)));
    }
    if let Some(cash) = statement.cash {
        text.push_str(&format!("\n[[cash]]\nname = {0}\namount = {cash:?}\naccount = {0}\n", quoted(ACCOUNT)));
    }
    text.push_str(BLOCK_END);
    text.push('\n');
    text
}

/// `text` without the previous import (the lines between the markers).
fn without_block(text: &str) -> String {
    let mut kept = Vec::new();
    let mut inside = false;
    for line in text.lines() {
        if line.starts_with(BLOCK_START) {
            inside = true;
        } else if inside && line.starts_with(BLOCK_END) {
            inside = false;
        } else if !inside {
            kept.push(line);
        }
    }
    let mut text = kept.join("\n").trim_end().to_string();
    text.push('\n');
    text
}

/// Puts `statement` in the portfolio file at `path` (replacing an earlier
/// import), creating the file if needed.
pub fn import(path: &Path, statement: &Statement, source: &str) -> anyhow::Result<()> {
    let text = read_or_create(path)?;
    // Earlier imports' average prices are kept even if the file doesn't
    // read right now (then the import fails below, and nothing's written).
    let existing = Portfolio::parse(&text).unwrap_or_default();
    replace_block(path, &text, &block(statement, &existing, source))
}

/// Writes `text` with the Trade Republic block replaced by `block`, if
/// the result still reads.
pub(crate) fn replace_block(path: &Path, text: &str, block: &str) -> anyhow::Result<()> {
    let mut new_text = without_block(text);
    new_text.push('\n');
    new_text.push_str(block);
    Portfolio::parse(&new_text).context("the imported entries don't fit the file")?;
    std::fs::write(path, new_text).with_context(|| format!("writing {}", path.display()))
}

/// The portfolio file's text (made if missing).
pub(crate) fn read_or_create(path: &Path) -> anyhow::Result<String> {
    if !path.exists() {
        crate::portfolio::ensure_file(path)?;
    }
    std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))
}

/// The newest Trade Republic export in `folder`, by name: a transactions
/// CSV (`transactions_2026-09-01_2026-12-16.csv`) or a net worth statement
/// PDF (English, Italian, German names).
pub fn newest_statement(folder: &Path) -> Option<std::path::PathBuf> {
    let names = ["net-worth-statement", "estratto", "patrimonio", "vermoegensaufstellung", "vermögensaufstellung"];
    std::fs::read_dir(folder)
        .ok()?
        .filter_map(Result::ok)
        .filter(|entry| {
            let name = entry.file_name().to_string_lossy().to_lowercase();
            (name.ends_with(".pdf") && names.iter().any(|part| name.contains(part)))
                || (name.ends_with(".csv") && name.starts_with("transactions"))
        })
        .max_by_key(|entry| entry.metadata().and_then(|meta| meta.modified()).ok())
        .map(|entry| entry.path())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Made up, laid out like the Italian statement's text.
    const ITALIAN: &str = "\
TRADE REPUBLIC BANK GMBH, BRANCH ITALY              PIAZZA 1     20154 MILANO (MI)

MARIO ROSSI
                                                     DATA                          16.12.2026
Via Roma 1
                                                     CONTO TITOLI                 1234567890

ESTRATTO DEL PATRIMONIO NETTO
al giorno 16.12.2026

PORTAFOGLIO                                                                     VALORE IN EUR

Conto titoli                                                                        2.051,60

Liquidità                                                                          12.345,67

TOTAL                                                                              14.397,27 EUR

CONTO TITOLI
PZ / NOMINALE          NOME DEL TITOLO                         PREZZO AL PEZZO          VALORE IN EUR

10,5 pezzi             FTSE All-World USD (Acc)                160,00                       1.680,00
                       ISIN: IE00BK5BQT80                      16.12.2026
                       Conto titoli in Germania

2,970000 pezzi         Example \"Corp\" Inc.                     125,00                         371,25
                       Registered Shares Cl. A o.N.            15.12.2026
                       ISIN: US0000000001
                       Luogo di custodia: Stati Uniti

                       NUMERO DI POSIZIONI: 2                                         2.051,25 EUR

LIQUIDITÀ
PRODOTTO                                                                               SALDO
Conto corrente                                                                    12.345,67 EUR
";

    #[test]
    fn reads_an_italian_statement() {
        let statement = parse(ITALIAN).unwrap();
        assert_eq!(statement.date, Some("2026-12-16".parse().unwrap()));
        assert_eq!(statement.cash, Some(12345.67));
        assert_eq!(statement.positions.len(), 2);
        let first = &statement.positions[0];
        assert_eq!(first.quantity, 10.5);
        assert_eq!(first.name, "FTSE All-World USD (Acc)");
        assert_eq!(first.isin.as_deref(), Some("IE00BK5BQT80"));
        assert_eq!(first.price, 160.0);
        assert_eq!(first.value, 1680.0);
        let second = &statement.positions[1];
        assert_eq!(second.quantity, 2.97);
        assert_eq!(second.isin.as_deref(), Some("US0000000001"));
        assert_eq!(second.price_date, Some("2026-12-15".parse().unwrap()));
    }

    #[test]
    fn reads_english_numbers() {
        let text = "Net worth statement as of 16.12.2026\n\
                    Cash                        1,234.50\n\
                    12.25 pcs.      Some ETF        1,010.10      12,373.73\n\
                                    ISIN: IE0000000001\n";
        let statement = parse(text).unwrap();
        assert_eq!(statement.cash, Some(1234.5));
        assert_eq!(statement.positions[0].quantity, 12.25);
        assert_eq!(statement.positions[0].price, 1010.1);
        assert!(parse("just some text").is_err());
    }

    #[test]
    fn import_replaces_the_previous_one_keeping_average_prices() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("portfolio.toml");
        std::fs::write(&path, "base_currency = \"EUR\"\n\n[[cash]]\nname = \"Bank\"\namount = 10\n").unwrap();
        let statement = parse(ITALIAN).unwrap();
        import(&path, &statement, "statement.pdf").unwrap();
        let portfolio = Portfolio::load(&path).unwrap();
        assert_eq!(portfolio.holding.len(), 2);
        assert_eq!(portfolio.holding[1].name.as_deref(), Some("Example \"Corp\" Inc."));
        assert_eq!(portfolio.holding[0].price_date.as_deref(), Some("2026-12-16"));
        assert_eq!(portfolio.cash.len(), 2);

        // The user adds an average price and a symbol; a new import keeps them.
        let text = std::fs::read_to_string(&path).unwrap();
        let text = text.replacen("# average_price = 0.0", "average_price = 120.5\nsymbol = \"VWCE.MI\"", 1);
        std::fs::write(&path, text).unwrap();
        let mut newer = statement.clone();
        newer.positions[0].quantity = 11.0;
        import(&path, &newer, "newer.pdf").unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text.matches(BLOCK_START).count(), 1, "{text}");
        assert!(text.starts_with("base_currency = \"EUR\"\n\n[[cash]]\nname = \"Bank\""), "the rest is kept");
        let portfolio = Portfolio::load(&path).unwrap();
        assert_eq!(portfolio.holding.len(), 2);
        assert_eq!(portfolio.holding[0].quantity, 11.0);
        assert_eq!(portfolio.holding[0].average_price, Some(120.5));
        assert_eq!(portfolio.holding[0].symbol.as_deref(), Some("VWCE.MI"));
        assert_eq!(portfolio.holding[1].average_price, None);
    }

    #[test]
    fn finds_the_newest_statement() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(newest_statement(dir.path()), None);
        std::fs::write(dir.path().join("net-worth-statement-2026-12-16.pdf"), "").unwrap();
        std::fs::write(dir.path().join("other.pdf"), "").unwrap();
        assert_eq!(
            newest_statement(dir.path()).unwrap().file_name().unwrap(),
            "net-worth-statement-2026-12-16.pdf"
        );
    }

    /// Reads a real statement and prints what it found (nothing is
    /// written): `NT_STATEMENT=path cargo test -p nt-invest real -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_statement() {
        let path = std::env::var("NT_STATEMENT").expect("set NT_STATEMENT");
        let statement = parse(&pdf_text(Path::new(&path)).unwrap()).unwrap();
        println!("{statement:#?}");
    }
}
