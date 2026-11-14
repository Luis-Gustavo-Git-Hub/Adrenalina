//! MangoHud CSV source. Disk access and parsing happen on its worker thread;
//! the GTK layer only reads bounded snapshots from memory.

use lact_schema::DeviceStats;
use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use serde::{Deserialize, Serialize};
use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    fs::{self, File},
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, OnceLock, RwLock, mpsc},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const LIVE_LIMIT: usize = 600;
const MIN_SESSION_SAMPLES: usize = 10;
const LOG_INTERVAL_SECONDS: f64 = 0.1;
const STOP_AFTER: Duration = Duration::from_secs(5);

static SOURCE: OnceLock<Arc<FpsSource>> = OnceLock::new();
static TELEMETRY: OnceLock<Arc<RwLock<TelemetrySnapshot>>> = OnceLock::new();

const TELEMETRY_CATEGORIES: [&str; 6] = [
    "Temperaturas",
    "Clocks",
    "Uso e memória",
    "Energia",
    "Tensões",
    "Ventoinha",
];

#[derive(Clone, Debug)]
struct MetricRecord {
    category: String,
    label: String,
    description: String,
    value_text: String,
    values: VecDeque<f64>,
}

#[derive(Clone, Debug, Default)]
struct TelemetrySnapshot {
    records: BTreeMap<String, MetricRecord>,
    status: String,
}

#[derive(Clone)]
struct MetricCard {
    value: gtk::Label,
    chart: gtk::DrawingArea,
}

#[derive(Clone, Debug, Default)]
pub struct FpsSnapshot {
    pub game: Option<String>,
    pub game_id: Option<String>,
    pub started_at: Option<u64>,
    pub current_fps: Option<f64>,
    pub average_fps: Option<f64>,
    pub minimum_fps: Option<f64>,
    pub maximum_fps: Option<f64>,
    pub one_percent_low: Option<f64>,
    pub zero_point_one_percent_low: Option<f64>,
    pub point_count: usize,
    pub points: Vec<FpsPoint>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct FpsPoint {
    pub elapsed_seconds: f64,
    pub fps: f64,
    pub frametime_ms: Option<f64>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SessionSummary {
    #[serde(default)]
    pub source_log: Option<PathBuf>,
    #[serde(default)]
    pub source_bytes: u64,
    #[serde(default)]
    pub game_id: String,
    #[serde(default)]
    pub fps_duration_sum: Option<f64>,
    #[serde(default)]
    pub fps_sum: f64,
    #[serde(default)]
    pub sample_count: u64,
    pub game: String,
    pub started_at: u64,
    pub duration_seconds: f64,
    pub average_fps: f64,
    pub minimum_fps: f64,
    pub maximum_fps: f64,
    pub one_percent_low: f64,
    pub zero_point_one_percent_low: f64,
    pub samples: Vec<FpsPoint>,
}

pub struct FpsSource {
    state: Arc<RwLock<FpsSnapshot>>,
}

impl FpsSource {
    pub fn global() -> &'static Arc<Self> {
        SOURCE.get_or_init(|| {
            let home = std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("."));
            Arc::new(Self::start(home.join("mangologs")))
        })
    }

    pub fn start(log_dir: PathBuf) -> Self {
        let state = Arc::new(RwLock::new(FpsSnapshot::default()));
        let worker_state = Arc::clone(&state);
        let worker_dir = log_dir.clone();
        thread::Builder::new()
            .name("ember-fps-source".into())
            .spawn(move || watch_logs(worker_dir, worker_state))
            .ok();
        Self { state }
    }

    pub fn snapshot(&self) -> FpsSnapshot {
        self.state
            .read()
            .map(|value| value.clone())
            .unwrap_or_default()
    }

    pub fn history_dir() -> PathBuf {
        let base = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share"))
            })
            .unwrap_or_else(|| PathBuf::from("."));
        base.join("ember-gpu/sessions")
    }
}

pub fn metrics_page() -> gtk::Widget {
    use gtk::prelude::*;
    let root = gtk::Box::new(gtk::Orientation::Vertical, 10);
    root.set_margin_top(14);
    root.set_margin_bottom(14);
    root.set_margin_start(14);
    root.set_margin_end(14);
    root.set_hexpand(true);
    root.add_css_class("ember-metrics-page");
    let metrics_heading = gtk::Box::new(gtk::Orientation::Horizontal, 7);
    let heading = gtk::Label::new(Some("ESTADO E TELEMETRIA DA GPU"));
    heading.set_halign(gtk::Align::Start);
    heading.set_hexpand(true);
    heading.add_css_class("ember-section-title");
    metrics_heading.append(&heading);
    metrics_heading.append(&help_button(
        "Telemetria da GPU",
        "Esta tela acompanha os sensores fornecidos pelo serviço LACT e pelo driver da placa. Ela funciona sem jogo aberto e não depende do MangoHud. Os sensores disponíveis variam conforme a GPU e o driver.",
    ));
    root.append(&metrics_heading);
    let summary = gtk::Label::new(Some(
        "Leituras ao vivo da placa gráfica — não precisa abrir um jogo nem ativar o MangoHud.",
    ));
    summary.set_halign(gtk::Align::Start);
    summary.add_css_class("ember-muted");
    root.append(&summary);
    let telemetry = telemetry_store();
    let telemetry_ref = Arc::clone(&telemetry);
    let rendered = Rc::new(RefCell::new(HashSet::<String>::new()));
    let cards = Rc::new(RefCell::new(HashMap::<String, MetricCard>::new()));
    let category_counts = Rc::new(RefCell::new(HashMap::<String, i32>::new()));
    let status = gtk::Label::new(Some(
        "Aguardando o serviço da placa gráfica. Esta tela não usa dados do MangoHud.",
    ));
    status.set_halign(gtk::Align::Start);
    status.add_css_class("ember-metrics-status");
    root.append(&status);
    let category_columns = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    category_columns.set_hexpand(true);
    let mut columns = Vec::new();
    for _ in 0..3 {
        let column = gtk::Box::new(gtk::Orientation::Vertical, 10);
        column.set_hexpand(true);
        column.set_valign(gtk::Align::Start);
        category_columns.append(&column);
        columns.push(column);
    }
    root.append(&category_columns);
    let sections = TELEMETRY_CATEGORIES
        .iter()
        .map(|category| {
            let section = gtk::Frame::new(None);
            section.add_css_class("ember-metrics-section");
            section.set_hexpand(true);
            let content = gtk::Box::new(gtk::Orientation::Vertical, 7);
            content.set_margin_top(10);
            content.set_margin_bottom(10);
            content.set_margin_start(10);
            content.set_margin_end(10);
            let title = gtk::Label::new(Some(category));
            title.set_halign(gtk::Align::Start);
            title.add_css_class("ember-section-title");
            content.append(&title);
            let empty =
                gtk::Label::new(Some("Nenhum sensor deste grupo foi reportado pelo driver."));
            empty.set_halign(gtk::Align::Start);
            empty.set_wrap(true);
            empty.add_css_class("ember-muted");
            content.append(&empty);
            let grid = gtk::Grid::new();
            grid.set_column_spacing(8);
            grid.set_row_spacing(8);
            grid.set_column_homogeneous(true);
            grid.set_hexpand(true);
            content.append(&grid);
            section.set_child(Some(&content));
            let column_index = match *category {
                "Temperaturas" | "Energia" => 0,
                "Clocks" => 1,
                _ => 2,
            };
            columns[column_index].append(&section);
            ((*category).to_owned(), (grid, empty))
        })
        .collect::<HashMap<_, _>>();
    let grids = sections
        .iter()
        .map(|(category, (grid, _))| (category.clone(), grid.clone()))
        .collect::<HashMap<_, _>>();
    let empty_labels = sections
        .iter()
        .map(|(category, (_, label))| (category.clone(), label.clone()))
        .collect::<HashMap<_, _>>();
    let root_ref = root.clone();
    gtk::glib::timeout_add_local(Duration::from_secs(1), move || {
        // All pages are constructed up front, but only the selected page needs
        // live labels and chart redraws. Avoid repainting every telemetry card
        // in the background while another page is open.
        if !root_ref.is_mapped() {
            return gtk::glib::ControlFlow::Continue;
        }
        let telemetry_snapshot = telemetry_ref
            .read()
            .map(|state| state.clone())
            .unwrap_or_default();
        let service_ready = !telemetry_snapshot.status.is_empty();
        if !telemetry_snapshot.status.is_empty() {
            status.set_label(&telemetry_snapshot.status);
        }
        let mut category_visible = HashSet::new();
        for (key, record) in telemetry_snapshot.records {
            category_visible.insert(record.category.clone());
            let mut rendered_keys = rendered.borrow_mut();
            if !rendered_keys.contains(&key) {
                if let Some(grid) = grids.get(&record.category) {
                    let card = metric_card(&key, &record, Arc::clone(&telemetry_ref));
                    let mut counts = category_counts.borrow_mut();
                    let index = *counts.entry(record.category.clone()).or_default();
                    let columns = if record.category == "Clocks" { 3 } else { 2 };
                    grid.attach(&card.0, index % columns, index / columns, 1, 1);
                    *counts.get_mut(&record.category).unwrap() += 1;
                    cards.borrow_mut().insert(key.clone(), card.1);
                    rendered_keys.insert(key.clone());
                    category_visible.insert(record.category.clone());
                }
            }
            drop(rendered_keys);
            if let Some(card) = cards.borrow().get(&key) {
                card.value.set_label(&record.value_text);
                card.chart.queue_draw();
            }
        }
        for (category, label) in &empty_labels {
            if category_visible.contains(category) {
                label.set_visible(false);
            } else if service_ready {
                label.set_label(
                    "O serviço está ativo, mas o driver não reportou sensores deste grupo.",
                );
                label.set_visible(true);
            }
        }
        gtk::glib::ControlFlow::Continue
    });
    root.upcast()
}

