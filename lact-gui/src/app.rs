mod about_dialog;
mod capture;
mod capture_shortcut;
pub(crate) mod components;
mod dashboard;
mod detachable_page;
pub(crate) mod diagnostics;
mod fps_source;
mod game_details;
mod game_history;
mod game_library;
mod gamescope_setup;
pub mod graphs_window;
mod info_dialog;
mod mangohud_setup;
pub(crate) mod msg;
mod optiscaler;
mod overdrive_dialog;
mod page_navigation;
pub(crate) mod pages;
mod preferences_dialog;
mod process_monitor;
mod profiles;
mod proton_setup;
mod steam_shortcuts;
mod system_hardware;
pub(crate) mod utils;

/// Start FPS log ingestion as soon as the GUI process starts. The dashboard and
/// game library can be delayed while the daemon connects, but MangoHud logs may
/// already exist by then and must still be imported.
pub(crate) fn initialize_fps_source() {
    let _ = fps_source::FpsSource::global();
}

use crate::{
    APP_ID, CONFIG, I18N,
    app::{
        about_dialog::{AboutDialog, AboutDialogMsg},
        components::loader,
        dashboard::Dashboard,
        info_dialog::{
            InfoDialog, InfoDialogConfirmation, InfoDialogData, InfoDialogId, InfoDialogMsg,
        },
        overdrive_dialog::{OverdriveDialog, OverdriveDialogMsg},
        pages::displays_page::{DisplaysPage, DisplaysPageInput},
        preferences_dialog::{PreferencesDialog, PreferencesDialogMsg},
        process_monitor::{ProcessMonitorWindow, ProcessMonitorWindowMsg},
        profiles::{
            ProfileSelector, ProfileSelectorMsg,
            profile_rule_window::{ProfileRuleWindowMsg, profile_rule_row::ProfileRuleRowMsg},
        },
        utils::ext::RelmLaunchable as _,
    },
    config::WindowSize,
    service_setup::{
        ServiceSetupDialog, ServiceSetupDialogParams,
        systemd::{self, connect_unit_proxy},
    },
};
use adw::prelude::*;
use anyhow::{Context, anyhow};
use gtk::glib::{self, ControlFlow, clone};
use i18n_embed_fl::fl;
use lact_client::{ConnectionStatusMsg, DaemonClient};
use lact_schema::{
    DeviceApiInfo, DeviceFlag, DeviceListEntry, DeviceStats, DeviceType, PowerStates, SystemInfo,
    args::GuiArgs,
    config::{GpuConfig, Profile},
    request::{ConfirmCommand, ProfileBase, SetClocksCommand},
};
use msg::AppMsg;
use page_navigation::{PageNavigation, PageNavigationInit, PageNavigationMsg};
use pages::{
    PageId, PageUpdate,
    crash_page::CrashPage,
    info_page::InformationPage,
    oc_page::{OcPage, OcPageMsg},
    software_page::{SoftwarePage, SoftwarePageMsg},
    thermals_page::{ThermalsPage, ThermalsPageMsg},
};
use relm4::{
    AsyncComponentSender, ComponentController, MessageBroker, RelmObjectExt, RelmWidgetExt,
    actions::{AccelsPlus, ActionGroupName, RelmAction, RelmActionGroup},
    binding::{Binding as _, BoolBinding},
    component::AsyncController,
    loading_widgets::LoadingWidgets,
    new_action_group, new_stateless_action,
    prelude::{AsyncComponent, AsyncComponentParts},
    tokio::{self, time::sleep},
    view,
};
use relm4_components::{
    open_dialog::{OpenDialog, OpenDialogMsg, OpenDialogResponse, OpenDialogSettings},
    save_dialog::{SaveDialog, SaveDialogMsg, SaveDialogResponse, SaveDialogSettings},
};
use std::{
    cell::Cell, fs, os::unix::net::UnixStream, path::PathBuf, rc::Rc, sync::Arc, time::Duration,
};
use tracing::{debug, error, info, trace, warn};
use utils::ext::RelmDefaultLauchable;
use utils::styles;

pub(crate) static APP_BROKER: MessageBroker<AppMsg> = MessageBroker::new();

const PROCESS_POLL_INTERVAL_MS: u64 = 1500;
const NVIDIA_RECOMMENDED_MIN_VERSION: u32 = 560;
const DEFAULT_WINDOW_WIDTH: i32 = 1100;

fn format_clock_range(min: Option<u64>, max: Option<u64>) -> String {
    let min = min.map_or_else(|| "—".to_owned(), |value| format!("{value} MHz"));
    let max = max.map_or_else(|| "—".to_owned(), |value| format!("{value} MHz"));
    format!("Mín. {min}  ·  Máx. {max}")
}

fn preset_name(level: amdgpu_sysfs::gpu_handle::PerformanceLevel) -> &'static str {
    use amdgpu_sysfs::gpu_handle::PerformanceLevel;
    match level {
        PerformanceLevel::Auto => "auto",
        PerformanceLevel::Low => "low",
        PerformanceLevel::High => "high",
        PerformanceLevel::Manual => "manual",
        _ => "auto",
    }
}

fn parse_preset(value: &str) -> Option<amdgpu_sysfs::gpu_handle::PerformanceLevel> {
    use amdgpu_sysfs::gpu_handle::PerformanceLevel;
    match value {
        "auto" => Some(PerformanceLevel::Auto),
        "low" => Some(PerformanceLevel::Low),
        "high" => Some(PerformanceLevel::High),
        "manual" => Some(PerformanceLevel::Manual),
        _ => None,
    }
}

fn error_toast(overlay: &adw::ToastOverlay, title: String) {
    overlay.add_toast(adw::Toast::builder().title(title).build());
}

const DEFAULT_WINDOW_HEIGHT: i32 = 750;
const CONFIRM_RESPONSE_APPLY: &str = "confirm";
const CONFIRM_RESPONSE_REVERT: &str = "revert";

macro_rules! setup_actions {
    ($(($grp:ident, $action:ty, $callback:expr),)*) => {
        $(
            $grp.add_action(RelmAction::<$action>::new_stateless(move |_| $callback));
        )*
    };
}

pub struct AppModel {
    daemon_client: DaemonClient,
    process_monitor_window: relm4::Controller<ProcessMonitorWindow>,
    overdrive_dialog: relm4::Controller<OverdriveDialog>,
    preferences_dialog: relm4::Controller<PreferencesDialog>,
    about_dialog: relm4::Controller<AboutDialog>,
    info_dialog: relm4::Controller<InfoDialog>,

    ui_sensitive: BoolBinding,
    is_reconnecting: BoolBinding,

    info_page: relm4::Controller<InformationPage>,
    oc_page: relm4::Controller<OcPage>,
    thermals_page: relm4::Controller<ThermalsPage>,
    software_page: relm4::Controller<SoftwarePage>,
    displays_page: relm4::Controller<DisplaysPage>,
    crash_page: relm4::Controller<CrashPage>,
    page_navigation: relm4::Controller<PageNavigation>,
    dashboard: Dashboard,
    tuning_modes: gtk::Stack,
    performance_buttons: Vec<gtk::ToggleButton>,
    gamemode_switches: Vec<(amdgpu_sysfs::gpu_handle::PerformanceLevel, gtk::Switch)>,
    gamemode_preset: Option<amdgpu_sysfs::gpu_handle::PerformanceLevel>,
    gamemode_active: bool,
    last_performance_level: Option<amdgpu_sysfs::gpu_handle::PerformanceLevel>,
    pending_performance_preset: Option<amdgpu_sysfs::gpu_handle::PerformanceLevel>,
    tuning_settings_changed: bool,
    tuning_mode_detail: gtk::Label,
    tuning_values: Vec<gtk::Label>,
    tuning_fan_curve: gtk::Label,
    daemon_embedded: bool,
    flatpak_install_supported: bool,
    daemon_installing: bool,
    daemon_install_button: gtk::Button,
    daemon_install_status: gtk::Label,
    performance_level_override: Option<amdgpu_sysfs::gpu_handle::PerformanceLevel>,
    performance_power_states: PowerStates,
    service_setup_dialog: Option<AsyncController<ServiceSetupDialog>>,

    profile_selector: relm4::Controller<ProfileSelector>,
    stats_task_handle: Option<glib::JoinHandle<()>>,

    settings_changed: BoolBinding,

    system_info: SystemInfo,
    device_flags: Vec<DeviceFlag>,
    device_driver: String,

    application: gtk::Application,

    dump_vbios_action: gtk::gio::SimpleAction,
}

#[derive(Debug)]
pub enum CommandOutput {
    ProfileImport(PathBuf),
    Error(anyhow::Error),
}

#[relm4::component(pub, async)]
impl AsyncComponent for AppModel {
    type Init = GuiArgs;

    type Input = AppMsg;
    type Output = ();
    type CommandOutput = Option<CommandOutput>;

