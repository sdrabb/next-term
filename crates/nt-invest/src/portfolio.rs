//! The portfolio file: what you bought and sold, dividends, cash and price
//! alerts.
//!
//! ```toml
//! base_currency = "EUR"
//!
//! [[buy]]
//! symbol = "VWCE.DE"     # Yahoo tickers: .DE Xetra, .MI Milan
//! date = "2025-03-10"
//! quantity = 12
//! price = 118.40         # per share, in the ETF's currency
//! fees = 2.95
//!
//! [[sell]]
//! symbol = "VWCE.DE"
//! date = "2026-06-01"
//! quantity = 2
//! price = 150.10
//!
//! [[dividend]]
//! symbol = "VHYL.MI"
//! date = "2026-09-25"
//! amount = 14.20
//!
//! [[holding]]           # a position as the broker shows it: no trades
//! isin = "IE00BK5BQT80"  # (or symbol = "VWCE.DE"); the ticker is looked up
//! quantity = 25.5
//! average_price = 112.35 # optional: the app's average buy price, for gains
//! price = 162.16         # optional: used when there's no live price
//! price_date = "2026-12-16"
//! account = "Trade Republic"
//!
//! [[cash]]
//! name = "Conto deposito"
//! amount = 5000
//!
//! [[alert]]
//! symbol = "VWCE.DE"
//! below = 140
//! above = 180
//! ```
//!
//! The view adds buys, sells and dividends by appending to the file, so
//! comments and order are kept.

use std::path::{Path, PathBuf};

use anyhow::{Context as _, bail};
use jiff::civil::Date;
use serde::Deserialize;

/// The portfolio file's name, next to `config.toml`.
pub const FILE_NAME: &str = "portfolio.toml";

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Portfolio {
    /// What amounts are shown in. Holdings in other currencies are
    /// converted at today's rate.
    pub base_currency: Option<String>,
    pub buy: Vec<Trade>,
    pub sell: Vec<Trade>,
    pub holding: Vec<Holding>,
    pub dividend: Vec<Dividend>,
    pub interest: Vec<Interest>,
    pub cash: Vec<Cash>,
    pub alert: Vec<Alert>,
}

/// A buy or a sell.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Trade {
    /// The ticker, or the ISIN (then the ticker is looked up).
    pub symbol: String,
    /// What it is, for showing until a price comes.
    pub name: Option<String>,
    /// `YYYY-MM-DD`.
    pub date: String,
    pub quantity: f64,
    /// Per share, in the instrument's currency.
    pub price: f64,
    #[serde(default)]
    pub fees: f64,
    /// What `price` and `fees` are in, if not the instrument's currency
    /// (Trade Republic's are always in EUR, also for US shares).
    pub currency: Option<String>,
    /// Which broker or account ("Trade Republic").
    pub account: Option<String>,
}

/// A position as a broker shows it (quantity and average price), for
/// accounts whose trades aren't listed: savings plans, imports.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Holding {
    /// The ticker; if missing, it's looked up from the ISIN.
    pub symbol: Option<String>,
    pub isin: Option<String>,
    pub name: Option<String>,
    pub quantity: f64,
    /// The average buy price per share (fees included), for gains, in the
    /// base currency (as brokers show it).
    pub average_price: Option<f64>,
    /// A price to use when there's no live one (e.g. the statement's), in
    /// the base currency.
    pub price: Option<f64>,
    pub price_date: Option<String>,
    pub account: Option<String>,
}

