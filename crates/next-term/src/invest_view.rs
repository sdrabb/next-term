//! The Investments view (optional: `[investments] enabled = true` in the
//! settings): your ETFs' value, the day's move and your gains, from
//! `~/.config/next-term/portfolio.toml` and Yahoo Finance's prices (see
//! the `nt_invest` crate).
//!
//! - Totals: value (cash included), today's change, gain on what you hold,
//!   realised gains (sells and dividends), cash.
//! - The holdings' value over 1 month to 1 year (`1`–`4`), and how the
//!   portfolio is split.
//! - A row per ETF: quantity, average cost, price, day, value, gain,
//!   weight and its last 30 days. Price alerts mark the row.
//!
//! Amounts start hidden (`••••`), for screen sharing: `H` shows them;
//! percentages are always shown. `a` adds a buy, `s` a sell, `d` a
//! dividend (`TICKER QUANTITY PRICE [DATE] [fees N]`), `e` opens the file,
//! `r` fetches prices, Enter opens the selected ETF on Yahoo Finance.
//!
//! Prices are fetched every `refresh_minutes` during market hours, and
//! cached so the view opens offline. The file is re-read when it changes.

use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, ElementId, EventEmitter, FocusHandle, Focusable,
    FontWeight, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, PathBuilder,
    Pixels, Render, Rgba, SharedString, StatefulInteractiveElement as _, Styled as _, Task, Window,
    canvas, div, point, px, relative,
};
use nt_config::InvestmentsConfig;
use nt_invest::portfolio::{self, EntryKind};
use nt_invest::positions::positions;
use nt_invest::quotes::Prices;
use nt_invest::{Portfolio, Position, Summary, currency_symbol, format_amount, format_percent, value_history};

use crate::actions::{Copy, Paste};
use crate::line_input::{LineInput, LineKey};
use crate::{chrome, syntax_theme};

/// How often the view checks the file and whether prices are due.
const TICK: Duration = Duration::from_secs(30);
/// Outside market hours, prices older than this are fetched anyway.
const STALE: i64 = 12 * 3600;
const HIDDEN: &str = "••••";

/// What the Investments view asks its owner to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InvestEvent {
    /// Open the portfolio file in the editor.
    OpenFile(PathBuf),
    Close,
}

/// What's being typed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InputKind {
    Entry(EntryKind),
    /// The path of a Trade Republic statement to import.
    Import,
}

/// How far back the chart goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ChartRange {
    Week,
    Month,
    Quarter,
    HalfYear,
    Year,
}

impl ChartRange {
    const ALL: [ChartRange; 5] =
        [ChartRange::Week, ChartRange::Month, ChartRange::Quarter, ChartRange::HalfYear, ChartRange::Year];

    fn label(self) -> &'static str {
        match self {
            ChartRange::Week => "1W",
            ChartRange::Month => "1M",
            ChartRange::Quarter => "3M",
            ChartRange::HalfYear => "6M",
            ChartRange::Year => "1Y",
        }
    }

    fn days(self) -> i64 {
        match self {
            ChartRange::Week => 7,
            ChartRange::Month => 31,
            ChartRange::Quarter => 92,
            ChartRange::HalfYear => 183,
            ChartRange::Year => 366,
        }
    }
}

pub struct InvestView {
    settings: InvestmentsConfig,
    path: Option<PathBuf>,
    portfolio: Portfolio,
    /// When the file was read (to notice edits).
    file_time: Option<SystemTime>,
    load_error: Option<String>,
    prices: Prices,
    positions: Vec<Position>,
    summary: Summary,
    history: Vec<(i64, f64)>,
    range: ChartRange,
    hide_amounts: bool,
    selected: usize,
    input: Option<(InputKind, LineInput)>,
    message: Option<(String, bool)>,
    fetching: bool,
    fetch_task: Option<Task<()>>,
    focus_handle: FocusHandle,
    _tick: Task<()>,
}

impl EventEmitter<InvestEvent> for InvestView {}

impl Focusable for InvestView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl InvestView {
    pub fn new(settings: &InvestmentsConfig, cx: &mut Context<Self>) -> Self {
        let mut view = Self {
            settings: settings.clone(),
            path: Portfolio::default_path(),
            portfolio: Portfolio::default(),
            file_time: None,
            load_error: None,
            prices: Prices::load_cache(),
            positions: Vec::new(),
            summary: Summary::default(),
            history: Vec::new(),
            range: ChartRange::Quarter,
            hide_amounts: settings.hide_amounts,
            selected: 0,
            input: None,
            message: None,
            fetching: false,
            fetch_task: None,
            focus_handle: cx.focus_handle(),
            _tick: Self::tick(cx),
        };
        view.reload_file();
        if view.prices_due() {
            view.fetch(cx);
        }
        view
    }

