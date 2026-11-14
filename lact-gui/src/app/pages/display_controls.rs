use anyhow::{Context, Result, anyhow};
use futures::StreamExt as _;
use serde::Deserialize;
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
    time::Duration,
};
use zbus::{
    Connection, Proxy,
    zvariant::{OwnedValue, Type},
};

const MUTTER_BUS: &str = "org.gnome.Mutter.DisplayConfig";
const MUTTER_PATH: &str = "/org/gnome/Mutter/DisplayConfig";
const MUTTER_INTERFACE: &str = "org.gnome.Mutter.DisplayConfig";
const KWIN_EFFECT_ID: &str = "adrenalina_saturation";
const GNOME_EFFECT_ID: &str = "saturation@embergpu.github.io";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DisplayBackend {
    Mutter,
    KWin,
    Unsupported,
}

fn detect_backend(current_desktop: &str, session_type: &str) -> DisplayBackend {
    let desktop = current_desktop.to_ascii_lowercase();
    let session = session_type.to_ascii_lowercase();
    if desktop
        .split(':')
        .any(|name| name.contains("kde") || name.contains("plasma"))
    {
        DisplayBackend::KWin
    } else if desktop.split(':').any(|name| name.contains("gnome"))
        || (session == "wayland" && desktop.contains("gnome"))
    {
        DisplayBackend::Mutter
    } else {
        DisplayBackend::Unsupported
    }
}

pub(crate) fn current_backend() -> DisplayBackend {
    detect_backend(
        &std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default(),
        &std::env::var("XDG_SESSION_TYPE").unwrap_or_default(),
    )
}

pub async fn kwin_effect_installed() -> Result<bool> {
    anyhow::ensure!(
        current_backend() == DisplayBackend::KWin,
        "KWin saturation can only be managed from a KDE Plasma session"
    );
    let output = run_host_command("kpackagetool6", &["--type", "KWin/Effect", "--list"])?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    Ok(output.status.success() && stdout.contains(KWIN_EFFECT_ID))
}

pub async fn install_kwin_effect(saturation: u8) -> Result<()> {
    anyhow::ensure!(
        current_backend() == DisplayBackend::KWin,
        "KWin saturation can only be installed from a KDE Plasma session"
    );
    let package_dir = app_data_dir()
        .context("XDG data directory unavailable")?
        .join("embergpu/kwin-saturation");
    write_kwin_package(&package_dir)?;

    run_host_command(
        "kpackagetool6",
        &[
            "--type",
            "KWin/Effect",
            "--install",
            package_dir
                .to_str()
                .context("KWin package path is not UTF-8")?,
        ],
    )?;
    let factor = format!("{:.2}", f64::from(saturation.min(200)) / 100.0);
    let configure_result = (|| -> Result<()> {
        write_kwin_config("Plugins", "adrenalina_saturationEnabled", "true")?;
        write_kwin_config("Effect-adrenalina_saturation", "Saturation", &factor)?;
        load_kwin_effect()?;
        anyhow::ensure!(
            kwin_effect_loaded()?,
            "KWin did not load the installed saturation effect"
        );
        Ok(())
    })();
    if let Err(error) = configure_result {
        let _ = kwin_dbus(&["org.kde.kwin.Effects.unloadEffect", KWIN_EFFECT_ID]);
        let _ = write_kwin_config("Plugins", "adrenalina_saturationEnabled", "false");
        let _ = run_host_command(
            "kpackagetool6",
            &["--type", "KWin/Effect", "--remove", KWIN_EFFECT_ID],
        );
        let _ = delete_kwin_config("Plugins", "adrenalina_saturationEnabled");
        let _ = delete_kwin_config("Effect-adrenalina_saturation", "Saturation");
        return Err(error.context("KWin effect installation was rolled back"));
    }
    Ok(())
}

pub async fn remove_kwin_effect() -> Result<()> {
    anyhow::ensure!(
        current_backend() == DisplayBackend::KWin,
        "KWin saturation can only be removed from a KDE Plasma session"
    );
    write_kwin_config("Plugins", "adrenalina_saturationEnabled", "false")?;
    if kwin_effect_loaded()? {
        let output = kwin_dbus(&["org.kde.kwin.Effects.unloadEffect", KWIN_EFFECT_ID])?;
        anyhow::ensure!(
            !String::from_utf8_lossy(&output.stdout)
                .trim()
                .eq_ignore_ascii_case("false"),
            "KWin refused to unload the saturation effect"
        );
    }
    run_host_command(
        "kpackagetool6",
        &["--type", "KWin/Effect", "--remove", KWIN_EFFECT_ID],
    )?;
    delete_kwin_config("Plugins", "adrenalina_saturationEnabled")?;
    delete_kwin_config("Effect-adrenalina_saturation", "Saturation")?;
    Ok(())
}