pub fn update_telemetry(stats: &DeviceStats) {
    let mut incoming = Vec::new();
    for (name, temperature) in &stats.temps {
        if let Some(value) = temperature.value.current {
            incoming.push((
                format!("temp:{name}"),
                "Temperaturas",
                sensor_label(name),
                format!("Temperatura atual do sensor {name} da GPU."),
                "°C",
                value as f64,
                format!("{value:.1} °C"),
            ));
        }
    }
    if let Some(value) = stats.clockspeed.gpu_clockspeed {
        incoming.push((
            "clock:gpu".into(),
            "Clocks",
            "Clock da GPU".into(),
            "Frequência atual do núcleo gráfico.".into(),
            "MHz",
            value as f64,
            format!("{value} MHz"),
        ));
    }
    if let Some(value) = stats.clockspeed.target_gpu_clockspeed {
        incoming.push((
            "clock:target".into(),
            "Clocks",
            "Clock alvo da GPU".into(),
            "Frequência solicitada pelo controle de desempenho.".into(),
            "MHz",
            value as f64,
            format!("{value} MHz"),
        ));
    }
    if let Some(value) = stats.clockspeed.vram_clockspeed {
        incoming.push((
            "clock:vram".into(),
            "Clocks",
            "Clock da VRAM".into(),
            "Frequência atual da memória de vídeo.".into(),
            "MHz",
            value as f64,
            format!("{value} MHz"),
        ));
    }
    for (name, value) in &stats.clockspeed.sensors {
        incoming.push((
            format!("clock:{name}"),
            "Clocks",
            name.clone(),
            format!("Frequência reportada pelo sensor {name}."),
            "MHz",
            *value as f64,
            format!("{value} MHz"),
        ));
    }
    if let Some(value) = stats.busy_percent {
        incoming.push((
            "usage:gpu".into(),
            "Uso e memória",
            "Uso da GPU".into(),
            "Percentual do tempo em que a GPU está ocupada.".into(),
            "%",
            value as f64,
            format!("{value}%"),
        ));
    }
    for (key, label, used, total, description) in [
        (
            "vram",
            "VRAM",
            stats.vram.used,
            stats.vram.total,
            "Memória dedicada da placa gráfica.",
        ),
        (
            "gtt",
            "Memória GTT",
            stats.vram.gtt_used,
            stats.vram.gtt_total_usable,
            "Memória do sistema mapeada para uso da GPU.",
        ),
    ] {
        if let Some(value) = used {
            let used_gib = value as f64 / 1_073_741_824.0;
            let total_gib = total.map(|total| total as f64 / 1_073_741_824.0);
            let text = total_gib.map_or_else(
                || format!("{used_gib:.2} GiB"),
                |total| format!("{used_gib:.2} / {total:.2} GiB"),
            );
            incoming.push((
                format!("memory:{key}"),
                "Uso e memória",
                format!("{label} usada"),
                description.into(),
                "GiB",
                used_gib,
                text,
            ));
        }
        if let Some(value) = total {
            let total_gib = value as f64 / 1_073_741_824.0;
            incoming.push((
                format!("memory:{key}:total"),
                "Uso e memória",
                format!("{label} total"),
                format!("Capacidade total de {label}."),
                "GiB",
                total_gib,
                format!("{total_gib:.2} GiB"),
            ));
        }
    }
    if let Some(value) = stats.power.average {
        incoming.push((
            "power:average".into(),
            "Energia",
            "Potência média".into(),
            "Consumo médio recente reportado pela GPU.".into(),
            "W",
            value,
            format!("{value:.1} W"),
        ));
    }
    if let Some(value) = stats.power.current {
        incoming.push((
            "power:current".into(),
            "Energia",
            "Potência atual".into(),
            "Consumo de energia instantâneo da GPU.".into(),
            "W",
            value,
            format!("{value:.1} W"),
        ));
    }
    if let Some(value) = stats.power.cap_current {
        incoming.push((
            "power:cap".into(),
            "Energia",
            "Limite de potência".into(),
            "Limite de potência configurado ou reportado pelo driver.".into(),
            "W",
            value,
            format!("{value:.1} W"),
        ));
    }
    for (key, label, value, description) in [
        (
            "max",
            "Limite máximo",
            stats.power.cap_max,
            "Maior limite de potência permitido pelo driver.",
        ),
        (
            "min",
            "Limite mínimo",
            stats.power.cap_min,
            "Menor limite de potência permitido pelo driver.",
        ),
        (
            "default",
            "Limite padrão",
            stats.power.cap_default,
            "Limite de potência padrão da placa.",
        ),
    ] {
        if let Some(value) = value {
            incoming.push((
                format!("power:cap:{key}"),
                "Energia",
                label.into(),
                description.into(),
                "W",
                value,
                format!("{value:.1} W"),
            ));
        }
    }
    for (name, value) in &stats.power.sensors {
        incoming.push((
            format!("power:{name}"),
            "Energia",
            name.clone(),
            format!("Leitura de potência do sensor {name}."),
            "W",
            *value,
            format!("{value:.1} W"),
        ));
    }
    if let Some(value) = stats.voltage.gpu {
        incoming.push((
            "voltage:gpu".into(),
            "Tensões",
            "Tensão da GPU".into(),
            "Tensão atual do núcleo gráfico.".into(),
            "V",
            value as f64 / 1000.0,
            format!("{:.3} V", value as f64 / 1000.0),
        ));
    }
    for (name, value) in &stats.voltage.sensors {
        // Some drivers use u16::MAX as an unavailable reading sentinel.
        // A GPU voltage above 5 V is not a meaningful sensor value either.
        if *value == 65_535 || *value > 5_000 {
            continue;
        }
        incoming.push((
            format!("voltage:{name}"),
            "Tensões",
            name.clone(),
            format!("Tensão medida pelo sensor {name}."),
            "V",
            *value as f64 / 1000.0,
            format!("{:.3} V", *value as f64 / 1000.0),
        ));
    }
    if let Some(value) = stats.fan.speed_current {
        incoming.push((
            "fan:rpm".into(),
            "Ventoinha",
            "Velocidade da ventoinha".into(),
            "Rotação atual da ventoinha da GPU.".into(),
            "RPM",
            value as f64,
            format!("{value} RPM"),
        ));
    }
    if let Some(value) = stats.fan.percent() {
        incoming.push((
            "fan:pwm".into(),
            "Ventoinha",
            "Velocidade da ventoinha (%)".into(),
            "Potência do sinal PWM enviado ao controle da ventoinha.".into(),
            "%",
            value as f64,
            format!("{value}%"),
        ));
    }
    for (key, label, value, unit, description) in [
        (
            "rpm:max",
            "Rotação máxima",
            stats.fan.speed_max.map(|v| v as f64),
            "RPM",
            "Maior rotação reportada para a ventoinha.",
        ),
        (
            "rpm:min",
            "Rotação mínima",
            stats.fan.speed_min.map(|v| v as f64),
            "RPM",
            "Menor rotação reportada para a ventoinha.",
        ),
        (
            "pwm:max",
            "PWM máximo",
            stats.fan.pwm_max.map(|v| v as f64),
            "%",
            "Maior valor de controle PWM reportado pelo driver.",
        ),
        (
            "pwm:min",
            "PWM mínimo",
            stats.fan.pwm_min.map(|v| v as f64),
            "%",
            "Menor valor de controle PWM reportado pelo driver.",
        ),
    ] {
        if let Some(value) = value {
            let value = if key.starts_with("pwm:") {
                (value / u8::MAX as f64 * 100.0).clamp(0.0, 100.0)
            } else {
                value
            };
            incoming.push((
                format!("fan:{key}"),
                "Ventoinha",
                label.into(),
                description.into(),
                unit,
                value,
                format!("{value:.0} {unit}"),
            ));
        }
    }

    let telemetry = telemetry_store();
    let mut state = telemetry
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    for (key, category, label, description, _unit, value, value_text) in incoming {
        let record = state.records.entry(key).or_insert_with(|| MetricRecord {
            category: category.into(),
            label,
            description,
            value_text: value_text.clone(),
            values: VecDeque::new(),
        });
        record.value_text = value_text;
        record.values.push_back(value);
        if record.values.len() > 120 {
            record.values.pop_front();
        }
    }
    let mut status_parts = Vec::new();
    if let Some(level) = stats.performance_level {
        status_parts.push(format!("Perfil: {level:?}"));
    }
    if let Some(mode) = stats.active_power_mizer_mode {
        status_parts.push(format!("Modo de energia: {mode:?}"));
    }
    if let Some(states) = stats.active_power_states {
        for (name, value) in [
            ("Núcleo", states.core),
            ("Memória", states.memory),
            ("PCIe", states.pcie),
        ] {
            if let Some(value) = value {
                status_parts.push(format!("P-state {name}: {value:?}"));
            }
        }
    }
    if let Some(throttling) = &stats.throttle_info {
        for (reason, detail) in throttling {
            status_parts.push(if detail.is_empty() {
                format!("Limitação: {reason}")
            } else {
                format!("Limitação: {reason} ({})", detail.join(", "))
            });
        }
    }
    let status = if status_parts.is_empty() {
        "Leituras atualizadas pelo serviço da GPU. Sensores disponíveis dependem da placa e do driver.".to_owned()
    } else {
        status_parts.join("   ·   ")
    };
    state.status = format!("{status}   ·   {} leituras", state.records.len());
}

