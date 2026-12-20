//! The bar's internet route, next to the system monitor: the network in
//! use (yellow when it has no internet). A click asks the workspace for
//! the menu to pick another one. The work is in `netroute.rs`, always on a
//! background thread; this is its own view, as the system monitor is, so
//! refreshing it doesn't redraw the panes.

use std::time::Duration;

use gpui::{
    Context, EventEmitter, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Point, Render,
    StatefulInteractiveElement as _, Styled as _, Task, Window, div, px,
};

use crate::netroute::{Internet, Routes};
use crate::toast::Toast;
use crate::{chrome, syntax_theme};

const INTERVAL: Duration = Duration::from_secs(5);

pub enum RouteEvent {
    /// Show the menu of networks here.
    OpenMenu(Point<Pixels>),
    Notify(Toast),
}

pub struct RouteView {
    /// `None` without NetworkManager: nothing is shown.
    routes: Option<Routes>,
    /// A switch under way.
    switching: Option<Task<()>>,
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
        Self { routes: None, switching: None, _poll: poll }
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

    /// Uses the network on `device`, or (`None`) lets the system decide;
    /// says how it went.
    pub fn switch(&mut self, device: Option<String>, cx: &mut Context<Self>) {
        if self.switching.is_some() {
            return;
        }
        let work = cx.background_executor().spawn(async move {
            // The networks now, not those of when the menu was opened.
            let result = match Routes::read() {
                Some(routes) => match &device {
                    Some(device) => routes.choose(device),
                    None => routes.automatic(),
                },
                None => Err(anyhow::anyhow!("NetworkManager isn't available")),
            };
            (result, device, Routes::read())
        });
        self.switching = Some(cx.spawn(async move |this, cx| {
            let (result, device, routes) = work.await;
            let _ = this.update(cx, |view, cx| {
                view.switching = None;
                view.apply(routes, cx);
                let toast = match result {
                    Ok(()) if device.is_some() => Toast::done(format!("Internet through {}", view.label())),
                    Ok(()) => Toast::done(format!("Internet route: automatic ({})", view.label())),
                    Err(error) => Toast::failed(format!("Internet route: {error:#}")),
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
        let text = if self.switching.is_some() { "switching…".to_string() } else { self.label() };
        div()
            .id("internet-route")
            .flex()
            .items_center()
            .h_full()
            .px_3()
            .flex_shrink_0()
            .max_w(px(220.0))
            .border_r_1()
            .border_color(chrome::divider())
            .cursor_pointer()
            .text_color(color)
            .hover(|item| item.bg(chrome::divider()))
            .child(div().min_w_0().truncate().child(format!("⇄ {text}")))
            .on_click(cx.listener(|_, event: &gpui::ClickEvent, _, cx| {
                cx.emit(RouteEvent::OpenMenu(event.position()));
            }))
            .into_any_element()
    }
}