pub async fn set_kwin_saturation(saturation: u8) -> Result<()> {
    anyhow::ensure!(
        current_backend() == DisplayBackend::KWin,
        "KWin saturation can only be changed from a KDE Plasma session"
    );
    anyhow::ensure!(
        saturation <= 200,
        "saturation must be between 0 and 200 percent"
    );
    anyhow::ensure!(
        kwin_effect_installed().await?,
        "KWin saturation effect is not installed"
    );
    let factor = format!("{:.2}", f64::from(saturation) / 100.0);
    write_kwin_config("Effect-adrenalina_saturation", "Saturation", &factor)?;
    kwin_dbus(&["reconfigureEffect", KWIN_EFFECT_ID])?;
    anyhow::ensure!(
        kwin_effect_loaded()?,
        "KWin saturation effect is not active"
    );
    Ok(())
}

pub async fn gnome_extension_status() -> Result<(bool, bool)> {
    anyhow::ensure!(
        current_backend() == DisplayBackend::Mutter,
        "the EmberGPU saturation extension requires GNOME Shell"
    );
    let destination = host_home_dir()?
        .join(".local/share/gnome-shell/extensions")
        .join(GNOME_EFFECT_ID);
    let metadata = destination.join("metadata.json");
    let installed = Command::new(if std::env::var_os("FLATPAK_ID").is_some() {
        "flatpak-spawn"
    } else {
        "test"
    })
    .args(if std::env::var_os("FLATPAK_ID").is_some() {
        vec![
            "--host",
            "test",
            "-f",
            metadata.to_str().context("extension path is not UTF-8")?,
        ]
    } else {
        vec![
            "-f",
            metadata.to_str().context("extension path is not UTF-8")?,
        ]
    })
    .status()
    .context("could not check the installed GNOME extension")?
    .success();
    // `--active` excludes disabled, unknown-to-this-session, and failed
    // extensions. A copied extension can be installed while GNOME Shell is
    // running but is not recognized until the next login.
    let output = run_host_command("gnome-extensions", &["list", "--user", "--active"])?;
    let active = String::from_utf8_lossy(&output.stdout)
        .lines()
        .any(|line| line.trim() == GNOME_EFFECT_ID);
    Ok((installed, active))
}

pub async fn install_gnome_extension() -> Result<()> {
    anyhow::ensure!(
        current_backend() == DisplayBackend::Mutter,
        "the EmberGPU saturation extension can only be installed from GNOME Shell"
    );
    let data_dir = app_data_dir().context("XDG data directory unavailable")?;
    let source = data_dir.join("embergpu/gnome-saturation");
    fs::create_dir_all(&source)
        .context("could not create the GNOME extension staging directory")?;
    fs::write(
        source.join("metadata.json"),
        include_bytes!("../../../assets/gnome-saturation/metadata.json"),
    )
    .context("could not write GNOME extension metadata")?;
    fs::write(
        source.join("extension.js"),
        include_bytes!("../../../assets/gnome-saturation/extension.js"),
    )
    .context("could not write GNOME extension source")?;

    let destination = host_home_dir()?
        .join(".local/share/gnome-shell/extensions")
        .join(GNOME_EFFECT_ID);
    run_host_command(
        "mkdir",
        &[
            "-p",
            destination
                .parent()
                .context("extension path has no parent")?
                .to_str()
                .context("extension directory is not UTF-8")?,
        ],
    )?;
    run_host_command(
        "mkdir",
        &[
            "-p",
            destination
                .to_str()
                .context("extension path is not UTF-8")?,
        ],
    )?;
    let source_host = source.to_str().context("staging path is not UTF-8")?;
    let destination_host = destination
        .to_str()
        .context("extension path is not UTF-8")?;
    run_host_command(
        "cp",
        &["-a", "--", &format!("{source_host}/."), destination_host],
    )?;
    set_gnome_extension_enabled(true)?;
    Ok(())
}

pub async fn remove_gnome_extension() -> Result<()> {
    anyhow::ensure!(
        current_backend() == DisplayBackend::Mutter,
        "the EmberGPU saturation extension can only be removed from GNOME Shell"
    );
    set_gnome_extension_enabled(false)?;
    let active = run_host_command("gnome-extensions", &["list", "--user", "--active"])?;
    if String::from_utf8_lossy(&active.stdout)
        .lines()
        .any(|line| line.trim() == GNOME_EFFECT_ID)
    {
        run_host_command("gnome-extensions", &["disable", GNOME_EFFECT_ID])?;
    }
    let destination = host_home_dir()?
        .join(".local/share/gnome-shell/extensions")
        .join(GNOME_EFFECT_ID);
    run_host_command(
        "rm",
        &[
            "-rf",
            "--",
            destination
                .to_str()
                .context("extension path is not UTF-8")?,
        ],
    )?;
    Ok(())
}

