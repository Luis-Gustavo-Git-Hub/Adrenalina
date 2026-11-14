use std::os::unix::fs::FileTypeExt;
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::PathBuf,
    process::{Command, Stdio},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use gtk::prelude::*;
use i18n_embed_fl::fl;
use lact_schema::SystemInfo;

use crate::I18N;

const MAX_LOG_BYTES: u64 = 5 * 1024 * 1024;
const MAX_BUNDLE_LOG_BYTES: usize = 2 * 1024 * 1024;

pub(crate) fn app_log_path() -> Option<PathBuf> {
    let state_dir = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/state"))
        })?;
    Some(state_dir.join("adrenalina").join("adrenalina.log"))
}

pub(crate) fn make_log_writer() -> Option<Arc<Mutex<File>>> {
    let path = app_log_path()?;
    let parent = path.parent()?;
    fs::create_dir_all(parent).ok()?;

    if fs::metadata(&path).is_ok_and(|meta| meta.len() >= MAX_LOG_BYTES) {
        let rotated = path.with_extension("log.1");
        let _ = fs::remove_file(&rotated);
        fs::rename(&path, rotated).ok()?;
    }

    OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .ok()
        .map(|file| Arc::new(Mutex::new(file)))
}

pub(crate) fn show_dialog(parent: &gtk::ApplicationWindow, system_info: SystemInfo) {
    let window = gtk::Window::builder()
        .title(fl!(I18N, "diagnostics-title"))
        .transient_for(parent)
        .modal(true)
        .default_width(920)
        .default_height(680)
        .build();

    let root = gtk::Box::new(gtk::Orientation::Vertical, 12);
    root.set_margin_top(16);
    root.set_margin_bottom(16);
    root.set_margin_start(16);
    root.set_margin_end(16);

    let description = gtk::Label::new(Some(fl!(I18N, "diagnostics-description").as_str()));
    description.set_xalign(0.0);
    description.set_wrap(true);
    root.append(&description);

    let privacy = gtk::Label::new(Some(fl!(I18N, "diagnostics-privacy").as_str()));
    privacy.set_xalign(0.0);
    privacy.set_wrap(true);
    privacy.add_css_class("dim-label");
    root.append(&privacy);

    let scroller = gtk::ScrolledWindow::builder()
        .hexpand(true)
        .vexpand(true)
        .min_content_height(360)
        .build();
    let text = gtk::TextView::builder()
        .editable(false)
        .monospace(true)
        .cursor_visible(false)
        .wrap_mode(gtk::WrapMode::WordChar)
        .build();
    scroller.set_child(Some(&text));
    root.append(&scroller);

    let status = gtk::Label::new(None);
    status.set_xalign(0.0);
    status.set_wrap(true);
    root.append(&status);

    let actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    actions.set_halign(gtk::Align::End);
    let backend = gtk::DropDown::new(
        Some(gtk::StringList::new(&[
            &fl!(I18N, "diagnostics-test-auto"),
            &fl!(I18N, "diagnostics-test-wayland"),
            &fl!(I18N, "diagnostics-test-sdl"),
        ])),
        None::<gtk::Expression>,
    );
    backend.set_tooltip_text(Some(&fl!(I18N, "diagnostics-test-backend-help")));
    let test = gtk::Button::with_label(&fl!(I18N, "diagnostics-test-button"));
    let cursor_result_actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let cursor_captured = gtk::Button::with_label(&fl!(I18N, "diagnostics-test-cursor-captured"));
    let cursor_escaped = gtk::Button::with_label(&fl!(I18N, "diagnostics-test-cursor-escaped"));
    cursor_result_actions.append(&cursor_captured);
    cursor_result_actions.append(&cursor_escaped);
    cursor_result_actions.set_visible(false);
    root.append(&cursor_result_actions);
    let copy = gtk::Button::with_label(&fl!(I18N, "diagnostics-copy"));
    let refresh = gtk::Button::with_label(&fl!(I18N, "diagnostics-refresh"));
    let export = gtk::Button::with_label(&fl!(I18N, "diagnostics-export"));
    let close = gtk::Button::with_label(&fl!(I18N, "close"));
    close.add_css_class("suggested-action");
    actions.append(&backend);
    actions.append(&test);
    actions.append(&copy);
    actions.append(&refresh);
    actions.append(&export);
    actions.append(&close);
    root.append(&actions);
    window.set_child(Some(&root));

    let refresh_text = text.clone();
    let refresh_status = status.clone();
    refresh.connect_clicked(move |_| set_log_text_async(&refresh_text, &refresh_status));

    let test_status = status.clone();
    let test_backend = backend.clone();
    let test_window = window.clone();
    let cursor_results = cursor_result_actions.clone();
    let test_button = test.clone();
    test.connect_clicked(move |_| {
        let (width, height, logical_width, logical_height, monitor_index) =
            active_monitor_dimensions(&test_window);
        let selected_backend = match test_backend.selected() {
            1 => "wayland",
            2 => "sdl",
            _ => "auto",
        }
        .to_owned();
        test_status.set_text(&fl!(
            I18N,
            "diagnostics-test-prompt",
            width = width,
            height = height
        ));
        cursor_results.set_visible(false);
        test_backend.set_sensitive(false);
        let button = test_button.clone();
        let status = test_status.clone();
        let cursor_results = cursor_results.clone();
        relm4::spawn_local(async move {
            let result = gtk::gio::spawn_blocking(move || {
                run_gamescope_window_test(
                    width,
                    height,
                    logical_width,
                    logical_height,
                    monitor_index,
                    &selected_backend,
                )
            })
            .await
            .unwrap_or_else(|_| Err(fl!(I18N, "diagnostics-test-interrupted")));
            button.set_sensitive(true);
            match result {
                Ok(details) => {
                    status.set_text(&format!(
                        "{details}\n{}",
                        fl!(I18N, "diagnostics-test-cursor-question")
                    ));
                    cursor_results.set_visible(true);
                }
                Err(error) => status.set_text(&fl!(I18N, "diagnostics-test-failed", error = error)),
            }
        });
    });

    let captured_status = status.clone();
    let captured_actions = cursor_result_actions.clone();
    let escaped_actions = cursor_result_actions.clone();
    cursor_captured.connect_clicked(move |_| {
        tracing::info!(
            cursor_captured = true,
            "Gamescope diagnostics cursor test result"
        );
        captured_status.set_text(&fl!(I18N, "diagnostics-test-cursor-result-captured"));
        captured_actions.set_visible(false);
    });
    let escaped_status = status.clone();
    cursor_escaped.connect_clicked(move |_| {
        tracing::info!(
            cursor_captured = false,
            "Gamescope diagnostics cursor test result"
        );
        escaped_status.set_text(&fl!(I18N, "diagnostics-test-cursor-result-escaped"));
        escaped_actions.set_visible(false);
    });
    let copy_status = status.clone();
    let copy_view = text.clone();
    let clipboard = gtk::prelude::WidgetExt::display(&window).clipboard();
    let system_info_for_copy = system_info.clone();
    copy.connect_clicked(move |_| {
        let monitor_info = gdk_monitor_diagnostics();
        let view = copy_view.clone();
        let status = copy_status.clone();
        let system_info = system_info_for_copy.clone();
        let clipboard = clipboard.clone();
        relm4::spawn_local(async move {
            let report =
                gtk::gio::spawn_blocking(move || support_report(&system_info, &monitor_info))
                    .await
                    .unwrap_or_else(|_| fl!(I18N, "diagnostics-copy-failed"));
            view.buffer().set_text(&report);
            clipboard.set_text(&report);
            status.set_text(&fl!(I18N, "diagnostics-copied"));
        });
    });
    let close_window = window.clone();
    close.connect_clicked(move |_| close_window.close());

    let export_window = window.clone();
    let export_status = status.clone();
    export.connect_clicked(move |_| {
        let dialog = gtk::FileDialog::builder()
            .title(fl!(I18N, "diagnostics-save-title"))
            .accept_label(fl!(I18N, "diagnostics-export"))
            .initial_name(format!("adrenalina-diagnostico-{}.zip", unix_timestamp()))
            .modal(true)
            .build();
        let parent = export_window.clone();
        let status = export_status.clone();
        let system_info = system_info.clone();
        relm4::spawn_local(async move {
            match dialog.save_future(Some(&parent)).await {
                Ok(file) => {
                    let Some(mut path) = file.path() else {
                        status.set_text(&fl!(I18N, "diagnostics-invalid-path"));
                        return;
                    };
                    if path.extension().is_none_or(|ext| ext != "zip") {
                        path.set_extension("zip");
                    }
                    let destination = path.clone();
                    let monitor_info = gdk_monitor_diagnostics();
                    let result = gtk::gio::spawn_blocking(move || {
                        write_support_bundle(&destination, &system_info, &monitor_info)
                    })
                    .await
                    .unwrap_or_else(|_| Err(anyhow::anyhow!("Diagnostic worker stopped")));
                    match result {
                        Ok(()) => status.set_text(&format!(
                            "{} {}",
                            fl!(I18N, "diagnostics-saved"),
                            path.display()
                        )),
                        Err(err) => status
                            .set_text(&format!("{} {err}", fl!(I18N, "diagnostics-export-failed"))),
                    }
                }
                Err(err)
                    if err.matches(gtk::DialogError::Cancelled)
                        || err.matches(gtk::DialogError::Dismissed) => {}
                Err(err) => {
                    status.set_text(&format!("{} {err}", fl!(I18N, "diagnostics-dialog-failed")))
                }
            }
        });
    });

    window.present();
    set_log_text_async(&text, &status);
}

