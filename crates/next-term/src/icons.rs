//! The bar's icons: small line drawings (SVG, 16 × 16), drawn in the
//! colour they're given.

use gpui::{Rgba, Styled as _, Svg, px, svg};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Folder,
    Terminal,
    Code,
    Changes,
    History,
    /// A tick, a pin.
    Check,
    Pin,
    Notes,
    Invest,
    Sidebar,
    Wifi,
    Network,
    Plus,
    ChevronDown,
    ChevronUp,
    ChevronRight,
    Search,
    More,
    /// An AI agent.
    Agent,
    Close,
    /// A window with a part at the right, or below.
    PanelRight,
    PanelBelow,
}

/// An `<svg>` around `$shapes`.
macro_rules! drawing {
    ($shapes:literal) => {
        concat!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" "#,
            r#"fill="none" stroke="black" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">"#,
            $shapes,
            "</svg>"
        )
    };
}

impl Icon {
    fn source(self) -> &'static str {
        match self {
            Icon::Folder => drawing!(r#"<path d="M2 12.5v-9h4l1.5 2H14v7z"/>"#),
            Icon::Terminal => drawing!(r#"<path d="M3 4l4 4-4 4M8.5 12H13"/>"#),
            Icon::Code => drawing!(r#"<path d="M5.5 4L2 8l3.5 4M10.5 4L14 8l-3.5 4"/>"#),
            Icon::Changes => drawing!(
                r#"<circle cx="4.5" cy="3.5" r="1.5"/><circle cx="4.5" cy="12.5" r="1.5"/><circle cx="11.5" cy="5.5" r="1.5"/><path d="M4.5 5v6M11.5 7c0 2.5-4 2-6 4"/>"#
            ),
            Icon::History => drawing!(r#"<circle cx="8" cy="8" r="5.5"/><path d="M8 5v3l2 1.5"/>"#),
            Icon::Check => drawing!(r#"<path d="M3 8.5l3.5 3.5L13 4.5"/>"#),
            Icon::Pin => drawing!(r#"<path d="M5.5 2h5M6.5 2v4.5L4 9.5h8L9.5 6.5V2M8 9.5V14"/>"#),
            Icon::Notes => drawing!(r#"<path d="M3.5 2h6.5l2.5 2.5V14h-9zM6 7h4.5M6 9.5h4.5M6 12h2.5"/>"#),
            Icon::Invest => drawing!(r#"<path d="M2 12l4-4 2.5 2.5L14 5M10.5 5H14v3.5"/>"#),
            Icon::Sidebar => {
                drawing!(r#"<rect x="2" y="3" width="12" height="10" rx="1"/><path d="M6 3v10"/>"#)
            }
            Icon::Wifi => {
                drawing!(r#"<path d="M2 6.5a9 9 0 0 1 12 0M4.3 9a5.5 5.5 0 0 1 7.4 0M8 12h.01"/>"#)
            }
            Icon::Network => drawing!(
                r#"<rect x="5.5" y="2" width="5" height="4" rx="0.5"/><rect x="1.5" y="10" width="5" height="4" rx="0.5"/><rect x="9.5" y="10" width="5" height="4" rx="0.5"/><path d="M8 6v2M4 10V8h8v2"/>"#
            ),
            Icon::Plus => drawing!(r#"<path d="M8 3.5v9M3.5 8h9"/>"#),
            Icon::ChevronUp => drawing!(r#"<path d="M4 9.5l4-4 4 4"/>"#),
            Icon::ChevronDown => drawing!(r#"<path d="M4 6.5l4 4 4-4"/>"#),
            Icon::ChevronRight => drawing!(r#"<path d="M6.5 4l4 4-4 4"/>"#),
            Icon::Search => drawing!(r#"<circle cx="7" cy="7" r="4"/><path d="M10 10l3.5 3.5"/>"#),
            Icon::More => drawing!(r#"<path d="M3.5 8h.01M8 8h.01M12.5 8h.01"/>"#),
            Icon::Close => drawing!(r#"<path d="M4.5 4.5l7 7M11.5 4.5l-7 7"/>"#),
            Icon::PanelRight => drawing!(r#"<path d="M2.5 3h11v10h-11zM9.5 3v10"/>"#),
            Icon::PanelBelow => drawing!(r#"<path d="M2.5 3h11v10h-11zM2.5 9h11"/>"#),
            Icon::Agent => drawing!(r#"<path d="M8 2.5l1.4 4.1 4.1 1.4-4.1 1.4L8 13.5 6.6 9.4 2.5 8l4.1-1.4z"/>"#),
        }
    }

    /// The icon at another size than the usual 16 px.
    pub fn draw_sized(self, color: Rgba, size: f32) -> Svg {
        self.draw(color).size(px(size))
    }

    /// The icon, in `color`.
    pub fn draw(self, color: Rgba) -> Svg {
        svg().data(self.source().as_bytes()).size(px(16.0)).flex_shrink_0().text_color(color)
    }
}
