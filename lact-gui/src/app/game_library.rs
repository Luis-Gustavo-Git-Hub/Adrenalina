use super::{
    fps_source::{self, FpsSource, SessionSummary},
    game_history,
};
use crate::I18N;
use gdk_pixbuf::Pixbuf;
use gtk::{gdk, glib, prelude::*};
use i18n_embed_fl::fl;
use sha2::{Digest, Sha256};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};

const COVER_WIDTH: i32 = 144;
const COVER_HEIGHT: i32 = 216;
const MAX_DOWNLOAD_BYTES: u64 = 8 * 1024 * 1024;
static AUTO_MEASUREMENT_RETRY_ACTIVE: AtomicBool = AtomicBool::new(false);
static AUTO_MEASUREMENT_RETRY_QUEUE: OnceLock<
    Mutex<HashMap<String, super::mangohud_setup::GameTarget>>,
> = OnceLock::new();

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
enum Store {
    Steam,
    Epic,
    Gog,
    Amazon,
    Heroic,
}

impl Store {
    fn label(self) -> &'static str {
        match self {
            Self::Steam => "STEAM",
            Self::Epic => "EPIC",
            Self::Gog => "GOG",
            Self::Amazon => "AMAZON",
            Self::Heroic => "HEROIC",
        }
    }
}

#[derive(Clone, Debug)]
struct GameRecord {
    key: String,
    title: String,
    store: Store,
    app_id: Option<String>,
    steam_root: Option<PathBuf>,
    cover_path: Option<PathBuf>,
    aliases: Vec<String>,
}

impl GameRecord {
    fn source_label(&self) -> &'static str {
        if self.key.starts_with("steam-shortcut:") {
            return "STEAM · NÃO STEAM";
        }
        if self.store == Store::Steam {
            if self.steam_root.as_ref().is_some_and(|root| {
                root.to_string_lossy()
                    .contains(".var/app/com.valvesoftware.Steam/")
            }) {
                "STEAM · FLATPAK"
            } else {
                "STEAM · NATIVA"
            }
        } else {
            self.store.label()
        }
    }
}

struct DecodedCover {
    width: i32,
    height: i32,
    stride: usize,
    has_alpha: bool,
    pixels: glib::Bytes,
}

struct ScannedGame {
    record: GameRecord,
    cover: Option<DecodedCover>,
    cover_failed: bool,
}

struct ScanReport {
    games: Vec<ScannedGame>,
}

struct GameCard {
    widget: gtk::Overlay,
    picture: gtk::Picture,
    title: gtk::Label,
    source: gtk::Label,
    has_cover: bool,
    total: gtk::Label,
    total_unit: gtk::Label,
    fps: gtk::Label,
    extra: gtk::Label,
    live: gtk::Label,
    favorite: gtk::ToggleButton,
    stats: game_history::Totals,
}

struct LibraryUi {
    page_stack: gtk::Stack,
    gallery: gtk::FlowBox,
    count: gtk::Label,
    retry_scan: gtk::Button,
    empty: gtk::Label,
    search: gtk::SearchEntry,
    store_filter: gtk::DropDown,
    sort: gtk::DropDown,
    only_measured: gtk::CheckButton,
    ranks: Rc<RefCell<HashMap<String, usize>>>,
    sessions: Vec<SessionSummary>,
    cards: HashMap<String, GameCard>,
    texture_cache: HashMap<String, gdk::Texture>,
    scanning: bool,
    records: Vec<GameRecord>,
    initial_scan_done: bool,
    new_game_count: usize,
}

pub fn view() -> gtk::Widget {
    let page_stack = gtk::Stack::new();
    page_stack.set_vexpand(true);
    let root = gtk::Box::new(gtk::Orientation::Vertical, 12);
    root.add_css_class("ember-game-library");

    let heading = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    let heading_text = gtk::Box::new(gtk::Orientation::Vertical, 3);
    let title = gtk::Label::new(Some(&fl!(I18N, "game-library")));
    title.set_halign(gtk::Align::Start);
    title.add_css_class("ember-section-title");
    heading_text.append(&title);
    let count = gtk::Label::new(Some(&fl!(I18N, "library-searching")));
    count.add_css_class("ember-muted");
    count.set_halign(gtk::Align::Start);
    heading_text.append(&count);
    heading_text.set_hexpand(true);
    heading.append(&heading_text);
    let retry_scan = gtk::Button::with_label(&fl!(I18N, "retry-game-scan"));
    retry_scan.set_visible(false);
    heading.append(&retry_scan);

    root.append(&heading);

    let filters = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    filters.add_css_class("ember-library-filters");
    let search = gtk::SearchEntry::new();
    search.set_hexpand(true);
    search.set_placeholder_text(Some(&fl!(I18N, "library-search-placeholder")));
    filters.append(&search);
    let store_filter = gtk::DropDown::from_strings(&[
        &fl!(I18N, "library-all-stores"),
        &fl!(I18N, "library-store-steam"),
        &fl!(I18N, "library-store-epic"),
        &fl!(I18N, "library-store-gog"),
        &fl!(I18N, "library-store-amazon"),
        &fl!(I18N, "library-store-heroic"),
    ]);
    store_filter.set_selected(0);
    store_filter.add_css_class("ember-library-source-filter");
    filters.append(&store_filter);
    root.append(&filters);
    let options = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let sort = gtk::DropDown::from_strings(&[
        &fl!(I18N, "library-sort-recent"),
        &fl!(I18N, "library-sort-name"),
        &fl!(I18N, "library-sort-playtime"),
        &fl!(I18N, "library-sort-fps"),
    ]);
    let only_measured = gtk::CheckButton::with_label(&fl!(I18N, "library-only-measured"));
    options.append(&sort);
    options.append(&only_measured);
    root.append(&options);

    let gallery = gtk::FlowBox::new();
    gallery.set_selection_mode(gtk::SelectionMode::None);
    gallery.set_column_spacing(14);
    gallery.set_row_spacing(14);
    gallery.set_min_children_per_line(1);
    gallery.set_max_children_per_line(12);
    gallery.set_homogeneous(true);
    gallery.set_valign(gtk::Align::Start);
    let ranks: Rc<RefCell<HashMap<String, usize>>> = Rc::new(RefCell::new(HashMap::new()));
    let order = ranks.clone();
    gallery.set_sort_func(move |a, b| {
        let ranks = order.borrow();
        let rank = |child: &gtk::FlowBoxChild| {
            child
                .child()
                .and_then(|widget| ranks.get(widget.widget_name().as_str()).copied())
                .unwrap_or(usize::MAX)
        };
        rank(a).cmp(&rank(b)).into()
    });
    let empty = gtk::Label::new(Some(&fl!(I18N, "library-empty-filter")));
    empty.set_wrap(true);
    empty.set_halign(gtk::Align::Start);
    empty.add_css_class("ember-muted");
    root.append(&empty);
    root.append(&gallery);

    let state = Rc::new(RefCell::new(LibraryUi {
        page_stack: page_stack.clone(),
        gallery,
        count,
        retry_scan,
        empty,
        search,
        store_filter,
        sort,
        only_measured,
        ranks,
        sessions: Vec::new(),
        cards: HashMap::new(),
        texture_cache: HashMap::new(),
        scanning: false,
        records: Vec::new(),
        initial_scan_done: false,
        new_game_count: 0,
    }));

    // Keep the controller state alive for exactly as long as the library root widget.
    // The state owns child widgets, but not `root`, so this does not form a reference cycle.
    // SAFETY: this private key is assigned once, and the value is only stored for its lifetime.
    unsafe {
        root.set_data("ember-game-library-state", Rc::clone(&state));
    }
    page_stack.add_named(&root, Some("library"));

    {
        let weak = Rc::downgrade(&state);
        state.borrow().retry_scan.connect_clicked(move |_| {
            if let Some(state) = weak.upgrade() {
                start_scan(&state);
            }
        });
    }
    {
        let weak = Rc::downgrade(&state);
        state.borrow().search.connect_search_changed(move |_| {
            if let Some(state) = weak.upgrade() {
                apply_filters(&mut state.borrow_mut());
            }
        });
    }
    {
        let weak = Rc::downgrade(&state);
        state
            .borrow()
            .store_filter
            .connect_selected_notify(move |_| {
                if let Some(state) = weak.upgrade() {
                    apply_filters(&mut state.borrow_mut());
                }
            });
    }

    {
        let weak = Rc::downgrade(&state);
        state.borrow().sort.connect_selected_notify(move |_| {
            if let Some(state) = weak.upgrade() {
                apply_filters(&mut state.borrow_mut());
            }
        });
        let weak = Rc::downgrade(&state);
        state.borrow().only_measured.connect_toggled(move |_| {
            if let Some(state) = weak.upgrade() {
                apply_filters(&mut state.borrow_mut());
            }
        });
    }
    start_history_updates(&state);
    start_scan(&state);
    page_stack.upcast()
}

fn measurement_target(record: &GameRecord) -> Option<super::mangohud_setup::GameTarget> {
    let shortcut_id = record
        .key
        .strip_prefix("steam-shortcut:")
        .and_then(|key| key.rsplit(':').next())
        .filter(|id| id.parse::<u32>().is_ok());
    let heroic_id = record
        .key
        .strip_prefix("heroic:")
        .and_then(|key| key.split_once(':').map(|(_, id)| id.to_owned()));
    (record.app_id.is_some() || heroic_id.is_some() || shortcut_id.is_some()).then(|| {
        super::mangohud_setup::GameTarget {
            title: record.title.clone(),
            steam_app_id: record
                .app_id
                .clone()
                .or_else(|| shortcut_id.map(str::to_owned)),
            steam_root: record.steam_root.clone(),
            heroic_id,
            steam_shortcut: shortcut_id.is_some(),
            steam_shortcut_user: shortcut_id
                .and_then(|_| record.key.split(':').nth(2))
                .map(str::to_owned),
        }
    })
}

