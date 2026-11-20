//! Per-game Gamescope setup. The binary and its libraries come from this app's
//! Flatpak payload and are copied into the launcher's own configuration area.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
};

use super::mangohud_setup::shell_tokens;

const WRAPPER_NAME: &str = "embergamescope-v1";
const RUNTIME_NAME: &str = "embergamescope-runtime-3.16.31-r3";
const STEAM_SESSION_NAME: &str = "embersteam-gamescope-v1";
const WRAPPER: &[u8] = include_bytes!("embergamescope.sh");
const STEAM_SESSION: &[u8] = include_bytes!("embersteam-gamescope.sh");
const NATIVE_WRAPPER: &[u8] = include_bytes!("embergamescope-native.sh");
const PREVIOUS_NATIVE_WRAPPER: &[u8] = b"#!/usr/bin/env sh\n# Adrenalina: use the native host Gamescope and its own dependencies.\nexec gamescope \"$@\"\n";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GameResolution {
    pub game_width: u32,
    pub game_height: u32,
    pub output_width: u32,
    pub output_height: u32,
}

impl GameResolution {
    pub fn validate(self) -> Result<Self, String> {
        for value in [
            self.game_width,
            self.game_height,
            self.output_width,
            self.output_height,
        ] {
            if !(320..=16384).contains(&value) {
                return Err("Resoluções devem estar entre 320 e 16384 pixels.".into());
            }
        }
        Ok(self)
    }

    pub fn uses_fsr(self) -> bool {
        self.game_width < self.output_width && self.game_height < self.output_height
    }

    pub fn encode(self) -> String {
        format!(
            "{}x{}:{}x{}",
            self.game_width, self.game_height, self.output_width, self.output_height
        )
    }

    pub fn decode(value: &str) -> Option<Self> {
        let (game, output) = value.split_once(':')?;
        let (game_width, game_height) = game.split_once('x')?;
        let (output_width, output_height) = output.split_once('x')?;
        Self {
            game_width: game_width.parse().ok()?,
            game_height: game_height.parse().ok()?,
            output_width: output_width.parse().ok()?,
            output_height: output_height.parse().ok()?,
        }
        .validate()
        .ok()
    }

    fn arguments(self) -> String {
        let mut args = format!(
            "-w {} -h {} -W {} -H {} -f",
            self.game_width, self.game_height, self.output_width, self.output_height
        );
        if self.uses_fsr() {
            args.push_str(" -F fsr");
        }
        args.push_str(" --");
        args
    }
}

