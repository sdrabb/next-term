//! Holdings and gains, from the portfolio's trades and the prices.
//!
//! Costs use the average cost method (as Italian brokers report): a buy
//! adds its quantity and its cost (price × quantity + fees); a sell takes
//! away the average cost of what's sold, and what it got above that
//! (minus fees) is a realised gain. Dividends are realised gains too.
//!
//! Amounts are in the portfolio's currency (EUR). A trade's price is in its
//! `currency` (Trade Republic's: EUR, also for US shares), else in the
//! instrument's; prices in another currency are converted at today's rate.
//! So a US share bought in euros has its real euro cost, and the dollar's
//! moves since then show in its gain, as the broker shows it.

use std::collections::HashMap;

use crate::portfolio::{Portfolio, looks_like_isin, parse_date, resolve_symbol};
use crate::quotes::Prices;

/// Where a position's price comes from.
#[derive(Debug, Clone, PartialEq)]
pub enum PriceSource {
    /// Yahoo Finance.
    Live,
    /// The holding's own price (e.g. from a broker statement), of this date.
    Given(Option<String>),
}

/// A holding (or a symbol sold out, kept for its realised gains).
#[derive(Debug, Clone, PartialEq)]
pub struct Position {
    /// The ticker (or the ISIN, if no ticker was found).
    pub symbol: String,
    pub isin: Option<String>,
    /// From the quote or the file; the symbol until prices come.
    pub name: String,
    pub account: Option<String>,
    pub quantity: f64,
    /// Per share, including fees, in the base currency (0 if unknown: see
    /// `cost_known`).
    pub average_cost: f64,
    /// Whether the cost is known: a holding without `average_price` has
    /// none, so no gain.
    pub cost_known: bool,
    /// The latest price, in the instrument's currency.
    pub price: Option<f64>,
    pub price_source: PriceSource,
    pub currency: String,
    /// The day's change of the price (0.01 = +1%).
    pub day_change: Option<f64>,
    /// In the base currency (below too).
    pub cost: f64,
    pub value: Option<f64>,
    /// What today's move changed the value by.
    pub day_change_value: Option<f64>,
    /// Value minus cost.
    pub gain: Option<f64>,
    /// From sells and dividends.
    pub realized: f64,
    /// Of the whole portfolio's value (cash included).
    pub weight: f64,
    /// A price alert that's triggered ("below 140").
    pub alert: Option<String>,
}

impl Position {
    pub fn gain_fraction(&self) -> Option<f64> {
        let gain = self.gain?;
        (self.cost > 0.0).then(|| gain / self.cost)
    }
}

/// The portfolio's totals, in the base currency.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Summary {
    /// Holdings plus cash.
    pub value: f64,
    pub cash: f64,
    /// What the current holdings cost (those whose cost is known).
    pub cost: f64,
    /// Of the holdings with a price and a known cost.
    pub gain: f64,
    /// From sells, dividends and interest.
    pub realized: f64,
    /// Interest on cash (part of `realized`).
    pub interest: f64,
    pub day_change_value: f64,
    /// Holdings without a price yet (their cost counts as their value).
    pub missing_prices: usize,
    /// Holdings without a known cost (no gain for them).
    pub unknown_costs: usize,
    pub alerts: usize,
    /// Value by account ("Trade Republic"; "" for entries without one),
    /// biggest first; cash included.
    pub accounts: Vec<(String, f64)>,
}

impl Summary {
    pub fn gain_fraction(&self) -> Option<f64> {
        (self.cost > 0.0).then(|| self.gain / self.cost)
    }

    /// The day's change of the holdings (cash left out).
    pub fn day_change(&self) -> Option<f64> {
        let before = self.value - self.cash - self.day_change_value;
        (before > 0.0 && self.day_change_value != 0.0).then(|| self.day_change_value / before)
    }
}

/// One instrument's book while adding things up.
#[derive(Debug, Default)]
struct Book {
    quantity: f64,
    /// In the instrument's currency.
    cost: f64,
    cost_known: bool,
    realized: f64,
    isin: Option<String>,
    name: Option<String>,
    account: Option<String>,
    /// A holding's own price (base currency) and its date.
    given_price: Option<(f64, Option<String>)>,
}