fn start_history_updates(state: &Rc<RefCell<LibraryUi>>) {
    let (tx, rx) = mpsc::sync_channel(1);
    thread::spawn(move || {
        loop {
            if tx.send(fps_source::read_history()).is_err() {
                break;
            }
            thread::sleep(Duration::from_secs(2));
        }
    });
    let weak = Rc::downgrade(state);
    glib::timeout_add_local(Duration::from_millis(500), move || {
        let Some(state) = weak.upgrade() else {
            return glib::ControlFlow::Break;
        };
        let mut ui = state.borrow_mut();
        let changed = if let Ok(sessions) = rx.try_recv() {
            ui.sessions = sessions;
            true
        } else {
            false
        };
        update_cards(&mut ui);
        if changed {
            apply_filters(&mut ui);
        }
        glib::ControlFlow::Continue
    });
}

fn update_cards(ui: &mut LibraryUi) {
    let live = FpsSource::global().snapshot();
    let live_id = live.game_id.clone().or_else(|| {
        live.game
            .as_deref()
            .and_then(game_history::resolve)
            .map(|game| game.id)
    });
    for (id, card) in &mut ui.cards {
        let matching = ui
            .sessions
            .iter()
            .filter(|session| game_history::belongs(session, id));
        let totals = game_history::aggregate(matching.clone());
        if game_history::latest(matching).is_some() {
            card.fps.set_label(
                &totals
                    .average
                    .map(|fps| format!("{fps:.0}"))
                    .unwrap_or_else(|| "—".into()),
            );
            let (playtime, unit) = format_playtime(totals.seconds);
            card.total.set_label(&playtime);
            card.total_unit.set_label(unit);
            card.extra
                .set_label(&format!("{} sessões", totals.sessions));
        } else {
            card.fps.set_label("—");
            card.total.set_label("—");
            card.total_unit.set_label("hours");
            card.extra.set_label("");
        }
        let playing = live_id.as_deref() == Some(id.as_str());
        card.live.set_label(&if playing {
            live.current_fps
                .map(|fps| format!("● Jogando agora · {fps:.0} FPS"))
                .unwrap_or_else(|| "● Jogando agora".into())
        } else {
            String::new()
        });
        card.live.set_visible(playing);
        card.stats = totals;
    }
}

// Discovery stays on the scan worker. Limit traversal and ignore launchers/tools.
fn executable_aliases(root: &Path, id: Option<&str>) -> Vec<String> {
    use std::os::unix::fs::PermissionsExt;
    let mut aliases = id.map(|id| vec![id.to_owned()]).unwrap_or_default();
    if let Some(name) = root.file_name().and_then(|name| name.to_str()) {
        aliases.push(name.to_owned());
    }
    let mut pending = vec![(root.to_owned(), 0)];
    let mut visited = 0;
    while let Some((directory, depth)) = pending.pop() {
        let Ok(entries) = fs::read_dir(directory) else {
            continue;
        };
        for entry in entries.flatten() {
            visited += 1;
            if visited > 4000 {
                return aliases;
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_symlink() {
                continue;
            }
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_lowercase();
            if [
                "redist",
                "anticheat",
                "crash",
                "launcher",
                "uninstall",
                "unitycrash",
            ]
            .iter()
            .any(|word| name.contains(word))
            {
                continue;
            }
            if kind.is_dir() && depth < 4 {
                pending.push((path, depth + 1));
            } else if kind.is_file()
                && (name.ends_with(".exe")
                    || ((path.extension().is_none()
                        || name.ends_with(".x86_64")
                        || name.ends_with(".x86"))
                        && entry
                            .metadata()
                            .is_ok_and(|meta| meta.permissions().mode() & 0o111 != 0)))
                && let Some(stem) = path.file_stem().and_then(|stem| stem.to_str())
            {
                aliases.push(stem.to_owned());
                aliases.push(entry.file_name().to_string_lossy().into_owned());
            }
        }
    }
    aliases.sort();
    aliases.dedup();
    aliases
}

fn start_scan(state: &Rc<RefCell<LibraryUi>>) {
    let (home, download_missing, automatic_fps_measurement, cached_keys) = {
        let mut ui = state.borrow_mut();
        if ui.scanning {
            return;
        }
        ui.scanning = true;
        ui.retry_scan.set_visible(false);
        ui.count.set_label(&fl!(I18N, "library-searching"));
        let cached_keys = ui
            .cards
            .iter()
            .filter(|(_, card)| card.has_cover)
            .map(|(key, _)| key.clone())
            .collect::<HashSet<_>>();
        let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
        let download_missing = crate::CONFIG.read().download_missing_covers;
        let automatic_fps_measurement = crate::CONFIG.read().automatic_fps_measurement;
        (
            home,
            download_missing,
            automatic_fps_measurement,
            cached_keys,
        )
    };

    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if automatic_fps_measurement {
                if let Err(error) = super::mangohud_setup::migrate_owned_steam_wrapper(&home) {
                    tracing::warn!(%error, "could not upgrade Steam measurement helper");
                }
            }
            let mut report = scan_installed_games(&home, download_missing, &cached_keys);
            if automatic_fps_measurement {
                let mut retry_targets = Vec::new();
                for game in &mut report.games {
                    let Some(target) = measurement_target(&game.record) else {
                        continue;
                    };
                    if crate::CONFIG
                        .read()
                        .fps_measurement_overrides
                        .get(&target_profile_key(&target))
                        .is_some_and(|enabled| !enabled)
                    {
                        continue;
                    }
                    match enable_automatic_measurement(&home, &target) {
                        Ok(()) => {}
                        Err(error) => {
                            tracing::warn!(game = %target.title, %error, "could not enable automatic FPS measurement");
                            if error.contains("Feche a Steam completamente") || error.contains("Steam ainda está aberta") {
                                retry_targets.push(target);
                            }
                        }
                    }
                }
                enqueue_automatic_measurement_retries(home.clone(), retry_targets);
            }
            Ok::<_, String>(report)
        }))
        .unwrap_or_else(|payload| {
            let detail = payload
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| payload.downcast_ref::<&str>().map(|text| (*text).to_owned()))
                .unwrap_or_else(|| "erro inesperado durante a busca".to_owned());
            Err(detail)
        });
        let _ = sender.send(result);
    });

    let weak = Rc::downgrade(state);
    glib::timeout_add_local(Duration::from_millis(40), move || {
        match receiver.try_recv() {
            Ok(Ok(report)) => {
                if let Some(state) = weak.upgrade() {
                    finish_scan(&state, report);
                }
                glib::ControlFlow::Break
            }
            Ok(Err(error)) => {
                tracing::error!(%error, "game-library scan failed");
                if let Some(state) = weak.upgrade() {
                    let mut ui = state.borrow_mut();
                    ui.scanning = false;
                    ui.count
                        .set_label(&fl!(I18N, "library-scan-failed", error = error));
                    ui.retry_scan.set_visible(true);
                }
                glib::ControlFlow::Break
            }
            Err(mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
            Err(mpsc::TryRecvError::Disconnected) => {
                if let Some(state) = weak.upgrade() {
                    let mut ui = state.borrow_mut();
                    ui.scanning = false;
                    ui.count
                        .set_label(&fl!(I18N, "library-scan-failed-generic"));
                    ui.retry_scan.set_visible(true);
                }
                glib::ControlFlow::Break
            }
        }
    });
}

fn enqueue_automatic_measurement_retries(
    home: PathBuf,
    targets: Vec<super::mangohud_setup::GameTarget>,
) {
    if targets.is_empty() {
        return;
    }
    let queue = AUTO_MEASUREMENT_RETRY_QUEUE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(mut queue) = queue.lock() {
        for target in targets {
            let key = target
                .steam_app_id
                .as_ref()
                .map(|id| {
                    format!(
                        "steam:{}:{}:{id}",
                        target.steam_shortcut_user.as_deref().unwrap_or_default(),
                        target
                            .steam_root
                            .as_ref()
                            .map(|root| root.display().to_string())
                            .unwrap_or_default()
                    )
                })
                .or_else(|| target.heroic_id.as_ref().map(|id| format!("heroic:{id}")));
            if let Some(key) = key {
                queue.insert(key, target);
            }
        }
    }
    if AUTO_MEASUREMENT_RETRY_ACTIVE
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    thread::spawn(move || {
        // Steam keeps localconfig.vdf in memory while running. Retry in the
        // background so every detected game is configured as soon as it closes.
        for _ in 0..120 {
            thread::sleep(Duration::from_secs(15));
            let pending = {
                let mut queue = match AUTO_MEASUREMENT_RETRY_QUEUE
                    .get_or_init(|| Mutex::new(HashMap::new()))
                    .lock()
                {
                    Ok(queue) => queue,
                    Err(_) => break,
                };
                std::mem::take(&mut *queue)
            };
            for (key, target) in pending {
                if !crate::CONFIG.read().automatic_fps_measurement {
                    continue;
                }
                if crate::CONFIG
                    .read()
                    .fps_measurement_overrides
                    .get(&target_profile_key(&target))
                    .is_some_and(|enabled| !enabled)
                {
                    continue;
                }
                if let Err(error) = enable_automatic_measurement(&home, &target) {
                    tracing::debug!(game = %target.title, %error, "automatic FPS measurement is still pending");
                    if (error.contains("Feche a Steam completamente")
                        || error.contains("Steam ainda está aberta"))
                        && let Ok(mut queue) = AUTO_MEASUREMENT_RETRY_QUEUE
                            .get_or_init(|| Mutex::new(HashMap::new()))
                            .lock()
                    {
                        queue.insert(key, target);
                    }
                }
            }
            let queue = AUTO_MEASUREMENT_RETRY_QUEUE.get_or_init(|| Mutex::new(HashMap::new()));
            let Ok(queue) = queue.lock() else {
                break;
            };
            if queue.is_empty() {
                AUTO_MEASUREMENT_RETRY_ACTIVE.store(false, Ordering::Release);
                return;
            }
        }
        if let Ok(_queue) = AUTO_MEASUREMENT_RETRY_QUEUE
            .get_or_init(|| Mutex::new(HashMap::new()))
            .lock()
        {
            AUTO_MEASUREMENT_RETRY_ACTIVE.store(false, Ordering::Release);
        } else {
            AUTO_MEASUREMENT_RETRY_ACTIVE.store(false, Ordering::Release);
        }
    });
}

