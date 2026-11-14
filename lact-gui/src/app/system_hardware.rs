use crate::app::components::{info_row::InfoRow, page_section::PageSection};
use gtk::{
    glib::{self, ControlFlow},
    prelude::*,
};
use std::{
    fs,
    process::{Command, Output},
    sync::mpsc,
    time::Duration,
};

#[derive(Clone)]
struct HardwareGroup {
    title: String,
    fields: Vec<(String, String)>,
}

pub(super) async fn vulkan_summary(gpu_id: String) -> Option<lact_schema::VulkanInfo> {
    gtk::gio::spawn_blocking(move || {
        let output = Command::new("/app/bin/ember-vulkan-summary")
            .arg(gpu_id)
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let text = String::from_utf8(output.stdout).ok()?;
        let mut lines = text.lines();
        let device_name = lines.next()?.to_owned();
        let api_version = lines.next()?.to_owned();
        let driver_name = lines
            .next()
            .filter(|line| !line.is_empty())
            .map(str::to_owned);
        let driver_info = lines
            .next()
            .filter(|line| !line.is_empty())
            .map(str::to_owned);
        Some(lact_schema::VulkanInfo {
            device_name,
            api_version,
            driver: lact_schema::VulkanDriverInfo {
                name: driver_name,
                info: driver_info,
                ..Default::default()
            },
            ..Default::default()
        })
    })
    .await
    .ok()
    .flatten()
}

pub(super) fn widget() -> gtk::Widget {
    let section = gtk::Box::new(gtk::Orientation::Vertical, 6);
    let title = gtk::Label::new(Some("SISTEMA E HARDWARE"));
    title.set_halign(gtk::Align::Start);
    title.add_css_class("ember-section-title");
    section.append(&title);

    let description = gtk::Label::new(Some(
        "Especificações detectadas no sistema. Alguns detalhes dependem do que o kernel e o Flatpak permitem ler.",
    ));
    description.set_halign(gtk::Align::Start);
    description.set_wrap(true);
    description.add_css_class("home-eyebrow");
    section.append(&description);

    let status = gtk::Label::new(Some("Lendo informações do hardware…"));
    status.set_halign(gtk::Align::Start);
    status.add_css_class("home-eyebrow");
    section.append(&status);

    let groups_box = gtk::Box::new(gtk::Orientation::Vertical, 10);
    section.append(&groups_box);

    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(collect_hardware());
    });
    let groups_for_result = groups_box.clone();
    let status_for_result = status.clone();
    glib::timeout_add_local(Duration::from_millis(100), move || match rx.try_recv() {
        Ok(groups) => {
            for group in &groups {
                groups_for_result.append(&group_section(group));
            }
            status_for_result.set_text(&format!(
                "{} grupos de componentes encontrados",
                groups.len()
            ));
            ControlFlow::Break
        }
        Err(mpsc::TryRecvError::Empty) => ControlFlow::Continue,
        Err(mpsc::TryRecvError::Disconnected) => {
            status_for_result.set_text("Não foi possível ler as informações do sistema.");
            ControlFlow::Break
        }
    });

    section.upcast()
}

pub(super) fn diagnostics_widget(
    daemon_version: &str,
    daemon_version_current: bool,
    embedded_daemon: bool,
) -> gtk::Widget {
    let section = PageSection::default();
    section.set_property("name", "DIAGNÓSTICO DO APLICATIVO");

    let content = gtk::Box::new(gtk::Orientation::Vertical, 8);
    let status = gtk::Label::new(Some("Preparando verificações…"));
    status.set_halign(gtk::Align::Start);
    status.set_wrap(true);
    status.add_css_class("home-eyebrow");
    content.append(&status);

    let rows = gtk::Box::new(gtk::Orientation::Vertical, 4);
    content.append(&rows);

    let refresh = gtk::Button::with_label("Atualizar diagnóstico");
    refresh.set_halign(gtk::Align::Start);
    content.append(&refresh);

    let daemon_version = daemon_version.to_owned();
    let app_version = env!("CARGO_PKG_VERSION").to_owned();
    let run_refresh = std::rc::Rc::new({
        let refresh = refresh.clone();
        let status = status.clone();
        let rows = rows.clone();
        move || {
            refresh_diagnostics(
                &refresh,
                &status,
                &rows,
                &app_version,
                &daemon_version,
                daemon_version_current,
                embedded_daemon,
            );
        }
    });
    let refresh_now = run_refresh.clone();
    refresh.connect_clicked(move |_| refresh_now());
    run_refresh();

    section.append_child(&content);
    section.upcast()
}

