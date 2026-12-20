//! The system monitor at the right of the bar: a one-line summary (CPU,
//! memory, network traffic, the main interface's address), always shown;
//! a click opens a panel with the details and the network's setup.
//!
//! It's its own view, so refreshing it every couple of seconds redraws
//! only the summary, not the terminals and editors. The figures come from
//! `sysmon.rs`, sampled on a background thread.

use std::sync::{Arc, Mutex};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    Anchor, ClipboardItem, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, Rgba, SharedString, StatefulInteractiveElement as _, Styled as _, Task, Window,
    anchored, deferred, div, point, px,
};

use crate::chrome;
use crate::syntax_theme;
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
    _poll: Task<()>,
}

impl SystemMonitor {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            snapshot: None,
            open: false,
            closed_at: None,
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

    /// The details panel, under the bar at the right edge of the window.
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
                div()
                    .flex()
                    .gap_2()
                    .pt_1()
                    .mt_1()
                    .border_t_1()
                    .border_color(chrome::divider())
                    .child(label(&interface.name).text_color(chrome::view_active()))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(addresses)
                            .child(div().text_color(chrome::hint_text()).child(details)),
                    ),
            );
        }
        panel = panel.child(
            div()
                .pt_1()
                .text_color(chrome::hint_text())
                .child("Click an address to copy it."),
        );

        let corner = point(window.viewport_size().width - px(4.0), chrome::TAB_BAR_HEIGHT);
        deferred(
            anchored()
                .anchor(Anchor::TopRight)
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
            .child(div().text_color(level(memory_share)).child(format!(
                "RAM {}/{}",
                sysmon::bytes(snapshot.memory_used as f64),
                sysmon::bytes(snapshot.memory_total as f64)
            )))
            .child(format!(
                "↓{} ↑{}",
                sysmon::bytes(snapshot.rx_rate),
                sysmon::bytes(snapshot.tx_rate)
            ));
        item = match snapshot.primary() {
            Some(interface) => item.child(format!(
                "{} {}",
                interface.name,
                interface.ipv4().unwrap_or("no IPv4")
            )),
            None => item.child(div().text_color(syntax_theme::removed()).child("offline")),
        };
        if self.open {
            let panel = self.render_panel(snapshot, window, cx);
            item = item.child(panel);
        }
        item
    }
}