pub(super) fn enable_automatic_measurement(
    home: &Path,
    target: &super::mangohud_setup::GameTarget,
) -> Result<(), String> {
    let mut preferences = super::mangohud_setup::read_game_launch_preferences(home, target)?;
    remember_automatic_measurement_originals(target, &preferences);
    if preferences
        .get("ENABLE_VKBASALT")
        .is_some_and(|value| value == "1")
    {
        if super::mangohud_setup::read_game_vkbasalt_has_cas(&preferences)? {
            let sharpness = super::mangohud_setup::read_game_vkbasalt_sharpness(&preferences)?;
            preferences.insert("VKBASALT_CAS_SHARPNESS".into(), format!("{sharpness:.2}"));
        }
        if let Some(antialiasing) =
            super::mangohud_setup::read_game_vkbasalt_antialiasing(&preferences)?
        {
            preferences.insert("EMBERGPU_VKBASALT_AA".into(), antialiasing.into());
        }
    }
    let vars = automatic_measurement_vars(preferences);
    super::mangohud_setup::apply_game_launch_preferences(home, target, &vars, None).map(|_| ())
}

pub(super) fn remember_automatic_measurement_originals(
    target: &super::mangohud_setup::GameTarget,
    preferences: &HashMap<String, String>,
) {
    let profile_key = target_profile_key(target);
    if !crate::CONFIG
        .read()
        .fps_measurement_originals
        .contains_key(&profile_key)
    {
        crate::CONFIG.write().edit(|config| {
            config.fps_measurement_originals.insert(
                profile_key,
                ["MANGOHUD", "MANGOHUD_CONFIG"]
                    .into_iter()
                    .map(|key| {
                        (
                            key.to_owned(),
                            preferences.get(key).cloned().unwrap_or_default(),
                        )
                    })
                    .collect(),
            );
        });
    }
}

pub(super) fn restore_automatic_measurement(
    home: &Path,
    target: &super::mangohud_setup::GameTarget,
) -> Result<(String, bool), String> {
    let profile_key = target_profile_key(target);
    let original = crate::CONFIG
        .read()
        .fps_measurement_originals
        .get(&profile_key)
        .cloned()
        .unwrap_or_default();
    let was_enabled = original.get("MANGOHUD").is_some_and(|value| value == "1");
    let vars = ["MANGOHUD", "MANGOHUD_CONFIG"]
        .into_iter()
        .map(|key| {
            (
                key.to_owned(),
                original.get(key).cloned().unwrap_or_default(),
            )
        })
        .collect::<Vec<_>>();
    if target.steam_app_id.is_some() {
        super::mangohud_setup::close_steam_for_profile_update(target)?;
    }
    let result = super::mangohud_setup::apply_game_launch_preferences(home, target, &vars, None)?;
    crate::CONFIG.write().edit(|config| {
        config.fps_measurement_originals.remove(&profile_key);
        config.fps_measurement_overrides.insert(profile_key, false);
    });
    Ok((
        format!("{} {result}", fl!(I18N, "fps-measurement-restored")),
        was_enabled,
    ))
}

pub(super) fn restore_all_automatic_measurements(home: &Path) -> Result<String, String> {
    let mut originals = crate::CONFIG
        .read()
        .fps_measurement_originals
        .clone()
        .into_keys()
        .collect::<Vec<_>>();
    originals.sort();
    if originals.is_empty() {
        return Ok(fl!(I18N, "fps-measurement-restore-none"));
    }

    let steam_roots = super::mangohud_setup::steam_installations(home);
    let mut restored = 0;
    let mut failures = Vec::new();
    for profile in originals {
        let target = if let Some(parts) = profile.strip_prefix("steam-shortcut:") {
            let fields = parts.split(':').collect::<Vec<_>>();
            let [origin, user, id] = fields.as_slice() else {
                failures.push(profile);
                continue;
            };
            let root = steam_roots.iter().find(|root| {
                root.to_string_lossy()
                    .contains(".var/app/com.valvesoftware.Steam/")
                    == (*origin == "flatpak")
            });
            let Some(root) = root else {
                failures.push(profile);
                continue;
            };
            super::mangohud_setup::GameTarget {
                title: (*id).into(),
                steam_app_id: Some((*id).into()),
                steam_root: Some(root.clone()),
                heroic_id: None,
                steam_shortcut: true,
                steam_shortcut_user: Some((*user).into()),
            }
        } else if let Some(parts) = profile.strip_prefix("steam:") {
            let Some((installation, app_id)) = parts.split_once(':') else {
                failures.push(profile);
                continue;
            };
            let root = steam_roots.iter().find(|root| {
                let flatpak = root
                    .to_string_lossy()
                    .contains(".var/app/com.valvesoftware.Steam/");
                (installation == "flatpak") == flatpak
            });
            let Some(root) = root else {
                failures.push(format!("{app_id}: Steam {installation} não encontrada"));
                continue;
            };
            super::mangohud_setup::GameTarget {
                title: app_id.to_owned(),
                steam_app_id: Some(app_id.to_owned()),
                steam_root: Some(root.clone()),
                heroic_id: None,
                steam_shortcut: false,
                steam_shortcut_user: None,
            }
        } else if let Some(heroic_id) = profile.strip_prefix("heroic:") {
            super::mangohud_setup::GameTarget {
                title: heroic_id.to_owned(),
                steam_app_id: None,
                steam_root: None,
                heroic_id: Some(heroic_id.to_owned()),
                steam_shortcut: false,
                steam_shortcut_user: None,
            }
        } else {
            failures.push(profile);
            continue;
        };

        match restore_automatic_measurement(home, &target) {
            Ok(_) => restored += 1,
            Err(error) => failures.push(format!("{}: {error}", target.title)),
        }
    }

    if failures.is_empty() {
        Ok(fl!(
            I18N,
            "fps-measurement-restore-all-done",
            count = restored
        ))
    } else {
        Err(format!(
            "{} restauração(ões) concluída(s); falhas: {}",
            restored,
            failures.join("; ")
        ))
    }
}

pub(super) fn target_profile_key(target: &super::mangohud_setup::GameTarget) -> String {
    if let Some(app_id) = &target.steam_app_id {
        let flatpak = target.steam_root.as_ref().is_some_and(|root| {
            root.to_string_lossy()
                .contains(".var/app/com.valvesoftware.Steam/")
        });
        let origin = if flatpak { "flatpak" } else { "native" };
        if target.steam_shortcut {
            format!(
                "steam-shortcut:{origin}:{}:{app_id}",
                target.steam_shortcut_user.as_deref().unwrap_or_default()
            )
        } else {
            format!("steam:{origin}:{app_id}")
        }
    } else {
        format!("heroic:{}", target.heroic_id.as_deref().unwrap_or_default())
    }
}

fn automatic_measurement_vars(mut preferences: HashMap<String, String>) -> Vec<(String, String)> {
    preferences.insert("MANGOHUD".into(), "1".into());
    preferences
        .entry("MANGOHUD_CONFIG".into())
        .or_insert_with(|| "alpha=0,background_alpha=0".into());
    let mut vars = preferences.into_iter().collect::<Vec<_>>();
    vars.sort_by(|left, right| left.0.cmp(&right.0));
    vars
}

fn finish_scan(state: &Rc<RefCell<LibraryUi>>, report: ScanReport) {
    let page_stack = state.borrow().page_stack.clone();
    let mut ui = state.borrow_mut();
    let new_game_count = if ui.initial_scan_done {
        report
            .games
            .iter()
            .filter(|game| !ui.records.iter().any(|old| old.key == game.record.key))
            .count()
    } else {
        0
    };
    ui.new_game_count = ui.new_game_count.saturating_add(new_game_count);
    ui.initial_scan_done = true;
    ui.records = report
        .games
        .iter()
        .map(|game| game.record.clone())
        .collect();
    game_history::register(
        ui.records
            .iter()
            .map(|game| game_history::Identity {
                id: game.key.clone(),
                name: game.title.clone(),
                aliases: game.aliases.clone(),
            })
            .collect(),
    );
    let mut seen = HashSet::new();
    for scanned in report.games {
        let key = scanned.record.key.clone();
        seen.insert(key.clone());
        let texture = scanned.cover.map(texture_from_decoded);
        if let Some(texture) = texture.as_ref() {
            ui.texture_cache.insert(key.clone(), texture.clone());
        }
        let cached_texture = ui.texture_cache.get(&key).cloned();
        if let Some(card) = ui.cards.get_mut(&key) {
            card.title.set_label(&scanned.record.title);
            card.source.set_label(scanned.record.source_label());
            if let Some(texture) = cached_texture {
                card.picture.set_paintable(Some(&texture));
                card.picture.set_visible(true);
                card.has_cover = true;
            } else {
                card.picture.set_visible(false);
                if scanned.cover_failed {
                    tracing::warn!(game = %scanned.record.title, "could not decode game cover");
                }
            }
        } else {
            let (card, texture) = create_card(&scanned.record, texture, state, &page_stack);
            if let Some(texture) = texture {
                ui.texture_cache.insert(key.clone(), texture);
            }
            ui.gallery.insert(&card.widget, -1);
            ui.cards.insert(key, card);
        }
    }

    let removed = ui
        .cards
        .keys()
        .filter(|key| !seen.contains(*key))
        .cloned()
        .collect::<Vec<_>>();
    for key in removed {
        if let Some(card) = ui.cards.remove(&key) {
            ui.gallery.remove(&card.widget);
        }
        ui.texture_cache.remove(&key);
    }
    ui.scanning = false;
    ui.retry_scan.set_visible(false);
    update_cards(&mut ui);
    apply_filters(&mut ui);
}

fn texture_from_decoded(image: DecodedCover) -> gdk::Texture {
    let format = if image.has_alpha {
        gdk::MemoryFormat::R8g8b8a8
    } else {
        gdk::MemoryFormat::R8g8b8
    };
    gdk::MemoryTexture::new(
        image.width,
        image.height,
        format,
        &image.pixels,
        image.stride,
    )
    .upcast()
}

