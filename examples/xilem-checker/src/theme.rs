//! The app's look in one place: the palette, the widget defaults and the few button kinds.
//!
//! The palette is the web demo's dark scheme (`web/src/styles/tokens.css`, the `oklch` values of
//! `--color-surface`, `--color-raised`, `--color-ink`, … converted to sRGB), so the native app and
//! the web page read as one product. Views pick colours and button kinds from here; nothing styles
//! itself with a literal.

use xilem::Color;
use xilem::masonry::core::DefaultProperties;
use xilem::masonry::properties::{
    ActiveBackground, Background, BarColor, BorderColor, BorderWidth, CaretColor, ContentColor,
    CornerRadius, HoveredBorderColor, Padding, PlaceholderColor, SelectionColor,
};
use xilem::masonry::theme::default_property_set;
use xilem::masonry::widgets::{Button, Label, ProgressBar, TextInput};

/// The window behind everything (`--color-surface`).
pub const SURFACE: Color = Color::from_rgb8(0x0f, 0x12, 0x16);
/// Panels on the surface (`--color-raised`).
pub const RAISED: Color = Color::from_rgb8(0x17, 0x1b, 0x20);
/// Cards inside a panel, one step above it.
pub const CARD: Color = Color::from_rgb8(0x1e, 0x23, 0x29);
/// A pressed control, one step above a card.
pub const PRESSED: Color = Color::from_rgb8(0x2a, 0x30, 0x37);
/// Hairlines between regions (`--color-edge` over the surface).
pub const EDGE: Color = Color::from_rgb8(0x2d, 0x31, 0x37);
/// An edge under the pointer.
pub const EDGE_HOVER: Color = Color::from_rgb8(0x4a, 0x50, 0x58);
/// Body text (`--color-ink`).
pub const INK: Color = Color::from_rgb8(0xe1, 0xe5, 0xea);
/// Secondary text (`--color-ink-dim`).
pub const INK_DIM: Color = Color::from_rgb8(0xa1, 0xa5, 0xab);
/// Selection, links, the primary action (`--color-accent`).
pub const ACCENT: Color = Color::from_rgb8(0x7c, 0xb4, 0xfc);
/// The accent pressed.
pub const ACCENT_PRESSED: Color = Color::from_rgb8(0x5e, 0x9c, 0xec);
/// Text on the accent (`--color-on-accent`).
pub const ON_ACCENT: Color = Color::from_rgb8(0x0c, 0x12, 0x1a);
/// The accent mixed about 12% into a panel: a selected segment, a suggestion chip.
pub const ACCENT_SOFT: Color = Color::from_rgb8(0x23, 0x2d, 0x3a);
/// The soft accent pressed.
pub const ACCENT_SOFT_PRESSED: Color = Color::from_rgb8(0x2e, 0x3c, 0x4f);
/// Errors (`--color-danger`), and its 12% tint for the banner behind them.
pub const DANGER: Color = Color::from_rgb8(0xf9, 0x77, 0x70);
pub const DANGER_SOFT: Color = Color::from_rgb8(0x2c, 0x1d, 0x20);

/// The category colours of the web demo's squiggles (`--color-squiggle-*`).
pub const SPELLING: Color = Color::from_rgb8(0xf1, 0x4c, 0x4c);
pub const GRAMMAR: Color = Color::from_rgb8(0x3b, 0x9e, 0xff);
pub const CONFUSION: Color = Color::from_rgb8(0xc5, 0x86, 0xc0);
pub const NEURAL: Color = Color::from_rgb8(0x4e, 0xc9, 0xb0);

/// Type sizes, the dense desktop profile: labels, body, pane titles.
pub const TEXT_SMALL: f32 = 12.0;
pub const TEXT_BODY: f32 = 13.0;
pub const TEXT_TITLE: f32 = 15.0;

/// Corner radii: panels, cards and controls.
pub const RADIUS_PANEL: f64 = 8.0;
pub const RADIUS_CONTROL: f64 = 6.0;

/// The widget defaults: masonry's own, with this palette's colours.
pub fn defaults() -> DefaultProperties {
    let mut p = default_property_set();
    p.insert::<Button, _>(Background::Color(CARD));
    p.insert::<Button, _>(ActiveBackground(Background::Color(PRESSED)));
    p.insert::<Button, _>(BorderColor { color: EDGE });
    p.insert::<Button, _>(HoveredBorderColor(BorderColor { color: EDGE_HOVER }));
    p.insert::<Button, _>(CornerRadius {
        radius: RADIUS_CONTROL,
    });
    p.insert::<Button, _>(Padding::from_vh(5., 12.));
    p.insert::<Label, _>(ContentColor::new(INK));
    p.insert::<TextInput, _>(Background::Color(RAISED));
    p.insert::<TextInput, _>(BorderColor { color: EDGE });
    p.insert::<TextInput, _>(BorderWidth { width: 1.0 });
    p.insert::<TextInput, _>(CornerRadius {
        radius: RADIUS_PANEL,
    });
    p.insert::<TextInput, _>(Padding::from_vh(12., 14.));
    p.insert::<TextInput, _>(PlaceholderColor::new(INK_DIM));
    p.insert::<TextInput, _>(CaretColor { color: ACCENT });
    p.insert::<TextInput, _>(SelectionColor {
        color: ACCENT_SOFT_PRESSED,
    });
    p.insert::<ProgressBar, _>(Background::Color(CARD));
    p.insert::<ProgressBar, _>(BorderColor { color: EDGE });
    p.insert::<ProgressBar, _>(BarColor(ACCENT));
    p
}