fn refresh_diagnostics(
    button: &gtk::Button,
    status: &gtk::Label,
    rows: &gtk::Box,
    app_version: &str,
    daemon_version: &str,
    daemon_version_current: bool,
    embedded_daemon: bool,
) {
    button.set_sensitive(false);
    status.set_text("Consultando o Flatpak e os caminhos de log…");
    while let Some(child) = rows.first_child() {
        rows.remove(&child);
    }

    let app_version = app_version.to_owned();
    let daemon_version = daemon_version.to_owned();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let items = collect_diagnostics(
            &app_version,
            &daemon_version,
            daemon_version_current,
            embedded_daemon,
        );
        let _ = tx.send(items);
    });

    let button = button.clone();
    let status = status.clone();
    let rows = rows.clone();
    glib::timeout_add_local(Duration::from_millis(100), move || match rx.try_recv() {
        Ok(items) => {
            for (name, value) in &items {
                rows.append(&diagnostic_row(name, value));
            }
            status.set_text("Verificações concluídas. Itens de runtime são informativos; só o jogo confirma o efeito gráfico.");
            button.set_sensitive(true);
            ControlFlow::Break
        }
        Err(mpsc::TryRecvError::Empty) => ControlFlow::Continue,
        Err(mpsc::TryRecvError::Disconnected) => {
            status.set_text("Não foi possível concluir o diagnóstico.");
            button.set_sensitive(true);
            ControlFlow::Break
        }
    });
}

fn diagnostic_row(name: &str, value: &str) -> gtk::Widget {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    row.add_css_class("ember-info-row");
    let name_label = gtk::Label::new(Some(name));
    name_label.set_halign(gtk::Align::Start);
    name_label.set_hexpand(true);
    name_label.set_wrap(true);
    row.append(&name_label);
    let value_label = gtk::Label::new(Some(value));
    value_label.set_halign(gtk::Align::End);
    value_label.set_wrap(true);
    row.append(&value_label);
    row.upcast()
}

fn collect_diagnostics(
    app_version: &str,
    daemon_version: &str,
    daemon_version_current: bool,
    embedded_daemon: bool,
) -> Vec<(String, String)> {
    let mut items = vec![
        ("Versão do Adrenalina".into(), app_version.into()),
        (
            "Daemon LACT".into(),
            if embedded_daemon {
                format!("Embutido · {daemon_version} · controles podem ser limitados")
            } else if daemon_version_current {
                format!("Serviço do sistema · {daemon_version} · compatível")
            } else {
                format!("Serviço do sistema · {daemon_version} · versão divergente")
            },
        ),
    ];

    items.push((
        "Ponte Flatpak para o host".into(),
        match host_flatpak(&["--version"]) {
            Ok(version) => format!("Disponível · {}", version.trim()),
            Err(error) => format!("Indisponível · {error}"),
        },
    ));

    items.push((
        "MangoHud do Adrenalina".into(),
        if std::path::Path::new("/app/mangohud/bin/mangohud").is_file()
            && std::path::Path::new("/app/mangohud/bin/mangoapp").is_file()
        {
            "Incluído · MangoHud e MangoApp v0.8.4".into()
        } else {
            "Não incluído nesta versão do Adrenalina".into()
        },
    ));

    items.push((
        "vkBasalt do Adrenalina".into(),
        if std::path::Path::new("/app/vkbasalt/share/vulkan/implicit_layer.d/vkBasalt.json")
            .is_file()
            && std::path::Path::new("/app/vkbasalt/lib/x86_64-linux-gnu/vkbasalt/libvkbasalt.so")
                .is_file()
        {
            "Incluído · camada Vulkan vkBasalt 0.3.2.10".into()
        } else {
            "Não incluído nesta versão do Adrenalina".into()
        },
    ));

    for (name, app_id) in [
        ("Steam", "com.valvesoftware.Steam"),
        ("Heroic", "com.heroicgameslauncher.hgl"),
    ] {
        match host_flatpak(&["info", "--show-runtime", app_id]) {
            Ok(runtime) => {
                items.push((format!("Runtime {name}"), runtime.trim().to_owned()));
            }
            Err(error) => items.push((
                format!("Launcher {name}"),
                format!("Não detectado ou sem acesso · {error}"),
            )),
        }
    }

    let log_status = log_directory_status();
    items.push(("Pasta de logs MangoHud".into(), log_status));
    items
}