/// A compact row for the Home page, backed by the same installed-game scanner
/// and artwork cache as the full library.
pub fn home_games_widget() -> gtk::Widget {
    let section = gtk::Box::new(gtk::Orientation::Vertical, 7);
    let heading = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let title = gtk::Label::new(Some(&fl!(I18N, "home-your-games")));
    title.set_halign(gtk::Align::Start);
    title.set_hexpand(true);
    title.add_css_class("home-eyebrow");
    heading.append(&title);
    let note = gtk::Label::new(Some(&fl!(I18N, "home-click-to-play")));
    note.add_css_class("ember-muted");
    heading.append(&note);
    section.append(&heading);

    let games_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    games_row.set_halign(gtk::Align::Start);
    section.append(&games_row);
    let status = gtk::Label::new(Some(&fl!(I18N, "library-searching")));
    status.set_halign(gtk::Align::Start);
    status.add_css_class("ember-muted");
    section.append(&status);

    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let (sender, receiver) = mpsc::sync_channel(1);
    thread::Builder::new()
        .name("ember-home-games".into())
        .spawn(move || {
            let sessions = fps_source::read_history();
            let mut report = scan_installed_games(&home, false, &HashSet::new());
            report.games.sort_by(|left, right| {
                let totals = |key: &str| {
                    game_history::aggregate(
                        sessions
                            .iter()
                            .filter(|session| game_history::belongs(session, key)),
                    )
                };
                let left_totals = totals(&left.record.key);
                let right_totals = totals(&right.record.key);
                right_totals
                    .last_played
                    .cmp(&left_totals.last_played)
                    .then_with(|| right.cover.is_some().cmp(&left.cover.is_some()))
                    .then_with(|| left.record.title.cmp(&right.record.title))
            });
            let _ = sender.send(report.games.into_iter().take(4).collect::<Vec<_>>());
        })
        .ok();

    let games_row_ref = games_row.clone();
    let status_ref = status.clone();
    glib::timeout_add_local(Duration::from_millis(100), move || {
        let games = match receiver.try_recv() {
            Ok(games) => games,
            Err(mpsc::TryRecvError::Empty) => return glib::ControlFlow::Continue,
            Err(mpsc::TryRecvError::Disconnected) => {
                status_ref.set_label(&fl!(I18N, "library-read-failed"));
                return glib::ControlFlow::Break;
            }
        };
        while let Some(child) = games_row_ref.first_child() {
            games_row_ref.remove(&child);
        }
        for game in games {
            let record = game.record;
            let button = gtk::Button::new();
            button.add_css_class("home-game-button");
            button.set_size_request(220, -1);
            button.set_hexpand(false);
            button.set_tooltip_text(Some(&fl!(
                I18N,
                "home-launch-game-tooltip",
                game = record.title.clone(),
                store = record.source_label()
            )));
            let content = gtk::Box::new(gtk::Orientation::Vertical, 5);
            let artwork = gtk::Overlay::new();
            artwork.set_size_request(204, 112);
            artwork.set_overflow(gtk::Overflow::Hidden);
            artwork.set_child(Some(&placeholder_art_sized(&record.title, 204, 112)));
            if let Some(cover) = game.cover {
                let picture = gtk::Picture::new();
                picture.set_content_fit(gtk::ContentFit::Cover);
                picture.set_can_shrink(true);
                picture.set_paintable(Some(&texture_from_decoded(cover)));
                artwork.add_overlay(&picture);
            }
            content.append(&artwork);
            let name = gtk::Label::new(Some(&record.title));
            name.set_halign(gtk::Align::Center);
            name.set_ellipsize(gtk::pango::EllipsizeMode::End);
            name.set_max_width_chars(13);
            name.add_css_class("home-game-title");
            content.append(&name);
            let source = gtk::Label::new(Some(record.source_label()));
            source.add_css_class("home-game-store");
            content.append(&source);
            button.set_child(Some(&content));
            let launch_status = status_ref.clone();
            button.connect_clicked(move |_| launch_game(&record, &launch_status));
            games_row_ref.append(&button);
        }
        status_ref.set_visible(games_row_ref.first_child().is_none());
        status_ref.set_label(&if games_row_ref.first_child().is_none() {
            fl!(I18N, "library-no-installed-games")
        } else {
            String::new()
        });
        glib::ControlFlow::Break
    });

    section.upcast()
}

fn launch_game(record: &GameRecord, status: &gtk::Label) {
    status.set_label("");
    status.set_visible(false);
    if record.store == Store::Steam {
        let Some(app_id) = record.app_id.clone() else {
            status.set_label(&fl!(I18N, "fps-measurement-invalid-appid"));
            status.set_visible(true);
            return;
        };
        let flatpak = record.steam_root.as_ref().is_some_and(|root| {
            root.to_string_lossy()
                .contains(".var/app/com.valvesoftware.Steam/")
        });
        let title = record.title.clone();
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            let result = if flatpak {
                super::mangohud_setup::host_program(
                    "flatpak",
                    &["run", "com.valvesoftware.Steam", "-applaunch", &app_id],
                )
            } else {
                super::mangohud_setup::host_program("steam", &["-applaunch", &app_id])
            };
            if !result.as_ref().is_ok_and(|output| output.status.success()) {
                tracing::warn!(?result, %app_id, flatpak, "could not start the selected Steam installation");
                let cause = match result {
                    Ok(output) => {
                        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
                        if stderr.is_empty() {
                            format!("o comando da Steam terminou com {}", output.status)
                        } else {
                            stderr
                        }
                    }
                    Err(error) => error.to_string(),
                };
                let _ = sender.send(fl!(
                    I18N,
                    "fps-measurement-launch-failed",
                    game = title,
                    cause = cause
                ));
            }
        });
        show_launch_error(status.clone(), receiver);
        return;
    }

    let uri = match record.store {
        Store::Steam => unreachable!("Steam launches use the selected installation above"),
        Store::Epic | Store::Gog | Store::Amazon | Store::Heroic => {
            let runner = match record.store {
                Store::Epic => "legendary",
                Store::Gog => "gog",
                Store::Amazon => "nile",
                Store::Heroic => "sideload",
                Store::Steam => unreachable!(),
            };
            record
                .key
                .strip_prefix("heroic:")
                .and_then(|key| key.split_once(':').map(|(_, id)| id))
                .map(|id| {
                    format!(
                        "heroic://launch?appName={}&runner={runner}",
                        encode_uri_component(id)
                    )
                })
        }
    };
    let Some(uri) = uri else {
        tracing::warn!(game = %record.title, "could not build launcher URI for game");
        status.set_label(&fl!(
            I18N,
            "fps-measurement-invalid-launcher",
            game = record.title.clone()
        ));
        status.set_visible(true);
        return;
    };
    if let Err(error) =
        gtk::gio::AppInfo::launch_default_for_uri(&uri, None::<&gtk::gio::AppLaunchContext>)
    {
        tracing::warn!(game = %record.title, %error, "could not launch game from Home");
        status.set_label(&fl!(
            I18N,
            "fps-measurement-heroic-failed",
            game = record.title.clone(),
            error = error.to_string()
        ));
        status.set_visible(true);
    }
}

