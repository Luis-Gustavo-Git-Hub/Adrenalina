use amdgpu_sysfs::gpu_handle::PerformanceLevel;
use gtk::prelude::*;
use lact_schema::{DeviceStats, VulkanInfo};
use std::{
    cell::Cell,
    sync::{Arc, RwLock, mpsc},
    time::Duration,
};

use super::utils::formatting::fmt_human_bytes;

pub struct Dashboard {
    root: gtk::ScrolledWindow,
    values: Vec<gtk::Label>,
    quick_profiles: Vec<gtk::ToggleButton>,
    usage_bar: gtk::ProgressBar,
    hotspot_temperature: gtk::Label,
    daemon_status: gtk::Label,
    embedded_mode: Cell<bool>,
    version: gtk::Label,
    gpu_name: gtk::Label,
    gpu_family: gtk::Label,
    driver_name: gtk::Label,
    driver_version: gtk::Label,
    vulkan_driver: gtk::Label,
    vulkan_api: gtk::Label,
    distro: gtk::Label,
    kernel_version: gtk::Label,
}

impl Dashboard {
    pub fn new() -> Self {
        let content = gtk::Box::new(gtk::Orientation::Vertical, 14);
        content.set_margin_top(40);
        content.set_margin_bottom(18);
        content.set_margin_start(18);
        content.set_margin_end(18);
        content.add_css_class("ember-dashboard");

        let values: Vec<gtk::Label> = (0..7)
            .map(|_| {
                let label = gtk::Label::new(Some("—"));
                label.set_halign(gtk::Align::Start);
                label.add_css_class("home-metric-value");
                label
            })
            .collect();

        let cards = gtk::Grid::new();
        cards.set_column_spacing(10);
        cards.set_row_spacing(10);
        cards.set_column_homogeneous(true);

        // Left: global GPU experience and the active game session.
        let experience = gtk::Box::new(gtk::Orientation::Vertical, 12);
        experience.add_css_class("home-panel");
        experience.append(&card_heading(
            "EXPERIÊNCIA GLOBAL",
            "applications-graphics-symbolic",
        ));
        let daemon_status = gtk::Label::new(Some("●  SERVIÇO CONECTADO"));
        daemon_status.set_halign(gtk::Align::Start);
        daemon_status.add_css_class("home-connection");
        experience.append(&daemon_status);
        let temperature_metrics = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        let gpu_temperature = metric_pair("TEMPERATURA DA GPU", &values[0]);
        gpu_temperature.set_hexpand(true);
        let hotspot_temperature = gtk::Label::new(Some("—"));
        hotspot_temperature.set_halign(gtk::Align::Start);
        hotspot_temperature.add_css_class("home-featured-value");
        let hotspot_metric = metric_pair("PONTO MAIS QUENTE", &hotspot_temperature);
        hotspot_metric.set_hexpand(true);
        temperature_metrics.append(&gpu_temperature);
        temperature_metrics.append(&hotspot_metric);
        experience.append(&temperature_metrics);
        let usage_block = gtk::Box::new(gtk::Orientation::Vertical, 7);
        usage_block.append(&metric_pair("USO DA GPU", &values[3]));
        let usage_bar = gtk::ProgressBar::new();
        usage_bar.add_css_class("home-usage-bar");
        usage_block.append(&usage_bar);
        experience.append(&usage_block);
        let experience_hint =
            gtk::Label::new(Some("Leituras atualizadas enquanto o app está aberto."));
        experience_hint.set_halign(gtk::Align::Start);
        experience_hint.set_wrap(true);
        experience_hint.add_css_class("ember-muted");
        experience.append(&experience_hint);
        let profiles = gtk::FlowBox::new();
        profiles.set_selection_mode(gtk::SelectionMode::None);
        profiles.set_column_spacing(5);
        profiles.set_row_spacing(5);
        profiles.set_min_children_per_line(2);
        profiles.set_max_children_per_line(2);
        profiles.set_homogeneous(true);
        let mut quick_profiles: Vec<gtk::ToggleButton> = Vec::new();
        for (label, description, level) in [
            ("Padrão", "Automático", PerformanceLevel::Auto),
            ("Silencioso", "Menor ruído", PerformanceLevel::Low),
            ("Desempenho", "Mais potência", PerformanceLevel::High),
            ("Personalizado", "Ajustes manuais", PerformanceLevel::Manual),
        ] {
            let button = gtk::ToggleButton::new();
            button.add_css_class("home-profile-button");
            if let Some(first) = quick_profiles.first() {
                button.set_group(Some(first));
            }
            let content = gtk::Box::new(gtk::Orientation::Vertical, 3);
            let name = gtk::Label::new(Some(label));
            name.set_halign(gtk::Align::Start);
            name.add_css_class("home-profile-name");
            content.append(&name);
            let detail = gtk::Label::new(Some(description));
            detail.set_halign(gtk::Align::Start);
            detail.add_css_class("home-profile-description");
            content.append(&detail);
            button.set_child(Some(&content));
            button.connect_clicked(move |button| {
                button.set_active(true);
                super::APP_BROKER.send(super::msg::AppMsg::SelectPreset(level));
            });
            profiles.insert(&button, -1);
            quick_profiles.push(button);
        }
        experience.append(&profiles);
        cards.attach(&experience, 0, 0, 1, 1);

        // Center: the live FPS session gets the visual emphasis of the game tiles.
        let performance = gtk::Box::new(gtk::Orientation::Vertical, 12);
        performance.add_css_class("home-panel");
        performance.append(&card_heading("DESEMPENHO DO JOGO", "input-gaming-symbolic"));
        let fps_row = gtk::Box::new(gtk::Orientation::Horizontal, 14);
        fps_row.add_css_class("home-fps-row");
        let fps_value = gtk::Label::new(Some("—"));
        fps_value.add_css_class("home-fps-value");
        fps_row.append(&fps_value);
        let fps_info = gtk::Box::new(gtk::Orientation::Vertical, 5);
        fps_info.set_valign(gtk::Align::Center);
        fps_info.set_hexpand(true);
        let fps_game = gtk::Label::new(Some("Nenhum jogo medido agora"));
        fps_game.set_halign(gtk::Align::Start);
        fps_game.set_ellipsize(gtk::pango::EllipsizeMode::End);
        fps_game.add_css_class("home-fps-game");
        fps_info.append(&fps_game);
        let fps_title = gtk::Label::new(Some("FPS ATUAIS"));
        fps_title.set_halign(gtk::Align::Start);
        fps_title.add_css_class("home-eyebrow");
        fps_info.append(&fps_title);
        fps_row.append(&fps_info);
        performance.append(&fps_row);
        let fps_summary = gtk::Label::new(Some("Média — · 1% low — · 0,1% low —"));
        fps_summary.set_halign(gtk::Align::Start);
        fps_summary.set_wrap(true);
        fps_summary.add_css_class("home-fps-summary");
        performance.append(&fps_summary);
        let history_heading = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let history_title = gtk::Label::new(Some("SESSÕES RECENTES"));
        history_title.set_halign(gtk::Align::Start);
        history_title.set_hexpand(true);
        history_title.add_css_class("home-eyebrow");
        history_heading.append(&history_title);
        let history_count = gtk::Label::new(Some("0 sessões"));
        history_count.add_css_class("ember-muted");
        history_heading.append(&history_count);
        performance.append(&history_heading);
        let history_rows = gtk::Box::new(gtk::Orientation::Vertical, 0);
        history_rows.add_css_class("home-session-list");
        let mut history_labels = Vec::new();
        for _ in 0..4 {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            row.add_css_class("home-session-row");
            let session = gtk::Label::new(Some("Carregando histórico…"));
            session.set_halign(gtk::Align::Start);
            session.set_hexpand(true);
            session.set_ellipsize(gtk::pango::EllipsizeMode::End);
            session.add_css_class("home-session-name");
            row.append(&session);
            let fps = gtk::Label::new(Some("—"));
            fps.set_halign(gtk::Align::End);
            fps.add_css_class("home-session-fps");
            row.append(&fps);
            history_rows.append(&row);
            history_labels.push((session, fps));
        }
        performance.append(&history_rows);
        performance.append(&super::game_library::home_games_widget());
        let (history_tx, history_rx) = mpsc::channel();
        let latest_history = Arc::new(RwLock::new(None));
        let latest_history_worker = Arc::clone(&latest_history);
        std::thread::Builder::new()
            .name("ember-home-history".into())
            .spawn(move || {
                loop {
                    let sessions = super::fps_source::read_history();
                    if let Ok(mut latest) = latest_history_worker.write() {
                        *latest = sessions.first().cloned();
                    }
                    if history_tx.send(sessions).is_err() {
                        break;
                    }
                    std::thread::sleep(Duration::from_secs(5));
                }
            })
            .ok();
        let history_title_ref = history_title.clone();
        let history_count_ref = history_count.clone();
        let history_labels_ref = history_labels.clone();
        gtk::glib::timeout_add_local(Duration::from_secs(1), move || {
            if let Ok(sessions) = history_rx.try_recv() {
                let totals = super::game_history::aggregate(&sessions);
                history_title_ref.set_label(if sessions.is_empty() {
                    "SESSÕES RECENTES · A MEDIÇÃO APARECERÁ AQUI"
                } else {
                    "SESSÕES RECENTES"
                });
                history_count_ref.set_label(&format!(
                    "{} · {} medidos",
                    totals.sessions,
                    super::game_history::format_duration(totals.seconds)
                ));
                for (index, (name, fps)) in history_labels_ref.iter().enumerate() {
                    if let Some(session) = sessions.get(index) {
                        name.set_label(&format!(
                            "{} · {} · {}",
                            session.game,
                            super::game_history::date(session.started_at),
                            super::game_history::format_duration(session.duration_seconds)
                        ));
                        fps.set_label(&format!("{:.0} FPS", session.average_fps));
                    } else {
                        name.set_label(if sessions.is_empty() {
                            "Nenhuma sessão concluída ainda"
                        } else {
                            ""
                        });
                        fps.set_label("");
                    }
                }
            }
            gtk::glib::ControlFlow::Continue
        });
        cards.attach(&performance, 1, 0, 2, 1);

        // Right: app and service information, using only values the app knows.
        let software = gtk::Box::new(gtk::Orientation::Vertical, 8);
        software.add_css_class("home-panel");
        software.append(&card_heading("APP E SERVIÇO", "emblem-system-symbolic"));
        let service_caption = gtk::Label::new(Some("VERSÃO DA ADRENALINA"));
        service_caption.set_halign(gtk::Align::Start);
        service_caption.add_css_class("home-eyebrow");
        software.append(&service_caption);
        let version = gtk::Label::new(Some("—"));
        version.set_halign(gtk::Align::Start);
        version.add_css_class("home-version");
        software.append(&version);
        let package = gtk::Label::new(Some(if std::env::var_os("FLATPAK_ID").is_some() {
            "Aplicativo Flatpak · atualizações pelo Flatpak"
        } else {
            "Aplicativo instalado no sistema"
        }));
        package.set_halign(gtk::Align::Start);
        package.set_wrap(true);
        package.add_css_class("home-device-meta");
        software.append(&package);

        software.append(&detail_section("DISPOSITIVO GRÁFICO"));
        let gpu_name = detail_row(&software, "GPU", "Detectando…");
        let gpu_family = detail_row(&software, "FAMÍLIA DA GPU", "—");
        let driver_name = detail_row(&software, "DRIVER DO KERNEL", "Detectando…");
        let driver_version = detail_row(&software, "VERSÃO DO DRIVER VULKAN", "Não informada");
        let vulkan_driver = detail_row(&software, "DRIVER VULKAN", "Detectando…");
        let vulkan_api = detail_row(&software, "API VULKAN", "—");

        software.append(&detail_section("SISTEMA"));
        let distro = detail_row(&software, "DISTRIBUIÇÃO", "—");
        let kernel_version = detail_row(&software, "KERNEL LINUX", "—");
        let software_hint = gtk::Label::new(Some(
            "Dados detectados no dispositivo e no sistema. A versão Vulkan depende do driver instalado.",
        ));
        software_hint.set_halign(gtk::Align::Start);
        software_hint.set_valign(gtk::Align::End);
        software_hint.set_vexpand(true);
        software_hint.set_wrap(true);
        software_hint.add_css_class("ember-muted");
        software.append(&software_hint);
        cards.attach(&software, 3, 0, 1, 1);
        content.append(&cards);

        let telemetry_title = section_title("TELEMETRIA DA GPU");
        content.append(&telemetry_title);
        let telemetry = gtk::Grid::new();
        telemetry.set_column_spacing(8);
        telemetry.set_row_spacing(8);
        telemetry.set_column_homogeneous(true);
        for (column, index, name, icon) in [
            (0, 1, "CLOCK NÚCLEO", "speedometer-symbolic"),
            (1, 2, "CLOCK VRAM", "media-playlist-shuffle-symbolic"),
            (2, 4, "VRAM", "drive-harddisk-symbolic"),
            (3, 5, "VENTOINHA", "emblem-system-symbolic"),
            (4, 6, "CONSUMO", "battery-symbolic"),
        ] {
            let card = gtk::Box::new(gtk::Orientation::Vertical, 9);
            card.add_css_class("home-telemetry-card");
            let caption = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            let image = gtk::Image::from_icon_name(icon);
            image.add_css_class("home-telemetry-icon");
            caption.append(&image);
            let label = gtk::Label::new(Some(name));
            label.set_halign(gtk::Align::Start);
            label.set_hexpand(true);
            label.set_wrap(true);
            // Wrap only between words so a narrow card never splits a label
            // into clipped fragments such as "VENTOI / NHA".
            label.set_wrap_mode(gtk::pango::WrapMode::Word);
            label.set_lines(2);
            label.add_css_class("home-telemetry-name");
            caption.append(&label);
            card.append(&caption);
            card.append(&values[index]);
            telemetry.attach(&card, column, 0, 1, 1);
        }
        content.append(&telemetry);

        let footer = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        footer.add_css_class("home-footer");
        let footer_label = gtk::Label::new(Some("DADOS DO HARDWARE FORNECIDOS PELO SERVIÇO"));
        footer_label.set_halign(gtk::Align::Start);
        footer_label.set_wrap(true);
        footer_label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        footer_label.set_lines(2);
        footer.append(&footer_label);
        content.append(&footer);

        let source = std::sync::Arc::clone(super::fps_source::FpsSource::global());
        let fps_value_ref = fps_value.clone();
        let fps_game_ref = fps_game.clone();
        let fps_summary_ref = fps_summary.clone();
        let fps_title_ref = fps_title.clone();
        let latest_history_ref = Arc::clone(&latest_history);
        gtk::glib::timeout_add_local(Duration::from_millis(300), move || {
            let snapshot = source.snapshot();
            if let Some(game) = snapshot.game.as_deref() {
                fps_title_ref.set_label("FPS ATUAIS");
                fps_value_ref.set_label(
                    &snapshot
                        .current_fps
                        .map(|value| format!("{value:.0}"))
                        .unwrap_or_else(|| "—".into()),
                );
                fps_game_ref.set_label(game);
                fps_summary_ref.set_label(&format!(
                    "Média {} · 1% low {} · 0,1% low {} · {} min",
                    metric(snapshot.average_fps),
                    metric(snapshot.one_percent_low),
                    metric(snapshot.zero_point_one_percent_low),
                    snapshot
                        .started_at
                        .map(|start| now_seconds().saturating_sub(start) / 60)
                        .unwrap_or_default(),
                ));
            } else {
                fps_value_ref.set_label("—");
                let latest = latest_history_ref
                    .read()
                    .ok()
                    .and_then(|value| value.clone());
                if let Some(session) = latest {
                    fps_title_ref.set_label("FPS MÉDIO · ÚLTIMA SESSÃO");
                    fps_value_ref.set_label(&format!("{:.0}", session.average_fps));
                    fps_game_ref.set_label(&format!(
                        "{} · {}",
                        session.game,
                        super::game_history::date(session.started_at)
                    ));
                    fps_summary_ref.set_label(&format!(
                        "1% low {:.0} FPS · 0,1% low {:.0} FPS · {}",
                        session.one_percent_low,
                        session.zero_point_one_percent_low,
                        super::game_history::format_duration(session.duration_seconds)
                    ));
                } else {
                    fps_title_ref.set_label("FPS ATUAIS");
                    fps_game_ref.set_label("Nenhuma sessão concluída ainda");
                    fps_summary_ref
                        .set_label("A medição automática usa MangoHud nos jogos detectados.");
                }
            }
            gtk::glib::ControlFlow::Continue
        });

        let root = gtk::ScrolledWindow::new();
        root.add_css_class("ember-dashboard-scroll");
        root.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        root.set_child(Some(&content));
        root.set_vexpand(true);

        Self {
            root,
            values,
            quick_profiles,
            usage_bar,
            hotspot_temperature,
            daemon_status,
            embedded_mode: Cell::new(false),
            version,
            gpu_name,
            gpu_family,
            driver_name,
            driver_version,
            vulkan_driver,
            vulkan_api,
            distro,
            kernel_version,
        }
    }

