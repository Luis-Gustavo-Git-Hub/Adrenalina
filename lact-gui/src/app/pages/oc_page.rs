mod clocks_frame;
mod igpu_frame;
mod performance_frame;
mod power_frame;
mod power_states;
mod vf_curve;

use crate::APP_BROKER;
use crate::app::pages::PageUpdate;
use crate::app::pages::oc_page::igpu_frame::{IGpuFrame, IGpuFrameMsg};
use crate::app::utils::ext::RelmLaunchable as _;
use crate::app::{msg::AppMsg, utils::ext::RelmDefaultLauchable};
use adw::prelude::*;
use amdgpu_sysfs::gpu_handle::{
    PerformanceLevel, PowerLevelKind, power_profile_mode::PowerProfileModesTable,
};
use clocks_frame::{ClockDomain, ClocksFrame, ClocksFrameInit, ClocksFrameMsg};
use indexmap::IndexMap;
use lact_schema::config;
use lact_schema::{ClocksTable, DeviceInfo, PowerStates};
use nvml_wrapper::enums::device::PowerMizerMode;
use performance_frame::PerformanceFrameMsg;
use power_frame::{PowerFrame, PowerFrameMsg};
use power_states::power_states_dialog::{PowerStatesDialog, PowerStatesDialogMsg};
use relm4::binding::BoolBinding;
use relm4::{ComponentController, ComponentParts, ComponentSender, RelmWidgetExt};
use std::sync::Arc;
use tracing::debug;
use vf_curve::{VfCurveEditor, VfCurveEditorInit, VfCurveEditorMsg};

pub struct OcPage {
    device_info: Option<Arc<DeviceInfo>>,

    power_frame: relm4::Controller<PowerFrame>,
    power_states_dialog: relm4::Controller<PowerStatesDialog>,
    gpu_clocks_frame: relm4::Controller<ClocksFrame>,
    vram_clocks_frame: relm4::Controller<ClocksFrame>,
    igpu_frame: relm4::Controller<IGpuFrame>,

    vf_curve_editor: relm4::Controller<VfCurveEditor>,
    fan_controls: gtk::Box,
}

#[derive(Debug)]
pub enum OcPageMsg {
    Update {
        update: PageUpdate,
        initial: bool,
    },
    ClocksTable {
        table: Option<ClocksTable>,
        vf_curve_is_configured: bool,
    },
    ProfileModesTable(Option<PowerProfileModesTable>),
    PowerStates {
        pstates: PowerStates,
        configured: bool,
    },
    PerformanceLevelChanged,
    SetPerformanceLevel(PerformanceLevel),
    SetPerformanceLevelApplied(PerformanceLevel),
    EnablePstateConfig,
    ShowPowerStates(ClockDomain),
    ShowVfCurveEditor,
    VfCurveEditingToggled(bool),
}

#[relm4::component(pub)]
impl relm4::Component for OcPage {
    type Init = BoolBinding;
    type Input = OcPageMsg;
    type Output = AppMsg;
    type CommandOutput = ();

    view! {
        gtk::Box {
            set_orientation: gtk::Orientation::Vertical,
            set_spacing: 3,
            set_margin_all: 3,

            gtk::Grid {
                set_hexpand: true,
                set_column_spacing: 6,
                set_row_spacing: 6,

                attach[0, 0, 1, 1] = &gtk::Box {
                    set_orientation: gtk::Orientation::Vertical,
                    set_hexpand: true,
                    set_spacing: 5,

                    gtk::Expander {
                        set_label: Some("GPU"),
                        set_expanded: true,
                        add_css_class: "ember-tuning-section",
                        model.gpu_clocks_frame.widget(),
                    },

                    gtk::Expander {
                        set_label: Some("VRAM"),
                        set_expanded: true,
                        add_css_class: "ember-tuning-section",
                        model.vram_clocks_frame.widget(),
                    },
                },
                attach[1, 0, 1, 1] = &gtk::Box {
                    set_orientation: gtk::Orientation::Vertical,
                    set_hexpand: true,
                    set_spacing: 5,

                    #[name = "fan_controls"]
                    gtk::Box {
                        set_orientation: gtk::Orientation::Vertical,
                        set_spacing: 6,
                    },

                    gtk::Expander {
                        set_label: Some("ENERGIA"),
                        set_expanded: true,
                        add_css_class: "ember-tuning-section",
                        model.power_frame.widget(),
                    },

                },
            },
        },
    }