fn extension_ref(extension_output: &str, extension_id: &str) -> Option<String> {
    extension_output
        .split("\n     Extension: ")
        .find_map(|block| {
            if !block.contains(&format!("ID: {extension_id}")) {
                return None;
            }
            let reference = block.lines().next()?.trim().strip_prefix("runtime/")?;
            Some(format!("runtime/{reference}"))
        })
}

fn log_directory_status() -> String {
    let sandbox_home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    let host_home = match host_program_output("printenv", &["HOME"]) {
        Ok(home) => std::path::PathBuf::from(home.trim()),
        Err(error) => return format!("Não foi possível consultar o HOME do host · {error}"),
    };
    let log_path = host_home.join("mangologs");
    let host_exists =
        match host_program_output("test", &["-d", log_path.to_str().unwrap_or_default()]) {
            Ok(_) => true,
            Err(_) => false,
        };
    if !host_exists {
        return "Pasta ~/mangologs não existe no host".into();
    }
    if sandbox_home.as_deref() != Some(host_home.as_path()) {
        return "HOME do Adrenalina difere do HOME do host; visibilidade não confirmada".into();
    }
    match fs::metadata(&log_path) {
        Ok(metadata) if metadata.is_dir() => {
            "Pasta do host visível no sandbox do Adrenalina".into()
        }
        Ok(_) => "O caminho existe, mas não é uma pasta".into(),
        Err(error) => format!("Existe no host, mas não está visível ao Adrenalina · {error}"),
    }
}

fn host_program_output(program: &str, args: &[&str]) -> Result<String, String> {
    let output = if std::env::var_os("FLATPAK_ID").is_some() {
        Command::new("flatpak-spawn")
            .arg("--host")
            .arg(program)
            .args(args)
            .output()
    } else {
        Command::new(program).args(args).output()
    }
    .map_err(|error| error.to_string())?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_owned())
    }
}

fn host_flatpak(args: &[&str]) -> Result<String, String> {
    let output = if std::env::var_os("FLATPAK_ID").is_some() {
        Command::new("flatpak-spawn")
            .arg("--host")
            .arg("flatpak")
            .args(args)
            .output()
    } else {
        Command::new("flatpak").args(args).output()
    }
    .map_err(|error| error.to_string())?;
    flatpak_output(output)
}

fn flatpak_output(output: Output) -> Result<String, String> {
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        let detail = String::from_utf8_lossy(&output.stderr);
        Err(detail.trim().to_owned())
    }
}

#[cfg(test)]
mod diagnostics_tests {
    use super::extension_ref;

    #[test]
    fn extension_ref_extracts_exact_installed_runtime_ref() {
        let output = "Steam details\n\n     Extension: runtime/org.freedesktop.Platform.VulkanLayer.MangoHud/x86_64/26.08\n            ID: org.freedesktop.Platform.VulkanLayer.MangoHud\n\n     Extension: runtime/org.freedesktop.Platform.GL32.default/x86_64/26.08\n            ID: org.freedesktop.Platform.GL32\n";
        assert_eq!(
            extension_ref(output, "org.freedesktop.Platform.VulkanLayer.MangoHud"),
            Some("runtime/org.freedesktop.Platform.VulkanLayer.MangoHud/x86_64/26.08".into())
        );
        assert_eq!(
            extension_ref(output, "org.freedesktop.Platform.VulkanLayer.vkBasalt"),
            None
        );
    }
}

fn group_section(group: &HardwareGroup) -> gtk::Widget {
    let section = PageSection::default();
    section.set_property("name", &group.title);

    let rows = gtk::FlowBox::new();
    rows.set_orientation(gtk::Orientation::Horizontal);
    rows.set_selection_mode(gtk::SelectionMode::None);
    rows.set_column_spacing(10);
    rows.set_row_spacing(8);
    rows.set_min_children_per_line(2);
    rows.set_max_children_per_line(4);
    rows.set_homogeneous(true);

    for (name, value) in &group.fields {
        let row = InfoRow::new_selectable(name, value);
        row.set_property("max-value-width-chars", 36i32);
        rows.insert(&row, -1);
    }
    section.append_child(&rows);
    section.upcast()
}