fn set_log_text_async(view: &gtk::TextView, status: &gtk::Label) {
    let view = view.clone();
    let status = status.clone();
    relm4::spawn_local(async move {
        let text = gtk::gio::spawn_blocking(read_app_log)
            .await
            .unwrap_or_else(|_| fl!(I18N, "diagnostics-log-read-failed"));
        view.buffer().set_text(&text);
        status.set_text("");
    });
}

fn read_app_log() -> String {
    let text = app_log_path()
        .and_then(|path| fs::read(path).ok())
        .map(|bytes| {
            redact_sensitive_paths(&String::from_utf8_lossy(&tail_bytes(
                &bytes,
                MAX_BUNDLE_LOG_BYTES,
            )))
        })
        .filter(|text| !text.is_empty())
        .unwrap_or_else(|| fl!(I18N, "diagnostics-empty-log"));
    text
}

fn write_support_bundle(
    path: &PathBuf,
    system_info: &SystemInfo,
    monitor_info: &str,
) -> anyhow::Result<()> {
    let app_log = app_log_path()
        .and_then(|path| fs::read(path).ok())
        .map(|bytes| {
            redact_sensitive_paths(&String::from_utf8_lossy(tail_bytes(
                &bytes,
                MAX_BUNDLE_LOG_BYTES,
            )))
            .into_bytes()
        })
        .unwrap_or_else(|| b"Log do app ainda indisponivel.\n".to_vec());
    let daemon_log = super::mangohud_setup::host_program(
        "journalctl",
        &[
            "--no-pager",
            "--output=short-iso",
            "--since=24 hours ago",
            "--lines=4000",
            "--unit=lactd.service",
        ],
    )
    .map(|output| {
        let mut bytes = output.stdout;
        if !output.status.success() {
            bytes.extend_from_slice(b"\n[journalctl retornou erro]\n");
            bytes.extend_from_slice(&output.stderr);
        }
        redact_sensitive_paths(&String::from_utf8_lossy(&bytes)).into_bytes()
    })
    .unwrap_or_else(|err| {
        format!(
            "Journal do host indisponível (systemd/journalctl ausente ou sem permissão): {err}\n"
        )
        .into_bytes()
    });

    let mut entries = vec![
        ("adrenalina.log".to_owned(), app_log),
        (
            "lactd-journal.log".to_owned(),
            tail_bytes(&daemon_log, MAX_BUNDLE_LOG_BYTES).to_vec(),
        ),
        (
            "system-info.json".to_owned(),
            serde_json::to_vec_pretty(system_info)?,
        ),
        (
            "environment.txt".to_owned(),
            system_diagnostics(monitor_info).into_bytes(),
        ),
    ];
    entries.extend(host_gamescope_logs());
    // The previous bounded log is useful when a crash or restart split an issue.
    if let Some(previous) = app_log_path().map(|path| path.with_extension("log.1"))
        && let Ok(bytes) = fs::read(previous)
    {
        entries.push((
            "adrenalina-previous.log".to_owned(),
            redact_sensitive_paths(&String::from_utf8_lossy(tail_bytes(
                &bytes,
                MAX_BUNDLE_LOG_BYTES,
            )))
            .into_bytes(),
        ));
    }
    write_zip(path, &entries)?;
    Ok(())
}