    pub fn widget(&self) -> gtk::Widget {
        self.root.clone().upcast()
    }

    pub fn update(&self, stats: &DeviceStats) {
        self.set_active_preset(stats.performance_level);
        self.values[0].set_label(&temperature_value(stats, &["edge", "gpu", "core"]));
        self.hotspot_temperature
            .set_label(&temperature_value(stats, &["junction", "hotspot", "tj"]));
        self.values[1].set_label(
            &stats
                .clockspeed
                .gpu_clockspeed
                .map(|v| format!("{v} MHz"))
                .unwrap_or_else(|| "—".into()),
        );
        self.values[2].set_label(
            &stats
                .clockspeed
                .vram_clockspeed
                .map(|v| format!("{v} MHz"))
                .unwrap_or_else(|| "—".into()),
        );
        self.values[3].set_label(
            &stats
                .busy_percent
                .map(|v| format!("{v}%"))
                .unwrap_or_else(|| "—".into()),
        );
        self.usage_bar.set_fraction(
            stats
                .busy_percent
                .map(|value| f64::from(value.min(100)) / 100.0)
                .unwrap_or(0.0),
        );
        self.values[4].set_label(&match (stats.vram.used, stats.vram.total) {
            (Some(used), Some(total)) => format!(
                "{} / {}",
                fmt_human_bytes(used, None),
                fmt_human_bytes(total, None)
            ),
            _ => "—".into(),
        });
        self.values[5].set_label(
            &stats
                .fan
                .speed_current
                .map(|v| format!("{v} RPM"))
                .or_else(|| stats.fan.percent().map(|v| format!("{v}%")))
                .unwrap_or_else(|| "—".into()),
        );
        self.values[6].set_label(
            &stats
                .power
                .current
                .or(stats.power.average)
                .map(|v| format!("{v:.0} W"))
                .unwrap_or_else(|| "—".into()),
        );
    }