fn collect_hardware() -> Vec<HardwareGroup> {
    let mut groups = Vec::new();
    if let Some(cpu) = cpu_info() {
        groups.push(cpu);
    }
    if let Some(memory) = memory_info() {
        groups.push(memory);
    }
    let motherboard = motherboard_info();
    if !motherboard.fields.is_empty() {
        groups.push(motherboard);
    }
    let firmware = firmware_info();
    if !firmware.fields.is_empty() {
        groups.push(firmware);
    }
    groups.extend(storage_info());
    groups
}

fn cpu_info() -> Option<HardwareGroup> {
    let raw = fs::read_to_string("/proc/cpuinfo").ok()?;
    let first = raw.split("\n\n").next().unwrap_or_default();
    let values = first
        .lines()
        .filter_map(|line| line.split_once(':'))
        .map(|(key, value)| (key.trim(), value.trim()))
        .collect::<std::collections::HashMap<_, _>>();
    let mut fields = Vec::new();
    add_map(&mut fields, &values, "model name", "Modelo");
    add_map(&mut fields, &values, "vendor_id", "Fabricante");
    let records = raw
        .split("\n\n")
        .map(|record| {
            record
                .lines()
                .filter_map(|line| line.split_once(':'))
                .map(|(key, value)| (key.trim(), value.trim()))
                .collect::<std::collections::HashMap<_, _>>()
        })
        .collect::<Vec<_>>();
    let threads = records.len();
    if threads > 0 {
        fields.push(("Threads lógicas".into(), threads.to_string()));
    }
    let sockets = records
        .iter()
        .filter_map(|record| record.get("physical id").copied())
        .collect::<std::collections::HashSet<_>>();
    if !sockets.is_empty() {
        fields.push(("Soquetes".into(), sockets.len().to_string()));
    }
    let cores = records
        .iter()
        .filter_map(|record| {
            Some((
                record.get("physical id").copied().unwrap_or("0"),
                record.get("core id")?.to_string(),
            ))
        })
        .collect::<std::collections::HashSet<_>>();
    if !cores.is_empty() {
        fields.push(("Núcleos físicos".into(), cores.len().to_string()));
    } else {
        add_map(&mut fields, &values, "cpu cores", "Núcleos por processador");
    }
    add_map(&mut fields, &values, "cpu family", "Família");
    add_map(&mut fields, &values, "model", "Modelo (ID)");
    add_map(&mut fields, &values, "stepping", "Stepping");
    add_map(&mut fields, &values, "microcode", "Microcódigo");
    add_map(&mut fields, &values, "bogomips", "BogoMIPS");
    let current_mhz = average_cpu_frequency("scaling_cur_freq");
    if let Some(mhz) = current_mhz {
        fields.push(("Clock atual médio".into(), format_mhz(mhz)));
    }
    for (key, label) in [
        ("cpuinfo_min_freq", "Clock mínimo"),
        ("cpuinfo_max_freq", "Clock máximo"),
    ] {
        if let Some(mhz) = first_frequency(key) {
            fields.push((label.into(), format_mhz(mhz)));
        }
    }
    if let Some(cache) = cpu_cache_summary() {
        fields.push(("Cache".into(), cache));
    }
    add_map(&mut fields, &values, "flags", "Instruções e recursos");
    (!fields.is_empty()).then(|| HardwareGroup {
        title: "PROCESSADOR".into(),
        fields,
    })
}