fn telemetry_store() -> Arc<RwLock<TelemetrySnapshot>> {
    Arc::clone(TELEMETRY.get_or_init(|| Arc::new(RwLock::new(TelemetrySnapshot::default()))))
}

fn help_button(title: &str, explanation: &str) -> gtk::Button {
    use gtk::prelude::*;
    let button = gtk::Button::with_label("?");
    button.set_has_frame(false);
    button.set_tooltip_text(None);
    button.add_css_class("ember-metrics-help");
    let popover = gtk::Popover::new();
    popover.set_has_arrow(false);
    popover.set_position(gtk::PositionType::Bottom);
    popover.set_size_request(260, -1);
    popover.add_css_class("ember-metrics-popover");
    let content = gtk::Box::new(gtk::Orientation::Vertical, 5);
    content.add_css_class("ember-metrics-popover-content");
    let heading = gtk::Label::new(Some(title));
    heading.set_halign(gtk::Align::Start);
    heading.add_css_class("ember-metrics-help-title");
    let body = gtk::Label::new(Some(explanation));
    body.set_halign(gtk::Align::Start);
    body.set_wrap(true);
    body.set_max_width_chars(32);
    content.append(&heading);
    content.append(&body);
    popover.set_child(Some(&content));
    popover.set_parent(&button);
    button.connect_clicked(move |_| popover.popup());
    button
}