    view! {
        #[root]
        adw::ApplicationWindow::builder()
            .default_height(CONFIG.read().window_size.map_or(DEFAULT_WINDOW_HEIGHT, |size| size.height))
            .default_width(CONFIG.read().window_size.map_or(DEFAULT_WINDOW_WIDTH, |size| size.width))
            .icon_name(APP_ID)
            .title("Adrenalina")
            .width_request(820)
            .height_request(550)
            .build() {
                #[name = "toast_overlay"]
                adw::ToastOverlay {
                    #[wrap(Some)]
                    #[name = "root_box"]
                    set_child = &gtk::Box {
                    set_orientation: gtk::Orientation::Vertical,

                    #[name = "navbar"]
                    adw::ToolbarView {
                        set_vexpand: true,
                        add_top_bar = &adw::HeaderBar {
                            set_show_title: false,
                            pack_start = &gtk::Box {
                                set_spacing: 9,
                                gtk::Image {
                                    set_icon_name: Some(APP_ID),
                                    set_pixel_size: 30,
                                    set_tooltip_text: Some("Adrenalina"),
                                    add_css_class: "app-mark-image",
                                },
                                gtk::Label {
                                    set_label: "ADRENALINA",
                                    add_css_class: "ember-brand",
                                },
                            },
                            pack_end = &gtk::MenuButton {
                                set_tooltip_text: Some(&fl!(I18N, "menu")),
                                add_css_class: "ember-header-button",
                                #[wrap(Some)]
                                set_child: app_menu_button_icon = &gtk::Image {
                                    set_paintable: Some(&gtk::gdk::Texture::from_bytes(
                                        &gtk::glib::Bytes::from_static(include_bytes!("../assets/module-icons/app-menu.png"))
                                    ).expect("generated app menu icon should be loadable")),
                                    set_pixel_size: 22,
                                },
                                #[wrap(Some)]
                                set_popover: header_menu_popover = &gtk::Popover {
                                    add_css_class: "ember-app-popover",
                                    #[wrap(Some)]
                                    set_child = &gtk::Box {
                                        set_orientation: gtk::Orientation::Vertical,
                                        add_css_class: "ember-app-menu",
                                        gtk::Label {
                                            set_label: "ADRENALINA",
                                            set_halign: gtk::Align::Start,
                                            add_css_class: "ember-app-menu-title",
                                        },
                                        gtk::Separator {},
                                        gtk::Button {
                                            set_action_name: Some("app.show-process-monitor"),
                                            add_css_class: "ember-app-menu-item",
                                            #[wrap(Some)]
                                            set_child = &gtk::Box {
                                                set_orientation: gtk::Orientation::Horizontal,
                                                set_spacing: 11,
                                                gtk::Label { set_label: &fl!(I18N, "show-process-monitor"), set_hexpand: true, set_xalign: 0.0 },
                                                gtk::Label { set_label: "Ctrl+P", add_css_class: "ember-app-menu-shortcut" },
                                            },
                                        },
                                        gtk::Label {
                                            set_label: &fl!(I18N, "app-menu-diagnostics"),
                                            set_halign: gtk::Align::Start,
                                            add_css_class: "ember-app-menu-section-title",
                                        },
                                        gtk::Button {
                                            set_action_name: Some("app.generate-debug-snapshot"),
                                            add_css_class: "ember-app-menu-item",
                                            #[wrap(Some)]
                                            set_child = &gtk::Box {
                                                set_orientation: gtk::Orientation::Horizontal,
                                                set_spacing: 11,
                                                gtk::Label { set_label: &fl!(I18N, "generate-debug-snapshot"), set_hexpand: true, set_xalign: 0.0 },
                                            },
                                        },
                                        gtk::Button {
                                            set_action_name: Some("app.view-logs-diagnostics"),
                                            add_css_class: "ember-app-menu-item",
                                            #[wrap(Some)]
                                            set_child = &gtk::Box {
                                                set_orientation: gtk::Orientation::Horizontal,
                                                set_spacing: 11,
                                                gtk::Label { set_label: &fl!(I18N, "view-logs-diagnostics"), set_hexpand: true, set_xalign: 0.0 },
                                            },
                                        },
                                        gtk::Button {
                                            set_action_name: Some("app.dump-vbios"),
                                            add_css_class: "ember-app-menu-item",
                                            #[wrap(Some)]
                                            set_child = &gtk::Box {
                                                set_orientation: gtk::Orientation::Horizontal,
                                                set_spacing: 11,
                                                gtk::Label { set_label: &fl!(I18N, "dump-vbios"), set_hexpand: true, set_xalign: 0.0 },
                                            },
                                        },
                                        gtk::Separator {},
                                        gtk::Label {
                                            set_label: &fl!(I18N, "app-menu-application"),
                                            set_halign: gtk::Align::Start,
                                            add_css_class: "ember-app-menu-section-title",
                                        },
                                        gtk::Button {
                                            set_action_name: Some("app.service-setup"),
                                            add_css_class: "ember-app-menu-item",
                                            #[wrap(Some)]
                                            set_child = &gtk::Box {
                                                set_orientation: gtk::Orientation::Horizontal,
                                                set_spacing: 11,
                                                gtk::Label { set_label: &fl!(I18N, "service-setup-title"), set_hexpand: true, set_xalign: 0.0 },
                                            },
                                        },
                                        gtk::Button {
                                            set_action_name: Some("app.preferences"),
                                            add_css_class: "ember-app-menu-item",
                                            #[wrap(Some)]
                                            set_child = &gtk::Box {
                                                set_orientation: gtk::Orientation::Horizontal,
                                                set_spacing: 11,
                                                gtk::Label { set_label: &fl!(I18N, "preferences"), set_hexpand: true, set_xalign: 0.0 },
                                                gtk::Label { set_label: "Ctrl+,", add_css_class: "ember-app-menu-shortcut" },
                                            },
                                        },
                                        gtk::Button {
                                            set_action_name: Some("app.about"),
                                            add_css_class: "ember-app-menu-item",
                                            #[wrap(Some)]
                                            set_child = &gtk::Box {
                                                set_orientation: gtk::Orientation::Horizontal,
                                                set_spacing: 11,
                                                gtk::Label { set_label: &fl!(I18N, "about"), set_hexpand: true, set_xalign: 0.0 },
                                            },
                                        },
                                    },
                                },
                            },
                        },
                        #[name = "topbar"]
                        add_top_bar = &gtk::Box {
                            set_orientation: gtk::Orientation::Vertical,
                            add_css_class: "ember-topbar",
                            model.page_navigation.widget(),
                        },
                        #[name = "action_bar"]
                        add_top_bar = &gtk::Box {
                            add_css_class: "ember-action-bar",
                            set_spacing: 10,
                            gtk::Box {
                                set_hexpand: true,
                            },
                            gtk::Button {
                                set_icon_name: "view-refresh-symbolic",
                                set_tooltip_text: Some("Restaurar padrão"),
                                add_css_class: "ember-action-reset",
                                #[watch]
                                set_sensitive: !model.daemon_embedded,
                                connect_clicked => AppMsg::ResetConfig,
                            },
                            gtk::Button {
                                set_icon_name: "user-trash-symbolic",
                                set_tooltip_text: Some("Descartar alterações"),
                                add_css_class: "ember-action-discard",
                                add_binding: (&model.settings_changed, "visible"),
                                connect_clicked => AppMsg::RevertChanges,
                            },
                            gtk::Button {
                                set_label: "Aplicar mudanças",
                                add_css_class: "ember-action-apply",
                                add_binding: (&model.settings_changed, "visible"),
                                connect_clicked => AppMsg::ApplyChanges,
                            },
                        },
                                add_top_bar = &adw::Banner {
                                    #[watch]
                                    set_revealed: model.system_info.amdgpu_overdrive_enabled == Some(false) && model.device_driver == "amdgpu",
                                    set_title: &fl!(I18N, "amd-oc-disabled"),
                                    set_use_markup: true,
                                    set_button_label: Some(&fl!(I18N, "enable-amd-oc")),

                                    connect_button_clicked => AppMsg::ShowOverdriveDialog,
                                },

                                add_top_bar = &adw::Banner {
                                    set_title: &fl!(I18N, "reconnecting-to-daemon"),
                                    add_binding: (&model.is_reconnecting, "revealed"),
                                },

                                add_top_bar = &adw::Banner {
                                    #[watch]
                                    set_revealed: model.daemon_embedded,
                                    set_title: &fl!(I18N, "embedded-daemon-limited-mode"),
                                    set_button_label: Some(&fl!(I18N, "configure-lact-service")),
                                    connect_button_clicked => AppMsg::ShowServiceSetupDialog,
                                },

                        #[wrap(Some)]
                        #[name = "root_stack"]
                        set_content = &model.page_navigation.widgets().stack.clone() -> gtk::Stack {
                                    add_named[Some(PageId::Crash.as_str())] = model.crash_page.widget(),

                                    connect_visible_child_name_notify => move |stack| {
                                        if let Some(name) = stack.visible_child_name()
                                            && name.as_str() != PageId::Crash.as_str()
                                        {
                                            CONFIG.write().edit(|config| config.selected_tab = name.to_string());
                                        }
                                    },
                        },
                    },
                    },
                },
            },
    }

    fn init_loading_widgets(root: Self::Root) -> Option<LoadingWidgets> {
        let loader_picture = loader::new();

        view! {
            #[local]
            root {
                #[name = "loading_box"]
                gtk::Box {
                    set_orientation: gtk::Orientation::Vertical,
                    set_valign: gtk::Align::Center,
                    set_halign: gtk::Align::Center,

                    #[local_ref]
                    loader_picture -> gtk::Picture {
                    }
                }
            }
        }

        Some(LoadingWidgets::new(root, loading_box))
    }