    /// Every half minute: re-reads the file if it changed, fetches prices
    /// when due.
    fn tick(cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                let alive = this.update(cx, |this, cx| {
                    if this.file_changed() {
                        this.reload_file();
                        this.fetch(cx);
                        cx.notify();
                    } else if this.prices_due() {
                        this.fetch(cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
    }

    fn modified_time(&self) -> Option<SystemTime> {
        std::fs::metadata(self.path.as_ref()?).and_then(|meta| meta.modified()).ok()
    }

    fn file_changed(&self) -> bool {
        self.modified_time() != self.file_time
    }

    /// Reads the portfolio file again.
    fn reload_file(&mut self) {
        self.file_time = self.modified_time();
        match self.path.as_ref().map(|path| Portfolio::load(path)) {
            Some(Ok(portfolio)) => {
                self.portfolio = portfolio;
                self.load_error = None;
            }
            Some(Err(error)) => self.load_error = Some(format!("{error:#}")),
            None => self.load_error = Some("no home folder for the portfolio file".into()),
        }
        self.recompute();
    }

    fn recompute(&mut self) {
        (self.positions, self.summary) = positions(&self.portfolio, &self.prices);
        self.history = value_history(&self.portfolio, &self.prices);
        self.selected = self.selected.min(self.positions.len().saturating_sub(1));
    }

    /// Whether prices should be fetched: some are missing, or they're old
    /// (during market hours: older than `refresh_minutes`).
    fn prices_due(&self) -> bool {
        let symbols = self.portfolio.symbols();
        let isins = self.portfolio.isins_to_resolve();
        if (symbols.is_empty() && isins.is_empty()) || self.fetching {
            return false;
        }
        if symbols.iter().any(|symbol| !self.prices.quotes.contains_key(symbol)) {
            return true;
        }
        let missing = |isin: &String| match self.prices.isin_symbols.get(isin) {
            None => true,
            Some(symbol) => !symbol.is_empty() && !self.prices.quotes.contains_key(symbol),
        };
        if isins.iter().any(missing) {
            return true;
        }
        let age = jiff::Timestamp::now().as_second() - self.prices.fetched;
        let now = jiff::Zoned::now();
        let weekday = now.weekday().to_monday_one_offset();
        let market_hours = weekday <= 5 && (8..18).contains(&now.hour());
        let every = self.settings.refresh_minutes.max(1) as i64 * 60;
        age >= STALE || (market_hours && age >= every)
    }

    /// Fetches prices in the background (`retry`: also looks again for
    /// the tickers of ISINs not found before).
    fn fetch_with(&mut self, retry: bool, cx: &mut Context<Self>) {
        let symbols = self.portfolio.symbols();
        let isins = self.portfolio.isins_to_resolve();
        if (symbols.is_empty() && isins.is_empty()) || self.fetch_task.is_some() {
            return;
        }
        self.fetching = true;
        let mut prices = self.prices.clone();
        let base = self.portfolio.base_currency().to_string();
        let work = cx.background_executor().spawn(async move {
            let errors = prices.refresh(&symbols, &isins, &base, retry);
            prices.save_cache();
            (prices, errors)
        });
        self.fetch_task = Some(cx.spawn(async move |this, cx| {
            let (prices, errors) = work.await;
            let _ = this.update(cx, |this, cx| {
                this.fetch_task = None;
                this.fetching = false;
                this.prices = prices;
                this.recompute();
                this.message = (!errors.is_empty()).then(|| (format!("Prices: {}", errors.join(" · ")), true));
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn fetch(&mut self, cx: &mut Context<Self>) {
        self.fetch_with(false, cx);
    }

    /// The bar's text: today's change of the holdings, and how many alerts.
    pub fn bar_status(&self) -> (Option<f64>, usize) {
        (self.summary.day_change(), self.summary.alerts)
    }

    // ----- Showing amounts ------------------------------------------------------

    fn money(&self, amount: f64) -> String {
        if self.hide_amounts {
            return HIDDEN.into();
        }
        format!("{}{}", currency_symbol(self.portfolio.base_currency()), format_amount(amount))
    }

    fn signed_money(&self, amount: f64) -> String {
        if self.hide_amounts {
            return HIDDEN.into();
        }
        let sign = if amount >= 0.0 { "+" } else { "-" };
        format!("{sign}{}{}", currency_symbol(self.portfolio.base_currency()), format_amount(amount.abs()))
    }

    /// A per-share price in the base currency (not hidden: it says nothing
    /// about how much you hold).
    fn base_price(&self, value: f64) -> String {
        format!("{}{}", currency_symbol(self.portfolio.base_currency()), format_amount(value))
    }

    fn quantity(&self, quantity: f64) -> String {
        if self.hide_amounts {
            return HIDDEN.into();
        }
        let text = format!("{quantity:.4}");
        text.trim_end_matches('0').trim_end_matches('.').to_string()
    }

    // ----- Commands ---------------------------------------------------------------

    fn submit_input(&mut self, cx: &mut Context<Self>) {
        let Some((input_kind, input)) = self.input.take() else { return };
        let text = input.text().to_string();
        if text.trim().is_empty() {
            return;
        }
        let Some(path) = self.path.clone() else { return };
        let kind = match input_kind {
            InputKind::Entry(kind) => kind,
            InputKind::Import => return self.import_statement(PathBuf::from(text.trim()), path, cx),
        };
        let result = portfolio::parse_entry(kind, &text, jiff::Zoned::now().date())
            .and_then(|entry| portfolio::append_entry(&path, &entry));
        match result {
            Ok(()) => {
                let what = match kind {
                    EntryKind::Buy => "Buy",
                    EntryKind::Sell => "Sell",
                    EntryKind::Dividend => "Dividend",
                };
                self.message = Some((format!("{what} added to {}", path.display()), false));
                self.reload_file();
                self.fetch(cx);
            }
            Err(error) => {
                self.message = Some((format!("{error:#}"), true));
                // Typed again, to fix it.
                self.input = Some((input_kind, input));
            }
        }
    }

    /// Imports a Trade Republic statement (in the background: pdftotext).
    fn import_statement(&mut self, statement: PathBuf, portfolio: PathBuf, cx: &mut Context<Self>) {
        self.message = Some((format!("Importing {}…", statement.display()), false));
        let work = cx.background_executor().spawn(async move {
            let source = statement.file_name().map_or_else(String::new, |name| name.to_string_lossy().into_owned());
            let is_csv = statement.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("csv"));
            let account = nt_invest::statement::ACCOUNT;
            if is_csv {
                // The transactions export: every trade, with its cost.
                let found = nt_invest::transactions::read(&statement)?;
                nt_invest::transactions::import(&portfolio, &found, &source)?;
                let period = found.period.map(|(from, to)| format!(" from {from} to {to}")).unwrap_or_default();
                return anyhow::Ok(format!(
                    "Imported {} trades and {} interest payments{period} as account \"{account}\". \
                     The cash is the sum of the movements: right if the export starts at the account's opening.",
                    found.trades.len(),
                    found.interest.len(),
                ));
            }
            let text = nt_invest::statement::pdf_text(&statement)?;
            let parsed = nt_invest::statement::parse(&text)?;
            nt_invest::statement::import(&portfolio, &parsed, &source)?;
            let cash = if parsed.cash.is_some() { " and the cash" } else { "" };
            anyhow::Ok(format!(
                "Imported {} positions{cash} as account \"{account}\". For gains, add each one's average_price from the app (e), \
                 or import the transactions CSV instead.",
                parsed.positions.len(),
            ))
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(message) => {
                        this.message = Some((message, false));
                        this.reload_file();
                        this.fetch_with(true, cx);
                    }
                    Err(error) => this.message = Some((format!("Import: {error:#}"), true)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn open_file(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.path.clone() else { return };
        match portfolio::ensure_file(&path) {
            Ok(()) => cx.emit(InvestEvent::OpenFile(path)),
            Err(error) => self.message = Some((format!("{error:#}"), true)),
        }
    }

    fn open_selected_on_yahoo(&self) {
        if let Some(position) = self.positions.get(self.selected) {
            // No ticker found: Yahoo's search for the ISIN.
            let url = if position.isin.as_ref() == Some(&position.symbol) {
                format!("https://finance.yahoo.com/lookup?s={}", position.symbol)
            } else {
                format!("https://finance.yahoo.com/quote/{}", position.symbol)
            };
            crate::editor_view::open_in_browser(&url);
        }
    }

    fn paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, input)) = &mut self.input
            && input.paste(cx)
        {
            cx.notify();
        }
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, input)) = &self.input {
            input.copy(cx);
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        if let Some((_, input)) = &mut self.input {
            match input.key(keystroke) {
                LineKey::Ignored => return,
                LineKey::Submit => self.submit_input(cx),
                LineKey::Cancel => self.input = None,
                LineKey::Changed => {}
            }
            cx.stop_propagation();
            return cx.notify();
        }
        if modifiers.control || modifiers.platform || modifiers.alt {
            return;
        }
        let key = if keystroke.key.chars().count() > 1 {
            keystroke.key.as_str()
        } else {
            keystroke.key_char.as_deref().unwrap_or(keystroke.key.as_str())
        };
        cx.stop_propagation();


        match key {
            "j" | "down" => self.selected = (self.selected + 1).min(self.positions.len().saturating_sub(1)),
            "k" | "up" => self.selected = self.selected.saturating_sub(1),
            "a" => self.input = Some((InputKind::Entry(EntryKind::Buy), LineInput::default())),
            "s" => {
                let symbol = self.positions.get(self.selected).map(|p| format!("{} ", p.symbol)).unwrap_or_default();
                self.input = Some((InputKind::Entry(EntryKind::Sell), LineInput::new(symbol)));
            }
            "d" => {
                let symbol = self.positions.get(self.selected).map(|p| format!("{} ", p.symbol)).unwrap_or_default();
                self.input = Some((InputKind::Entry(EntryKind::Dividend), LineInput::new(symbol)));
            }
            "e" => self.open_file(cx),
            "r" | "f5" => {
                self.reload_file();
                self.fetch_with(true, cx);
            }
            "i" => {
                let newest = dirs::download_dir()
                    .and_then(|folder| nt_invest::statement::newest_statement(&folder))
                    .map(|path| path.display().to_string())
                    .unwrap_or_default();
                self.input = Some((InputKind::Import, LineInput::new(newest)));
            }
            "H" | "h" => self.hide_amounts = !self.hide_amounts,
            "1" => self.range = ChartRange::Week,
            "2" => self.range = ChartRange::Month,
            "3" => self.range = ChartRange::Quarter,
            "4" => self.range = ChartRange::HalfYear,
            "5" => self.range = ChartRange::Year,
            "enter" | "o" => self.open_selected_on_yahoo(),
            "escape" | "q" => cx.emit(InvestEvent::Close),
            _ => {}
        }
        cx.notify();
    }

    // ----- Drawing ----------------------------------------------------------------

    fn render_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let updated = if self.fetching {
            "updating prices…".to_string()
        } else if self.prices.fetched > 0 {
            let when = jiff::Timestamp::from_second(self.prices.fetched)
                .map(|time| time.to_zoned(jiff::tz::TimeZone::system()))
                .ok();
            let today = jiff::Zoned::now().date();
            match when {
                Some(when) if when.date() == today => format!("prices of {}", when.strftime("%H:%M")),
                Some(when) => format!("prices of {}", when.strftime("%Y-%m-%d %H:%M")),
                None => String::new(),
            }
        } else {
            String::new()
        };
        div()
            .flex()
            .items_center()
            .gap_2()
            .flex_shrink_0()
            .h(chrome::TITLE_BAR_HEIGHT)
            .px_2()
            .bg(chrome::bar_background())
            .text_color(chrome::bar_text())
            .child(div().font_weight(FontWeight::BOLD).child("Investments"))
            .child(div().text_color(chrome::hint_text()).child(updated))
            .child(div().flex_1())
            .child(
                button("invest-hide", if self.hide_amounts { "Show amounts (H)" } else { "Hide amounts (H)" })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.hide_amounts = !this.hide_amounts;
                        cx.notify();
                    })),
            )
            .child(button("invest-refresh", "Refresh (r)").on_click(cx.listener(|this, _, _, cx| {
                this.reload_file();
                this.fetch_with(true, cx);
            })))
            .child(button("invest-import", "Import statement (i)").on_click(cx.listener(|this, _, window, cx| {
                window.focus(&this.focus_handle, cx);
                let newest = dirs::download_dir()
                    .and_then(|folder| nt_invest::statement::newest_statement(&folder))
                    .map(|path| path.display().to_string())
                    .unwrap_or_default();
                this.input = Some((InputKind::Import, LineInput::new(newest)));
                cx.notify();
            })))
            .child(button("invest-edit", "Edit file (e)").on_click(cx.listener(|this, _, _, cx| this.open_file(cx))))
            .child(
                button("invest-add", "+ Buy (a)")
                    .bg(chrome::accent())
                    .text_color(chrome::text_on_accent())
                    .on_click(cx.listener(|this, _, window, cx| {
                        window.focus(&this.focus_handle, cx);
                        this.input = Some((InputKind::Entry(EntryKind::Buy), LineInput::default()));
                        cx.notify();
                    })),
            )
            .into_any_element()
    }

    fn render_status(&self) -> AnyElement {
        if let Some((kind, input)) = &self.input {
            let label = match kind {
                InputKind::Entry(EntryKind::Buy) => "Buy (TICKER QUANTITY PRICE [YYYY-MM-DD] [fees N]):",
                InputKind::Entry(EntryKind::Sell) => "Sell (TICKER QUANTITY PRICE [YYYY-MM-DD] [fees N]):",
                InputKind::Entry(EntryKind::Dividend) => "Dividend (TICKER AMOUNT [YYYY-MM-DD]):",
                InputKind::Import => "Trade Republic transactions CSV (or statement PDF):",
            };
            return div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap_2()
                .px_3()
                .py_1()
                .border_b_1()
                .border_color(chrome::divider())
                .child(div().flex_shrink_0().text_color(chrome::view_active()).child(label))
                .child(div().flex_1().min_w_0().overflow_hidden().child(input.render(syntax_theme::text())))
                .child(div().flex_shrink_0().text_color(chrome::hint_text()).child("Enter / Esc · Ctrl+V paste"))
                .into_any_element();
        }
        let (text, color) = if let Some(error) = &self.load_error {
            (format!("portfolio.toml: {error}  (e to fix it)"), chrome::error_text())
        } else if let Some((text, is_error)) = &self.message {
            (text.clone(), if *is_error { chrome::error_text() } else { syntax_theme::added() })
        } else {
            (
                "a buy · s sell · d dividend · i import statement · e edit file · r refresh · H amounts · 1-5 chart range · Enter Yahoo page · q leave"
                    .to_string(),
                chrome::hint_text(),
            )
        };
        div()
            .flex_shrink_0()
            .px_3()
            .py_1()
            .border_b_1()
            .border_color(chrome::divider())
            .text_color(color)
            .child(text)
            .into_any_element()
    }

    fn render_totals(&self) -> AnyElement {
        let summary = &self.summary;
        let tile = |label: &'static str, value: String, detail: Option<(String, Rgba)>| {
            div()
                .flex()
                .flex_col()
                .gap_1()
                .min_w(px(150.0))
                .child(div().text_color(chrome::hint_text()).child(label))
                .child(div().text_lg().font_weight(FontWeight::BOLD).text_color(syntax_theme::text()).child(value))
                .when_some(detail, |tile, (text, color)| tile.child(div().text_color(color).child(text)))
        };
        let day = summary.day_change();
        let gain = summary.gain_fraction();
        div()
            .flex()
            .flex_wrap()
            .gap_6()
            .px_4()
            .py_3()
            .child(tile(
                "Value",
                self.money(summary.value),
                (summary.missing_prices > 0)
                    .then(|| (format!("{} without a price yet", summary.missing_prices), chrome::error_text())),
            ))
            .child(tile(
                "Today",
                day.map_or("–".into(), format_percent),
                Some((self.signed_money(summary.day_change_value), gain_color(summary.day_change_value))),
            ))
            .child(
                tile(
                    "Gain on holdings",
                    gain.map_or("–".into(), format_percent),
                    Some((self.signed_money(summary.gain), gain_color(summary.gain))),
                )
                .when(summary.unknown_costs > 0, |tile| {
                    tile.child(div().text_color(chrome::hint_text()).child(format!(
                        "{} without average_price",
                        summary.unknown_costs
                    )))
                }),
            )
            .child(tile(
                "Realised (sells, dividends, interest)",
                self.signed_money(summary.realized),
                None,
            ))
            .child(tile("Invested", self.money(summary.cost), None))
            .when(summary.cash != 0.0, |row| row.child(tile("Cash", self.money(summary.cash), None)))
            .when(summary.accounts.iter().any(|(name, _)| !name.is_empty()), |row| {
                let lines = summary.accounts.iter().map(|(name, value)| {
                    let name = if name.is_empty() { "Other" } else { name.as_str() };
                    let share = if summary.value > 0.0 { value / summary.value * 100.0 } else { 0.0 };
                    div().child(format!("{name}: {} · {share:.1}%", self.money(*value)))
                });
                row.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .min_w(px(150.0))
                        .child(div().text_color(chrome::hint_text()).child("By account"))
                        .children(lines),
                )
            })
            .into_any_element()
    }

    fn render_chart(&self, cx: &mut Context<Self>) -> AnyElement {
        let from = jiff::Timestamp::now().as_second() - self.range.days() * 86_400;
        let points: Vec<(i64, f64)> = self.history.iter().copied().filter(|(at, _)| *at >= from).collect();
        let change = match (points.first(), points.last()) {
            (Some((_, first)), Some((_, last))) if *first > 0.0 => Some(last / first - 1.0),
            _ => None,
        };
        let color = gain_color(change.unwrap_or(0.0));
        let (low, high) = points
            .iter()
            .fold((f64::MAX, f64::MIN), |(low, high), (_, value)| (low.min(*value), high.max(*value)));
        // Framed buttons side by side; the chosen one filled with the
        // accent colour (visible in every theme, dark ones included).
        let tabs = ChartRange::ALL.into_iter().enumerate().map(|(index, range)| {
            let active = range == self.range;
            div()
                .id(SharedString::from(format!("invest-range-{}", range.label())))
                .px_2()
                .border_1()
                .border_color(if active { chrome::accent() } else { chrome::divider() })
                .when(index > 0, |tab| tab.border_l_0())
                .when(index == 0, |tab| tab.rounded_l_sm())
                .when(index == ChartRange::ALL.len() - 1, |tab| tab.rounded_r_sm())
                .cursor_pointer()
                .map(|tab| {
                    if active {
                        tab.bg(chrome::accent()).text_color(chrome::text_on_accent()).font_weight(FontWeight::BOLD)
                    } else {
                        tab.bg(chrome::bar_background())
                            .text_color(chrome::bar_text())
                            .hover(|tab| tab.bg(chrome::divider()))
                    }
                })
                .child(range.label())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.range = range;
                    cx.notify();
                }))
        });
        div()
            .flex()
            .flex_col()
            .gap_1()
            .px_4()
            .py_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().text_color(chrome::hint_text()).child("Holdings' value"))
                    .child(div().flex().children(tabs))
                    .child(div().text_color(chrome::hint_text()).child("(keys 1–5)"))
                    .when_some(change, |row, change| {
                        row.child(div().text_color(color).child(format!("{} in {}", format_percent(change), self.range.label())))
                    })
                    .when(!points.is_empty() && !self.hide_amounts, |row| {
                        row.child(
                            div()
                                .text_color(chrome::hint_text())
                                .child(format!("low {} · high {}", self.money(low), self.money(high))),
                        )
                    }),
            )
            .child(
                div()
                    .h(px(130.0))
                    .w_full()
                    .border_1()
                    .border_color(chrome::divider())
                    .rounded_sm()
                    .when(points.len() < 2, |chart| {
                        chart.flex().items_center().justify_center().text_color(chrome::hint_text()).child(
                            if self.portfolio.buy.is_empty() { "Add a buy to see the chart" } else { "No price history yet" },
                        )
                    })
                    .when(points.len() >= 2, |chart| {
                        chart.child(line_chart(points.iter().map(|(_, value)| *value).collect(), color, 2.0))
                    }),
            )
            .into_any_element()
    }

    /// The split of the portfolio: a bar, and the legend.
    fn render_allocation(&self) -> AnyElement {
        let mut parts: Vec<(String, f64)> = self
            .positions
            .iter()
            .filter(|position| position.quantity > 0.0)
            .map(|position| (position.symbol.clone(), position.weight))
            .collect();
        if self.summary.cash > 0.0 && self.summary.value > 0.0 {
            parts.push(("Cash".into(), self.summary.cash / self.summary.value));
        }
        if parts.is_empty() {
            return div().into_any_element();
        }
        let bar = parts.iter().enumerate().map(|(index, (_, weight))| {
            div().h_full().w(relative(*weight as f32)).bg(palette(index))
        });
        let legend = parts.iter().enumerate().map(|(index, (name, weight))| {
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(div().size(px(9.0)).rounded_sm().bg(palette(index)))
                .child(format!("{name} {:.1}%", weight * 100.0))
        });
        div()
            .flex()
            .flex_col()
            .gap_1()
            .px_4()
            .py_2()
            .child(div().flex().h(px(10.0)).w_full().rounded_sm().overflow_hidden().children(bar))
            .child(div().flex().flex_wrap().gap_3().text_color(chrome::bar_text()).children(legend))
            .into_any_element()
    }

    fn render_table(&self, cx: &mut Context<Self>) -> AnyElement {
        // (title, width) of each column after the name.
        const COLUMNS: [(&str, f32); 9] = [
            ("Quantity", 80.0),
            ("Avg cost", 85.0),
            ("Price", 85.0),
            ("Day", 70.0),
            ("Value", 110.0),
            ("Gain", 110.0),
            ("Gain %", 75.0),
            ("Weight", 65.0),
            ("30 days", 110.0),
        ];
        let cell = |width: f32| div().w(px(width)).flex_shrink_0().flex().justify_end().overflow_hidden();
        let header = div()
            .flex()
            .gap_2()
            .px_4()
            .py_1()
            .border_b_1()
            .border_color(chrome::divider())
            .text_color(chrome::hint_text())
            .child(div().flex_1().min_w(px(160.0)).child("ETF"))
            .children(COLUMNS.iter().map(|(title, width)| cell(*width).child(*title)));
        let now = jiff::Timestamp::now().as_second();
        let rows = self.positions.iter().enumerate().map(|(index, position)| {
            let selected = index == self.selected;
            let sold_out = position.quantity <= 0.0;
            let day_color = gain_color(position.day_change.unwrap_or(0.0));
            let gain_fraction = position.gain_fraction();
            let price = |value: f64| format!("{}{}", currency_symbol(&position.currency), format_amount(value));
            let recent: Vec<f64> = self
                .prices
                .quotes
                .get(&position.symbol)
                .map(|quote| {
                    quote.history.iter().filter(|(at, _)| *at >= now - 31 * 86_400).map(|(_, close)| *close).collect()
                })
                .unwrap_or_default();
            let trend = match (recent.first(), recent.last()) {
                (Some(first), Some(last)) => gain_color(last - first),
                _ => chrome::hint_text(),
            };
            div()
                .id(("invest-row", index))
                .flex()
                .items_center()
                .gap_2()
                .px_4()
                .h(px(34.0))
                .border_b_1()
                .border_color(chrome::divider())
                .when(selected, |row| row.bg(syntax_theme::current_line()))
                .when(sold_out, |row| row.opacity(0.55))
                .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    this.selected = index;
                    if event.click_count() == 2 {
                        this.open_selected_on_yahoo();
                    }
                    cx.notify();
                }))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(160.0))
                        .overflow_hidden()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .flex()
                                .gap_2()
                                .child(div().font_weight(FontWeight::BOLD).text_color(syntax_theme::text()).child(position.symbol.clone()))
                                .when_some(position.alert.clone(), |line, alert| {
                                    line.child(
                                        div()
                                            .px_1()
                                            .rounded_sm()
                                            .bg(syntax_theme::modified())
                                            .text_color(chrome::text_on_accent())
                                            .child(format!("⚠ {alert}")),
                                    )
                                })
                                .when(sold_out, |line| line.child(div().text_color(chrome::hint_text()).child("sold"))),
                        )
                        .child(div().text_xs().truncate().text_color(chrome::hint_text()).child({
                            let mut details = position.name.clone();
                            if let Some(account) = &position.account {
                                details.push_str(&format!(" · {account}"));
                            }
                            if let nt_invest::positions::PriceSource::Given(date) = &position.price_source {
                                details.push_str(&match date {
                                    Some(date) => format!(" · price of {date} (no live price)"),
                                    None => " · given price (no live price)".to_string(),
                                });
                            } else if let Some(quote) = self.prices.quotes.get(&position.symbol) {
                                // Where and when the price is from.
                                details.push_str(&format!(" · {} {}", quote.exchange, price_time(quote.time)));
                                if let Some(session) = quote.session {
                                    details.push_str(&format!(" {}", session.label()));
                                }
                            }
                            details
                        })),
                )
                .child(cell(80.0).child(self.quantity(position.quantity)))
                .child(cell(85.0).child(if sold_out || !position.cost_known { "–".into() } else { self.base_price(position.average_cost) }))
                .child(cell(85.0).child(position.price.map_or("–".into(), price)))
                .child(cell(70.0).text_color(day_color).child(position.day_change.map_or("–".into(), format_percent)))
                .child(cell(110.0).child(position.value.map_or("–".into(), |value| self.money(value))))
                .child(
                    cell(110.0)
                        .text_color(gain_color(position.gain.unwrap_or(0.0)))
                        .child(position.gain.map_or("–".into(), |gain| self.signed_money(gain))),
                )
                .child(
                    cell(75.0)
                        .text_color(gain_color(gain_fraction.unwrap_or(0.0)))
                        .child(gain_fraction.map_or("–".into(), format_percent)),
                )
                .child(cell(65.0).child(format!("{:.1}%", position.weight * 100.0)))
                .child(
                    div()
                        .w(px(110.0))
                        .h(px(24.0))
                        .flex_shrink_0()
                        .when(recent.len() >= 2, |cell| cell.child(line_chart(recent.clone(), trend, 1.5))),
                )
        });
        let cash_rows = self.portfolio.cash.iter().map(|cash| {
            div()
                .flex()
                .items_center()
                .gap_2()
                .px_4()
                .h(px(28.0))
                .border_b_1()
                .border_color(chrome::divider())
                .child(div().flex_1().min_w(px(160.0)).text_color(syntax_theme::text()).child(format!("Cash · {}", cash.name)))
                .child(div().w(px(110.0)).flex().justify_end().child(self.money(cash.amount)))
        });
        div()
            .flex()
            .flex_col()
            .py_2()
            .child(header)
            .children(rows)
            .children(cash_rows)
            .into_any_element()
    }

    fn render_empty(&self) -> AnyElement {
        let path = self.path.as_ref().map_or(String::new(), |path| path.display().to_string());
        div()
            .p_4()
            .flex()
            .flex_col()
            .gap_2()
            .text_color(chrome::hint_text())
            .child(div().text_color(syntax_theme::text()).child("No investments yet."))
            .child("Press a to add a buy: TICKER QUANTITY PRICE [DATE] [fees N], e.g. VWCE.DE 12 118.40 2025-03-10 fees 2.95")
            .child("Tickers as on Yahoo Finance: .DE for Xetra (VWCE.DE), .MI for Milan (SWDA.MI).")
            .child("Trade Republic: press i to import the transactions CSV (or a net worth statement PDF).")
            .child(format!("Or press e to edit {path} (it stays on this computer; only tickers and ISINs are sent, to get prices)."))
            .into_any_element()
    }
}