fn sensor_label(name: &str) -> String {
    match name.to_ascii_lowercase().as_str() {
        "edge" => "GPU · borda".into(),
        "junction" => "GPU · ponto mais quente".into(),
        "mem" | "memory" => "Memória da GPU".into(),
        "vrsoc" => "Controlador de memória".into(),
        "vrgfx" => "Circuito de alimentação da GPU".into(),
        _ => name.to_owned(),
    }
}

fn metric_importance(category: &str, label: &str) -> &'static str {
    match category {
        "Temperaturas" => {
            "Ajuda a identificar aquecimento excessivo e redução automática de desempenho. A temperatura do ponto mais quente costuma ser a mais relevante sob carga."
        }
        "Clocks" => {
            "Mostra a frequência de operação. Ela varia com a carga; clocks baixos em repouso são normais. Sob carga, uma queda persistente pode indicar limite térmico ou de energia."
        }
        "Uso e memória" if label.contains("GPU") => {
            "Indica quanto a GPU está ocupada. Uso alto durante o jogo é normal; uso baixo com desempenho ruim pode apontar para outro gargalo."
        }
        "Uso e memória" => {
            "Mostra memória ocupada e capacidade disponível. A VRAM perto do limite pode causar engasgos; GTT é memória do sistema acessada pela GPU."
        }
        "Energia" if label.contains("Limite") => {
            "Ajuda a entender se a placa está limitada pela potência. Consumo próximo ao limite pode reduzir clocks, conforme o perfil e a temperatura."
        }
        "Energia" => {
            "Mostra o consumo da placa em watts. Compare com clocks, uso e limite de potência para entender o comportamento sob carga."
        }
        "Tensões" => {
            "A tensão muda junto com frequência e carga. É útil para diagnóstico de estabilidade e consumo; valores isolados não indicam defeito."
        }
        "Ventoinha" => {
            "Mostra a rotação ou o comando da ventoinha. Use junto das temperaturas para conferir se o resfriamento responde à carga."
        }
        _ => {
            "Ajuda a acompanhar o estado da placa. Compare a leitura com o uso, as temperaturas e os clocks durante a mesma carga."
        }
    }
}

fn metric_card(
    key: &str,
    record: &MetricRecord,
    telemetry: Arc<RwLock<TelemetrySnapshot>>,
) -> (gtk::Widget, MetricCard) {
    use gtk::prelude::*;
    let frame = gtk::Frame::new(None);
    frame.add_css_class("ember-metric-card");
    let content = gtk::Box::new(gtk::Orientation::Vertical, 5);
    content.set_margin_top(8);
    content.set_margin_bottom(8);
    content.set_margin_start(8);
    content.set_margin_end(8);
    let header = gtk::Box::new(gtk::Orientation::Horizontal, 5);
    let title = gtk::Label::new(Some(&record.label));
    title.set_halign(gtk::Align::Start);
    title.set_hexpand(true);
    title.set_ellipsize(gtk::pango::EllipsizeMode::End);
    title.add_css_class("ember-metric-title");
    header.append(&title);
    let explanation = format!(
        "O que é: {}\n\nPor que importa: {}",
        record.description,
        metric_importance(&record.category, &record.label)
    );
    header.append(&help_button(&record.label, &explanation));
    let value = gtk::Label::new(Some(&record.value_text));
    value.set_halign(gtk::Align::Start);
    value.add_css_class("ember-metric-value");
    let chart = gtk::DrawingArea::new();
    chart.set_content_height(84);
    chart.set_hexpand(true);
    let metric_key = key.to_owned();
    chart.set_draw_func(move |_, context, width, height| {
        let snapshot = telemetry
            .read()
            .map(|state| state.clone())
            .unwrap_or_default();
        if let Some(record) = snapshot.records.get(&metric_key) {
            draw_metric_chart(context, width as f64, height as f64, &record.values);
        }
    });
    content.append(&header);
    content.append(&value);
    content.append(&chart);
    frame.set_child(Some(&content));
    (frame.upcast(), MetricCard { value, chart })
}

fn draw_metric_chart(
    context: &gtk::cairo::Context,
    width: f64,
    height: f64,
    values: &VecDeque<f64>,
) {
    let _ = context.set_source_rgba(0.10, 0.10, 0.11, 0.32);
    let _ = context.paint();
    let left = 29.0;
    let right = (width - 8.0).max(left + 1.0);
    let top = 6.0;
    let bottom = (height - 15.0).max(top + 1.0);
    context.set_line_width(1.0);
    context.set_source_rgba(0.8, 0.8, 0.82, 0.12);
    for step in 0..=2 {
        let y = top + (bottom - top) * step as f64 / 2.0;
        context.move_to(left, y);
        context.line_to(right, y);
    }
    let _ = context.stroke();
    if values.len() < 2 {
        return;
    }
    let min = values.iter().copied().fold(f64::INFINITY, f64::min);
    let max = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let padding = ((max - min) * 0.12).max(max.abs() * 0.01).max(0.5);
    let low = min - padding;
    let span = (max - min + 2.0 * padding).max(f64::EPSILON);
    context.set_source_rgb(0.96, 0.18, 0.25);
    context.set_line_width(2.0);
    for (index, value) in values.iter().enumerate() {
        let x = left + (right - left) * index as f64 / (values.len() - 1) as f64;
        let y = bottom - (bottom - top) * ((value - low) / span).clamp(0.0, 1.0);
        if index == 0 {
            context.move_to(x, y);
        } else {
            context.line_to(x, y);
        }
    }
    let _ = context.stroke();
    context.select_font_face(
        "Sans",
        gtk::cairo::FontSlant::Normal,
        gtk::cairo::FontWeight::Normal,
    );
    context.set_font_size(8.0);
    context.set_source_rgba(0.75, 0.75, 0.78, 0.75);
    context.move_to(2.0, top + 7.0);
    let _ = context.show_text(&format!("{max:.0}"));
    context.move_to(2.0, bottom);
    let _ = context.show_text(&format!("{min:.0}"));
}

#[derive(Default)]
struct CsvReader {
    offset: u64,
    pending: Vec<u8>,
    columns: Option<(usize, Option<usize>)>,
}

pub fn read_history() -> Vec<SessionSummary> {
    let Ok(entries) = fs::read_dir(FpsSource::history_dir()) else {
        return Vec::new();
    };
    let mut paths: Vec<_> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "json")
        })
        .collect();
    paths.sort();
    let mut summaries: Vec<_> = paths
        .into_iter()
        .rev()
        .filter_map(|path| {
            if fs::metadata(&path).ok()?.len() > 8 * 1024 * 1024 {
                return None;
            }
            let data = fs::read(&path).ok()?;
            match serde_json::from_slice::<SessionSummary>(&data) {
                Ok(summary) => Some(summary),
                Err(error) => {
                    tracing::warn!(path = %path.display(), %error, "invalid saved FPS session");
                    None
                }
            }
        })
        .collect();
    summaries.sort_by_key(|summary| std::cmp::Reverse(summary.started_at));
    summaries
}

