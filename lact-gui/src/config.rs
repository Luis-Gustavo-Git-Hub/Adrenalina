use crate::app::{
    graphs_window::stat::StatType,
    pages::PageId,
    utils::{color_scheme::AppColorScheme, styles::AppTheme},
};
use serde::{Deserialize, Deserializer, Serialize};
use serde_with::skip_serializing_none;
use std::{
    collections::{HashMap, HashSet},
    env, fs,
    path::PathBuf,
};
use tracing::{debug, error};

pub const MIN_STATS_POLL_INTERVAL_MS: i64 = 250;
pub const MAX_STATS_POLL_INTERVAL_MS: i64 = 5000;

#[skip_serializing_none]
#[derive(Serialize, Deserialize)]
pub struct UiConfig {
    #[serde(default = "default_tab")]
    pub selected_tab: String,
    pub selected_gpu: Option<String>,
    pub plots_time_period: Option<u64>,
    pub plots_per_row: Option<u64>,
    #[serde(
        default = "default_stats_poll_interval",
        deserialize_with = "deserialize_poll_interval"
    )]
    pub stats_poll_interval_ms: i64,
    #[serde(default)]
    pub gpus: HashMap<String, UiGpuConfig>,
    #[serde(default)]
    pub theme: AppTheme,
    #[serde(default)]
    pub color_scheme: AppColorScheme,
    #[serde(default)]
    pub experimental_nvidia_pstate_offsets: bool,
    pub language: Option<String>,
    pub window_size: Option<WindowSize>,
    #[serde(default)]
    pub gamemode_preset: Option<String>,
    #[serde(default)]
    pub download_missing_covers: bool,
    #[serde(default = "default_automatic_fps_measurement")]
    pub automatic_fps_measurement: bool,
    #[serde(default)]
    pub capture_shortcut_enabled: bool,
    #[serde(default)]
    pub capture_photo_area: CaptureArea,
    #[serde(default)]
    pub capture_photo_delay: u32,
    #[serde(default)]
    pub capture_photo_format: CaptureImageFormat,
    #[serde(default)]
    pub capture_video: CaptureVideoConfig,
    #[serde(default)]
    pub capture_remember_source: bool,
    #[serde(default = "default_capture_cursor")]
    pub capture_cursor: bool,
    #[serde(default, skip_serializing_if = "HashSet::is_empty")]
    pub favorite_games: HashSet<String>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub fps_measurement_originals: HashMap<String, HashMap<String, String>>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub fps_measurement_overrides: HashMap<String, bool>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub display_adjustments: HashMap<String, DisplayAdjustment>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub display_adjustments_vivid_previous: HashMap<String, DisplayAdjustment>,
    #[serde(default)]
    pub display_adjustments_background: bool,
    #[serde(default = "default_display_saturation")]
    pub display_saturation: u8,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub game_saturation_profiles: HashMap<String, u8>,
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            selected_tab: "home_page".to_string(),
            selected_gpu: None,
            plots_time_period: None,
            plots_per_row: None,
            stats_poll_interval_ms: default_stats_poll_interval(),
            gpus: HashMap::new(),
            theme: AppTheme::Automatic,
            color_scheme: AppColorScheme::default(),
            experimental_nvidia_pstate_offsets: false,
            language: None,
            window_size: None,
            gamemode_preset: None,
            download_missing_covers: false,
            automatic_fps_measurement: default_automatic_fps_measurement(),
            capture_shortcut_enabled: false,
            capture_photo_area: CaptureArea::Screen,
            capture_photo_delay: 0,
            capture_photo_format: CaptureImageFormat::Png,
            capture_video: CaptureVideoConfig::default(),
            capture_remember_source: false,
            capture_cursor: default_capture_cursor(),
            favorite_games: HashSet::new(),
            fps_measurement_originals: HashMap::new(),
            fps_measurement_overrides: HashMap::new(),
            display_adjustments: HashMap::new(),
            display_adjustments_vivid_previous: HashMap::new(),
            display_adjustments_background: false,
            display_saturation: default_display_saturation(),
            game_saturation_profiles: HashMap::new(),
        }
    }
}

fn default_automatic_fps_measurement() -> bool {
    true
}

