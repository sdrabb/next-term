//! The system monitor at the right of the bar: CPU and memory use, always
//! shown (network traffic and the address are in the tooltip); a click opens a panel with the details and the network's setup, where
//! network cards can be switched off and on (`route_view.rs` does it).
//!
//! It's its own view, so refreshing it every couple of seconds redraws
//! only the summary, not the terminals and editors. The figures come from
//! `sysmon.rs`, sampled on a background thread.

use std::sync::{Arc, Mutex};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    Anchor, AnyElement, AppContext as _, ClipboardItem, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, Rgba, SharedString, StatefulInteractiveElement as _, Styled as _, Task, Window,
    anchored, deferred, div, point, px,
};

use crate::actions::TurnNetworkCard;
use crate::chrome;
use crate::netroute::Card;
use crate::route_view::{RouteEvent, RouteView};
use crate::syntax_theme;
use crate::workspace::TabTooltip;
use crate::sysmon::{self, Sampler, Snapshot};

/// CPU or memory use above this share is shown in the warning colour.
const BUSY: f32 = 85.0;

pub struct SystemMonitor {
    snapshot: Option<Snapshot>,
    /// Whether the details panel is open.
    open: bool,
    /// When a click outside last closed the panel: a click on the summary
    /// right then is the same click, and mustn't open it again.
    closed_at: Option<std::time::Instant>,
    /// Knows the network cards, and turns them off and on.
    route: Entity<RouteView>,
    /// The card whose switch was clicked while the internet goes through
    /// it: turning it off waits for a yes.
    confirming: Option<String>,
    _poll: Task<()>,
}

impl SystemMonitor {
    pub fn new(route: Entity<RouteView>, cx: &mut Context<Self>) -> Self {
        // A card went off or on: the switches follow.
        cx.observe(&route, |_, _, cx| cx.notify()).detach();
        Self {
            snapshot: None,
            open: false,
            closed_at: None,
            route,
            confirming: None,
            _poll: Self::poll(cx),
        }
    }

    /// Samples the system every [`sysmon::INTERVAL`], for as long as the
    /// view exists.
    fn poll(cx: &mut Context<Self>) -> Task<()> {
        let sampler: Arc<Mutex<Option<Sampler>>> = Arc::new(Mutex::new(None));
        cx.spawn(async move |this, cx| {
            // The first reading only sets the baseline for rates.
            let first = sampler.clone();
            cx.background_executor()
                .spawn(async move {
                    first.lock().unwrap().get_or_insert_with(Sampler::new);
                })
                .await;
            let mut delay = std::time::Duration::from_secs(1);
            loop {
                cx.background_executor().timer(delay).await;
                delay = sysmon::INTERVAL;
                let sampler = sampler.clone();
                let snapshot = cx
                    .background_executor()
                    .spawn(async move {
                        sampler
                            .lock()
                            .unwrap()
                            .get_or_insert_with(Sampler::new)
                            .sample()
                    })
                    .await;
                let updated = this.update(cx, |monitor, cx| {
                    monitor.snapshot = Some(snapshot);
                    cx.notify();
                });
                if updated.is_err() {
                    break; // The view is gone.
                }
            }
        })
    }

    /// Asks for a card to be turned off or on. `sure`: the question about
    /// the internet was answered (if not, the workspace may still ask).
    fn turn_card(&mut self, device: String, on: bool, sure: bool, cx: &mut Context<Self>) {
        self.confirming = None;
        self.route.update(cx, |_, cx| {
            cx.emit(RouteEvent::TurnCard(TurnNetworkCard { device, on, sure }));
        });
        cx.notify();
    }