/// `key`'s book (made, and put in `order`, the first time).
fn book<'a>(books: &'a mut HashMap<String, Book>, order: &mut Vec<String>, key: &str) -> &'a mut Book {
    if !order.iter().any(|known| known == key) {
        order.push(key.to_string());
    }
    books.entry(key.to_string()).or_insert_with(|| Book { cost_known: true, ..Book::default() })
}

/// Every position (held ones first, by value), and the totals.
pub fn positions(portfolio: &Portfolio, prices: &Prices) -> (Vec<Position>, Summary) {
    // Trades in date order (buys before sells on the same day).
    let mut trades: Vec<(&str, bool, &crate::portfolio::Trade)> = portfolio
        .buy
        .iter()
        .map(|trade| (trade.date.as_str(), true, trade))
        .chain(portfolio.sell.iter().map(|trade| (trade.date.as_str(), false, trade)))
        .collect();
    trades.sort_by(|a, b| (a.0, !a.1).cmp(&(b.0, !b.1)));

    let base = portfolio.base_currency().to_string();
    let mut order: Vec<String> = Vec::new();
    let mut books: HashMap<String, Book> = HashMap::new();
    for (_, is_buy, trade) in trades {
        let book = book(&mut books, &mut order, &resolve_symbol(&trade.symbol, &prices.isin_symbols));
        if book.account.is_none() {
            book.account = trade.account.clone();
        }
        if book.name.is_none() {
            book.name = trade.name.clone();
        }
        if book.isin.is_none() && looks_like_isin(&trade.symbol) {
            book.isin = Some(trade.symbol.clone());
        }
        // To the base currency.
        let key = resolve_symbol(&trade.symbol, &prices.isin_symbols);
        let currency = trade
            .currency
            .clone()
            .or_else(|| prices.quotes.get(&key).map(|quote| quote.currency.clone()))
            .unwrap_or_else(|| base.clone());
        let rate = if currency == base { 1.0 } else { prices.rate(&currency) };
        if is_buy {
            book.quantity += trade.quantity;
            book.cost += (trade.quantity * trade.price + trade.fees) * rate;
        } else {
            let sold = trade.quantity.min(book.quantity);
            let average = if book.quantity > 0.0 { book.cost / book.quantity } else { 0.0 };
            book.realized += (sold * trade.price - trade.fees) * rate - sold * average;
            book.cost -= sold * average;
            book.quantity -= sold;
            if book.quantity < 1e-9 {
                book.quantity = 0.0;
                book.cost = 0.0;
            }
        }
    }
    for holding in &portfolio.holding {
        let book = book(&mut books, &mut order, &holding.key(&prices.isin_symbols));
        book.quantity += holding.quantity;
        match holding.average_price {
            Some(average) => book.cost += average * holding.quantity,
            None => book.cost_known = false,
        }
        book.isin = book.isin.take().or(holding.isin.clone());
        book.name = book.name.take().or(holding.name.clone());
        book.account = book.account.take().or(holding.account.clone());
        if let Some(price) = holding.price {
            book.given_price = Some((price, holding.price_date.clone()));
        }
    }
    for dividend in &portfolio.dividend {
        book(&mut books, &mut order, &resolve_symbol(&dividend.symbol, &prices.isin_symbols)).realized += dividend.amount;
    }

    let mut summary = Summary::default();
    let mut list = Vec::new();
    for symbol in order {
        let Some(book) = books.remove(&symbol) else { continue };
        let quote = prices.quotes.get(&symbol);
        let currency = quote.map_or_else(|| base.clone(), |quote| quote.currency.clone());
        let rate = if quote.is_some() { prices.rate(&currency) } else { 1.0 };
        let (price, price_source) = match (quote, &book.given_price) {
            (Some(quote), _) => (Some(quote.price), PriceSource::Live),
            (None, Some((price, date))) => (Some(*price), PriceSource::Given(date.clone())),
            (None, None) => (None, PriceSource::Live),
        };
        let day_change = quote.and_then(|quote| quote.day_change());
        let value = price.map(|price| price * book.quantity * rate);
        let day_change_value = match (value, day_change) {
            (Some(value), Some(change)) => Some(value - value / (1.0 + change)),
            _ => None,
        };
        let alert = price.and_then(|price| {
            portfolio.alert.iter().filter(|alert| alert.symbol == symbol).find_map(|alert| alert.triggered(price))
        });
        let name = quote
            .map(|quote| quote.name.clone())
            .filter(|name| !name.is_empty())
            .or(book.name.clone())
            .unwrap_or_else(|| symbol.clone());
        let cost = book.cost;
        let position = Position {
            name,
            isin: book.isin.clone(),
            account: book.account.clone(),
            quantity: book.quantity,
            average_cost: if book.quantity > 0.0 && book.cost_known { book.cost / book.quantity } else { 0.0 },
            cost_known: book.cost_known,
            price,
            price_source,
            currency,
            day_change,
            cost: if book.cost_known { cost } else { 0.0 },
            value,
            day_change_value,
            gain: value.filter(|_| book.cost_known).map(|value| value - cost),
            realized: book.realized,
            weight: 0.0,
            alert,
            symbol,
        };
        summary.cost += position.cost;
        summary.realized += position.realized;
        summary.value += position.value.unwrap_or(position.cost);
        summary.gain += position.gain.unwrap_or(0.0);
        summary.day_change_value += position.day_change_value.unwrap_or(0.0);
        if position.value.is_none() && position.quantity > 0.0 {
            summary.missing_prices += 1;
        }
        if !position.cost_known && position.quantity > 0.0 {
            summary.unknown_costs += 1;
        }
        if position.alert.is_some() {
            summary.alerts += 1;
        }
        list.push(position);
    }
    summary.interest = portfolio.interest.iter().map(|interest| interest.amount).sum();
    summary.realized += summary.interest;
    summary.cash = portfolio.cash.iter().map(|cash| cash.amount).sum();
    summary.value += summary.cash;
    for position in &mut list {
        let value = position.value.unwrap_or(position.cost);
        position.weight = if summary.value > 0.0 { value / summary.value } else { 0.0 };
    }
    // By account.
    let mut accounts: Vec<(String, f64)> = Vec::new();
    let mut add = |account: &Option<String>, value: f64| {
        let name = account.clone().unwrap_or_default();
        match accounts.iter_mut().find(|(known, _)| *known == name) {
            Some((_, total)) => *total += value,
            None => accounts.push((name, value)),
        }
    };
    for position in &list {
        add(&position.account, position.value.unwrap_or(position.cost));
    }
    for cash in &portfolio.cash {
        add(&cash.account, cash.amount);
    }
    accounts.sort_by(|a, b| b.1.total_cmp(&a.1));
    summary.accounts = accounts;
    // Held first, biggest first; sold-out ones last.
    list.sort_by(|a, b| {
        (b.quantity > 0.0)
            .cmp(&(a.quantity > 0.0))
            .then(b.value.unwrap_or(b.cost).total_cmp(&a.value.unwrap_or(a.cost)))
    });
    (list, summary)
}

