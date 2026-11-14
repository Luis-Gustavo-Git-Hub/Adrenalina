use crate::{
    CONFIG, I18N,
    app::{
        components::{info_row::InfoRow, page_section::PageSection},
        utils::ext::FlowBoxExt as _,
    },
};
use gtk::prelude::{
    BoxExt as _, ButtonExt as _, FrameExt as _, OrientableExt as _, RangeExt as _, ScaleExt as _,
    WidgetExt as _,
};
use i18n_embed_fl::fl;
use lact_schema::{DisplayConnector, DisplayInfo, DisplaysInfo};
use relm4::{
    ComponentParts, ComponentSender, FactorySender, RelmWidgetExt as _,
    prelude::{DynamicIndex, FactoryVecDeque},
};
use std::{
    fmt::Write as _,
    sync::mpsc,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::time::sleep;

pub struct DisplaysPage {
    displays: FactoryVecDeque<DisplayComponent>,
    background_enabled: bool,
    background_status: String,
    background_button_label: String,
    kwin_controls_visible: bool,
    gnome_controls_visible: bool,
    kwin_effect_ready: bool,
    kwin_busy: bool,
    kwin_status: String,
    kwin_saturation: u8,
    kwin_generation: Arc<AtomicU64>,
}

fn build_gnome_saturation_panel() -> gtk::Frame {
    let frame = gtk::Frame::new(None);
    frame.set_hexpand(true);
    let content = gtk::Box::new(gtk::Orientation::Vertical, 8);
    content.set_margin_all(12);
    let title = gtk::Label::new(Some(&fl!(I18N, "display-saturation-module")));
    title.set_halign(gtk::Align::Start);
    title.add_css_class("heading");
    content.append(&title);
    let description = gtk::Label::new(Some(&fl!(I18N, "display-saturation-gnome-description")));
    description.set_halign(gtk::Align::Start);
    description.set_wrap(true);
    description.add_css_class("dim-label");
    content.append(&description);
    let status = gtk::Label::new(Some(&fl!(I18N, "display-saturation-checking")));
    status.set_halign(gtk::Align::Start);
    status.set_hexpand(true);
    status.set_wrap(true);
    status.add_css_class("dim-label");
    let controls = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let slider = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 200.0, 1.0);
    slider.set_hexpand(true);
    slider.set_draw_value(true);
    slider.set_digits(0);
    slider.set_value(f64::from(CONFIG.read().display_saturation));
    let apply = gtk::Button::with_label(&fl!(I18N, "display-saturation-apply"));
    let install = gtk::Button::with_label(&fl!(I18N, "display-saturation-install"));
    install.add_css_class("suggested-action");
    let remove = gtk::Button::with_label(&fl!(I18N, "display-saturation-remove"));
    remove.set_visible(false);
    controls.append(&slider);
    controls.append(&apply);
    controls.append(&install);
    controls.append(&remove);
    content.append(&controls);
    content.append(&status);
    frame.set_child(Some(&content));

    let check_status = status.clone();
    let check_install = install.clone();
    let check_remove = remove.clone();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(futures::executor::block_on(
            super::display_controls::gnome_extension_status(),
        ));
    });
    gtk::glib::timeout_add_local(Duration::from_millis(100), move || match rx.try_recv() {
        Ok(Ok((installed, active))) => {
            check_install.set_visible(true);
            check_install.set_label(&if installed {
                fl!(I18N, "display-saturation-update")
            } else {
                fl!(I18N, "display-saturation-install")
            });
            check_remove.set_visible(installed);
            let message = if active {
                fl!(I18N, "display-saturation-gnome-ready")
            } else if installed {
                fl!(I18N, "display-saturation-gnome-restart-needed")
            } else {
                fl!(I18N, "display-saturation-gnome-not-installed")
            };
            check_status.set_label(&message);
            gtk::glib::ControlFlow::Break
        }
        Ok(Err(error)) => {
            check_status.set_label(&fl!(
                I18N,
                "display-saturation-unavailable",
                error = error.to_string()
            ));
            gtk::glib::ControlFlow::Break
        }
        Err(mpsc::TryRecvError::Empty) => gtk::glib::ControlFlow::Continue,
        Err(mpsc::TryRecvError::Disconnected) => gtk::glib::ControlFlow::Break,
    });

    for (button, install_action) in [(install.clone(), true), (remove.clone(), false)] {
        let status = status.clone();
        let apply = apply.clone();
        let install_button = install.clone();
        let remove_button = remove.clone();
        button.connect_clicked(move |button| {
            button.set_sensitive(false);
            apply.set_sensitive(false);
            if install_action {
                status.set_label(&fl!(I18N, "display-saturation-installing"));
            } else {
                status.set_label(&fl!(I18N, "display-saturation-removing"));
            }
            let (tx, rx) = mpsc::channel();
            std::thread::spawn(move || {
                let result = if install_action {
                    let (default, profiles) = {
                        let config = CONFIG.read();
                        (
                            config.display_saturation,
                            config.game_saturation_profiles.clone(),
                        )
                    };
                    super::display_controls::sync_gnome_saturation(default, &profiles).and_then(
                        |()| {
                            futures::executor::block_on(
                                super::display_controls::install_gnome_extension(),
                            )
                        },
                    )
                } else {
                    futures::executor::block_on(super::display_controls::remove_gnome_extension())
                }
                .map_err(|error| format!("{error:#}"));
                let _ = tx.send(result);
            });
            let status = status.clone();
            let button = button.clone();
            let apply = apply.clone();
            let install_button_for_done = install_button.clone();
            let remove_button_for_done = remove_button.clone();
            gtk::glib::timeout_add_local(Duration::from_millis(100), move || match rx.try_recv() {
                Ok(Ok(())) => {
                    if install_action {
                        status.set_label(&fl!(I18N, "display-saturation-gnome-restart-needed"));
                        install_button_for_done.set_label(&fl!(I18N, "display-saturation-update"));
                        install_button_for_done.set_visible(true);
                        remove_button_for_done.set_visible(true);
                    } else {
                        status.set_label(&fl!(I18N, "display-saturation-gnome-removed"));
                        install_button_for_done.set_label(&fl!(I18N, "display-saturation-install"));
                        install_button_for_done.set_visible(true);
                        remove_button_for_done.set_visible(false);
                    }
                    button.set_sensitive(true);
                    apply.set_sensitive(true);
                    gtk::glib::ControlFlow::Break
                }
                Ok(Err(error)) => {
                    status.set_label(&fl!(
                        I18N,
                        "display-saturation-operation-failed",
                        error = error
                    ));
                    button.set_sensitive(true);
                    apply.set_sensitive(true);
                    gtk::glib::ControlFlow::Break
                }
                Err(mpsc::TryRecvError::Empty) => gtk::glib::ControlFlow::Continue,
                Err(mpsc::TryRecvError::Disconnected) => {
                    button.set_sensitive(true);
                    apply.set_sensitive(true);
                    gtk::glib::ControlFlow::Break
                }
            });
        });
    }

    {
        let status = status.clone();
        let slider = slider.clone();
        apply.connect_clicked(move |button| {
            button.set_sensitive(false);
            status.set_label(&fl!(I18N, "display-saturation-applying"));
            let value = slider.value().round().clamp(0.0, 200.0) as u8;
            CONFIG
                .write()
                .edit(|config| config.display_saturation = value);
            let profiles = CONFIG.read().game_saturation_profiles.clone();
            let (tx, rx) = mpsc::channel();
            std::thread::spawn(move || {
                let result = super::display_controls::sync_gnome_saturation(value, &profiles)
                    .and_then(|()| {
                        futures::executor::block_on(
                            super::display_controls::gnome_extension_status(),
                        )
                    });
                let _ = tx.send(result);
            });
            let status = status.clone();
            let button = button.clone();
            gtk::glib::timeout_add_local(Duration::from_millis(100), move || match rx.try_recv() {
                Ok(Ok((installed, active))) => {
                    let message = if active {
                        fl!(I18N, "display-saturation-gnome-applied")
                    } else if installed {
                        fl!(I18N, "display-saturation-gnome-restart-needed")
                    } else {
                        fl!(I18N, "display-saturation-gnome-not-installed")
                    };
                    status.set_label(&message);
                    button.set_sensitive(true);
                    gtk::glib::ControlFlow::Break
                }
                Ok(Err(error)) => {
                    status.set_label(&fl!(
                        I18N,
                        "display-saturation-operation-failed",
                        error = format!("{error:#}")
                    ));
                    button.set_sensitive(true);
                    gtk::glib::ControlFlow::Break
                }
                Err(mpsc::TryRecvError::Empty) => gtk::glib::ControlFlow::Continue,
                Err(mpsc::TryRecvError::Disconnected) => {
                    button.set_sensitive(true);
                    gtk::glib::ControlFlow::Break
                }
            });
        });
    }
    frame
}