fn memory_info() -> Option<HardwareGroup> {
    let raw = fs::read_to_string("/proc/meminfo").ok()?;
    let values = raw
        .lines()
        .filter_map(|line| {
            let (key, value) = line.split_once(':')?;
            let kb = value.split_whitespace().next()?.parse::<u64>().ok()?;
            Some((key, kb.saturating_mul(1024)))
        })
        .collect::<std::collections::HashMap<_, _>>();
    let mut fields = Vec::new();
    for (key, label) in [
        ("MemTotal", "Total instalada/visível"),
        ("MemAvailable", "Disponível"),
        ("MemFree", "Livre"),
        ("Active", "Ativa"),
        ("Inactive", "Inativa"),
        ("Buffers", "Buffers"),
        ("Cached", "Cache"),
        ("SwapTotal", "Swap total"),
        ("SwapFree", "Swap livre"),
        ("SReclaimable", "Memória recuperável"),
    ] {
        if let Some(bytes) = values.get(key) {
            fields.push((label.into(), format_bytes(*bytes)));
        }
    }
    if let (Some(total), Some(available)) = (values.get("MemTotal"), values.get("MemAvailable")) {
        fields.push((
            "Em uso (estimado)".into(),
            format_bytes(total.saturating_sub(*available)),
        ));
    }
    if !edac_memory_modules().is_empty() {
        fields.push((
            "Módulos detectados pelo EDAC".into(),
            edac_memory_modules().join(", "),
        ));
    } else {
        fields.push((
            "Módulos / velocidade / canais".into(),
            "O kernel não expôs dados SPD/EDAC".into(),
        ));
    }
    Some(HardwareGroup {
        title: "MEMÓRIA RAM".into(),
        fields,
    })
}

fn motherboard_info() -> HardwareGroup {
    let fields = dmi_fields(&[
        ("sys_vendor", "Fabricante do sistema"),
        ("product_name", "Modelo do sistema"),
        ("product_version", "Versão do sistema"),
        ("board_vendor", "Fabricante da placa-mãe"),
        ("board_name", "Modelo da placa-mãe"),
        ("board_version", "Revisão da placa-mãe"),
        ("chassis_vendor", "Fabricante do gabinete"),
        ("chassis_type", "Tipo de gabinete"),
    ]);
    HardwareGroup {
        title: "PLACA-MÃE E SISTEMA".into(),
        fields,
    }
}

fn firmware_info() -> HardwareGroup {
    HardwareGroup {
        title: "BIOS / FIRMWARE".into(),
        fields: dmi_fields(&[
            ("bios_vendor", "Fabricante"),
            ("bios_version", "Versão"),
            ("bios_date", "Data"),
        ]),
    }
}

fn dmi_fields(keys: &[(&str, &str)]) -> Vec<(String, String)> {
    keys.iter()
        .filter_map(|(key, label)| {
            let value = fs::read_to_string(format!("/sys/class/dmi/id/{key}")).ok()?;
            let value = value.trim();
            (!value.is_empty() && value != "To be filled by O.E.M.")
                .then(|| ((*label).into(), value.into()))
        })
        .collect()
}

fn storage_info() -> Vec<HardwareGroup> {
    let Ok(entries) = fs::read_dir("/sys/block") else {
        return Vec::new();
    };
    let mut drives = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            if ["loop", "ram", "zram", "dm-", "md", "sr"]
                .iter()
                .any(|prefix| name.starts_with(prefix))
            {
                return None;
            }
            let path = entry.path();
            let sectors = fs::read_to_string(path.join("size"))
                .ok()?
                .trim()
                .parse::<u64>()
                .ok()?;
            let mut fields = vec![(
                "Capacidade".into(),
                format_bytes(sectors.saturating_mul(512)),
            )];
            let partitions = fs::read_dir(&path)
                .ok()
                .into_iter()
                .flatten()
                .flatten()
                .filter_map(|partition| {
                    let partition_path = partition.path();
                    if !partition_path.join("partition").exists() {
                        return None;
                    }
                    let sectors = fs::read_to_string(partition_path.join("size"))
                        .ok()?
                        .trim()
                        .parse::<u64>()
                        .ok()?;
                    Some(format!(
                        "{} ({})",
                        partition.file_name().to_string_lossy(),
                        format_bytes(sectors.saturating_mul(512))
                    ))
                })
                .collect::<Vec<_>>();
            if !partitions.is_empty() {
                fields.push(("Partições".into(), partitions.join(" · ")));
            }
            for (attribute, label) in [
                ("device/vendor", "Fabricante"),
                ("device/model", "Modelo"),
                ("device/rev", "Revisão"),
                ("device/firmware_rev", "Firmware"),
                ("device/state", "Estado do controlador"),
                ("device/type", "Tipo de dispositivo"),
                ("queue/logical_block_size", "Setor lógico"),
                ("queue/physical_block_size", "Setor físico"),
                ("queue/scheduler", "Escalonador"),
            ] {
                if let Some(value) = read_clean(path.join(attribute)) {
                    fields.push((label.into(), value));
                }
            }
            if let Some(value) = read_clean(path.join("queue/rotational")) {
                fields.push((
                    "Mídia rotacional".into(),
                    if value == "1" {
                        "Sim"
                    } else {
                        "Não (SSD/flash)"
                    }
                    .into(),
                ));
            }
            if let Some(value) = read_clean(path.join("removable")) {
                fields.push((
                    "Removível".into(),
                    if value == "1" { "Sim" } else { "Não" }.into(),
                ));
            }
            if let Some(value) = read_clean(path.join("device/transport")) {
                fields.push(("Conexão".into(), value));
            }
            fields.extend(nvme_health_info(&path));
            if let Some((read_bytes, written_bytes)) = block_io_totals(&path) {
                fields.push(("Leitura desde o boot".into(), format_bytes(read_bytes)));
                fields.push(("Escrita desde o boot".into(), format_bytes(written_bytes)));
            }
            Some((name, sectors.saturating_mul(512), fields))
        })
        .collect::<Vec<_>>();
    drives.sort_by(|a, b| a.0.cmp(&b.0));
    let count = drives.len();
    let total_capacity = drives.iter().map(|(_, bytes, _)| *bytes).sum::<u64>();
    drives
        .into_iter()
        .map(|(name, _, fields)| HardwareGroup {
            title: format!("ARMAZENAMENTO · {name}"),
            fields,
        })
        .chain((count > 0).then(|| HardwareGroup {
            title: "ARMAZENAMENTO · RESUMO".into(),
            fields: vec![(
                "Unidades detectadas · capacidade bruta".into(),
                format!("{} · {}", count, format_bytes(total_capacity)),
            )],
        }))
        .collect()
}