pub fn delete_game_history(game_id: &str) -> Result<usize, String> {
    let directory = FpsSource::history_dir();
    let entries = match fs::read_dir(&directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(error) => return Err(error.to_string()),
    };
    let mut removed = 0;
    for entry in entries {
        let path = entry.map_err(|error| error.to_string())?.path();
        if path.extension().is_none_or(|ext| ext != "json") {
            continue;
        }
        if fs::metadata(&path)
            .map_err(|error| error.to_string())?
            .len()
            > 8 * 1024 * 1024
        {
            continue;
        }
        let Ok(bytes) = fs::read(&path) else {
            continue;
        };
        let Ok(session) = serde_json::from_slice::<SessionSummary>(&bytes) else {
            continue;
        };
        if super::game_history::belongs(&session, game_id) {
            fs::remove_file(&path).map_err(|error| format!("{}: {error}", path.display()))?;
            removed += 1;
        }
    }
    Ok(removed)
}

fn watch_logs(directory: PathBuf, state: Arc<RwLock<FpsSnapshot>>) {
    if let Err(error) = super::mangohud_setup::ensure_shared_mangohud_log_dir(&directory) {
        tracing::warn!(path = %directory.display(), %error, "MangoHud log directory is not shared with the host");
    }
    let (notify_tx, notify_rx) = mpsc::channel();
    let watcher: Option<RecommendedWatcher> = match notify::recommended_watcher(move |event| {
        let should_scan = match event {
            Ok(event) => should_rescan_log_event(&event),
            Err(_) => true,
        };
        if should_scan {
            let _ = notify_tx.send(());
        }
    }) {
        Ok(mut watcher) => match watcher.watch(&directory, RecursiveMode::Recursive) {
            Ok(()) => Some(watcher),
            Err(error) => {
                tracing::warn!(path = %directory.display(), %error, "could not watch MangoHud log directory; polling instead");
                None
            }
        },
        Err(error) => {
            tracing::warn!(%error, "could not initialize MangoHud log watcher; polling instead");
            None
        }
    };

    let mut completed: HashMap<PathBuf, u64> =
        fs::read(FpsSource::history_dir().with_file_name("processed-fps-logs.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
    for summary in read_history() {
        if let Some(path) = summary.source_log {
            completed.entry(path).or_insert(summary.source_bytes);
        }
    }
    let mut active: Option<ActiveSession> = None;
    loop {
        if watcher.is_some() {
            let _ = notify_rx.recv_timeout(Duration::from_millis(500));
        } else {
            thread::sleep(Duration::from_millis(500));
        }
        let Some(path) = newest_csv(&directory, &completed) else {
            if active
                .as_ref()
                .is_some_and(|session| session.last_growth.elapsed() >= STOP_AFTER)
            {
                if let Some(session) = active.take() {
                    complete_session(session, &mut completed);
                }
                if let Ok(mut current) = state.write() {
                    *current = FpsSnapshot::default();
                }
            }
            continue;
        };
        if active.as_ref().is_none_or(|session| session.path != path) {
            if let Some(session) = active.take() {
                complete_session(session, &mut completed);
            }
            active = Some(ActiveSession::new(path));
        }
        let Some(session) = active.as_mut() else {
            continue;
        };
        match session.read_new_data() {
            Ok(added) if added > 0 => {
                session.last_growth = Instant::now();
                // Import finished logs too, without showing old sessions as live.
                if log_is_recent(&session.path) {
                    session.update_snapshot(&state);
                }
            }
            Ok(_) => {}
            Err(error) => {
                tracing::debug!(path = %session.path.display(), %error, "could not read MangoHud log");
                if !session.path.exists() {
                    active = None;
                    if let Ok(mut current) = state.write() {
                        *current = FpsSnapshot::default();
                    }
                }
            }
        }
        if active.as_ref().is_some_and(|session| {
            session.last_growth.elapsed() >= STOP_AFTER
                || (!log_is_recent(&session.path)
                    && session
                        .path
                        .metadata()
                        .is_ok_and(|metadata| session.reader.offset >= metadata.len()))
        }) {
            if let Some(session) = active.take() {
                complete_session(session, &mut completed);
            }
            if let Ok(mut current) = state.write() {
                *current = FpsSnapshot::default();
            }
        }
    }
}

struct ActiveSession {
    path: PathBuf,
    name: String,
    started_at: u64,
    last_growth: Instant,
    reader: CsvReader,
    recent_fps: VecDeque<f64>,
    points: VecDeque<FpsPoint>,
    graph: Vec<FpsPoint>,
    graph_stride: u64,
    sample_count: u64,
    fps_sum: f64,
    minimum: f64,
    maximum: f64,
    histogram: Vec<u64>,
}

impl ActiveSession {
    fn new(path: PathBuf) -> Self {
        let name = scoped_steam_log_identity(&path).unwrap_or_else(|| {
            path.file_stem()
                .and_then(|stem| stem.to_str())
                .map(strip_timestamp)
                .unwrap_or_else(|| "Jogo desconhecido".into())
        });
        let started_at = path
            .metadata()
            .and_then(|metadata| metadata.created().or_else(|_| metadata.modified()))
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map(|time| time.as_secs())
            .unwrap_or_else(now_epoch);
        Self {
            path,
            name,
            started_at,
            last_growth: Instant::now(),
            reader: CsvReader::default(),
            recent_fps: VecDeque::with_capacity(20),
            points: VecDeque::new(),
            graph: Vec::new(),
            graph_stride: 1,
            sample_count: 0,
            fps_sum: 0.0,
            minimum: f64::INFINITY,
            maximum: 0.0,
            histogram: vec![0; 10001],
        }
    }

    fn read_new_data(&mut self) -> std::io::Result<usize> {
        let mut file = match File::open(&self.path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(0),
            Err(error) => return Err(error),
        };
        let length = file.metadata()?.len();
        if length < self.reader.offset {
            self.reader = CsvReader::default();
            self.recent_fps.clear();
            self.points.clear();
            self.graph.clear();
            self.graph_stride = 1;
            self.sample_count = 0;
            self.fps_sum = 0.0;
            self.minimum = f64::INFINITY;
            self.maximum = 0.0;
            self.histogram.fill(0);
        }
        // Bound one update; subsequent iterations continue tailing very large files.
        file.seek(SeekFrom::Start(self.reader.offset))?;
        let mut chunk = vec![0; (length - self.reader.offset).min(1024 * 1024) as usize];
        let count = file.read(&mut chunk)?;
        chunk.truncate(count);
        self.reader.offset = self.reader.offset.saturating_add(count as u64);
        self.reader.pending.extend(chunk);
        // A corrupt line without a newline must not grow memory indefinitely.
        if self.reader.pending.len() > 1024 * 1024 {
            tracing::warn!(path = %self.path.display(), "discarding oversized incomplete MangoHud CSV row");
            self.reader.pending.clear();
            self.reader.columns = None;
        }
        // Scan a read chunk once and remove all complete rows in one drain.
        // Draining the prefix for every CSV row repeatedly shifts the remaining
        // bytes and becomes quadratic while importing large, older MangoHud logs.
        let mut completed = Vec::new();
        let mut consumed = 0;
        for (index, byte) in self.reader.pending.iter().enumerate() {
            if *byte != b'\n' {
                continue;
            }
            if let Ok(line) = std::str::from_utf8(&self.reader.pending[consumed..=index]) {
                completed.push(
                    line.trim()
                        .trim_end_matches('\n')
                        .trim_end_matches('\r')
                        .to_owned(),
                );
            }
            consumed = index + 1;
        }
        if consumed > 0 {
            self.reader.pending.drain(..consumed);
        }
        Ok(completed
            .into_iter()
            .filter_map(|line| self.consume_line(&line))
            .count())
    }

    fn consume_line(&mut self, line: &str) -> Option<f64> {
        if self.reader.columns.is_none() {
            let headers = parse_csv_row(line)?;
            let fps = headers
                .iter()
                .position(|value| value.eq_ignore_ascii_case("fps"))?;
            let frametime = headers
                .iter()
                .position(|value| value.eq_ignore_ascii_case("frametime"));
            self.reader.columns = Some((fps, frametime));
            return None;
        }
        let row = parse_csv_row(line)?;
        let (fps_index, frametime_index) = self.reader.columns?;
        let fps = row.get(fps_index)?.parse::<f64>().ok()?;
        if !fps.is_finite() || fps <= 0.0 || fps > 1000.0 {
            return None;
        }
        let frametime_ms = frametime_index
            .and_then(|index| row.get(index))
            .and_then(|value| value.parse::<f64>().ok())
            .filter(|value| value.is_finite() && *value >= 0.0 && *value < 10_000.0);
        self.sample_count += 1;
        self.fps_sum += fps;
        self.minimum = self.minimum.min(fps);
        self.maximum = self.maximum.max(fps);
        self.histogram[(fps * 10.0).round() as usize] += 1;
        self.recent_fps.push_back(fps);
        if self.recent_fps.len() > 20 {
            self.recent_fps.pop_front();
        }
        self.points.push_back(FpsPoint {
            elapsed_seconds: self.sample_count as f64 * LOG_INTERVAL_SECONDS,
            fps,
            frametime_ms,
        });
        if self.sample_count.is_multiple_of(self.graph_stride) {
            if let Some(point) = self.points.back() {
                self.graph.push(*point);
            }
            if self.graph.len() >= 3000 {
                self.graph = self.graph.iter().step_by(2).copied().collect();
                self.graph_stride *= 2;
            }
        }
        if self.points.len() > LIVE_LIMIT {
            self.points.pop_front();
        }
        Some(fps)
    }

    fn update_snapshot(&self, target: &RwLock<FpsSnapshot>) {
        let Some(current_fps) = (!self.recent_fps.is_empty())
            .then(|| self.recent_fps.iter().sum::<f64>() / self.recent_fps.len() as f64)
        else {
            return;
        };
        if let Ok(mut snapshot) = target.write() {
            let identity = super::game_history::resolve(&self.name);
            *snapshot = FpsSnapshot {
                game: Some(
                    identity
                        .as_ref()
                        .map(|game| game.name.clone())
                        .unwrap_or_else(|| self.name.clone()),
                ),
                game_id: identity.map(|game| game.id),
                started_at: Some(self.started_at),
                current_fps: Some(current_fps),
                average_fps: Some(self.fps_sum / self.sample_count as f64),
                minimum_fps: Some(self.minimum),
                maximum_fps: Some(self.maximum),
                one_percent_low: Some(histogram_low(&self.histogram, self.sample_count, 0.01)),
                zero_point_one_percent_low: Some(histogram_low(
                    &self.histogram,
                    self.sample_count,
                    0.001,
                )),
                point_count: self.points.len(),
                points: self.points.iter().copied().collect(),
            };
        }
    }
}

fn histogram_low(histogram: &[u64], total: u64, fraction: f64) -> f64 {
    let count = (total as f64 * fraction).ceil().max(1.0) as u64;
    let mut remaining = count;
    let mut sum = 0.0;
    for (bin, frequency) in histogram.iter().enumerate() {
        let take = remaining.min(*frequency);
        sum += bin as f64 / 10.0 * take as f64;
        remaining -= take;
        if remaining == 0 {
            break;
        }
    }
    sum / count as f64
}

fn summarize_session(session: ActiveSession) -> Option<SessionSummary> {
    // MangoHud is configured for 100 ms rows; watcher timing can begin late.
    let duration = session.sample_count as f64 * LOG_INTERVAL_SECONDS;
    if session.sample_count < MIN_SESSION_SAMPLES as u64 || duration < 30.0 {
        return None;
    }
    let identity = super::game_history::resolve(&session.name);
    let average = session.fps_sum / session.sample_count as f64;
    Some(SessionSummary {
        source_log: Some(session.path),
        source_bytes: session.reader.offset,
        game_id: identity
            .as_ref()
            .map(|game| game.id.clone())
            .unwrap_or_else(|| format!("unmatched:{}", sanitize(&session.name))),
        game: identity.map(|game| game.name).unwrap_or(session.name),
        started_at: session.started_at,
        duration_seconds: duration,
        average_fps: average,
        fps_duration_sum: Some(average * duration),
        fps_sum: session.fps_sum,
        sample_count: session.sample_count,
        minimum_fps: session.minimum,
        maximum_fps: session.maximum,
        one_percent_low: histogram_low(&session.histogram, session.sample_count, 0.01),
        zero_point_one_percent_low: histogram_low(&session.histogram, session.sample_count, 0.001),
        samples: session.graph,
    })
}

fn complete_session(session: ActiveSession, completed: &mut HashMap<PathBuf, u64>) {
    let source = session.path.clone();
    let source_bytes = session.reader.offset;
    if !finish_session(session) {
        return;
    }
    completed.insert(source, source_bytes);
    // Keep the ledger separate from session JSON: deleting a game's history must
    // not import the same source CSV again after the next application restart.
    let path = FpsSource::history_dir().with_file_name("processed-fps-logs.json");
    let result = fs::create_dir_all(path.parent().expect("history parent"))
        .and_then(|()| serde_json::to_vec(completed).map_err(std::io::Error::other))
        .and_then(|bytes| {
            let temporary = path.with_extension("tmp");
            fs::write(&temporary, bytes)?;
            fs::rename(temporary, &path)
        });
    if let Err(error) = result {
        tracing::warn!(%error, "could not save processed FPS log ledger");
    }
}

fn finish_session(session: ActiveSession) -> bool {
    let Some(summary) = summarize_session(session) else {
        return true;
    };
    let dir = FpsSource::history_dir();
    if let Err(error) = fs::create_dir_all(&dir) {
        tracing::warn!(path = %dir.display(), %error, "could not create FPS history directory");
        return false;
    }
    let clean_name = sanitize(&summary.game);
    let path = dir.join(format!("{}_{}.json", summary.started_at, clean_name));
    let result = serde_json::to_vec_pretty(&summary)
        .map_err(std::io::Error::other)
        .and_then(|bytes| fs::write(&path, bytes));
    if let Err(error) = result {
        tracing::warn!(path = %path.display(), %error, "could not save FPS session summary");
        return false;
    }
    true
}

pub fn parse_csv_row(line: &str) -> Option<Vec<String>> {
    let mut fields = Vec::new();
    let mut field = String::new();
    let mut chars = line.chars().peekable();
    let mut quoted = false;
    while let Some(character) = chars.next() {
        match character {
            '"' if quoted && chars.peek() == Some(&'"') => {
                field.push('"');
                chars.next();
            }
            '"' => quoted = !quoted,
            ',' if !quoted => fields.push(std::mem::take(&mut field)),
            other => field.push(other),
        }
    }
    if quoted {
        return None;
    }
    fields.push(field);
    Some(fields)
}

#[cfg(test)]
fn calculate_metrics(samples: &[f64]) -> Option<(f64, f64, f64)> {
    let valid: Vec<_> = samples
        .iter()
        .copied()
        .filter(|value| value.is_finite() && *value > 0.0)
        .collect();
    Some((mean(&valid), low(&valid, 0.01)?, low(&valid, 0.001)?))
}

#[cfg(test)]
fn mean(samples: &[f64]) -> f64 {
    if samples.is_empty() {
        0.0
    } else {
        samples.iter().sum::<f64>() / samples.len() as f64
    }
}

#[cfg(test)]
fn low(samples: &[f64], fraction: f64) -> Option<f64> {
    if samples.is_empty() {
        return None;
    }
    let mut sorted = samples.to_vec();
    sorted.sort_by(f64::total_cmp);
    let count = ((sorted.len() as f64 * fraction).ceil() as usize).max(1);
    Some(mean(&sorted[..count.min(sorted.len())]))
}

fn log_is_recent(path: &Path) -> bool {
    path.metadata()
        .and_then(|metadata| metadata.modified())
        .ok()
        .and_then(|modified| SystemTime::now().duration_since(modified).ok())
        .is_some_and(|age| age <= STOP_AFTER)
}

fn should_rescan_log_event(event: &notify::Event) -> bool {
    use notify::event::{EventKind, ModifyKind};

    let changes_log = matches!(
        event.kind,
        EventKind::Create(_)
            | EventKind::Remove(_)
            | EventKind::Modify(ModifyKind::Any | ModifyKind::Data(_) | ModifyKind::Name(_))
    );
    changes_log
        && event.paths.iter().any(|path| {
            path.extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("csv"))
        })
}

fn newest_csv(directory: &Path, completed: &HashMap<PathBuf, u64>) -> Option<PathBuf> {
    let entries = fs::read_dir(directory).ok()?;
    let mut candidates = Vec::new();
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        if path.is_dir() && scoped_steam_log_directory(&path).is_some() {
            if let Ok(children) = fs::read_dir(&path) {
                candidates.extend(children.filter_map(Result::ok).map(|entry| entry.path()));
            }
        } else {
            candidates.push(path);
        }
    }
    candidates
        .into_iter()
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("csv"))
        })
        .filter(|path| path.is_file())
        .filter(|path| !is_ignored_log(path))
        .filter(|path| {
            completed.get(path).is_none_or(|size| {
                path.metadata()
                    .is_ok_and(|metadata| metadata.len() != *size)
            })
        })
        .max_by_key(|path| {
            path.metadata()
                .and_then(|metadata| metadata.modified())
                .ok()
        })
}