fn set_gnome_extension_enabled(enabled: bool) -> Result<()> {
    let output = run_host_command(
        "gsettings",
        &["get", "org.gnome.shell", "enabled-extensions"],
    )?;
    let raw = String::from_utf8_lossy(&output.stdout);
    let raw = raw.trim().strip_prefix("@as ").unwrap_or(raw.trim());
    anyhow::ensure!(
        raw.starts_with('[') && raw.ends_with(']'),
        "could not parse GNOME's enabled-extensions setting: {raw}"
    );
    let mut ids = raw[1..raw.len() - 1]
        .split(',')
        .map(|item| item.trim().trim_matches(['\'', '"']))
        .filter(|item| !item.is_empty())
        .map(str::to_owned)
        .collect::<Vec<_>>();
    anyhow::ensure!(
        ids.iter().all(|id| id
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || "@._-".contains(ch))),
        "GNOME's enabled-extensions list contains an unexpected value; left it unchanged"
    );
    if enabled {
        if !ids.iter().any(|id| id == GNOME_EFFECT_ID) {
            ids.push(GNOME_EFFECT_ID.to_owned());
        }
    } else {
        ids.retain(|id| id != GNOME_EFFECT_ID);
    }
    let value = format!(
        "[{}]",
        ids.iter()
            .map(|id| format!("'{id}'"))
            .collect::<Vec<_>>()
            .join(", ")
    );
    run_host_command(
        "gsettings",
        &["set", "org.gnome.shell", "enabled-extensions", &value],
    )?;
    Ok(())
}

pub fn sync_gnome_saturation(default: u8, profiles: &HashMap<String, u8>) -> Result<()> {
    let serialized = serialize_saturation_profiles(default, profiles)?;
    let staging = app_data_dir()
        .context("XDG data directory unavailable")?
        .join("embergpu/saturation-profiles.json");
    if let Some(parent) = staging.parent() {
        fs::create_dir_all(parent)
            .context("could not create saturation profile staging directory")?;
    }
    fs::write(&staging, serialized).context("could not stage saturation profiles")?;
    let destination = host_config_dir()?.join("embergpu/saturation-profiles.json");
    run_host_command(
        "mkdir",
        &[
            "-p",
            destination
                .parent()
                .context("profile path has no parent")?
                .to_str()
                .context("profile directory is not UTF-8")?,
        ],
    )?;
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let temporary = destination.with_extension(format!("json.{nonce}.tmp"));
    run_host_command(
        "cp",
        &[
            "--",
            staging
                .to_str()
                .context("profile staging path is not UTF-8")?,
            temporary
                .to_str()
                .context("temporary profile path is not UTF-8")?,
        ],
    )?;
    run_host_command(
        "mv",
        &[
            "-f",
            "--",
            temporary
                .to_str()
                .context("temporary profile path is not UTF-8")?,
            destination.to_str().context("profile path is not UTF-8")?,
        ],
    )?;
    Ok(())
}

fn serialize_saturation_profiles(default: u8, profiles: &HashMap<String, u8>) -> Result<Vec<u8>> {
    let data = serde_json::json!({
        "default": f64::from(default.min(200)) / 100.0,
        "games": profiles.iter().filter(|(id, _)| id.bytes().all(|byte| byte.is_ascii_digit()))
            .map(|(id, value)| (id.clone(), f64::from((*value).min(200)) / 100.0))
            .collect::<HashMap<_, _>>(),
    });
    serde_json::to_vec(&data).context("could not encode saturation profiles")
}

fn host_home_dir() -> Result<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .context("HOME is unavailable")
}

fn host_config_dir() -> Result<PathBuf> {
    let output = run_host_command(
        "sh",
        &["-c", "printf '%s' \"${XDG_CONFIG_HOME:-$HOME/.config}\""],
    )?;
    let path = String::from_utf8(output.stdout).context("host config path is not UTF-8")?;
    anyhow::ensure!(!path.is_empty(), "host config path is empty");
    Ok(PathBuf::from(path))
}

fn write_kwin_package(package_dir: &Path) -> Result<()> {
    fs::create_dir_all(package_dir.join("contents/code"))
        .context("could not create KWin effect package directory")?;
    fs::write(
        package_dir.join("metadata.json"),
        include_bytes!("../../../assets/kwin-saturation/metadata.json"),
    )
    .context("could not write KWin effect metadata")?;
    fs::write(
        package_dir.join("contents/code/main.js"),
        include_bytes!("../../../assets/kwin-saturation/contents/code/main.js"),
    )
    .context("could not write KWin saturation effect script")?;
    Ok(())
}

fn app_data_dir() -> Result<PathBuf> {
    if let Some(path) = std::env::var_os("XDG_DATA_HOME") {
        return Ok(PathBuf::from(path));
    }
    let home = std::env::var_os("HOME").context("HOME and XDG_DATA_HOME are unset")?;
    Ok(PathBuf::from(home).join(".local/share"))
}

fn write_kwin_config(group: &str, key: &str, value: &str) -> Result<()> {
    run_host_command(
        "kwriteconfig6",
        &["--file", "kwinrc", "--group", group, "--key", key, value],
    )?;
    Ok(())
}

fn delete_kwin_config(group: &str, key: &str) -> Result<()> {
    run_host_command(
        "kwriteconfig6",
        &[
            "--file", "kwinrc", "--group", group, "--key", key, "--delete",
        ],
    )?;
    Ok(())
}