impl Render for InvestView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let empty = self.portfolio.symbols().is_empty() && self.portfolio.holding.is_empty() && self.portfolio.cash.is_empty();
        div()
            .key_context(crate::line_input::key_context(self.input.is_some().then_some("InvestInput"), "InvestList"))
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::copy))
            .flex()
            .flex_col()
            .size_full()
            .bg(chrome::window_background())
            .text_sm()
            .child(self.render_header(cx))
            .child(self.render_status())
            .child(
                div()
                    .id("invest-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .when(empty, |body| body.child(self.render_empty()))
                    .when(!empty, |body| {
                        body.child(self.render_totals())
                            .child(self.render_chart(cx))
                            .child(self.render_allocation())
                            .child(self.render_table(cx))
                    }),
            )
    }
}

/// "15:31" today, else "Dec 15 22:00", local time.
fn price_time(time: i64) -> String {
    let Ok(when) = jiff::Timestamp::from_second(time).map(|time| time.to_zoned(jiff::tz::TimeZone::system())) else {
        return String::new();
    };
    if when.date() == jiff::Zoned::now().date() {
        when.strftime("%H:%M").to_string()
    } else {
        when.strftime("%b %d %H:%M").to_string()
    }
}

/// Green up, red down.
fn gain_color(change: f64) -> Rgba {
    if change > 0.0 {
        syntax_theme::added()
    } else if change < 0.0 {
        syntax_theme::removed()
    } else {
        chrome::hint_text()
    }
}