fn host_gamescope_logs() -> Vec<(String, Vec<u8>)> {
    let Some(home) = host_home_path() else {
        return Vec::new();
    };
    let candidates = [
        (
            "Steam Flatpak",
            ".var/app/com.valvesoftware.Steam/config/MangoHud/embergamescope-launch.log",
        ),
        ("Steam nativa", ".config/MangoHud/embergamescope-launch.log"),
        (
            "Heroic Flatpak",
            ".var/app/com.heroicgameslauncher.hgl/config/MangoHud/embergamescope-launch.log",
        ),
        (
            "Sessão Steam Gamescope",
            ".var/app/com.valvesoftware.Steam/config/MangoHud/embersteam-gamescope.log",
        ),
    ];
    let mut logs = Vec::new();
    for (label, relative) in candidates {
        for (suffix, relative) in [
            ("", relative.to_owned()),
            ("-previous", format!("{relative}.1")),
        ] {
            let path = home.join(relative).to_string_lossy().into_owned();
            let Ok(output) = super::mangohud_setup::host_program("cat", &[&path]) else {
                continue;
            };
            if !output.status.success() || output.stdout.is_empty() {
                continue;
            }
            let bytes = tail_bytes(&output.stdout, MAX_BUNDLE_LOG_BYTES);
            let text = String::from_utf8_lossy(bytes);
            let redacted = redact_path(&redact_home(&text), &home).into_bytes();
            logs.push((format!("gamescope-{label}{suffix}.log"), redacted));
        }
    }
    logs
}

fn host_home_path() -> Option<PathBuf> {
    super::mangohud_setup::host_program("printenv", &["HOME"])
        .ok()
        .filter(|output| output.status.success())
        .map(|output| PathBuf::from(String::from_utf8_lossy(&output.stdout).trim()))
        .filter(|home| !home.as_os_str().is_empty())
}