impl Holding {
    /// The symbol it's known by: its ticker, the ticker found for its ISIN
    /// (`resolved`), or the ISIN.
    pub fn key(&self, resolved: &std::collections::HashMap<String, String>) -> String {
        if let Some(symbol) = &self.symbol {
            return symbol.clone();
        }
        resolve_symbol(self.isin.as_deref().unwrap_or_default(), resolved)
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Dividend {
    pub symbol: String,
    pub date: String,
    /// The total received (after taxes, if that's what you write).
    pub amount: f64,
    pub account: Option<String>,
}

/// Interest paid on cash (after taxes), counted with realised gains.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Interest {
    pub date: String,
    pub amount: f64,
    pub account: Option<String>,
}

/// Whether `text` is an ISIN (`IE00BK5BQT80`): 2 letters, 9 letters or
/// digits, a check digit.
pub fn looks_like_isin(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() == 12
        && bytes[..2].iter().all(u8::is_ascii_uppercase)
        && bytes[2..11].iter().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        && bytes[11].is_ascii_digit()
}

/// The symbol a trade's `symbol` is known by: itself, or for an ISIN the
/// ticker found for it (else the ISIN).
pub fn resolve_symbol(symbol: &str, resolved: &std::collections::HashMap<String, String>) -> String {
    if looks_like_isin(symbol)
        && let Some(ticker) = resolved.get(symbol)
        && !ticker.is_empty()
    {
        return ticker.clone();
    }
    symbol.to_string()
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cash {
    pub name: String,
    pub amount: f64,
    pub account: Option<String>,
}

/// A price alert: the holding is flagged when its price goes below `below`
/// or above `above`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Alert {
    pub symbol: String,
    pub below: Option<f64>,
    pub above: Option<f64>,
}

impl Alert {
    /// What's wrong at `price`, if anything: "below 140".
    pub fn triggered(&self, price: f64) -> Option<String> {
        if let Some(below) = self.below
            && price < below
        {
            return Some(format!("below {below}"));
        }
        if let Some(above) = self.above
            && price > above
        {
            return Some(format!("above {above}"));
        }
        None
    }
}

impl Portfolio {
    /// `~/.config/next-term/portfolio.toml` (next to the settings).
    pub fn default_path() -> Option<PathBuf> {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| dirs::home_dir().map(|home| home.join(".config")))?;
        Some(base.join("next-term").join(FILE_NAME))
    }

    /// Reads the file; a missing file is an empty portfolio.
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let text = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        Self::parse(&text).with_context(|| format!("in {}", path.display()))
    }

    pub fn parse(text: &str) -> anyhow::Result<Self> {
        let portfolio: Self = toml::from_str(text)?;
        for trade in portfolio.buy.iter().chain(&portfolio.sell) {
            if parse_date(&trade.date).is_none() {
                bail!("{}: the date {:?} isn't YYYY-MM-DD", trade.symbol, trade.date);
            }
            if trade.quantity <= 0.0 || trade.price < 0.0 {
                bail!("{} on {}: quantity and price must be positive", trade.symbol, trade.date);
            }
        }
        for holding in &portfolio.holding {
            if holding.symbol.is_none() && holding.isin.is_none() {
                bail!("a [[holding]] needs an isin or a symbol");
            }
            if holding.quantity < 0.0 {
                bail!("{}: the quantity can't be negative", holding.isin.as_deref().unwrap_or_default());
            }
        }
        Ok(portfolio)
    }

    /// The ISINs to find tickers for: of holdings without a ticker, and
    /// trades or dividends written with an ISIN.
    pub fn isins_to_resolve(&self) -> Vec<String> {
        let mut isins: Vec<String> = Vec::new();
        let held = self.holding.iter().filter(|holding| holding.symbol.is_none()).filter_map(|holding| holding.isin.as_ref());
        let traded = self.buy.iter().chain(&self.sell).map(|trade| &trade.symbol);
        let paid = self.dividend.iter().map(|dividend| &dividend.symbol);
        for isin in held.chain(traded.chain(paid).filter(|symbol| looks_like_isin(symbol))) {
            if !isins.contains(isin) {
                isins.push(isin.clone());
            }
        }
        isins
    }

    pub fn base_currency(&self) -> &str {
        self.base_currency.as_deref().unwrap_or("EUR")
    }

    /// Every symbol traded or held with a ticker, in the order first seen
    /// (holdings known only by ISIN: see [`Portfolio::isins_to_resolve`]).
    pub fn symbols(&self) -> Vec<String> {
        let mut symbols: Vec<String> = Vec::new();
        let all = self.buy.iter().chain(&self.sell).map(|trade| &trade.symbol);
        let held = self.holding.iter().filter_map(|holding| holding.symbol.as_ref());
        for symbol in all.chain(held).chain(self.dividend.iter().map(|dividend| &dividend.symbol)) {
            if !symbols.contains(symbol) && !looks_like_isin(symbol) {
                symbols.push(symbol.clone());
            }
        }
        symbols
    }
}

pub fn parse_date(text: &str) -> Option<Date> {
    text.trim().parse().ok()
}

/// What can be added from the view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    Buy,
    Sell,
    Dividend,
}