fn default_display_saturation() -> u8 {
    100
}

#[derive(Clone, Copy, Serialize, Deserialize)]
pub struct DisplayAdjustment {
    #[serde(default = "default_display_brightness")]
    pub brightness: u8,
    #[serde(default = "default_display_saturation")]
    pub saturation: u8,
}

impl Default for DisplayAdjustment {
    fn default() -> Self {
        Self {
            brightness: default_display_brightness(),
            saturation: default_display_saturation(),
        }
    }
}

#[derive(Clone, Copy, Serialize, Deserialize)]
pub struct WindowSize {
    pub width: i32,
    pub height: i32,
}

#[derive(Default, Serialize, Deserialize)]
pub struct UiGpuConfig {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub plots: Vec<Vec<StatType>>,
}

impl UiConfig {
    pub fn edit(&mut self, f: impl FnOnce(&mut Self)) {
        f(self);
        self.save();
    }

    pub fn save(&self) {
        let path = config_path();
        debug!("saving config to {}", path.display());
        let config_dir = path.parent().unwrap();
        if !config_dir.exists()
            && let Err(err) = fs::create_dir_all(config_dir)
        {
            error!("could not create config dir: {err}");
            return;
        }

        let raw_config = serde_norway::to_string(self).unwrap();
        if let Err(err) = fs::write(path, raw_config) {
            error!("could not write config: {err}");
        }
    }

    pub fn load() -> Option<Self> {
        let path = config_path();
        if path.exists() {
            match fs::read_to_string(&path) {
                Ok(raw_config) => match serde_norway::from_str::<Self>(&raw_config) {
                    Ok(config) => Some(config),
                    Err(err) => {
                        error!("could not parse config: {err}");
                        None
                    }
                },
                Err(err) => {
                    error!("could not read config: {err}");
                    None
                }
            }
        } else {
            None
        }
    }
}

fn config_path() -> PathBuf {
    let config_dir = PathBuf::from(env::var("XDG_CONFIG_HOME").unwrap_or_else(|_| {
        let home = env::var("HOME").expect("$HOME variable is not set");
        format!("{home}/.config")
    }));
    config_dir.join("lact").join("ui.yaml")
}

fn default_stats_poll_interval() -> i64 {
    500
}

fn deserialize_poll_interval<'de, D: Deserializer<'de>>(deserializer: D) -> Result<i64, D::Error> {
    let value = i64::deserialize(deserializer)?;
    Ok(value.clamp(MIN_STATS_POLL_INTERVAL_MS, MAX_STATS_POLL_INTERVAL_MS))
}

fn default_tab() -> String {
    PageId::Home.as_str().to_owned()
}

fn default_display_brightness() -> u8 {
    100
}

fn default_capture_cursor() -> bool {
    true
}

macro_rules! capture_option {
    ($name:ident { $($variant:ident = $index:literal => $text:literal => $serde:literal),+ $(,)? }) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
        #[serde(rename_all = "snake_case")]
        pub enum $name { $($variant),+ }
        impl $name {
            pub fn index(self) -> u32 {
                match self { $(Self::$variant => $index),+ }
            }
            pub fn from_index(index: u32) -> Self {
                match index { $($index => Self::$variant,)+ _ => Self::default() }
            }
            pub fn recorder_value(self) -> &'static str {
                match self { $(Self::$variant => $text),+ }
            }
        }
        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                struct OptionVisitor;
                impl<'de> serde::de::Visitor<'de> for OptionVisitor {
                    type Value = $name;
                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        formatter.write_str("a capture option name or legacy numeric index")
                    }
                    fn visit_u64<E: serde::de::Error>(self, value: u64) -> Result<Self::Value, E> {
                        Ok($name::from_index(u32::try_from(value).unwrap_or(u32::MAX)))
                    }
                    fn visit_i64<E: serde::de::Error>(self, value: i64) -> Result<Self::Value, E> {
                        if value < 0 { return Err(E::custom("capture option index cannot be negative")); }
                        self.visit_u64(value as u64)
                    }
                    fn visit_str<E: serde::de::Error>(self, value: &str) -> Result<Self::Value, E> {
                        match value { $($serde => Ok($name::$variant),)+ _ => Err(E::unknown_variant(value, &[$($serde),+])) }
                    }
                }
                deserializer.deserialize_any(OptionVisitor)
            }
        }
    };
}