fn show_launch_error(status: gtk::Label, receiver: mpsc::Receiver<String>) {
    glib::timeout_add_local(Duration::from_millis(50), move || {
        match receiver.try_recv() {
            Ok(message) => {
                status.set_label(&message);
                status.set_visible(true);
                glib::ControlFlow::Break
            }
            Err(mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
            Err(mpsc::TryRecvError::Disconnected) => glib::ControlFlow::Break,
        }
    });
}

fn encode_uri_component(value: &str) -> String {
    value
        .bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
                (byte as char).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}

fn create_card(
    record: &GameRecord,
    texture: Option<gdk::Texture>,
    state: &Rc<RefCell<LibraryUi>>,
    page_stack: &gtk::Stack,
) -> (GameCard, Option<gdk::Texture>) {
    let card = gtk::Overlay::new();
    card.add_css_class("ember-game-card");
    card.set_halign(gtk::Align::Fill);
    card.set_widget_name(&record.key);
    card.set_valign(gtk::Align::Start);
    card.set_size_request(144, -1);
    let card_body = gtk::Box::new(gtk::Orientation::Vertical, 0);
    card.set_child(Some(&card_body));
    let open = gtk::Button::new();
    open.add_css_class("ember-game-open");
    let content = gtk::Box::new(gtk::Orientation::Vertical, 6);
    open.set_child(Some(&content));
    card_body.append(&open);

    let artwork = gtk::Overlay::new();
    artwork.set_size_request(126, 96);
    artwork.set_overflow(gtk::Overflow::Hidden);
    let placeholder = placeholder_art_sized(&record.title, 126, 96);
    artwork.set_child(Some(&placeholder));
    let picture = gtk::Picture::new();
    picture.set_content_fit(gtk::ContentFit::Contain);
    picture.set_can_shrink(true);
    picture.set_halign(gtk::Align::Center);
    picture.set_valign(gtk::Align::Center);
    picture.set_size_request(82, 82);
    picture.set_visible(texture.is_some());
    if let Some(texture) = texture.as_ref() {
        picture.set_paintable(Some(texture));
    }
    artwork.add_overlay(&picture);
    content.append(&artwork);

    let name = gtk::Label::new(Some(&record.title));
    name.set_halign(gtk::Align::Center);
    name.set_ellipsize(gtk::pango::EllipsizeMode::End);
    name.set_max_width_chars(17);
    name.set_height_request(34);
    name.set_wrap(true);
    name.set_justify(gtk::Justification::Center);
    name.add_css_class("ember-game-title");
    content.append(&name);

    let stats = gtk::Grid::new();
    stats.set_column_homogeneous(true);
    stats.set_column_spacing(4);
    stats.set_row_spacing(1);
    for (column, text) in ["Play Total", "Avg. FPS"].into_iter().enumerate() {
        let label = gtk::Label::new(Some(text));
        label.add_css_class("ember-game-stat-heading");
        stats.attach(&label, column as i32, 0, 1, 1);
    }
    let total = gtk::Label::new(Some("—"));
    total.add_css_class("ember-game-total");
    stats.attach(&total, 0, 1, 1, 1);
    let fps = gtk::Label::new(Some("—"));
    fps.add_css_class("ember-game-fps");
    stats.attach(&fps, 1, 1, 1, 1);
    let total_unit = gtk::Label::new(Some("hours"));
    total_unit.add_css_class("ember-game-stat-unit");
    stats.attach(&total_unit, 0, 2, 1, 1);
    let fps_unit = gtk::Label::new(Some("fps"));
    fps_unit.add_css_class("ember-game-stat-unit");
    stats.attach(&fps_unit, 1, 2, 1, 1);
    content.append(&stats);

    let source = gtk::Label::new(Some(record.source_label()));
    source.set_halign(gtk::Align::Center);
    source.add_css_class("ember-game-source-badge");
    content.append(&source);

    let extra = gtk::Label::new(None);
    extra.set_wrap(true);
    extra.add_css_class("ember-game-extra");
    let live = gtk::Label::new(None);
    live.add_css_class("ember-game-live");
    for label in [&extra, &live] {
        content.append(label);
    }
    let favorite = gtk::ToggleButton::with_label("☆");
    favorite.add_css_class("ember-game-favorite");
    favorite.set_halign(gtk::Align::Start);
    favorite.set_valign(gtk::Align::Start);
    let favorite_key = record.key.clone();
    let is_favorite = crate::CONFIG.read().favorite_games.contains(&favorite_key);
    favorite.set_active(is_favorite);
    favorite.set_label(if is_favorite { "★" } else { "☆" });
    let favorite_tooltip = if is_favorite {
        fl!(I18N, "library-remove-favorite")
    } else {
        fl!(I18N, "library-add-favorite")
    };
    favorite.set_tooltip_text(Some(&favorite_tooltip));
    card.add_overlay(&favorite);
    let weak = Rc::downgrade(state);
    favorite.connect_toggled(move |button| {
        let selected = button.is_active();
        button.set_label(if selected { "★" } else { "☆" });
        let tooltip = if selected {
            fl!(I18N, "library-remove-favorite")
        } else {
            fl!(I18N, "library-add-favorite")
        };
        button.set_tooltip_text(Some(&tooltip));
        crate::CONFIG.write().edit(|config| {
            if selected {
                config.favorite_games.insert(favorite_key.clone());
            } else {
                config.favorite_games.remove(&favorite_key);
            }
        });
        if let Some(state) = weak.upgrade() {
            apply_filters(&mut state.borrow_mut());
        }
    });
    let weak = Rc::downgrade(state);
    let key = record.key.clone();
    let game_name = record.title.clone();
    let page_stack = page_stack.clone();
    open.connect_clicked(move |_button| {
        let Some(state) = weak.upgrade() else {
            return;
        };
        let target = state
            .borrow()
            .records
            .iter()
            .find(|record| record.key == key)
            .and_then(measurement_target);
        super::game_details::show(&game_name, target, &page_stack);
    });
    (
        GameCard {
            widget: card,
            picture,
            title: name,
            source,
            has_cover: texture.is_some(),
            total,
            total_unit,
            fps,
            extra,
            live,
            favorite,
            stats: Default::default(),
        },
        texture,
    )
}

fn format_playtime(seconds: f64) -> (String, &'static str) {
    let minutes = (seconds.max(0.0) / 60.0).round() as u64;
    if minutes >= 60 {
        (format!("{}", minutes / 60), "hours")
    } else if minutes > 0 {
        (format!("{}", minutes), "mins")
    } else {
        ("<1".into(), "min")
    }
}

fn placeholder_art(title: &str) -> gtk::DrawingArea {
    placeholder_art_sized(title, COVER_WIDTH, COVER_HEIGHT)
}

fn placeholder_art_sized(title: &str, art_width: i32, art_height: i32) -> gtk::DrawingArea {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    title.to_lowercase().hash(&mut hasher);
    let value = hasher.finish();
    let r = 0.35 + ((value & 0xff) as f64 / 255.0) * 0.12;
    let g = 0.10 + (((value >> 8) & 0xff) as f64 / 255.0) * 0.08;
    let b = 0.12 + (((value >> 16) & 0xff) as f64 / 255.0) * 0.09;
    let initials = initials(title);
    let area = gtk::DrawingArea::new();
    area.set_content_width(art_width);
    area.set_content_height(art_height);
    area.add_css_class("ember-game-placeholder");
    area.set_draw_func(move |_, context, width, height| {
        let gradient = gtk::cairo::LinearGradient::new(0.0, 0.0, width as f64, height as f64);
        gradient.add_color_stop_rgba(0.0, r, g, b, 1.0);
        gradient.add_color_stop_rgba(1.0, 0.10, 0.10, 0.12, 1.0);
        let _ = context.set_source(&gradient);
        let _ = context.paint();
        context.set_source_rgba(0.93, 0.11, 0.16, 0.2);
        context.arc(
            width as f64 * 0.78,
            height as f64 * 0.18,
            width.min(height) as f64 * 0.34,
            0.0,
            std::f64::consts::TAU,
        );
        let _ = context.fill();
        context.select_font_face(
            "Sans",
            gtk::cairo::FontSlant::Normal,
            gtk::cairo::FontWeight::Bold,
        );
        context.set_font_size(50.0);
        if let Ok(extents) = context.text_extents(&initials) {
            context.set_source_rgba(1.0, 1.0, 1.0, 0.9);
            context.move_to(
                (width as f64 - extents.width()) / 2.0 - extents.x_bearing(),
                (height as f64 - extents.height()) / 2.0 - extents.y_bearing(),
            );
            let _ = context.show_text(&initials);
        }
    });
    area
}

fn initials(title: &str) -> String {
    let words = title.split_whitespace().take(2).collect::<Vec<_>>();
    let result = if words.len() > 1 {
        words
            .iter()
            .filter_map(|word| word.chars().next())
            .collect::<String>()
    } else {
        title
            .chars()
            .filter(|c| c.is_alphanumeric())
            .take(2)
            .collect()
    };
    result.to_uppercase()
}

fn apply_filters(ui: &mut LibraryUi) {
    let query = ui.search.text().to_string().to_lowercase();
    let store_filter = ui.store_filter.selected();
    let mut sorted: Vec<_> = ui.cards.iter().collect();
    let mode = ui.sort.selected();
    sorted.sort_by(|(ak, a), (bk, b)| {
        let ordering = match mode {
            1 => a
                .title
                .text()
                .to_lowercase()
                .cmp(&b.title.text().to_lowercase()),
            2 => b.stats.seconds.total_cmp(&a.stats.seconds),
            3 => b
                .stats
                .average
                .partial_cmp(&a.stats.average)
                .unwrap_or(std::cmp::Ordering::Equal),
            _ => b.stats.last_played.cmp(&a.stats.last_played),
        };
        let favorite_order = b.favorite.is_active().cmp(&a.favorite.is_active());
        favorite_order
            .then(ordering)
            .then_with(|| a.title.text().cmp(&b.title.text()))
            .then_with(|| ak.cmp(bk))
    });
    *ui.ranks.borrow_mut() = sorted
        .iter()
        .enumerate()
        .map(|(rank, (key, _))| ((*key).clone(), rank))
        .collect();
    ui.gallery.invalidate_sort();
    let mut visible = 0usize;
    let mut missing = 0usize;
    for card in ui.cards.values_mut() {
        let title_matches = card.title.text().to_lowercase().contains(&query);
        let store_matches = store_filter == 0
            || card
                .source
                .text()
                .to_ascii_uppercase()
                .starts_with(store_label_from_filter(store_filter));
        let show = title_matches
            && store_matches
            && (!ui.only_measured.is_active() || card.stats.sessions > 0);
        card.widget.set_visible(show);
        if let Some(parent) = card.widget.parent() {
            parent.set_visible(show);
        }
        if show {
            visible += 1;
            missing += usize::from(!card.has_cover);
        }
    }
    let new_games = if ui.new_game_count > 0 {
        if crate::CONFIG.read().automatic_fps_measurement {
            fl!(I18N, "library-new-games-auto", count = ui.new_game_count)
        } else {
            fl!(I18N, "library-new-games", count = ui.new_game_count)
        }
    } else {
        String::new()
    };
    ui.count.set_label(&fl!(
        I18N,
        "library-count",
        visible = visible,
        missing = missing,
        new_games = new_games
    ));
    ui.empty.set_label(&if ui.cards.is_empty() {
        fl!(I18N, "library-no-installed-games")
    } else {
        fl!(I18N, "library-empty-filter")
    });
    ui.empty.set_visible(visible == 0);
}

fn store_label_from_filter(index: u32) -> &'static str {
    match index {
        1 => "STEAM",
        2 => "EPIC",
        3 => "GOG",
        4 => "AMAZON",
        5 => "HEROIC",
        _ => "",
    }
}

fn scan_installed_games(
    home: &Path,
    download_missing: bool,
    cached_keys: &HashSet<String>,
) -> ScanReport {
    let mut records = scan_steam(home, download_missing);
    records.extend(scan_heroic(home));
    records.sort_by_key(|a| a.title.to_lowercase());
    records.dedup_by(|a, b| a.key == b.key);

    let mut games = Vec::with_capacity(records.len());
    for mut record in records {
        let cached = cached_keys.contains(&record.key);
        if cached {
            games.push(ScannedGame {
                record,
                cover: None,
                cover_failed: false,
            });
            continue;
        }
        if record.cover_path.is_none()
            && download_missing
            && record.store == Store::Steam
            && let Some(app_id) = record.app_id.as_deref()
        {
            record.cover_path = download_steam_cover(home, app_id);
        }
        let (cover, cover_failed) = match record.cover_path.as_deref() {
            Some(path) => match decode_cover(path) {
                Ok(cover) => (Some(cover), false),
                Err(error) => {
                    tracing::warn!(path = %path.display(), %error, "could not decode game cover");
                    (None, true)
                }
            },
            None => (None, false),
        };
        games.push(ScannedGame {
            record,
            cover,
            cover_failed,
        });
    }
    ScanReport { games }
}