fn system_diagnostics(monitor_info: &str) -> String {
    let mut out = String::from("Adrenalina support diagnostics\n");
    out.push_str(&format!("App version: {}\n", env!("CARGO_PKG_VERSION")));
    out.push_str(&format!("\n{monitor_info}\n"));
    for key in [
        "XDG_SESSION_TYPE",
        "XDG_CURRENT_DESKTOP",
        "DESKTOP_SESSION",
        "FLATPAK_ID",
        "LANG",
        "LC_ALL",
    ] {
        if let Some(value) = std::env::var_os(key) {
            out.push_str(&format!("{key}: {}\n", value.to_string_lossy()));
        }
    }
    let host_home = super::mangohud_setup::host_program("printenv", &["HOME"])
        .ok()
        .filter(|output| output.status.success())
        .map(|output| PathBuf::from(String::from_utf8_lossy(&output.stdout).trim()));
    if let Some(home) = host_home {
        let installations = super::mangohud_setup::steam_installations(&home);
        out.push_str("\nSteam installations detected on host:\n");
        if installations.is_empty() {
            out.push_str("None detected in standard paths or host Steam environment variables.\n");
        } else {
            for root in installations {
                let kind = if root
                    .to_string_lossy()
                    .contains(".var/app/com.valvesoftware.Steam/")
                {
                    "Flatpak"
                } else if root.to_string_lossy().contains("/snap/") {
                    "Snap"
                } else {
                    "Native/custom"
                };
                let display_path = root
                    .display()
                    .to_string()
                    .replace(home.to_string_lossy().as_ref(), "~");
                out.push_str(&format!("- {kind}: {display_path}\n"));
            }
        }
    } else {
        out.push_str("\nHost HOME unavailable; Steam installation paths were not enumerated.\n");
    }
    match super::mangohud_setup::host_vkbasalt_architectures() {
        Ok((elf64, elf32)) => out.push_str(&format!(
            "\nHost vkBasalt Vulkan library architectures: ELF64={elf64}, ELF32={elf32}\n"
        )),
        Err(error) => out.push_str(&format!("\nHost vkBasalt check failed: {error}\n")),
    }
    for (program, args) in [
        ("cat", vec!["/etc/os-release"]),
        ("uname", vec!["-a"]),
        (
            "systemctl",
            vec![
                "show",
                "lactd.service",
                "--property=ActiveState,SubState,FragmentPath",
            ],
        ),
        (
            "flatpak",
            vec!["info", "--show-runtime", "com.valvesoftware.Steam"],
        ),
        (
            "flatpak",
            vec!["info", "--show-runtime", "com.heroicgameslauncher.hgl"],
        ),
        ("mangohud", vec!["--version"]),
        ("pkcheck", vec!["--version"]),
        ("flatpak-spawn", vec!["--version"]),
        ("gamescope", vec!["--version"]),
        ("xrandr", vec!["--current"]),
        (
            "gsettings",
            vec!["get", "org.gnome.mutter", "experimental-features"],
        ),
        (
            "gdbus",
            vec![
                "call",
                "--session",
                "--dest",
                "org.gnome.Mutter.DisplayConfig",
                "--object-path",
                "/org/gnome/Mutter/DisplayConfig",
                "--method",
                "org.gnome.Mutter.DisplayConfig.GetCurrentState",
            ],
        ),
        ("vulkaninfo", vec!["--summary"]),
    ] {
        out.push_str(&format!("\nHost: {program} {}\n", args.join(" ")));
        match super::mangohud_setup::host_program(program, &args) {
            Ok(output) => {
                out.push_str(&String::from_utf8_lossy(tail_bytes(
                    &output.stdout,
                    MAX_BUNDLE_LOG_BYTES,
                )));
                out.push_str(&String::from_utf8_lossy(tail_bytes(
                    &output.stderr,
                    MAX_BUNDLE_LOG_BYTES,
                )));
                out.push_str(&format!("\nExit status: {}\n", output.status));
            }
            Err(error) => out.push_str(&format!("Unavailable: {error}\n")),
        }
    }
    out.push_str("\nSteam execution environment (may be DistroShelf/Distrobox):\n");
    for (program, args) in [
        (
            "sh",
            vec!["-c", "command -v mangohud; command -v gamescope"],
        ),
        ("gamescope", vec!["--version"]),
        ("vulkaninfo", vec!["--summary"]),
    ] {
        out.push_str(&format!(
            "\nSteam environment: {program} {}\n",
            args.join(" ")
        ));
        match super::mangohud_setup::native_steam_program(program, &args) {
            Ok(output) => {
                out.push_str(&String::from_utf8_lossy(tail_bytes(
                    &output.stdout,
                    MAX_BUNDLE_LOG_BYTES,
                )));
                out.push_str(&String::from_utf8_lossy(tail_bytes(
                    &output.stderr,
                    MAX_BUNDLE_LOG_BYTES,
                )));
                out.push_str(&format!("\nExit status: {}\n", output.status));
            }
            Err(error) => out.push_str(&format!("Unavailable: {error}\n")),
        }
    }
    redact_sensitive_paths(&out)
}

fn active_monitor_dimensions(window: &gtk::Window) -> (u32, u32, u32, u32, Option<u32>) {
    let Some(display) = gtk::gdk::Display::default() else {
        return (1920, 1080, 1920, 1080, None);
    };
    let monitor = window
        .native()
        .and_then(|native| native.surface())
        .and_then(|surface| display.monitor_at_surface(&surface))
        .or_else(|| {
            display
                .monitors()
                .item(0)
                .and_then(|item| item.downcast::<gtk::gdk::Monitor>().ok())
        });
    let Some(monitor) = monitor else {
        return (1920, 1080, 1920, 1080, None);
    };
    let geometry = monitor.geometry();
    let scale = monitor.scale().max(1.0);
    let size = (
        ((geometry.width().max(320) as f64) * scale).round() as u32,
        ((geometry.height().max(320) as f64) * scale).round() as u32,
    );
    let monitors = display.monitors();
    let index = (0..monitors.n_items()).find(|index| {
        monitors
            .item(*index)
            .and_then(|item| item.downcast::<gtk::gdk::Monitor>().ok())
            .is_some_and(|candidate| candidate.connector() == monitor.connector())
    });
    (
        size.0,
        size.1,
        geometry.width().max(320) as u32,
        geometry.height().max(320) as u32,
        index,
    )
}