/// Reads what's typed in the view and turns it into a file entry:
/// - buy / sell: `SYMBOL QUANTITY PRICE [DATE] [fees AMOUNT]`
///   (`VWCE.DE 12 118.40 2025-03-10 fees 2.95`);
/// - dividend: `SYMBOL AMOUNT [DATE]`.
///
/// The date defaults to `today`; decimal commas are fine (`118,40`).
pub fn parse_entry(kind: EntryKind, text: &str, today: Date) -> anyhow::Result<String> {
    let words: Vec<&str> = text.split_whitespace().collect();
    let number = |word: &str, what: &str| -> anyhow::Result<f64> {
        word.replace(',', ".").parse::<f64>().ok().filter(|n| *n >= 0.0).with_context(|| format!("{what}: {word:?} isn't a number"))
    };
    let Some(symbol) = words.first() else { bail!("type the ticker first, e.g. VWCE.DE") };
    let symbol = symbol.to_uppercase();
    let mut date = today;
    let mut fees = 0.0;
    let mut numbers = Vec::new();
    let mut rest = words[1..].iter();
    while let Some(word) = rest.next() {
        if let Some(parsed) = parse_date(word) {
            date = parsed;
        } else if word.eq_ignore_ascii_case("fees") || word.eq_ignore_ascii_case("fee") {
            let value = rest.next().context("fees: how much?")?;
            fees = number(value, "fees")?;
        } else {
            numbers.push(*word);
        }
    }
    if date > today {
        bail!("the date {date} is in the future");
    }
    match kind {
        EntryKind::Buy | EntryKind::Sell => {
            let [quantity, price] = numbers[..] else {
                bail!("write: TICKER QUANTITY PRICE [YYYY-MM-DD] [fees N]");
            };
            let quantity = number(quantity, "quantity")?;
            let price = number(price, "price")?;
            if quantity == 0.0 {
                bail!("the quantity can't be 0");
            }
            let table = if kind == EntryKind::Buy { "buy" } else { "sell" };
            let mut entry = format!(
                "[[{table}]]\nsymbol = \"{symbol}\"\ndate = \"{date}\"\nquantity = {quantity:?}\nprice = {price:?}\n"
            );
            if fees > 0.0 {
                entry.push_str(&format!("fees = {fees:?}\n"));
            }
            Ok(entry)
        }
        EntryKind::Dividend => {
            let [amount] = numbers[..] else { bail!("write: TICKER AMOUNT [YYYY-MM-DD]") };
            let amount = number(amount, "amount")?;
            Ok(format!("[[dividend]]\nsymbol = \"{symbol}\"\ndate = \"{date}\"\namount = {amount:?}\n"))
        }
    }
}

/// The start of a new portfolio file.
const NEW_FILE: &str = "\
# next-term's Investments view reads this file. It stays on this computer:
# only tickers, ISINs and fund names are sent to Yahoo Finance, to get prices.
# Tickers: VWCE.DE (Xetra), SWDA.MI (Milan), ...
# Prices are per share, in the ETF's currency; dates are YYYY-MM-DD.

base_currency = \"EUR\"
";

/// Appends `entry` (from [`parse_entry`]) to the file, creating it if
/// needed, and checks the result still reads.
pub fn append_entry(path: &Path, entry: &str) -> anyhow::Result<()> {
    let mut text = if path.exists() {
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?
    } else {
        NEW_FILE.to_string()
    };
    if !text.ends_with('\n') {
        text.push('\n');
    }
    text.push('\n');
    text.push_str(entry);
    Portfolio::parse(&text).context("the entry doesn't fit the file")?;
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder).ok();
    }
    std::fs::write(path, text).with_context(|| format!("writing {}", path.display()))
}