fn scoped_steam_log_directory(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_str()?;
    let (origin, id) = name.strip_prefix("steam-")?.split_once('-')?;
    (matches!(origin, "native" | "flatpak")
        && !id.is_empty()
        && id.bytes().all(|byte| byte.is_ascii_digit()))
    .then(|| format!("steam:{origin}:{id}"))
}
fn scoped_steam_log_identity(path: &Path) -> Option<String> {
    scoped_steam_log_directory(path.parent()?)
}

fn is_ignored_log(path: &Path) -> bool {
    let name = path
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if name.ends_with("_summary") {
        return true;
    }
    if scoped_steam_log_identity(path).is_some() {
        return false;
    }
    [
        "mangohud",
        "mangoapp",
        "steam",
        "heroic",
        "lact",
        "gamescope",
        "vkcube",
        "glxgears",
    ]
    .iter()
    .any(|ignored| name == *ignored || name.starts_with(&format!("{ignored}_")))
}

fn strip_timestamp(stem: &str) -> String {
    let mut parts = stem.rsplitn(3, '_');
    let time = parts.next().unwrap_or_default();
    let date = parts.next().unwrap_or_default();
    let name = parts.next().unwrap_or_default();
    if time.len() == 8
        && date.len() == 10
        && time.as_bytes().get(2) == Some(&b'-')
        && date.as_bytes().get(4) == Some(&b'-')
    {
        return name.replace('_', " ");
    }
    stem.replace('_', " ")
}

