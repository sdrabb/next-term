//! Prices from Yahoo Finance's chart endpoint (no account or key needed):
//! the latest price, the day's change and a year of daily closes.
//!
//! Requests go through `curl` (as git goes through `git`), and only carry
//! a ticker, or an ISIN or fund name to look a ticker up. Yahoo's endpoint isn't an official API: if it stops
//! answering, the last prices stay in the cache
//! (`~/.cache/next-term/quotes.json`) and the view says how old they are.
//!
//! Holdings in another currency than the portfolio's are converted with
//! Yahoo's exchange rates (`USDEUR=X`).

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Command;

use anyhow::{Context as _, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A symbol's prices.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Quote {
    pub symbol: String,
    /// "Vanguard FTSE All-World UCITS ETF USD Accumulation".
    pub name: String,
    /// What the prices are in ("EUR").
    pub currency: String,
    /// The latest price.
    pub price: f64,
    /// The last close before today's session, for the day's change.
    pub previous_close: Option<f64>,
    /// When `price` was set (Unix seconds).
    pub time: i64,
    /// "XETRA", "Milan".
    pub exchange: String,
    /// Daily closes for about a year: (Unix seconds, close), oldest first.
    pub history: Vec<(i64, f64)>,
    /// Whether the exchange has pre-market and after-hours trading (US
    /// shares; not European ETFs).
    #[serde(default)]
    pub extended_hours: bool,
    /// Set when `price` is from outside the regular session.
    #[serde(default)]
    pub session: Option<Session>,
}

/// Trading outside the regular session (US shares: before 15:30 and after
/// 22:00 Italian time).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Session {
    PreMarket,
    AfterHours,
}

impl Session {
    pub fn label(self) -> &'static str {
        match self {
            Session::PreMarket => "pre-market",
            Session::AfterHours => "after hours",
        }
    }
}

impl Quote {
    /// The day's change as a fraction (0.01 = +1%).
    pub fn day_change(&self) -> Option<f64> {
        let previous = self.previous_close.filter(|close| *close > 0.0)?;
        Some(self.price / previous - 1.0)
    }

    /// The close at or before `time` (or the first one).
    pub fn close_at(&self, time: i64) -> Option<f64> {
        let index = self.history.partition_point(|(at, _)| *at <= time);
        match index {
            0 => self.history.first().map(|(_, close)| *close),
            _ => Some(self.history[index - 1].1),
        }
    }
}

