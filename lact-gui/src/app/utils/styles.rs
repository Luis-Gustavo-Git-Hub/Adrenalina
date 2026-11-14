use gtk::style_context_remove_provider_for_display;
use serde::{Deserialize, Serialize};
use std::cell::RefCell;

pub const COMBINED_CSS: &str = include_str!(concat!(env!("OUT_DIR"), "/combined.css"));
pub const EMBER_CSS: &str = include_str!("../../ember.css");
pub const APPLICATION_CSS_PRIORITY: u32 = 802;

#[derive(Debug, Serialize, Deserialize, Clone, Copy, Default, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum AppTheme {
    #[default]
    Automatic,
    Adwaita,
    Breeze,
}

thread_local! {
    static EXISTING_STYLE_PROVIDER: RefCell<Option<gtk::CssProvider>> = const { RefCell::new(None) };
}

pub fn apply_theme(_theme: AppTheme) -> anyhow::Result<()> {
    if let (Some(display), Some(provider)) = (
        gtk::gdk::Display::default(),
        EXISTING_STYLE_PROVIDER.take(),
    ) {
        style_context_remove_provider_for_display(&display, &provider);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_css_is_loaded() {
        assert!(!COMBINED_CSS.is_empty(), "Combined CSS should not be empty");
        assert!(
            COMBINED_CSS.contains(".app"),
            "Combined CSS should contain the .app class"
        );
    }
}