fn decode_cover(path: &Path) -> Result<DecodedCover, String> {
    let pixbuf = Pixbuf::from_file_at_scale(path, COVER_WIDTH, COVER_HEIGHT, true)
        .map_err(|error| error.to_string())?;
    let pixels = pixbuf.read_pixel_bytes();
    Ok(DecodedCover {
        width: pixbuf.width(),
        height: pixbuf.height(),
        stride: pixbuf.rowstride() as usize,
        has_alpha: pixbuf.has_alpha(),
        pixels,
    })
}

fn scan_steam(home: &Path, download_missing: bool) -> Vec<GameRecord> {
    let mut games = Vec::new();
    for steam in super::mangohud_setup::steam_installations(home) {
        games.extend(scan_steam_shortcuts(&steam));
        for library in super::mangohud_setup::steam_library_paths(&steam) {
            let apps = library.join("steamapps");
            for manifest in library_manifests(&apps) {
                let fields = parse_steam_manifest(&manifest);
                let (Some(app_id), Some(title), Some(install_dir)) = (
                    fields.get("appid"),
                    fields.get("name"),
                    fields.get("installdir"),
                ) else {
                    continue;
                };
                if title.trim().is_empty()
                    || fields
                        .get("type")
                        .is_some_and(|kind| kind.eq_ignore_ascii_case("tool"))
                    || is_steam_support_component(title)
                {
                    continue;
                }
                let game_dir = apps.join("common").join(install_dir);
                let cover = find_steam_cover(&steam, app_id).or_else(|| find_game_cover(&game_dir));
                if cover.is_none() && !download_missing {
                    tracing::debug!(appid = app_id, game = title, "no local Steam artwork found");
                }
                let origin = if steam
                    .to_string_lossy()
                    .contains(".var/app/com.valvesoftware.Steam/")
                {
                    "flatpak"
                } else {
                    "native"
                };
                let mut aliases = executable_aliases(&game_dir, Some(app_id));
                aliases.push(format!("steam:{app_id}"));
                games.push(GameRecord {
                    key: format!("steam:{origin}:{app_id}"),
                    title: title.clone(),
                    store: Store::Steam,
                    app_id: Some(app_id.clone()),
                    steam_root: Some(steam.clone()),
                    cover_path: cover,
                    aliases,
                });
            }
        }
    }
    games
}

fn scan_steam_shortcuts(steam: &Path) -> Vec<GameRecord> {
    let mut games = Vec::new();
    let Ok(users) = fs::read_dir(steam.join("userdata")) else {
        return games;
    };
    for user in users.filter_map(Result::ok) {
        let user_id = user.file_name().to_string_lossy().into_owned();
        if user_id.is_empty() || !user_id.bytes().all(|byte| byte.is_ascii_digit()) {
            continue;
        }
        let config = user.path().join("config");
        let path = config.join("shortcuts.vdf");
        let shortcuts = match fs::read(&path) {
            Ok(bytes) => match super::steam_shortcuts::parse(&bytes) {
                Ok(shortcuts) => shortcuts,
                Err(error) => {
                    tracing::warn!(path = %path.display(), %error, "could not parse Steam shortcuts");
                    continue;
                }
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => {
                tracing::warn!(path = %path.display(), %error, "could not read Steam shortcuts");
                continue;
            }
        };
        let origin = if steam
            .to_string_lossy()
            .contains(".var/app/com.valvesoftware.Steam/")
        {
            "flatpak"
        } else {
            "native"
        };
        for shortcut in shortcuts {
            let grid = config.join("grid");
            // Steam stores custom grids under the shortcut's unsigned app ID.
            let cover = [
                format!("{}p.png", shortcut.id),
                format!("{}p.jpg", shortcut.id),
                format!("{}.png", shortcut.id),
                format!("{}.jpg", shortcut.id),
            ]
            .iter()
            .map(|name| grid.join(name))
            .find(|path| path.is_file())
            .or_else(|| {
                let icon = PathBuf::from(shortcut.icon.trim_matches('"'));
                (icon.is_file() && is_supported_image(&icon)).then_some(icon)
            });
            let mut aliases = vec![shortcut.title.clone(), format!("steam:{}", shortcut.id)];
            let executable = Path::new(shortcut.executable.trim_matches('"'));
            if let Some(name) = executable.file_name().and_then(|name| name.to_str()) {
                aliases.push(name.to_owned());
            }
            if let Some(stem) = executable.file_stem().and_then(|name| name.to_str()) {
                aliases.push(stem.to_owned());
            }
            games.push(GameRecord {
                key: format!("steam-shortcut:{origin}:{user_id}:{}", shortcut.id),
                title: shortcut.title,
                store: Store::Steam,
                // Shortcut launch options live in binary shortcuts.vdf, not in
                // localconfig.vdf. Do not feed these IDs to the store-game writer.
                app_id: None,
                steam_root: Some(steam.to_owned()),
                cover_path: cover,
                aliases,
            });
        }
    }
    games
}

/// Ask the host only for manifests in the libraries registered by Steam. This
/// also works on secondary disks without granting the app broad filesystem access.
fn library_manifests(apps: &Path) -> Vec<String> {
    if let Ok(entries) = fs::read_dir(apps) {
        return entries
            .filter_map(Result::ok)
            .filter(|entry| {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                name.starts_with("appmanifest_") && name.ends_with(".acf")
            })
            .filter_map(|entry| fs::read_to_string(entry.path()).ok())
            .filter(|text| {
                parse_steam_manifest(text)
                    .get("installdir")
                    .is_some_and(|name| apps.join("common").join(name).is_dir())
            })
            .collect();
    }
    if std::env::var_os("FLATPAK_ID").is_none() {
        return Vec::new();
    }
    let Some(path) = apps.to_str() else {
        return Vec::new();
    };
    let script = r#"for manifest in "$1"/appmanifest_*.acf; do
        [ -f "$manifest" ] || continue
        install_dir=$(sed -n 's/^[[:space:]]*"installdir"[[:space:]]*"\([^"]*\)".*/\1/p' "$manifest" | head -n 1)
        [ -n "$install_dir" ] && [ -d "$1/common/$install_dir" ] || continue
        cat -- "$manifest"
        printf '\0'
    done"#;
    match super::mangohud_setup::host_program("sh", &["-c", script, "adrenalina-library", path]) {
        Ok(output) if output.status.success() => output
            .stdout
            .split(|byte| *byte == 0)
            .filter(|bytes| !bytes.is_empty())
            .filter_map(|bytes| String::from_utf8(bytes.to_vec()).ok())
            .collect(),
        result => {
            tracing::warn!(path, ?result, "could not read Steam manifests from host");
            Vec::new()
        }
    }
}

fn parse_steam_manifest(text: &str) -> HashMap<String, String> {
    let mut values = HashMap::new();
    for line in text.lines() {
        let mut parts = line.split('"');
        let _ = parts.next();
        let Some(key) = parts.next() else {
            continue;
        };
        let _ = parts.next();
        let Some(value) = parts.next() else {
            continue;
        };
        if matches!(key, "appid" | "name" | "installdir" | "type") {
            values.insert(key.to_owned(), value.to_owned());
        }
    }
    values
}

fn is_steam_support_component(name: &str) -> bool {
    let normalized = name.to_lowercase().replace(['_', '-'], " ");
    [
        "proton",
        "steam linux runtime",
        "linux runtime",
        "steamworks common redistributables",
        "steamworks",
        "redistributable",
        "controller configs",
        "easyanticheat",
        "easy anti cheat",
        "anti cheat",
        "anticheat",
        "battleye",
        "battl eye",
        "vcredist",
        "visual c++",
        "directx",
    ]
    .iter()
    .any(|term| normalized.contains(term))
}

fn find_steam_cover(root: &Path, app_id: &str) -> Option<PathBuf> {
    let cache_dir = root.join("appcache/librarycache").join(app_id);
    let candidates = collect_image_files(&cache_dir);
    choose_steam_art(&candidates).or_else(|| {
        let legacy = root.join("steamapps/librarycache");
        [
            format!("{app_id}_library_600x900.jpg"),
            format!("{app_id}_library_600x900.png"),
            format!("{app_id}_library_hero.jpg"),
            format!("{app_id}_library_hero.png"),
            format!("{app_id}_header.jpg"),
            format!("{app_id}_header.png"),
            format!("{app_id}_icon.jpg"),
            format!("{app_id}_icon.png"),
        ]
        .iter()
        .map(|name| legacy.join(name))
        .find(|path| path.is_file())
    })
}

fn find_game_cover(directory: &Path) -> Option<PathBuf> {
    let candidates = collect_image_files(directory);
    choose_steam_art(&candidates)
}

fn collect_image_files(directory: &Path) -> Vec<PathBuf> {
    fn visit(directory: &Path, depth: usize, result: &mut Vec<PathBuf>) {
        if depth > 10 {
            return;
        }
        let entries = match fs::read_dir(directory) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
            Err(error) => {
                tracing::warn!(path = %directory.display(), %error, "could not scan artwork directory");
                return;
            }
        };
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    tracing::warn!(%error, "could not read artwork cache entry");
                    continue;
                }
            };
            let path = entry.path();
            let file_type = match entry.file_type() {
                Ok(kind) => kind,
                Err(error) => {
                    tracing::warn!(path = %path.display(), %error, "could not inspect artwork entry");
                    continue;
                }
            };
            if file_type.is_dir() {
                visit(&path, depth + 1, result);
            } else if file_type.is_file() && is_supported_image(&path) {
                result.push(path);
            }
        }
    }
    let mut paths = Vec::new();
    visit(directory, 0, &mut paths);
    paths.sort();
    paths
}

fn is_supported_image(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            matches!(
                extension.to_ascii_lowercase().as_str(),
                "jpg" | "jpeg" | "png"
            )
        })
}

fn choose_steam_art(paths: &[PathBuf]) -> Option<PathBuf> {
    let rank = |path: &Path| {
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if name.contains("library_600x900")
            || name.contains("library_capsule")
            || name.contains("capsule")
        {
            0
        } else if name.contains("library_hero") {
            1
        } else if name.contains("library_header") || name == "header.jpg" || name == "header.png" {
            2
        } else if name.contains("icon") || name.contains("logo") {
            3
        } else {
            4
        }
    };
    paths.iter().min_by_key(|path| rank(path)).cloned()
}