#[derive(Debug)]
pub enum DisplaysPageInput {
    DisplaysUpdated(DisplaysInfo),
    ToggleBackground,
    BackgroundResult(Result<(), String>),
    KWinEffectStatus(Result<bool, String>),
    InstallKWinEffect,
    RemoveKWinEffect,
    KWinActionResult {
        installed: bool,
        result: Result<(), String>,
    },
    KWinSaturationChanged(f64),
    KWinSaturationResult(Result<(), String>),
}

#[relm4::component(pub)]
impl relm4::SimpleComponent for DisplaysPage {
    type Init = ();
    type Input = DisplaysPageInput;
    type Output = ();

    view! {
        gtk::Box {
            set_expand: true,
            #[watch]
            set_align: if model.displays.is_empty() && !model.kwin_controls_visible { gtk::Align::Center } else { gtk::Align::Fill },
            set_orientation: gtk::Orientation::Vertical,

            gtk::Image {
                set_icon_name: Some("action-unavailable-symbolic"),
                set_align: gtk::Align::Center,
                set_pixel_size: 64,
                #[watch]
                set_visible: model.displays.is_empty() && !model.kwin_controls_visible,
            },

            gtk::Label {
                set_markup: &format!("<b><span size='large'>{}</span></b>", fl!(I18N, "displays-missing")),
                #[watch]
                set_visible: model.displays.is_empty() && !model.kwin_controls_visible,
            },

            gtk::Box {
                set_orientation: gtk::Orientation::Horizontal,
                set_spacing: 10,
                set_margin_start: 15,
                set_margin_end: 15,
                set_margin_top: 10,
                #[watch]
                set_visible: !model.kwin_controls_visible,
                gtk::Label {
                    set_label: &model.background_status,
                    set_hexpand: true,
                    set_xalign: 0.0,
                    set_wrap: true,
                },
                gtk::Button {
                    #[watch]
                    set_label: &model.background_button_label,
                    connect_clicked[sender] => move |_| sender.input(DisplaysPageInput::ToggleBackground),
                },
            },

            gtk::Frame {
                set_margin_start: 15,
                set_margin_end: 15,
                set_margin_top: 10,
                #[watch]
                set_visible: model.kwin_controls_visible,
                add_css_class: "ember-gaming-panel",

                gtk::Box {
                    set_orientation: gtk::Orientation::Vertical,
                    set_spacing: 8,
                    set_margin_all: 12,

                    gtk::Label {
                        set_label: &fl!(I18N, "display-saturation-module"),
                        set_halign: gtk::Align::Start,
                        add_css_class: "heading",
                    },
                    gtk::Label {
                        set_label: &fl!(I18N, "display-saturation-description"),
                        set_halign: gtk::Align::Start,
                        set_wrap: true,
                        add_css_class: "dim-label",
                    },
                    gtk::Scale {
                        set_orientation: gtk::Orientation::Horizontal,
                        set_range: (0.0, 200.0),
                        set_increments: (1.0, 10.0),
                        set_draw_value: true,
                        set_digits: 0,
                        set_hexpand: true,
                        #[watch]
                        set_value: f64::from(model.kwin_saturation),
                        #[watch]
                        set_sensitive: model.kwin_effect_ready && !model.kwin_busy,
                        connect_value_changed[sender] => move |scale| {
                            sender.input(DisplaysPageInput::KWinSaturationChanged(scale.value()));
                        },
                    },
                    gtk::Box {
                        set_orientation: gtk::Orientation::Horizontal,
                        set_spacing: 10,
                        gtk::Label {
                            #[watch]
                            set_label: &model.kwin_status,
                            set_hexpand: true,
                            set_wrap: true,
                            set_xalign: 0.0,
                            add_css_class: "dim-label",
                        },
                        gtk::Button {
                            set_label: &fl!(I18N, "display-saturation-install"),
                            #[watch]
                            set_visible: !model.kwin_effect_ready,
                            #[watch]
                            set_sensitive: !model.kwin_busy,
                            connect_clicked[sender] => move |_| sender.input(DisplaysPageInput::InstallKWinEffect),
                        },
                        gtk::Button {
                            set_label: &fl!(I18N, "display-saturation-remove"),
                            #[watch]
                            set_visible: model.kwin_effect_ready,
                            #[watch]
                            set_sensitive: !model.kwin_busy,
                            connect_clicked[sender] => move |_| sender.input(DisplaysPageInput::RemoveKWinEffect),
                        },
                    },
                },
            },

            #[local_ref]
            gnome_saturation_panel -> gtk::Frame {
                set_margin_start: 15,
                set_margin_end: 15,
                set_margin_top: 10,
                #[watch]
                set_visible: model.gnome_controls_visible,
                add_css_class: "ember-gaming-panel",
            },

            #[local_ref]
            displays_list -> gtk::Box {
                set_orientation: gtk::Orientation::Vertical,
                set_spacing: 15,
                set_margin_all: 15,
            }
        }
    }