    pub fn set_version(&self, version: &str) {
        self.version.set_label(version);
    }

    pub fn set_active_preset(&self, level: Option<PerformanceLevel>) {
        let active_index = match level {
            Some(PerformanceLevel::Low) => 1,
            Some(PerformanceLevel::High | PerformanceLevel::ProfilePeak) => 2,
            Some(PerformanceLevel::Manual) => 3,
            _ => 0,
        };
        for (index, button) in self.quick_profiles.iter().enumerate() {
            button.set_active(index == active_index);
        }
    }

    pub fn set_device(
        &self,
        gpu: &str,
        gpu_family: Option<&str>,
        driver: &str,
        vulkan_info: Option<&VulkanInfo>,
        distro: Option<&str>,
        kernel_version: &str,
    ) {
        self.gpu_name.set_label(gpu);
        self.gpu_family.set_label(
            gpu_family
                .filter(|value| !value.is_empty())
                .unwrap_or("Não informada pelo driver"),
        );
        self.driver_name.set_label(driver);
        self.distro.set_label(
            distro
                .filter(|value| !value.is_empty())
                .unwrap_or("Não detectada"),
        );
        self.kernel_version.set_label(kernel_version);
        self.set_vulkan_info(vulkan_info);
    }

    pub fn set_vulkan_info(&self, vulkan_info: Option<&VulkanInfo>) {
        self.driver_version.set_label(
            vulkan_info
                .and_then(|info| info.driver.driver_version.as_deref())
                .or_else(|| vulkan_info.and_then(|info| info.driver.info.as_deref()))
                .filter(|value| !value.is_empty())
                .unwrap_or("Não reportada pelo driver Vulkan"),
        );
        self.vulkan_driver.set_label(
            vulkan_info
                .and_then(|info| info.driver.name.as_deref())
                .filter(|value| !value.is_empty())
                .unwrap_or("Não detectado"),
        );
        self.vulkan_api.set_label(
            vulkan_info
                .map(|info| info.api_version.as_str())
                .filter(|value| !value.is_empty())
                .unwrap_or("Não detectada"),
        );
    }