fn download_steam_cover(home: &Path, app_id: &str) -> Option<PathBuf> {
    if app_id.is_empty() || !app_id.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let cache = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".cache"))
        .join("ember-gpu/covers/steam");
    let target = cache.join(format!("{app_id}.jpg"));
    if target.is_file() {
        return Some(target);
    }
    if let Err(error) = fs::create_dir_all(&cache) {
        tracing::warn!(path = %cache.display(), %error, "could not create downloaded-cover cache");
        return None;
    }
    let url = format!("https://cdn.akamai.steamstatic.com/steam/apps/{app_id}/library_600x900.jpg");
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(8)))
        .build()
        .into();
    let response = match agent.get(&url).call() {
        Ok(response) => response,
        Err(error) => {
            tracing::debug!(appid = app_id, %error, "Steam cover download failed");
            return None;
        }
    };
    let bytes = match response
        .into_body()
        .with_config()
        .limit(MAX_DOWNLOAD_BYTES)
        .read_to_vec()
    {
        Ok(bytes) => bytes,
        Err(error) => {
            tracing::debug!(appid = app_id, %error, "could not read Steam cover response");
            return None;
        }
    };
    let temporary = cache.join(format!("{app_id}.jpg.part"));
    if let Err(error) = fs::write(&temporary, bytes) {
        tracing::warn!(path = %temporary.display(), %error, "could not cache downloaded Steam cover");
        return None;
    }
    if let Err(error) = Pixbuf::from_file_at_scale(&temporary, COVER_WIDTH, COVER_HEIGHT, true) {
        tracing::debug!(appid = app_id, %error, "Steam CDN response is not a valid cover image");
        let _ = fs::remove_file(&temporary);
        return None;
    }
    if let Err(error) = fs::rename(&temporary, &target) {
        tracing::warn!(path = %target.display(), %error, "could not finalize downloaded Steam cover");
        let _ = fs::remove_file(&temporary);
        return None;
    }
    Some(target)
}

fn scan_heroic(home: &Path) -> Vec<GameRecord> {
    let roots = [
        home.join(".var/app/com.heroicgameslauncher.hgl/config/heroic"),
        home.join(".config/heroic"),
    ];
    let mut games = Vec::new();
    for root in roots {
        if !root.is_dir() {
            continue;
        }
        let cache = root.join("images-cache");
        let mut metadata = HashMap::new();
        for filename in [
            "legendary_library.json",
            "legendary_gameinfo.json",
            "gog_library.json",
            "nile_library.json",
        ] {
            let path = root.join("store_cache").join(filename);
            if let Some(value) = read_json_file(&path) {
                collect_heroic_metadata(&value, &mut metadata, None);
            }
        }
        let configs = root.join("GamesConfig");
        if let Ok(entries) = fs::read_dir(&configs) {
            for entry in entries {
                let Ok(entry) = entry else {
                    tracing::warn!(path = %configs.display(), "could not read Heroic game-config entry");
                    continue;
                };
                if entry.path().extension().is_some_and(|ext| ext == "json")
                    && let Some(value) = read_json_file(&entry.path())
                {
                    collect_heroic_metadata(&value, &mut metadata, None);
                }
            }
        } else if configs.exists() {
            tracing::warn!(path = %configs.display(), "could not scan Heroic game configs");
        }
        let files = [
            ("legendary_install_info.json", Store::Epic, true),
            ("legendary_library.json", Store::Epic, false),
            ("legendary_gameinfo.json", Store::Epic, false),
            ("gog_install_info.json", Store::Gog, true),
            ("gog_library.json", Store::Gog, false),
            ("nile_install_info.json", Store::Amazon, true),
            ("nile_library.json", Store::Amazon, false),
        ];
        for (filename, store, install_db) in files {
            let path = root.join("store_cache").join(filename);
            let Some(json) = read_json_file(&path) else {
                continue;
            };
            collect_heroic_games(
                &json, store, install_db, &cache, &metadata, &mut games, None,
            );
        }
        for (directory, default_store) in [
            (root.join("sideload_apps"), Store::Heroic),
            (root.join("GamesConfig"), Store::Epic),
        ] {
            let entries = match fs::read_dir(&directory) {
                Ok(entries) => entries,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => {
                    tracing::warn!(path = %directory.display(), %error, "could not scan Heroic game-data directory");
                    continue;
                }
            };
            for entry in entries {
                let Ok(entry) = entry else {
                    tracing::warn!(path = %directory.display(), "could not read Heroic game-data entry");
                    continue;
                };
                if !entry.path().extension().is_some_and(|ext| ext == "json") {
                    continue;
                }
                let Some(json) = read_json_file(&entry.path()) else {
                    continue;
                };
                collect_heroic_games(
                    &json,
                    default_store,
                    false,
                    &cache,
                    &metadata,
                    &mut games,
                    None,
                );
            }
        }
    }
    games
}

fn read_json_file(path: &Path) -> Option<serde_json::Value> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
        Err(error) => {
            tracing::warn!(path = %path.display(), %error, "could not read Heroic game data");
            return None;
        }
    };
    match serde_json::from_str(&text) {
        Ok(value) => Some(value),
        Err(error) => {
            tracing::warn!(path = %path.display(), %error, "invalid Heroic game-data JSON");
            None
        }
    }
}

fn collect_heroic_games(
    value: &serde_json::Value,
    store: Store,
    install_database: bool,
    cache: &Path,
    metadata: &HashMap<String, HeroicMetadata>,
    games: &mut Vec<GameRecord>,
    inherited_id: Option<&str>,
) {
    match value {
        serde_json::Value::Array(items) => {
            for item in items {
                collect_heroic_games(
                    item,
                    store,
                    install_database,
                    cache,
                    metadata,
                    games,
                    inherited_id,
                );
            }
        }
        serde_json::Value::Object(fields) => {
            let title = ["title", "app_title", "displayName", "game_title", "name"]
                .iter()
                .filter_map(|key| fields.get(*key).and_then(serde_json::Value::as_str))
                .find(|value| !value.trim().is_empty());
            let id = ["app_name", "appName", "app_id", "appid", "gameId", "id"]
                .iter()
                .filter_map(|key| json_string(fields.get(*key)))
                .find(|value| !value.trim().is_empty());
            let id = id.or_else(|| inherited_id.map(str::to_owned));
            let installed_path = [
                "install_path",
                "installPath",
                "install_dir",
                "installDir",
                "path",
            ]
            .iter()
            .filter_map(|key| fields.get(*key).and_then(serde_json::Value::as_str))
            .find(|value| !value.trim().is_empty())
            .map(PathBuf::from);
            let explicit_installed = ["is_installed", "installed"]
                .iter()
                .any(|key| fields.get(*key).and_then(serde_json::Value::as_bool) == Some(true));
            let installed = explicit_installed
                || installed_path.as_deref().is_some_and(path_exists_logged)
                || (install_database
                    && (inherited_id.is_some() || id.is_some())
                    && !fields.is_empty());
            if installed && let Some(id) = id.as_deref() {
                let metadata_record = metadata.get(&id.to_lowercase());
                let title = title
                    .or_else(|| metadata_record.map(|record| record.title.as_str()))
                    .unwrap_or(id);
                let art = find_artwork_uri(fields)
                    .or_else(|| metadata_record.and_then(|record| record.artwork.as_deref()));
                let cover_path = art.and_then(|uri| heroic_cached_image(uri, cache));
                games.push(GameRecord {
                    key: format!("heroic:{store:?}:{id}"),
                    title: title.to_owned(),
                    store,
                    app_id: None,
                    steam_root: None,
                    cover_path,
                    aliases: installed_path
                        .as_deref()
                        .map(|path| executable_aliases(path, Some(id)))
                        .unwrap_or_else(|| vec![id.to_owned()]),
                });
            }
            for (key, item) in fields {
                if item.is_object() || item.is_array() {
                    collect_heroic_games(
                        item,
                        store,
                        install_database,
                        cache,
                        metadata,
                        games,
                        Some(key.as_str()),
                    );
                }
            }
        }
        _ => {}
    }
}

#[derive(Default)]
struct HeroicMetadata {
    title: String,
    artwork: Option<String>,
}

fn json_string(value: Option<&serde_json::Value>) -> Option<String> {
    value.and_then(|value| {
        value
            .as_str()
            .map(str::to_owned)
            .or_else(|| value.as_i64().map(|number| number.to_string()))
    })
}

fn collect_heroic_metadata(
    value: &serde_json::Value,
    metadata: &mut HashMap<String, HeroicMetadata>,
    inherited_id: Option<&str>,
) {
    match value {
        serde_json::Value::Array(items) => {
            for item in items {
                collect_heroic_metadata(item, metadata, inherited_id);
            }
        }
        serde_json::Value::Object(fields) => {
            let id = ["app_name", "appName", "app_id", "appid", "gameId", "id"]
                .iter()
                .filter_map(|key| json_string(fields.get(*key)))
                .find(|value| !value.trim().is_empty());
            let id = id.as_deref().or(inherited_id);
            let title = ["title", "app_title", "displayName", "game_title", "name"]
                .iter()
                .filter_map(|key| fields.get(*key).and_then(serde_json::Value::as_str))
                .find(|value| !value.trim().is_empty());
            if let (Some(id), Some(title)) = (id, title) {
                let entry = metadata.entry(id.to_lowercase()).or_default();
                if entry.title.is_empty() {
                    entry.title = title.to_owned();
                }
                if entry.artwork.is_none() {
                    entry.artwork = find_artwork_uri(fields).map(str::to_owned);
                }
            }
            for (key, item) in fields {
                if item.is_object() || item.is_array() {
                    collect_heroic_metadata(item, metadata, Some(key.as_str()));
                }
            }
        }
        _ => {}
    }
}