    async fn init(
        args: Self::Init,
        root: Self::Root,
        sender: AsyncComponentSender<Self>,
    ) -> AsyncComponentParts<Self> {
        // 1. apply UI styles,
        // 2. connect to daemon,
        // 3. fetch system/device info,
        // 4. resolve selected GPU,
        // 5. build child components,
        // 6. load profiles and initial GPU data.

        let application = root
            .application()
            .expect("Failed to get application from root window");

        relm4::set_global_css_with_priority(styles::COMBINED_CSS, styles::APPLICATION_CSS_PRIORITY);

        if let Err(err) = styles::apply_theme(CONFIG.read().theme) {
            error!("could not apply theme: {err:#}");
        }
        adw::StyleManager::default().set_color_scheme(adw::ColorScheme::ForceDark);
        let provider = gtk::CssProvider::new();
        #[allow(deprecated)]
        provider.load_from_data(styles::EMBER_CSS);
        gtk::style_context_add_provider_for_display(
            &gtk::gdk::Display::default().expect("No display"),
            &provider,
            styles::APPLICATION_CSS_PRIORITY + 1,
        );

        let (daemon_client, daemon_config_shown) = match args.tcp_address {
            Some(remote_addr) => {
                info!("establishing connection to {remote_addr}");
                match DaemonClient::connect_tcp(&remote_addr).await {
                    Ok(conn) => (conn, true),
                    Err(err) => {
                        sender.input(AppMsg::Error(
                            anyhow!("TCP connection failed, falling back to local: {err:#}").into(),
                        ));
                        create_connection(&root, &sender).await
                    }
                }
            }
            None => create_connection(&root, &sender).await,
        };

        let mut conn_status_rx = daemon_client.status_receiver();
        relm4::spawn_local(clone!(
            #[strong]
            sender,
            async move {
                loop {
                    if let Ok(msg) = conn_status_rx.recv().await {
                        sender.input(AppMsg::ConnectionStatus(msg));
                    }
                }
            }
        ));

        let settings_changed = BoolBinding::new(false);

        let system_info = daemon_client
            .get_system_info()
            .await
            .expect("Could not fetch system info");

        let devices = daemon_client
            .list_devices()
            .await
            .expect("Could not list devices");
        let initial_gpu_id = AppModel::init_gpu_selection(&devices);

        if !system_info.version.is_current() && !daemon_config_shown {
            sender.input(AppMsg::ShowServiceSetupDialog);
        }

        let daemon_embedded = daemon_client.embedded;
        let dashboard = Dashboard::new();
        dashboard.set_embedded_mode(daemon_embedded);
        dashboard.set_version(&system_info.version.version);
        let info_page = InformationPage::detach_default();
        let hardware_content = gtk::Box::new(gtk::Orientation::Vertical, 12);
        hardware_content.set_margin_all(12);
        hardware_content.append(&system_hardware::widget());
        hardware_content.append(&system_hardware::diagnostics_widget(
            &system_info.version.version,
            system_info.version.is_current(),
            daemon_client.embedded,
        ));
        hardware_content.append(info_page.widget());
        let hardware_scroll = gtk::ScrolledWindow::new();
        hardware_scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        hardware_scroll.set_child(Some(&hardware_content));
        hardware_scroll.set_vexpand(true);

        let oc_page =
            OcPage::launch(settings_changed.clone()).forward(sender.input_sender(), |msg| msg);
        let thermals_page = ThermalsPage::detach_default();
        oc_page.widget().set_sensitive(!daemon_embedded);
        thermals_page.widget().set_sensitive(!daemon_embedded);
        let tuning_content = gtk::Box::new(gtk::Orientation::Vertical, 3);
        tuning_content.set_margin_all(4);
        tuning_content.set_hexpand(true);
        tuning_content.set_halign(gtk::Align::Fill);
        tuning_content.add_css_class("ember-tuning");
        let daemon_notice = gtk::Box::new(gtk::Orientation::Vertical, 7);
        daemon_notice.add_css_class("daemon-limited-notice");
        daemon_notice.set_visible(daemon_embedded);
        let daemon_notice_title = gtk::Label::new(Some(&fl!(I18N, "embedded-daemon-limited-mode")));
        daemon_notice_title.set_halign(gtk::Align::Start);
        daemon_notice_title.add_css_class("daemon-limited-title");
        daemon_notice.append(&daemon_notice_title);
        let daemon_notice_text = gtk::Label::new(Some(&fl!(I18N, "daemon-install-command-help")));
        daemon_notice_text.set_halign(gtk::Align::Start);
        daemon_notice_text.set_wrap(true);
        daemon_notice.append(&daemon_notice_text);
        let flatpak_install_supported = std::env::var_os("FLATPAK_ID").is_some();
        if flatpak_install_supported {
            daemon_notice_text.set_text(&fl!(I18N, "daemon-flatpak-install-help"));
        }
        let install_daemon_button = gtk::Button::with_label(&fl!(I18N, "daemon-flatpak-install"));
        install_daemon_button.set_halign(gtk::Align::Start);
        install_daemon_button.add_css_class("suggested-action");
        install_daemon_button.set_visible(flatpak_install_supported);
        install_daemon_button.set_sensitive(false);
        let daemon_install_status = gtk::Label::new(None);
        daemon_install_status.set_halign(gtk::Align::Start);
        daemon_install_status.set_wrap(true);
        if flatpak_install_supported && daemon_embedded {
            let input = sender.input_sender().clone();
            std::thread::spawn(move || {
                let result = std::process::Command::new("/app/bin/install-lactd.sh")
                    .arg("--check")
                    .output()
                    .map_err(|error| error.to_string())
                    .and_then(|output| {
                        if output.status.success() {
                            Ok(())
                        } else {
                            Err(String::from_utf8_lossy(&output.stderr).trim().to_owned())
                        }
                    });
                let _ = input.send(AppMsg::DaemonInstallerChecked(result));
            });
        }
        let install_daemon_sender = sender.input_sender().clone();
        install_daemon_button.connect_clicked(move |_| {
            let _ = install_daemon_sender.send(AppMsg::InstallDaemonViaFlatpak);
        });
        daemon_notice.append(&install_daemon_button);
        daemon_notice.append(&daemon_install_status);
        let daemon_command_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let daemon_command = gtk::Label::new(Some("sudo systemctl enable --now lactd"));
        daemon_command.set_selectable(true);
        daemon_command.set_hexpand(true);
        daemon_command.set_halign(gtk::Align::Start);
        daemon_command.add_css_class("daemon-install-command");
        daemon_command_row.append(&daemon_command);
        let copy_daemon_command = gtk::Button::with_label(&fl!(I18N, "copy-command"));
        copy_daemon_command.connect_clicked(|_| {
            if let Some(display) = gtk::gdk::Display::default() {
                display
                    .clipboard()
                    .set_text("sudo systemctl enable --now lactd");
            }
        });
        daemon_command_row.append(&copy_daemon_command);
        daemon_command_row.set_visible(!flatpak_install_supported);
        daemon_notice.append(&daemon_command_row);
        tuning_content.append(&daemon_notice);
        let tuning_title = gtk::Label::new(Some("PERFORMANCE"));
        tuning_title.add_css_class("ember-section-title");
        tuning_title.set_halign(gtk::Align::Start);
        tuning_content.append(&tuning_title);
        let mode_selector = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        mode_selector.add_css_class("ember-mode-selector");
        mode_selector.set_sensitive(!daemon_embedded);
        let mode_stack = gtk::Stack::new();
        mode_stack.set_vhomogeneous(false);
        let mut performance_buttons: Vec<gtk::ToggleButton> = Vec::new();
        let mut gamemode_switches = Vec::new();
        let saved_gamemode_preset = CONFIG
            .read()
            .gamemode_preset
            .as_deref()
            .and_then(parse_preset)
            .filter(|level| *level != amdgpu_sysfs::gpu_handle::PerformanceLevel::Auto);
        if CONFIG
            .read()
            .gamemode_preset
            .as_deref()
            .and_then(parse_preset)
            == Some(amdgpu_sysfs::gpu_handle::PerformanceLevel::Auto)
        {
            CONFIG.write().edit(|config| config.gamemode_preset = None);
        }
        for (label, level) in [
            ("Padrão", amdgpu_sysfs::gpu_handle::PerformanceLevel::Auto),
            (
                "Silencioso",
                amdgpu_sysfs::gpu_handle::PerformanceLevel::Low,
            ),
            (
                "Desempenho",
                amdgpu_sysfs::gpu_handle::PerformanceLevel::High,
            ),
            (
                "Personalizado",
                amdgpu_sysfs::gpu_handle::PerformanceLevel::Manual,
            ),
        ] {
            let preset_card = gtk::Box::new(gtk::Orientation::Vertical, 2);
            preset_card.set_hexpand(true);
            let button = gtk::ToggleButton::with_label(label);
            button.add_css_class("ember-mode-tab");
            button.set_hexpand(true);
            if let Some(first) = performance_buttons.first() {
                button.set_group(Some(first));
            }
            if performance_buttons.is_empty() {
                button.set_active(true);
            }
            let stack = mode_stack.clone();
            button.connect_clicked(move |button| {
                button.set_active(true);
                stack.set_visible_child_name(
                    if level == amdgpu_sysfs::gpu_handle::PerformanceLevel::Manual {
                        "custom"
                    } else {
                        "summary"
                    },
                );
                APP_BROKER.send(AppMsg::SelectPreset(level));
            });
            preset_card.append(&button);
            if level != amdgpu_sysfs::gpu_handle::PerformanceLevel::Auto {
                let game_mode_row = gtk::Box::new(gtk::Orientation::Horizontal, 4);
                game_mode_row.set_halign(gtk::Align::Fill);
                game_mode_row.set_hexpand(true);
                let game_mode_label = gtk::Label::new(Some("Com GameMode"));
                game_mode_label.set_halign(gtk::Align::Start);
                game_mode_label.set_hexpand(true);
                game_mode_label.add_css_class("ember-muted");
                let game_mode_switch = gtk::Switch::new();
                game_mode_switch.add_css_class("ember-gamemode-switch");
                game_mode_switch.set_valign(gtk::Align::Center);
                game_mode_switch.set_sensitive(true);
                game_mode_switch.set_can_focus(true);
                game_mode_switch.set_size_request(48, 28);
                game_mode_switch
                    .set_tooltip_text(Some("Ativar este preset durante jogos com GameMode"));
                game_mode_switch.set_active(saved_gamemode_preset == Some(level));
                game_mode_switch.connect_active_notify(move |switch| {
                    APP_BROKER.send(AppMsg::ToggleGamemodePreset {
                        level,
                        enabled: switch.is_active(),
                    });
                });
                let label_click = gtk::GestureClick::new();
                let switch_from_label = game_mode_switch.clone();
                label_click.connect_released(move |_, _, _, _| {
                    switch_from_label.set_active(!switch_from_label.is_active());
                });
                game_mode_label.add_controller(label_click);
                game_mode_row.append(&game_mode_label);
                game_mode_row.append(&game_mode_switch);
                preset_card.append(&game_mode_row);
                gamemode_switches.push((level, game_mode_switch));
            }
            mode_selector.append(&preset_card);
            performance_buttons.push(button);
        }
        tuning_content.append(&mode_selector);
        let tuning_mode_detail = gtk::Label::new(Some(
            "Padrão · o driver ajusta clocks e potência conforme a carga.",
        ));
        tuning_mode_detail.set_halign(gtk::Align::Start);
        tuning_mode_detail.add_css_class("ember-muted");
        tuning_content.append(&tuning_mode_detail);
        let tuning_stats = gtk::FlowBox::new();
        tuning_stats.set_selection_mode(gtk::SelectionMode::None);
        tuning_stats.set_column_spacing(4);
        tuning_stats.set_row_spacing(4);
        tuning_stats.set_min_children_per_line(2);
        tuning_stats.set_max_children_per_line(2);
        tuning_stats.set_homogeneous(true);
        let mut tuning_values = Vec::new();
        for name in ["CLOCK GPU · MÍN / MÁX", "CLOCK VRAM · MÍN / MÁX"] {
            let card = gtk::Box::new(gtk::Orientation::Vertical, 4);
            card.add_css_class("ember-tuning-stat");
            let caption = gtk::Label::new(Some(name));
            caption.set_halign(gtk::Align::Start);
            caption.add_css_class("ember-muted");
            card.append(&caption);
            let value = gtk::Label::new(Some("—"));
            value.set_halign(gtk::Align::Start);
            value.add_css_class("ember-tuning-value");
            card.append(&value);
            tuning_stats.insert(&card, -1);
            tuning_values.push(value);
        }
        tuning_content.append(&tuning_stats);
        let summary = gtk::Box::new(gtk::Orientation::Vertical, 6);
        summary.add_css_class("ember-tuning-summary");
        let fan_curve_card = gtk::Box::new(gtk::Orientation::Vertical, 3);
        fan_curve_card.add_css_class("ember-tuning-stat");
        let fan_curve_title = gtk::Label::new(Some("CURVA DA VENTOINHA"));
        fan_curve_title.set_halign(gtk::Align::Start);
        fan_curve_title.add_css_class("ember-muted");
        fan_curve_card.append(&fan_curve_title);
        let tuning_fan_curve = gtk::Label::new(Some(
            "Automática pelo firmware; curva não disponibilizada pelo driver.",
        ));
        tuning_fan_curve.set_halign(gtk::Align::Start);
        tuning_fan_curve.set_wrap(true);
        tuning_fan_curve.add_css_class("ember-tuning-value");
        fan_curve_card.append(&tuning_fan_curve);
        summary.append(&fan_curve_card);
        mode_stack.add_named(&summary, Some("summary"));
        let custom = gtk::Box::new(gtk::Orientation::Vertical, 3);
        custom.set_hexpand(true);
        custom.set_halign(gtk::Align::Fill);
        custom.set_sensitive(!daemon_embedded);
        custom.append(oc_page.widget());
        let fan_section = gtk::Expander::new(Some("VENTOINHA E TEMPERATURA"));
        fan_section.set_expanded(true);
        fan_section.add_css_class("ember-tuning-section");
        fan_section.set_child(Some(thermals_page.widget()));
        oc_page.model().append_fan_controls(&fan_section);
        mode_stack.add_named(&custom, Some("custom"));
        tuning_content.append(&mode_stack);
        tuning_content.set_valign(gtk::Align::Start);
        let tuning_scroll = gtk::ScrolledWindow::new();
        tuning_scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        tuning_scroll.set_hexpand(true);
        tuning_scroll.set_child(Some(&tuning_content));
        tuning_scroll.set_vexpand(true);

        let software_page = SoftwarePage::detach((system_info.clone(), daemon_client.embedded));

        let displays_page = DisplaysPage::detach_default();

        let profile_selector =
            ProfileSelector::launch_default().forward(sender.input_sender(), |msg| msg);
        let gaming_content = gtk::Box::new(gtk::Orientation::Vertical, 12);
        gaming_content.set_margin_all(14);
        gaming_content.add_css_class("ember-gaming");
        gaming_content.append(&game_library::view());

        let ui_sensitive = BoolBinding::new(false);
        let page_navigation = PageNavigation::detach(PageNavigationInit {
            pages: vec![
                (PageId::Home, "Home".to_string(), dashboard.widget()),
                (
                    PageId::Gaming,
                    "Gaming".to_string(),
                    gaming_content.upcast(),
                ),
                (
                    PageId::Capture,
                    fl!(I18N, "nav-capture"),
                    capture::view(&root),
                ),
                (PageId::Oc, "Tuning".to_string(), tuning_scroll.upcast()),
                (
                    PageId::Metrics,
                    "Metrics".to_string(),
                    fps_source::metrics_page(),
                ),
                (
                    PageId::Info,
                    "Hardware".to_string(),
                    hardware_scroll.upcast(),
                ),
                (
                    PageId::Software,
                    fl!(I18N, "software-page"),
                    software_page.widget().clone().upcast(),
                ),
                (
                    PageId::Displays,
                    fl!(I18N, "displays-page"),
                    displays_page.widget().clone().upcast(),
                ),
            ],
            parent: root.clone(),
            sensitive: ui_sensitive.clone(),
        });

        let crash_page = CrashPage::launch_default().forward(sender.input_sender(), |msg| msg);

        let overdrive_dialog =
            OverdriveDialog::detach((system_info.clone(), root.clone().upcast()));

        let preferences_dialog = PreferencesDialog::detach((system_info.clone(), root.clone()));

        let about_dialog = AboutDialog::detach(root.clone());

        let info_dialog =
            InfoDialog::launch(root.clone()).forward(sender.input_sender(), |msg| msg);

        let process_monitor_window = ProcessMonitorWindow::detach_default();

        // create action group and actions for app menu
        // action group and actions are declared at the bottom of the file
        let mut actions = RelmActionGroup::<AppActionGroup>::new();
        setup_actions! {
            (actions, ProcessMonitorAction, APP_BROKER.send(AppMsg::ShowProcessMonitor)),
            (actions, GenerateDebugSnapshotAction, APP_BROKER.send(AppMsg::DebugSnapshot)),
            (actions, DiagnosticsAction, APP_BROKER.send(AppMsg::ShowDiagnostics)),
            (actions, PreferencesAction, APP_BROKER.send(AppMsg::ShowPreferencesDialog)),
            (actions, ServiceSetupAction, APP_BROKER.send(AppMsg::ShowServiceSetupDialog)),
            (actions, AboutAction, APP_BROKER.send(AppMsg::ShowAboutDialog)),
            (actions, QuitAction, APP_BROKER.send(AppMsg::Quit)),
        }
        // this action is enabled/disabled conditionally in [Self::update_gpu_data_full]
        // when the device flags are set, only if the device contains the DumpableVBios flag
        let dump_vbios_action = {
            let action = RelmAction::<DumpVBiosAction>::new_stateless(move |_| {
                APP_BROKER.send(AppMsg::DumpVBios);
            });
            let gio_action = action.gio_action().clone();
            actions.add_action(action);
            gio_action.set_enabled(false);
            gio_action
        };
        application.set_accelerators_for_action::<PreferencesAction>(&["<Control>comma"]);
        application.set_accelerators_for_action::<ProcessMonitorAction>(&["<Control>p"]);
        application.set_accelerators_for_action::<QuitAction>(&["<Control>q"]);
        root.insert_action_group(AppActionGroup::NAME, Some(&actions.into_action_group()));

        let mut model = AppModel {
            daemon_client,
            process_monitor_window,
            overdrive_dialog,
            preferences_dialog,
            about_dialog,
            info_dialog,
            info_page,
            oc_page,
            thermals_page,
            software_page,
            crash_page,
            displays_page,
            page_navigation,
            dashboard,
            tuning_modes: mode_stack,
            performance_buttons,
            gamemode_switches,
            gamemode_preset: saved_gamemode_preset,
            gamemode_active: false,
            last_performance_level: Some(amdgpu_sysfs::gpu_handle::PerformanceLevel::Auto),
            pending_performance_preset: None,
            tuning_settings_changed: false,
            tuning_mode_detail,
            tuning_values,
            tuning_fan_curve,
            daemon_embedded,
            flatpak_install_supported,
            daemon_installing: false,
            daemon_install_button: install_daemon_button,
            daemon_install_status,
            performance_level_override: None,
            performance_power_states: PowerStates::default(),
            profile_selector,
            service_setup_dialog: None,
            ui_sensitive,
            is_reconnecting: BoolBinding::new(false),
            stats_task_handle: None,
            settings_changed: settings_changed.clone(),
            system_info,
            device_flags: vec![],
            device_driver: String::new(),
            dump_vbios_action,
            application,
        };

        if let Err(err) = model.reload_profiles(None).await {
            sender.input(AppMsg::Error(Arc::new(err)));
        }

        if let Some(gpu_id) = initial_gpu_id
            && let Err(err) = model.update_gpu_data_full(gpu_id, sender.clone()).await
        {
            sender.input(AppMsg::Error(Arc::new(err)));
        }

        let widgets = view_output!();

        // Keep the tuning actions on the same slim row as the secondary tabs.
        widgets.action_bar.unparent();
        widgets.action_bar.set_hexpand(true);
        model
            .page_navigation
            .model()
            .append_secondary_widget(&widgets.action_bar.clone().upcast());

        let saved_tab = CONFIG.read().selected_tab.clone();
        let initial_tab = match saved_tab.as_str() {
            "home_page" | "gaming_page" | "capture_page" | "oc_page" | "info_page"
            | "software_page" | "displays_page" => saved_tab.as_str(),
            "thermals_page" => PageId::Oc.as_str(),
            _ => PageId::Home.as_str(),
        };
        widgets.root_stack.set_visible_child_name(initial_tab);

        let action_bar = widgets.action_bar.clone();
        let root_stack = widgets.root_stack.clone();
        action_bar
            .set_visible(root_stack.visible_child_name().as_deref() == Some(PageId::Oc.as_str()));
        widgets
            .root_stack
            .connect_visible_child_name_notify(move |stack| {
                action_bar.set_visible(
                    stack.visible_child_name().as_deref() == Some(PageId::Oc.as_str()),
                );
            });

        root.connect_close_request(|root| {
            let width = root.width();
            let height = root.height();

            if width > 0 && height > 0 {
                CONFIG.write().edit(|config| {
                    config.window_size = Some(WindowSize { width, height });
                });
            }

            root.application().unwrap().quit();

            glib::Propagation::Proceed
        });

        let task_sender = sender.clone();
        sender.command(move |_, shutdown| {
            shutdown
                .register(async move {
                    loop {
                        sleep(Duration::from_millis(PROCESS_POLL_INTERVAL_MS)).await;
                        task_sender.input(AppMsg::FetchProcessList);
                    }
                })
                .drop_on_shutdown()
        });

        AsyncComponentParts { model, widgets }
    }