fn gdk_monitor_diagnostics() -> String {
    let mut out =
        String::from("Monitores detectados pelo GDK (geometria lógica e pixels estimados):\n");
    let Some(display) = gtk::gdk::Display::default() else {
        out.push_str("GDK display indisponível nesta sessão.\n");
        return out;
    };
    let monitors = display.monitors();
    for index in 0..monitors.n_items() {
        let Some(monitor) = monitors
            .item(index)
            .and_then(|item| item.downcast::<gtk::gdk::Monitor>().ok())
        else {
            continue;
        };
        let geometry = monitor.geometry();
        let scale = monitor.scale();
        let connector = monitor
            .connector()
            .map(|value| value.to_string())
            .unwrap_or_else(|| format!("monitor-{index}"));
        out.push_str(&format!(
            "- {connector}: posição lógica {},{}; tamanho lógico {}×{}; escala {}; pixels estimados {}×{}; taxa={} mHz\n",
            geometry.x(), geometry.y(), geometry.width(), geometry.height(), scale,
            (f64::from(geometry.width()) * scale).round() as i32,
            (f64::from(geometry.height()) * scale).round() as i32,
            monitor.refresh_rate()
        ));
    }
    out
}

fn support_report(system_info: &SystemInfo, monitor_info: &str) -> String {
    let mut report = system_diagnostics(monitor_info);
    report.push_str("\nLog recente do Adrenalina:\n");
    report.push_str(&read_app_log());
    report.push_str("\n\nInformações detectadas pelo app:\n");
    report.push_str(&serde_json::to_string_pretty(system_info).unwrap_or_default());
    for (name, bytes) in host_gamescope_logs() {
        report.push_str(&format!("\n\n{name}:\n"));
        report.push_str(&String::from_utf8_lossy(&bytes));
    }
    report
}