fn nvme_health_info(device_path: &std::path::Path) -> Vec<(String, String)> {
    let Ok(controller) = fs::canonicalize(device_path.join("device")) else {
        return Vec::new();
    };
    let mut fields = Vec::new();
    let mut temperature_found = false;
    if let Ok(hwmon_dirs) = fs::read_dir(&controller) {
        for hwmon in hwmon_dirs.flatten() {
            if !hwmon.file_name().to_string_lossy().starts_with("hwmon") {
                continue;
            }
            let Ok(sensors) = fs::read_dir(hwmon.path()) else {
                continue;
            };
            for sensor in sensors.flatten() {
                let filename = sensor.file_name().to_string_lossy().into_owned();
                let Some(index) = filename
                    .strip_prefix("temp")
                    .and_then(|suffix| suffix.strip_suffix("_input"))
                else {
                    continue;
                };
                let Ok(millidegrees) = fs::read_to_string(sensor.path()) else {
                    continue;
                };
                let Ok(millidegrees) = millidegrees.trim().parse::<i64>() else {
                    continue;
                };
                let label = read_clean(hwmon.path().join(format!("temp{index}_label")))
                    .unwrap_or_else(|| format!("Sensor {index}"));
                fields.push((
                    format!("Temperatura · {label}"),
                    format!("{:.1} °C", millidegrees as f64 / 1000.0),
                ));
                if label.eq_ignore_ascii_case("composite") {
                    temperature_found = true;
                    if let Some(critical) =
                        read_millidegrees(hwmon.path().join(format!("temp{index}_crit")))
                    {
                        fields.push((
                            "Limite crítico da unidade".into(),
                            format!("{critical:.1} °C"),
                        ));
                    }
                    if let Some(alarm) = read_clean(hwmon.path().join(format!("temp{index}_alarm")))
                    {
                        fields.push((
                            "Alerta térmico".into(),
                            if alarm == "0" { "Normal" } else { "Ativo" }.into(),
                        ));
                    }
                }
            }
        }
    }

    let smart_fields = [
        ("percentage_used", "Vida útil estimada consumida", true),
        ("available_spare", "Reserva disponível", true),
        ("media_errors", "Erros de mídia", false),
        ("unsafe_shutdowns", "Desligamentos inseguros", false),
        ("power_on_hours", "Horas ligado", false),
    ];
    let mut smart_count = 0;
    for (attribute, label, percentage) in smart_fields {
        if let Some(value) = [controller.join(attribute), device_path.join(attribute)]
            .iter()
            .find_map(|path| read_clean(path))
            .and_then(|value| value.parse::<u64>().ok())
        {
            smart_count += 1;
            fields.push((
                label.into(),
                if percentage {
                    format!("{value}%")
                } else {
                    value.to_string()
                },
            ));
        }
    }
    if !temperature_found {
        if let Some(state) = read_clean(controller.join("state")) {
            fields.push((
                "Saúde térmica".into(),
                format!("Estado do controlador: {state}"),
            ));
        }
    }
    if smart_count == 0 {
        fields.push((
            "Saúde SMART / vida útil".into(),
            "O kernel não expôs esses dados ao app".into(),
        ));
    }
    fields
}