fn load_kwin_effect() -> Result<()> {
    let loaded = kwin_dbus(&["org.kde.kwin.Effects.loadEffect", KWIN_EFFECT_ID])?;
    if !String::from_utf8_lossy(&loaded.stdout)
        .trim()
        .eq_ignore_ascii_case("true")
    {
        kwin_dbus(&["org.kde.KWin.reconfigure"])?;
    }
    Ok(())
}

fn kwin_effect_loaded() -> Result<bool> {
    let output = kwin_dbus(&["org.kde.kwin.Effects.isEffectLoaded", KWIN_EFFECT_ID])?;
    Ok(String::from_utf8_lossy(&output.stdout)
        .trim()
        .eq_ignore_ascii_case("true"))
}

fn kwin_dbus(args: &[&str]) -> Result<Output> {
    let mut last_error = None;
    for program in ["qdbus6", "qdbus-qt6", "qdbus"] {
        let path = if args[0] == "org.kde.KWin.reconfigure" {
            "/KWin"
        } else {
            "/Effects"
        };
        let mut command_args = vec!["org.kde.KWin", path, args[0]];
        command_args.extend_from_slice(&args[1..]);
        match run_host_command(program, &command_args) {
            Ok(output) if output.status.success() => return Ok(output),
            Ok(output) => {
                last_error = Some(format!(
                    "{program} failed: {}",
                    String::from_utf8_lossy(&output.stderr).trim()
                ));
            }
            Err(error) => last_error = Some(format!("{error:#}")),
        }
    }
    Err(anyhow!(
        "could not call KWin D-Bus API: {}",
        last_error.unwrap_or_else(|| "no qdbus6 command found".to_owned())
    ))
}

fn run_host_command(program: &str, args: &[&str]) -> Result<Output> {
    let flatpak = std::env::var_os("FLATPAK_ID").is_some();
    let output = if flatpak {
        Command::new("flatpak-spawn")
            .arg("--host")
            .arg(program)
            .args(args)
            .output()
            .with_context(|| format!("could not start host command {program}"))?
    } else {
        Command::new(program)
            .args(args)
            .output()
            .with_context(|| format!("could not start {program}"))?
    };
    anyhow::ensure!(
        output.status.success(),
        "{program} failed: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(output)
}

fn backend_requirement(backend: DisplayBackend) -> Option<&'static str> {
    match backend {
        DisplayBackend::Mutter => None,
        DisplayBackend::KWin => Some(
            "Os ajustes por monitor usam a API de cor do Mutter. No KDE, use o módulo global de saturação do KWin. Nenhuma alteração foi aplicada.",
        ),
        DisplayBackend::Unsupported => Some(
            "O compositor desta sessão não tem um backend de saturação integrado. Nenhuma alteração foi aplicada.",
        ),
    }
}

#[allow(dead_code)]
#[derive(Deserialize, Type)]
struct MutterCrtc(
    u32,
    i64,
    i32,
    i32,
    i32,
    i32,
    i32,
    u32,
    Vec<u32>,
    HashMap<String, OwnedValue>,
);

#[allow(dead_code)]
#[derive(Deserialize, Type)]
struct MutterOutput(
    u32,
    i64,
    i32,
    Vec<u32>,
    String,
    Vec<u32>,
    Vec<u32>,
    HashMap<String, OwnedValue>,
);

#[allow(dead_code)]
#[derive(Deserialize, Type)]
struct MutterMode(u32, i64, u32, u32, f64, u32);

type Resources = (
    u32,
    Vec<MutterCrtc>,
    Vec<MutterOutput>,
    Vec<MutterMode>,
    i32,
    i32,
);

#[derive(Debug, Clone)]
pub struct ApplyReport {
    pub text: String,
    pub succeeded: bool,
}