    pub fn set_connected(&self, connected: bool) {
        let embedded = self.embedded_mode.get();
        let label = if embedded {
            if connected {
                "●  MODO LIMITADO · MONITORAMENTO"
            } else {
                "●  DAEMON EMBUTIDO DESCONECTADO"
            }
        } else if connected {
            "●  SERVIÇO CONECTADO"
        } else {
            "●  RECONECTANDO SERVIÇO"
        };
        self.daemon_status.set_label(label);
        if embedded {
            self.daemon_status.remove_css_class("disconnected");
            self.daemon_status.add_css_class("limited");
        } else if connected {
            self.daemon_status.remove_css_class("disconnected");
            self.daemon_status.remove_css_class("limited");
        } else {
            self.daemon_status.add_css_class("disconnected");
            self.daemon_status.remove_css_class("limited");
        }
    }

    pub fn set_embedded_mode(&self, embedded: bool) {
        self.embedded_mode.set(embedded);
        for button in &self.quick_profiles {
            button.set_sensitive(!embedded);
            button.set_tooltip_text(embedded.then_some(
                "Instale e conecte o serviço LACT do sistema para alterar o desempenho da GPU.",
            ));
        }
        self.set_connected(true);
    }
}

fn metric(value: Option<f64>) -> String {
    value
        .map(|value| format!("{value:.0} FPS"))
        .unwrap_or_else(|| "—".into())
}