    async fn update_with_view(
        &mut self,
        widgets: &mut Self::Widgets,
        msg: Self::Input,
        sender: AsyncComponentSender<Self>,
        root: &Self::Root,
    ) {
        if matches!(
            &msg,
            AppMsg::ShowProcessMonitor
                | AppMsg::DebugSnapshot
                | AppMsg::ShowDiagnostics
                | AppMsg::DumpVBios
                | AppMsg::ShowServiceSetupDialog
                | AppMsg::ShowPreferencesDialog
                | AppMsg::ShowAboutDialog
        ) {
            widgets.header_menu_popover.popdown();
        }
        trace!("processing state update");
        if let Err(err) = self.handle_msg(msg, sender.clone(), root, widgets).await {
            self.info_dialog
                .emit(InfoDialogMsg::Show(Box::new(InfoDialogData {
                    id: InfoDialogId::Error,
                    heading: fl!(I18N, "error-heading"),
                    stacktrace: Some(format!("{err:?}")),
                    body: format!("{err:#}"),
                    ..Default::default()
                })));

            root.present();
        }
        self.update_view(widgets, sender);
    }

    async fn update_cmd(
        &mut self,
        msg: Self::CommandOutput,
        sender: AsyncComponentSender<Self>,
        _root: &Self::Root,
    ) {
        if let Some(msg) = msg
            && let Err(err) = self.handle_cmd_output(msg, &sender).await
        {
            sender.input(AppMsg::Error(Arc::new(err)));
        }
    }
}

impl AppModel {
    fn set_performance_mode(&self, level: Option<amdgpu_sysfs::gpu_handle::PerformanceLevel>) {
        use amdgpu_sysfs::gpu_handle::PerformanceLevel;

        let (index, detail, page) = match level {
            Some(PerformanceLevel::Auto) => (
                0,
                "Padrão · o driver ajusta clocks e potência conforme a carga.",
                "summary",
            ),
            Some(PerformanceLevel::Low) => (
                1,
                "Silencioso · prioriza menor consumo e ruído, quando suportado pela GPU.",
                "summary",
            ),
            Some(
                PerformanceLevel::High
                | PerformanceLevel::ProfilePeak
                | PerformanceLevel::PerfDeterminism,
            ) => (
                2,
                "Desempenho · solicita clocks mais altos para cargas exigentes.",
                "summary",
            ),
            Some(PerformanceLevel::Manual) => (
                3,
                "Personalizado · ajuste clocks, energia e ventoinha nos controles abaixo.",
                "custom",
            ),
            Some(_) | None => return,
        };
        if let Some(button) = self.performance_buttons.get(index) {
            button.set_active(true);
        }
        self.tuning_mode_detail.set_label(detail);
        self.tuning_modes.set_visible_child_name(page);
        self.update_performance_clock_ranges(level);
    }