capture_option!(CaptureArea { Region = 0 => "region" => "region", Screen = 1 => "screen" => "screen", Window = 2 => "window" => "window" });
capture_option!(CaptureImageFormat { Png = 0 => "png" => "png", Jpeg = 1 => "jpeg" => "jpeg", Webp = 2 => "webp" => "webp" });
capture_option!(CaptureResolution { Original = 0 => "0x0" => "original", P720 = 1 => "1280x720" => "p720", P1080 = 2 => "1920x1080" => "p1080", P1440 = 3 => "2560x1440" => "p1440", P2160 = 4 => "3840x2160" => "p2160" });
capture_option!(CaptureCodec { H264 = 0 => "h264" => "h264", Hevc = 1 => "hevc" => "hevc", Av1 = 2 => "av1" => "av1" });
capture_option!(CaptureFps { Fps30 = 0 => "30" => "fps30", Fps60 = 1 => "60" => "fps60" });
capture_option!(CaptureQuality { Medium = 0 => "medium" => "medium", High = 1 => "high" => "high", VeryHigh = 2 => "very_high" => "very_high", Ultra = 3 => "ultra" => "ultra" });

impl Default for CaptureArea {
    fn default() -> Self {
        Self::Screen
    }
}
impl Default for CaptureImageFormat {
    fn default() -> Self {
        Self::Png
    }
}
impl Default for CaptureResolution {
    fn default() -> Self {
        Self::Original
    }
}
impl Default for CaptureCodec {
    fn default() -> Self {
        Self::H264
    }
}
impl Default for CaptureFps {
    fn default() -> Self {
        Self::Fps60
    }
}
impl Default for CaptureQuality {
    fn default() -> Self {
        Self::VeryHigh
    }
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(default)]
pub struct CaptureVideoConfig {
    pub area: CaptureArea,
    pub resolution: CaptureResolution,
    pub codec: CaptureCodec,
    pub fps: CaptureFps,
    pub quality: CaptureQuality,
    pub sound: bool,
    pub microphone: bool,
}

impl Default for CaptureVideoConfig {
    fn default() -> Self {
        Self {
            area: CaptureArea::Screen,
            resolution: CaptureResolution::Original,
            codec: CaptureCodec::H264,
            fps: CaptureFps::Fps60,
            quality: CaptureQuality::VeryHigh,
            sound: true,
            microphone: false,
        }
    }
}

#[cfg(test)]
mod capture_config_tests {
    use super::*;

    #[test]
    fn capture_settings_read_legacy_numeric_indices() {
        let settings: CaptureVideoConfig = serde_json::from_str(
            r#"{"area":0,"resolution":2,"codec":1,"fps":0,"quality":3,"sound":false}"#,
        )
        .unwrap();
        assert_eq!(settings.area, CaptureArea::Region);
        assert_eq!(settings.resolution, CaptureResolution::P1080);
        assert_eq!(settings.codec, CaptureCodec::Hevc);
        assert_eq!(settings.fps, CaptureFps::Fps30);
        assert_eq!(settings.quality, CaptureQuality::Ultra);
        assert!(!settings.sound);
    }

    #[test]
    fn photo_format_accepts_legacy_index_and_named_value() {
        let legacy: CaptureImageFormat = serde_json::from_str("1").unwrap();
        let named: CaptureImageFormat = serde_json::from_str("\"jpeg\"").unwrap();
        assert_eq!(legacy, CaptureImageFormat::Jpeg);
        assert_eq!(named, CaptureImageFormat::Jpeg);
    }

    #[test]
    fn capture_settings_round_trip_as_named_options() {
        let settings: CaptureVideoConfig = serde_json::from_str(
            r#"{"area":"window","resolution":"p1440","codec":"av1","fps":"fps60","quality":"high","sound":true}"#,
        ).unwrap();
        let value = serde_json::to_value(settings).unwrap();
        assert_eq!(value["area"], "window");
        assert_eq!(value["resolution"], "p1440");
        assert_eq!(value["codec"], "av1");
        assert_eq!(value["fps"], "fps60");
        assert_eq!(value["quality"], "high");
    }
}