fn find_artwork_uri(fields: &serde_json::Map<String, serde_json::Value>) -> Option<&str> {
    [
        "art_cover",
        "cover",
        "cover_url",
        "box_art",
        "boxArt",
        "image",
        "art_square",
    ]
    .iter()
    .filter_map(|key| fields.get(*key).and_then(serde_json::Value::as_str))
    .find(|value| !value.trim().is_empty())
    .or_else(|| {
        fields
            .get("keyImages")
            .and_then(serde_json::Value::as_array)
            .and_then(|items| {
                items.iter().find_map(|item| {
                    item.as_object().and_then(|object| {
                        ["url", "image", "path"]
                            .iter()
                            .filter_map(|key| object.get(*key).and_then(serde_json::Value::as_str))
                            .next()
                    })
                })
            })
    })
}

fn heroic_cached_image(uri: &str, cache: &Path) -> Option<PathBuf> {
    if let Some(path) = uri.strip_prefix("file://") {
        let path = PathBuf::from(percent_decode(path));
        return existing_file_logged(&path);
    }
    if Path::new(uri).is_absolute() {
        let path = PathBuf::from(uri);
        return existing_file_logged(&path);
    }
    let real_url = uri
        .strip_prefix("imagecache://")
        .map(percent_decode)
        .unwrap_or_else(|| uri.to_owned());
    if !real_url.starts_with("http://") && !real_url.starts_with("https://") {
        return None;
    }
    let digest = sha256_hex(real_url.as_bytes());
    let path = cache.join(digest);
    existing_file_logged(&path)
}

fn existing_file_logged(path: &Path) -> Option<PathBuf> {
    match fs::metadata(path) {
        Ok(metadata) if metadata.is_file() => Some(path.to_path_buf()),
        Ok(_) => None,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => {
            tracing::warn!(path = %path.display(), %error, "could not inspect local game artwork");
            None
        }
    }
}

fn path_exists_logged(path: &Path) -> bool {
    match fs::metadata(path) {
        Ok(_) => true,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => {
            tracing::warn!(path = %path.display(), %error, "could not inspect game install path");
            false
        }
    }
}

fn sha256_hex(value: &[u8]) -> String {
    Sha256::digest(value)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && index + 2 < bytes.len()
            && let (Some(high), Some(low)) =
                (hex_value(bytes[index + 1]), hex_value(bytes[index + 2]))
        {
            decoded.push(high * 16 + low);
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

fn hex_value(value: u8) -> Option<u8> {
    match value {
        b'0'..=b'9' => Some(value - b'0'),
        b'a'..=b'f' => Some(value - b'a' + 10),
        b'A'..=b'F' => Some(value - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires a real Flatpak sandbox and a host-only fixture"]
    fn external_library_is_read_through_the_host_bridge() {
        let apps = PathBuf::from(
            std::env::var_os("ADRENALINA_EXTERNAL_LIBRARY").expect("host-only steamapps path"),
        );
        assert!(
            !apps.is_dir(),
            "fixture must not be granted directly to the sandbox"
        );
        let manifests = library_manifests(&apps);
        assert_eq!(manifests.len(), 1);
        assert_eq!(
            parse_steam_manifest(&manifests[0])["name"],
            "External Library Probe"
        );
    }

    #[test]
    fn same_game_in_two_steams_keeps_two_owners_and_launch_targets() {
        let home = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/steam_dual/home");
        let games = scan_steam(&home, false);
        assert_eq!(games.len(), 2);
        assert!(games.iter().any(|game| game.key == "steam:native:42"));
        assert!(games.iter().any(|game| game.key == "steam:flatpak:42"));
        for game in games {
            let target = measurement_target(&game).unwrap();
            assert_eq!(target.steam_root, game.steam_root);
            assert!(
                game.source_label()
                    .contains(if game.key.contains(":flatpak:") {
                        "FLATPAK"
                    } else {
                        "NATIVA"
                    })
            );
        }
    }

    #[test]
    fn reads_non_steam_shortcuts_without_using_the_store_game_writer() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let steam =
            std::env::temp_dir().join(format!("ember-shortcuts-{}-{nonce}", std::process::id()));
        let config = steam.join("userdata/123/config");
        fs::create_dir_all(config.join("grid")).unwrap();
        fs::write(
            config.join("shortcuts.vdf"),
            include_bytes!("../../../tests/fixtures/steam_shortcuts/shortcuts.vdf"),
        )
        .unwrap();
        let art = config.join("grid/4045620583p.png");
        fs::write(&art, b"artwork selection fixture").unwrap();
        let games = scan_steam_shortcuts(&steam);
        assert_eq!(games.len(), 2);
        let game = games
            .iter()
            .find(|game| game.title == "Fixture Non-Steam Game")
            .unwrap();
        assert_eq!(game.key, "steam-shortcut:native:123:4045620583");
        assert_eq!(game.cover_path.as_ref(), Some(&art));
        assert!(game.aliases.contains(&"game.exe".into()));
        let target = measurement_target(game).unwrap();
        assert!(target.steam_shortcut);
        assert_eq!(target.steam_app_id.as_deref(), Some("4045620583"));
        assert_eq!(game.source_label(), "STEAM · NÃO STEAM");
        fs::write(config.join("shortcuts.vdf"), b"broken").unwrap();
        assert!(scan_steam_shortcuts(&steam).is_empty());
        fs::remove_dir_all(steam).unwrap();
    }

    #[test]
    fn discovers_linux_unity_executables_with_architecture_extensions() {
        use std::os::unix::fs::PermissionsExt;
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("ember-alias-{}-{nonce}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let executable = root.join("Slime Split.x86_64");
        fs::write(&executable, b"test executable").unwrap();
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o755)).unwrap();
        let aliases = executable_aliases(&root, Some("5377740"));
        assert!(aliases.contains(&"Slime Split".to_string()));
        assert!(aliases.contains(&"Slime Split.x86_64".to_string()));
        fs::remove_dir_all(root).unwrap();
    }

    fn fixture(relative: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../tests/fixtures")
            .join(relative)
    }

    #[test]
    fn prefers_vertical_art_in_real_steam_cache_layout() {
        let root = fixture("steam");
        let cover = find_steam_cover(&root, "570").unwrap();
        assert!(cover.ends_with("library_600x900.png"));
    }

    #[test]
    fn reads_manifests_and_skips_proton_and_other_tools() {
        let home = fixture("steam_install");
        let games = scan_steam(&home, false);
        assert!(
            games
                .iter()
                .any(|game| game.title == "Fixture Demo" && game.cover_path.is_some())
        );
        assert!(
            games
                .iter()
                .any(|game| game.title == "Game Without Cover" && game.cover_path.is_none())
        );
        assert!(!games.iter().any(|game| game.title.contains("Proton")));
    }

    #[test]
    fn falls_back_to_hero_then_hashed_icon() {
        let root = fixture("steam_fallback");
        assert!(
            find_steam_cover(&root, "440")
                .unwrap()
                .ends_with("library_hero.jpg")
        );
        assert!(
            find_steam_cover(&root, "635")
                .unwrap()
                .ends_with("abcdef0123456789.jpg")
        );
    }

    #[test]
    fn maps_heroic_imagecache_urls_to_sha256_files_without_extensions() {
        let cache = fixture("heroic/images-cache");
        let url = "https://cdn.example.test/covers/game.jpg";
        let digest = sha256_hex(url.as_bytes());
        assert_eq!(
            heroic_cached_image(&format!("imagecache://{url}"), &cache),
            Some(cache.join(digest))
        );
    }

    #[test]
    fn reads_epic_gog_amazon_and_sideload_installs_from_heroic_data() {
        let home = fixture("heroic_home");
        let mut games = scan_heroic(&home);
        games.sort_by(|a, b| a.key.cmp(&b.key));
        assert!(games.iter().any(
            |game| game.title == "Epic Demo from library metadata" && game.store == Store::Epic
        ));
        assert!(
            games
                .iter()
                .any(|game| game.title == "GOG Demo from library metadata"
                    && game.store == Store::Gog)
        );
        assert!(
            games
                .iter()
                .any(|game| game.title == "Amazon Demo from library metadata"
                    && game.store == Store::Amazon)
        );
        assert!(
            games
                .iter()
                .any(|game| game.title == "Local Demo" && game.store == Store::Heroic)
        );
        assert!(games.iter().any(
            |game| game.title == "Epic Demo from library metadata" && game.cover_path.is_some()
        ));
    }

    #[test]
    fn excludes_steam_compatibility_tools() {
        assert!(is_steam_support_component("Proton EasyAntiCheat Runtime"));
        assert!(is_steam_support_component("Steam Linux Runtime 3.0"));
        assert!(is_steam_support_component(
            "Steamworks Common Redistributables"
        ));
        assert!(!is_steam_support_component("SlimeBreak Demo"));
    }

    #[test]
    fn malformed_cover_is_reported_as_a_decode_error() {
        let malformed = fixture("broken-cover.jpg");
        assert!(decode_cover(&malformed).is_err());
    }

    #[test]
    fn generates_stable_readable_placeholder_initials() {
        assert_eq!(initials("The Witcher 3"), "TW");
        assert_eq!(initials("Apex"), "AP");
    }

    #[test]
    fn automatic_measurement_keeps_existing_settings_and_hides_hud_for_new_games() {
        let preferences = HashMap::from([
            ("MANGOHUD_CONFIG".into(), "fps_limit=30".into()),
            ("ENABLE_VKBASALT".into(), "1".into()),
            ("VKBASALT_CONFIG_FILE".into(), "/tmp/game.conf".into()),
        ]);

        let vars = automatic_measurement_vars(preferences);
        let vars = vars.into_iter().collect::<HashMap<_, _>>();

        assert_eq!(vars.get("MANGOHUD").map(String::as_str), Some("1"));
        assert_eq!(
            vars.get("MANGOHUD_CONFIG").map(String::as_str),
            Some("fps_limit=30")
        );
        assert_eq!(vars.get("ENABLE_VKBASALT").map(String::as_str), Some("1"));
        assert_eq!(
            vars.get("VKBASALT_CONFIG_FILE").map(String::as_str),
            Some("/tmp/game.conf")
        );

        let vars = automatic_measurement_vars(HashMap::new())
            .into_iter()
            .collect::<HashMap<_, _>>();
        assert_eq!(
            vars.get("MANGOHUD_CONFIG").map(String::as_str),
            Some("alpha=0,background_alpha=0")
        );
    }
}