    fn init(
        _init: Self::Init,
        root: Self::Root,
        sender: ComponentSender<Self>,
    ) -> ComponentParts<Self> {
        let background_enabled = CONFIG.read().display_adjustments_background;
        let kwin_controls_visible = super::display_controls::current_backend()
            == super::display_controls::DisplayBackend::KWin;
        let gnome_controls_visible = super::display_controls::current_backend()
            == super::display_controls::DisplayBackend::Mutter;
        let model = Self {
            displays: FactoryVecDeque::builder().launch_default().detach(),
            background_enabled,
            background_status: if background_enabled {
                fl!(I18N, "display-background-enabled")
            } else {
                fl!(I18N, "display-background-disabled")
            },
            background_button_label: if background_enabled {
                fl!(I18N, "display-background-disable")
            } else {
                fl!(I18N, "display-background-enable")
            },
            kwin_controls_visible,
            gnome_controls_visible,
            kwin_effect_ready: false,
            kwin_busy: false,
            kwin_status: if kwin_controls_visible {
                fl!(I18N, "display-saturation-checking")
            } else {
                String::new()
            },
            kwin_saturation: CONFIG.read().display_saturation,
            kwin_generation: Arc::new(AtomicU64::new(0)),
        };
        let displays_list = model.displays.widget();
        let gnome_saturation_panel = build_gnome_saturation_panel();

        let widgets = view_output!();

        if kwin_controls_visible {
            let task_sender = sender.clone();
            sender.oneshot_command(async move {
                let result = super::display_controls::kwin_effect_installed()
                    .await
                    .map_err(|error| format!("{error:#}"));
                task_sender.input(DisplaysPageInput::KWinEffectStatus(result));
            });
        }

        ComponentParts { model, widgets }
    }