fn run_gamescope_window_test(
    width: u32,
    height: u32,
    logical_width: u32,
    logical_height: u32,
    monitor_index: Option<u32>,
    requested_backend: &str,
) -> Result<String, String> {
    let executable = PathBuf::from("/app/gamescope/bin/gamescope-brokey");
    if !executable.is_file() {
        return Err(fl!(I18N, "diagnostics-test-missing").to_string());
    }
    let session = std::env::var("XDG_SESSION_TYPE").unwrap_or_default();
    let wayland_name = std::env::var("WAYLAND_DISPLAY").unwrap_or_default();
    let wayland_path = if wayland_name.starts_with('/') {
        PathBuf::from(&wayland_name)
    } else {
        std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .unwrap_or_default()
            .join(&wayland_name)
    };
    let wayland_available = !wayland_name.is_empty()
        && std::fs::symlink_metadata(&wayland_path)
            .is_ok_and(|metadata| metadata.file_type().is_socket());
    let backend = match requested_backend {
        "wayland" if wayland_available => "wayland",
        "wayland" => return Err(fl!(I18N, "diagnostics-test-no-wayland").to_string()),
        "sdl" => "sdl",
        _ if session == "wayland" && wayland_available => "wayland",
        _ => "sdl",
    };
    let selected_monitor = monitor_index.unwrap_or(0);
    let (width, height) = if backend == "sdl" {
        super::mangohud_setup::host_program("xrandr", &["--current"])
            .ok()
            .filter(|output| output.status.success())
            .and_then(|output| parse_xrandr_output_geometry(&output.stdout, selected_monitor))
            .unwrap_or((logical_width, logical_height))
    } else {
        super::mangohud_setup::host_program(
            "gdbus",
            &[
                "call",
                "--session",
                "--dest",
                "org.gnome.Mutter.DisplayConfig",
                "--object-path",
                "/org/gnome/Mutter/DisplayConfig",
                "--method",
                "org.gnome.Mutter.DisplayConfig.GetCurrentState",
            ],
        )
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| {
            parse_mutter_active_mode(&String::from_utf8_lossy(&output.stdout), selected_monitor)
        })
        .unwrap_or((width, height))
    };
    let probe_client = std::env::current_exe().map_err(|error| error.to_string())?;
    let mut command = Command::new(executable);
    command
        .arg("--backend")
        .arg(backend)
        .arg("-w")
        .arg(width.to_string())
        .arg("-h")
        .arg(height.to_string())
        .arg("-W")
        .arg(width.to_string())
        .arg("-H")
        .arg(height.to_string())
        .arg("-f")
        .arg("--force-grab-cursor");
    if let Some(index) = monitor_index {
        command.arg("--display-index").arg(index.to_string());
    }
    command
        .arg("--")
        .arg(probe_client)
        .arg("--gamescope-test-client")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env(
            "LD_LIBRARY_PATH",
            prepend_path(
                "/app/gamescope/lib:/app/lib:/usr/lib/sdk/llvm22/lib",
                "LD_LIBRARY_PATH",
            ),
        )
        .env("PATH", prepend_path("/app/gamescope/bin", "PATH"))
        .env(
            "XDG_DATA_DIRS",
            prepend_path("/app/gamescope/share:/app/share", "XDG_DATA_DIRS"),
        )
        .env("WLR_XWAYLAND", "/app/gamescope/bin/Xwayland");
    if backend == "sdl" {
        command
            .env("SDL_VIDEODRIVER", "x11")
            .env_remove("WAYLAND_DISPLAY");
    }
    let mut child = command.spawn().map_err(|error| error.to_string())?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "Gamescope test stdout pipe was unavailable".to_owned())?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| "Gamescope test stderr pipe was unavailable".to_owned())?;
    let stdout_reader = thread::spawn(move || read_limited_stream(stdout, MAX_BUNDLE_LOG_BYTES));
    let stderr_reader = thread::spawn(move || read_limited_stream(stderr, MAX_BUNDLE_LOG_BYTES));
    let started = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => {
                let stdout = join_reader(stdout_reader, "stdout");
                let stderr = join_reader(stderr_reader, "stderr");
                tracing::info!(backend, status = %status, stdout = %redact_home(&stdout), stderr = %redact_home(&stderr), "Gamescope diagnostics window test finished");
                let success = fl!(
                    I18N,
                    "diagnostics-test-success",
                    backend = backend,
                    width = width,
                    height = height,
                    seconds = started.elapsed().as_secs()
                );
                let surface = parse_probe_surface(&stdout)
                    .map(|(actual_width, actual_height)| {
                        let matches = if actual_width == width && actual_height == height {
                            fl!(I18N, "diagnostics-yes")
                        } else {
                            fl!(I18N, "diagnostics-no")
                        };
                        fl!(
                            I18N,
                            "diagnostics-test-surface",
                            actual_width = actual_width,
                            actual_height = actual_height,
                            width = width,
                            height = height,
                            matches = matches,
                            fullscreen = parse_probe_fullscreen(&stdout)
                                .map(|fullscreen| {
                                    if fullscreen {
                                        fl!(I18N, "diagnostics-yes")
                                    } else {
                                        fl!(I18N, "diagnostics-no")
                                    }
                                })
                                .unwrap_or_else(|| fl!(I18N, "diagnostics-test-fullscreen-unknown"))
                        )
                    })
                    .unwrap_or_else(|| fl!(I18N, "diagnostics-test-surface-unknown"));
                return Ok(format!("{success}\n{surface}"));
            }
            Ok(Some(status)) => {
                let stdout = join_reader(stdout_reader, "stdout");
                let stderr = join_reader(stderr_reader, "stderr");
                tracing::warn!(backend, status = %status, stdout = %redact_home(&stdout), stderr = %redact_home(&stderr), "Gamescope diagnostics window test failed");
                return Err(fl!(
                    I18N,
                    "diagnostics-test-exited",
                    status = status.code().unwrap_or(-1)
                )
                .to_string());
            }
            Ok(None) if started.elapsed() >= Duration::from_secs(15) => {
                let _ = child.kill();
                let _ = child.wait();
                let stdout = join_reader(stdout_reader, "stdout");
                let stderr = join_reader(stderr_reader, "stderr");
                tracing::warn!(backend, stdout = %redact_home(&stdout), stderr = %redact_home(&stderr), "Gamescope diagnostics window test timed out");
                return Err(fl!(I18N, "diagnostics-test-timeout").to_string());
            }
            Ok(None) => thread::sleep(Duration::from_millis(100)),
            Err(error) => return Err(error.to_string()),
        }
    }
}

fn prepend_path(prefix: &str, variable: &str) -> std::ffi::OsString {
    let mut value = std::ffi::OsString::from(prefix);
    if let Some(existing) = std::env::var_os(variable).filter(|path| !path.is_empty()) {
        value.push(":");
        value.push(existing);
    }
    value
}

fn read_limited_stream(mut stream: impl Read, limit: usize) -> io::Result<String> {
    let mut output = Vec::new();
    let mut buffer = [0u8; 4096];
    loop {
        let read = stream.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        if output.len() < limit {
            let retained = read.min(limit - output.len());
            output.extend_from_slice(&buffer[..retained]);
        }
    }
    Ok(String::from_utf8_lossy(&output).into_owned())
}

fn join_reader(reader: thread::JoinHandle<io::Result<String>>, stream: &str) -> String {
    match reader.join() {
        Ok(Ok(output)) => output,
        Ok(Err(error)) => {
            tracing::warn!(stream, %error, "Could not read Gamescope diagnostics output");
            String::new()
        }
        Err(_) => {
            tracing::warn!(stream, "Gamescope diagnostics output reader panicked");
            String::new()
        }
    }
}

fn parse_probe_surface(output: &str) -> Option<(u32, u32)> {
    let line = output
        .lines()
        .find(|line| line.starts_with("ADRENALINA_GAMESCOPE_PROBE_SURFACE="))?;
    let (width, height) = line
        .trim_start_matches("ADRENALINA_GAMESCOPE_PROBE_SURFACE=")
        .split_once('x')?;
    let width = width.parse().ok()?;
    let height = height.parse().ok()?;
    ((320..=16384).contains(&width) && (320..=16384).contains(&height)).then_some((width, height))
}