    fn update_performance_clock_ranges(
        &self,
        level: Option<amdgpu_sysfs::gpu_handle::PerformanceLevel>,
    ) {
        use amdgpu_sysfs::gpu_handle::PerformanceLevel;

        let states = &self.performance_power_states;
        let gpu_min = states.min_gpu_clock();
        let gpu_max = states.max_gpu_clock();
        let vram_min = states.min_vram_clock();
        let vram_max = states.max_vram_clock();
        let (gpu_min, gpu_max, vram_min, vram_max) = match level {
            Some(PerformanceLevel::Low) => (gpu_min, gpu_min, vram_min, vram_min),
            Some(PerformanceLevel::High | PerformanceLevel::ProfilePeak) => {
                (gpu_max, gpu_max, vram_max, vram_max)
            }
            _ => (gpu_min, gpu_max, vram_min, vram_max),
        };
        self.tuning_values[0].set_label(&format_clock_range(gpu_min, gpu_max));
        self.tuning_values[1].set_label(&format_clock_range(vram_min, vram_max));
    }

    async fn handle_msg(
        &mut self,
        msg: AppMsg,
        sender: AsyncComponentSender<Self>,
        root: &adw::ApplicationWindow,
        widgets: &AppModelWidgets,
    ) -> Result<(), Arc<anyhow::Error>> {
        match msg {
            AppMsg::Error(err) => return Err(err),

            AppMsg::SettingsChanged => {
                self.tuning_settings_changed = true;
                self.settings_changed.set_value(true);
            }
            AppMsg::ReloadProfiles { state_sender } => {
                self.reload_profiles(state_sender).await?;
                sender.input(AppMsg::ReloadData { full: false });
            }
            AppMsg::ProfilesPolled(profiles) => {
                let gamemode_active = profiles
                    .watcher_state
                    .as_ref()
                    .is_some_and(|state| !state.gamemode_games.is_empty());
                if gamemode_active != self.gamemode_active {
                    self.gamemode_active = gamemode_active;
                    let level = if gamemode_active {
                        self.gamemode_preset
                    } else {
                        self.last_performance_level
                    };
                    if let Some(level) = level
                        && let Ok(gpu_id) = Self::get_selected_gpu_id()
                    {
                        match self
                            .daemon_client
                            .apply_performance_level(&gpu_id, level)
                            .await
                        {
                            Ok(()) => {
                                self.set_performance_mode(Some(level));
                                self.dashboard.set_active_preset(Some(level));
                                self.performance_level_override = Some(level);
                            }
                            Err(err) => error_toast(
                                &widgets.toast_overlay,
                                format!("Não foi possível ativar o preset GameMode: {err}"),
                            ),
                        }
                    }
                }
                let profiles_changed = self
                    .profile_selector
                    .model()
                    .profiles_info_changed(profiles.as_ref());
                self.profile_selector
                    .emit(ProfileSelectorMsg::Profiles(profiles));

                if profiles_changed {
                    sender.input(AppMsg::ReloadData { full: false });
                }
            }
            AppMsg::ReloadData { full } => {
                self.settings_changed.set_value(false);
                self.tuning_settings_changed = false;
                self.pending_performance_preset = None;

                let gpu_id = Self::get_selected_gpu_id()?;
                if full {
                    self.update_gpu_data_full(gpu_id, sender).await?;
                } else {
                    self.update_gpu_data(gpu_id, sender).await?;
                }
            }
            AppMsg::ReloadApiInfo => {
                let gpu_id = Self::get_selected_gpu_id()?;
                let api_info = match self.daemon_client.get_device_api_info(&gpu_id).await {
                    Ok(api_info) => api_info,
                    Err(err) => {
                        error!("could not fetch API info: {err:#}");
                        DeviceApiInfo::default()
                    }
                };
                let from_service = api_info
                    .vulkan_instances
                    .iter()
                    .find(|info| !info.device_name.is_empty() && !info.api_version.is_empty());
                let fallback = if from_service.is_none() {
                    system_hardware::vulkan_summary(gpu_id).await
                } else {
                    None
                };
                self.dashboard
                    .set_vulkan_info(from_service.or(fallback.as_ref()));
                self.software_page
                    .emit(SoftwarePageMsg::DeviceApiInfo(Some(api_info)));
            }
            AppMsg::ShowPreferencesDialog => {
                self.preferences_dialog.emit(PreferencesDialogMsg::Show);
            }
            AppMsg::ExperimentalFeaturesChanged => {
                sender.input(AppMsg::ReloadData { full: false });
            }
            AppMsg::ShowAboutDialog => {
                self.about_dialog.emit(AboutDialogMsg::Show);
            }
            AppMsg::ShowOverdriveDialog => {
                self.overdrive_dialog.emit(OverdriveDialogMsg::Show);
            }
            AppMsg::ShowServiceSetupDialog => match systemd::connect_unit_proxy().await {
                Ok((manager_proxy, unit_proxy)) => {
                    let params = ServiceSetupDialogParams {
                        parent: root.clone().upcast(),
                        initial_client: Ok((self.daemon_client.clone(), self.system_info.clone())),
                        manager_proxy,
                        unit_proxy,
                    };
                    let controller = ServiceSetupDialog::builder()
                        .launch(params)
                        .forward(sender.input_sender(), |_| AppMsg::ServiceSetupDialogClosed);
                    self.service_setup_dialog = Some(controller);
                }
                Err(err) => {
                    warn!("Guided daemon setup is unavailable in this session: {err:#}");
                    error_toast(
                        &widgets.toast_overlay,
                        format!("{} ({err})", fl!(I18N, "daemon-setup-unavailable")),
                    );
                }
            },
            AppMsg::DaemonInstallerChecked(result) => {
                self.daemon_install_button.set_sensitive(result.is_ok());
                if let Err(error) = result {
                    self.daemon_install_status.set_text(&format!(
                        "{} {error}",
                        fl!(I18N, "daemon-flatpak-install-unsupported")
                    ));
                }
            }
            AppMsg::InstallDaemonViaFlatpak => {
                if !self.flatpak_install_supported {
                    error_toast(
                        &widgets.toast_overlay,
                        fl!(I18N, "daemon-flatpak-install-unavailable"),
                    );
                    return Ok(());
                }
                if self.daemon_installing {
                    return Ok(());
                }

                self.daemon_installing = true;
                self.daemon_install_button.set_sensitive(false);
                self.daemon_install_button
                    .set_label(&fl!(I18N, "daemon-flatpak-installing"));
                let input_sender = sender.input_sender().clone();
                std::thread::spawn(move || {
                    let result = match std::process::Command::new("/app/bin/install-lactd.sh")
                        .output()
                    {
                        Ok(output) if output.status.success() => {
                            Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
                        }
                        Ok(output) => {
                            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
                            let stdout = String::from_utf8_lossy(&output.stdout).trim().to_owned();
                            Err(if stderr.is_empty() { stdout } else { stderr })
                        }
                        Err(err) => Err(err.to_string()),
                    };
                    let _ = input_sender.send(AppMsg::DaemonInstallerFinished(result));
                });
            }
            AppMsg::DaemonInstallerFinished(result) => {
                self.daemon_installing = false;
                self.daemon_install_button.set_sensitive(true);
                self.daemon_install_button
                    .set_label(&fl!(I18N, "daemon-flatpak-install"));
                match result {
                    Ok(details) => {
                        info!("LACT daemon installed from the Flatpak: {details}");
                        error_toast(
                            &widgets.toast_overlay,
                            fl!(I18N, "daemon-flatpak-install-success"),
                        );
                    }
                    Err(err) => {
                        warn!("Could not install the Flatpak-hosted LACT daemon: {err}");
                        error_toast(
                            &widgets.toast_overlay,
                            format!("{}: {err}", fl!(I18N, "daemon-flatpak-install-failed")),
                        );
                    }
                }
            }
            AppMsg::ServiceSetupDialogClosed => {
                self.service_setup_dialog = None;
            }
            AppMsg::SelectProfile {
                profile,
                auto_switch,
            } => {
                self.daemon_client.set_profile(profile, auto_switch).await?;
                sender.input(AppMsg::ReloadProfiles { state_sender: None });
            }
            AppMsg::CreateProfile(name, base) => {
                self.daemon_client
                    .create_profile(name.clone(), base)
                    .await?;

                let auto_switch = self.profile_selector.model().auto_switch_profiles();
                self.daemon_client
                    .set_profile(Some(name), auto_switch)
                    .await?;

                sender.input(AppMsg::ReloadProfiles { state_sender: None });
            }
            AppMsg::RenameProfile(old_name, new_name) => {
                if old_name != new_name {
                    let original_profile = self
                        .daemon_client
                        .get_profile(Some(old_name.clone()))
                        .await
                        .context("Could not get profile by old name")?
                        .context("Original profile not found")?;
                    self.daemon_client
                        .create_profile(new_name, ProfileBase::Provided(original_profile))
                        .await
                        .context("Could not create new profile")?;
                    self.daemon_client
                        .delete_profile(old_name)
                        .await
                        .context("Could not delete old name")?;

                    sender.input(AppMsg::ReloadProfiles { state_sender: None });
                }
            }
            AppMsg::DeleteProfile(profile) => {
                self.daemon_client.delete_profile(profile).await?;
                sender.input(AppMsg::ReloadProfiles { state_sender: None });
            }
            AppMsg::MoveProfile(name, new_position) => {
                self.daemon_client.move_profile(name, new_position).await?;
                sender.input(AppMsg::ReloadProfiles { state_sender: None });
            }
            AppMsg::ImportProfile => {
                let json_filter = gtk::FileFilter::new();
                json_filter.add_mime_type("application/json");

                let settings = OpenDialogSettings {
                    filters: vec![json_filter],
                    ..Default::default()
                };
                let file_picker = OpenDialog::launch(settings);
                file_picker.emit(OpenDialogMsg::Open);
                let stream = file_picker.into_stream();

                sender.oneshot_command(async move {
                    if let Some(OpenDialogResponse::Accept(path)) = stream.recv_one().await {
                        Some(CommandOutput::ProfileImport(path))
                    } else {
                        None
                    }
                });
            }
            AppMsg::ExportProfile(name) => {
                if let Some(profile) = self.daemon_client.get_profile(name.clone()).await? {
                    let settings = SaveDialogSettings {
                        create_folders: true,
                        is_modal: true,
                        ..Default::default()
                    };
                    let diag = SaveDialog::launch(settings);
                    diag.emit(SaveDialogMsg::SaveAs(format!(
                        "LACT-profile-{}.json",
                        name.as_deref().unwrap_or("default")
                    )));

                    let stream = diag.into_stream();

                    sender.oneshot_command(async move {
                        if let Some(SaveDialogResponse::Accept(path)) = stream.recv_one().await {
                            let contents = serde_json::to_string(&profile)
                                .expect("Could not serialize profile");

                            if let Err(err) =
                                fs::write(path, contents).context("Could not export profile")
                            {
                                return Some(CommandOutput::Error(err));
                            }
                        }
                        None
                    });
                }
            }
            AppMsg::Stats(stats) => {
                fps_source::update_telemetry(&stats);
                self.dashboard.update(&stats);
                if !self.gamemode_active {
                    self.last_performance_level = stats.performance_level;
                }
                if let Some(selected) = self.performance_level_override {
                    if stats.performance_level == Some(selected) {
                        self.performance_level_override = None;
                        self.set_performance_mode(
                            self.pending_performance_preset.or(stats.performance_level),
                        );
                    } else {
                        self.set_performance_mode(
                            self.pending_performance_preset.or(Some(selected)),
                        );
                    }
                } else {
                    self.set_performance_mode(
                        self.pending_performance_preset.or(stats.performance_level),
                    );
                }
                self.dashboard
                    .set_active_preset(self.performance_level_override.or(stats.performance_level));
                let fan_status = [
                    stats.fan.percent().map(|value| format!("{value}%")),
                    stats.fan.speed_current.map(|value| format!("{value} RPM")),
                ]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" · ");
                let fan_curve = stats
                    .fan
                    .curve
                    .as_ref()
                    .map(|curve| {
                        curve
                            .iter()
                            .map(|(temperature, speed)| {
                                format!("{temperature} °C → {:.0}%", speed * 100.0)
                            })
                            .collect::<Vec<_>>()
                            .join("   ·   ")
                    })
                    .or_else(|| {
                        stats
                            .fan
                            .static_speed
                            .map(|speed| format!("Velocidade fixa · {:.0}%", speed * 100.0))
                    })
                    .unwrap_or_else(|| "Curva automática interna do driver (não exposta).".into());
                self.tuning_fan_curve.set_label(&if fan_status.is_empty() {
                    fan_curve
                } else {
                    format!("Ventoinha: {fan_status}\n{fan_curve}")
                });
                let update = PageUpdate::Stats(stats.clone());
                self.oc_page.emit(OcPageMsg::Update {
                    update: update.clone(),
                    initial: false,
                });
                self.thermals_page.emit(ThermalsPageMsg::Update {
                    update: update.clone(),
                    initial: false,
                });
            }
            AppMsg::SelectPreset(level) => {
                if self.daemon_embedded {
                    error_toast(
                        &widgets.toast_overlay,
                        fl!(I18N, "embedded-control-unavailable"),
                    );
                    return Ok(());
                }
                self.pending_performance_preset = Some(level);
                self.settings_changed.set_value(true);
                self.set_performance_mode(Some(level));
            }
            AppMsg::ToggleGamemodePreset { level, enabled } => {
                if self.daemon_embedded {
                    error_toast(
                        &widgets.toast_overlay,
                        fl!(I18N, "embedded-control-unavailable"),
                    );
                    return Ok(());
                }
                if level == amdgpu_sysfs::gpu_handle::PerformanceLevel::Auto {
                    return Ok(());
                }
                if enabled {
                    self.gamemode_preset = Some(level);
                    for (switch_level, switch) in &self.gamemode_switches {
                        switch.set_active(*switch_level == level);
                    }
                } else if self.gamemode_preset == Some(level) {
                    self.gamemode_preset = None;
                }
                CONFIG.write().edit(|config| {
                    config.gamemode_preset = self
                        .gamemode_preset
                        .map(|preset| preset_name(preset).to_owned());
                });
                if self.gamemode_active && enabled {
                    match Self::get_selected_gpu_id().and_then(|gpu_id| Ok((gpu_id, level))) {
                        Ok((gpu_id, level)) => match self
                            .daemon_client
                            .apply_performance_level(&gpu_id, level)
                            .await
                        {
                            Ok(()) => {
                                self.set_performance_mode(Some(level));
                                self.performance_level_override = Some(level);
                            }
                            Err(err) => error_toast(
                                &widgets.toast_overlay,
                                format!("Não foi possível ativar o preset: {err}"),
                            ),
                        },
                        Err(err) => error_toast(&widgets.toast_overlay, err.to_string()),
                    }
                }
            }
            AppMsg::ApplyChanges => {
                if self.daemon_embedded
                    && (self.pending_performance_preset.is_some() || self.tuning_settings_changed)
                {
                    error_toast(
                        &widgets.toast_overlay,
                        fl!(I18N, "embedded-control-unavailable"),
                    );
                    return Ok(());
                }
                if let Some(level) = self.pending_performance_preset.take() {
                    if self.tuning_settings_changed {
                        // If custom tuning controls were also edited, include the selected
                        // preset in the same protected configuration transaction.
                        self.oc_page
                            .emit(OcPageMsg::SetPerformanceLevelApplied(level));
                        self.pending_performance_preset = None;
                        self.apply_settings(Self::get_selected_gpu_id()?, root, &sender)
                            .await
                            .inspect_err(|_| {
                                sender.input(AppMsg::ReloadData { full: false });
                            })?;
                    } else {
                        let gpu_id = Self::get_selected_gpu_id()?;
                        let delay = match self
                            .daemon_client
                            // SetPerformanceLevel is supported by the host LACT
                            // daemon installed from Flathub. ApplyPerformanceLevel
                            // exists only in newer custom daemon builds and returns
                            // a generic protocol error with the installed service.
                            .set_performance_level(&gpu_id, level)
                            .await
                        {
                            Ok(delay) => delay,
                            Err(err) => {
                                self.pending_performance_preset = Some(level);
                                error_toast(
                                    &widgets.toast_overlay,
                                    format!("Falha ao aplicar preset: {err:#}"),
                                );
                                return Ok(());
                            }
                        };
                        self.last_performance_level = Some(level);
                        self.performance_level_override = Some(level);
                        self.oc_page
                            .emit(OcPageMsg::SetPerformanceLevelApplied(level));
                        self.set_performance_mode(Some(level));
                        self.dashboard.set_active_preset(Some(level));
                        self.settings_changed.set_value(false);
                        self.tuning_settings_changed = false;
                        let window = self
                            .application
                            .active_window()
                            .filter(|window| window.is_visible())
                            .unwrap_or_else(|| root.clone().upcast());
                        self.ask_settings_confirmation(delay, &window, &sender);
                    }
                } else {
                    self.apply_settings(Self::get_selected_gpu_id()?, root, &sender)
                        .await
                        .inspect_err(|_| {
                            sender.input(AppMsg::ReloadData { full: false });
                        })?;
                }
            }
            AppMsg::RevertChanges => {
                self.performance_level_override = None;
                self.pending_performance_preset = None;
                self.tuning_settings_changed = false;
                self.settings_changed.set_value(false);
                sender.input(AppMsg::ReloadData { full: false });
            }
            AppMsg::ResetClocks => {
                if self.daemon_embedded {
                    error_toast(
                        &widgets.toast_overlay,
                        fl!(I18N, "embedded-control-unavailable"),
                    );
                    return Ok(());
                }
                let gpu_id = Self::get_selected_gpu_id()?;
                self.daemon_client
                    .set_clocks_value(&gpu_id, SetClocksCommand::reset())
                    .await?;
                self.daemon_client
                    .confirm_pending_config(ConfirmCommand::Confirm)
                    .await?;
                sender.input(AppMsg::ReloadData { full: false });
            }
            AppMsg::ResetPmfw => {
                if self.daemon_embedded {
                    error_toast(
                        &widgets.toast_overlay,
                        fl!(I18N, "embedded-control-unavailable"),
                    );
                    return Ok(());
                }
                let gpu_id = Self::get_selected_gpu_id()?;
                self.daemon_client.reset_pmfw(&gpu_id).await?;
                self.daemon_client
                    .confirm_pending_config(ConfirmCommand::Confirm)
                    .await?;
                sender.input(AppMsg::ReloadData { full: false });
            }
            AppMsg::ShowProcessMonitor => {
                self.process_monitor_window
                    .emit(ProcessMonitorWindowMsg::Show);
            }
            AppMsg::DumpVBios => {
                self.dump_vbios(Self::get_selected_gpu_id()?, root, sender.clone())
                    .await?;
            }
            AppMsg::DebugSnapshot => {
                self.generate_debug_snapshot(root, widgets)
                    .await
                    .context("Could not generate snapshot")?;
            }
            AppMsg::ShowDiagnostics => {
                diagnostics::show_dialog(root.upcast_ref(), self.system_info.clone());
            }
            AppMsg::EnableOverdrive => {
                if self.daemon_embedded {
                    error_toast(
                        &widgets.toast_overlay,
                        fl!(I18N, "embedded-control-unavailable"),
                    );
                    return Ok(());
                }
                self.overdrive_dialog.emit(OverdriveDialogMsg::Loading);
                let result = self.daemon_client.enable_overdrive().await;
                self.overdrive_dialog.emit(OverdriveDialogMsg::Loaded);
                result?;
            }
            AppMsg::DisableOverdrive => {
                if self.daemon_embedded {
                    error_toast(
                        &widgets.toast_overlay,
                        fl!(I18N, "embedded-control-unavailable"),
                    );
                    return Ok(());
                }
                self.overdrive_dialog.emit(OverdriveDialogMsg::Loading);
                let result = self.daemon_client.disable_overdrive().await;
                self.overdrive_dialog.emit(OverdriveDialogMsg::Loaded);
                result?;
            }
            AppMsg::EnablePstateConfig => {
                if self.daemon_embedded {
                    error_toast(
                        &widgets.toast_overlay,
                        fl!(I18N, "embedded-control-unavailable"),
                    );
                    return Ok(());
                }
                root.present();
                self.info_dialog
                    .emit(InfoDialogMsg::Show(Box::new(InfoDialogData {
                        id: InfoDialogId::EnablePstateConfigConfirmation,
                        heading: fl!(I18N, "enable-pstate-config"),
                        body: fl!(I18N, "pstates-manual-needed"),
                        confirmation: Some(InfoDialogConfirmation {
                            confirm_label: fl!(I18N, "confirm"),
                            cancel_label: fl!(I18N, "cancel"),
                            appearance: adw::ResponseAppearance::Suggested,
                            confirm_msg: AppMsg::EnablePstateConfigConfirmed,
                        }),
                        ..Default::default()
                    })));
            }
            AppMsg::EnablePstateConfigConfirmed => {
                if self.daemon_embedded {
                    error_toast(
                        &widgets.toast_overlay,
                        fl!(I18N, "embedded-control-unavailable"),
                    );
                    return Ok(());
                }
                self.oc_page.emit(OcPageMsg::EnablePstateConfig);
            }
            AppMsg::ResetConfig => {
                self.info_dialog
                    .emit(InfoDialogMsg::Show(Box::new(InfoDialogData {
                        id: InfoDialogId::ResetConfigConfirmation,
                        heading: fl!(I18N, "reset-config"),
                        body: fl!(I18N, "reset-config-description"),
                        confirmation: Some(InfoDialogConfirmation {
                            confirm_label: fl!(I18N, "reset-button"),
                            cancel_label: fl!(I18N, "cancel"),
                            appearance: adw::ResponseAppearance::Destructive,
                            confirm_msg: AppMsg::ResetConfigConfirmed,
                        }),
                        ..Default::default()
                    })));
            }
            AppMsg::ResetConfigConfirmed => {
                if self.daemon_embedded {
                    error_toast(
                        &widgets.toast_overlay,
                        fl!(I18N, "embedded-control-unavailable"),
                    );
                    return Ok(());
                }
                self.daemon_client.reset_config().await?;
                sender.input(AppMsg::ReloadData { full: true });
            }
            AppMsg::FetchProcessList => {
                if self.process_monitor_window.widget().is_visible()
                    && let Ok(gpu_id) = Self::get_selected_gpu_id()
                {
                    match self.daemon_client.get_process_list(&gpu_id).await {
                        Ok(process_list) => {
                            self.process_monitor_window
                                .emit(ProcessMonitorWindowMsg::Data(process_list));
                        }
                        Err(err) => {
                            warn!("could not fetch process list: {err:#}");
                        }
                    }
                }
            }
            AppMsg::ConnectionStatus(status) => match status {
                ConnectionStatusMsg::Disconnected => {
                    self.dashboard.set_connected(false);
                    self.ui_sensitive.set(false);
                    self.is_reconnecting.set(true);
                }
                ConnectionStatusMsg::Reconnected => {
                    self.dashboard.set_connected(true);
                    self.ui_sensitive.set(true);
                    self.is_reconnecting.set(false);
                }
            },
            AppMsg::EvaluateProfile(rule, sender) => {
                match self.daemon_client.evaluate_profile_rule(rule).await {
                    Ok(matches) => {
                        sender.emit(ProfileRuleWindowMsg::EvaluationResult(matches));
                    }
                    Err(err) => {
                        warn!("{err:#}");
                    }
                }
            }
            AppMsg::SetProfileRule { name, rule, hooks } => {
                self.daemon_client
                    .set_profile_rule(name, rule, hooks)
                    .await?;
                self.reload_profiles(None).await?;
            }
            AppMsg::Crash(message) => {
                self.page_navigation.emit(PageNavigationMsg::CloseWindows);
                // we cannot be sure that the application is fully functional after a crash
                // even though the main loop is restored via crash handler, we want user to restart
                // this is why navigation controls are disabled
                widgets.topbar.set_sensitive(false);
                self.settings_changed.set_value(false);

                self.ui_sensitive.set_value(true);
                widgets
                    .root_stack
                    .set_visible_child_name(PageId::Crash.as_str());
                self.crash_page.emit(message);

                if let Some(handle) = self.stats_task_handle.take() {
                    handle.abort();
                }
            }
            AppMsg::Quit => {
                root.close();
            }
        }
        Ok(())
    }

    async fn handle_cmd_output(
        &mut self,
        msg: CommandOutput,
        sender: &AsyncComponentSender<AppModel>,
    ) -> anyhow::Result<()> {
        match msg {
            CommandOutput::ProfileImport(path) => {
                let file_name = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("Imported profile");

                let contents = fs::read_to_string(&path).context("Could not read selected file")?;
                let profile = serde_json::from_str::<Profile>(&contents)
                    .context("Could not parse profile")?;
                let profile_name = file_name
                    .trim_start_matches("LACT-profile-")
                    .trim_end_matches(".json");

                self.daemon_client
                    .create_profile(profile_name.to_owned(), ProfileBase::Provided(profile))
                    .await
                    .context("Could not import profile")?;

                sender.input(AppMsg::ReloadProfiles { state_sender: None });
            }
            CommandOutput::Error(error) => return Err(error),
        }

        Ok(())
    }

    fn init_gpu_selection(devices: &[DeviceListEntry]) -> Option<String> {
        let configured_gpu_id = CONFIG.read().selected_gpu.clone();

        let selected_gpu_id = configured_gpu_id
            .filter(|gpu_id| devices.iter().any(|device| device.id == *gpu_id))
            .or_else(|| {
                devices
                    .iter()
                    .find(|device| device.device_type == DeviceType::Dedicated)
                    .map(|device| device.id.clone())
            })
            .or_else(|| devices.first().map(|device| device.id.clone()))?;

        debug!("selecting gpu id {selected_gpu_id}");
        Self::set_selected_gpu_id(selected_gpu_id.clone());
        Some(selected_gpu_id)
    }

    fn set_selected_gpu_id(gpu_id: String) {
        if !Self::get_selected_gpu_id().is_ok_and(|current_id| current_id == gpu_id) {
            CONFIG.write().edit(|config| {
                config.selected_gpu = Some(gpu_id);
            });
        }
    }

    fn get_selected_gpu_id() -> anyhow::Result<String> {
        CONFIG
            .read()
            .selected_gpu
            .clone()
            .context("No GPU selected")
    }

    async fn reload_profiles(
        &mut self,
        state_sender: Option<relm4::Sender<ProfileRuleRowMsg>>,
    ) -> anyhow::Result<()> {
        let mut profiles = self
            .daemon_client
            .list_profiles(state_sender.is_some())
            .await?;

        if let Some(sender) = state_sender
            && let Some(state) = profiles.watcher_state.take()
        {
            let _ = sender.send(ProfileRuleRowMsg::WatcherState(state));
        }

        self.profile_selector
            .emit(ProfileSelectorMsg::Profiles(Arc::new(profiles)));

        Ok(())
    }

    async fn update_gpu_data_full(
        &mut self,
        gpu_id: String,
        sender: AsyncComponentSender<AppModel>,
    ) -> anyhow::Result<()> {
        self.ui_sensitive.set_value(false);
        self.software_page
            .emit(SoftwarePageMsg::DeviceApiInfo(None));

        let daemon_client = self.daemon_client.clone();
        let info_buf = daemon_client
            .get_device_info(&gpu_id, Some(false))
            .await
            .context("Could not fetch info")?;
        let info = Arc::new(info_buf);

        // Plain `nvidia` means that the nvidia driver is loaded, but it does not contain a version fetched from NVML
        if info.driver == "nvidia" {
            sender.input(AppMsg::Error(Arc::new(anyhow!("Nvidia driver detected, but the management library could not be loaded. Check lact service status for more information."))));
        } else if let Some(nvidia_version) = info.driver.strip_prefix("nvidia ")
            && let Some(major_version) = nvidia_version
                .split('.')
                .next()
                .and_then(|version| version.parse::<u32>().ok())
            && major_version < NVIDIA_RECOMMENDED_MIN_VERSION
        {
            sender.input(AppMsg::Error(Arc::new(anyhow!("Old Nvidia driver version detected ({major_version}), some features might be missing. Driver version {NVIDIA_RECOMMENDED_MIN_VERSION} or newer is recommended."))));
        }

        self.device_flags = info.flags.clone();
        self.dump_vbios_action
            .set_enabled(self.device_flags.contains(&DeviceFlag::DumpableVBios));
        self.device_driver = info.driver.clone();
        let gpu_name = info
            .drm_info
            .as_ref()
            .and_then(|drm| drm.device_name.as_deref())
            .or_else(|| {
                info.pci_info
                    .as_ref()
                    .and_then(|pci| pci.device_pci_info.model.as_deref())
            })
            .unwrap_or("GPU detectada");
        let gpu_family = info
            .drm_info
            .as_ref()
            .and_then(|drm| drm.family_name.as_deref())
            .or_else(|| {
                info.drm_info
                    .as_ref()
                    .and_then(|drm| drm.asic_name.as_deref())
            });
        let vulkan_info = info
            .api_info
            .vulkan_instances
            .iter()
            .find(|vulkan| !vulkan.device_name.is_empty());
        self.dashboard.set_device(
            gpu_name,
            gpu_family,
            &info.driver,
            vulkan_info,
            self.system_info.distro.as_deref(),
            &self.system_info.kernel_version,
        );

        let update = PageUpdate::Info(info.clone());
        self.info_page.emit(update.clone());
        self.oc_page.emit(OcPageMsg::Update {
            update: update.clone(),
            initial: true,
        });

        sender.input(AppMsg::ReloadApiInfo);

        self.thermals_page.emit(ThermalsPageMsg::Update {
            update: update.clone(),
            initial: true,
        });

        let displays_info = self
            .daemon_client
            .get_displays_info(&gpu_id)
            .await
            .inspect_err(|err| {
                warn!("could not fetch displays info: {err:#}");
            })
            .unwrap_or_default();
        self.displays_page
            .emit(DisplaysPageInput::DisplaysUpdated(displays_info));

        self.update_gpu_data(gpu_id.clone(), sender).await?;

        self.ui_sensitive.set_value(true);

        Ok(())
    }

    async fn update_gpu_data(
        &mut self,
        gpu_id: String,
        sender: AsyncComponentSender<AppModel>,
    ) -> anyhow::Result<Arc<DeviceStats>> {
        if let Some(stats_task) = self.stats_task_handle.take() {
            stats_task.abort();
        }

        debug!("updating info for gpu {gpu_id}");

        let gpu_config = self
            .daemon_client
            .get_gpu_config(&gpu_id)
            .await
            .ok()
            .flatten();

        let info = self
            .daemon_client
            .get_device_info(&gpu_id, Some(false))
            .await
            .context("Could not fetch info")?;
        let info = Arc::new(info);

        self.oc_page.emit(OcPageMsg::Update {
            update: PageUpdate::Info(info),
            initial: true,
        });

        let stats = self
            .daemon_client
            .get_device_stats(&gpu_id)
            .await
            .context("Could not fetch stats")?;
        let stats = Arc::new(stats);

        let update = PageUpdate::Stats(stats.clone());
        self.info_page.emit(update.clone());
        self.thermals_page.emit(ThermalsPageMsg::Update {
            update: update.clone(),
            initial: true,
        });
        self.oc_page.emit(OcPageMsg::Update {
            update,
            initial: true,
        });

        let maybe_clocks_table = match self.daemon_client.get_device_clocks_info(&gpu_id).await {
            Ok(info) => info.table,
            Err(err) => {
                debug!("could not fetch clocks info: {err:?}");
                None
            }
        };
        self.oc_page.emit(OcPageMsg::ClocksTable {
            table: maybe_clocks_table,
            vf_curve_is_configured: gpu_config
                .as_ref()
                .is_some_and(|config| !config.clocks_configuration.nvidia_gpu_vf_curve.is_empty()),
        });

        let maybe_modes_table = match self
            .daemon_client
            .get_device_power_profile_modes(&gpu_id)
            .await
        {
            Ok(buf) => Some(buf),
            Err(err) => {
                debug!("Could not get profile modes table: {err:?}");
                None
            }
        };
        self.oc_page
            .emit(OcPageMsg::ProfileModesTable(maybe_modes_table));

        match self.daemon_client.get_power_states(&gpu_id).await {
            Ok(power_states) => {
                debug!("PowerStates init value: {power_states:?}");
                self.oc_page.emit(OcPageMsg::PowerStates {
                    pstates: power_states.clone(),
                    configured: gpu_config.is_some_and(|config| !config.power_states.is_empty()),
                });
                self.performance_power_states = power_states;
                let level = self
                    .performance_level_override
                    .or(self.oc_page.model().get_performance_level());
                self.update_performance_clock_ranges(level);
            }
            Err(err) => warn!("could not get power states: {err:?}"),
        }

        self.stats_task_handle = Some(start_stats_update_loop(
            gpu_id.to_owned(),
            self.daemon_client.clone(),
            sender,
        ));

        Ok(stats)
    }

    async fn apply_settings(
        &self,
        gpu_id: String,
        root: &adw::ApplicationWindow,
        sender: &AsyncComponentSender<Self>,
    ) -> anyhow::Result<()> {
        debug!("applying settings on gpu {gpu_id}");

        let mut gpu_config = self
            .daemon_client
            .get_gpu_config(&gpu_id)
            .await
            .context("Could not get gpu config")?
            .unwrap_or_else(GpuConfig::default);

        let cap = self.oc_page.model().get_power_cap();
        if let Some(cap) = cap {
            gpu_config.power_cap = Some(cap);
        }

        let performance_level = self.oc_page.model().get_performance_level();
        if let Some(level) = performance_level {
            gpu_config.performance_level = Some(level);
            gpu_config.power_profile_mode_index = self.oc_page.model().get_power_profile_mode();

            gpu_config.custom_power_profile_mode_hueristics = self
                .oc_page
                .model()
                .get_power_profile_mode_custom_heuristics();
        }

        if let Some(mode) = self.oc_page.model().get_active_power_mizer_mode() {
            gpu_config.power_mizer_mode = Some(mode);
        }

        self.thermals_page.model().apply_config(&mut gpu_config);

        self.oc_page
            .model()
            .apply_clocks_config(&mut gpu_config.clocks_configuration);

        if self.device_driver == "nvidia" && !CONFIG.read().experimental_nvidia_pstate_offsets {
            let clocks = &mut gpu_config.clocks_configuration;
            clocks.gpu_clock_offsets.retain(|pstate, _| *pstate == 0);
            clocks.mem_clock_offsets.retain(|pstate, _| *pstate == 0);
        }

        let enabled_power_states = self.oc_page.model().get_enabled_power_states();
        gpu_config.power_states = enabled_power_states;

        // Avoids applying the setting if it's the default but doesn't wipe it if it's unchanged in the UI
        gpu_config.uma_carveout = self
            .oc_page
            .model()
            .get_uma_carveout()
            .map(|value| value as usize)
            .or(gpu_config.uma_carveout);

        let delay = self
            .daemon_client
            .set_gpu_config(&gpu_id, gpu_config)
            .await
            .context("Could not apply settings")?;
        self.ask_settings_confirmation(
            delay,
            &self
                .application
                .active_window()
                .filter(|window| window.is_visible())
                .unwrap_or_else(|| root.clone().upcast()),
            sender,
        );

        sender.input(AppMsg::ReloadData { full: false });

        Ok(())
    }

    fn ask_settings_confirmation(
        &self,
        mut delay: u64,
        window: &gtk::Window,
        sender: &AsyncComponentSender<AppModel>,
    ) {
        let dialog = adw::AlertDialog::builder()
            .heading(fl!(I18N, "confirm-settings"))
            .body(fl!(I18N, "settings-confirmation", seconds_left = delay))
            .default_response(CONFIRM_RESPONSE_REVERT)
            .close_response(CONFIRM_RESPONSE_REVERT)
            .build();

        dialog.add_responses(&[
            (CONFIRM_RESPONSE_REVERT, &fl!(I18N, "revert-button")),
            (CONFIRM_RESPONSE_APPLY, &fl!(I18N, "confirm")),
        ]);
        dialog.set_response_appearance(CONFIRM_RESPONSE_APPLY, adw::ResponseAppearance::Suggested);

        let completed = Rc::new(Cell::new(false));
        let timed_out = Rc::new(Cell::new(false));

        if delay > 0 {
            glib::source::timeout_add_local(
                Duration::from_secs(1),
                clone!(
                    #[strong]
                    dialog,
                    #[strong]
                    completed,
                    #[strong]
                    timed_out,
                    move || {
                        if completed.get() {
                            return ControlFlow::Break;
                        }

                        delay -= 1;
                        dialog.set_body(&fl!(I18N, "settings-confirmation", seconds_left = delay));

                        if delay == 0 {
                            completed.set(true);
                            timed_out.set(true);
                            dialog.force_close();
                            ControlFlow::Break
                        } else {
                            ControlFlow::Continue
                        }
                    }
                ),
            );
        }

        relm4::spawn_local(clone!(
            #[strong]
            sender,
            #[strong(rename_to = daemon_client)]
            self.daemon_client,
            #[strong]
            window,
            async move {
                let response = dialog.choose_future(Some(&window)).await;
                completed.set(true);

                if !timed_out.get() {
                    let command = match response.as_str() {
                        CONFIRM_RESPONSE_APPLY => ConfirmCommand::Confirm,
                        _ => ConfirmCommand::Revert,
                    };

                    if let Err(err) = daemon_client.confirm_pending_config(command).await {
                        sender.input(AppMsg::Error(Arc::new(err)));
                    }
                }

                sender.input(AppMsg::ReloadData { full: false });
            }
        ));
    }

    async fn dump_vbios(
        &self,
        gpu_id: String,
        root: &adw::ApplicationWindow,
        sender: AsyncComponentSender<Self>,
    ) -> anyhow::Result<()> {
        let vbios_data = self.daemon_client.dump_vbios(&gpu_id).await?;

        relm4::spawn_local(clone!(
            #[strong]
            root,
            async move {
                let result = match gtk::FileDialog::builder()
                    .title("Save VBIOS file")
                    .accept_label("Save")
                    .initial_name(format!(
                        "{}_vbios_dump.rom",
                        gpu_id
                            .split_once('-')
                            .map(|(id, _)| id.replace(':', "_"))
                            .unwrap_or_default()
                    ))
                    .modal(true)
                    .build()
                    .save_future(Some(&root))
                    .await
                {
                    Ok(file) => file
                        .path()
                        .context("Selected file has an invalid path")
                        .and_then(|path| {
                            std::fs::write(path, vbios_data).context("Could not save vbios file")
                        }),
                    Err(err)
                        if err.matches(gtk::DialogError::Cancelled)
                            || err.matches(gtk::DialogError::Dismissed) =>
                    {
                        Ok(())
                    }
                    Err(err) => Err(err).context("Could not select VBIOS save destination"),
                };

                if let Err(err) = result {
                    sender.input(AppMsg::Error(Arc::new(err)));
                }
            }
        ));

        Ok(())
    }

    async fn generate_debug_snapshot(
        &self,
        root: &adw::ApplicationWindow,
        widgets: &AppModelWidgets,
    ) -> anyhow::Result<()> {
        let path = self.daemon_client.generate_debug_snapshot().await?;

        let toast = adw::Toast::builder()
            .title(format!("Debug snapshot saved at {path}"))
            .button_label("Copy path")
            .use_markup(false)
            .build();
        toast.connect_button_clicked(clone!(
            #[strong]
            root,
            #[strong]
            path,
            move |_| {
                root.clipboard().set_text(&path);
            }
        ));
        widgets.toast_overlay.add_toast(toast);

        Ok(())
    }
}

