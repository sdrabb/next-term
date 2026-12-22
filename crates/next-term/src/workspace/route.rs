//! Choosing the network used for the internet, and turning network cards
//! off and on: the menu of the bar's
//! route item (see `route_view.rs`) and what its entries do.

use gpui::{Context, Entity, Pixels, Point, Window, point, px};

use super::Workspace;
use crate::actions::{ChooseInternetRoute, TurnNetworkCard, UseInternetRoute};
use crate::chrome;
use crate::context_menu::MenuEntry;
use crate::route_view::{Change, RouteEvent, RouteView};
use crate::toast::Toast;

impl Workspace {
    pub(super) fn on_route_event(
        &mut self,
        _: &Entity<RouteView>,
        event: &RouteEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            RouteEvent::OpenMenu(position) => self.route_menu(*position, window, cx),
            RouteEvent::TurnCard(action) => self.turn_network_card(action, window, cx),
            RouteEvent::Notify(toast) => self.show_toast(toast.clone(), cx),
        }
    }

    /// `SPC t r`: the same menu, at the right of the bar.
    pub(super) fn choose_internet_route(&mut self, _: &ChooseInternetRoute, window: &mut Window, cx: &mut Context<Self>) {
        self.route_menu(route_corner(window), window, cx);
    }

    /// The connected networks (✓: the one in use), "Automatic", and the
    /// cards to turn off or on.
    fn route_menu(&mut self, position: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(routes) = self.route.read(cx).routes().cloned() else {
            return self.show_toast(Toast::failed("Choosing the internet route needs NetworkManager (Linux)"), cx);
        };
        let mut entries: Vec<MenuEntry> = routes
            .networks
            .iter()
            .map(|network| {
                let mark = if routes.current.as_ref() == Some(&network.device) { "✓" } else { "   " };
                MenuEntry::item(
                    format!("{mark} {}", network.label()),
                    network.internet.label(),
                    UseInternetRoute(Some(network.device.clone())),
                )
            })
            .collect();
        if !entries.is_empty() {
            entries.push(MenuEntry::Separator);
        }
        entries.push(MenuEntry::item(
            "    Automatic (the system decides)",
            if routes.chosen { "" } else { "on" },
            UseInternetRoute(None),
        ));
        if !routes.cards.is_empty() {
            entries.push(MenuEntry::Separator);
        }
        for card in &routes.cards {
            entries.push(MenuEntry::item(
                format!("    Turn {} {}", if card.on { "off" } else { "on" }, card.label()),
                // Off, the label has the device already.
                if card.on { card.device.as_str() } else { "off" },
                TurnNetworkCard { device: card.device.clone(), on: !card.on, sure: false },
            ));
        }
        self.show_menu(None, entries, position, window, cx);
    }

    /// Turns a card off or on. The one the internet goes through is only
    /// turned off after asking.
    pub(super) fn turn_network_card(&mut self, action: &TurnNetworkCard, window: &mut Window, cx: &mut Context<Self>) {
        let Some(routes) = self.route.read(cx).routes() else { return };
        let Some(card) = routes.cards.iter().find(|card| card.device == action.device) else {
            let text = format!("{} isn't there any more", action.device);
            return self.show_toast(Toast::failed(text), cx);
        };
        let label = card.label();
        if !action.on && !action.sure && routes.current.as_ref() == Some(&action.device) {
            let entries = vec![
                MenuEntry::item("Cancel", "", gpui::NoAction),
                MenuEntry::item(
                    format!("Turn off {label}"),
                    "the internet goes through it",
                    TurnNetworkCard { sure: true, ..action.clone() },
                ),
            ];
            return self.show_menu(None, entries, route_corner(window), window, cx);
        }
        let change = Change::Card { device: action.device.clone(), label, on: action.on };
        self.route.update(cx, |route, cx| route.change(change, cx));
    }

    pub(super) fn use_internet_route(&mut self, action: &UseInternetRoute, _: &mut Window, cx: &mut Context<Self>) {
        let change = action.0.clone().map_or(Change::Automatic, Change::Use);
        self.route.update(cx, |route, cx| route.change(change, cx));
    }
}

/// Where the menu opens when it isn't clicked: above the status bar's route item.
fn route_corner(window: &Window) -> Point<Pixels> {
    let size = window.viewport_size();
    point(size.width - px(420.0), size.height - chrome::STATUS_BAR_HEIGHT)
}
