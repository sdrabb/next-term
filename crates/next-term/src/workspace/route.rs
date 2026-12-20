//! Choosing the network used for the internet: the menu of the bar's
//! route item (see `route_view.rs`) and what its entries do.

use gpui::{Context, Entity, Pixels, Point, Window, point, px};

use super::Workspace;
use crate::actions::{ChooseInternetRoute, UseInternetRoute};
use crate::chrome;
use crate::context_menu::MenuEntry;
use crate::route_view::{RouteEvent, RouteView};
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
            RouteEvent::Notify(toast) => self.show_toast(toast.clone(), cx),
        }
    }

    /// `SPC t r`: the same menu, at the right of the bar.
    pub(super) fn choose_internet_route(&mut self, _: &ChooseInternetRoute, window: &mut Window, cx: &mut Context<Self>) {
        let corner = point(window.viewport_size().width - px(420.0), chrome::TAB_BAR_HEIGHT);
        self.route_menu(corner, window, cx);
    }

    /// The connected networks (✓: the one in use) and "Automatic".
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
        self.show_menu(None, entries, position, window, cx);
    }

    pub(super) fn use_internet_route(&mut self, action: &UseInternetRoute, _: &mut Window, cx: &mut Context<Self>) {
        let device = action.0.clone();
        self.route.update(cx, |route, cx| route.switch(device, cx));
    }
}
