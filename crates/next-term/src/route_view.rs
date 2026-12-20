//! The bar's internet route, next to the system monitor: an icon for the
//! network in use (yellow when it has no internet), named in its tooltip. A click asks the workspace for
//! the menu to pick another one, or to turn a network card off or on. The
//! work is in `netroute.rs`, always on a
//! background thread; this is its own view, as the system monitor is, so
//! refreshing it doesn't redraw the panes.

use std::time::Duration;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AppContext as _, Context, EventEmitter, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Point, Render,
    StatefulInteractiveElement as _, Styled as _, Task, Window, div,
};

use crate::actions::TurnNetworkCard;
use crate::icons::Icon;
use crate::netroute::{self, Internet, Routes};
use crate::toast::Toast;
use crate::workspace::TabTooltip;
use crate::{chrome, syntax_theme};

const INTERVAL: Duration = Duration::from_secs(5);

/// What to change.
#[derive(Debug, Clone)]
pub enum Change {
    /// Use the network on this device for the internet.
    Use(String),
    /// Let the system decide which network.
    Automatic,
    /// Turn this card (its device, its name for people) off or on.
    Card { device: String, label: String, on: bool },
}

pub enum RouteEvent {
    /// Show the menu of networks here.
    OpenMenu(Point<Pixels>),
    /// Turn a network card off or on (a switch in the system panel).
    TurnCard(TurnNetworkCard),
    Notify(Toast),
}

pub struct RouteView {
    /// `None` without NetworkManager: nothing is shown.
    routes: Option<Routes>,
    /// A switch under way.
    switching: Option<Task<()>>,
    /// The card being turned off or on.
    turning: Option<String>,
    _poll: Task<()>,
}

impl EventEmitter<RouteEvent> for RouteView {}

impl RouteView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let poll = cx.spawn(async move |this, cx| {
            loop {
                let routes = cx.background_executor().spawn(async { Routes::read() }).await;
                if this.update(cx, |view, cx| view.apply(routes, cx)).is_err() {
                    break; // The view is gone.
                }
                cx.background_executor().timer(INTERVAL).await;
            }
        });
        Self { routes: None, switching: None, turning: None, _poll: poll }
    }

    fn apply(&mut self, routes: Option<Routes>, cx: &mut Context<Self>) {
        if self.routes != routes {
            self.routes = routes;
            cx.notify();
        }
    }

    pub fn routes(&self) -> Option<&Routes> {
        self.routes.as_ref()
    }

    /// Whether a change is under way: another has to wait.
    pub fn is_switching(&self) -> bool {
        self.switching.is_some()
    }

    /// The device of the card being turned off or on.
    pub fn turning(&self) -> Option<&str> {
        self.turning.as_deref()
    }

    /// Makes `change` in the background, and says how it went.
    pub fn change(&mut self, change: Change, cx: &mut Context<Self>) {
        if self.switching.is_some() {
            return;
        }
        self.turning = match &change {
            Change::Card { device, .. } => Some(device.clone()),
            _ => None,
        };
        let work = cx.background_executor().spawn(async move {
            // The networks now, not those of when the menu was opened.
            let result = match (Routes::read(), &change) {
                (None, _) => Err(anyhow::anyhow!("NetworkManager isn't available")),
                (Some(routes), Change::Use(device)) => routes.choose(device),
                (Some(routes), Change::Automatic) => routes.automatic(),
                (Some(_), Change::Card { device, on: true, .. }) => netroute::turn_on(device),
                (Some(_), Change::Card { device, on: false, .. }) => netroute::turn_off(device),
            };
            (result, change, Routes::read())
        });
        self.switching = Some(cx.spawn(async move |this, cx| {
            let (result, change, routes) = work.await;
            let _ = this.update(cx, |view, cx| {
                view.switching = None;
                view.turning = None;
                view.apply(routes, cx);
                let now = view.label();
                let toast = match (result, change) {
                    (Ok(()), Change::Use(_)) => Toast::done(format!("Internet through {now}")),
                    (Ok(()), Change::Automatic) => Toast::done(format!("Internet route: automatic ({now})")),
                    (Ok(()), Change::Card { label, on, .. }) => {
                        Toast::done(format!("Turned {} {label} (internet: {now})", if on { "on" } else { "off" }))
                    }
                    (Err(error), Change::Card { label, on, .. }) => {
                        Toast::failed(format!("Couldn't turn {} {label}: {error:#}", if on { "on" } else { "off" }))
                    }
                    (Err(error), _) => Toast::failed(format!("Internet route: {error:#}")),
                };
                cx.emit(RouteEvent::Notify(toast));
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// The network in use, by name.
    fn label(&self) -> String {
        let Some(routes) = &self.routes else { return String::new() };
        match (routes.current_network(), &routes.current) {
            (Some(network), _) => network.label(),
            (None, Some(device)) => device.clone(),
            (None, None) => "no internet route".into(),
        }
    }
}

impl Render for RouteView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(routes) = &self.routes else { return div().into_any_element() };
        let color = match (routes.current_network().map(|network| network.internet), &routes.current) {
            (Some(Internet::Limited | Internet::Portal), _) => syntax_theme::modified(),
            (None, None) => syntax_theme::removed(),
            _ => chrome::hint_text(),
        };
        // Its icon says what kind of network; the tooltip, which.
        let wireless = routes.current_network().is_some_and(|network| network.kind == "Wi-Fi");
        let icon = if wireless { Icon::Wifi } else { Icon::Network };
        let tooltip = if self.switching.is_some() {
            "Internet: switching…".to_string()
        } else {
            match routes.current_network() {
                Some(network) => format!("Internet: {} ({})", self.label(), network.internet.label()),
                None => format!("Internet: {}", self.label()),
            }
        };
        div()
            .id("internet-route")
            .flex()
            .items_center()
            .h_full()
            .px_2()
            .flex_shrink_0()
            .cursor_pointer()
            .when(self.switching.is_some(), |item| item.opacity(0.5))
            .hover(|item| item.bg(chrome::divider()))
            .child(icon.draw(color))
            .tooltip(move |_, cx| cx.new(|_| TabTooltip(tooltip.clone())).into())
            .on_click(cx.listener(|_, event: &gpui::ClickEvent, _, cx| {
                cx.emit(RouteEvent::OpenMenu(event.position()));
            }))
            .into_any_element()
    }
}