fn read_millidegrees(path: impl AsRef<std::path::Path>) -> Option<f64> {
    fs::read_to_string(path)
        .ok()?
        .trim()
        .parse::<i64>()
        .ok()
        .map(|value| value as f64 / 1000.0)
}

fn block_io_totals(device_path: &std::path::Path) -> Option<(u64, u64)> {
    let stats = fs::read_to_string(device_path.join("stat")).ok()?;
    let stats = stats
        .split_whitespace()
        .filter_map(|value| value.parse::<u64>().ok())
        .collect::<Vec<_>>();
    if stats.len() < 7 {
        return None;
    }
    Some((stats[2].saturating_mul(512), stats[6].saturating_mul(512)))
}

fn edac_memory_modules() -> Vec<String> {
    let Ok(controllers) = fs::read_dir("/sys/devices/system/edac/mc") else {
        return Vec::new();
    };
    controllers
        .flatten()
        .flat_map(|controller| {
            fs::read_dir(controller.path())
                .into_iter()
                .flatten()
                .flatten()
        })
        .filter_map(|dimm| {
            let path = dimm.path();
            let size = read_clean(path.join("size"))?;
            if size == "0" {
                return None;
            }
            let label = read_clean(path.join("dimm_label"))
                .unwrap_or_else(|| dimm.file_name().to_string_lossy().into_owned());
            Some(format!("{label}: {size}"))
        })
        .collect()
}

fn cpu_cache_summary() -> Option<String> {
    let entries = fs::read_dir("/sys/devices/system/cpu/cpu0/cache").ok()?;
    let mut caches = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let level = read_clean(path.join("level"))?;
            let kind = read_clean(path.join("type"))?;
            let size = read_clean(path.join("size"))?;
            Some(format!("L{level} {kind}: {size}"))
        })
        .collect::<Vec<_>>();
    caches.sort();
    (!caches.is_empty()).then(|| caches.join(" · "))
}

fn average_cpu_frequency(attribute: &str) -> Option<u64> {
    let entries = fs::read_dir("/sys/devices/system/cpu").ok()?;
    let frequencies = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !name.starts_with("cpu") || !name[3..].chars().all(|ch| ch.is_ascii_digit()) {
                return None;
            }
            fs::read_to_string(entry.path().join("cpufreq").join(attribute))
                .ok()?
                .trim()
                .parse::<u64>()
                .ok()
        })
        .collect::<Vec<_>>();
    (!frequencies.is_empty())
        .then(|| frequencies.iter().sum::<u64>() / frequencies.len() as u64 / 1000)
}

fn first_frequency(attribute: &str) -> Option<u64> {
    let entries = fs::read_dir("/sys/devices/system/cpu/cpufreq").ok()?;
    entries.flatten().find_map(|entry| {
        fs::read_to_string(entry.path().join(attribute))
            .ok()?
            .trim()
            .parse::<u64>()
            .ok()
            .map(|hz| hz / 1000)
    })
}

fn add_map(
    fields: &mut Vec<(String, String)>,
    map: &std::collections::HashMap<&str, &str>,
    key: &str,
    label: &str,
) {
    if let Some(value) = map.get(key).filter(|value| !value.is_empty()) {
        fields.push((label.into(), (*value).into()));
    }
}

fn read_clean(path: impl AsRef<std::path::Path>) -> Option<String> {
    let value = fs::read_to_string(path).ok()?;
    let value = value.trim();
    (!value.is_empty() && value != "unknown" && value != "none").then(|| value.into())
}

fn format_mhz(mhz: u64) -> String {
    if mhz >= 1000 {
        format!("{:.2} GHz", mhz as f64 / 1000.0)
    } else {
        format!("{mhz} MHz")
    }
}

fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.2} {}", UNITS[unit])
}