/// `text` for a URL (letters, digits and `.-_=^` as they are).
fn encode(text: &str) -> String {
    text.bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || b".-_=^".contains(&byte) {
                (byte as char).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}

/// The URL for `symbol`'s last year of daily prices.
fn chart_url(symbol: &str) -> String {
    format!("https://query1.finance.yahoo.com/v8/finance/chart/{}?range=1y&interval=1d", encode(symbol))
}

/// The URL for searching tickers by ISIN or name.
fn search_url(query: &str) -> String {
    format!("https://query2.finance.yahoo.com/v1/finance/search?q={}&quotesCount=15&newsCount=0", encode(query))
}

/// Downloads `url` (blocking).
fn get(url: &str) -> anyhow::Result<String> {
    let output = Command::new("curl")
        .args(["--silent", "--show-error", "--max-time", "20", "--user-agent", "Mozilla/5.0"])
        .arg(url)
        .output()
        .context("couldn't run curl")?;
    if !output.status.success() {
        bail!("{}", String::from_utf8_lossy(&output.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Downloads `symbol`'s quote (blocking: call from a background thread).
///
/// For shares traded before and after the regular session (US ones), the
/// latest of those prices is used when it's newer: brokers like Trade
/// Republic trade them in euros nearly all day, so their price moves
/// while Nasdaq is closed.
pub fn fetch(symbol: &str) -> anyhow::Result<Quote> {
    let mut quote = parse_chart(symbol, &get(&chart_url(symbol))?)?;
    if quote.extended_hours {
        let url = format!(
            "https://query1.finance.yahoo.com/v8/finance/chart/{}?range=1d&interval=5m&includePrePost=true",
            encode(symbol)
        );
        match get(&url) {
            Ok(json) => apply_extended(&mut quote, &json),
            Err(error) => log::info!("{symbol}: no pre/after-market prices: {error:#}"),
        }
    }
    Ok(quote)
}

/// Takes the latest pre-market or after-hours price from an intraday
/// answer, if it's newer than the regular one.
fn apply_extended(quote: &mut Quote, json: &str) {
    let Ok(value) = serde_json::from_str::<Value>(json) else { return };
    let result = &value["chart"]["result"][0];
    let times = result["timestamp"].as_array().cloned().unwrap_or_default();
    let closes = result["indicators"]["quote"][0]["close"].as_array().cloned().unwrap_or_default();
    let Some((time, price)) = times
        .iter()
        .zip(&closes)
        .filter_map(|(at, close)| Some((at.as_i64()?, close.as_f64()?)))
        .max_by_key(|(at, _)| *at)
    else {
        return;
    };
    let regular = &result["meta"]["currentTradingPeriod"]["regular"];
    let (Some(start), Some(end)) = (regular["start"].as_i64(), regular["end"].as_i64()) else { return };
    let session = if time < start {
        Session::PreMarket
    } else if time >= end {
        Session::AfterHours
    } else {
        return; // In the session: the regular price is the one.
    };
    if time <= quote.time {
        return;
    }
    if session == Session::PreMarket {
        // Before today's session the regular price is yesterday's close:
        // the day's change is against it.
        quote.previous_close = Some(quote.price);
    }
    quote.price = price;
    quote.time = time;
    quote.session = Some(session);
}

/// A search result: (symbol, exchange code, long name).
type Found = (String, String, String);

fn parse_search(json: &str) -> Vec<Found> {
    let Ok(value) = serde_json::from_str::<Value>(json) else { return Vec::new() };
    let text = |quote: &Value, key: &str| quote[key].as_str().unwrap_or_default().to_string();
    value["quotes"]
        .as_array()
        .map(|quotes| {
            quotes
                .iter()
                .filter(|quote| !text(quote, "symbol").is_empty())
                .map(|quote| (text(quote, "symbol"), text(quote, "exchange"), text(quote, "longname")))
                .collect()
        })
        .unwrap_or_default()
}

/// Exchanges in order of preference: Xetra, Milan, then other euro ones.
const PREFERRED_EXCHANGES: [&str; 8] = ["GER", "MIL", "AMS", "PAR", "BRU", "MCE", "FRA", "STU"];

/// The best of `found` (the earlier preferred exchange; else the first).
fn best(found: &[Found]) -> Option<String> {
    PREFERRED_EXCHANGES
        .iter()
        .find_map(|exchange| found.iter().find(|(_, at, _)| at == exchange))
        .or(found.first())
        .map(|(symbol, _, _)| symbol.clone())
}

/// Finds the ticker of `isin`, preferring Xetra and Milan.
///
/// Yahoo's search by ISIN often gives one listing only (VWCE's ISIN gives
/// London's VWRA.L, in dollars); searching then by that listing's exact
/// name finds the others (VWCE.DE on Xetra), and only those with the same
/// name are taken.
pub fn resolve_isin(isin: &str) -> anyhow::Result<String> {
    let by_isin = parse_search(&get(&search_url(isin))?);
    if by_isin.is_empty() {
        bail!("{isin}: no ticker found");
    }
    let has_preferred = |found: &[Found]| found.iter().any(|(_, at, _)| PREFERRED_EXCHANGES[..2].contains(&at.as_str()));
    if !has_preferred(&by_isin)
        && let Some(name) = by_isin.iter().map(|(_, _, name)| name).find(|name| !name.is_empty())
        && let Ok(text) = get(&search_url(name))
    {
        let mut same: Vec<Found> = parse_search(&text).into_iter().filter(|(_, _, other)| other == name).collect();
        same.extend(by_isin.iter().cloned());
        return best(&same).context("no ticker");
    }
    best(&by_isin).context("no ticker")
}

/// Reads Yahoo's chart answer.
pub fn parse_chart(symbol: &str, json: &str) -> anyhow::Result<Quote> {
    let value: Value = serde_json::from_str(json).with_context(|| format!("{symbol}: not a price answer"))?;
    let chart = &value["chart"];
    if let Some(description) = chart["error"]["description"].as_str() {
        bail!("{symbol}: {description}");
    }
    let result = &chart["result"][0];
    let meta = &result["meta"];
    let price = meta["regularMarketPrice"].as_f64().with_context(|| format!("{symbol}: no price (is the ticker right?)"))?;
    let time = meta["regularMarketTime"].as_i64().unwrap_or(0);
    let times = result["timestamp"].as_array().cloned().unwrap_or_default();
    let closes = result["indicators"]["quote"][0]["close"].as_array().cloned().unwrap_or_default();
    let mut history: Vec<(i64, f64)> = times
        .iter()
        .zip(&closes)
        .filter_map(|(at, close)| Some((at.as_i64()?, close.as_f64()?)))
        .collect();
    history.sort_by_key(|(at, _)| *at);
    // The day's change: Yahoo's percentage if given, else the last close of
    // an earlier day.
    let previous_close = match meta["regularMarketChangePercent"].as_f64() {
        Some(percent) if percent > -100.0 => Some(price / (1.0 + percent / 100.0)),
        _ => {
            let day = |at: i64| at.div_euclid(86_400);
            history.iter().rev().find(|(at, _)| day(*at) < day(time)).map(|(_, close)| *close)
        }
    };
    let text = |key: &str| meta[key].as_str().unwrap_or_default().to_string();
    let mut name = text("longName");
    if name.is_empty() {
        name = text("shortName");
    }
    Ok(Quote {
        symbol: symbol.to_string(),
        name,
        currency: text("currency"),
        price,
        previous_close,
        time,
        exchange: text("fullExchangeName"),
        history,
        extended_hours: meta["hasPrePostMarketData"].as_bool().unwrap_or(false),
        session: None,
    })
}

/// The exchange rate from `from` to `to` (1 `from` = rate `to`).
pub fn fetch_rate(from: &str, to: &str) -> anyhow::Result<f64> {
    if from == to {
        return Ok(1.0);
    }
    Ok(fetch(&format!("{from}{to}=X"))?.price)
}

/// Everything fetched: quotes by symbol, and exchange rates to the base
/// currency by currency.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Prices {
    pub quotes: HashMap<String, Quote>,
    pub rates: HashMap<String, f64>,
    /// Tickers found for ISINs ("" if none was found).
    #[serde(default)]
    pub isin_symbols: HashMap<String, String>,
    /// When they were fetched (Unix seconds).
    pub fetched: i64,
}

impl Prices {
    /// The rate to the base currency for `currency` (1 if unknown).
    pub fn rate(&self, currency: &str) -> f64 {
        self.rates.get(currency).copied().unwrap_or(1.0)
    }

    /// Looks up the tickers of `isins` not known yet (`retry`: also those
    /// not found before), then fetches `symbols`, those tickers, and the
    /// rates their currencies need, keeping the old quote of a symbol that
    /// fails. Returns the errors (an ISIN without a ticker isn't one: the
    /// holding can have its own price).
    pub fn refresh(&mut self, symbols: &[String], isins: &[String], base_currency: &str, retry: bool) -> Vec<String> {
        let mut errors = Vec::new();
        for isin in isins {
            let known = self.isin_symbols.get(isin);
            if known.is_some_and(|symbol| !symbol.is_empty() || !retry) {
                continue;
            }
            match resolve_isin(isin) {
                Ok(symbol) => {
                    self.isin_symbols.insert(isin.clone(), symbol);
                }
                Err(error) => {
                    log::info!("no ticker for {isin}: {error:#}");
                    self.isin_symbols.insert(isin.clone(), String::new());
                }
            }
        }
        let mut symbols = symbols.to_vec();
        for isin in isins {
            match self.isin_symbols.get(isin) {
                Some(symbol) if !symbol.is_empty() && !symbols.contains(symbol) => symbols.push(symbol.clone()),
                _ => {}
            }
        }
        for symbol in &symbols {
            match fetch(symbol) {
                Ok(quote) => {
                    self.quotes.insert(symbol.clone(), quote);
                }
                Err(error) => errors.push(format!("{error:#}")),
            }
        }
        let mut currencies: Vec<String> = symbols.iter().filter_map(|s| self.quotes.get(s.as_str())).map(|q| q.currency.clone()).collect();
        currencies.sort();
        currencies.dedup();
        for currency in currencies.into_iter().filter(|c| !c.is_empty()) {
            match fetch_rate(&currency, base_currency) {
                Ok(rate) => {
                    self.rates.insert(currency, rate);
                }
                Err(error) => errors.push(format!("{currency} → {base_currency}: {error:#}")),
            }
        }
        self.fetched = jiff::Timestamp::now().as_second();
        errors
    }

    /// `~/.cache/next-term/quotes.json`.
    fn cache_path() -> Option<PathBuf> {
        Some(dirs::cache_dir()?.join("next-term").join("quotes.json"))
    }

    /// The prices fetched last time (none if there's no cache).
    pub fn load_cache() -> Self {
        Self::cache_path()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub fn save_cache(&self) {
        let Some(path) = Self::cache_path() else { return };
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder).ok();
        }
        if let Ok(text) = serde_json::to_string(self)
            && let Err(error) = std::fs::write(&path, text)
        {
            log::warn!("couldn't cache prices in {}: {error}", path.display());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANSWER: &str = r#"{"chart":{"result":[{"meta":{"currency":"EUR","symbol":"VWCE.DE",
        "fullExchangeName":"XETRA","regularMarketTime":1797427619,"regularMarketPrice":162.16,
        "regularMarketChangePercent":0.148,"longName":"Vanguard FTSE All-World UCITS ETF",
        "shortName":"Vanguard FTSE"},
        "timestamp":[1797235200,1797321600,1797408000],
        "indicators":{"quote":[{"close":[164.52,161.92,null]}]}}],"error":null}}"#;

    #[test]
    fn reads_yahoo_answers() {
        let quote = parse_chart("VWCE.DE", ANSWER).unwrap();
        assert_eq!(quote.name, "Vanguard FTSE All-World UCITS ETF");
        assert_eq!(quote.currency, "EUR");
        assert_eq!(quote.exchange, "XETRA");
        assert_eq!(quote.price, 162.16);
        assert_eq!(quote.history, [(1797235200, 164.52), (1797321600, 161.92)], "gaps dropped");
        let change = quote.day_change().unwrap();
        assert!((change - 0.00148).abs() < 1e-9, "{change}");
        assert_eq!(quote.close_at(1797321600 + 10), Some(161.92));
        assert_eq!(quote.close_at(0), Some(164.52));

        // Without Yahoo's percentage: the last close of an earlier day.
        let plain = ANSWER.replace(r#""regularMarketChangePercent":0.148,"#, "");
        assert_eq!(parse_chart("VWCE.DE", &plain).unwrap().previous_close, Some(161.92));

        let missing = r#"{"chart":{"result":null,"error":{"code":"Not Found","description":"No data found, symbol may be delisted"}}}"#;
        let error = parse_chart("NOPE.MI", missing).unwrap_err().to_string();
        assert!(error.contains("NOPE.MI: No data found"), "{error}");
        assert!(parse_chart("X", "<html>").is_err());
    }

    /// Asks Yahoo for real (needs the network): `cargo test -p nt-invest -- --ignored`.
    #[test]
    #[ignore]
    fn live_prices() {
        for symbol in ["VWCE.DE", "SWDA.MI"] {
            let quote = fetch(symbol).unwrap();
            println!("{symbol}: {} {} {:?} {} days {}", quote.price, quote.currency, quote.day_change(), quote.history.len(), quote.name);
            assert!(quote.price > 0.0 && quote.history.len() > 200);
        }
        assert_eq!(resolve_isin("IE00BK5BQT80").unwrap(), "VWCE.DE", "Xetra, not London");
        let rate = fetch_rate("USD", "EUR").unwrap();
        println!("USD→EUR {rate}");
        assert!(rate > 0.3 && rate < 3.0);
    }

    #[test]
    fn pre_market_prices() {
        let mut quote = parse_chart("VWCE.DE", ANSWER).unwrap();
        quote.price = 129.0;
        quote.previous_close = Some(125.0);
        quote.time = 1000;
        let intraday = |times: &str, closes: &str| {
            format!(
                r#"{{"chart":{{"result":[{{"meta":{{"currentTradingPeriod":{{"regular":{{"start":5000,"end":9000}}}}}},
                "timestamp":[{times}],"indicators":{{"quote":[{{"close":[{closes}]}}]}}}}]}}}}"#
            )
        };
        // Before the session: the pre-market price, against yesterday's close.
        let mut pre = quote.clone();
        apply_extended(&mut pre, &intraday("3000,3300,3600", "133.0,134.0,null"));
        assert_eq!((pre.price, pre.time, pre.session), (134.0, 3300, Some(Session::PreMarket)));
        assert!((pre.day_change().unwrap() - (134.0 / 129.0 - 1.0)).abs() < 1e-12);
        // In the session: the regular price stays.
        let mut open = quote.clone();
        apply_extended(&mut open, &intraday("3000,6000", "133.0,131.0"));
        assert_eq!((open.price, open.session), (129.0, None));
        // After hours: against yesterday's close still.
        let mut after = quote.clone();
        apply_extended(&mut after, &intraday("8000,9500", "130.0,128.5"));
        assert_eq!((after.price, after.session, after.previous_close), (128.5, Some(Session::AfterHours), Some(125.0)));
        assert!(!quote.extended_hours, "ETFs on Xetra have no extended hours");
    }

    #[test]
    fn picks_xetra_then_milan() {
        let found = |list: &[(&str, &str)]| -> Vec<Found> {
            list.iter().map(|(symbol, at)| (symbol.to_string(), at.to_string(), "Fund".to_string())).collect()
        };
        assert_eq!(best(&found(&[("VWRA.L", "LSE"), ("VWCE.MI", "MIL"), ("VWCE.DE", "GER")])).as_deref(), Some("VWCE.DE"));
        assert_eq!(best(&found(&[("VWRA.L", "LSE"), ("VWCE.MI", "MIL")])).as_deref(), Some("VWCE.MI"));
        assert_eq!(best(&found(&[("ANT", "NMS")])).as_deref(), Some("ANT"));
        assert_eq!(best(&[]), None);
        let answer = r#"{"quotes":[{"symbol":"VWRA.L","exchange":"LSE","longname":"Vanguard FTSE All-World"},{"exchange":"X"}]}"#;
        assert_eq!(parse_search(answer), [("VWRA.L".into(), "LSE".into(), "Vanguard FTSE All-World".into())]);
        assert!(search_url("Vanguard FTSE (Acc)").contains("q=Vanguard%20FTSE%20%28Acc%29&"));
    }

    #[test]
    fn urls_carry_only_the_ticker() {
        assert_eq!(
            chart_url("SWDA.MI"),
            "https://query1.finance.yahoo.com/v8/finance/chart/SWDA.MI?range=1y&interval=1d"
        );
        assert!(chart_url("A B&c").contains("A%20B%26c"));
        assert!(chart_url("USDEUR=X").contains("/USDEUR=X?"));
    }
}