pub async fn request_background_autostart() -> Result<()> {
    anyhow::ensure!(
        current_backend() == DisplayBackend::Mutter,
        "a restauração automática está disponível apenas com o backend Mutter suportado"
    );
    let connection = Connection::session()
        .await
        .context("session bus unavailable")?;
    let portal = Proxy::new(
        &connection,
        "org.freedesktop.portal.Desktop",
        "/org/freedesktop/portal/desktop",
        "org.freedesktop.portal.Background",
    )
    .await
    .context("XDG Background portal unavailable")?;
    let mut options = HashMap::<String, OwnedValue>::new();
    options.insert(
        "reason".into(),
        OwnedValue::try_from(zbus::zvariant::Value::new(
            "Reaplica brilho e saturação salvos após login, retomada e mudança de monitores"
                .to_owned(),
        ))
        .context("could not encode background reason")?,
    );
    options.insert("autostart".into(), OwnedValue::from(true));
    options.insert(
        "handle_token".into(),
        OwnedValue::try_from(zbus::zvariant::Value::new(format!(
            "embergpu_{}",
            std::process::id()
        )))
        .context("could not encode request handle token")?,
    );
    options.insert(
        "commandline".into(),
        OwnedValue::try_from(zbus::zvariant::Value::new(vec![
            "ember-gpu".to_owned(),
            "--display-adjustment-service".to_owned(),
        ]))
        .context("could not encode background commandline")?,
    );
    let path: zbus::zvariant::OwnedObjectPath = portal
        .call("RequestBackground", &("", options))
        .await
        .context("Background.RequestBackground call failed")?;
    let request = Proxy::new(
        &connection,
        "org.freedesktop.portal.Desktop",
        path.as_str(),
        "org.freedesktop.portal.Request",
    )
    .await
    .context("could not connect to portal request object")?;
    let mut responses = request
        .receive_signal("Response")
        .await
        .context("could not subscribe to portal response")?;
    let message = tokio::time::timeout(Duration::from_secs(120), responses.next())
        .await
        .context("timed out waiting for Background portal response")?
        .context("Background portal response stream closed")?;
    let (response, results): (u32, HashMap<String, OwnedValue>) = message
        .body()
        .deserialize()
        .context("could not decode Background portal response")?;
    let background = results
        .get("background")
        .and_then(|value| bool::try_from(value).ok())
        .unwrap_or(false);
    let autostart = results
        .get("autostart")
        .and_then(|value| bool::try_from(value).ok())
        .unwrap_or(false);
    anyhow::ensure!(
        response == 0 && background && autostart,
        "Background portal declined request (response={response}, background={background}, autostart={autostart}, results={results:?})"
    );
    Ok(())
}

#[derive(Debug)]
struct PreparedOutput {
    serial: u32,
    output_id: u32,
    connector: String,
    supports_color_transform: Option<bool>,
    matrix: [[f64; 3]; 3],
    encoded: [u64; 9],
}

pub async fn supports_output(connector: &str) -> Result<bool> {
    if let Some(reason) = backend_requirement(current_backend()) {
        return Err(anyhow!(reason));
    }
    let result = tokio::time::timeout(Duration::from_secs(5), async {
        let (connection, _) = connect_mutter().await?;
        let (_, _, outputs, _, _, _) = get_resources(&connection).await?;
        let output = outputs
            .iter()
            .find(|output| connector_matches(connector, &output.4))
            .with_context(|| {
                format!("Mutter GetResources returned no output matching {connector}")
            })?;
        let support = output_supports_color_transform(output);
        anyhow::ensure!(
            support == Some(true),
            "Mutter output {} reports supports-color-transform={}",
            output.4,
            display_option(support)
        );
        Ok::<_, anyhow::Error>(true)
    })
    .await
    .context("Mutter não respondeu em até 5 segundos")??;
    Ok(result)
}

pub async fn apply(connector: &str, brightness: u8, saturation: u8) -> Result<()> {
    let report = diagnose_and_apply(connector, brightness, saturation).await;
    anyhow::ensure!(report.succeeded, "{}", report.text);
    Ok(())
}

pub async fn test_gray(connector: &str, brightness: u8, saturation: u8) -> ApplyReport {
    let gray = diagnose_and_apply(connector, brightness, 0).await;
    if !gray.succeeded {
        return gray;
    }
    tokio::time::sleep(Duration::from_secs(3)).await;
    let restore = diagnose_and_apply(connector, brightness, saturation).await;
    ApplyReport {
        succeeded: restore.succeeded,
        text: format!(
            "Teste em escala de cinza (3 s):\n{}\n\nRestauração dos valores salvos:\n{}",
            gray.text, restore.text
        ),
    }
}

/// Headless per-session worker started through the XDG Background portal.
/// It reapplies persisted transforms at login, after display topology changes,
/// and after logind reports that the machine resumed from suspend.
pub async fn run_background_service() -> Result<()> {
    if !crate::config::UiConfig::load().is_some_and(|config| config.display_adjustments_background)
    {
        tracing::info!("Display adjustment background service is disabled; exiting");
        return Ok(());
    }
    anyhow::ensure!(
        current_backend() == DisplayBackend::Mutter,
        "display adjustment persistence requires the GNOME/Mutter backend"
    );
    tracing::info!("Display adjustment background service started");
    reapply_saved().await;

    let session = Connection::session()
        .await
        .context("session bus connection failed")?;
    let display_proxy = Proxy::new(&session, MUTTER_BUS, MUTTER_PATH, MUTTER_INTERFACE)
        .await
        .context("Mutter DisplayConfig proxy unavailable in background worker")?;
    let mut monitors_changed = display_proxy
        .receive_signal("MonitorsChanged")
        .await
        .context("could not subscribe to Mutter MonitorsChanged")?;

    let system = Connection::system()
        .await
        .context("system bus connection failed")?;
    let login_proxy = Proxy::new(
        &system,
        "org.freedesktop.login1",
        "/org/freedesktop/login1",
        "org.freedesktop.login1.Manager",
    )
    .await
    .context("logind Manager proxy unavailable")?;
    let mut prepare_for_sleep = login_proxy
        .receive_signal("PrepareForSleep")
        .await
        .context("could not subscribe to logind PrepareForSleep")?;
    let mut config_check = tokio::time::interval(Duration::from_secs(2));

    loop {
        tokio::select! {
            _ = config_check.tick() => {
                if !crate::config::UiConfig::load().is_some_and(|config| config.display_adjustments_background) {
                    tracing::info!("Display adjustment background service disabled; exiting");
                    return Ok(());
                }
            }
            message = monitors_changed.next() => {
                if message.is_none() { anyhow::bail!("Mutter MonitorsChanged signal stream closed"); }
                tracing::info!("Mutter reported MonitorsChanged; reapplying saved display transforms");
                reapply_saved().await;
            }
            message = prepare_for_sleep.next() => {
                let Some(message) = message else { anyhow::bail!("logind PrepareForSleep signal stream closed"); };
                match message.body().deserialize::<bool>() {
                    Ok(false) => {
                        tracing::info!("System resumed from suspend; reapplying saved display transforms");
                        tokio::time::sleep(Duration::from_secs(2)).await;
                        reapply_saved().await;
                    }
                    Ok(true) => tracing::debug!("System is entering suspend"),
                    Err(error) => tracing::warn!(error = %error, "Invalid logind PrepareForSleep payload"),
                }
            }
        }
    }
}

