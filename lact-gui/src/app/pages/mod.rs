pub mod crash_page;
pub(crate) mod display_controls;
pub mod displays_page;
pub mod info_page;
pub mod oc_page;
pub mod software_page;
pub mod thermals_page;

use lact_schema::{DeviceInfo, DeviceStats};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageId {
    Home,
    Gaming,
    Capture,
    Info,
    Oc,
    Metrics,
    Software,
    Displays,
    Crash,
}

impl PageId {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Home => "home_page",
            Self::Gaming => "gaming_page",
            Self::Capture => "capture_page",
            Self::Info => "info_page",
            Self::Oc => "oc_page",
            Self::Metrics => "metrics_page",
            Self::Software => "software_page",
            Self::Displays => "displays_page",
            Self::Crash => "crash_page",
        }
    }
}

#[derive(Debug, Clone)]
pub enum PageUpdate {
    Info(Arc<DeviceInfo>),
    Stats(Arc<DeviceStats>),
}