    fn update(&mut self, msg: Self::Input, sender: ComponentSender<Self>) {
        match msg {
            DisplaysPageInput::DisplaysUpdated(displays_info) => {
                let mut guard = self.displays.guard();
                guard.clear();
                for entry in displays_info.displays {
                    guard.push_back(entry);
                }
            }
            DisplaysPageInput::ToggleBackground if self.background_enabled => {
                CONFIG
                    .write()
                    .edit(|config| config.display_adjustments_background = false);
                self.background_enabled = false;
                self.background_status = fl!(I18N, "display-background-disabled");
                self.background_button_label = fl!(I18N, "display-background-enable");
            }
            DisplaysPageInput::ToggleBackground => {
                self.background_status = fl!(I18N, "display-background-requesting");
                let task_sender = sender.clone();
                sender.oneshot_command(async move {
                    let result = super::display_controls::request_background_autostart()
                        .await
                        .map_err(|err| format!("{err:#}"));
                    task_sender.input(DisplaysPageInput::BackgroundResult(result));
                });
            }
            DisplaysPageInput::BackgroundResult(Ok(())) => {
                CONFIG
                    .write()
                    .edit(|config| config.display_adjustments_background = true);
                self.background_enabled = true;
                self.background_status = fl!(I18N, "display-background-enabled");
                self.background_button_label = fl!(I18N, "display-background-disable");
            }
            DisplaysPageInput::BackgroundResult(Err(error)) => {
                self.background_enabled = false;
                self.background_status = fl!(I18N, "display-background-error", error = error);
                self.background_button_label = fl!(I18N, "display-background-enable");
            }
            DisplaysPageInput::KWinEffectStatus(Ok(true)) => {
                self.kwin_effect_ready = true;
                self.kwin_status = fl!(I18N, "display-saturation-ready");
                let saturation = self.kwin_saturation;
                let task_sender = sender.clone();
                sender.oneshot_command(async move {
                    let result = super::display_controls::set_kwin_saturation(saturation)
                        .await
                        .map_err(|error| format!("{error:#}"));
                    task_sender.input(DisplaysPageInput::KWinSaturationResult(result));
                });
            }
            DisplaysPageInput::KWinEffectStatus(Ok(false)) => {
                self.kwin_effect_ready = false;
                self.kwin_status = fl!(I18N, "display-saturation-not-installed");
            }
            DisplaysPageInput::KWinEffectStatus(Err(error)) => {
                self.kwin_effect_ready = false;
                self.kwin_status = fl!(I18N, "display-saturation-unavailable", error = error);
            }
            DisplaysPageInput::InstallKWinEffect => {
                self.kwin_busy = true;
                self.kwin_status = fl!(I18N, "display-saturation-installing");
                let task_sender = sender.clone();
                let saturation = self.kwin_saturation;
                sender.oneshot_command(async move {
                    let result =
                        async { super::display_controls::install_kwin_effect(saturation).await }
                            .await
                            .map_err(|error| format!("{error:#}"));
                    task_sender.input(DisplaysPageInput::KWinActionResult {
                        installed: true,
                        result,
                    });
                });
            }
            DisplaysPageInput::RemoveKWinEffect => {
                self.kwin_busy = true;
                self.kwin_generation.fetch_add(1, Ordering::Relaxed);
                self.kwin_status = fl!(I18N, "display-saturation-removing");
                let task_sender = sender.clone();
                sender.oneshot_command(async move {
                    let result = super::display_controls::remove_kwin_effect()
                        .await
                        .map_err(|error| format!("{error:#}"));
                    task_sender.input(DisplaysPageInput::KWinActionResult {
                        installed: false,
                        result,
                    });
                });
            }
            DisplaysPageInput::KWinActionResult { installed, result } => match result {
                Ok(()) => {
                    self.kwin_busy = false;
                    self.kwin_effect_ready = installed;
                    self.kwin_status = if installed {
                        fl!(I18N, "display-saturation-ready")
                    } else {
                        fl!(I18N, "display-saturation-removed")
                    };
                    if installed {
                        CONFIG
                            .write()
                            .edit(|config| config.display_saturation = self.kwin_saturation);
                    }
                }
                Err(error) => {
                    self.kwin_busy = false;
                    self.kwin_status =
                        fl!(I18N, "display-saturation-operation-failed", error = error);
                }
            },
            DisplaysPageInput::KWinSaturationChanged(value) => {
                self.kwin_saturation = value.round().clamp(0.0, 200.0) as u8;
                CONFIG
                    .write()
                    .edit(|config| config.display_saturation = self.kwin_saturation);
                if self.kwin_effect_ready {
                    let generation = self.kwin_generation.fetch_add(1, Ordering::Relaxed) + 1;
                    let current_generation = Arc::clone(&self.kwin_generation);
                    let saturation = self.kwin_saturation;
                    let task_sender = sender.clone();
                    sender.oneshot_command(async move {
                        sleep(Duration::from_millis(180)).await;
                        if current_generation.load(Ordering::Relaxed) != generation {
                            return;
                        }
                        let result = super::display_controls::set_kwin_saturation(saturation)
                            .await
                            .map_err(|error| format!("{error:#}"));
                        task_sender.input(DisplaysPageInput::KWinSaturationResult(result));
                    });
                }
            }
            DisplaysPageInput::KWinSaturationResult(Ok(())) => {
                self.kwin_status = fl!(I18N, "display-saturation-applied");
            }
            DisplaysPageInput::KWinSaturationResult(Err(error)) => {
                self.kwin_status = fl!(I18N, "display-saturation-operation-failed", error = error);
            }
        }
    }
}