async fn reapply_saved() {
    let Some(config) = crate::config::UiConfig::load() else {
        tracing::debug!("No saved UI config available for display adjustments");
        return;
    };
    if !config.display_adjustments_background {
        tracing::info!("Display adjustment background persistence is disabled");
        return;
    }
    for (connector, adjustment) in config.display_adjustments {
        if adjustment.brightness == 100 && adjustment.saturation == 100 {
            continue;
        }
        let report =
            diagnose_and_apply(&connector, adjustment.brightness, adjustment.saturation).await;
        if report.succeeded {
            tracing::info!(connector, "Restored saved display color transform");
        } else {
            tracing::error!(connector, report = %report.text, "Could not restore saved display color transform");
        }
    }
}

/// Runs the same lookup and SetOutputCTM path as a normal adjustment, while
/// returning every capability check and the exact error for the UI dialog.
pub async fn diagnose_and_apply(connector: &str, brightness: u8, saturation: u8) -> ApplyReport {
    let session = format!(
        "XDG_SESSION_TYPE={}; XDG_CURRENT_DESKTOP={}; WAYLAND_DISPLAY={}",
        env_value("XDG_SESSION_TYPE"),
        env_value("XDG_CURRENT_DESKTOP"),
        env_value("WAYLAND_DISPLAY")
    );
    let mut lines = vec![
        format!("Sessão: {session}"),
        format!("Backend detectado: {:?}", current_backend()),
        format!("Conector solicitado: {connector}"),
    ];
    if let Some(reason) = backend_requirement(current_backend()) {
        lines.push(format!("SetOutputCTM tentado: não ({reason})"));
        return ApplyReport {
            text: lines.join("\n"),
            succeeded: false,
        };
    }
    let result = tokio::time::timeout(Duration::from_secs(5), async {
        let (connection, bus_owner) = match connect_mutter().await {
            Ok(value) => value,
            Err(error) => {
                lines.push(format!("Nome D-Bus acessível ({MUTTER_BUS}): false (NameHasOwner falhou: {error:#?})"));
                return Err(error);
            }
        };
        lines.push(format!("Nome D-Bus acessível ({MUTTER_BUS}): {bus_owner}"));
        let introspection = introspect(&connection).await;
        let method_exists = introspection.as_ref().ok().map(|xml| xml.contains("name=\"SetOutputCTM\""));
        lines.push(format!("Método SetOutputCTM existe: {}", method_exists.map_or_else(|| "não foi possível consultar".to_owned(), |value| value.to_string())));
        if let Err(error) = introspection {
            lines.push(format!("Erro ao consultar introspecção: {error:#?}"));
        }

        let prepared = prepare_output(&connection, connector, brightness, saturation).await?;
        lines.push(format!("Conector Mutter: {}", prepared.connector));
        lines.push(format!("supports-color-transform: {}", display_option(prepared.supports_color_transform)));
        lines.push(format!("Serial GetResources: {}", prepared.serial));
        lines.push(format!("ID da saída (mesma chamada): {}", prepared.output_id));
        lines.push(format!("Brilho/Saturação: {brightness}% / {saturation}%"));
        lines.push(format!("Matriz 3x3 calculada, linhas: {}", format_matrix(&prepared.matrix)));
        lines.push(format!("CTM S31.32 sinal-magnitude calculada (hex): {}", format_encoded(&prepared.encoded)));
        if method_exists == Some(false) {
            lines.push("SetOutputCTM tentado: não (método ausente)".to_owned());
            return Err(anyhow!("org.freedesktop.DBus.Error.UnknownMethod: SetOutputCTM ausente na introspecção de {MUTTER_BUS}"));
        }
        if prepared.supports_color_transform != Some(true) {
            lines.push("SetOutputCTM tentado: não (saída não anuncia suporte CTM)".to_owned());
            return Err(anyhow!("Mutter/driver informa supports-color-transform={}", display_option(prepared.supports_color_transform)));
        }
        lines.push("SetOutputCTM tentado: sim".to_owned());
        send_prepared(&connection, &prepared).await?;
        Ok::<_, anyhow::Error>(())
    })
    .await
    .map_err(|_| anyhow!("timeout: Mutter não respondeu em até 5 segundos"))
    .and_then(|result| result);

    match result {
        Ok(()) => {
            lines.push("SetOutputCTM: sucesso".to_owned());
            tracing::info!(connector, brightness, saturation, report = %lines.join("\n"), "Display color transform applied");
            ApplyReport {
                text: lines.join("\n"),
                succeeded: true,
            }
        }
        Err(error) => {
            let exact = format!("{error:#?}");
            lines.push(format!("Erro exato retornado: {exact}"));
            tracing::error!(connector, brightness, saturation, error = %exact, report = %lines.join("\n"), "Display color transform failed");
            ApplyReport {
                text: lines.join("\n"),
                succeeded: false,
            }
        }
    }
}