fn sanitize(value: &str) -> String {
    let cleaned: String = value
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() {
                character
            } else {
                '_'
            }
        })
        .collect();
    cleaned.trim_matches('_').to_ascii_lowercase()
}

fn now_epoch() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scoped_logs_disambiguate_identical_executables_and_accept_mangoapp() {
        let native =
            Path::new("/home/test/mangologs/steam-native-42/mangoapp_2026-10-26_12-00-00.csv");
        let flatpak =
            Path::new("/home/test/mangologs/steam-flatpak-42/mangoapp_2026-10-26_12-00-00.csv");
        assert_eq!(
            scoped_steam_log_identity(native).as_deref(),
            Some("steam:native:42")
        );
        assert_eq!(
            scoped_steam_log_identity(flatpak).as_deref(),
            Some("steam:flatpak:42")
        );
        assert!(!is_ignored_log(native));
        assert!(is_ignored_log(Path::new(
            "/home/test/mangologs/mangoapp_2026-10-26_12-00-00.csv"
        )));
        assert!(is_ignored_log(Path::new(
            "/home/test/mangologs/steam-native-42/mangoapp_summary.csv"
        )));
        assert!(scoped_steam_log_directory(Path::new("steam-native-../42")).is_none());
    }

    #[test]
    fn ignores_csv_read_events_and_only_wakes_for_log_changes() {
        use notify::event::{
            AccessKind, AccessMode, DataChange, Event, EventKind, MetadataKind, ModifyKind,
        };

        let csv = PathBuf::from("/tmp/game.csv");
        let opened =
            Event::new(EventKind::Access(AccessKind::Open(AccessMode::Read))).add_path(csv.clone());
        assert!(!should_rescan_log_event(&opened));

        let read = Event::new(EventKind::Access(AccessKind::Read)).add_path(csv.clone());
        assert!(!should_rescan_log_event(&read));

        let metadata = Event::new(EventKind::Modify(ModifyKind::Metadata(
            MetadataKind::AccessTime,
        )))
        .add_path(csv.clone());
        assert!(!should_rescan_log_event(&metadata));

        let content =
            Event::new(EventKind::Modify(ModifyKind::Data(DataChange::Any))).add_path(csv);
        assert!(should_rescan_log_event(&content));

        let other_file = Event::new(EventKind::Modify(ModifyKind::Data(DataChange::Any)))
            .add_path(PathBuf::from("/tmp/readme.txt"));
        assert!(!should_rescan_log_event(&other_file));
    }

    #[test]
    fn real_opengl_capture_produces_live_metrics_and_roundtrips_history() {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("ember-real-capture-{nonce}"));
        fs::create_dir_all(&root).unwrap();
        let path = root.join("Slime Split.x86_64_2026-10-23_01-33-44.csv");
        fs::write(
            &path,
            include_bytes!("../../../tests/fixtures/mangohud/real_opengl_084.csv"),
        )
        .unwrap();
        let mut session = ActiveSession::new(path.clone());
        assert_eq!(session.read_new_data().unwrap(), 329);
        let snapshot = RwLock::new(FpsSnapshot::default());
        session.update_snapshot(&snapshot);
        let live = snapshot.read().unwrap();
        assert!(live.current_fps.unwrap() > 50.0);
        assert_eq!(live.point_count, 329);
        let summary = summarize_session(session).expect("real capture lasts more than 30 seconds");
        assert!((summary.duration_seconds - 32.9).abs() < 0.001);
        assert!((summary.fps_sum - 20266.5604).abs() < 0.0001);
        assert_eq!(summary.sample_count, 329);
        assert!(summary.one_percent_low > 0.0);
        let bytes = serde_json::to_vec(&summary).unwrap();
        let restored: SessionSummary = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(restored.source_log, Some(path));
        let totals = super::super::game_history::aggregate([&restored]);
        assert_eq!(totals.sessions, 1);
        assert_eq!(totals.seconds, restored.duration_seconds);
        assert!((totals.average.unwrap() - restored.average_fps).abs() < 1e-9);
        assert!(super::super::game_history::latest([&restored]).is_some());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn imports_old_csv_ignoring_summary_and_already_saved_sources() {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("ember-csv-{nonce}"));
        fs::create_dir_all(&root).unwrap();
        let path = root.join("Slime Split.x86_64_2026-10-23_01-33-44.csv");
        fs::write(
            &path,
            include_bytes!("../../../tests/fixtures/mangohud/upstream_084.csv"),
        )
        .unwrap();
        File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_times(
                fs::FileTimes::new().set_modified(SystemTime::now() - Duration::from_secs(60)),
            )
            .unwrap();
        fs::write(
            root.join("Slime Split.x86_64_2026-10-23_01-33-44_summary.csv"),
            "Average FPS\n90\n",
        )
        .unwrap();
        assert!(!log_is_recent(&path));
        assert_eq!(newest_csv(&root, &HashMap::new()), Some(path.clone()));
        let mut session = ActiveSession::new(path.clone());
        assert_eq!(session.read_new_data().unwrap(), 3);
        assert_eq!(session.sample_count, 3);
        assert_eq!(session.fps_sum, 270.0);
        assert_eq!(session.read_new_data().unwrap(), 0);
        assert!(
            summarize_session(session).is_none(),
            "short sessions are not saved"
        );
        let completed = HashMap::from([(path.clone(), fs::metadata(&path).unwrap().len())]);
        assert_eq!(newest_csv(&root, &completed), None);
        // A minimized/paused game may resume writing to the same file. Re-read
        // it and replace the same session rather than permanently ignoring it.
        use std::io::Write;
        writeln!(
            File::options().append(true).open(&path).unwrap(),
            "120,8.33"
        )
        .unwrap();
        assert_eq!(newest_csv(&root, &completed), Some(path));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn tails_incomplete_csv_rows_without_repeating_samples() {
        use std::io::Write;
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("ember-tail-{nonce}"));
        fs::create_dir_all(&root).unwrap();
        let path = root.join("game.csv");
        fs::write(&path, "frametime,fps\n8.33,120\n16.67,").unwrap();
        let mut session = ActiveSession::new(path.clone());
        assert_eq!(session.read_new_data().unwrap(), 1);
        let mut file = File::options().append(true).open(&path).unwrap();
        writeln!(file, "60").unwrap();
        assert_eq!(session.read_new_data().unwrap(), 1);
        assert_eq!(session.fps_sum, 180.0);
        assert_eq!(session.sample_count, 2);
        assert_eq!(session.read_new_data().unwrap(), 0);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn parses_csv_header_by_name_and_handles_quotes() {
        let header = parse_csv_row("time,frametime,\"fps\",gpu").unwrap();
        let fps_index = header.iter().position(|name| name == "fps").unwrap();
        let frametime_index = header.iter().position(|name| name == "frametime").unwrap();
        let row = parse_csv_row("1,8.33,120,\"GPU, 1\"").unwrap();
        assert_eq!(row[fps_index], "120");
        assert_eq!(row[frametime_index], "8.33");
        assert!(parse_csv_row("1,\"unfinished").is_none());
    }

    #[test]
    fn parses_mangohud_fixture_with_reordered_columns() {
        let csv = include_str!("../../../tests/fixtures/mangohud/basic.csv");
        let mut lines = csv.lines();
        let headers = parse_csv_row(lines.next().unwrap()).unwrap();
        let fps_index = headers.iter().position(|name| name == "fps").unwrap();
        let frametime_index = headers.iter().position(|name| name == "frametime").unwrap();
        let row = parse_csv_row(lines.next().unwrap()).unwrap();
        assert_eq!(row[fps_index], "120");
        assert_eq!(row[frametime_index], "8.33");
    }

    #[test]
    fn calculates_mean_and_low_percentiles() {
        let samples: Vec<_> = (1..=1000).map(f64::from).collect();
        let (average, one_low, point_one_low) = calculate_metrics(&samples).unwrap();
        assert_eq!(average, 500.5);
        assert_eq!(one_low, 5.5);
        assert_eq!(point_one_low, 1.0);
    }

    #[test]
    fn maps_timestamped_log_filename_to_friendly_name() {
        assert_eq!(strip_timestamp("My_Game_2026-06-04_14-30-00"), "My Game");
    }

    #[test]
    fn ignores_unassociated_mangoapp_logs_until_the_launcher_names_them() {
        assert!(is_ignored_log(Path::new(
            "mangoapp_2026-10-25_14-29-18.csv"
        )));
        assert!(!is_ignored_log(Path::new(
            "Slime_Split.x86_64_2026-10-25_14-29-18.csv"
        )));
    }
}