fn temperature_value(stats: &DeviceStats, sensor_names: &[&str]) -> String {
    stats
        .temps
        .iter()
        .find(|(name, _)| {
            let name = name.to_ascii_lowercase();
            sensor_names.iter().any(|sensor| name.contains(sensor))
        })
        .and_then(|(_, entry)| entry.value.current)
        .map(|temperature| format!("{temperature:.0}°C"))
        .unwrap_or_else(|| "—".into())
}

fn now_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn section_title(text: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.set_halign(gtk::Align::Start);
    label.add_css_class("ember-section-title");
    label
}

fn card_heading(text: &str, icon: &str) -> gtk::Box {
    let heading = gtk::Box::new(gtk::Orientation::Horizontal, 7);
    let image = gtk::Image::from_icon_name(icon);
    image.add_css_class("home-telemetry-icon");
    heading.append(&image);
    let label = gtk::Label::new(Some(text));
    label.set_halign(gtk::Align::Start);
    label.set_hexpand(true);
    label.add_css_class("home-card-title");
    heading.append(&label);
    heading
}

fn metric_pair(name: &str, value: &gtk::Label) -> gtk::Box {
    let box_ = gtk::Box::new(gtk::Orientation::Vertical, 5);
    let caption = gtk::Label::new(Some(name));
    caption.set_halign(gtk::Align::Start);
    caption.add_css_class("home-eyebrow");
    box_.append(&caption);
    value.add_css_class("home-featured-value");
    box_.append(value);
    box_
}

fn detail_row(parent: &gtk::Box, title: &str, initial: &str) -> gtk::Label {
    let row = gtk::Box::new(gtk::Orientation::Vertical, 2);
    let caption = gtk::Label::new(Some(title));
    caption.set_halign(gtk::Align::Start);
    caption.add_css_class("home-eyebrow");
    row.append(&caption);
    let value = gtk::Label::new(Some(initial));
    value.set_halign(gtk::Align::Start);
    value.set_ellipsize(gtk::pango::EllipsizeMode::End);
    value.set_max_width_chars(40);
    value.set_wrap(true);
    value.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    value.add_css_class("home-device-value");
    row.append(&value);
    parent.append(&row);
    value
}

fn detail_section(title: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(title));
    label.set_halign(gtk::Align::Start);
    label.add_css_class("home-device-section");
    label
}