/// Window and input preferences encoded in the managed wrapper arguments.
/// Serde defaults keep older saved profiles readable when new options are
/// added in the future.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GamescopeBackend {
    /// Preserve the launcher's existing backend choice.
    #[default]
    Auto,
    Wayland,
    Sdl,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GamescopeWindowMode {
    #[default]
    Fullscreen,
    Borderless,
    Windowed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GamescopeScaler {
    #[default]
    Auto,
    Fit,
    Fill,
    Stretch,
    Integer,
}

impl GamescopeScaler {
    fn argument(self) -> Option<&'static str> {
        match self {
            Self::Auto => None,
            Self::Fit => Some("fit"),
            Self::Fill => Some("fill"),
            Self::Stretch => Some("stretch"),
            Self::Integer => Some("integer"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GamescopeOptions {
    pub backend: GamescopeBackend,
    pub window_mode: GamescopeWindowMode,
    pub force_grab_cursor: bool,
    pub grab_keyboard: bool,
    pub force_windows_fullscreen: bool,
    pub scaler: GamescopeScaler,
    /// Zero-based monitor index; `None` follows the window's current monitor.
    pub display_index: Option<u32>,
    pub refresh_rate: Option<u32>,
    pub adaptive_sync: bool,
}

impl Default for GamescopeOptions {
    fn default() -> Self {
        Self {
            backend: GamescopeBackend::default(),
            window_mode: GamescopeWindowMode::default(),
            // Fullscreen games usually need Gamescope to confine the pointer
            // to the game surface. Users can still disable this in the profile.
            force_grab_cursor: true,
            grab_keyboard: false,
            force_windows_fullscreen: false,
            scaler: GamescopeScaler::default(),
            display_index: None,
            refresh_rate: None,
            adaptive_sync: false,
        }
    }
}

impl GamescopeOptions {
    pub fn validate(self) -> Result<Self, String> {
        if self.display_index.is_some_and(|index| index > 31) {
            return Err("O monitor de saída deve estar entre 1 e 32.".into());
        }
        if self
            .refresh_rate
            .is_some_and(|refresh| !(30..=1000).contains(&refresh))
        {
            return Err("A taxa de atualização deve estar entre 30 e 1000 Hz.".into());
        }
        Ok(self)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GamescopeProfile {
    pub resolution: GameResolution,
    pub options: GamescopeOptions,
    /// Resolve the current output dimensions when the launcher starts.
    pub output_auto: bool,
}

impl Default for GamescopeProfile {
    fn default() -> Self {
        Self {
            resolution: GameResolution {
                game_width: 1920,
                game_height: 1080,
                output_width: 1920,
                output_height: 1080,
            },
            options: GamescopeOptions::default(),
            output_auto: true,
        }
    }
}

impl GamescopeProfile {
    pub fn validate(self) -> Result<Self, String> {
        self.resolution.validate()?;
        self.options.validate()?;
        Ok(self)
    }

    pub fn encode(self) -> String {
        serde_json::to_string(&self).unwrap_or_default()
    }

    pub fn decode(value: &str) -> Option<Self> {
        serde_json::from_str::<Self>(value).ok()?.validate().ok()
    }

    fn argument_words(self) -> Vec<String> {
        let mut args = vec![
            "-w".to_owned(),
            self.resolution.game_width.to_string(),
            "-h".to_owned(),
            self.resolution.game_height.to_string(),
        ];
        if self.output_auto {
            args.extend([
                "-W".to_owned(),
                "auto".to_owned(),
                "-H".to_owned(),
                "auto".to_owned(),
                "--ember-output-fallback".to_owned(),
                format!(
                    "{}x{}",
                    self.resolution.output_width, self.resolution.output_height
                ),
            ]);
        } else {
            args.extend([
                "-W".to_owned(),
                self.resolution.output_width.to_string(),
                "-H".to_owned(),
                self.resolution.output_height.to_string(),
            ]);
        }
        match self.options.window_mode {
            GamescopeWindowMode::Fullscreen => args.push("-f".to_owned()),
            GamescopeWindowMode::Borderless => args.push("-b".to_owned()),
            GamescopeWindowMode::Windowed => {}
        }
        if let Some(backend) = match self.options.backend {
            GamescopeBackend::Auto => None,
            GamescopeBackend::Wayland => Some("wayland"),
            GamescopeBackend::Sdl => Some("sdl"),
        } {
            args.extend(["--backend".to_owned(), backend.to_owned()]);
        }
        if self.options.force_grab_cursor {
            args.push("--force-grab-cursor".to_owned());
        }
        if self.options.grab_keyboard {
            args.push("--grab".to_owned());
        }
        if self.options.force_windows_fullscreen {
            args.push("--force-windows-fullscreen".to_owned());
        }
        if let Some(scaler) = self.options.scaler.argument() {
            args.extend(["-S".to_owned(), scaler.to_owned()]);
        }
        if let Some(index) = self.options.display_index {
            args.extend(["--display-index".to_owned(), index.to_string()]);
        }
        if let Some(refresh) = self.options.refresh_rate {
            args.extend(["-r".to_owned(), refresh.to_string()]);
        }
        if self.options.adaptive_sync {
            args.push("--adaptive-sync".to_owned());
        }
        if self.resolution.uses_fsr() {
            args.extend(["-F".to_owned(), "fsr".to_owned()]);
        }
        args.push("--".to_owned());
        args
    }

    fn arguments(self) -> String {
        self.argument_words().join(" ")
    }
}

pub fn configured_gamescope_profile(
    enabled: bool,
    resolution: GameResolution,
    options: GamescopeOptions,
    output_auto: bool,
) -> Option<GamescopeProfile> {
    enabled.then_some(GamescopeProfile {
        resolution,
        options,
        output_auto,
    })
}

fn steam_session_gamescope_arguments(profile: GamescopeProfile) -> Result<Vec<String>, String> {
    Ok(profile
        .validate()?
        .argument_words()
        .into_iter()
        .take_while(|argument| argument != "--")
        .collect())
}

fn is_managed_wrapper(word: &str) -> bool {
    word.ends_with(&format!("/MangoHud/{WRAPPER_NAME}"))
        || word.ends_with(&format!("/MangoHud/{WRAPPER_NAME}-native"))
}

fn take_game_environment(options: &mut String) -> Vec<String> {
    const GAME_ENV: &[&str] = &[
        "MANGOHUD",
        "MANGOHUD_CONFIG",
        "MANGOHUD_CONFIGFILE",
        "ENABLE_VKBASALT",
        "VKBASALT_CONFIG_FILE",
        "VKBASALT_LOG_FILE",
        "VKBASALT_LOG_LEVEL",
        "VK_ADD_IMPLICIT_LAYER_PATH",
        "MESA_VK_WSI_PRESENT_MODE",
        "ENABLE_LAYER_MESA_ANTI_LAG",
        "EMBERGPU_VKBASALT_AA",
        "EMBERGPU_VKBASALT_EFFECTS",
    ];
    let tokens = shell_tokens(options);
    let command_start = tokens
        .iter()
        .find(|(_, _, word)| word.eq_ignore_ascii_case("%command%"))
        .map(|(start, _, _)| *start)
        .unwrap_or(options.len());
    let mut ranges = Vec::new();
    let mut assignments = Vec::new();
    for (start, end, word) in tokens.iter().filter(|(start, _, _)| *start < command_start) {
        let Some((key, _)) = word.split_once('=') else {
            continue;
        };
        if GAME_ENV.contains(&key) {
            assignments.push(options[*start..*end].to_owned());
            ranges.push((*start, *end));
        }
    }
    ranges.sort_unstable();
    for (start, end) in ranges.into_iter().rev() {
        options.replace_range(start..end, "");
    }
    *options = super::mangohud_setup::normalize_launch_option_spacing(options);
    assignments
}

fn managed_span(options: &str) -> Result<Option<(usize, usize)>, String> {
    let tokens = shell_tokens(options);
    let Some((index, (start, _, _))) = tokens
        .iter()
        .enumerate()
        .find(|(_, (_, _, word))| is_managed_wrapper(word))
    else {
        return Ok(None);
    };
    let Some((_, end, _)) = tokens
        .iter()
        .skip(index + 1)
        .find(|(_, _, word)| word == "--")
    else {
        return Err(
            "Opções Gamescope do Adrenalina incompletas; edite-as manualmente antes de continuar."
                .into(),
        );
    };
    Ok(Some((*start, *end)))
}

pub fn read_steam(options: &str) -> Option<GameResolution> {
    read_steam_profile(options).map(|profile| profile.resolution)
}

pub fn read_steam_profile(options: &str) -> Option<GamescopeProfile> {
    let tokens = shell_tokens(options);
    let index = tokens
        .iter()
        .position(|(_, _, word)| is_managed_wrapper(word))?;
    let mut values: [Option<u32>; 4] = [None; 4];
    let mut auto_output_dimensions = [false; 2];
    let mut output_fallback = None;
    let mut parsed_options = GamescopeOptions::default();
    let mut cursor = index + 1;
    while let Some((_, _, word)) = tokens.get(cursor) {
        if word == "--" {
            break;
        }
        let slot = match word.as_str() {
            "-w" => Some(0),
            "-h" => Some(1),
            "-W" => Some(2),
            "-H" => Some(3),
            _ => None,
        };
        if let Some(slot) = slot {
            let value = &tokens.get(cursor + 1)?.2;
            if slot >= 2 && value == "auto" {
                auto_output_dimensions[slot - 2] = true;
            } else {
                values[slot] = value.parse::<u32>().ok();
            }
            cursor += 2;
        } else if word == "-F" {
            cursor += 2;
        } else if word == "--ember-output-fallback" {
            output_fallback = tokens.get(cursor + 1).and_then(|(_, _, value)| {
                let (width, height) = value.split_once('x')?;
                Some((width.parse().ok()?, height.parse().ok()?))
            });
            cursor += 2;
        } else if word == "--backend" {
            parsed_options.backend = match tokens.get(cursor + 1)?.2.as_str() {
                "wayland" => GamescopeBackend::Wayland,
                "sdl" => GamescopeBackend::Sdl,
                "auto" => GamescopeBackend::Auto,
                _ => return None,
            };
            cursor += 2;
        } else if word == "-f" || word == "--fullscreen" {
            parsed_options.window_mode = GamescopeWindowMode::Fullscreen;
            cursor += 1;
        } else if word == "-b" || word == "--borderless" {
            parsed_options.window_mode = GamescopeWindowMode::Borderless;
            cursor += 1;
        } else if word == "--force-grab-cursor" {
            parsed_options.force_grab_cursor = true;
            cursor += 1;
        } else if word == "-g" || word == "--grab" {
            parsed_options.grab_keyboard = true;
            cursor += 1;
        } else if word == "--force-windows-fullscreen" {
            parsed_options.force_windows_fullscreen = true;
            cursor += 1;
        } else if word == "-S" {
            parsed_options.scaler = match tokens.get(cursor + 1)?.2.as_str() {
                "auto" => GamescopeScaler::Auto,
                "fit" => GamescopeScaler::Fit,
                "fill" => GamescopeScaler::Fill,
                "stretch" => GamescopeScaler::Stretch,
                "integer" => GamescopeScaler::Integer,
                _ => return None,
            };
            cursor += 2;
        } else if word == "--display-index" {
            parsed_options.display_index = Some(tokens.get(cursor + 1)?.2.parse().ok()?);
            cursor += 2;
        } else if word == "-r" {
            parsed_options.refresh_rate = Some(tokens.get(cursor + 1)?.2.parse().ok()?);
            cursor += 2;
        } else if word == "--adaptive-sync" {
            parsed_options.adaptive_sync = true;
            cursor += 1;
        } else {
            cursor += 1;
        }
    }
    let resolution = GameResolution {
        game_width: values[0]?,
        game_height: values[1]?,
        output_width: values[2].or_else(|| output_fallback.map(|size| size.0))?,
        output_height: values[3].or_else(|| output_fallback.map(|size| size.1))?,
    }
    .validate()
    .ok()?;
    if auto_output_dimensions[0] != auto_output_dimensions[1]
        || (auto_output_dimensions[0] && output_fallback.is_none())
    {
        return None;
    }
    GamescopeProfile {
        resolution,
        options: parsed_options,
        output_auto: auto_output_dimensions[0],
    }
    .validate()
    .ok()
}

pub fn transform_steam(
    options: &str,
    resolution: Option<GameResolution>,
    wrapper: Option<&str>,
) -> Result<String, String> {
    transform_steam_profile(
        options,
        resolution.map(|resolution| GamescopeProfile {
            resolution,
            options: GamescopeOptions::default(),
            output_auto: false,
        }),
        wrapper,
    )
}

pub fn transform_steam_profile(
    options: &str,
    profile: Option<GamescopeProfile>,
    wrapper: Option<&str>,
) -> Result<String, String> {
    let mut output = options.to_owned();
    let mut had_managed_wrapper = false;
    while let Some((start, end)) = managed_span(&output)? {
        had_managed_wrapper = true;
        output.replace_range(start..end, "");
    }
    // Older Adrenalina builds duplicated this environment value beside the
    // wrapper. It is only a UI hint; the wrapper arguments are authoritative.
    // Retaining it after switching to native mode makes the game page load a
    // stale custom resolution even though Gamescope has been removed.
    let legacy_resolution_ranges = super::mangohud_setup::shell_tokens(&output)
        .into_iter()
        .filter_map(|(start, end, word)| {
            (word
                .split_once('=')
                .is_some_and(|(key, _)| key == "EMBERGPU_GAMESCOPE"))
            .then_some((start, end))
        })
        .collect::<Vec<_>>();
    for (start, end) in legacy_resolution_ranges.into_iter().rev() {
        output.replace_range(start..end, "");
    }
    output = super::mangohud_setup::normalize_launch_option_spacing(&output);
    let Some(profile) = profile else {
        // The game environment is moved behind Gamescope's `--` while the
        // managed wrapper is active. When returning to native resolution,
        // remove the now-unneeded `env` command but keep its assignments in
        // front of the MangoHud helper / game command.
        if had_managed_wrapper {
            let tokens = shell_tokens(&output);
            if let Some((start, end, _)) = tokens.iter().find(|(_, _, word)| word == "env") {
                let following_is_assignment = tokens
                    .iter()
                    .find(|(token_start, _, _)| *token_start >= *end)
                    .is_some_and(|(_, _, next)| next == "env" || next.contains('='));
                if following_is_assignment {
                    output.replace_range(*start..*end, "");
                }
            }
        }
        return Ok(super::mangohud_setup::normalize_launch_option_spacing(
            &output,
        ));
    };
    let profile = profile.validate()?;
    let game_environment = take_game_environment(&mut output);
    let wrapper = wrapper.ok_or("Gamescope não está disponível neste launcher.")?;
    let tokens = shell_tokens(&output);
    let command_index = tokens
        .iter()
        .position(|(_, _, word)| word.eq_ignore_ascii_case("%command%"))
        .ok_or("Opções de lançamento Steam sem %command%.")?;
    let mut insert_at = tokens[command_index].0;
    if command_index > 0 {
        let previous = &tokens[command_index - 1];
        if previous.2.ends_with("/MangoHud/emberhud") || previous.2 == "mangohud" {
            insert_at = previous.0;
        }
    }
    output.insert_str(insert_at, &format!("{wrapper} {} ", profile.arguments()));
    if !game_environment.is_empty() {
        let tokens = shell_tokens(&output);
        if let Some((_, end, _)) = tokens.iter().find(|(_, _, word)| word == "--") {
            let child_env_end = tokens
                .iter()
                .find(|(start, _, _)| *start > *end)
                .filter(|(_, _, word)| word == "env")
                .map(|(_, env_end, _)| *env_end);
            if let Some(env_end) = child_env_end {
                output.insert_str(env_end, &format!(" {}", game_environment.join(" ")));
            } else {
                output.insert_str(*end, &format!(" env {}", game_environment.join(" ")));
            }
        }
    }
    Ok(super::mangohud_setup::normalize_launch_option_spacing(
        &output,
    ))
}

/// Dead by Daylight (Unreal Engine) otherwise sees Gamescope's output mode in
/// its graphics menu. Keep its own resolution arguments in sync with the
/// Gamescope render size so the game UI and the actual render target agree.
/// These arguments are managed only for DBD; other games use Gamescope's
/// virtual display behavior and may have engine-specific resolution controls.
pub fn transform_steam_game_resolution(
    options: &str,
    app_id: &str,
    resolution: Option<GameResolution>,
) -> Result<String, String> {
    const DEAD_BY_DAYLIGHT_APP_ID: &str = "381210";
    if app_id != DEAD_BY_DAYLIGHT_APP_ID {
        return Ok(options.to_owned());
    }

    let tokens = shell_tokens(options);
    let command_index = tokens
        .iter()
        .position(|(_, _, word)| word.eq_ignore_ascii_case("%command%"))
        .ok_or("Opções de lançamento Steam sem %command%.")?;
    let mut output = options.to_owned();
    let mut ranges = Vec::new();
    let mut cursor = command_index + 1;
    while cursor < tokens.len() {
        let (start, end, word) = &tokens[cursor];
        let lower = word.to_ascii_lowercase();
        if lower == "-resx" || lower == "-resy" {
            ranges.push((*start, *end));
            if tokens
                .get(cursor + 1)
                .is_some_and(|(_, _, value)| !value.starts_with('-'))
            {
                ranges.push((tokens[cursor + 1].0, tokens[cursor + 1].1));
                cursor += 1;
            }
        } else if lower.starts_with("-resx=") || lower.starts_with("-resy=") || lower == "-forceres"
        {
            ranges.push((*start, *end));
        }
        cursor += 1;
    }
    for (start, end) in ranges.into_iter().rev() {
        output.replace_range(start..end, "");
    }
    output = super::mangohud_setup::normalize_launch_option_spacing(&output);

    if let Some(resolution) = resolution {
        let tokens = shell_tokens(&output);
        let has_fullscreen = tokens
            .iter()
            .any(|(_, _, word)| word.eq_ignore_ascii_case("-fullscreen"));
        let fullscreen = if has_fullscreen { "" } else { " -Fullscreen" };
        output.push_str(&format!(
            " -ResX={} -ResY={}{} -ForceRes",
            resolution.game_width, resolution.game_height, fullscreen
        ));
    }

    Ok(super::mangohud_setup::normalize_launch_option_spacing(
        &output,
    ))
}

pub fn read_heroic(settings: &Value) -> Option<GameResolution> {
    read_heroic_profile(settings).map(|profile| profile.resolution)
}

pub fn read_heroic_profile(settings: &Value) -> Option<GamescopeProfile> {
    let entries = settings.get("wrapperOptions")?.as_array()?;
    let entry = entries.iter().find(|entry| {
        entry
            .get("exe")
            .and_then(Value::as_str)
            .is_some_and(is_managed_wrapper)
    })?;
    let args = entry.get("args")?.as_str()?;
    read_steam_profile(&format!("/MangoHud/{WRAPPER_NAME} {args}"))
}

pub fn update_heroic(
    settings: &mut serde_json::Map<String, Value>,
    resolution: Option<GameResolution>,
    wrapper: Option<&str>,
) -> Result<(), String> {
    update_heroic_profile(
        settings,
        resolution.map(|resolution| GamescopeProfile {
            resolution,
            options: GamescopeOptions::default(),
            output_auto: false,
        }),
        wrapper,
    )
}

pub fn update_heroic_profile(
    settings: &mut serde_json::Map<String, Value>,
    profile: Option<GamescopeProfile>,
    wrapper: Option<&str>,
) -> Result<(), String> {
    let entries = settings
        .entry("wrapperOptions")
        .or_insert_with(|| Value::Array(Vec::new()))
        .as_array_mut()
        .ok_or("wrapperOptions Heroic não é uma lista.")?;
    entries.retain(|entry| {
        !entry
            .get("exe")
            .and_then(Value::as_str)
            .is_some_and(is_managed_wrapper)
    });
    if let Some(profile) = profile {
        let wrapper = wrapper.ok_or("Gamescope não está disponível neste launcher.")?;
        entries.insert(
            0,
            json!({"exe": wrapper, "args": profile.validate()?.arguments()}),
        );
    }
    Ok(())
}

pub(super) fn launcher_config_dir(home: &Path, launcher: &str, flatpak: bool) -> PathBuf {
    if !flatpak {
        return home.join(".config/MangoHud");
    }
    match launcher {
        // `config` is Flatpak's XDG_CONFIG_HOME for Steam. It may be a symlink
        // to `.config` on existing installs, but must not rely on that alias.
        "com.valvesoftware.Steam" => home.join(".var/app/com.valvesoftware.Steam/config/MangoHud"),
        _ => home.join(".var/app/com.heroicgameslauncher.hgl/config/MangoHud"),
    }
}

/// Copies the versioned Gamescope payload from the Adrenalina Flatpak into the
/// launcher's private configuration. This is run only after the user enables a
/// resolution profile, on a worker thread.
pub fn ensure_bundle(home: &Path, launcher: &str, flatpak: bool) -> Result<String, String> {
    if !flatpak {
        let output = if launcher == "com.valvesoftware.Steam" {
            super::mangohud_setup::native_steam_program("gamescope", &["--version"])
        } else {
            super::mangohud_setup::host_program("gamescope", &["--version"])
        }
        .map_err(|error| {
            format!("Instale o Gamescope da sua distribuição para este launcher nativo: {error}")
        })?;
        if !output.status.success() {
            return Err(format!(
                "Gamescope do sistema não pôde iniciar: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        let directory = launcher_config_dir(home, launcher, false);
        fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
        let script = directory.join(format!("{WRAPPER_NAME}-native"));
        if script.exists() {
            let existing = fs::read(&script).map_err(|error| error.to_string())?;
            if existing != NATIVE_WRAPPER {
                let previous_mutter_wrapper = String::from_utf8_lossy(NATIVE_WRAPPER).replace(
                    "org.gnome.Mutter.DisplayConfig",
                    "org.freedesktop.Mutter.DisplayConfig",
                );
                if existing != PREVIOUS_NATIVE_WRAPPER
                    && existing != previous_mutter_wrapper.as_bytes()
                {
                    return Err(format!("{} já existe e foi preservado.", script.display()));
                }
                let timestamp = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos();
                let backup =
                    directory.join(format!("{WRAPPER_NAME}-native.backup-{timestamp}.bak"));
                fs::copy(&script, &backup).map_err(|error| {
                    format!("Falha ao salvar backup de {}: {error}", script.display())
                })?;
                let staging =
                    directory.join(format!(".{WRAPPER_NAME}-native-{}", std::process::id()));
                fs::write(&staging, NATIVE_WRAPPER)
                    .map_err(|error| format!("{}: {error}", staging.display()))?;
                fs::set_permissions(&staging, fs::Permissions::from_mode(0o755))
                    .map_err(|error| format!("{}: {error}", staging.display()))?;
                fs::rename(&staging, &script)
                    .map_err(|error| format!("{}: {error}", script.display()))?;
            }
        } else {
            fs::write(&script, NATIVE_WRAPPER).map_err(|error| error.to_string())?;
        }
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755))
            .map_err(|error| error.to_string())?;
        return Ok(if launcher == "com.valvesoftware.Steam" {
            format!("'{}'", script.display().to_string().replace('\'', "'\\''"))
        } else {
            script.display().to_string()
        });
    }
    super::mangohud_setup::check_bundled_runtime(launcher)?;
    let source = Path::new("/app/gamescope");
    if !source.join("bin/gamescope-brokey").is_file() {
        return Err("O pacote Adrenalina ainda não contém Gamescope; instale a versão atualizada do próprio Adrenalina.".into());
    }
    let config = launcher_config_dir(home, launcher, flatpak);
    fs::create_dir_all(&config).map_err(|error| format!("{}: {error}", config.display()))?;
    let destination = config.join(RUNTIME_NAME);
    if !destination.join("bin/gamescope-brokey").is_file() {
        if destination.exists() {
            return Err(format!(
                "{} está incompleto; remova apenas essa pasta do Adrenalina e tente novamente.",
                destination.display()
            ));
        }
        let staging = config.join(format!(".{RUNTIME_NAME}-{}", std::process::id()));
        fs::create_dir(&staging).map_err(|error| format!("{}: {error}", staging.display()))?;
        let result = Command::new("cp")
            .arg("-a")
            .arg(source.join("."))
            .arg(&staging)
            .output()
            .map_err(|error| format!("Falha ao copiar Gamescope: {error}"))?;
        if !result.status.success() {
            let _ = fs::remove_dir_all(&staging);
            return Err(format!(
                "Falha ao copiar Gamescope: {}",
                String::from_utf8_lossy(&result.stderr).trim()
            ));
        }
        fs::rename(&staging, &destination)
            .map_err(|error| format!("{}: {error}", destination.display()))?;
    }
    // Older bundles may already contain Gamescope but predate the bundled
    // D-Bus helpers. Add only missing files so an update does not replace
    // existing user data in the launcher directory.
    for (relative, mode) in [
        ("bin/dbus-run-session", 0o755),
        ("bin/dbus-update-activation-environment", 0o755),
        ("bin/dbus-daemon", 0o755),
        ("bin/xkbcomp", 0o755),
        ("bin/ember-inotify-wait", 0o755),
        ("lib/libapparmor.so.1", 0o644),
        ("lib/libstdc++.so.6", 0o755),
        ("lib/libgcc_s.so.1", 0o755),
        ("lib/libxkbcommon.so.0", 0o755),
        ("lib/libavif.so.16", 0o755),
        ("lib/libSvtAv1Enc.so.4", 0o755),
        ("lib/libaom.so.3", 0o755),
        ("lib/libdav1d.so.7", 0o755),
        ("lib/libpixman-1.so.0", 0o755),
        ("lib/libwayland-server.so.0", 0o755),
        ("lib/libepoxy.so.0", 0o755),
        ("lib/libnettle.so.9", 0o755),
        ("lib/libxkbfile.so.1", 0o755),
        ("lib/liblcms2.so.2", 0o755),
    ] {
        let source = source.join(relative);
        let target = destination.join(relative);
        if !target.exists() && source.is_file() {
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)
                    .map_err(|error| format!("{}: {error}", parent.display()))?;
            }
            fs::copy(&source, &target).map_err(|error| format!("{}: {error}", target.display()))?;
            fs::set_permissions(&target, fs::Permissions::from_mode(mode))
                .map_err(|error| format!("{}: {error}", target.display()))?;
        }
    }
    let script = config.join(WRAPPER_NAME);
    if script.exists() {
        let existing = fs::read(&script).map_err(|error| error.to_string())?;
        if existing != WRAPPER {
            let timestamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos();
            let backup = config.join(format!("{WRAPPER_NAME}.backup-{timestamp}.bak"));
            fs::copy(&script, &backup).map_err(|error| {
                format!("Falha ao salvar backup de {}: {error}", script.display())
            })?;
            let staging = config.join(format!(".{WRAPPER_NAME}-{}", std::process::id()));
            fs::write(&staging, WRAPPER)
                .map_err(|error| format!("{}: {error}", staging.display()))?;
            fs::set_permissions(&staging, fs::Permissions::from_mode(0o755))
                .map_err(|error| format!("{}: {error}", staging.display()))?;
            fs::rename(&staging, &script)
                .map_err(|error| format!("{}: {error}", script.display()))?;
        }
    } else {
        fs::write(&script, WRAPPER).map_err(|error| format!("{}: {error}", script.display()))?;
    }
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755))
        .map_err(|error| format!("{}: {error}", script.display()))?;
    if flatpak && launcher == "com.valvesoftware.Steam" {
        Ok(format!("\"$XDG_CONFIG_HOME/MangoHud/{WRAPPER_NAME}\""))
    } else if launcher == "com.valvesoftware.Steam" {
        Ok(format!("\"{}\"", script.display()))
    } else {
        Ok(script.display().to_string())
    }
}

/// Installs the host-side session launcher and returns its path. The launcher
/// uses the Gamescope runtime copied from this app, so no separate app or
/// system package is required.
fn ensure_steam_session_launcher(home: &Path) -> Result<PathBuf, String> {
    let config = launcher_config_dir(home, "com.valvesoftware.Steam", true);
    ensure_bundle(home, "com.valvesoftware.Steam", true)?;
    let script = config.join(STEAM_SESSION_NAME);
    if script.exists() {
        let existing = fs::read(&script).map_err(|error| error.to_string())?;
        if existing != STEAM_SESSION {
            let timestamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos();
            let backup = config.join(format!("{STEAM_SESSION_NAME}.backup-{timestamp}.bak"));
            fs::copy(&script, &backup).map_err(|error| {
                format!("Falha ao salvar backup de {}: {error}", script.display())
            })?;
            let staging = config.join(format!(".{STEAM_SESSION_NAME}-{}", std::process::id()));
            fs::write(&staging, STEAM_SESSION)
                .map_err(|error| format!("{}: {error}", staging.display()))?;
            fs::set_permissions(&staging, fs::Permissions::from_mode(0o755))
                .map_err(|error| format!("{}: {error}", staging.display()))?;
            fs::rename(&staging, &script)
                .map_err(|error| format!("{}: {error}", script.display()))?;
        }
    } else {
        fs::write(&script, STEAM_SESSION)
            .map_err(|error| format!("{}: {error}", script.display()))?;
    }
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755))
        .map_err(|error| format!("{}: {error}", script.display()))?;
    Ok(script)
}

/// Checks host prerequisites and installs/updates the private session launcher.
/// The launcher asks the user to close an existing Steam client and aborts if
/// it remains open; this function never terminates Steam itself.
pub fn prepare_steam_session(home: &Path) -> Result<PathBuf, String> {
    let script = ensure_steam_session_launcher(home)?;
    let config = launcher_config_dir(home, "com.valvesoftware.Steam", true);
    let runtime = config.join(RUNTIME_NAME);
    let flatpak_check = Command::new("flatpak-spawn")
        .args(["--host", "sh", "-c", "command -v flatpak >/dev/null 2>&1"])
        .output()
        .map_err(|error| format!("Não foi possível verificar o Flatpak no host: {error}"))?;
    if !flatpak_check.status.success() {
        return Err("O comando flatpak não está disponível no host.".into());
    }
    let steam_app = Command::new("flatpak-spawn")
        .args([
            "--host",
            "flatpak",
            "info",
            "--show-ref",
            "com.valvesoftware.Steam",
        ])
        .output()
        .map_err(|error| format!("Não foi possível verificar a Steam Flatpak: {error}"))?;
    if !steam_app.status.success() {
        return Err("A Steam Flatpak não está instalada para este usuário.".into());
    }
    let gamescope = Command::new("flatpak-spawn")
        .arg("--host")
        .arg(format!(
            "--env=LD_LIBRARY_PATH={}",
            runtime.join("lib").display()
        ))
        .arg(runtime.join("bin/gamescope-brokey"))
        .arg("--version")
        .output()
        .map_err(|error| format!("Não foi possível verificar o Gamescope no host: {error}"))?;
    if !gamescope.status.success() {
        let details = String::from_utf8_lossy(&gamescope.stderr).trim().to_owned();
        return Err(if details.is_empty() {
            "O Gamescope empacotado não conseguiu iniciar no host.".into()
        } else {
            format!("O Gamescope empacotado não conseguiu iniciar no host: {details}")
        });
    }
    Ok(script)
}

/// Launches one Steam game inside a private D-Bus session and the bundled
/// Gamescope. `flatpak-spawn --host` is intentional: D-Bus and the Steam
/// client must run in the host session so Flatpak's portal can inherit the
/// Gamescope DISPLAY through dbus-update-activation-environment.
pub fn launch_steam_game_in_gamescope(
    script: &Path,
    app_id: &str,
    profile: GamescopeProfile,
) -> Result<std::process::Child, String> {
    if app_id.is_empty() || !app_id.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err("Identificador Steam inválido para iniciar o jogo.".into());
    }
    let profile = profile.validate()?;
    let gamescope_arguments = steam_session_gamescope_arguments(profile)?;
    let child = Command::new("flatpak-spawn")
        .arg("--host")
        .arg(script)
        .arg(format!("steam://rungameid/{app_id}"))
        .arg(profile.resolution.output_width.to_string())
        .arg(profile.resolution.output_height.to_string())
        .args(gamescope_arguments)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|error| format!("Não foi possível iniciar a sessão Gamescope no host: {error}"))?;
    Ok(child)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_temp_root(name: &str) -> PathBuf {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system clock should be after Unix epoch")
            .as_nanos();
        std::env::temp_dir().join(format!(
            "ember-gamescope-{name}-{}-{nonce}",
            std::process::id()
        ))
    }

    #[test]
    fn gamescope_can_apply_fullscreen_and_cursor_capture_at_native_resolution() {
        let profile = configured_gamescope_profile(
            true,
            GameResolution {
                game_width: 1920,
                game_height: 1080,
                output_width: 1920,
                output_height: 1080,
            },
            GamescopeOptions {
                force_grab_cursor: true,
                ..GamescopeOptions::default()
            },
            true,
        )
        .expect("enabled Gamescope profile should be kept at native resolution");

        assert!(!profile.resolution.uses_fsr());
        let args = profile.arguments();
        assert!(args.contains("-f"));
        assert!(args.contains("--force-grab-cursor"));
        assert!(args.ends_with("--"));
    }

    #[test]
    fn disabling_gamescope_omits_profile_even_for_a_scaled_preset() {
        assert!(
            configured_gamescope_profile(
                false,
                GameResolution {
                    game_width: 1280,
                    game_height: 720,
                    output_width: 1920,
                    output_height: 1080,
                },
                GamescopeOptions::default(),
                true,
            )
            .is_none()
        );
    }

    #[test]
    fn steam_resolution_round_trip_preserves_other_options() {
        let config = GameResolution {
            game_width: 1280,
            game_height: 720,
            output_width: 1920,
            output_height: 1080,
        };
        let original = "MANGOHUD=1 \"$XDG_CONFIG_HOME/MangoHud/emberhud\" %command% -novid";
        let enabled = transform_steam(
            original,
            Some(config),
            Some("\"$XDG_CONFIG_HOME/MangoHud/embergamescope-v1\""),
        )
        .unwrap();
        assert_eq!(read_steam(&enabled), Some(config));
        assert!(enabled.contains("-F fsr"));
        assert_eq!(
            transform_steam(&enabled, None, None)
                .unwrap()
                .split_whitespace()
                .collect::<Vec<_>>(),
            original.split_whitespace().collect::<Vec<_>>()
        );
    }

    #[test]
    fn supersampling_omits_fsr() {
        let config = GameResolution {
            game_width: 2880,
            game_height: 1620,
            output_width: 1920,
            output_height: 1080,
        };
        let enabled = transform_steam(
            "%command%",
            Some(config),
            Some("\"$XDG_CONFIG_HOME/MangoHud/embergamescope-v1\""),
        )
        .unwrap();
        assert_eq!(read_steam(&enabled), Some(config));
        assert!(!enabled.contains("-F fsr"));
    }

    #[test]
    fn gamescope_profile_round_trips_new_arguments_and_runtime_output() {
        let profile = GamescopeProfile {
            resolution: GameResolution {
                game_width: 1920,
                game_height: 1080,
                output_width: 2560,
                output_height: 1440,
            },
            options: GamescopeOptions {
                backend: GamescopeBackend::Wayland,
                window_mode: GamescopeWindowMode::Borderless,
                force_grab_cursor: true,
                grab_keyboard: true,
                force_windows_fullscreen: true,
                scaler: GamescopeScaler::Fit,
                display_index: Some(1),
                refresh_rate: Some(144),
                adaptive_sync: true,
            },
            output_auto: true,
        };
        let launch_options = transform_steam_profile(
            "%command% --novid",
            Some(profile),
            Some("\"$XDG_CONFIG_HOME/MangoHud/embergamescope-v1\""),
        )
        .unwrap();
        assert!(launch_options.contains(
            "-w 1920 -h 1080 -W auto -H auto --ember-output-fallback 2560x1440 -b --backend wayland --force-grab-cursor --grab --force-windows-fullscreen -S fit --display-index 1 -r 144 --adaptive-sync -F fsr --"
        ));
        assert_eq!(read_steam_profile(&launch_options), Some(profile));
    }

    #[test]
    fn native_resolution_steam_profile_keeps_fullscreen_cursor_capture_and_game_layers() {
        let profile = configured_gamescope_profile(
            true,
            GameResolution {
                game_width: 1920,
                game_height: 1080,
                output_width: 1920,
                output_height: 1080,
            },
            GamescopeOptions {
                window_mode: GamescopeWindowMode::Fullscreen,
                force_grab_cursor: true,
                ..GamescopeOptions::default()
            },
            false,
        )
        .expect("Gamescope should stay enabled at native resolution");
        let original = concat!(
            "MANGOHUD=1 ENABLE_VKBASALT=1 ",
            "\"$XDG_CONFIG_HOME/MangoHud/emberhud\" %command%"
        );

        let launch_options = transform_steam_profile(
            original,
            Some(profile),
            Some("\"$XDG_CONFIG_HOME/MangoHud/embergamescope-v1\""),
        )
        .expect("native Gamescope launch options should be generated");

        assert!(launch_options.contains("-w 1920 -h 1080 -W 1920 -H 1080 -f"));
        assert!(launch_options.contains("--force-grab-cursor --"));
        assert!(launch_options.contains("env MANGOHUD=1 ENABLE_VKBASALT=1"));
        assert!(!launch_options.contains("-F fsr"));
        assert_eq!(read_steam_profile(&launch_options), Some(profile));
    }

    #[test]
    fn gamescope_defaults_to_fullscreen_cursor_capture() {
        let profile = GamescopeProfile::default();
        assert_eq!(profile.options.window_mode, GamescopeWindowMode::Fullscreen);
        assert!(profile.options.force_grab_cursor);
        assert!(profile.arguments().contains("--force-grab-cursor"));
    }

    #[test]
    fn old_gamescope_profile_json_uses_defaults_for_new_fields() {
        let profile = GamescopeProfile::decode(
            r#"{"resolution":{"game_width":1280,"game_height":720,"output_width":1920,"output_height":1080},"output_auto":false}"#,
        )
        .expect("legacy profile should remain readable");
        assert_eq!(profile.options, GamescopeOptions::default());
        assert!(!profile.output_auto);
    }

    #[test]
    fn steam_flatpak_environment_is_scoped_to_the_game_under_gamescope() {
        let options = concat!(
            "MANGOHUD=1 MANGOHUD_CONFIG=autostart_log=1,output_folder=/home/test/mangologs ",
            "MANGOHUD_CONFIGFILE=\"$XDG_CONFIG_HOME/MangoHud/Adrenalina/Cyberpunk 2077 (1091500).conf\" ",
            "ENABLE_VKBASALT=1 VKBASALT_CONFIG_FILE=/home/test/vkBasalt.conf ",
            "\"$XDG_CONFIG_HOME/MangoHud/emberhud\" %command%"
        );
        let wrapper = "\"$XDG_CONFIG_HOME/MangoHud/embergamescope-v1\"";
        let enabled = transform_steam(
            options,
            Some(GameResolution {
                game_width: 1920,
                game_height: 1080,
                output_width: 3840,
                output_height: 2160,
            }),
            Some(wrapper),
        )
        .unwrap();

        assert!(enabled.starts_with(wrapper));
        assert!(!enabled.starts_with("MANGOHUD="));
        assert!(enabled.contains(
            "-- env MANGOHUD=1 MANGOHUD_CONFIG=autostart_log=1,output_folder=/home/test/mangologs MANGOHUD_CONFIGFILE=\"$XDG_CONFIG_HOME/MangoHud/Adrenalina/Cyberpunk 2077 (1091500).conf\" ENABLE_VKBASALT=1 VKBASALT_CONFIG_FILE=/home/test/vkBasalt.conf"
        ));
        assert!(!enabled.contains("-- env env "));
    }

    #[test]
    fn reapplying_gamescope_replaces_managed_game_environment_once() {
        let wrapper = "\"$XDG_CONFIG_HOME/MangoHud/embergamescope-v1\"";
        let config = GameResolution {
            game_width: 1280,
            game_height: 720,
            output_width: 1920,
            output_height: 1080,
        };
        let first = transform_steam(
            "MANGOHUD=1 ENABLE_VKBASALT=1 \"$XDG_CONFIG_HOME/MangoHud/emberhud\" %command%",
            Some(config),
            Some(wrapper),
        )
        .unwrap();
        let second = transform_steam(&first, Some(config), Some(wrapper)).unwrap();
        assert_eq!(second.matches("embergamescope-v1").count(), 1);
        assert_eq!(
            second.matches("env MANGOHUD=1 ENABLE_VKBASALT=1").count(),
            1
        );
        assert!(!second.contains("-- env env"));
    }

    #[test]
    fn native_mode_removes_legacy_resolution_hint_and_gamescope_wrapper() {
        let original = concat!(
            "EMBERGPU_GAMESCOPE=1280x720:1920x1080 ",
            "EMBERGPU_GAMESCOPE=1280x720:1920x1080 env ",
            "\"$XDG_CONFIG_HOME/MangoHud/embergamescope-v1\" ",
            "-w 3840 -h 2160 -W 1920 -H 1080 -f -- ",
            "env MANGOHUD=1 \"$XDG_CONFIG_HOME/MangoHud/emberhud\" %command%"
        );
        let native = transform_steam(original, None, None).unwrap();

        assert!(!native.contains("EMBERGPU_GAMESCOPE="));
        assert!(!native.contains("embergamescope-v1"));
        assert!(!native.contains("-w 3840"));
        assert!(native.contains("MANGOHUD=1"));
        assert!(native.contains("emberhud"));
        assert!(native.contains("%command%"));
        assert!(!native.contains("env env"));
    }

    #[test]
    fn steam_session_gamescope_uses_selected_output_resolution() {
        let profile = GamescopeProfile {
            resolution: GameResolution {
                game_width: 1920,
                game_height: 1080,
                output_width: 1920,
                output_height: 1080,
            },
            options: GamescopeOptions::default(),
            output_auto: false,
        };
        assert_eq!(
            steam_session_gamescope_arguments(profile).unwrap(),
            [
                "-w", "1920", "-h", "1080", "-W", "1920", "-H", "1080", "-f", "--force-grab-cursor",
            ]
        );
        let launcher = String::from_utf8_lossy(STEAM_SESSION);
        assert!(launcher.contains("gamescope_args=(\"$@\")"));
        assert!(launcher.contains("\"${gamescope_args[@]}\" -- sh -c"));
        assert!(
            launcher.contains(
                "dbus-update-activation-environment \\\n        DBUS_SESSION_BUS_ADDRESS"
            )
        );
        assert!(!launcher.contains("dbus-update-activation-environment --systemd"));
        assert!(launcher.contains("EMBERGPU_STEAM_CLOSE_TIMEOUT"));
        assert!(launcher.contains("Steam continuou aberta"));
    }

    #[test]
    fn full_steam_marker_skips_nested_per_game_gamescope() {
        use std::os::unix::fs::PermissionsExt;

        let root = std::env::temp_dir().join(format!(
            "ember-steam-nested-gamescope-{}",
            std::process::id()
        ));
        let config = root.join("config/MangoHud");
        fs::create_dir_all(&config).unwrap();
        let wrapper = config.join(WRAPPER_NAME);
        fs::write(&wrapper, WRAPPER).unwrap();
        fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).unwrap();

        let output = Command::new("/bin/bash")
            .arg(&wrapper)
            .args(["--", "/bin/sh", "-c", "printf 'game-command-ran'"])
            .env("ADRENALINA_GAMESCOPE_SESSION", "1")
            .env("HOME", &root)
            .output()
            .unwrap();

        assert!(output.status.success());
        assert_eq!(String::from_utf8_lossy(&output.stdout), "game-command-ran");
        let log = fs::read_to_string(config.join("embergamescope-launch.log")).unwrap();
        assert!(log.contains("evitando um compositor aninhado"));
        assert!(!log.contains("iniciando Gamescope pelo launcher do jogo"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn steam_session_gamescope_uses_the_complete_validated_profile() {
        let profile = GamescopeProfile {
            resolution: GameResolution {
                game_width: 1280,
                game_height: 720,
                output_width: 2560,
                output_height: 1440,
            },
            options: GamescopeOptions {
                backend: GamescopeBackend::Wayland,
                window_mode: GamescopeWindowMode::Borderless,
                force_grab_cursor: true,
                grab_keyboard: true,
                force_windows_fullscreen: true,
                scaler: GamescopeScaler::Fit,
                display_index: Some(1),
                refresh_rate: Some(144),
                adaptive_sync: true,
            },
            output_auto: true,
        };
        assert_eq!(
            steam_session_gamescope_arguments(profile).unwrap(),
            [
                "-w",
                "1280",
                "-h",
                "720",
                "-W",
                "auto",
                "-H",
                "auto",
                "--ember-output-fallback",
                "2560x1440",
                "-b",
                "--backend",
                "wayland",
                "--force-grab-cursor",
                "--grab",
                "--force-windows-fullscreen",
                "-S",
                "fit",
                "--display-index",
                "1",
                "-r",
                "144",
                "--adaptive-sync",
                "-F",
                "fsr",
            ]
        );
    }

    #[test]
    fn gamescope_windowed_mode_does_not_request_fullscreen() {
        let profile = GamescopeProfile {
            resolution: GameResolution {
                game_width: 1280,
                game_height: 720,
                output_width: 1920,
                output_height: 1080,
            },
            options: GamescopeOptions {
                backend: GamescopeBackend::Sdl,
                window_mode: GamescopeWindowMode::Windowed,
                force_grab_cursor: true,
                display_index: Some(0),
                ..GamescopeOptions::default()
            },
            output_auto: true,
        };
        let args = profile.arguments();
        assert!(args.contains("-W auto -H auto"));
        assert!(args.contains("--backend sdl --force-grab-cursor --display-index 0"));
        assert!(!args.contains(" -f"));
        assert!(!args.contains(" -b"));
    }

    #[test]
    fn native_wrapper_logs_gamescope_run_and_rotates_bounded_log() {
        let wrapper = String::from_utf8_lossy(NATIVE_WRAPPER);
        assert!(wrapper.contains("5 * 1024 * 1024"));
        assert!(wrapper.contains("backend solicitado=$backend_requested"));
        assert!(wrapper.contains("saída resolvida em"));
        assert!(wrapper.contains("DISPLAY=${DISPLAY"));
        assert!(wrapper.contains("run_logged gamescope"));
        assert!(wrapper.contains("Gamescope encerrou com código $result"));
    }

    #[test]
    fn native_wrapper_resolves_automatic_output_for_selected_xrandr_monitor() {
        use std::os::unix::fs::PermissionsExt;

        let root = test_temp_root("native-output");
        let fake_bin = root.join("bin");
        fs::create_dir_all(&fake_bin).unwrap();
        let write_executable = |path: &Path, source: &str| {
            fs::write(path, source).unwrap();
            fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
        };
        write_executable(
            &fake_bin.join("xrandr"),
            "#!/bin/sh\ncat <<'EOF'\nScreen 0: minimum 320 x 200, current 4480 x 1440, maximum 16384 x 16384\nHDMI-1 connected primary 1920x1080+0+0 (normal)\nDP-1 connected 2560x1440+1920+0 (normal)\nEOF\n",
        );
        write_executable(
            &fake_bin.join("gamescope"),
            "#!/bin/sh\nif [ \"${1-}\" = --version ]; then echo 'Gamescope test'; exit 0; fi\nprintf 'SDL_VIDEODRIVER=%s\\n' \"${SDL_VIDEODRIVER-unset}\" > \"$GAMESCOPE_CAPTURE\"\nprintf '%s ' \"$@\" >> \"$GAMESCOPE_CAPTURE\"\nwhile [ \"$#\" -gt 0 ] && [ \"$1\" != -- ]; do shift; done\n[ \"$#\" -gt 0 ] && shift\nexec \"$@\"\n",
        );
        let wrapper = root.join("embergamescope-native");
        fs::write(&wrapper, NATIVE_WRAPPER).unwrap();
        fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).unwrap();
        let capture = root.join("gamescope-arguments");

        let output = Command::new(&wrapper)
            .args([
                "-w",
                "1280",
                "-h",
                "720",
                "-W",
                "auto",
                "-H",
                "auto",
                "--ember-output-fallback",
                "1920x1080",
                "--backend",
                "sdl",
                "--display-index",
                "1",
                "-f",
                "--",
                "/bin/echo",
                "game-started",
            ])
            .env("PATH", format!("{}:/usr/bin:/bin", fake_bin.display()))
            .env("DISPLAY", ":77")
            .env("XDG_SESSION_TYPE", "wayland")
            .env("GAMESCOPE_CAPTURE", &capture)
            .output()
            .unwrap();

        assert!(output.status.success());
        assert!(
            String::from_utf8_lossy(&output.stdout)
                .trim_end()
                .ends_with("game-started")
        );
        let arguments = fs::read_to_string(capture).unwrap();
        assert!(arguments.contains("SDL_VIDEODRIVER=x11"));
        assert!(arguments.contains("-W 2560 -H 1440"));
        assert!(arguments.contains("--display-index 1"));
        assert!(arguments.contains("--backend sdl"));
        assert!(!arguments.contains("--ember-output-fallback"));
        assert!(!arguments.contains("auto"));
        let log = fs::read_to_string(root.join("embergamescope-launch.log")).unwrap();
        assert!(log.contains("saída ao vivo=2560x1440"));
        assert!(log.contains("backend=sdl"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn steam_flatpak_wrapper_runs_gamescope_inside_flatpak() {
        use std::os::unix::fs::PermissionsExt;

        let root = test_temp_root("flatpak");
        let bin = root.join(RUNTIME_NAME).join("bin");
        fs::create_dir_all(&bin).unwrap();
        let gamescope = bin.join("gamescope-brokey");
        fs::write(
            &gamescope,
            "#!/bin/sh\nprintf '%s\\n' \"$*\" > \"$GAMESCOPE_ARGS_FILE\"\nwhile [ \"$#\" -gt 0 ] && [ \"$1\" != -- ]; do shift; done\n[ \"$#\" -gt 0 ] && shift\nexec \"$@\"\n",
        )
        .unwrap();
        fs::set_permissions(&gamescope, fs::Permissions::from_mode(0o755)).unwrap();
        let wrapper = root.join(WRAPPER_NAME);
        fs::write(&wrapper, WRAPPER).unwrap();
        fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).unwrap();
        let args_file = root.join("gamescope-args");

        let output = Command::new(&wrapper)
            .args([
                "-w",
                "15360",
                "-h",
                "8640",
                "-W",
                "1920",
                "-H",
                "1080",
                "-f",
                "--",
                "/bin/echo",
                "game-started",
            ])
            .env("FLATPAK_ID", "com.valvesoftware.Steam")
            .env("GAMESCOPE_ARGS_FILE", &args_file)
            .output()
            .unwrap();

        assert!(output.status.success());
        assert!(
            String::from_utf8_lossy(&output.stdout)
                .trim_end()
                .ends_with("game-started")
        );
        let args = fs::read_to_string(args_file).unwrap();
        assert!(args.contains("-w 15360 -h 8640 -W 1920 -H 1080 -f --"));
        assert!(
            fs::read_to_string(root.join("embergamescope-launch.log"))
                .unwrap()
                .contains("iniciando Gamescope pelo launcher do jogo")
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn steam_flatpak_wrapper_launches_once_without_gamescope_for_unknown_runtime() {
        use std::os::unix::fs::PermissionsExt;

        let root = test_temp_root("unknown-runtime");
        let config = root.join("config/MangoHud");
        let runtime_bin = config.join(RUNTIME_NAME).join("bin");
        let unknown_runtime = root.join("pressure-vessel/changed-entry-point");
        fs::create_dir_all(&runtime_bin).unwrap();
        fs::create_dir_all(unknown_runtime.parent().unwrap()).unwrap();
        let write_executable = |path: &Path, source: &str| {
            fs::write(path, source).unwrap();
            fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
        };
        write_executable(
            &runtime_bin.join("gamescope-brokey"),
            "#!/bin/sh\n[ \"${1-}\" != --version ] || { echo 'Gamescope test'; exit 0; }\nexit 99\n",
        );
        let marker = root.join("game-started-without-gamescope");
        write_executable(
            &unknown_runtime,
            &format!(
                "#!/bin/sh\nprintf started > '{}'\nprintf 'fallback-started\\n'\n",
                marker.display()
            ),
        );
        let wrapper = config.join(WRAPPER_NAME);
        write_executable(&wrapper, std::str::from_utf8(WRAPPER).unwrap());

        let output = Command::new(&wrapper)
            .args([
                "-w", "1280", "-h", "720", "-W", "1920", "-H", "1080", "-f", "--",
            ])
            .arg(&unknown_runtime)
            .env("FLATPAK_ID", "com.valvesoftware.Steam")
            .env("PATH", "/usr/bin:/bin")
            .output()
            .unwrap();

        assert!(output.status.success());
        assert_eq!(
            String::from_utf8_lossy(&output.stdout).trim(),
            "fallback-started"
        );
        assert!(marker.is_file());
        let log = fs::read_to_string(config.join("embergamescope-launch.log")).unwrap();
        assert!(log.contains("formato do Steam Runtime não reconhecido"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn steam_pressure_vessel_runs_gamescope_around_game_inside_runtime() {
        use std::os::unix::fs::PermissionsExt;

        let root = test_temp_root("pressure-vessel");
        let bin = root.join(RUNTIME_NAME).join("bin");
        let mango_bin = root.join("embermangohud-runtime-v0.8.4-multiarch/bin");
        fs::create_dir_all(&bin).unwrap();
        fs::create_dir_all(&mango_bin).unwrap();
        fs::create_dir_all(root.join("var/tmp-generated/usr/bin")).unwrap();
        let write_executable = |path: &Path, source: &str| {
            fs::write(path, source).unwrap();
            fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
        };
        let args_file = root.join("gamescope-args");
        let helper = root.join("config/MangoHud/emberhud");
        fs::create_dir_all(helper.parent().unwrap()).unwrap();
        write_executable(
            &bin.join("gamescope-brokey"),
            "#!/bin/bash\nif [[ \" $* \" == *\" --mangoapp \"* ]]; then mangoapp; fi\nprintf 'env:%s:%s:%s\\n%s\\nVK_ICD_FILENAMES=%s\\n' \"${MANGOHUD-unset}\" \"${MANGOHUD_CONFIG-unset}\" \"${ENABLE_VKBASALT-unset}\" \"$*\" \"${VK_ICD_FILENAMES-unset}\" > \"$GAMESCOPE_ARGS_FILE\"\nwhile (($#)) && [[ $1 != -- ]]; do shift; done\nshift\nexec \"$@\"\n",
        );
        write_executable(&bin.join("xkbcomp"), "#!/bin/sh\nexit 0\n");
        write_executable(
            &bin.join("ember-inotify-wait"),
            "#!/bin/sh\nfor path in \"$1\"/var/tmp-*/usr/bin; do [ -d \"$path\" ] && exit 0; done\nexit 1\n",
        );
        write_executable(
            &mango_bin.join("mangoapp"),
            "#!/bin/sh\nprintf '%s\\n' \"$LD_LIBRARY_PATH\" > \"$MANGOAPP_LD_FILE\"\nexit 0\n",
        );
        write_executable(&helper, "#!/bin/sh\nexec \"$@\"\n");
        let steam_wrapper = root.join("steam-launch-wrapper");
        write_executable(
            &steam_wrapper,
            "#!/bin/sh\nwhile [ \"$#\" -gt 0 ] && [ \"$1\" != -- ]; do shift; done\nshift\nexec \"$@\"\n",
        );
        let entry = root.join("_v2-entry-point");
        write_executable(
            &entry,
            "#!/bin/sh\nmkdir -p \"$PV_RUNTIME_ROOT/var/tmp-generated/usr/bin\"\nsleep 0.5\nwhile [ \"$#\" -gt 0 ] && [ \"$1\" != -- ]; do shift; done\nshift\nexec \"$@\"\n",
        );
        let wrapper = root.join(WRAPPER_NAME);
        fs::write(&wrapper, WRAPPER).unwrap();
        fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).unwrap();

        let output = Command::new(&wrapper)
            .args([
                "-w",
                "3840",
                "-h",
                "2160",
                "-W",
                "1920",
                "-H",
                "1080",
                "-f",
                "--",
                "env",
                "ENABLE_VKBASALT=1",
                "VKBASALT_CONFIG_FILE=/tmp/vkBasalt.conf",
                helper.to_str().unwrap(),
            ])
            .arg(&steam_wrapper)
            .args(["--"])
            .arg(&entry)
            .args(["--verb=waitforexitandrun", "--", "/bin/sh", "-c"])
            .arg("printf 'game:%s:%s:%s:%s:%s:%s\\n' \"$DISPLAY\" \"$PROTON_ENABLE_WAYLAND\" \"$MANGOHUD\" \"$MANGOHUD_CONFIG\" \"$ENABLE_VKBASALT\" \"$VKBASALT_CONFIG_FILE\"")
            .env("FLATPAK_ID", "com.valvesoftware.Steam")
            .env("PV_RUNTIME_ROOT", &root)
            .env("GAMESCOPE_ARGS_FILE", &args_file)
            .env("MANGOAPP_LD_FILE", root.join("mangoapp-ld-library-path"))
            .env("MANGOHUD", "1")
            .env("MANGOHUD_CONFIG", "autostart_log=1,output_folder=/tmp/mangologs")
            .env(
                "VK_DRIVER_FILES",
                "/usr/lib/pressure-vessel/overrides/share/vulkan/icd.d/radeon_icd.x86_64.json",
            )
            .output()
            .unwrap();

        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            String::from_utf8_lossy(&output.stdout)
                .trim_end()
                .ends_with("game::0:0::1:/tmp/vkBasalt.conf")
        );
        let args = fs::read_to_string(args_file).unwrap();
        assert!(args.contains("-w 3840 -h 2160 -W 1920 -H 1080 -f --mangoapp --"));
        assert!(args.starts_with("env:0:autostart_log=1,output_folder=/tmp/mangologs:unset\n"));
        let mangoapp_ld_library_path =
            fs::read_to_string(root.join("mangoapp-ld-library-path")).unwrap();
        assert!(
            mangoapp_ld_library_path.contains(
                &root
                    .join("embermangohud-runtime-v0.8.4-multiarch/lib/x86_64-linux-gnu")
                    .display()
                    .to_string()
            )
        );
        assert!(args.contains("VK_ICD_FILENAMES=/usr/lib/pressure-vessel/overrides/share/vulkan/icd.d/radeon_icd.x86_64.json"));
        assert!(
            fs::read_to_string(root.join("embergamescope-launch.log"))
                .unwrap()
                .contains("Gamescope dentro do Steam Runtime")
        );
        assert!(root.join("var/tmp-generated/usr/bin/xkbcomp").is_file());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn missing_mangoapp_does_not_prevent_the_game_from_starting() {
        use std::os::unix::fs::PermissionsExt;

        let root = test_temp_root("missing-mangoapp");
        let bin = root.join(RUNTIME_NAME).join("bin");
        fs::create_dir_all(&bin).unwrap();
        let write_executable = |path: &Path, source: &str| {
            fs::write(path, source).unwrap();
            fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
        };
        let args_file = root.join("gamescope-args");
        write_executable(
            &bin.join("gamescope-brokey"),
            "#!/bin/bash\nprintf '%s\\n' \"$*\" > \"$GAMESCOPE_ARGS_FILE\"\nwhile (($#)) && [[ $1 != -- ]]; do shift; done\nshift\nexec \"$@\"\n",
        );
        let wrapper = root.join(WRAPPER_NAME);
        fs::write(&wrapper, WRAPPER).unwrap();
        fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).unwrap();

        let output = Command::new(&wrapper)
            .args([
                "-w",
                "1280",
                "-h",
                "720",
                "-W",
                "1920",
                "-H",
                "1080",
                "-f",
                "--",
                "/bin/sh",
                "-c",
                "printf 'game-started:%s\\n' \"${MANGOHUD-unset}\"",
            ])
            .env("MANGOHUD", "1")
            .env("GAMESCOPE_ARGS_FILE", &args_file)
            .env("PATH", "/usr/bin:/bin")
            .output()
            .unwrap();

        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(String::from_utf8_lossy(&output.stdout).contains("game-started:0"));
        let args = fs::read_to_string(args_file).unwrap();
        assert!(!args.contains("--mangoapp"));
        assert!(
            fs::read_to_string(root.join("embergamescope-launch.log"))
                .unwrap()
                .contains("iniciando o jogo sem o overlay MangoHud")
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn steam_flatpak_wrapper_runs_in_adrenalina_managed_session() {
        use std::os::unix::fs::PermissionsExt;

        let root = test_temp_root("managed-session");
        let bin = root.join(RUNTIME_NAME).join("bin");
        fs::create_dir_all(&bin).unwrap();
        let gamescope = bin.join("gamescope-brokey");
        fs::write(
            &gamescope,
            "#!/bin/sh\nprintf 'gamescope started\\n' > \"$GAMESCOPE_LOG\"\nwhile [ \"$#\" -gt 0 ] && [ \"$1\" != -- ]; do shift; done\n[ \"$#\" -gt 0 ] && shift\nexec \"$@\"\n",
        )
        .unwrap();
        fs::set_permissions(&gamescope, fs::Permissions::from_mode(0o755)).unwrap();
        let wrapper = root.join(WRAPPER_NAME);
        fs::write(&wrapper, WRAPPER).unwrap();
        fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).unwrap();
        let log = root.join("gamescope.log");

        let output = Command::new("/bin/bash")
            .arg(&wrapper)
            .args([
                "-w",
                "15360",
                "-h",
                "8640",
                "-W",
                "1920",
                "-H",
                "1080",
                "-f",
                "--",
                "/bin/echo",
                "game-started",
            ])
            .env("FLATPAK_ID", "com.valvesoftware.Steam")
            .env("ADRENALINA_GAMESCOPE_SESSION", "1")
            .env("GAMESCOPE_LOG", &log)
            .output()
            .unwrap();

        assert!(output.status.success());
        assert!(
            String::from_utf8_lossy(&output.stdout)
                .trim_end()
                .ends_with("game-started")
        );
        assert_eq!(fs::read_to_string(log).unwrap().trim(), "gamescope started");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn bundled_steam_session_passes_gamescope_display_to_flatpak_launch() {
        use std::os::unix::fs::PermissionsExt;

        let root = std::env::temp_dir().join(format!("ember-steam-session-{}", std::process::id()));
        let config = root.join("config");
        let runtime_bin = config.join(RUNTIME_NAME).join("bin");
        let fake_bin = root.join("fake-bin");
        fs::create_dir_all(&runtime_bin).unwrap();
        fs::create_dir_all(&fake_bin).unwrap();

        let write_executable = |path: &Path, source: &str| {
            fs::write(path, source).unwrap();
            fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
        };
        write_executable(
            &runtime_bin.join("gamescope-brokey"),
            "#!/bin/sh\nif [ \"${1-}\" = --version ]; then printf 'Gamescope mock\\n'; exit 0; fi\nprintf '%s\\n' \"$@\" > \"$GAMESCOPE_ARGS_FILE\"\nwhile [ \"$#\" -gt 0 ] && [ \"$1\" != -- ]; do shift; done\n[ \"$#\" -gt 0 ] && shift\nexport DISPLAY=:77\nexec \"$@\"\n",
        );
        write_executable(
            &runtime_bin.join("dbus-run-session"),
            "#!/bin/sh\n[ \"$1\" = -- ] && shift\nexec \"$@\"\n",
        );
        write_executable(
            &runtime_bin.join("dbus-update-activation-environment"),
            "#!/bin/sh\nprintf '%s|%s\\n' \"$DISPLAY\" \"$*\" > \"$DBUS_ARGS_FILE\"\n",
        );
        write_executable(
            &fake_bin.join("flatpak"),
            "#!/bin/sh\nprintf '%s|%s\\n' \"$DISPLAY\" \"$*\" > \"$STEAM_ARGS_FILE\"\n",
        );
        write_executable(
            &fake_bin.join("xrandr"),
            "#!/bin/sh\nprintf 'Screen 0: minimum 320 x 200, current 2560 x 1440, maximum 16384 x 16384\\nHDMI-1 connected primary 2560x1440+0+0 (normal left inverted right x axis y axis) 0mm x 0mm\\n'\n",
        );
        let launcher = config.join(STEAM_SESSION_NAME);
        fs::write(&launcher, STEAM_SESSION).unwrap();
        fs::set_permissions(&launcher, fs::Permissions::from_mode(0o755)).unwrap();

        let dbus_args = root.join("dbus-args");
        let steam_args = root.join("steam-args");
        let gamescope_args = root.join("gamescope-args");
        let steam_ps_count = root.join("steam-ps-count");
        let steam_script = fake_bin.join("flatpak");
        write_executable(
            &steam_script,
            "#!/bin/sh\nif [ \"$1\" = ps ]; then\n    count=$(cat \"$STEAM_PS_COUNT_FILE\" 2>/dev/null || printf 0)\n    count=$((count + 1))\n    printf '%s' \"$count\" > \"$STEAM_PS_COUNT_FILE\"\n    [ \"$count\" -ne 1 ] || printf 'com.valvesoftware.Steam\\n'\n    exit 0\nfi\nprintf '%s|%s|%s\\n' \"$DISPLAY\" \"$ADRENALINA_GAMESCOPE_SESSION\" \"$*\" > \"$STEAM_ARGS_FILE\"\n",
        );
        let output = Command::new("/bin/sh")
            .arg(&launcher)
            .arg("steam://rungameid/5377740")
            .arg("1920")
            .arg("1080")
            .arg("-w")
            .arg("1280")
            .arg("-h")
            .arg("720")
            .arg("-W")
            .arg("auto")
            .arg("-H")
            .arg("auto")
            .arg("--ember-output-fallback")
            .arg("1920x1080")
            .arg("-f")
            .arg("--backend")
            .arg("sdl")
            .arg("--force-grab-cursor")
            .env("PATH", format!("{}:/usr/bin:/bin", fake_bin.display()))
            .env("DBUS_ARGS_FILE", &dbus_args)
            .env("STEAM_ARGS_FILE", &steam_args)
            .env("GAMESCOPE_ARGS_FILE", &gamescope_args)
            .env("STEAM_PS_COUNT_FILE", &steam_ps_count)
            .env("DISPLAY", ":0")
            .env("XDG_SESSION_TYPE", "x11")
            .output()
            .unwrap();

        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(fs::read_to_string(&dbus_args).unwrap().starts_with(":77|"));
        let effective_args = fs::read_to_string(&gamescope_args).unwrap();
        assert!(effective_args.contains("-W\n2560\n"), "{effective_args}");
        assert!(effective_args.contains("-H\n1440\n"), "{effective_args}");
        assert!(
            effective_args.contains("--backend\nsdl\n"),
            "{effective_args}"
        );
        assert!(
            effective_args.contains("--force-grab-cursor\n"),
            "{effective_args}"
        );
        assert!(!effective_args.contains("--ember-output-fallback"));
        assert!(
            fs::read_to_string(&dbus_args)
                .unwrap()
                .contains("ADRENALINA_GAMESCOPE_SESSION")
        );
        let steam_launch = fs::read_to_string(&steam_args).unwrap();
        assert!(steam_launch.starts_with(":77|1|"));
        assert_eq!(fs::read_to_string(steam_ps_count).unwrap(), "2");
        assert!(
            steam_launch
                .contains("run com.valvesoftware.Steam -nogamepadui steam://rungameid/5377740"),
            "unexpected Steam command: {steam_launch}"
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn bundled_steam_session_aborts_when_steam_does_not_close() {
        use std::os::unix::fs::PermissionsExt;

        let root = std::env::temp_dir().join(format!("ember-steam-wait-{}", std::process::id()));
        let config = root.join("config/MangoHud");
        let runtime_bin = config.join(RUNTIME_NAME).join("bin");
        let fake_bin = root.join("fake-bin");
        fs::create_dir_all(&runtime_bin).unwrap();
        fs::create_dir_all(&fake_bin).unwrap();
        fs::write(runtime_bin.join("gamescope-brokey"), "#!/bin/sh\nexit 0\n").unwrap();
        fs::set_permissions(
            runtime_bin.join("gamescope-brokey"),
            fs::Permissions::from_mode(0o755),
        )
        .unwrap();
        let steam = fake_bin.join("flatpak");
        fs::write(
            &steam,
            "#!/bin/sh\n[ \"$1\" != ps ] || { printf 'com.valvesoftware.Steam\\n'; exit 0; }\nexit 0\n",
        )
        .unwrap();
        fs::set_permissions(&steam, fs::Permissions::from_mode(0o755)).unwrap();
        let launcher = config.join(STEAM_SESSION_NAME);
        fs::write(&launcher, STEAM_SESSION).unwrap();
        fs::set_permissions(&launcher, fs::Permissions::from_mode(0o755)).unwrap();

        let started = std::time::Instant::now();
        let output = Command::new("/bin/sh")
            .arg(&launcher)
            .args(["steam://rungameid/5377740", "1920", "1080"])
            .env("PATH", format!("{}:/usr/bin:/bin", fake_bin.display()))
            .env("EMBERGPU_STEAM_CLOSE_TIMEOUT", "1")
            .output()
            .unwrap();

        assert_eq!(output.status.code(), Some(75));
        assert!(started.elapsed() >= std::time::Duration::from_secs(1));
        let log = fs::read_to_string(config.join("embersteam-gamescope.log")).unwrap();
        assert!(log.contains("Steam continuou aberta após 1s"));
        fs::remove_dir_all(root).unwrap();
    }
}