/// The allocation's colours, from the theme.
fn palette(index: usize) -> Rgba {
    use nt_syntax::HighlightKind as Kind;
    let kinds = [Kind::Function, Kind::String, Kind::Keyword, Kind::Type, Kind::Number, Kind::Macro, Kind::Property];
    syntax_theme::color(kinds[index % kinds.len()])
}

/// A line through `values`, filling its parent.
fn line_chart(values: Vec<f64>, color: Rgba, width: f32) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds: Bounds<Pixels>, _, window: &mut Window, _: &mut App| {
            let (low, high) = values.iter().fold((f64::MAX, f64::MIN), |(low, high), v| (low.min(*v), high.max(*v)));
            let span = if high > low { high - low } else { 1.0 };
            let pad = 3.0;
            let w = f32::from(bounds.size.width) - pad * 2.0;
            let h = f32::from(bounds.size.height) - pad * 2.0;
            let last = (values.len() - 1).max(1) as f32;
            let at = |index: usize, value: f64| {
                let x = pad + w * index as f32 / last;
                let y = pad + h * (1.0 - ((value - low) / span) as f32);
                bounds.origin + point(px(x), px(y))
            };
            let mut builder = PathBuilder::stroke(px(width));
            for (index, value) in values.iter().enumerate() {
                if index == 0 {
                    builder.move_to(at(index, *value));
                } else {
                    builder.line_to(at(index, *value));
                }
            }
            if let Ok(path) = builder.build() {
                window.paint_path(path, color);
            }
        },
    )
    .size_full()
}

fn button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id.into())
        .flex_shrink_0()
        .px_2()
        .rounded_sm()
        .border_1()
        .border_color(chrome::divider())
        .bg(chrome::bar_background())
        .text_color(chrome::bar_text())
        .cursor_pointer()
        .child(label.into())
}