    fn init(
        settings_changed: Self::Init,
        root: Self::Root,
        sender: ComponentSender<Self>,
    ) -> ComponentParts<Self> {
        let vf_curve_editing = BoolBinding::new(false);
        let gpu_clocks_frame = ClocksFrame::launch(ClocksFrameInit {
            domain: ClockDomain::Gpu,
            vf_curve_editing: vf_curve_editing.clone(),
            show_all_pstates: BoolBinding::new(false),
        })
        .forward(sender.input_sender(), |msg| msg);
        let vram_clocks_frame = ClocksFrame::launch(ClocksFrameInit {
            domain: ClockDomain::Vram,
            vf_curve_editing: BoolBinding::new(false),
            show_all_pstates: BoolBinding::new(false),
        })
        .forward(sender.input_sender(), |msg| msg);
        let power_states_dialog =
            PowerStatesDialog::launch_default().forward(sender.input_sender(), |msg| msg);
        let power_frame = PowerFrame::launch_default().forward(sender.input_sender(), |msg| msg);
        let igpu_frame = IGpuFrame::launch_default().forward(sender.input_sender(), |msg| msg);

        let vf_curve_editor = VfCurveEditor::detach(VfCurveEditorInit {
            global_settings_changed: settings_changed,
            allow_editing: vf_curve_editing,
        });

        let mut model = Self {
            device_info: None,
            power_frame,
            power_states_dialog,
            gpu_clocks_frame,
            vram_clocks_frame,
            igpu_frame,
            vf_curve_editor,
            fan_controls: gtk::Box::new(gtk::Orientation::Vertical, 6),
        };

        let widgets = view_output!();
        model.fan_controls = widgets.fan_controls.clone();

        ComponentParts { model, widgets }
    }

    fn update_with_view(
        &mut self,
        widgets: &mut Self::Widgets,
        msg: Self::Input,
        sender: ComponentSender<Self>,
        root: &Self::Root,
    ) {
        match msg {
            OcPageMsg::Update { update, initial } => match &update {
                PageUpdate::Stats(stats) => {
                    self.power_states_dialog
                        .emit(PowerStatesDialogMsg::Stats(stats.clone()));
                    self.gpu_clocks_frame
                        .emit(ClocksFrameMsg::Stats(stats.clone()));
                    self.vram_clocks_frame
                        .emit(ClocksFrameMsg::Stats(stats.clone()));

                    self.vf_curve_editor
                        .emit(VfCurveEditorMsg::Stats(stats.clone()));

                    if initial {
                        self.power_frame
                            .emit(PowerFrameMsg::PowerStats(stats.power.clone()));
                        self.power_frame.emit(PowerFrameMsg::Performance(
                            PerformanceFrameMsg::PerformanceLevel(stats.performance_level),
                        ));
                        self.power_frame.emit(PowerFrameMsg::Performance(
                            PerformanceFrameMsg::PowerMizerInfo {
                                active: stats.active_power_mizer_mode,
                                supported: stats.supported_power_mizer_modes.clone(),
                            },
                        ));
                    }
                }
                PageUpdate::Info(info) => {
                    let vram_clock_ratio = info.vram_clock_ratio();

                    self.device_info = Some(info.clone());
                    self.power_states_dialog
                        .emit(PowerStatesDialogMsg::VramClockRatio(vram_clock_ratio));
                    self.vram_clocks_frame
                        .emit(ClocksFrameMsg::VramRatio(vram_clock_ratio));

                    let uma_carveout = info
                        .drm_info
                        .as_ref()
                        .and_then(|info| info.amd_uma_carveout.clone());
                    self.igpu_frame
                        .emit(IGpuFrameMsg::UmaCarveout(uma_carveout));
                }
            },
            OcPageMsg::ClocksTable {
                table,
                vf_curve_is_configured,
            } => {
                let table = table.map(Arc::new);

                self.gpu_clocks_frame.emit(ClocksFrameMsg::Clocks {
                    table: table.clone(),
                    vf_curve_is_configured,
                });
                self.vram_clocks_frame.emit(ClocksFrameMsg::Clocks {
                    table: table.clone(),
                    vf_curve_is_configured,
                });
                self.vf_curve_editor
                    .emit(VfCurveEditorMsg::Clocks(table.clone()));
            }
            OcPageMsg::ProfileModesTable(modes_table) => {
                self.power_frame.emit(PowerFrameMsg::Performance(
                    PerformanceFrameMsg::PowerProfileModes(modes_table),
                ));
            }
            OcPageMsg::PowerStates {
                pstates,
                configured,
            } => {
                self.power_states_dialog
                    .emit(PowerStatesDialogMsg::PowerStates {
                        pstates: pstates.clone(),
                        configured,
                    });
                self.gpu_clocks_frame
                    .emit(ClocksFrameMsg::PowerStatesAvailable(
                        !pstates.core.is_empty(),
                    ));
                self.vram_clocks_frame
                    .emit(ClocksFrameMsg::PowerStatesAvailable(
                        !pstates.vram.is_empty(),
                    ));
                sender.input(OcPageMsg::PerformanceLevelChanged);
            }
            OcPageMsg::PerformanceLevelChanged => {
                let custom_pstates_configurable =
                    self.get_performance_level() == Some(PerformanceLevel::Manual);
                self.power_states_dialog
                    .emit(PowerStatesDialogMsg::Configurable(
                        custom_pstates_configurable,
                    ));

                self.power_states_dialog
                    .emit(PowerStatesDialogMsg::PerformanceLevel(
                        self.get_performance_level(),
                    ));
            }
            OcPageMsg::SetPerformanceLevel(level) => {
                self.power_frame.emit(PowerFrameMsg::Performance(
                    PerformanceFrameMsg::PerformanceLevel(Some(level)),
                ));
                APP_BROKER.send(AppMsg::SettingsChanged);
            }
            OcPageMsg::SetPerformanceLevelApplied(level) => {
                self.power_frame.emit(PowerFrameMsg::Performance(
                    PerformanceFrameMsg::PerformanceLevel(Some(level)),
                ));
            }
            OcPageMsg::EnablePstateConfig => {
                self.power_states_dialog
                    .emit(PowerStatesDialogMsg::EnableWithManualPerformanceLevel);
            }
            OcPageMsg::ShowPowerStates(domain) => {
                self.power_states_dialog.emit(PowerStatesDialogMsg::Show {
                    domain,
                    parent: root.clone().upcast(),
                });
            }
            OcPageMsg::ShowVfCurveEditor => {
                self.vf_curve_editor.emit(VfCurveEditorMsg::Show);
            }
            OcPageMsg::VfCurveEditingToggled(enabled) => {
                if enabled {
                    self.gpu_clocks_frame
                        .emit(ClocksFrameMsg::ResetGpuClockOffsets);
                } else {
                    self.vf_curve_editor.emit(VfCurveEditorMsg::ResetCurve);
                }
            }
        }

        self.update_view(widgets, sender);
    }
}