fn parse_probe_fullscreen(output: &str) -> Option<bool> {
    let line = output
        .lines()
        .find(|line| line.starts_with("ADRENALINA_GAMESCOPE_PROBE_FULLSCREEN="))?;
    match line.trim_start_matches("ADRENALINA_GAMESCOPE_PROBE_FULLSCREEN=") {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

fn redact_home(text: &str) -> String {
    let Some(home) = std::env::var_os("HOME") else {
        return text.to_owned();
    };
    let home = home.to_string_lossy();
    if home.is_empty() {
        text.to_owned()
    } else {
        redact_path(text, PathBuf::from(home.as_ref()).as_path())
    }
}

fn redact_path(text: &str, home: &std::path::Path) -> String {
    let home = home.to_string_lossy();
    if home.is_empty() {
        text.to_owned()
    } else {
        text.replace(home.as_ref(), "~")
    }
}

fn redact_sensitive_paths(text: &str) -> String {
    let redacted = redact_home(text);
    host_home_path().map_or(redacted.clone(), |home| redact_path(&redacted, &home))
}

fn parse_xrandr_output_geometry(output: &[u8], selected_index: u32) -> Option<(u32, u32)> {
    let output = String::from_utf8_lossy(output);
    let active_outputs = output
        .lines()
        .filter(|line| line.split_whitespace().any(|field| field == "connected"))
        .filter_map(|line| {
            line.split_whitespace()
                .find(|field| is_xrandr_geometry(field))
                .and_then(parse_xrandr_geometry)
        });
    active_outputs.skip(selected_index as usize).next()
}

fn parse_mutter_active_mode(output: &str, selected_index: u32) -> Option<(u32, u32)> {
    let mut modes = Vec::new();
    let mut marker_offset = 0;
    while let Some(relative_marker) = output[marker_offset..].find("'is-current': <true>") {
        let marker = marker_offset + relative_marker;
        let mut search_end = marker;
        while let Some(quote_end) = output[..search_end].rfind('\'') {
            let Some(quote_start) = output[..quote_end].rfind('\'') else {
                break;
            };
            let candidate = &output[quote_start + 1..quote_end];
            if let Some(dimensions) = candidate.split_once('@').map(|(mode, _)| mode)
                && let Some((width, height)) = parse_mode_dimensions(dimensions)
            {
                modes.push((width, height));
                break;
            }
            search_end = quote_start;
        }
        marker_offset = marker + "'is-current': <true>".len();
    }
    modes.get(selected_index as usize).copied()
}

fn parse_mode_dimensions(value: &str) -> Option<(u32, u32)> {
    let (width, height) = value.split_once('x')?;
    let width = width.parse().ok()?;
    let height = height.parse().ok()?;
    ((320..=16384).contains(&width) && (320..=16384).contains(&height)).then_some((width, height))
}

fn is_xrandr_geometry(field: &str) -> bool {
    field
        .split_once('+')
        .is_some_and(|(size, _)| size.contains('x'))
}

fn parse_xrandr_geometry(field: &str) -> Option<(u32, u32)> {
    let dimensions = field.split_once('+')?.0;
    let (width, height) = dimensions.split_once('x')?;
    let width = width.parse().ok()?;
    let height = height.parse().ok()?;
    ((320..=16384).contains(&width) && (320..=16384).contains(&height)).then_some((width, height))
}

fn tail_bytes(bytes: &[u8], max_bytes: usize) -> &[u8] {
    let start = bytes.len().saturating_sub(max_bytes);
    // Start on a line boundary so exported logs remain readable.
    let start = if start == 0 {
        0
    } else {
        bytes[start..]
            .iter()
            .position(|byte| *byte == b'\n')
            .map_or(start, |offset| start + offset + 1)
    };
    &bytes[start..]
}

fn unix_timestamp() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

// A compact ZIP writer using the standard "store" method keeps this feature
// dependency-free and interoperable with common archive tools.
fn write_zip(path: &PathBuf, entries: &[(String, Vec<u8>)]) -> anyhow::Result<()> {
    let mut file = File::create(path)?;
    let mut central = Vec::new();
    let mut offset = 0u32;
    for (name, data) in entries {
        let name = name.as_bytes();
        anyhow::ensure!(
            name.len() <= u16::MAX as usize,
            "ZIP entry name is too long"
        );
        anyhow::ensure!(data.len() <= u32::MAX as usize, "ZIP entry is too large");
        let crc = crc32(data);
        let size = data.len() as u32;
        let mut local = Vec::with_capacity(30 + name.len());
        push_u32(&mut local, 0x0403_4b50);
        push_u16(&mut local, 20);
        push_u16(&mut local, 0x0800); // UTF-8 names
        push_u16(&mut local, 0); // stored, no compression
        push_u16(&mut local, 0);
        push_u16(&mut local, 0x0021); // fixed DOS date: 1980-01-01
        push_u32(&mut local, crc);
        push_u32(&mut local, size);
        push_u32(&mut local, size);
        push_u16(&mut local, name.len() as u16);
        push_u16(&mut local, 0);
        local.extend_from_slice(name);
        file.write_all(&local)?;
        file.write_all(data)?;

        push_u32(&mut central, 0x0201_4b50);
        push_u16(&mut central, 20);
        push_u16(&mut central, 20);
        push_u16(&mut central, 0x0800);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0x0021);
        push_u32(&mut central, crc);
        push_u32(&mut central, size);
        push_u32(&mut central, size);
        push_u16(&mut central, name.len() as u16);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u32(&mut central, 0);
        push_u32(&mut central, offset);
        central.extend_from_slice(name);
        offset = offset
            .checked_add(local.len() as u32)
            .and_then(|value| value.checked_add(size))
            .ok_or_else(|| anyhow::anyhow!("ZIP archive exceeds ZIP32 limits"))?;
    }
    let central_offset = offset;
    file.write_all(&central)?;
    let count = u16::try_from(entries.len())?;
    let central_size = u32::try_from(central.len())?;
    let mut end = Vec::with_capacity(22);
    push_u32(&mut end, 0x0605_4b50);
    push_u16(&mut end, 0);
    push_u16(&mut end, 0);
    push_u16(&mut end, count);
    push_u16(&mut end, count);
    push_u32(&mut end, central_size);
    push_u32(&mut end, central_offset);
    push_u16(&mut end, 0);
    file.write_all(&end)?;
    file.flush()?;
    Ok(())
}

fn push_u16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn push_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & (0u32.wrapping_sub(crc & 1)));
        }
    }
    !crc
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_surface_parser_accepts_only_bounded_dimensions() {
        assert_eq!(
            parse_probe_surface("noise\nADRENALINA_GAMESCOPE_PROBE_SURFACE=1920x1080\n"),
            Some((1920, 1080))
        );
        assert_eq!(
            parse_probe_surface("ADRENALINA_GAMESCOPE_PROBE_SURFACE=120x1080"),
            None
        );
        assert_eq!(
            parse_probe_surface("ADRENALINA_GAMESCOPE_PROBE_SURFACE=99999x1080"),
            None
        );
        assert_eq!(
            parse_probe_surface("ADRENALINA_GAMESCOPE_PROBE_SURFACE=invalid"),
            None
        );
    }

    #[test]
    fn probe_fullscreen_parser_accepts_only_boolean_state() {
        assert_eq!(
            parse_probe_fullscreen("ADRENALINA_GAMESCOPE_PROBE_FULLSCREEN=true\n"),
            Some(true)
        );
        assert_eq!(
            parse_probe_fullscreen("ADRENALINA_GAMESCOPE_PROBE_FULLSCREEN=false\n"),
            Some(false)
        );
        assert_eq!(
            parse_probe_fullscreen("ADRENALINA_GAMESCOPE_PROBE_FULLSCREEN=unknown\n"),
            None
        );
        assert_eq!(parse_probe_fullscreen(""), None);
    }

    #[test]
    fn xrandr_parser_selects_active_output_and_rejects_invalid_modes() {
        let output = b"Screen 0: minimum 8 x 8, current 4480 x 1440, maximum 32767 x 32767\nHDMI-1 connected primary 2560x1440+0+0 (normal)\nDP-1 connected 1920x1080+2560+0 (normal)\nDP-2 disconnected (normal)\n";
        assert_eq!(parse_xrandr_output_geometry(output, 0), Some((2560, 1440)));
        assert_eq!(parse_xrandr_output_geometry(output, 1), Some((1920, 1080)));
        assert_eq!(parse_xrandr_output_geometry(output, 2), None);
        assert_eq!(
            parse_xrandr_output_geometry(
                b"Screen 0: minimum 8 x 8, current 100 x 100, maximum 4096 x 4096\nHDMI-1 connected 100x100+0+0 (normal)\n",
                0
            ),
            None
        );
    }

    #[test]
    fn mutter_parser_selects_active_physical_mode_per_monitor() {
        let output = "([('HDMI-1', [('1280x720@60.000', 1, 1, 0.0, 0.0, [], {}), ('1920x1080@60.000', 2, 2, 0.0, 0.0, [], {'is-current': <true>})]), ('DP-1', [('2560x1440@144.000', 3, 3, 0.0, 0.0, [], {'is-current': <true>})])], {})";
        assert_eq!(parse_mutter_active_mode(output, 0), Some((1920, 1080)));
        assert_eq!(parse_mutter_active_mode(output, 1), Some((2560, 1440)));
        assert_eq!(parse_mutter_active_mode(output, 2), None);
        assert_eq!(parse_mode_dimensions("1920x1080"), Some((1920, 1080)));
        assert_eq!(parse_mode_dimensions("64000x1080"), None);
    }

    #[test]
    fn redact_host_home_replaces_user_path_in_diagnostics() {
        assert_eq!(
            redact_path(
                "/home/luis/.config/Steam/log.txt",
                PathBuf::from("/home/luis").as_path()
            ),
            "~/.config/Steam/log.txt"
        );
        assert_eq!(
            redact_path("no user path", PathBuf::from("/home/luis").as_path()),
            "no user path"
        );
    }

    #[test]
    fn bounded_stream_reader_keeps_only_the_requested_prefix() {
        assert_eq!(read_limited_stream(&b"abcdef"[..], 4).unwrap(), "abcd");
    }
}

pub(crate) struct LogWriter(Arc<Mutex<File>>);

impl LogWriter {
    pub(crate) fn new(file: Arc<Mutex<File>>) -> Self {
        Self(file)
    }
}

impl Write for LogWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .map_err(|_| io::Error::other("log file lock is poisoned"))?
            .write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0
            .lock()
            .map_err(|_| io::Error::other("log file lock is poisoned"))?
            .flush()
    }
}