/// Creates the file (with an explanation) if it's missing, for editing.
pub fn ensure_file(path: &Path) -> anyhow::Result<()> {
    if path.exists() {
        return Ok(());
    }
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    std::fs::write(path, NEW_FILE).with_context(|| format!("writing {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(text: &str) -> Date {
        text.parse().unwrap()
    }

    #[test]
    fn reads_the_file() {
        let portfolio = Portfolio::parse(
            r#"
            [[buy]]
            symbol = "VWCE.DE"
            date = "2025-03-10"
            quantity = 12
            price = 118.40
            fees = 2.95
            [[sell]]
            symbol = "VWCE.DE"
            date = "2026-06-01"
            quantity = 2
            price = 150.1
            [[dividend]]
            symbol = "VHYL.MI"
            date = "2026-09-25"
            amount = 14.2
            [[cash]]
            name = "Savings"
            amount = 5000
            [[alert]]
            symbol = "VWCE.DE"
            below = 140
            "#,
        )
        .unwrap();
        assert_eq!(portfolio.base_currency(), "EUR");
        assert_eq!(portfolio.symbols(), ["VWCE.DE", "VHYL.MI"]);
        assert_eq!(portfolio.buy[0].fees, 2.95);
        assert!(portfolio.isins_to_resolve().is_empty());
        let held = Portfolio::parse("[[holding]]\nisin = \"IE00BK5BQT80\"\nquantity = 1.5\n").unwrap();
        assert_eq!(held.isins_to_resolve(), ["IE00BK5BQT80"]);
        let resolved = std::collections::HashMap::from([("IE00BK5BQT80".to_string(), "VWCE.DE".to_string())]);
        assert_eq!(held.holding[0].key(&resolved), "VWCE.DE");
        assert_eq!(held.holding[0].key(&Default::default()), "IE00BK5BQT80");
        assert!(Portfolio::parse("[[holding]]\nquantity = 1\n").is_err());
        assert!(looks_like_isin("US03703U1079") && !looks_like_isin("VWCE.DE") && !looks_like_isin("us03703u1079"));
        let traded = Portfolio::parse("[[buy]]\nsymbol = \"IE00BK5BQT80\"\ndate = \"2026-10-14\"\nquantity = 1\nprice = 1\n").unwrap();
        assert!(traded.symbols().is_empty(), "an ISIN isn't fetched as a ticker");
        assert_eq!(traded.isins_to_resolve(), ["IE00BK5BQT80"]);
        assert_eq!(resolve_symbol("IE00BK5BQT80", &resolved), "VWCE.DE");
        assert_eq!(resolve_symbol("SWDA.MI", &resolved), "SWDA.MI");
        assert_eq!(portfolio.alert[0].triggered(139.0), Some("below 140".into()));
        assert_eq!(portfolio.alert[0].triggered(150.0), None);
        assert!(Portfolio::parse("[[buy]]\nsymbol = \"X\"\ndate = \"10/03/2025\"\nquantity = 1\nprice = 1\n").is_err());
        assert!(Portfolio::parse("typo = 1\n").is_err());
    }

    #[test]
    fn entries_from_the_view() {
        let today = day("2026-12-16");
        assert_eq!(
            parse_entry(EntryKind::Buy, "vwce.de 12 118,40 2025-03-10 fees 2.95", today).unwrap(),
            "[[buy]]\nsymbol = \"VWCE.DE\"\ndate = \"2025-03-10\"\nquantity = 12.0\nprice = 118.4\nfees = 2.95\n"
        );
        assert_eq!(
            parse_entry(EntryKind::Sell, "SWDA.MI 3 101.5", today).unwrap(),
            "[[sell]]\nsymbol = \"SWDA.MI\"\ndate = \"2026-12-16\"\nquantity = 3.0\nprice = 101.5\n"
        );
        assert_eq!(
            parse_entry(EntryKind::Dividend, "VHYL.MI 14.2", today).unwrap(),
            "[[dividend]]\nsymbol = \"VHYL.MI\"\ndate = \"2026-12-16\"\namount = 14.2\n"
        );
        assert!(parse_entry(EntryKind::Buy, "VWCE.DE 12", today).is_err());
        assert!(parse_entry(EntryKind::Buy, "VWCE.DE x 1", today).is_err());
        assert!(parse_entry(EntryKind::Buy, "VWCE.DE 1 1 2027-01-01", today).is_err());
        assert!(parse_entry(EntryKind::Buy, "", today).is_err());
    }

    #[test]
    fn appends_keeping_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub").join(FILE_NAME);
        let entry = parse_entry(EntryKind::Buy, "VWCE.DE 1 100", day("2026-12-16")).unwrap();
        append_entry(&path, &entry).unwrap();
        append_entry(&path, &entry).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with("# next-term's Investments view"));
        assert_eq!(Portfolio::load(&path).unwrap().buy.len(), 2);
        assert!(append_entry(&path, "[[buy]]\nsymbol = 1\n").is_err());
        assert_eq!(Portfolio::load(&path).unwrap().buy.len(), 2, "a bad entry isn't written");
    }
}