async fn connect_mutter() -> Result<(Connection, bool)> {
    let connection = Connection::session()
        .await
        .context("session bus connection failed")?;
    let dbus = Proxy::new(
        &connection,
        "org.freedesktop.DBus",
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
    )
    .await
    .context("could not create org.freedesktop.DBus proxy")?;
    let owner = dbus
        .call("NameHasOwner", &(MUTTER_BUS))
        .await
        .context("NameHasOwner call failed")?;
    Ok((connection, owner))
}

async fn introspect(connection: &Connection) -> Result<String> {
    let proxy = Proxy::new(
        connection,
        MUTTER_BUS,
        MUTTER_PATH,
        "org.freedesktop.DBus.Introspectable",
    )
    .await
    .context("could not create Mutter introspection proxy")?;
    proxy
        .call("Introspect", &())
        .await
        .context("Mutter Introspect call failed")
}

async fn get_resources(connection: &Connection) -> Result<Resources> {
    let proxy = Proxy::new(connection, MUTTER_BUS, MUTTER_PATH, MUTTER_INTERFACE)
        .await
        .context("could not create Mutter DisplayConfig proxy")?;
    proxy
        .call("GetResources", &())
        .await
        .context("Mutter GetResources call failed")
}

async fn prepare_output(
    connection: &Connection,
    connector: &str,
    brightness: u8,
    saturation: u8,
) -> Result<PreparedOutput> {
    // The serial and output ID must come from this one resources snapshot.
    let (serial, _, outputs, _, _, _) = get_resources(connection).await?;
    let output = outputs
        .iter()
        .find(|output| connector_matches(connector, &output.4))
        .with_context(|| format!("Mutter GetResources returned no output matching {connector}"))?;
    let matrix = color_matrix(brightness, saturation);
    let encoded = matrix
        .into_iter()
        .flatten()
        .map(to_s31_32_sign_magnitude)
        .collect::<Vec<_>>()
        .try_into()
        .expect("3x3 matrix always has nine values");
    Ok(PreparedOutput {
        serial,
        output_id: output.0,
        connector: output.4.clone(),
        supports_color_transform: output_supports_color_transform(output),
        matrix,
        encoded,
    })
}

async fn send_prepared(connection: &Connection, prepared: &PreparedOutput) -> Result<()> {
    let proxy = Proxy::new(connection, MUTTER_BUS, MUTTER_PATH, MUTTER_INTERFACE)
        .await
        .context("could not create Mutter SetOutputCTM proxy")?;
    let ctm = &prepared.encoded;
    let body = (
        prepared.serial,
        prepared.output_id,
        (
            ctm[0], ctm[1], ctm[2], ctm[3], ctm[4], ctm[5], ctm[6], ctm[7], ctm[8],
        ),
    );
    let _: () = proxy
        .call("SetOutputCTM", &body)
        .await
        .context("SetOutputCTM D-Bus call failed")?;
    Ok(())
}

fn color_matrix(brightness: u8, saturation: u8) -> [[f64; 3]; 3] {
    let saturation = f64::from(saturation.clamp(0, 200)) / 100.0;
    let brightness = f64::from(brightness.clamp(0, 150)) / 100.0;
    let luma = [0.2126_f64, 0.7152_f64, 0.0722_f64];
    std::array::from_fn(|row| {
        std::array::from_fn(|column| {
            let identity = if row == column { 1.0 } else { 0.0 };
            brightness * (saturation * identity + (1.0 - saturation) * luma[column])
        })
    })
}

fn to_s31_32_sign_magnitude(value: f64) -> u64 {
    const SIGN: u64 = 1 << 63;
    const FRACTION_SCALE: f64 = 4_294_967_296.0;
    let magnitude = (value.abs() * FRACTION_SCALE).round() as u64;
    (if value.is_sign_negative() && magnitude != 0 {
        SIGN
    } else {
        0
    }) | (magnitude & !SIGN)
}