struct DisplayComponent {
    display_id: String,
    info: DisplayInfo,
    brightness: u8,
    saturation: u8,
    controls_supported: bool,
    controls_status: String,
    control_generation: Arc<AtomicU64>,
}

#[derive(Debug)]
enum DisplayComponentInput {
    BrightnessChanged(f64),
    SaturationChanged(f64),
    ControlsSupported(Result<bool, String>),
    Applied(Result<(), String>),
    Diagnose,
    DiagnosticReady(super::display_controls::ApplyReport),
    TestGray,
    TestReady(super::display_controls::ApplyReport),
    ToggleVivid,
    Reset,
}

#[relm4::factory]
impl relm4::factory::FactoryComponent for DisplayComponent {
    type Init = (String, DisplayInfo);
    type Input = DisplayComponentInput;
    type Output = ();
    type ParentWidget = gtk::Box;
    type CommandOutput = ();

    view! {
        PageSection {
            set_name: fl!(I18N, "display-title", identifier = self.display_id.clone()),

            append_child = &gtk::FlowBox {
                set_orientation: gtk::Orientation::Horizontal,
                set_column_spacing: 10,
                set_homogeneous: true,
                set_min_children_per_line: 2,
                set_max_children_per_line: 4,
                set_selection_mode: gtk::SelectionMode::None,

                append_child = &InfoRow {
                    set_name: fl!(I18N, "display-manufacturer"),
                    set_value: self.info.manufacturer.as_deref().unwrap_or("N/A"),
                    set_selectable: true,
                },

                append_child = &InfoRow {
                    set_name: fl!(I18N, "display-product-code"),
                    set_value: self.info.product_code.to_string(),
                    set_selectable: true,
                },

                append_child = &InfoRow {
                    set_name: fl!(I18N, "display-model"),
                    set_value: self.info.model.as_deref().unwrap_or("N/A"),
                    set_selectable: true,
                },

                append_child = &InfoRow {
                    set_name: fl!(I18N, "display-physical-size"),
                    set_value: self.info.size.map(|(width, height)| {
                        format!("{width}cm x {height}cm")
                    }).unwrap_or_default(),
                    set_selectable: true,
                    set_visible: self.info.size.is_some(),
                },

                append_child = &InfoRow {
                    set_name: fl!(I18N, "display-connection"),
                    set_value: self.format_connector(),
                    set_selectable: true,
                },

                append_child = &InfoRow {
                    set_name: fl!(I18N, "display-manufacture-date"),
                    set_value: self.info.manufacture_date.map(|date| {
                        if date.week == 0 {
                            date.year.to_string()
                        } else {
                            format!("{}, Week {}", date.year, date.week)
                        }
                    }).unwrap_or_default(),
                    set_selectable: true,
                    set_visible: self.info.manufacture_date.is_some(),
                },

            },

            append_child = &gtk::Box {
                set_orientation: gtk::Orientation::Vertical,
                set_spacing: 6,
                set_margin_top: 10,
                add_css_class: "display-adjustments",

                gtk::Label {
                    set_label: &fl!(I18N, "display-adjustments-title"),
                    set_halign: gtk::Align::Start,
                    add_css_class: "heading",
                },

                gtk::Box {
                    set_orientation: gtk::Orientation::Horizontal,
                    set_spacing: 10,

                    gtk::Label {
                        set_label: &fl!(I18N, "display-brightness"),
                        set_width_chars: 14,
                        set_xalign: 0.0,
                    },

                    gtk::Scale {
                        set_orientation: gtk::Orientation::Horizontal,
                        set_range: (0.0, 150.0),
                        set_increments: (1.0, 10.0),
                        set_value: f64::from(self.brightness),
                        set_draw_value: true,
                        set_digits: 0,
                        set_hexpand: true,
                        #[watch]
                        set_sensitive: self.controls_supported,
                        connect_value_changed[sender] => move |scale| {
                            sender.input(DisplayComponentInput::BrightnessChanged(scale.value()));
                        },
                    },
                },

                gtk::Box {
                    set_orientation: gtk::Orientation::Horizontal,
                    set_spacing: 10,

                    gtk::Label {
                        set_label: &fl!(I18N, "display-saturation"),
                        set_width_chars: 14,
                        set_xalign: 0.0,
                    },

                    gtk::Scale {
                        set_orientation: gtk::Orientation::Horizontal,
                        set_range: (0.0, 200.0),
                        set_increments: (1.0, 10.0),
                        set_value: f64::from(self.saturation),
                        set_draw_value: true,
                        set_digits: 0,
                        set_hexpand: true,
                        #[watch]
                        set_sensitive: self.controls_supported,
                        connect_value_changed[sender] => move |scale| {
                            sender.input(DisplayComponentInput::SaturationChanged(scale.value()));
                        },
                    },
                },

                gtk::Label {
                    #[watch]
                    set_label: &self.controls_status,
                    set_halign: gtk::Align::Start,
                    set_wrap: true,
                    set_selectable: true,
                    add_css_class: "dim-label",
                },

                gtk::Label {
                    set_label: &fl!(I18N, "display-controls-game-warning"),
                    set_halign: gtk::Align::Start,
                    set_wrap: true,
                    add_css_class: "dim-label",
                },

                gtk::Box {
                    set_orientation: gtk::Orientation::Horizontal,
                    set_spacing: 6,
                    gtk::Button {
                        set_label: &fl!(I18N, "display-controls-diagnose"),
                        connect_clicked[sender] => move |_| sender.input(DisplayComponentInput::Diagnose),
                    },
                    gtk::Button {
                        set_label: &fl!(I18N, "display-controls-test"),
                        #[watch]
                        set_sensitive: self.controls_supported,
                        connect_clicked[sender] => move |_| sender.input(DisplayComponentInput::TestGray),
                    },
                    gtk::Button {
                        set_label: &fl!(I18N, "display-controls-vivid"),
                        #[watch]
                        set_sensitive: self.controls_supported,
                        connect_clicked[sender] => move |_| sender.input(DisplayComponentInput::ToggleVivid),
                    },
                    gtk::Button {
                        set_label: &fl!(I18N, "display-controls-reset"),
                        #[watch]
                        set_sensitive: self.controls_supported,
                        connect_clicked[sender] => move |_| sender.input(DisplayComponentInput::Reset),
                    },
                },
            },
        }
    }