/// The holdings' value each day of the prices' history (Unix seconds,
/// value in the base currency), from what was held that day. Cash isn't
/// included. Days before the first buy are left out; holdings (no dates)
/// count from the start, so with them the chart shows today's quantities
/// at past prices.
pub fn value_history(portfolio: &Portfolio, prices: &Prices) -> Vec<(i64, f64)> {
    // The days: those of the longest history.
    let Some(days) = prices.quotes.values().map(|quote| &quote.history).max_by_key(|history| history.len()) else {
        return Vec::new();
    };
    let day_of = |date: &str| {
        parse_date(date).and_then(|date| date.to_zoned(jiff::tz::TimeZone::UTC).ok()).map(|zoned| zoned.timestamp().as_second())
    };
    // (when, symbol, quantity change)
    let mut changes: Vec<(i64, String, f64)> = Vec::new();
    for trade in &portfolio.buy {
        let symbol = resolve_symbol(&trade.symbol, &prices.isin_symbols);
        changes.extend(day_of(&trade.date).map(|at| (at, symbol, trade.quantity)));
    }
    for trade in &portfolio.sell {
        let symbol = resolve_symbol(&trade.symbol, &prices.isin_symbols);
        changes.extend(day_of(&trade.date).map(|at| (at, symbol, -trade.quantity)));
    }
    for holding in &portfolio.holding {
        changes.push((i64::MIN, holding.key(&prices.isin_symbols), holding.quantity));
    }
    changes.sort_by_key(|(at, _, _)| *at);
    let Some(first) = changes.first().map(|(at, _, _)| *at) else { return Vec::new() };

    let mut held: HashMap<&str, f64> = HashMap::new();
    let mut next = 0;
    let mut history = Vec::new();
    for &(day, _) in days {
        // Trades of that day count (closes are at the end of the day).
        while next < changes.len() && changes[next].0 < day + 86_400 {
            *held.entry(changes[next].1.as_str()).or_default() += changes[next].2;
            next += 1;
        }
        if first != i64::MIN && day + 86_400 <= first {
            continue;
        }
        let value: f64 = held
            .iter()
            .filter(|(_, quantity)| **quantity > 1e-9)
            .filter_map(|(symbol, quantity)| {
                let quote = prices.quotes.get(*symbol)?;
                Some(quote.close_at(day)? * quantity * prices.rate(&quote.currency))
            })
            .sum();
        history.push((day, value));
    }
    history
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::quotes::Quote;

    fn quote(symbol: &str, price: f64, previous: f64, currency: &str, history: Vec<(i64, f64)>) -> Quote {
        Quote {
            symbol: symbol.into(),
            name: format!("{symbol} ETF"),
            currency: currency.into(),
            price,
            previous_close: Some(previous),
            time: 0,
            exchange: String::new(),
            history,
            extended_hours: false,
            session: None,
        }
    }

    const PORTFOLIO: &str = r#"
        [[buy]]
        symbol = "A.DE"
        date = "2026-01-02"
        quantity = 10
        price = 100
        fees = 10
        [[buy]]
        symbol = "A.DE"
        date = "2026-02-02"
        quantity = 10
        price = 120
        [[sell]]
        symbol = "A.DE"
        date = "2026-03-02"
        quantity = 5
        price = 130
        fees = 5
        [[buy]]
        symbol = "B.MI"
        date = "2026-01-02"
        quantity = 4
        price = 50
        [[dividend]]
        symbol = "B.MI"
        date = "2026-06-01"
        amount = 3
        [[cash]]
        name = "Savings"
        amount = 1000
        [[alert]]
        symbol = "B.MI"
        above = 55
    "#;

    #[test]
    fn average_cost_and_gains() {
        let portfolio = Portfolio::parse(PORTFOLIO).unwrap();
        let mut prices = Prices::default();
        prices.quotes.insert("A.DE".into(), quote("A.DE", 140.0, 125.0, "EUR", vec![]));
        prices.quotes.insert("B.MI".into(), quote("B.MI", 60.0, 60.0, "EUR", vec![]));
        let (list, summary) = positions(&portfolio, &prices);

        let a = &list[0];
        assert_eq!(a.symbol, "A.DE");
        // 20 shares cost 2210 (average 110.5); 5 sold at 130 - 5 fees.
        assert_eq!(a.quantity, 15.0);
        assert!((a.average_cost - 110.5).abs() < 1e-9);
        assert!((a.cost - 1657.5).abs() < 1e-9);
        assert!((a.realized - (650.0 - 5.0 - 552.5)).abs() < 1e-9);
        assert_eq!(a.value, Some(2100.0));
        assert!((a.gain.unwrap() - 442.5).abs() < 1e-9);
        assert!((a.day_change.unwrap() - 0.12).abs() < 1e-9);
        assert!((a.day_change_value.unwrap() - 225.0).abs() < 1e-9);

        let b = &list[1];
        assert_eq!(b.realized, 3.0, "the dividend");
        assert_eq!(b.alert.as_deref(), Some("above 55"));

        assert_eq!(summary.cash, 1000.0);
        assert_eq!(summary.value, 2100.0 + 240.0 + 1000.0);
        assert!((summary.gain - (442.5 + 40.0)).abs() < 1e-9);
        assert_eq!(summary.alerts, 1);
        assert!((summary.day_change().unwrap() - 225.0 / (2340.0 - 225.0)).abs() < 1e-9);
        assert!((list.iter().map(|p| p.weight).sum::<f64>() - 2340.0 / 3340.0).abs() < 1e-9);
    }

    #[test]
    fn other_currencies_and_missing_prices() {
        let portfolio = Portfolio::parse(PORTFOLIO).unwrap();
        let mut prices = Prices::default();
        prices.quotes.insert("A.DE".into(), quote("A.DE", 140.0, 140.0, "USD", vec![]));
        prices.rates.insert("USD".into(), 0.5);
        let (list, summary) = positions(&portfolio, &prices);
        assert_eq!(list[0].value, Some(1050.0));
        assert!((list[0].cost - 828.75).abs() < 1e-9);
        let b = list.iter().find(|p| p.symbol == "B.MI").unwrap();
        assert_eq!(b.value, None);
        assert_eq!(b.name, "B.MI");
        assert_eq!(summary.missing_prices, 1);
    }

    #[test]
    fn us_shares_bought_in_euros() {
        let portfolio = Portfolio::parse(
            "[[buy]]\nsymbol = \"ANT\"\ndate = \"2026-11-19\"\nquantity = 10\nprice = 87\nfees = 1\ncurrency = \"EUR\"\n",
        )
        .unwrap();
        let mut prices = Prices::default();
        prices.quotes.insert("ANT".into(), quote("ANT", 130.0, 130.0, "USD", vec![]));
        prices.rates.insert("USD".into(), 0.9);
        let (list, _) = positions(&portfolio, &prices);
        assert_eq!(list[0].cost, 871.0, "what was paid, in euros");
        assert!((list[0].average_cost - 87.1).abs() < 1e-9);
        assert!((list[0].value.unwrap() - 1170.0).abs() < 1e-9);
        assert!((list[0].gain.unwrap() - 299.0).abs() < 1e-9);
    }

    #[test]
    fn holdings_from_a_broker() {
        let portfolio = Portfolio::parse(
            r#"
            [[holding]]
            isin = "IE00BK5BQT80"
            name = "FTSE All-World"
            quantity = 10
            price = 160
            price_date = "2026-12-16"
            account = "Broker"
            [[holding]]
            isin = "US0000000001"
            name = "Private Co"
            quantity = 2
            average_price = 100
            price = 125
            account = "Broker"
            [[cash]]
            name = "Broker"
            amount = 500
            account = "Broker"
            [[cash]]
            name = "Bank"
            amount = 100
            "#,
        )
        .unwrap();
        let mut prices = Prices::default();
        prices.isin_symbols.insert("IE00BK5BQT80".into(), "VWCE.DE".into());
        prices.isin_symbols.insert("US0000000001".into(), String::new());
        prices.quotes.insert("VWCE.DE".into(), quote("VWCE.DE", 162.0, 162.0, "EUR", vec![]));
        let (list, summary) = positions(&portfolio, &prices);
        let world = &list[0];
        assert_eq!(world.symbol, "VWCE.DE", "found from the ISIN");
        assert_eq!(world.isin.as_deref(), Some("IE00BK5BQT80"));
        assert_eq!(world.price_source, PriceSource::Live);
        assert_eq!(world.value, Some(1620.0));
        assert_eq!(world.gain, None, "no average price: no gain");
        let private = &list[1];
        assert_eq!(private.symbol, "US0000000001", "no ticker: the ISIN");
        assert_eq!(private.name, "Private Co");
        assert_eq!(private.price_source, PriceSource::Given(None));
        assert_eq!(private.value, Some(250.0));
        assert_eq!(private.gain, Some(50.0));
        assert_eq!(summary.unknown_costs, 1);
        assert_eq!(summary.cost, 200.0);
        assert_eq!(summary.value, 1620.0 + 250.0 + 600.0);
        assert_eq!(summary.accounts, [("Broker".to_string(), 2370.0), (String::new(), 100.0)]);
    }

    #[test]
    fn value_over_time() {
        let portfolio = Portfolio::parse(PORTFOLIO).unwrap();
        let day = |date: &str| parse_date(date).unwrap().to_zoned(jiff::tz::TimeZone::UTC).unwrap().timestamp().as_second();
        let mut prices = Prices::default();
        let days = ["2026-01-01", "2026-01-02", "2026-02-02", "2026-03-02"];
        prices.quotes.insert("A.DE".into(), quote("A.DE", 1.0, 1.0, "EUR", days.iter().map(|d| (day(d), 100.0)).collect()));
        prices.quotes.insert("B.MI".into(), quote("B.MI", 1.0, 1.0, "EUR", vec![(day("2026-01-02"), 50.0)]));
        let history = value_history(&portfolio, &prices);
        let values: Vec<f64> = history.iter().map(|(_, value)| *value).collect();
        // Nothing before the first buy; then 10 A + 4 B; 20 A + 4 B; 15 A + 4 B.
        assert_eq!(values, [1200.0, 2200.0, 1700.0]);
    }
}