fn output_supports_color_transform(output: &MutterOutput) -> Option<bool> {
    output
        .7
        .get("supports-color-transform")
        .and_then(|value| bool::try_from(value).ok())
}

fn connector_matches(kernel_connector: &str, compositor_connector: &str) -> bool {
    normalize_connector(kernel_connector) == normalize_connector(compositor_connector)
}

fn normalize_connector(connector: &str) -> String {
    connector.replace("HDMI-A-", "HDMI-")
}
fn env_value(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| "(não definido)".to_owned())
}
fn display_option(value: Option<bool>) -> String {
    value.map_or_else(|| "ausente/inválido".to_owned(), |v| v.to_string())
}
fn format_matrix(matrix: &[[f64; 3]; 3]) -> String {
    matrix
        .iter()
        .map(|row| format!("[{:.8}, {:.8}, {:.8}]", row[0], row[1], row[2]))
        .collect::<Vec<_>>()
        .join(" ")
}
fn format_encoded(encoded: &[u64; 9]) -> String {
    encoded
        .iter()
        .map(|value| format!("0x{value:016x}"))
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_gnome_mutter_on_wayland_and_x11() {
        assert_eq!(detect_backend("GNOME", "wayland"), DisplayBackend::Mutter);
        assert_eq!(
            detect_backend("GNOME:GNOME-Classic", "x11"),
            DisplayBackend::Mutter
        );
    }

    #[test]
    fn detects_kde_plasma_without_claiming_mutter_support() {
        assert_eq!(detect_backend("KDE", "wayland"), DisplayBackend::KWin);
        assert_eq!(detect_backend("KDE:Plasma", "x11"), DisplayBackend::KWin);
        assert!(backend_requirement(DisplayBackend::KWin).is_some());
    }

    #[test]
    fn unknown_compositors_are_explicitly_unsupported() {
        assert_eq!(
            detect_backend("Hyprland", "wayland"),
            DisplayBackend::Unsupported
        );
        assert!(backend_requirement(DisplayBackend::Unsupported).is_some());
    }

    #[test]
    fn identity_matrix_encodes_as_s31_32() {
        let encoded: Vec<_> = color_matrix(100, 100)
            .into_iter()
            .flatten()
            .map(to_s31_32_sign_magnitude)
            .collect();
        assert_eq!(encoded, vec![1 << 32, 0, 0, 0, 1 << 32, 0, 0, 0, 1 << 32]);
    }

    #[test]
    fn brightness_scale_is_diagonal_for_neutral_saturation() {
        let matrix = color_matrix(50, 100);
        assert_eq!(matrix, [[0.5, 0.0, 0.0], [0.0, 0.5, 0.0], [0.0, 0.0, 0.5]]);
        assert_eq!(to_s31_32_sign_magnitude(-0.5), (1 << 63) | (1 << 31));
    }

    #[test]
    fn zero_saturation_makes_all_rows_luminance() {
        let matrix = color_matrix(100, 0);
        assert_eq!(matrix[0], matrix[1]);
        assert_eq!(matrix[1], matrix[2]);
        assert_eq!(matrix[0], [0.2126, 0.7152, 0.0722]);
        let encoded = matrix.map(|row| row.map(to_s31_32_sign_magnitude));
        assert_eq!(encoded[0], encoded[1]);
        assert_eq!(encoded[1], encoded[2]);
    }

    #[test]
    fn vivid_saturation_encodes_negative_cross_channel_coefficients() {
        let matrix = color_matrix(100, 130);
        assert!(matrix[0][1] < 0.0 && matrix[1][0] < 0.0 && matrix[2][0] < 0.0);
        for value in [matrix[0][1], matrix[1][0], matrix[2][0]] {
            let encoded = to_s31_32_sign_magnitude(value);
            assert_ne!(encoded & (1 << 63), 0, "sign bit must be set for {value}");
            assert_eq!(
                encoded & !(1 << 63),
                (value.abs() * 4_294_967_296.0).round() as u64
            );
        }
    }

    #[test]
    fn saturation_profiles_use_steam_ids_and_clamp_values() {
        let profiles = HashMap::from([
            ("381210".to_owned(), 230),
            ("not-a-steam-id".to_owned(), 50),
        ]);
        let data: serde_json::Value =
            serde_json::from_slice(&serialize_saturation_profiles(250, &profiles).unwrap())
                .unwrap();
        assert_eq!(data["default"], 2.0);
        assert_eq!(data["games"]["381210"], 2.0);
        assert!(data["games"].get("not-a-steam-id").is_none());
    }

    #[test]
    fn matrix_is_flattened_row_major() {
        assert_eq!(
            color_matrix(100, 0)
                .into_iter()
                .flatten()
                .collect::<Vec<_>>(),
            vec![
                0.2126, 0.7152, 0.0722, 0.2126, 0.7152, 0.0722, 0.2126, 0.7152, 0.0722
            ]
        );
    }
}