    fn init_model(
        (display_id, info): Self::Init,
        _index: &DynamicIndex,
        sender: FactorySender<Self>,
    ) -> Self {
        let adjustment = CONFIG
            .read()
            .display_adjustments
            .get(&display_id)
            .copied()
            .unwrap_or_default();
        let task_sender = sender.clone();
        let probe_connector = display_id.clone();
        sender.oneshot_command(async move {
            let result = super::display_controls::supports_output(&probe_connector)
                .await
                .map_err(|err| format!("{err:#}"));
            task_sender.input(DisplayComponentInput::ControlsSupported(result));
        });

        Self {
            display_id,
            info,
            brightness: adjustment.brightness,
            saturation: adjustment.saturation,
            controls_supported: false,
            controls_status: fl!(I18N, "display-controls-checking"),
            control_generation: Arc::new(AtomicU64::new(0)),
        }
    }

    fn update(&mut self, msg: Self::Input, sender: FactorySender<Self>) {
        match msg {
            DisplayComponentInput::BrightnessChanged(value) => {
                self.brightness = value.round().clamp(0.0, 150.0) as u8;
                self.schedule_apply(sender);
            }
            DisplayComponentInput::SaturationChanged(value) => {
                self.saturation = value.round().clamp(0.0, 200.0) as u8;
                self.schedule_apply(sender);
            }
            DisplayComponentInput::ControlsSupported(Ok(true)) => {
                self.controls_supported = true;
                self.controls_status = fl!(I18N, "display-controls-ready");
                if self.brightness != 100 || self.saturation != 100 {
                    self.schedule_apply(sender);
                }
            }
            DisplayComponentInput::ControlsSupported(Ok(false)) => {
                self.controls_supported = false;
                self.controls_status = fl!(I18N, "display-controls-unsupported");
            }
            DisplayComponentInput::ControlsSupported(Err(error)) => {
                self.controls_supported = false;
                self.controls_status = match super::display_controls::current_backend() {
                    super::display_controls::DisplayBackend::KWin => {
                        fl!(I18N, "display-controls-kwin-unavailable")
                    }
                    super::display_controls::DisplayBackend::Unsupported => {
                        fl!(I18N, "display-controls-compositor-unavailable")
                    }
                    super::display_controls::DisplayBackend::Mutter => {
                        fl!(I18N, "display-controls-unavailable", error = error)
                    }
                };
            }
            DisplayComponentInput::Applied(Ok(())) => {
                self.controls_status = fl!(I18N, "display-controls-applied");
            }
            DisplayComponentInput::Applied(Err(error)) => {
                self.controls_status = fl!(I18N, "display-controls-error", error = error);
            }
            DisplayComponentInput::Diagnose => {
                let connector = self.display_id.clone();
                let brightness = self.brightness;
                let saturation = self.saturation;
                let task_sender = sender.clone();
                sender.oneshot_command(async move {
                    let report = super::display_controls::diagnose_and_apply(
                        &connector, brightness, saturation,
                    )
                    .await;
                    task_sender.input(DisplayComponentInput::DiagnosticReady(report));
                });
            }
            DisplayComponentInput::DiagnosticReady(report) => {
                self.controls_status = report.text;
                self.controls_supported = report.succeeded;
            }
            DisplayComponentInput::TestGray => {
                let connector = self.display_id.clone();
                let brightness = self.brightness;
                let saturation = self.saturation;
                let task_sender = sender.clone();
                sender.oneshot_command(async move {
                    let report =
                        super::display_controls::test_gray(&connector, brightness, saturation)
                            .await;
                    task_sender.input(DisplayComponentInput::TestReady(report));
                });
            }
            DisplayComponentInput::TestReady(report) => {
                self.controls_status = report.text;
                self.controls_supported = report.succeeded;
            }
            DisplayComponentInput::ToggleVivid => {
                if self.saturation == 130 && self.brightness == 100 {
                    let previous = CONFIG
                        .read()
                        .display_adjustments_vivid_previous
                        .get(&self.display_id)
                        .copied();
                    let adjustment = previous.unwrap_or_default();
                    self.brightness = adjustment.brightness;
                    self.saturation = adjustment.saturation;
                    CONFIG.write().edit(|config| {
                        config
                            .display_adjustments_vivid_previous
                            .remove(&self.display_id);
                    });
                } else {
                    let previous = crate::config::DisplayAdjustment {
                        brightness: self.brightness,
                        saturation: self.saturation,
                    };
                    CONFIG.write().edit(|config| {
                        config
                            .display_adjustments_vivid_previous
                            .insert(self.display_id.clone(), previous);
                    });
                    self.brightness = 100;
                    self.saturation = 130;
                }
                self.schedule_apply(sender);
            }
            DisplayComponentInput::Reset => {
                self.brightness = 100;
                self.saturation = 100;
                self.schedule_apply(sender);
            }
        }
    }
}