fn start_stats_update_loop(
    gpu_id: String,
    daemon_client: DaemonClient,
    sender: AsyncComponentSender<AppModel>,
) -> glib::JoinHandle<()> {
    debug!("spawning new stats update task");
    relm4::spawn_local(async move {
        loop {
            let duration = Duration::from_millis(CONFIG.read().stats_poll_interval_ms as u64);
            tokio::time::sleep(duration).await;

            match daemon_client.get_device_stats(&gpu_id).await {
                Ok(stats) => {
                    sender.input(AppMsg::Stats(Arc::new(stats)));
                }
                Err(err) => {
                    error!("could not fetch stats: {err:#}");
                }
            }

            match daemon_client.list_profiles(true).await {
                Ok(profiles) => {
                    sender.input(AppMsg::ProfilesPolled(Arc::new(profiles)));
                }
                Err(err) => {
                    error!("could not fetch profile info: {err:#}");
                }
            }
        }
    })
}

async fn create_connection(
    root: &adw::ApplicationWindow,
    _sender: &relm4::AsyncComponentSender<AppModel>,
) -> (DaemonClient, bool) {
    if std::env::var("_LACT_DRM_SYSFS_PATH").is_ok() {
        let client = create_embedded_connection()
            .await
            .expect("Could not spawn embedded daemon");
        return (client, false);
    }

    match DaemonClient::connect().await {
        Ok(client) => (client, false),
        Err(err) => {
            let configured_client = match connect_unit_proxy().await {
                Ok((manager_proxy, unit_proxy)) => {
                    let params = ServiceSetupDialogParams {
                        parent: root.clone().upcast(),
                        initial_client: Err(err),
                        manager_proxy,
                        unit_proxy,
                    };
                    let service_setup = ServiceSetupDialog::builder().launch(params).into_stream();

                    service_setup
                        .recv_one()
                        .await
                        .expect("Could not get client")
                }
                Err(setup_err) => {
                    warn!(
                        "Could not connect to the system daemon ({err:#}) or open guided setup ({setup_err:#}); using the embedded daemon instead"
                    );
                    None
                }
            };

            let client = match configured_client {
                Some(client) => client,
                None => create_embedded_connection()
                    .await
                    .expect("Could not spawn embedded daemon"),
            };
            (client, true)
        }
    }
}

async fn create_embedded_connection() -> anyhow::Result<DaemonClient> {
    let (server_stream, client_stream) = UnixStream::pair()?;
    client_stream.set_nonblocking(true)?;
    server_stream.set_nonblocking(true)?;

    std::thread::spawn(move || {
        if let Err(err) = lact_daemon::run_embedded(server_stream) {
            error!("Builtin daemon error: {err}");
        }
    });

    DaemonClient::from_stream(client_stream, true)
}

new_action_group!(pub AppActionGroup, "app");
new_stateless_action!(pub ProcessMonitorAction, AppActionGroup, "show-process-monitor");
new_stateless_action!(pub GenerateDebugSnapshotAction, AppActionGroup, "generate-debug-snapshot");
new_stateless_action!(pub DiagnosticsAction, AppActionGroup, "view-logs-diagnostics");
new_stateless_action!(pub DumpVBiosAction, AppActionGroup, "dump-vbios");
new_stateless_action!(pub ServiceSetupAction, AppActionGroup, "service-setup");
new_stateless_action!(pub PreferencesAction, AppActionGroup, "preferences");
new_stateless_action!(pub AboutAction, AppActionGroup, "about");
new_stateless_action!(pub QuitAction, AppActionGroup, "quit");