    /// A card's switch; or, while it waits for a yes, the question.
    fn render_switch(&self, card: &Card, cx: &mut Context<Self>) -> AnyElement {
        let route = self.route.read(cx);
        if route.turning() == Some(card.device.as_str()) {
            return div()
                .flex_shrink_0()
                .text_color(chrome::hint_text())
                .child(if card.on { "turning off…" } else { "turning on…" })
                .into_any_element();
        }
        let busy = route.is_switching();
        let has_internet = route.routes().and_then(|routes| routes.current.as_ref()) == Some(&card.device);
        let device = card.device.clone();

        if card.on && self.confirming.as_ref() == Some(&device) {
            let button = |id: &str, text: &str| {
                div()
                    .id(SharedString::from(format!("{id}-{}", card.device)))
                    .px_2()
                    .rounded_sm()
                    .border_1()
                    .border_color(chrome::divider())
                    .cursor_pointer()
                    .hover(|d| d.bg(chrome::divider()))
                    .child(text.to_string())
            };
            return div()
                .flex()
                .flex_col()
                .items_end()
                .gap_1()
                .flex_shrink_0()
                .child(div().text_color(syntax_theme::modified()).child("Your internet uses it"))
                .child(
                    div()
                        .flex()
                        .gap_1()
                        .child(button("keep", "Cancel").on_click(cx.listener(|monitor, _, _, cx| {
                            monitor.confirming = None;
                            cx.notify();
                        })))
                        .child(
                            button("off", "Turn off")
                                .text_color(syntax_theme::removed())
                                .on_click(cx.listener(move |monitor, _, _, cx| {
                                    monitor.turn_card(device.clone(), false, true, cx);
                                })),
                        ),
                )
                .into_any_element();
        }

        let on = card.on;
        div()
            .id(SharedString::from(format!("switch-{device}")))
            .flex()
            .flex_shrink_0()
            .items_center()
            .w(px(30.0))
            .h(px(16.0))
            .p(px(2.0))
            .rounded_full()
            .bg(if on { chrome::accent() } else { chrome::divider() })
            .when(on, |d| d.justify_end())
            .child(
                div()
                    .size(px(12.0))
                    .rounded_full()
                    .bg(if on { chrome::text_on_accent() } else { chrome::hint_text() }),
            )
            // One change at a time.
            .when(busy, |d| d.opacity(0.4))
            .when(!busy, |d| {
                d.cursor_pointer().on_click(cx.listener(move |monitor, _, _, cx| {
                    if on && has_internet {
                        monitor.confirming = Some(device.clone());
                        cx.notify();
                    } else {
                        monitor.turn_card(device.clone(), !on, false, cx);
                    }
                }))
            })
            .into_any_element()
    }

    /// The details panel, above the status bar at the right edge of the window.
    fn render_panel(&self, snapshot: &Snapshot, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let label = |text: &str| {
            div()
                .w(px(70.0))
                .flex_shrink_0()
                .text_color(chrome::hint_text())
                .child(text.to_string())
        };
        let row = |name: &str, value: String| {
            div().flex().gap_2().child(label(name)).child(div().child(value))
        };
        let memory = format!(
            "RAM {} / {} · swap {} / {}",
            sysmon::bytes(snapshot.memory_used as f64),
            sysmon::bytes(snapshot.memory_total as f64),
            sysmon::bytes(snapshot.swap_used as f64),
            sysmon::bytes(snapshot.swap_total as f64),
        );
        let [one, five, fifteen] = snapshot.load;

        let mut panel = div()
            .id("system-panel")
            .flex()
            .flex_col()
            .gap_1()
            .p_3()
            .min_w(px(380.0))
            .max_w(px(640.0))
            .bg(chrome::bar_background())
            .text_color(chrome::bar_text())
            .text_xs()
            .border_1()
            .border_color(chrome::divider())
            .rounded_md()
            .shadow_lg()
            // A click elsewhere closes it.
            .on_mouse_down_out(cx.listener(|monitor, _, _, cx| {
                monitor.open = false;
                monitor.confirming = None;
                monitor.closed_at = Some(std::time::Instant::now());
                cx.notify();
            }))
            .child(row(
                "Host",
                format!(
                    "{} · up {}",
                    snapshot.host_name,
                    sysmon::duration(snapshot.uptime_seconds)
                ),
            ))
            .child(row(
                "CPU",
                format!(
                    "{:.0}% of {} cores · load {one:.2} {five:.2} {fifteen:.2}",
                    snapshot.cpu, snapshot.cores
                ),
            ))
            .child(row("Memory", memory))
            .child(row(
                "Traffic",
                format!(
                    "↓ {}/s  ↑ {}/s",
                    sysmon::bytes(snapshot.rx_rate),
                    sysmon::bytes(snapshot.tx_rate)
                ),
            ))
            .child(row(
                "Gateway",
                snapshot.gateway.as_ref().map_or("none".to_string(), |(address, interface)| {
                    if interface.is_empty() {
                        address.clone()
                    } else {
                        format!("{address} via {interface}")
                    }
                }),
            ))
            .child(row(
                "DNS",
                if snapshot.dns.is_empty() {
                    "unknown".to_string()
                } else {
                    snapshot.dns.join(", ")
                },
            ));

        let block = || div().flex().gap_2().pt_1().mt_1().border_t_1().border_color(chrome::divider());
        let cards = self.route.read(cx).routes().map(|routes| routes.cards.clone()).unwrap_or_default();

        // One block per interface; clicking an address copies it.
        for interface in &snapshot.interfaces {
            let mut addresses = div().flex().flex_col();
            for address in &interface.addresses {
                let copied = address.split('/').next().unwrap_or(address).to_string();
                addresses = addresses.child(
                    div()
                        .id(SharedString::from(format!("{}-{address}", interface.name)))
                        .cursor_pointer()
                        .hover(|d| d.text_color(chrome::view_active()))
                        .child(address.clone())
                        .on_click(move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()));
                        }),
                );
            }
            let details = format!(
                "MAC {} · ↓ {}/s ↑ {}/s · total ↓ {} ↑ {}",
                interface.mac,
                sysmon::bytes(interface.rx_rate),
                sysmon::bytes(interface.tx_rate),
                sysmon::bytes(interface.rx_total as f64),
                sysmon::bytes(interface.tx_total as f64),
            );
            panel = panel.child(
                block()
                    .child(label(&interface.name).text_color(chrome::view_active()))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(addresses)
                            .child(div().text_color(chrome::hint_text()).child(details)),
                    )
                    .children(
                        cards
                            .iter()
                            .find(|card| card.device == interface.name)
                            .map(|card| self.render_switch(card, cx)),
                    ),
            );
        }
        // Cards without an address (those turned off) aren't among the
        // interfaces, but are the ones to turn on.
        for card in &cards {
            if snapshot.interfaces.iter().any(|interface| interface.name == card.device) {
                continue;
            }
            let state = if card.on { "no address yet" } else { "off" };
            panel = panel.child(
                block()
                    .child(label(&card.device))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_color(chrome::hint_text())
                            .child(format!("{} · {state}", card.kind)),
                    )
                    .child(self.render_switch(card, cx)),
            );
        }
        panel = panel.child(
            div()
                .pt_1()
                .text_color(chrome::hint_text())
                .child("Click an address to copy it."),
        );

        let size = window.viewport_size();
        let corner = point(size.width - px(8.0), size.height - chrome::STATUS_BAR_HEIGHT - px(4.0));
        deferred(
            anchored()
                .anchor(Anchor::BottomRight)
                .position(corner)
                .snap_to_window()
                .child(panel),
        )
        .with_priority(1)
    }
}