impl OcPage {
    pub fn append_fan_controls(&self, widget: &impl IsA<gtk::Widget>) {
        self.fan_controls.append(widget);
    }

    pub fn get_performance_level(&self) -> Option<PerformanceLevel> {
        self.power_frame.model().performance_level()
    }

    pub fn get_active_power_mizer_mode(&self) -> Option<PowerMizerMode> {
        self.power_frame.model().active_power_mizer_mode()
    }

    pub fn get_power_profile_mode(&self) -> Option<u16> {
        self.power_frame.model().power_profile_mode()
    }

    pub fn get_power_profile_mode_custom_heuristics(&self) -> Vec<Vec<Option<i32>>> {
        self.power_frame
            .model()
            .power_profile_mode_custom_heuristics()
    }

    pub fn get_power_cap(&self) -> Option<f64> {
        self.power_frame.model().get_user_cap()
    }

    pub fn apply_clocks_config(&self, config: &mut config::ClocksConfiguration) {
        let mut commands = self.gpu_clocks_frame.model().get_commands();
        commands.extend(self.vram_clocks_frame.model().get_commands());

        debug!("applying clocks commands {commands:#?}");

        for command in commands {
            config.apply_clocks_command(&command);
        }

        if !self.vf_curve_editor.model().is_empty() {
            config.nvidia_gpu_vf_curve = self.vf_curve_editor.model().get_configured_curve();
        }
    }

    pub fn get_enabled_power_states(&self) -> IndexMap<PowerLevelKind, Vec<u8>> {
        if self.get_performance_level() == Some(PerformanceLevel::Manual) {
            self.power_states_dialog.model().get_enabled_power_states()
        } else {
            IndexMap::new()
        }
    }

    pub fn get_uma_carveout(&self) -> Option<u32> {
        self.igpu_frame.model().get_uma_carveout()
    }
}