impl DisplayComponent {
    fn schedule_apply(&self, sender: FactorySender<Self>) {
        if !self.controls_supported {
            return;
        }

        let generation = self.control_generation.fetch_add(1, Ordering::Relaxed) + 1;
        let current_generation = Arc::clone(&self.control_generation);
        let display_id = self.display_id.clone();
        let brightness = self.brightness;
        let saturation = self.saturation;
        let task_sender = sender.clone();

        sender.oneshot_command(async move {
            sleep(Duration::from_millis(180)).await;
            if current_generation.load(Ordering::Relaxed) != generation {
                return;
            }

            CONFIG.write().edit(|config| {
                config.display_adjustments.insert(
                    display_id.clone(),
                    crate::config::DisplayAdjustment {
                        brightness,
                        saturation,
                    },
                );
            });

            let result = super::display_controls::apply(&display_id, brightness, saturation)
                .await
                .map_err(|err| format!("{err:#}"));
            task_sender.input(DisplayComponentInput::Applied(result));
        });
    }
}

impl DisplayComponent {
    fn format_connector(&self) -> String {
        match self.info.connector_type {
            DisplayConnector::DisplayPort {
                lanes,
                bandwidth,
                embedded,
            } => {
                let mut text = "DisplayPort".to_owned();
                if embedded {
                    text.push_str(" (Internal)")
                }

                if let Some(bandwidth) = bandwidth
                    && let Some(lanes) = lanes
                {
                    let lane_rate = bandwidth as f64 / 1000.0;
                    write!(
                        text,
                        " @ {} Gbps ({lane_rate} Gbps x {lanes} lanes)",
                        lane_rate * lanes as f64
                    )
                    .unwrap();
                }

                text
            }
            DisplayConnector::Hdmi => "HDMI".to_owned(),
            DisplayConnector::Dvi => "DVI".to_owned(),
            DisplayConnector::Vga => "VGA".to_owned(),
            DisplayConnector::Other => fl!(I18N, "unknown-throttling"),
        }
    }
}