impl Render for SystemMonitor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let item = div()
            .id("system-monitor")
            .flex()
            .items_center()
            .h_full()
            .px_3()
            .gap_3()
            .flex_shrink_0()
            .cursor_pointer()
            .text_color(chrome::hint_text())
            .hover(|d| d.bg(chrome::divider()))
            .when(self.open, |d| d.bg(chrome::divider()))
            .on_click(cx.listener(|monitor, _, _, cx| {
                let just_closed = monitor
                    .closed_at
                    .take()
                    .is_some_and(|at| at.elapsed() < std::time::Duration::from_millis(500));
                monitor.open = !monitor.open && !just_closed;
                monitor.confirming = None;
                cx.notify();
            }));
        let Some(snapshot) = &self.snapshot else {
            return item.child("CPU …");
        };

        let memory_share =
            snapshot.memory_used as f32 * 100.0 / snapshot.memory_total.max(1) as f32;
        let level = |share: f32| -> Rgba {
            if share >= BUSY {
                syntax_theme::removed()
            } else {
                chrome::hint_text()
            }
        };
        let mut item = item
            .child(
                div()
                    .text_color(level(snapshot.cpu))
                    .child(format!("CPU {:>2.0}%", snapshot.cpu)),
            )
            .child(
                div()
                    .text_color(level(memory_share))
                    .child(format!("RAM {memory_share:>2.0}%")),
            );
        let address = match snapshot.primary() {
            Some(interface) => format!("{} {}", interface.name, interface.ipv4().unwrap_or("no IPv4")),
            None => "offline".to_string(),
        };
        if snapshot.primary().is_none() {
            item = item.child(div().text_color(syntax_theme::removed()).child("offline"));
        }
        // The rest, without opening the panel.
        if !self.open {
            let tooltip = format!(
                "RAM {}/{} · ↓{} ↑{} · {address}",
                sysmon::bytes(snapshot.memory_used as f64),
                sysmon::bytes(snapshot.memory_total as f64),
                sysmon::bytes(snapshot.rx_rate),
                sysmon::bytes(snapshot.tx_rate)
            );
            item = item.tooltip(move |_, cx| cx.new(|_| TabTooltip(tooltip.clone())).into());
        }
        if self.open {
            let panel = self.render_panel(snapshot, window, cx);
            item = item.child(panel);
        }
        item
    }
}
