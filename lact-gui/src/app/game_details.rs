use super::{
    gamescope_setup::{
        GameResolution, GamescopeBackend, GamescopeOptions, GamescopeProfile, GamescopeScaler,
        GamescopeWindowMode,
    },
    mangohud_setup::GameTarget,
};
use crate::{CONFIG, I18N};
use gtk::prelude::*;
use i18n_embed_fl::fl;
use std::{
    cell::{Cell, RefCell},
    collections::BTreeSet,
    path::Path,
    rc::Rc,
    sync::mpsc,
    time::Duration,
};

use super::optiscaler::OptiScalerSettings;

enum GameApplyMessage {
    Progress(String, Option<f64>),
    Finished(Result<String, String>),
}

enum SteamSessionMessage {
    Started,
    Finished(Result<i32, String>),
}

fn is_steam_flatpak_target(home: &Path, target: &GameTarget) -> bool {
    target.steam_app_id.as_deref().is_some_and(|app_id| {
        !app_id.is_empty() && app_id.bytes().all(|byte| byte.is_ascii_digit())
    }) && target
        .steam_root
        .as_ref()
        .is_some_and(|root| root.starts_with(home.join(".var/app/com.valvesoftware.Steam")))
}

fn launch_steam_session_async(
    button: &gtk::Button,
    status: &gtk::Label,
    target: GameTarget,
    profile: GamescopeProfile,
) {
    button.set_sensitive(false);
    status.set_label(&fl!(I18N, "game-gamescope-full-steam-preparing"));
    let button = button.clone();
    let status = status.clone();
    let (tx, rx) = mpsc::channel::<SteamSessionMessage>();
    std::thread::spawn(move || {
        let result = (|| -> Result<i32, String> {
            let home = std::env::var_os("HOME")
                .map(std::path::PathBuf::from)
                .ok_or_else(|| "HOME não está definido para a sessão Steam.".to_owned())?;
            let script = super::gamescope_setup::prepare_steam_session(&home)?;
            let app_id = target
                .steam_app_id
                .as_deref()
                .ok_or_else(|| "O jogo não tem um AppID Steam válido.".to_owned())?;
            let mut child =
                super::gamescope_setup::launch_steam_game_in_gamescope(&script, app_id, profile)?;
            let _ = tx.send(SteamSessionMessage::Started);
            let exit_status = child.wait().map_err(|error| {
                format!("Não foi possível aguardar a sessão Gamescope: {error}")
            })?;
            Ok(exit_status.code().unwrap_or(-1))
        })();
        let _ = tx.send(SteamSessionMessage::Finished(result));
    });
    gtk::glib::timeout_add_local(Duration::from_millis(100), move || match rx.try_recv() {
        Ok(SteamSessionMessage::Started) => {
            status.set_label(&fl!(I18N, "game-gamescope-full-steam-started"));
            gtk::glib::ControlFlow::Continue
        }
        Ok(SteamSessionMessage::Finished(Ok(code))) => {
            status.set_label(&fl!(I18N, "game-gamescope-full-steam-exited", code = code));
            button.set_sensitive(true);
            gtk::glib::ControlFlow::Break
        }
        Ok(SteamSessionMessage::Finished(Err(error))) => {
            status.set_label(&fl!(
                I18N,
                "game-gamescope-full-steam-failed",
                error = error
            ));
            button.set_sensitive(true);
            gtk::glib::ControlFlow::Break
        }
        Err(mpsc::TryRecvError::Empty) => gtk::glib::ControlFlow::Continue,
        Err(mpsc::TryRecvError::Disconnected) => {
            status.set_label(&fl!(I18N, "game-gamescope-full-steam-interrupted"));
            button.set_sensitive(true);
            gtk::glib::ControlFlow::Break
        }
    });
}

fn collect_apply_messages(
    receiver: &mpsc::Receiver<GameApplyMessage>,
) -> (Vec<GameApplyMessage>, bool) {
    let mut messages = Vec::new();
    loop {
        match receiver.try_recv() {
            Ok(message) => {
                let finished = matches!(&message, GameApplyMessage::Finished(_));
                messages.push(message);
                // Closing the sender after Finished is normal. Do not read it
                // again and replace the real result with Disconnected.
                if finished {
                    return (messages, true);
                }
            }
            Err(mpsc::TryRecvError::Empty) => return (messages, false),
            Err(mpsc::TryRecvError::Disconnected) => {
                messages.push(GameApplyMessage::Finished(Err(
                    "A operação foi interrompida antes de informar o resultado.".into(),
                )));
                return (messages, true);
            }
        }
    }
}

fn refresh_proton_variants_async(
    variants: &gtk::DropDown,
    version: &str,
    status: &gtk::Label,
    provider: super::proton_setup::ProtonProvider,
    pending: Rc<
        RefCell<
            Option<(
                super::proton_setup::ProtonProvider,
                String,
                super::proton_setup::ProtonVariant,
            )>,
        >,
    >,
    suppress: &Rc<Cell<bool>>,
    show_v3: bool,
) {
    variants.set_sensitive(false);
    variants.set_model(Some(&gtk::StringList::new(&["Buscando variações…"])));
    status.set_label("Verificando as arquiteturas publicadas para esta versão…");
    let version = version.to_owned();
    let variants_ui = variants.clone();
    let status_ui = status.clone();
    let pending_ui = pending.clone();
    let suppress_ui = suppress.clone();
    let (tx, rx) = mpsc::channel();
    let version_for_worker = version.clone();
    std::thread::spawn(move || {
        let _ = tx.send(super::proton_setup::list_variants(
            provider,
            &version_for_worker,
            show_v3,
        ));
    });
    gtk::glib::timeout_add_local(Duration::from_millis(100), move || match rx.try_recv() {
        Ok(Ok(available)) if !available.is_empty() => {
            let labels = available
                .iter()
                .map(|item| item.label())
                .collect::<Vec<_>>();
            variants_ui.set_model(Some(&gtk::StringList::new(&labels)));
            suppress_ui.set(true);
            variants_ui.set_selected(0);
            suppress_ui.set(false);
            variants_ui.set_sensitive(true);
            let selected_variant = available[0];
            *pending_ui.borrow_mut() = Some((provider, version.clone(), selected_variant));
            status_ui.set_label(&format!(
                "{} · {} selecionado. O download e a seleção na Steam serão feitos ao clicar em Aplicar mudanças.",
                version, selected_variant.label()
            ));
            super::page_navigation::set_game_apply_sensitive(true);
            gtk::glib::ControlFlow::Break
        }
        Ok(Ok(_)) => {
            variants_ui.set_model(Some(&gtk::StringList::new(&[
                "Nenhuma variação compatível",
            ])));
            status_ui
                .set_label("Esta versão não publicou um pacote x86_64 com checksum compatível.");
            gtk::glib::ControlFlow::Break
        }
        Ok(Err(error)) => {
            variants_ui.set_model(Some(&gtk::StringList::new(&["Variações indisponíveis"])));
            status_ui.set_label(&error);
            gtk::glib::ControlFlow::Break
        }
        Err(mpsc::TryRecvError::Empty) => gtk::glib::ControlFlow::Continue,
        Err(mpsc::TryRecvError::Disconnected) => {
            status_ui.set_label("Não foi possível consultar as variações desta versão.");
            gtk::glib::ControlFlow::Break
        }
    });
}

fn refresh_proton_versions_async(
    versions: &gtk::DropDown,
    status: &gtk::Label,
    provider: super::proton_setup::ProtonProvider,
    suppress_selection: &Rc<Cell<bool>>,
) {
    let versions = versions.clone();
    let status = status.clone();
    let suppress_selection = suppress_selection.clone();
    versions.set_sensitive(false);
    status.set_label("Buscando versões disponíveis do Proton…");
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(super::proton_setup::list_versions(provider));
    });
    gtk::glib::timeout_add_local(Duration::from_millis(100), move || match rx.try_recv() {
        Ok(Ok(tags)) if !tags.is_empty() => {
            let provider_for_rows = provider;
            let mut choices = vec!["Selecione uma versão…"];
            choices.extend(tags.iter().map(String::as_str));
            let model = gtk::StringList::new(&choices);
            versions.set_model(Some(&model));
            let list_factory = gtk::SignalListItemFactory::new();
            list_factory.connect_setup(|_, item| {
                let item = item.downcast_ref::<gtk::ListItem>().unwrap();
                let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
                row.set_margin_start(8);
                row.set_margin_end(8);
                row.set_margin_top(5);
                row.set_margin_bottom(5);
                let title = gtk::Label::new(None);
                title.set_halign(gtk::Align::Start);
                title.set_hexpand(true);
                title.add_css_class("heading");
                let badge = gtk::Label::new(None);
                badge.add_css_class("caption");
                badge.add_css_class("dim-label");
                row.append(&title);
                row.append(&badge);
                item.set_child(Some(&row));
            });
            list_factory.connect_bind(move |_, item| {
                let item = item.downcast_ref::<gtk::ListItem>().unwrap();
                let Some(entry) = item
                    .item()
                    .and_then(|item| item.downcast::<gtk::StringObject>().ok())
                else {
                    return;
                };
                let Some(row) = item
                    .child()
                    .and_then(|child| child.downcast::<gtk::Box>().ok())
                else {
                    return;
                };
                let Some(title) = row
                    .first_child()
                    .and_then(|child| child.downcast::<gtk::Label>().ok())
                else {
                    return;
                };
                let Some(badge) = title
                    .next_sibling()
                    .and_then(|child| child.downcast::<gtk::Label>().ok())
                else {
                    return;
                };
                title.set_label(&entry.string());
                badge.set_label(if entry.string() == "Selecione uma versão…" {
                    ""
                } else {
                    provider_for_rows.optiscaler_badge()
                });
            });
            versions.set_list_factory(Some(&list_factory));
            suppress_selection.set(true);
            versions.set_selected(0);
            suppress_selection.set(false);
            versions.set_sensitive(true);
            status.set_label(&format!(
                "{} versões {} para Linux x86_64 · {}. Escolha uma versão; o download será feito ao clicar em Aplicar mudanças.",
                tags.len(),
                provider.label(),
                provider.optiscaler_badge()
            ));
            gtk::glib::ControlFlow::Break
        }
        Ok(Ok(_)) => {
            versions.set_model(Some(&gtk::StringList::new(&["Nenhuma versão compatível"])));
            status.set_label(&format!(
                "{} não publicou uma versão x86_64 com checksum reconhecido. Tente outra distribuição Proton.",
                provider.label()
            ));
            gtk::glib::ControlFlow::Break
        }
        Ok(Err(error)) => {
            versions.set_model(Some(&gtk::StringList::new(&["Não foi possível carregar"])));
            status.set_label(&format!("Falha ao buscar versões Proton: {error}"));
            gtk::glib::ControlFlow::Break
        }
        Err(mpsc::TryRecvError::Empty) => gtk::glib::ControlFlow::Continue,
        Err(_) => {
            status.set_label("Falha ao buscar versões Proton.");
            gtk::glib::ControlFlow::Break
        }
    });
}

fn show_proton_catalog(
    parent: &gtk::Window,
    pending: Rc<
        RefCell<
            Option<(
                super::proton_setup::ProtonProvider,
                String,
                super::proton_setup::ProtonVariant,
            )>,
        >,
    >,
    game_status: gtk::Label,
) {
    use super::proton_setup::{ProtonProvider, ProtonVariant};

    let window = gtk::Window::builder()
        .title("Selecionar Proton")
        .transient_for(parent)
        .modal(true)
        .default_width(980)
        .default_height(760)
        .build();
    window.add_css_class("ember-proton-catalog");

    let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 14);
    body.set_margin_top(20);
    body.set_margin_bottom(16);
    body.set_margin_start(24);
    body.set_margin_end(24);
    let heading = gtk::Box::new(gtk::Orientation::Vertical, 5);
    heading.add_css_class("ember-proton-heading");
    let eyebrow = gtk::Label::new(Some("COMPATIBILIDADE STEAM"));
    eyebrow.set_halign(gtk::Align::Start);
    eyebrow.add_css_class("ember-section-title");
    heading.append(&eyebrow);
    let title = gtk::Label::new(Some("Escolher Proton"));
    title.set_halign(gtk::Align::Start);
    title.add_css_class("title-1");
    heading.append(&title);
    body.append(&heading);
    let description = gtk::Label::new(Some(
        "Escolha uma família e uma versão. O download e a seleção na Steam serão aplicados pelo botão Aplicar mudanças.",
    ));
    description.set_halign(gtk::Align::Start);
    description.set_wrap(true);
    description.add_css_class("ember-muted");
    body.append(&description);

    let variant_row = gtk::Box::new(gtk::Orientation::Horizontal, 14);
    variant_row.add_css_class("ember-proton-variant-toggle");
    let variant_text = gtk::Box::new(gtk::Orientation::Vertical, 3);
    variant_text.set_hexpand(true);
    let variant_title = gtk::Label::new(Some("Mostrar variantes x86_64_v3"));
    variant_title.set_halign(gtk::Align::Start);
    variant_title.add_css_class("heading");
    variant_text.append(&variant_title);
    let variant_help = gtk::Label::new(Some(
        "Pacotes V3 exigem uma CPU compatível com AVX2. A variante padrão permanece disponível.",
    ));
    variant_help.set_halign(gtk::Align::Start);
    variant_help.set_wrap(true);
    variant_help.add_css_class("ember-muted");
    variant_text.append(&variant_help);
    variant_row.append(&variant_text);
    let show_v3 = gtk::Switch::new();
    show_v3.set_valign(gtk::Align::Center);
    show_v3.set_tooltip_text(Some("Mostrar versões x86_64_v3 (AVX2)"));
    variant_row.append(&show_v3);
    body.append(&variant_row);

    let scroll = gtk::ScrolledWindow::new();
    scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroll.set_vexpand(true);
    let list = gtk::Box::new(gtk::Orientation::Vertical, 8);
    let show_v3_state = Rc::new(Cell::new(false));

    for provider in ProtonProvider::ALL {
        let expander = gtk::Expander::new(Some(provider.label()));
        expander.set_hexpand(true);
        expander.add_css_class("ember-proton-provider");
        let detail = gtk::Box::new(gtk::Orientation::Vertical, 10);
        detail.set_margin_start(14);
        detail.set_margin_end(14);
        detail.set_margin_top(8);
        detail.set_margin_bottom(12);

        let compatibility = gtk::Label::new(Some(provider.optiscaler_badge()));
        compatibility.set_halign(gtk::Align::Start);
        compatibility.add_css_class("ember-muted");
        detail.append(&compatibility);

        let versions = gtk::DropDown::from_strings(&["Expandir para carregar versões…"]);
        versions.set_sensitive(false);
        versions.set_hexpand(true);
        detail.append(&versions);
        let variants = gtk::DropDown::from_strings(&["Escolha uma versão primeiro"]);
        variants.set_sensitive(false);
        variants.set_hexpand(true);
        variants.set_tooltip_text(Some(
            "As variações disponíveis dependem do pacote e da compatibilidade da CPU.",
        ));
        detail.append(&variants);
        let status = gtk::Label::new(Some("Abra esta seção para consultar as versões."));
        status.set_halign(gtk::Align::Start);
        status.set_wrap(true);
        status.add_css_class("ember-muted");
        detail.append(&status);
        expander.set_child(Some(&detail));
        list.append(&expander);

        let versions_loaded = Rc::new(Cell::new(false));
        {
            let versions = versions.clone();
            let status = status.clone();
            let loaded = versions_loaded.clone();
            expander.connect_expanded_notify(move |expander| {
                if expander.is_expanded() && !loaded.replace(true) {
                    refresh_proton_versions_async(
                        &versions,
                        &status,
                        provider,
                        &Rc::new(Cell::new(false)),
                    );
                }
            });
        }

        let variant_suppressed = Rc::new(Cell::new(false));
        {
            let variants = variants.clone();
            let status = status.clone();
            let pending = pending.clone();
            let variant_suppressed = variant_suppressed.clone();
            let show_v3_state = show_v3_state.clone();
            versions.connect_selected_notify(move |dropdown| {
                let Some(version) = dropdown
                    .selected_item()
                    .and_then(|item| item.downcast::<gtk::StringObject>().ok())
                    .map(|item| item.string().to_string())
                    .filter(|version| super::proton_setup::valid_release_tag(version))
                else {
                    return;
                };
                pending.borrow_mut().take();
                refresh_proton_variants_async(
                    &variants,
                    &version,
                    &status,
                    provider,
                    pending.clone(),
                    &variant_suppressed,
                    show_v3_state.get(),
                );
            });
        }
        {
            let versions = versions.clone();
            let status = status.clone();
            let pending = pending.clone();
            let game_status = game_status.clone();
            let suppressed = variant_suppressed.clone();
            variants.connect_selected_notify(move |dropdown| {
                if suppressed.get() {
                    return;
                }
                let Some(version) = versions
                    .selected_item()
                    .and_then(|item| item.downcast::<gtk::StringObject>().ok())
                    .map(|item| item.string().to_string())
                    .filter(|version| super::proton_setup::valid_release_tag(version))
                else {
                    return;
                };
                let variant = ProtonVariant::from_index(dropdown.selected());
                *pending.borrow_mut() = Some((provider, version.clone(), variant));
                let message = format!(
                    "{} · {} selecionado; será instalado ao aplicar as mudanças.",
                    version,
                    variant.label()
                );
                status.set_label(&message);
                game_status.set_label(&message);
                super::page_navigation::set_game_apply_sensitive(true);
            });
        }
        {
            let variants = variants.clone();
            let versions = versions.clone();
            let status = status.clone();
            let pending = pending.clone();
            let suppressed = variant_suppressed.clone();
            let show_v3_state = show_v3_state.clone();
            show_v3.connect_state_set(move |_, enabled| {
                show_v3_state.set(enabled);
                if let Some(version) = versions
                    .selected_item()
                    .and_then(|item| item.downcast::<gtk::StringObject>().ok())
                    .map(|item| item.string().to_string())
                    .filter(|version| super::proton_setup::valid_release_tag(version))
                {
                    pending.borrow_mut().take();
                    refresh_proton_variants_async(
                        &variants,
                        &version,
                        &status,
                        provider,
                        pending.clone(),
                        &suppressed,
                        enabled,
                    );
                }
                gtk::glib::Propagation::Proceed
            });
        }
    }
    scroll.set_child(Some(&list));
    body.append(&scroll);
    content.append(&body);

    let footer = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    footer.add_css_class("ember-proton-footer");
    let footer_hint = gtk::Label::new(Some(
        "Baixar e aplicar a versão selecionada: Aplicar mudanças",
    ));
    footer_hint.set_halign(gtk::Align::Start);
    footer_hint.set_hexpand(true);
    footer_hint.add_css_class("ember-muted");
    footer.append(&footer_hint);
    let done = gtk::Button::with_label("Fechar");
    done.add_css_class("ember-proton-close");
    let window_for_done = window.clone();
    done.connect_clicked(move |_| window_for_done.close());
    footer.append(&done);
    content.append(&footer);
    window.set_child(Some(&content));
    window.present();
}

fn apply_preferences_async(
    _root: &gtk::Box,
    status: &gtk::Label,
    button: &gtk::Button,
    proton_button: &gtk::Button,
    proton_status: &gtk::Label,
    progress_bar: &gtk::ProgressBar,
    target: GameTarget,
    vars: Vec<(String, String)>,
    gamescope: Option<Option<GamescopeProfile>>,
    proton: Option<(
        super::proton_setup::ProtonProvider,
        String,
        super::proton_setup::ProtonVariant,
    )>,
    saturation_profile: Option<(String, Option<u8>)>,
    pending_proton: Rc<
        RefCell<
            Option<(
                super::proton_setup::ProtonProvider,
                String,
                super::proton_setup::ProtonVariant,
            )>,
        >,
    >,
) {
    let status = status.clone();
    let button = button.clone();
    let proton_button = proton_button.clone();
    let proton_status = proton_status.clone();
    let selected_proton_label = proton
        .as_ref()
        .map(|(provider, version, _)| format!("Proton: {} · {}", provider.label(), version));
    let proton_context = proton.as_ref().map(|(provider, version, variant)| {
        format!("{} · {} · {}", provider.label(), version, variant.label())
    });
    let selected_proton_description = proton_context.clone();
    let progress_bar = progress_bar.clone();
    let installing_proton = proton.is_some();
    let (tx, rx) = mpsc::channel::<GameApplyMessage>();
    std::thread::spawn(move || {
        let home = std::env::var_os("HOME")
            .map(std::path::PathBuf::from)
            .unwrap_or_default();
        let progress_tx = tx.clone();
        let result = (|| -> Result<String, String> {
            if target.steam_app_id.is_some() {
                let _ = progress_tx.send(GameApplyMessage::Progress(
                    "Fechando a Steam para aplicar as preferências…".to_owned(),
                    None,
                ));
                super::mangohud_setup::close_steam_for_profile_update(&target)
                    .map_err(|error| error.to_string())?;
            }
            let proton_summary = if let Some((provider, version, variant)) = proton {
                let _ = progress_tx.send(GameApplyMessage::Progress(
                    "Baixando e instalando Proton selecionado…".to_owned(),
                    Some(0.0),
                ));
                let progress_tx = progress_tx.clone();
                let progress = move |message: &str, fraction: Option<f64>| {
                    let _ =
                        progress_tx.send(GameApplyMessage::Progress(message.to_owned(), fraction));
                };
                let proton_result = super::proton_setup::install_version_for_game(
                    &home, &target, provider, &version, variant, &progress,
                )?;
                Some(proton_result)
            } else {
                None
            };
            if vars.iter().any(|(key, _)| key == "MANGOHUD") {
                let original = super::mangohud_setup::read_game_launch_preferences(&home, &target)
                    .map_err(|error| error.to_string())?;
                super::game_library::remember_automatic_measurement_originals(&target, &original);
            }
            let mut summary = super::mangohud_setup::apply_game_launch_preferences(
                &home, &target, &vars, gamescope,
            )
            .map_err(|error| match proton_summary.as_ref() {
                Some(_) => format!(
                    "Proton instalado e selecionado; falha ao aplicar as opções gráficas: {error}"
                ),
                None => error,
            })?;
            if let Some(proton_summary) = proton_summary {
                summary.push_str(" · ");
                summary.push_str(&proton_summary);
            }

            if let Some((app_id, saturation)) = saturation_profile {
                let mut profiles = CONFIG.read().game_saturation_profiles.clone();
                if let Some(saturation) = saturation {
                    profiles.insert(app_id.clone(), saturation);
                } else {
                    profiles.remove(&app_id);
                }
                let default = CONFIG.read().display_saturation;
                super::pages::display_controls::sync_gnome_saturation(default, &profiles).map_err(
                    |error| format!("não foi possível salvar o perfil de saturação: {error:#}"),
                )?;
                CONFIG
                    .write()
                    .edit(|config| config.game_saturation_profiles = profiles);
                summary.push_str(" · perfil de saturação salvo");
            }

            Ok(summary)
        })();
        if let Err(error) = &result {
            tracing::error!(
                game = %target.title,
                steam_app_id = ?target.steam_app_id,
                steam_root = ?target.steam_root,
                proton = ?proton_context,
                error = %error,
                "game preferences apply failed"
            );
        }
        let _ = tx.send(GameApplyMessage::Finished(result));
    });
    if installing_proton {
        progress_bar.set_visible(true);
        progress_bar.set_fraction(0.0);
        progress_bar.set_text(Some("Preparando…"));
    }
    gtk::glib::timeout_add_local(Duration::from_millis(75), move || {
        let (messages, finished) = collect_apply_messages(&rx);
        for message in messages {
            match message {
                GameApplyMessage::Progress(message, fraction) => {
                    status.set_label(&message);
                    if let Some(fraction) = fraction {
                        progress_bar.set_fraction(fraction.clamp(0.0, 1.0));
                        progress_bar
                            .set_text(Some(&format!("{}%", (fraction * 100.0).round() as u32)));
                    } else {
                        progress_bar.pulse();
                    }
                }
                GameApplyMessage::Finished(result) => {
                    match result {
                        Ok(message) => {
                            status.set_label(&message);
                            if installing_proton {
                                pending_proton.borrow_mut().take();
                                if let Some(description) = selected_proton_description.as_deref() {
                                    proton_status.set_label(&format!("{description} instalado e selecionado. Reabra a Steam para usar a ferramenta."));
                                }
                                if let Some(label) = selected_proton_label.as_deref() {
                                    proton_button.set_label(label);
                                    proton_button.set_tooltip_text(Some(&format!(
                                        "Proton atual deste jogo: {label}. Clique para trocar."
                                    )));
                                }
                            }
                        }
                        Err(error) => status.set_label(&format!("Falha ao aplicar: {error}")),
                    }
                    progress_bar.set_visible(false);
                    button.set_sensitive(true);
                    super::page_navigation::set_game_apply_sensitive(true);
                }
            }
        }
        if finished {
            gtk::glib::ControlFlow::Break
        } else {
            gtk::glib::ControlFlow::Continue
        }
    });
}

thread_local! {
    static GAME_PREFERENCES_APPLY_BUTTON: std::cell::RefCell<Option<gtk::Button>> = const { std::cell::RefCell::new(None) };
}

pub fn apply_game_preferences_if_open() {
    GAME_PREFERENCES_APPLY_BUTTON.with(|button| {
        if let Some(button) = button.borrow().as_ref() {
            button.emit_clicked();
        }
    });
}

pub fn show(name: &str, target: Option<GameTarget>, page_stack: &gtk::Stack) {
    let root = gtk::Box::new(gtk::Orientation::Vertical, 12);
    root.set_hexpand(true);
    root.set_margin_top(16);
    root.set_margin_bottom(16);
    root.set_margin_start(16);
    root.set_margin_end(16);

    let header = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    let back = gtk::Button::with_label("← Biblioteca");
    back.add_css_class("flat");
    let details_stack = page_stack.clone();
    back.connect_clicked(move |_| {
        super::page_navigation::set_game_details_open(false, false);
        details_stack.set_visible_child_name("library");
    });
    header.append(&back);
    let game_title = gtk::Label::new(Some(name));
    game_title.set_halign(gtk::Align::Start);
    game_title.set_hexpand(true);
    game_title.add_css_class("title-3");
    header.append(&game_title);
    root.append(&header);

    let settings_title = gtk::Label::new(Some(&fl!(I18N, "game-launch-preferences")));
    settings_title.set_halign(gtk::Align::Start);
    settings_title.add_css_class("ember-section-title");
    root.append(&settings_title);
    let controls = gtk::Grid::new();
    controls.set_column_spacing(18);
    controls.set_row_spacing(12);
    controls.set_column_homogeneous(true);
    controls.set_hexpand(true);
    controls.set_halign(gtk::Align::Fill);
    controls.add_css_class("ember-game-settings-grid");
    let graphics_panel = gtk::Box::new(gtk::Orientation::Vertical, 9);
    graphics_panel.set_hexpand(true);
    graphics_panel.set_valign(gtk::Align::Start);
    graphics_panel.add_css_class("ember-game-settings-panel");
    let display_panel = gtk::Box::new(gtk::Orientation::Vertical, 9);
    display_panel.set_hexpand(true);
    display_panel.set_valign(gtk::Align::Start);
    display_panel.add_css_class("ember-game-settings-panel");
    let graphics_heading = gtk::Label::new(Some(&fl!(I18N, "game-graphics")));
    graphics_heading.set_halign(gtk::Align::Start);
    graphics_heading.add_css_class("ember-game-settings-heading");
    graphics_panel.append(&graphics_heading);
    let display_heading = gtk::Label::new(Some(&fl!(I18N, "game-display-resolution")));
    display_heading.set_halign(gtk::Align::Start);
    display_heading.add_css_class("ember-game-settings-heading");
    display_panel.append(&display_heading);
    let fps_toggle = gtk::Switch::new();
    let fps_measurement = gtk::Switch::new();
    graphics_panel.append(&setting_row(
        &fl!(I18N, "fps-measurement"),
        include_bytes!("../../assets/setting-icons/fps.png"),
        &fps_measurement,
        &fl!(I18N, "fps-measurement-description"),
    ));
    let fps_value = gtk::SpinButton::with_range(30.0, 500.0, 1.0);
    fps_value.set_value(60.0);
    fps_value.set_sensitive(false);
    let fps_value_weak = fps_value.downgrade();
    fps_toggle.connect_active_notify(move |toggle| {
        if let Some(value) = fps_value_weak.upgrade() {
            value.set_sensitive(toggle.is_active());
        }
    });
    let fps_controls = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    fps_controls.append(&fps_value);
    fps_controls.append(&fps_toggle);
    graphics_panel.append(&setting_row(
        &fl!(I18N, "game-chill"),
        include_bytes!("../../assets/setting-icons/chill.png"),
        &fps_controls,
        &fl!(I18N, "game-chill-help"),
    ));
    let show_hud = gtk::Switch::new();
    let show_hud_weak = show_hud.downgrade();
    fps_measurement.connect_active_notify(move |toggle| {
        if let Some(show_hud) = show_hud_weak.upgrade() {
            show_hud.set_sensitive(toggle.is_active());
            if !toggle.is_active() {
                show_hud.set_active(false);
            }
        }
    });
    graphics_panel.append(&setting_row(
        "MangoHud",
        include_bytes!("../../assets/setting-icons/mangohud.png"),
        &show_hud,
        &fl!(I18N, "fps-measurement-overlay-help"),
    ));
    let hud_options = gtk::FlowBox::new();
    hud_options.set_selection_mode(gtk::SelectionMode::None);
    hud_options.set_max_children_per_line(4);
    hud_options.set_row_spacing(4);
    hud_options.set_column_spacing(10);
    hud_options.add_css_class("ember-mangohud-options");
    let hud_cpu = gtk::CheckButton::with_label("CPU");
    let hud_gpu = gtk::CheckButton::with_label("GPU");
    let hud_gpu_power = gtk::CheckButton::with_label("Potência GPU (W)");
    let hud_ram = gtk::CheckButton::with_label("RAM");
    let hud_vram = gtk::CheckButton::with_label("VRAM");
    let hud_cpu_temp = gtk::CheckButton::with_label("Temp. CPU");
    let hud_gpu_temp = gtk::CheckButton::with_label("Temp. GPU");
    let hud_cpu_clock = gtk::CheckButton::with_label("Clock CPU");
    let hud_gpu_clock = gtk::CheckButton::with_label("Clock GPU");
    let hud_vram_clock = gtk::CheckButton::with_label("Clock VRAM");
    let hud_frametime = gtk::CheckButton::with_label("Frametime");
    let hud_one_percent_low = gtk::CheckButton::with_label("1% low");
    for option in [
        &hud_cpu,
        &hud_gpu,
        &hud_gpu_power,
        &hud_ram,
        &hud_vram,
        &hud_cpu_temp,
        &hud_gpu_temp,
        &hud_cpu_clock,
        &hud_gpu_clock,
        &hud_vram_clock,
        &hud_frametime,
        &hud_one_percent_low,
    ] {
        hud_options.insert(option, -1);
    }
    hud_options.set_visible(false);
    graphics_panel.append(&hud_options);
    let hud_options_weak = hud_options.downgrade();
    show_hud.connect_active_notify(move |toggle| {
        if let Some(options) = hud_options_weak.upgrade() {
            options.set_visible(toggle.is_active());
        }
    });
    let sharpen = gtk::Switch::new();
    graphics_panel.append(&setting_row(
        &fl!(I18N, "game-sharpening"),
        include_bytes!("../../assets/setting-icons/sharpening.png"),
        &sharpen,
        &fl!(I18N, "game-sharpening-help"),
    ));
    let sharpness_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    sharpness_row.append(&setting_image(include_bytes!(
        "../../assets/setting-icons/sharpening.png"
    )));
    let sharpness_label = gtk::Label::new(Some("Intensidade do Sharpening CAS (%)"));
    sharpness_label.set_halign(gtk::Align::Start);
    let sharpness = gtk::Scale::with_range(gtk::Orientation::Horizontal, 1.0, 100.0, 1.0);
    sharpness.set_digits(0);
    sharpness.set_value(40.0);
    sharpness.set_draw_value(true);
    sharpness.set_hexpand(true);
    sharpness.set_sensitive(false);
    sharpness_row.append(&sharpness_label);
    sharpness_row.append(&sharpness);
    sharpness_row.add_css_class("ember-game-setting-row");
    sharpness_row.set_hexpand(true);
    sharpness_row.set_visible(false);
    graphics_panel.append(&sharpness_row);
    let sharpness_weak = sharpness.downgrade();
    let sharpness_row_weak = sharpness_row.downgrade();
    sharpen.connect_active_notify(move |toggle| {
        let active = toggle.is_active();
        if let Some(scale) = sharpness_weak.upgrade() {
            scale.set_sensitive(active);
        }
        if let Some(row) = sharpness_row_weak.upgrade() {
            row.set_visible(active);
        }
    });
    let antialiasing = gtk::DropDown::from_strings(&["Desativado", "FXAA", "SMAA"]);
    antialiasing.set_hexpand(false);
    antialiasing.set_halign(gtk::Align::End);
    antialiasing.set_width_request(130);
    antialiasing.add_css_class("ember-antialiasing-select");
    antialiasing.set_selected(0);
    let antialiasing_row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    antialiasing_row.set_hexpand(true);
    antialiasing_row.set_halign(gtk::Align::Fill);
    antialiasing_row.add_css_class("ember-game-setting-row");
    antialiasing_row.append(&setting_image(include_bytes!(
        "../../assets/setting-icons/antialiasing.png"
    )));
    let antialiasing_copy = gtk::Box::new(gtk::Orientation::Vertical, 3);
    antialiasing_copy.set_hexpand(true);
    let antialiasing_title = gtk::Label::new(Some("Antisserrilhado (vkBasalt)"));
    antialiasing_title.set_halign(gtk::Align::Start);
    antialiasing_title.add_css_class("ember-game-setting-title");
    antialiasing_copy.append(&antialiasing_title);
    let antialiasing_description = gtk::Label::new(Some("Antisserrilhado desativado."));
    antialiasing_description.set_halign(gtk::Align::Start);
    antialiasing_description.set_wrap(true);
    antialiasing_description.add_css_class("ember-muted");
    antialiasing_copy.append(&antialiasing_description);
    antialiasing_row.append(&antialiasing_copy);
    antialiasing.set_valign(gtk::Align::Center);
    antialiasing_row.append(&antialiasing);
    let antialiasing_description_weak = antialiasing_description.downgrade();
    antialiasing.connect_selected_notify(move |dropdown| {
        if let Some(description) = antialiasing_description_weak.upgrade() {
            let text = match dropdown.selected() {
                1 => "Suaviza bordas em uma etapa de pós-processamento.",
                2 => "Suaviza bordas analisando padrões e preservando detalhes.",
                _ => "Antisserrilhado desativado.",
            };
            description.set_label(text);
        }
    });
    graphics_panel.append(&antialiasing_row);
    let vsync = gtk::Switch::new();
    graphics_panel.append(&setting_row(
        &fl!(I18N, "game-vsync"),
        include_bytes!("../../assets/setting-icons/vsync.png"),
        &vsync,
        &fl!(I18N, "game-vsync-help"),
    ));
    let anti_lag = gtk::Switch::new();
    graphics_panel.append(&setting_row(
        "AMD Anti-Lag",
        include_bytes!("../../assets/setting-icons/anti-lag.png"),
        &anti_lag,
        "Reduz a latência em jogos compatíveis.",
    ));

    let resolution_model = gtk::StringList::new(&[
        "Mais FPS|FSR 1.0 · 50% da saída|960×540",
        "Equilibrado|FSR 1.0 · 67% da saída|1280×720",
        "Nativa|Sem upscaling|1920×1080",
        "Mais qualidade|Supersampling · 150%|2880×1620",
        "Qualidade máxima|Supersampling · 200%|3840×2160",
        "Personalizada|Escala manual|1920×1080",
    ]);
    let resolution_mode =
        gtk::DropDown::new(Some(resolution_model.clone()), None::<gtk::Expression>);
    resolution_mode.set_hexpand(false);
    resolution_mode.set_halign(gtk::Align::End);
    resolution_mode.set_width_request(260);
    resolution_mode.set_valign(gtk::Align::Center);
    resolution_mode.set_selected(2);
    resolution_mode.add_css_class("ember-resolution-dropdown");
    set_resolution_dropdown_factory(&resolution_mode);
    let gamescope_enabled = gtk::Switch::new();
    let mode_control = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    mode_control.set_hexpand(true);
    let resolution_control = gtk::Box::new(gtk::Orientation::Vertical, 4);
    resolution_control.set_hexpand(true);
    resolution_control.append(&resolution_mode);
    mode_control.append(&resolution_control);
    let gamescope_settings_button = gtk::Button::from_icon_name("preferences-system-symbolic");
    gamescope_settings_button
        .set_tooltip_text(Some(&fl!(I18N, "game-gamescope-settings-button")));
    gamescope_settings_button.add_css_class("ember-selector-action");
    gamescope_settings_button.set_valign(gtk::Align::Center);
    mode_control.append(&gamescope_settings_button);
    display_panel.append(&setting_row(
        "Upscaling / VSR",
        include_bytes!("../../assets/setting-icons/upscaling.png"),
        &mode_control,
        "Escolha entre desempenho e qualidade.",
    ));

    let vkbasalt_effects = Rc::new(RefCell::new(BTreeSet::<String>::new()));
    let vkbasalt_effects_row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    vkbasalt_effects_row.set_hexpand(true);
    vkbasalt_effects_row.add_css_class("ember-game-setting-row");
    vkbasalt_effects_row.append(&setting_image(include_bytes!(
        "../../assets/setting-icons/vkbasalt.png"
    )));
    let vkbasalt_effects_copy = gtk::Box::new(gtk::Orientation::Vertical, 3);
    vkbasalt_effects_copy.set_hexpand(true);
    let vkbasalt_effects_title = gtk::Label::new(Some(&fl!(I18N, "game-vkbasalt-effects")));
    vkbasalt_effects_title.set_halign(gtk::Align::Start);
    vkbasalt_effects_title.add_css_class("ember-game-setting-title");
    vkbasalt_effects_copy.append(&vkbasalt_effects_title);
    let vkbasalt_effects_summary = gtk::Label::new(Some("Nenhum efeito selecionado"));
    vkbasalt_effects_summary.set_halign(gtk::Align::Start);
    vkbasalt_effects_summary.add_css_class("ember-muted");
    vkbasalt_effects_copy.append(&vkbasalt_effects_summary);
    vkbasalt_effects_row.append(&vkbasalt_effects_copy);
    let vkbasalt_effects_button = gtk::Button::with_label("Selecionar");
    vkbasalt_effects_button.set_valign(gtk::Align::Center);
    vkbasalt_effects_button.add_css_class("ember-selector-action");
    vkbasalt_effects_button.set_sensitive(false);
    vkbasalt_effects_row.append(&vkbasalt_effects_button);
    display_panel.append(&vkbasalt_effects_row);
    {
        let selection = vkbasalt_effects.clone();
        let summary = vkbasalt_effects_summary.clone();
        let root = root.downgrade();
        vkbasalt_effects_button.connect_clicked(move |_| {
            let Some(root) = root.upgrade() else {
                return;
            };
            let Some(parent) = root
                .root()
                .and_then(|root| root.downcast::<gtk::Window>().ok())
            else {
                return;
            };
            show_vkbasalt_effect_selector(&parent, selection.clone(), summary.clone());
        });
    }

    let optiscaler_settings = Rc::new(RefCell::new(OptiScalerSettings::default()));
    let optiscaler_row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    optiscaler_row.set_hexpand(true);
    optiscaler_row.add_css_class("ember-game-setting-row");
    optiscaler_row.append(&setting_image(include_bytes!(
        "../../assets/setting-icons/optiscaler.png"
    )));
    let optiscaler_copy = gtk::Box::new(gtk::Orientation::Vertical, 3);
    optiscaler_copy.set_hexpand(true);
    let optiscaler_title = gtk::Label::new(Some(&fl!(I18N, "game-optiscaler")));
    optiscaler_title.set_halign(gtk::Align::Start);
    optiscaler_title.add_css_class("ember-game-setting-title");
    optiscaler_copy.append(&optiscaler_title);
    let optiscaler_summary = gtk::Label::new(Some("Desativado"));
    optiscaler_summary.set_halign(gtk::Align::Start);
    optiscaler_summary.add_css_class("ember-muted");
    optiscaler_copy.append(&optiscaler_summary);
    optiscaler_row.append(&optiscaler_copy);
    let optiscaler_button = gtk::Button::with_label("Configurar");
    optiscaler_button.set_valign(gtk::Align::Center);
    optiscaler_button.add_css_class("ember-selector-action");
    optiscaler_button.set_sensitive(false);
    optiscaler_row.append(&optiscaler_button);
    display_panel.append(&optiscaler_row);

    let proton_container = gtk::Box::new(gtk::Orientation::Vertical, 6);
    proton_container.set_hexpand(true);
    let proton_row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    proton_row.set_hexpand(true);
    proton_row.add_css_class("ember-game-setting-row");
    proton_row.add_css_class("ember-proton-manager");
    proton_row.append(&setting_image(include_bytes!(
        "../../assets/setting-icons/proton.png"
    )));
    let proton_copy = gtk::Box::new(gtk::Orientation::Vertical, 3);
    proton_copy.set_hexpand(true);
    let proton_title = gtk::Label::new(Some("Proton para este jogo"));
    proton_title.set_halign(gtk::Align::Start);
    proton_title.add_css_class("ember-game-setting-title");
    proton_copy.append(&proton_title);
    proton_row.append(&proton_copy);
    let proton_select_button = gtk::Button::with_label("Proton: carregando…");
    proton_select_button.set_valign(gtk::Align::Center);
    proton_select_button.set_halign(gtk::Align::End);
    proton_select_button.add_css_class("ember-selector-action");
    if let Some(label) = proton_select_button
        .child()
        .and_then(|child| child.downcast::<gtk::Label>().ok())
    {
        label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        label.set_max_width_chars(28);
    }
    proton_select_button.set_sensitive(
        target
            .as_ref()
            .is_some_and(|target| target.steam_app_id.is_some()),
    );
    if let Some(steam_target) = target
        .as_ref()
        .filter(|target| target.steam_app_id.is_some())
        .cloned()
    {
        let button = proton_select_button.clone();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let home = std::env::var_os("HOME")
                .map(std::path::PathBuf::from)
                .unwrap_or_default();
            let _ = tx.send(super::mangohud_setup::selected_steam_compat_tool(
                &home,
                &steam_target,
            ));
        });
        gtk::glib::timeout_add_local(Duration::from_millis(50), move || match rx.try_recv() {
            Ok(Ok(Some(tool))) => {
                button.set_label(&format!("Proton: {tool}"));
                button.set_tooltip_text(Some(&format!(
                    "Proton atual deste jogo: {tool}. Clique para trocar."
                )));
                gtk::glib::ControlFlow::Break
            }
            Ok(Ok(None)) => {
                button.set_label("Proton padrão Steam");
                button.set_tooltip_text(Some(
                    "Este jogo está usando a ferramenta padrão definida pela Steam. Clique para escolher outra.",
                ));
                gtk::glib::ControlFlow::Break
            }
            Ok(Err(error)) => {
                button.set_label("Proton Steam");
                button.set_tooltip_text(Some(&format!(
                    "Não foi possível ler a ferramenta atual: {error}"
                )));
                gtk::glib::ControlFlow::Break
            }
            Err(mpsc::TryRecvError::Empty) => gtk::glib::ControlFlow::Continue,
            Err(mpsc::TryRecvError::Disconnected) => {
                button.set_label("Proton Steam");
                gtk::glib::ControlFlow::Break
            }
        });
    }
    proton_row.append(&proton_select_button);
    proton_container.append(&proton_row);
    let pending_proton = Rc::new(RefCell::new(
        None::<(
            super::proton_setup::ProtonProvider,
            String,
            super::proton_setup::ProtonVariant,
        )>,
    ));
    let proton_progress = gtk::ProgressBar::new();
    proton_progress.set_show_text(true);
    proton_progress.set_visible(false);
    proton_progress.add_css_class("ember-proton-progress");
    proton_progress.set_margin_start(34);
    proton_container.append(&proton_progress);
    let proton_status = gtk::Label::new(Some(
        "Escolha uma versão; o download e a instalação ocorrem ao aplicar mudanças.",
    ));
    proton_status.set_halign(gtk::Align::Start);
    proton_status.set_wrap(true);
    proton_status.add_css_class("ember-muted");
    proton_status.set_visible(
        target
            .as_ref()
            .is_some_and(|target| target.steam_app_id.is_some()),
    );
    proton_copy.append(&proton_status);
    proton_container.set_visible(
        target
            .as_ref()
            .is_some_and(|target| target.steam_app_id.is_some()),
    );
    display_panel.append(&proton_container);
    let mut saturation_profile_controls = None;
    if let Some(app_id) = target
        .as_ref()
        .and_then(|target| target.steam_app_id.as_ref())
        .filter(|app_id| app_id.bytes().all(|byte| byte.is_ascii_digit()))
    {
        let profile = gtk::Box::new(gtk::Orientation::Vertical, 8);
        profile.add_css_class("ember-game-setting-row");
        let header = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        header.append(&setting_image(include_bytes!(
            "../../assets/setting-icons/upscaling.png"
        )));
        let copy = gtk::Box::new(gtk::Orientation::Vertical, 3);
        copy.set_hexpand(true);
        let profile_title = gtk::Label::new(Some(&fl!(I18N, "game-saturation-profile")));
        profile_title.set_halign(gtk::Align::Start);
        profile_title.add_css_class("ember-game-setting-title");
        copy.append(&profile_title);
        let profile_help = gtk::Label::new(Some(&fl!(I18N, "game-saturation-profile-help")));
        profile_help.set_halign(gtk::Align::Start);
        profile_help.set_wrap(true);
        profile_help.add_css_class("ember-muted");
        copy.append(&profile_help);
        header.append(&copy);
        let enabled = gtk::Switch::new();
        enabled.set_valign(gtk::Align::Center);
        let current = CONFIG.read().game_saturation_profiles.get(app_id).copied();
        enabled.set_active(current.is_some());
        header.append(&enabled);
        profile.append(&header);
        let controls = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        controls.set_margin_start(34);
        let value = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 200.0, 1.0);
        value.set_hexpand(true);
        value.set_draw_value(true);
        value.set_digits(0);
        value.set_value(f64::from(current.unwrap_or(100)));
        value.set_sensitive(current.is_some());
        controls.append(&value);
        profile.append(&controls);
        let status = gtk::Label::new(Some(
            "As alterações do perfil serão salvas ao clicar em Aplicar mudanças.",
        ));
        status.set_halign(gtk::Align::Start);
        status.set_wrap(true);
        status.add_css_class("ember-muted");
        status.set_margin_start(34);
        profile.append(&status);
        let value_weak = value.downgrade();
        let status_for_toggle = status.clone();
        enabled.connect_active_notify(move |enabled| {
            if let Some(value) = value_weak.upgrade() {
                value.set_sensitive(enabled.is_active());
            }
            status_for_toggle
                .set_label("Alteração pendente. Clique em Aplicar mudanças para salvar o perfil.");
            super::page_navigation::set_game_apply_sensitive(true);
        });
        let status_for_value = status.clone();
        value.connect_value_changed(move |_| {
            status_for_value
                .set_label("Alteração pendente. Clique em Aplicar mudanças para salvar o perfil.");
            super::page_navigation::set_game_apply_sensitive(true);
        });
        saturation_profile_controls = Some((app_id.clone(), enabled.clone(), value.clone()));
        display_panel.append(&profile);
    }
    {
        let status = proton_status.clone();
        let pending = pending_proton.clone();
        let root = root.downgrade();
        proton_select_button.connect_clicked(move |_| {
            let Some(root) = root.upgrade() else {
                return;
            };
            let Some(parent) = root
                .root()
                .and_then(|root| root.downcast::<gtk::Window>().ok())
            else {
                return;
            };
            show_proton_catalog(&parent, pending.clone(), status.clone());
        });
    }
    {
        let settings = optiscaler_settings.clone();
        let summary = optiscaler_summary.clone();
        let config_target = target.clone();
        let root = root.downgrade();
        optiscaler_button.connect_clicked(move |_| {
            let Some(root) = root.upgrade() else {
                return;
            };
            let Some(parent) = root
                .root()
                .and_then(|root| root.downcast::<gtk::Window>().ok())
            else {
                return;
            };
            if let Some(target) = config_target.clone() {
                show_optiscaler_config(&parent, settings.clone(), summary.clone(), target);
            }
        });
    }

    let display = gtk::gdk::Display::default();
    let output_monitor = display.as_ref().and_then(|display| {
        let window_monitor = page_stack
            .native()
            .and_then(|native| native.surface())
            .and_then(|surface| display.monitor_at_surface(&surface));
        window_monitor.or_else(|| {
            display
                .monitors()
                .item(0)
                .and_then(|item| item.downcast::<gtk::gdk::Monitor>().ok())
        })
    });
    let monitor_scale = output_monitor
        .as_ref()
        .map(|monitor| monitor.scale())
        .unwrap_or(1.0);
    let output_name = output_monitor
        .as_ref()
        .and_then(|monitor| monitor.connector())
        .map(|connector| connector.to_string())
        .unwrap_or_else(|| fl!(I18N, "game-gamescope-monitor-detected"));
    let (screen_width, screen_height) = output_monitor
        .as_ref()
        .and_then(|monitor| {
            let geometry = monitor.geometry();
            monitor_pixel_dimensions(geometry.width(), geometry.height(), monitor_scale)
        })
        .filter(|(width, height)| *width >= 320 && *height >= 320)
        .unwrap_or((1920, 1080));
    let native_resolution = (screen_width, screen_height);
    let selected_monitor_index = display.as_ref().and_then(|display| {
        let monitors = display.monitors();
        (0..monitors.n_items()).find_map(|index| {
            let monitor = monitors
                .item(index)
                .and_then(|item| item.downcast::<gtk::gdk::Monitor>().ok())?;
            let same = output_monitor
                .as_ref()
                .is_some_and(|output| output.connector() == monitor.connector());
            same.then_some(index)
        })
    });
    let output_width = gtk::SpinButton::with_range(320.0, 16384.0, 1.0);
    let output_height = gtk::SpinButton::with_range(320.0, 16384.0, 1.0);
    output_width.set_value(f64::from(screen_width));
    output_height.set_value(f64::from(screen_height));

    let gamescope_options_panel = gtk::Box::new(gtk::Orientation::Vertical, 9);
    gamescope_options_panel.set_hexpand(true);
    gamescope_options_panel.add_css_class("ember-game-settings-panel");

    let render_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    render_row.append(&setting_icon("view-fullscreen-symbolic"));
    render_row.append(&gtk::Label::new(Some(&fl!(
        I18N,
        "game-gamescope-render-resolution"
    ))));
    let render_width = gtk::SpinButton::with_range(320.0, 16384.0, 1.0);
    let render_height = gtk::SpinButton::with_range(320.0, 16384.0, 1.0);
    render_width.set_value(f64::from(screen_width));
    render_height.set_value(f64::from(screen_height));
    render_row.append(&render_width);
    render_row.append(&gtk::Label::new(Some("×")));
    render_row.append(&render_height);
    render_row.add_css_class("ember-game-setting-row");
    render_row.set_hexpand(true);
    gamescope_options_panel.append(&render_row);
    render_row.set_visible(false);
    let output_info = gtk::Label::new(Some(&fl!(
        I18N,
        "game-gamescope-output-info",
        name = output_name,
        width = screen_width,
        height = screen_height,
        scale = format!("{monitor_scale:.2}")
    )));
    output_info.set_halign(gtk::Align::Start);
    output_info.set_wrap(true);
    output_info.add_css_class("ember-muted");
    gamescope_options_panel.append(&output_info);
    output_info.set_visible(false);
    let update_output = gtk::Button::with_label(&fl!(I18N, "game-gamescope-update-output"));
    update_output.add_css_class("ember-selector-action");
    update_output.set_halign(gtk::Align::Start);
    update_output.set_visible(false);
    gamescope_options_panel.append(&update_output);
    {
        let mode = resolution_mode.clone();
        let (game_w, game_h) = (render_width.clone(), render_height.clone());
        let (out_w, out_h) = (output_width.clone(), output_height.clone());
        let game_row = render_row.clone();
        let output_info = output_info.clone();
        let preset_model = resolution_model.clone();
        let native_resolution = native_resolution;
        let gamescope_enabled = gamescope_enabled.clone();
        resolution_mode.connect_selected_notify(move |_| {
            update_resolution_preset_labels(
                &preset_model,
                &out_w,
                &out_h,
                &game_w,
                &game_h,
                native_resolution,
            );
            update_resolution_controls(
                &mode,
                &game_w,
                &game_h,
                &out_w,
                &out_h,
                &game_row,
                native_resolution,
            );
            if resolution_mode_id(mode.selected()) != Some("native") {
                gamescope_enabled.set_active(true);
            }
            output_info.set_visible(resolution_mode_id(mode.selected()) != Some("native"));
            update_resolution_preset_labels(
                &preset_model,
                &out_w,
                &out_h,
                &game_w,
                &game_h,
                native_resolution,
            );
        });
    }
    for render in [&render_width, &render_height] {
        let (game_w, game_h) = (render_width.clone(), render_height.clone());
        let (out_w, out_h) = (output_width.clone(), output_height.clone());
        let preset_model = resolution_model.clone();
        let native_resolution = native_resolution;
        render.connect_value_changed(move |_| {
            update_resolution_preset_labels(
                &preset_model,
                &out_w,
                &out_h,
                &game_w,
                &game_h,
                native_resolution,
            );
        });
    }
    update_resolution_controls(
        &resolution_mode,
        &render_width,
        &render_height,
        &output_width,
        &output_height,
        &render_row,
        native_resolution,
    );
    output_info.set_visible(resolution_mode_id(resolution_mode.selected()) != Some("native"));
    update_resolution_preset_labels(
        &resolution_model,
        &output_width,
        &output_height,
        &render_width,
        &render_height,
        native_resolution,
    );

    let gamescope_heading = gtk::Label::new(Some(&fl!(I18N, "game-gamescope-heading")));
    gamescope_heading.set_halign(gtk::Align::Start);
    gamescope_heading.add_css_class("ember-game-settings-heading");
    gamescope_options_panel.append(&gamescope_heading);
    gamescope_options_panel.append(&setting_row(
        &fl!(I18N, "game-gamescope-enabled"),
        include_bytes!("../../assets/setting-icons/upscaling.png"),
        &gamescope_enabled,
        &fl!(I18N, "game-gamescope-enabled-help"),
    ));

    let window_mode = gtk::DropDown::new(
        Some(gtk::StringList::new(&[
            &fl!(I18N, "game-gamescope-window-fullscreen"),
            &fl!(I18N, "game-gamescope-window-borderless"),
            &fl!(I18N, "game-gamescope-windowed"),
        ])),
        None::<gtk::Expression>,
    );
    window_mode.set_selected(0);
    window_mode.set_width_request(190);
    gamescope_options_panel.append(&setting_row(
        &fl!(I18N, "game-gamescope-window-mode"),
        include_bytes!("../../assets/setting-icons/upscaling.png"),
        &window_mode,
        &fl!(I18N, "game-gamescope-window-mode-help"),
    ));

    let backend = gtk::DropDown::new(
        Some(gtk::StringList::new(&[
            &fl!(I18N, "game-gamescope-backend-auto"),
            &fl!(I18N, "game-gamescope-backend-wayland"),
            &fl!(I18N, "game-gamescope-backend-sdl"),
        ])),
        None::<gtk::Expression>,
    );
    backend.set_selected(0);
    backend.set_width_request(190);
    gamescope_options_panel.append(&setting_row(
        &fl!(I18N, "game-gamescope-backend"),
        include_bytes!("../../assets/setting-icons/upscaling.png"),
        &backend,
        &fl!(I18N, "game-gamescope-backend-help"),
    ));

    let grab_cursor = gtk::Switch::new();
    grab_cursor.set_active(false);
    gamescope_options_panel.append(&setting_row(
        &fl!(I18N, "game-gamescope-grab-cursor"),
        include_bytes!("../../assets/setting-icons/vsync.png"),
        &grab_cursor,
        &fl!(I18N, "game-gamescope-grab-cursor-help"),
    ));

    let mut monitor_labels = vec![fl!(I18N, "game-gamescope-monitor-auto")];
    if let Some(display) = display.as_ref() {
        let monitors = display.monitors();
        for index in 0..monitors.n_items() {
            if let Some(monitor) = monitors
                .item(index)
                .and_then(|item| item.downcast::<gtk::gdk::Monitor>().ok())
            {
                let name = monitor
                    .connector()
                    .map(|name| name.to_string())
                    .unwrap_or_else(|| {
                        fl!(
                            I18N,
                            "game-gamescope-monitor-number",
                            number = (index + 1).to_string()
                        )
                    });
                let geometry = monitor.geometry();
                monitor_labels.push(fl!(
                    I18N,
                    "game-gamescope-monitor-item",
                    name = name,
                    width = geometry.width(),
                    height = geometry.height()
                ));
            }
        }
    }
    let monitor_label_refs: Vec<&str> = monitor_labels.iter().map(String::as_str).collect();
    let output_monitor_dropdown = gtk::DropDown::new(
        Some(gtk::StringList::new(&monitor_label_refs)),
        None::<gtk::Expression>,
    );
    output_monitor_dropdown.set_selected(selected_monitor_index.map_or(0, |index| index + 1));
    output_monitor_dropdown.set_width_request(230);
    gamescope_options_panel.append(&setting_row(
        &fl!(I18N, "game-gamescope-monitor"),
        include_bytes!("../../assets/setting-icons/upscaling.png"),
        &output_monitor_dropdown,
        &fl!(I18N, "game-gamescope-monitor-help"),
    ));

    let force_windows_fullscreen = gtk::Switch::new();
    gamescope_options_panel.append(&setting_row(
        &fl!(I18N, "game-gamescope-force-window-fullscreen"),
        include_bytes!("../../assets/setting-icons/upscaling.png"),
        &force_windows_fullscreen,
        &fl!(I18N, "game-gamescope-force-window-fullscreen-help"),
    ));

    let scaler = gtk::DropDown::new(
        Some(gtk::StringList::new(&[
            &fl!(I18N, "game-gamescope-scaler-auto"),
            &fl!(I18N, "game-gamescope-scaler-fit"),
            &fl!(I18N, "game-gamescope-scaler-fill"),
            &fl!(I18N, "game-gamescope-scaler-stretch"),
            &fl!(I18N, "game-gamescope-scaler-integer"),
        ])),
        None::<gtk::Expression>,
    );
    scaler.set_selected(0);
    scaler.set_width_request(190);
    gamescope_options_panel.append(&setting_row(
        &fl!(I18N, "game-gamescope-scaler"),
        include_bytes!("../../assets/setting-icons/upscaling.png"),
        &scaler,
        &fl!(I18N, "game-gamescope-scaler-help"),
    ));

    let resolve_output_auto = gtk::Switch::new();
    resolve_output_auto.set_active(true);
    gamescope_options_panel.append(&setting_row(
        &fl!(I18N, "game-gamescope-output-auto"),
        include_bytes!("../../assets/setting-icons/upscaling.png"),
        &resolve_output_auto,
        &fl!(I18N, "game-gamescope-output-auto-help"),
    ));
    {
        let width = output_width.clone();
        let height = output_height.clone();
        let auto = resolve_output_auto.clone();
        let label = output_info.clone();
        let button = update_output.clone();
        update_output.connect_clicked(move |_| {
            width.set_value(f64::from(native_resolution.0));
            height.set_value(f64::from(native_resolution.1));
            auto.set_active(true);
            label.set_label(&fl!(
                I18N,
                "game-gamescope-output-updated",
                width = native_resolution.0,
                height = native_resolution.1
            ));
            button.set_visible(false);
            super::page_navigation::set_game_apply_sensitive(true);
        });
    }

    let grab_keyboard = gtk::Switch::new();
    gamescope_options_panel.append(&setting_row(
        &fl!(I18N, "game-gamescope-grab-keyboard"),
        include_bytes!("../../assets/setting-icons/vsync.png"),
        &grab_keyboard,
        &fl!(I18N, "game-gamescope-grab-keyboard-help"),
    ));

    let refresh_rate = gtk::DropDown::new(
        Some(gtk::StringList::new(&[
            &fl!(I18N, "game-gamescope-refresh-auto"),
            "60 Hz",
            "120 Hz",
            "144 Hz",
            "165 Hz",
            "240 Hz",
        ])),
        None::<gtk::Expression>,
    );
    refresh_rate.set_selected(0);
    refresh_rate.set_width_request(190);
    gamescope_options_panel.append(&setting_row(
        &fl!(I18N, "game-gamescope-refresh"),
        include_bytes!("../../assets/setting-icons/upscaling.png"),
        &refresh_rate,
        &fl!(I18N, "game-gamescope-refresh-help"),
    ));

    let adaptive_sync = gtk::Switch::new();
    gamescope_options_panel.append(&setting_row(
        &fl!(I18N, "game-gamescope-adaptive-sync"),
        include_bytes!("../../assets/setting-icons/vsync.png"),
        &adaptive_sync,
        &fl!(I18N, "game-gamescope-adaptive-sync-help"),
    ));

    let home_for_session = std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_default();
    let steam_session_button = target
        .clone()
        .filter(|target| is_steam_flatpak_target(&home_for_session, target))
        .map(|session_target| {
            let session_heading =
                gtk::Label::new(Some(&fl!(I18N, "game-gamescope-full-steam-heading")));
            session_heading.set_halign(gtk::Align::Start);
            session_heading.add_css_class("ember-game-settings-heading");
            gamescope_options_panel.append(&session_heading);

            let session_button =
                gtk::Button::with_label(&fl!(I18N, "game-gamescope-full-steam-launch"));
            session_button.add_css_class("ember-selector-action");
            session_button.set_sensitive(false);
            gamescope_options_panel.append(&setting_row(
                &fl!(I18N, "game-gamescope-full-steam-action"),
                include_bytes!("../../assets/setting-icons/upscaling.png"),
                &session_button,
                &fl!(I18N, "game-gamescope-full-steam-help"),
            ));
            let session_status =
                gtk::Label::new(Some(&fl!(I18N, "game-gamescope-full-steam-idle")));
            session_status.set_halign(gtk::Align::Start);
            session_status.set_wrap(true);
            session_status.add_css_class("ember-muted");
            gamescope_options_panel.append(&session_status);

            let target_for_session = session_target;
            let mode = resolution_mode.clone();
            let render_width = render_width.clone();
            let render_height = render_height.clone();
            let output_width = output_width.clone();
            let output_height = output_height.clone();
            let window_mode = window_mode.clone();
            let backend = backend.clone();
            let grab_cursor = grab_cursor.clone();
            let grab_keyboard = grab_keyboard.clone();
            let force_fullscreen = force_windows_fullscreen.clone();
            let scaler = scaler.clone();
            let display_index = output_monitor_dropdown.clone();
            let refresh_rate = refresh_rate.clone();
            let adaptive_sync = adaptive_sync.clone();
            let output_auto = resolve_output_auto.clone();
            let status = session_status.clone();
            session_button.connect_clicked(move |button| {
                let output_width = output_width.value_as_int().max(320) as u32;
                let output_height = output_height.value_as_int().max(320) as u32;
                let native = resolution_mode_id(mode.selected()) == Some("native");
                let resolution = GameResolution {
                    game_width: if native {
                        output_width
                    } else {
                        render_width.value_as_int().max(320) as u32
                    },
                    game_height: if native {
                        output_height
                    } else {
                        render_height.value_as_int().max(320) as u32
                    },
                    output_width,
                    output_height,
                };
                let options = GamescopeOptions {
                    backend: match backend.selected() {
                        1 => GamescopeBackend::Wayland,
                        2 => GamescopeBackend::Sdl,
                        _ => GamescopeBackend::Auto,
                    },
                    window_mode: match window_mode.selected() {
                        1 => GamescopeWindowMode::Borderless,
                        2 => GamescopeWindowMode::Windowed,
                        _ => GamescopeWindowMode::Fullscreen,
                    },
                    force_grab_cursor: grab_cursor.is_active(),
                    grab_keyboard: grab_keyboard.is_active(),
                    force_windows_fullscreen: force_fullscreen.is_active(),
                    scaler: match scaler.selected() {
                        1 => GamescopeScaler::Fit,
                        2 => GamescopeScaler::Fill,
                        3 => GamescopeScaler::Stretch,
                        4 => GamescopeScaler::Integer,
                        _ => GamescopeScaler::Auto,
                    },
                    display_index: if display_index.selected() == 0 {
                        None
                    } else {
                        Some(display_index.selected() - 1)
                    },
                    refresh_rate: match refresh_rate.selected() {
                        1 => Some(60),
                        2 => Some(120),
                        3 => Some(144),
                        4 => Some(165),
                        5 => Some(240),
                        _ => None,
                    },
                    adaptive_sync: adaptive_sync.is_active(),
                };
                let profile = GamescopeProfile {
                    resolution,
                    options,
                    output_auto: output_auto.is_active(),
                };
                match profile.validate() {
                    Ok(profile) => launch_steam_session_async(
                        button,
                        &status,
                        target_for_session.clone(),
                        profile,
                    ),
                    Err(error) => status.set_label(&error),
                }
            });
            session_button
        });

    for dropdown in [
        &window_mode,
        &backend,
        &output_monitor_dropdown,
        &scaler,
        &refresh_rate,
    ] {
        dropdown.connect_selected_notify(|_| {
            super::page_navigation::set_game_apply_sensitive(true);
        });
    }
    for switch in [
        &gamescope_enabled,
        &grab_cursor,
        &force_windows_fullscreen,
        &resolve_output_auto,
        &grab_keyboard,
        &adaptive_sync,
    ] {
        switch.connect_active_notify(|_| {
            super::page_navigation::set_game_apply_sensitive(true);
        });
    }
    {
        let options_panel = gamescope_options_panel.clone();
        let root = root.downgrade();
        let settings_window = Rc::new(RefCell::new(None::<gtk::Window>));
        gamescope_settings_button.connect_clicked(move |_| {
            let Some(root) = root.upgrade() else {
                return;
            };
            let Some(parent) = root
                .root()
                .and_then(|root| root.downcast::<gtk::Window>().ok())
            else {
                return;
            };
            if let Some(window) = settings_window.borrow().as_ref() {
                window.present();
                return;
            }
            let window = show_gamescope_settings(&parent, options_panel.clone());
            *settings_window.borrow_mut() = Some(window.clone());
            window.present();
        });
    }
    controls.attach(&graphics_panel, 0, 0, 1, 1);
    controls.attach(&display_panel, 1, 0, 1, 1);
    root.append(&controls);

    let apply = gtk::Button::new();
    apply.set_sensitive(false);
    GAME_PREFERENCES_APPLY_BUTTON.with(|button| *button.borrow_mut() = Some(apply.clone()));
    super::page_navigation::set_game_details_open(target.is_some(), false);
    let apply_status = gtk::Label::new(Some(if target.is_some() {
        "Lendo as preferências atuais do launcher…"
    } else {
        "Este jogo não tem um identificador Steam/Heroic compatível para aplicar opções de lançamento."
    }));
    apply_status.set_halign(gtk::Align::Start);
    apply_status.set_wrap(true);
    apply_status.add_css_class("ember-muted");
    root.append(&apply_status);

    if let Some(target) = target.clone() {
        fps_toggle.set_sensitive(false);
        fps_measurement.set_sensitive(false);
        fps_value.set_sensitive(false);
        show_hud.set_sensitive(false);
        sharpen.set_sensitive(false);
        sharpness.set_sensitive(false);
        antialiasing.set_sensitive(false);
        vkbasalt_effects_button.set_sensitive(false);
        optiscaler_button.set_sensitive(false);
        vsync.set_sensitive(false);
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let home = std::env::var_os("HOME")
                .map(std::path::PathBuf::from)
                .unwrap_or_default();
            let preferences = super::mangohud_setup::read_game_launch_preferences(&home, &target)
                .and_then(|preferences| {
                    let sharpness =
                        super::mangohud_setup::read_game_vkbasalt_sharpness(&preferences)?;
                    let antialiasing =
                        super::mangohud_setup::read_game_vkbasalt_antialiasing(&preferences)?;
                    let sharpening =
                        super::mangohud_setup::read_game_vkbasalt_has_cas(&preferences)?;
                    let effects = super::mangohud_setup::read_game_vkbasalt_effects(&preferences)?;
                    let mut optiscaler = OptiScalerSettings::from_preferences(&preferences);
                    optiscaler.runtime =
                        super::mangohud_setup::read_optiscaler_runtime(&home, &target);
                    Ok((
                        preferences,
                        sharpness,
                        sharpening,
                        antialiasing,
                        effects,
                        optiscaler,
                    ))
                });
            let _ = tx.send(preferences);
        });
        let status = apply_status.clone();
        let button = apply.clone();
        let fps_toggle_load = fps_toggle.clone();
        let fps_value_load = fps_value.clone();
        let show_hud_load = show_hud.clone();
        let fps_measurement_load = fps_measurement.clone();
        let hud_cpu_load = hud_cpu.clone();
        let hud_gpu_load = hud_gpu.clone();
        let hud_gpu_power_load = hud_gpu_power.clone();
        let hud_ram_load = hud_ram.clone();
        let hud_vram_load = hud_vram.clone();
        let hud_cpu_temp_load = hud_cpu_temp.clone();
        let hud_gpu_temp_load = hud_gpu_temp.clone();
        let hud_cpu_clock_load = hud_cpu_clock.clone();
        let hud_gpu_clock_load = hud_gpu_clock.clone();
        let hud_vram_clock_load = hud_vram_clock.clone();
        let hud_frametime_load = hud_frametime.clone();
        let hud_one_percent_low_load = hud_one_percent_low.clone();
        let sharpen_load = sharpen.clone();
        let sharpness_load = sharpness.clone();
        let antialiasing_load = antialiasing.clone();
        let vkbasalt_effects_load = vkbasalt_effects.clone();
        let vkbasalt_effects_summary_load = vkbasalt_effects_summary.clone();
        let vkbasalt_effects_button_load = vkbasalt_effects_button.clone();
        let optiscaler_settings_load = optiscaler_settings.clone();
        let optiscaler_summary_load = optiscaler_summary.clone();
        let optiscaler_button_load = optiscaler_button.clone();
        let vsync_load = vsync.clone();
        let anti_lag_load = anti_lag.clone();
        let resolution_mode_load = resolution_mode.clone();
        let render_width_load = render_width.clone();
        let render_height_load = render_height.clone();
        let output_info_load = output_info.clone();
        let update_output_load = update_output.clone();
        let window_mode_load = window_mode.clone();
        let backend_load = backend.clone();
        let grab_cursor_load = grab_cursor.clone();
        let output_monitor_load = output_monitor_dropdown.clone();
        let force_windows_fullscreen_load = force_windows_fullscreen.clone();
        let scaler_load = scaler.clone();
        let resolve_output_auto_load = resolve_output_auto.clone();
        let grab_keyboard_load = grab_keyboard.clone();
        let refresh_rate_load = refresh_rate.clone();
        let adaptive_sync_load = adaptive_sync.clone();
        let gamescope_enabled_load = gamescope_enabled.clone();
        let steam_session_button_load = steam_session_button.clone();
        gtk::glib::timeout_add_local(Duration::from_millis(75), move || match rx.try_recv() {
            Ok(Ok((
                preferences,
                sharpness_value,
                sharpening_enabled,
                antialiasing_mode,
                effects,
                optiscaler,
            ))) => {
                let limit = preferences.get("MANGOHUD_CONFIG").and_then(|value| {
                    value
                        .split(',')
                        .find_map(|part| part.strip_prefix("fps_limit="))
                        .and_then(|value| value.parse::<i32>().ok())
                });
                fps_toggle_load.set_active(limit.is_some());
                if let Some(limit) = limit {
                    fps_value_load.set_value(f64::from(limit.clamp(30, 500)));
                }
                let hidden = preferences.get("MANGOHUD_CONFIG").is_some_and(|value| {
                    value.split(',').any(|part| {
                        part.trim() == "no_display"
                            || part.trim() == "preset=0"
                            || part.trim() == "alpha=0"
                    })
                });
                show_hud_load.set_active(
                    preferences
                        .get("MANGOHUD")
                        .is_some_and(|value| value == "1")
                        && !hidden,
                );
                fps_measurement_load.set_active(
                    preferences
                        .get("MANGOHUD")
                        .is_some_and(|value| value == "1"),
                );
                show_hud_load.set_sensitive(fps_measurement_load.is_active());
                let config = preferences
                    .get("MANGOHUD_CONFIG")
                    .map(String::as_str)
                    .unwrap_or("");
                let has = |name: &str| {
                    config.split(',').any(|part| {
                        part.trim()
                            .split_once('=')
                            .map_or(part.trim(), |(key, _)| key)
                            .trim()
                            == name
                    })
                };
                hud_cpu_load.set_active(has("cpu_stats"));
                hud_gpu_load.set_active(has("gpu_stats"));
                hud_gpu_power_load.set_active(has("gpu_power"));
                hud_ram_load.set_active(has("ram"));
                hud_vram_load.set_active(has("vram"));
                hud_cpu_temp_load.set_active(has("cpu_temp"));
                hud_gpu_temp_load.set_active(has("gpu_temp"));
                hud_cpu_clock_load.set_active(has("cpu_mhz"));
                hud_gpu_clock_load.set_active(has("gpu_core_clock"));
                hud_vram_clock_load.set_active(has("gpu_mem_clock"));
                hud_frametime_load.set_active(has("frametime"));
                hud_one_percent_low_load.set_active(has("fps_metrics"));
                sharpen_load.set_active(sharpening_enabled);
                sharpness_load.set_value((sharpness_value * 100.0).round().clamp(1.0, 100.0));
                antialiasing_load.set_selected(match antialiasing_mode.unwrap_or("off") {
                    "fxaa" => 1,
                    "smaa" => 2,
                    _ => 0,
                });
                *vkbasalt_effects_load.borrow_mut() = effects.into_iter().collect();
                update_vkbasalt_effects_summary(
                    &vkbasalt_effects_load.borrow(),
                    &vkbasalt_effects_summary_load,
                );
                *optiscaler_settings_load.borrow_mut() = optiscaler;
                update_optiscaler_summary(
                    &optiscaler_settings_load.borrow(),
                    &optiscaler_summary_load,
                );
                vsync_load.set_active(
                    preferences
                        .get("MESA_VK_WSI_PRESENT_MODE")
                        .is_some_and(|value| value == "fifo"),
                );
                anti_lag_load.set_active(
                    preferences
                        .get("ENABLE_LAYER_MESA_ANTI_LAG")
                        .is_some_and(|value| value == "1"),
                );
                if let Some(profile) = preferences
                    .get("EMBERGPU_GAMESCOPE")
                    .and_then(|value| GameResolution::decode(value))
                {
                    render_width_load.set_value(f64::from(profile.game_width));
                    render_height_load.set_value(f64::from(profile.game_height));
                    resolution_mode_load.set_selected(5);
                    gamescope_enabled_load.set_active(true);
                }
                if let Some(profile) = preferences
                    .get("EMBERGPU_GAMESCOPE_PROFILE")
                    .and_then(|value| GamescopeProfile::decode(value))
                {
                    gamescope_enabled_load.set_active(true);
                    render_width_load.set_value(f64::from(profile.resolution.game_width));
                    render_height_load.set_value(f64::from(profile.resolution.game_height));
                    resolution_mode_load.set_selected(5);
                    window_mode_load.set_selected(match profile.options.window_mode {
                        GamescopeWindowMode::Fullscreen => 0,
                        GamescopeWindowMode::Borderless => 1,
                        GamescopeWindowMode::Windowed => 2,
                    });
                    backend_load.set_selected(match profile.options.backend {
                        GamescopeBackend::Auto => 0,
                        GamescopeBackend::Wayland => 1,
                        GamescopeBackend::Sdl => 2,
                    });
                    grab_cursor_load.set_active(profile.options.force_grab_cursor);
                    output_monitor_load
                        .set_selected(profile.options.display_index.map_or(0, |index| index + 1));
                    force_windows_fullscreen_load
                        .set_active(profile.options.force_windows_fullscreen);
                    scaler_load.set_selected(match profile.options.scaler {
                        GamescopeScaler::Auto => 0,
                        GamescopeScaler::Fit => 1,
                        GamescopeScaler::Fill => 2,
                        GamescopeScaler::Stretch => 3,
                        GamescopeScaler::Integer => 4,
                    });
                    resolve_output_auto_load.set_active(profile.output_auto);
                    grab_keyboard_load.set_active(profile.options.grab_keyboard);
                    refresh_rate_load.set_selected(match profile.options.refresh_rate {
                        None => 0,
                        Some(60) => 1,
                        Some(120) => 2,
                        Some(144) => 3,
                        Some(165) => 4,
                        Some(240) => 5,
                        Some(_) => 0,
                    });
                    adaptive_sync_load.set_active(profile.options.adaptive_sync);
                    let output_mismatch = (
                        profile.resolution.output_width as i32,
                        profile.resolution.output_height as i32,
                    ) != native_resolution;
                    if output_mismatch {
                        output_info_load.set_label(&format!(
                            "{} {} × {} · {} {} × {}",
                            fl!(I18N, "game-gamescope-output-saved"),
                            profile.resolution.output_width,
                            profile.resolution.output_height,
                            fl!(I18N, "game-gamescope-output-current"),
                            native_resolution.0,
                            native_resolution.1,
                        ));
                        output_info_load.set_visible(true);
                        update_output_load.set_visible(true);
                    }
                }
                fps_toggle_load.set_sensitive(true);
                fps_measurement_load.set_sensitive(true);
                fps_value_load.set_sensitive(fps_toggle_load.is_active());
                show_hud_load.set_sensitive(true);
                sharpen_load.set_sensitive(true);
                sharpness_load.set_sensitive(sharpen_load.is_active());
                antialiasing_load.set_sensitive(true);
                vkbasalt_effects_button_load.set_sensitive(true);
                optiscaler_button_load.set_sensitive(true);
                vsync_load.set_sensitive(true);
                anti_lag_load.set_sensitive(true);
                status.set_label("Preferências carregadas. Aplicar cria uma cópia de segurança das configurações do launcher.");
                button.set_sensitive(true);
                if let Some(session_button) = &steam_session_button_load {
                    session_button.set_sensitive(true);
                }
                super::page_navigation::set_game_apply_sensitive(true);
                gtk::glib::ControlFlow::Break
            }
            Ok(Err(error)) => {
                status.set_label(&format!("Não foi possível ler as preferências: {error}"));
                fps_toggle_load.set_sensitive(true);
                fps_measurement_load.set_sensitive(true);
                fps_value_load.set_sensitive(fps_toggle_load.is_active());
                show_hud_load.set_sensitive(true);
                sharpen_load.set_sensitive(true);
                sharpness_load.set_sensitive(sharpen_load.is_active());
                antialiasing_load.set_sensitive(true);
                vkbasalt_effects_button_load.set_sensitive(true);
                optiscaler_button_load.set_sensitive(true);
                vsync_load.set_sensitive(true);
                anti_lag_load.set_sensitive(true);
                button.set_sensitive(true);
                if let Some(session_button) = &steam_session_button_load {
                    session_button.set_sensitive(true);
                }
                super::page_navigation::set_game_apply_sensitive(true);
                gtk::glib::ControlFlow::Break
            }
            Err(mpsc::TryRecvError::Empty) => gtk::glib::ControlFlow::Continue,
            Err(_) => {
                status.set_label("Não foi possível ler as preferências do launcher.");
                fps_toggle_load.set_sensitive(true);
                fps_measurement_load.set_sensitive(true);
                fps_value_load.set_sensitive(fps_toggle_load.is_active());
                show_hud_load.set_sensitive(true);
                sharpen_load.set_sensitive(true);
                sharpness_load.set_sensitive(sharpen_load.is_active());
                antialiasing_load.set_sensitive(true);
                vkbasalt_effects_button_load.set_sensitive(true);
                optiscaler_button_load.set_sensitive(true);
                vsync_load.set_sensitive(true);
                anti_lag_load.set_sensitive(true);
                button.set_sensitive(true);
                if let Some(session_button) = &steam_session_button_load {
                    session_button.set_sensitive(true);
                }
                super::page_navigation::set_game_apply_sensitive(true);
                gtk::glib::ControlFlow::Break
            }
        });
    }

    let target_for_apply = target.clone();
    let status_for_apply = apply_status.clone();
    let show_hud_for_apply = show_hud.clone();
    let fps_measurement_for_apply = fps_measurement.clone();
    let hud_cpu_for_apply = hud_cpu.clone();
    let hud_gpu_for_apply = hud_gpu.clone();
    let hud_gpu_power_for_apply = hud_gpu_power.clone();
    let hud_ram_for_apply = hud_ram.clone();
    let hud_vram_for_apply = hud_vram.clone();
    let hud_cpu_temp_for_apply = hud_cpu_temp.clone();
    let hud_gpu_temp_for_apply = hud_gpu_temp.clone();
    let hud_cpu_clock_for_apply = hud_cpu_clock.clone();
    let hud_gpu_clock_for_apply = hud_gpu_clock.clone();
    let hud_vram_clock_for_apply = hud_vram_clock.clone();
    let hud_frametime_for_apply = hud_frametime.clone();
    let hud_one_percent_low_for_apply = hud_one_percent_low.clone();
    let sharpness_for_apply = sharpness.clone();
    let antialiasing_for_apply = antialiasing.clone();
    let vkbasalt_effects_for_apply = vkbasalt_effects.clone();
    let optiscaler_settings_for_apply = optiscaler_settings.clone();
    let anti_lag_for_apply = anti_lag.clone();
    let render_width_for_apply = render_width.clone();
    let render_height_for_apply = render_height.clone();
    let output_width_for_apply = output_width.clone();
    let output_height_for_apply = output_height.clone();
    let window_mode_for_apply = window_mode.clone();
    let backend_for_apply = backend.clone();
    let grab_cursor_for_apply = grab_cursor.clone();
    let output_monitor_for_apply = output_monitor_dropdown.clone();
    let force_windows_fullscreen_for_apply = force_windows_fullscreen.clone();
    let scaler_for_apply = scaler.clone();
    let resolve_output_auto_for_apply = resolve_output_auto.clone();
    let grab_keyboard_for_apply = grab_keyboard.clone();
    let refresh_rate_for_apply = refresh_rate.clone();
    let adaptive_sync_for_apply = adaptive_sync.clone();
    let gamescope_enabled_for_apply = gamescope_enabled.clone();
    let root_for_apply = root.clone();
    let pending_proton_for_apply = pending_proton.clone();
    let saturation_profile_for_apply = saturation_profile_controls;
    let progress_for_apply = proton_progress.clone();
    let proton_button_for_apply = proton_select_button.clone();
    let proton_status_for_apply = proton_status.clone();
    apply.connect_clicked(move |button| {
        let Some(target) = target_for_apply.clone() else {
            return;
        };
        let override_key = super::game_library::target_profile_key(&target);
        let measure_fps = fps_measurement_for_apply.is_active();
        crate::CONFIG.write().edit(|config| {
            config
                .fps_measurement_overrides
                .insert(override_key, measure_fps);
        });
        let mut vars = Vec::new();
        // The user can stop MangoHud collection per game. The overlay switch
        // only controls whether the HUD is drawn while collection is enabled.
        vars.push((
            "MANGOHUD".to_owned(),
            if fps_measurement_for_apply.is_active() {
                "1"
            } else {
                "0"
            }
            .to_owned(),
        ));
        let mut mangohud_config = Vec::new();
        if fps_toggle.is_active() {
            mangohud_config.push(format!("fps_limit={}", fps_value.value_as_int()));
        }
        for (enabled, option) in [
            (hud_cpu_for_apply.is_active(), "cpu_stats"),
            (hud_gpu_for_apply.is_active(), "gpu_stats"),
            (hud_gpu_power_for_apply.is_active(), "gpu_power"),
            (hud_ram_for_apply.is_active(), "ram"),
            (hud_vram_for_apply.is_active(), "vram"),
            (hud_cpu_temp_for_apply.is_active(), "cpu_temp"),
            (hud_gpu_temp_for_apply.is_active(), "gpu_temp"),
            (hud_cpu_clock_for_apply.is_active(), "cpu_mhz"),
            (hud_gpu_clock_for_apply.is_active(), "gpu_core_clock"),
            (hud_vram_clock_for_apply.is_active(), "gpu_mem_clock"),
            (hud_frametime_for_apply.is_active(), "frametime"),
        ] {
            if enabled {
                mangohud_config.push(option.to_owned());
            }
        }
        if hud_one_percent_low_for_apply.is_active() {
            mangohud_config.push("fps_metrics=0.01".to_owned());
        }
        if fps_measurement_for_apply.is_active() && !show_hud_for_apply.is_active() {
            // `no_display` can disable MangoHud's CSV logger as well as the
            // overlay. Transparent HUD elements preserve logging and the FPS cap.
            mangohud_config.push("alpha=0".to_owned());
            mangohud_config.push("background_alpha=0".to_owned());
        }
        if !mangohud_config.is_empty() {
            vars.push(("MANGOHUD_CONFIG".to_owned(), mangohud_config.join(",")));
        }
        let antialiasing_mode = match antialiasing_for_apply.selected() {
            1 => Some("fxaa"),
            2 => Some("smaa"),
            _ => None,
        };
        let selected_effects = vkbasalt_effects_for_apply
            .borrow()
            .iter()
            .cloned()
            .collect::<Vec<_>>();
        if sharpen.is_active() || antialiasing_mode.is_some() || !selected_effects.is_empty() {
            vars.push(("ENABLE_VKBASALT".to_owned(), "1".to_owned()));
        }
        if sharpen.is_active() {
            vars.push((
                "VKBASALT_CAS_SHARPNESS".to_owned(),
                format!("{:.2}", sharpness_for_apply.value() / 100.0),
            ));
        }
        if let Some(mode) = antialiasing_mode {
            vars.push(("EMBERGPU_VKBASALT_AA".to_owned(), mode.to_owned()));
        }
        if !selected_effects.is_empty() {
            vars.push((
                "EMBERGPU_VKBASALT_EFFECTS".to_owned(),
                selected_effects.join(","),
            ));
        }
        let optiscaler = optiscaler_settings_for_apply.borrow();
        if let Err(error) = optiscaler.validate() {
            status_for_apply.set_label(&error);
            return;
        }
        vars.extend(optiscaler.environment());
        if vsync.is_active() {
            vars.push(("MESA_VK_WSI_PRESENT_MODE".to_owned(), "fifo".to_owned()));
        }
        if anti_lag_for_apply.is_active() {
            vars.push(("ENABLE_LAYER_MESA_ANTI_LAG".to_owned(), "1".to_owned()));
        }
        let resolution = GameResolution {
            game_width: render_width_for_apply.value_as_int().max(320) as u32,
            game_height: render_height_for_apply.value_as_int().max(320) as u32,
            output_width: output_width_for_apply.value_as_int().max(320) as u32,
            output_height: output_height_for_apply.value_as_int().max(320) as u32,
        };
        let options = GamescopeOptions {
            backend: match backend_for_apply.selected() {
                1 => GamescopeBackend::Wayland,
                2 => GamescopeBackend::Sdl,
                _ => GamescopeBackend::Auto,
            },
            window_mode: match window_mode_for_apply.selected() {
                1 => GamescopeWindowMode::Borderless,
                2 => GamescopeWindowMode::Windowed,
                _ => GamescopeWindowMode::Fullscreen,
            },
            force_grab_cursor: grab_cursor_for_apply.is_active(),
            grab_keyboard: grab_keyboard_for_apply.is_active(),
            force_windows_fullscreen: force_windows_fullscreen_for_apply.is_active(),
            scaler: match scaler_for_apply.selected() {
                1 => GamescopeScaler::Fit,
                2 => GamescopeScaler::Fill,
                3 => GamescopeScaler::Stretch,
                4 => GamescopeScaler::Integer,
                _ => GamescopeScaler::Auto,
            },
            display_index: if output_monitor_for_apply.selected() == 0 {
                None
            } else {
                Some(output_monitor_for_apply.selected() - 1)
            },
            refresh_rate: match refresh_rate_for_apply.selected() {
                1 => Some(60),
                2 => Some(120),
                3 => Some(144),
                4 => Some(165),
                5 => Some(240),
                _ => None,
            },
            adaptive_sync: adaptive_sync_for_apply.is_active(),
        };
        let gamescope = super::gamescope_setup::configured_gamescope_profile(
            gamescope_enabled_for_apply.is_active(),
            resolution,
            options,
            resolve_output_auto_for_apply.is_active(),
        );
        let proton_selection = pending_proton_for_apply.borrow().clone();
        let saturation_profile =
            saturation_profile_for_apply
                .as_ref()
                .map(|(app_id, enabled, value)| {
                    (
                        app_id.clone(),
                        enabled
                            .is_active()
                            .then(|| value.value().round().clamp(0.0, 200.0) as u8),
                    )
                });
        button.set_sensitive(false);
        super::page_navigation::set_game_apply_sensitive(false);
        status_for_apply.set_label(if target.steam_app_id.is_some() {
            "Fechando a Steam para aplicar as preferências…"
        } else if proton_selection.is_some() {
            "Preparando as preferências e o Proton selecionado…"
        } else {
            "Aplicando no launcher…"
        });
        apply_preferences_async(
            &root_for_apply,
            &status_for_apply,
            &button,
            &proton_button_for_apply,
            &proton_status_for_apply,
            &progress_for_apply,
            target,
            vars,
            Some(gamescope),
            proton_selection,
            saturation_profile,
            pending_proton_for_apply.clone(),
        );
    });

    if let Some(old_details) = page_stack.child_by_name("details") {
        page_stack.remove(&old_details);
    }
    let page_scroll = gtk::ScrolledWindow::new();
    page_scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    page_scroll.set_child(Some(&root));
    page_stack.add_named(&page_scroll, Some("details"));
    page_stack.set_visible_child_name("details");
}

fn update_vkbasalt_effects_summary(selected: &BTreeSet<String>, label: &gtk::Label) {
    match selected.len() {
        0 => label.set_label("Nenhum efeito selecionado"),
        count => label.set_label(&format!("{count} efeito(s) selecionado(s)")),
    }
}

fn update_optiscaler_summary(settings: &OptiScalerSettings, label: &gtk::Label) {
    let state = if settings.enabled {
        if settings.runtime.supported {
            "Injeção solicitada · execução não verificada"
        } else {
            "Solicitado nas opções · Proton compatível não confirmado"
        }
    } else {
        "Injeção desativada"
    };
    label.set_label(state);
    label.set_wrap(true);
    label.set_tooltip_text(Some(&settings.runtime.description));
}

fn show_gamescope_settings(parent: &gtk::Window, options: gtk::Box) -> gtk::Window {
    let window = gtk::Window::builder()
        .title(fl!(I18N, "game-gamescope-settings-title"))
        .transient_for(parent)
        .modal(true)
        .resizable(true)
        .default_width(760)
        .default_height(760)
        .build();
    window.add_css_class("ember-optiscaler-dialog");

    let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 14);
    body.set_margin_top(24);
    body.set_margin_bottom(24);
    body.set_margin_start(24);
    body.set_margin_end(24);

    let heading = gtk::Label::new(Some(&fl!(I18N, "game-gamescope-settings-title")));
    heading.set_halign(gtk::Align::Start);
    heading.add_css_class("title-1");
    body.append(&heading);

    let description = gtk::Label::new(Some(&fl!(I18N, "game-gamescope-settings-description")));
    description.set_halign(gtk::Align::Start);
    description.set_wrap(true);
    description.add_css_class("ember-muted");
    body.append(&description);

    let scroll = gtk::ScrolledWindow::new();
    scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroll.set_vexpand(true);
    scroll.set_child(Some(&options));
    body.append(&scroll);
    content.append(&body);

    let footer = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    footer.set_halign(gtk::Align::End);
    footer.set_margin_top(10);
    footer.set_margin_bottom(16);
    footer.set_margin_start(24);
    footer.set_margin_end(24);
    let close = gtk::Button::with_label(&fl!(I18N, "close"));
    close.add_css_class("ember-selector-action");
    let window_weak = window.downgrade();
    close.connect_clicked(move |_| {
        if let Some(window) = window_weak.upgrade() {
            window.set_visible(false);
        }
    });
    footer.append(&close);
    content.append(&footer);

    window.set_child(Some(&content));
    window.connect_close_request(|window| {
        window.set_visible(false);
        gtk::glib::Propagation::Stop
    });
    window
}

#[derive(Clone)]
struct OptiScalerField {
    key: String,
    section: String,
    label: String,
    dropdown: gtk::DropDown,
    values: Vec<String>,
    initial: u32,
}

fn show_optiscaler_config(
    parent: &gtk::Window,
    settings: Rc<RefCell<OptiScalerSettings>>,
    summary: gtk::Label,
    target: GameTarget,
) {
    let initial = settings.borrow().clone();
    let dialog_initial = Rc::new(RefCell::new(initial.clone()));
    let monitor = parent
        .surface()
        .and_then(|surface| gtk::prelude::WidgetExt::display(parent).monitor_at_surface(&surface));
    let (screen_width, screen_height) = monitor
        .map(|monitor| {
            let geometry = monitor.geometry();
            (geometry.width(), geometry.height())
        })
        .unwrap_or((1440, 1080));
    let window = gtk::Window::builder()
        .title("Configurar OptiScaler")
        .transient_for(parent)
        .modal(true)
        .resizable(true)
        .default_width((screen_width - 80).clamp(360, 1360))
        .default_height((screen_height - 100).clamp(400, 940))
        .build();
    window.add_css_class("ember-optiscaler-dialog");
    let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let form = gtk::Box::new(gtk::Orientation::Vertical, 16);
    form.set_margin_top(24);
    form.set_margin_bottom(24);
    form.set_margin_start(24);
    form.set_margin_end(24);
    let scroll = gtk::ScrolledWindow::new();
    scroll.add_css_class("ember-optiscaler-scroll");
    scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroll.set_vexpand(true);
    scroll.set_child(Some(&form));
    content.append(&scroll);

    let hero = gtk::Box::new(gtk::Orientation::Horizontal, 16);
    let icon = gtk::Image::from_icon_name("video-display-symbolic");
    icon.set_pixel_size(26);
    icon.add_css_class("ember-optiscaler-mark");
    hero.append(&icon);
    let heading = gtk::Box::new(gtk::Orientation::Vertical, 4);
    heading.set_hexpand(true);
    let title = gtk::Label::new(Some("OptiScaler"));
    title.set_xalign(0.0);
    title.add_css_class("ember-optiscaler-title");
    heading.append(&title);
    let subtitle = optiscaler_text("Upscaling, geração de quadros e baixa latência.");
    subtitle.add_css_class("ember-optiscaler-muted");
    heading.append(&subtitle);
    hero.append(&heading);
    let badge = gtk::Label::new(Some(if initial.runtime.supported {
        "PROTON COMPATÍVEL"
    } else {
        "VERIFICAÇÃO PENDENTE"
    }));
    badge.set_valign(gtk::Align::Center);
    badge.set_wrap(true);
    badge.set_max_width_chars(20);
    badge.add_css_class("ember-optiscaler-badge");
    hero.append(&badge);
    form.append(&hero);

    let integration = gtk::Box::new(gtk::Orientation::Vertical, 10);
    integration.add_css_class("ember-optiscaler-integration");
    let enabled = gtk::CheckButton::with_label("Solicitar OptiScaler na próxima execução");
    enabled.set_child(Some(&optiscaler_text(
        "Solicitar OptiScaler na próxima execução",
    )));
    enabled.set_active(initial.enabled);
    enabled.set_sensitive(initial.runtime.supported || initial.enabled);
    integration.append(&enabled);
    let status = optiscaler_text(&initial.runtime.description);
    status.add_css_class("ember-optiscaler-muted");
    integration.append(&status);
    form.append(&integration);

    let info = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    info.add_css_class("ember-optiscaler-callout");
    let info_icon = gtk::Image::from_icon_name("dialog-information-symbolic");
    info_icon.set_valign(gtk::Align::Start);
    info.append(&info_icon);
    let ini_status = if initial.runtime.ini_path.is_some() {
        "Você pode configurar agora. Os campos mostram o INI instalado; as opções escolhidas aqui são salvas no perfil e enviadas na próxima execução."
    } else {
        "Não é preciso abrir o jogo para configurar. Use Instalar componentes agora para preparar o prefixo e baixar os arquivos pelo Proton, ou salve as opções no perfil para a próxima execução."
    };
    info.append(&optiscaler_text(ini_status));
    form.append(&info);

    let help = gtk::Expander::new(Some("Compatibilidade, segurança e funcionamento"));
    help.add_css_class("ember-optiscaler-help");
    let help_body = gtk::Box::new(gtk::Orientation::Vertical, 10);
    for text in [
        "O Proton-CachyOS baixa os componentes automaticamente na primeira execução, o que pode exigir rede. Confirme a injeção pelo menu/log do jogo. O Proton pode alterar o INI permanentemente e remover comentários; mantenha uma cópia de segurança.",
        "Gamescope FSR e OptiScaler podem redimensionar a imagem duas vezes; CAS/SMAA do vkBasalt podem duplicar filtros. Anti-Lag do Mesa e baixa latência do fakenvapi podem interferir entre si.",
        "Geração de quadros exige entrada e saída compatíveis. Salve, aplique e reinicie o jogo; End controla FG por padrão. Backends e modelos dependem da versão instalada.",
    ] {
        help_body.append(&optiscaler_text(text));
    }
    if let Some(path) = &initial.runtime.ini_path {
        let path_label =
            optiscaler_text(&format!("INI lido em somente leitura: {}", path.display()));
        path_label.set_selectable(true);
        help_body.append(&path_label);
    }
    help.set_child(Some(&help_body));
    form.append(&help);
    let safety = optiscaler_text(
        "Jogos com anti-cheat: confirme que o jogo permite injeção de DLLs. Há risco de bloqueio ou penalidade, inclusive em jogos como Dead by Daylight.",
    );
    safety.add_css_class("ember-optiscaler-safety");
    form.append(&safety);
    let error = optiscaler_text("");
    error.add_css_class("ember-optiscaler-error");

    if !initial.runtime.ini.is_empty() {
        let missing = initial
            .values
            .keys()
            .filter(|key| !initial.runtime.ini.contains_key(*key))
            .cloned()
            .collect::<Vec<_>>();
        if !missing.is_empty() {
            let warning = optiscaler_text(&format!(
                "Chaves ausentes nesta versão (preservadas, mas podem ser ignoradas pelo Proton): {}",
                missing.join(", ")
            ));
            warning.add_css_class("ember-optiscaler-safety");
            form.append(&warning);
        }
    }
    let modules = gtk::FlowBox::new();
    modules.set_selection_mode(gtk::SelectionMode::None);
    modules.set_min_children_per_line(1);
    modules.set_max_children_per_line(2);
    modules.set_column_spacing(16);
    modules.set_row_spacing(16);
    modules.set_homogeneous(false);
    modules.set_valign(gtk::Align::Start);
    modules.add_css_class("ember-optiscaler-modules");
    form.append(&modules);
    let preferred_choices = [
        ("keep", "Não alterar o método salvo"),
        ("auto", "Escolher automaticamente"),
        ("fsr22", "AMD FSR 2.2"),
        ("ffx", "AMD FSR 3.x / FSR 4 quando compatível"),
        ("xess", "Intel XeSS"),
        ("dlss", "NVIDIA DLSS · exige RTX"),
    ]
    .map(|(value, title)| optiscaler_choice("Upscaling", value, title));
    let preferred_refs = preferred_choices
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>();
    let preferred = gtk::DropDown::from_strings(&preferred_refs);
    // Launch overrides are saved in the game's profile. They can be prepared
    // before the first launch, when Proton-CachyOS provisions OptiScaler.
    preferred.set_sensitive(initial.runtime.supported);
    let upscaling = add_optiscaler_section(
        &modules,
        "Reconstrução de imagem",
        &[("Método para reconstruir a resolução", &preferred)],
    );

    let reconstruction_intro = optiscaler_text(
        "Reconstrói a imagem: o jogo renderiza em resolução menor e FSR, XeSS ou DLSS reconstrói o resultado para a resolução da tela. Aqui você escolhe o método; a atualização de FSR 3 para FSR 4 fica na seção própria abaixo.",
    );
    reconstruction_intro.add_css_class("ember-optiscaler-muted");
    upscaling.insert_child_after(&reconstruction_intro, upscaling.first_child().as_ref());

    let upscaling_note = if initial.runtime.ini_path.is_some() {
        format!(
            "Último INI salvo: DX11 {} · DX12 {} · Vulkan {}.",
            initial
                .runtime
                .ini
                .get("Upscalers.Dx11Upscaler")
                .map(String::as_str)
                .unwrap_or("—"),
            initial
                .runtime
                .ini
                .get("Upscalers.Dx12Upscaler")
                .map(String::as_str)
                .unwrap_or("—"),
            initial
                .runtime
                .ini
                .get("Upscalers.VulkanUpscaler")
                .map(String::as_str)
                .unwrap_or("—")
        )
    } else {
        "O jogo precisa oferecer DLSS, FSR ou XeSS compatível para usar o upscaling.".into()
    };
    let note = optiscaler_text(&upscaling_note);
    note.add_css_class("ember-optiscaler-muted");
    let technical = gtk::Expander::new(Some("Detalhes técnicos da configuração salva"));
    technical.set_child(Some(&note));
    upscaling.append(&technical);

    let mut fields = Vec::<OptiScalerField>::new();
    let mut add_field = |section: &str, label: &str, key: &str, choices: &[(&str, &str)]| {
        let ini_value = initial.runtime.ini.get(key).map(String::as_str);
        let is_framegen = key.starts_with("FrameGen.")
            || key.starts_with("FSR.")
            || key.starts_with("fakenvapi.")
            || key.starts_with("Spoofing.");
        let keep_label = ini_value
            .map(|value| {
                let display = if is_framegen {
                    if value.eq_ignore_ascii_case("auto") {
                        "Automático"
                    } else {
                        choices
                            .iter()
                            .find(|(candidate, _)| candidate.eq_ignore_ascii_case(value))
                            .map(|(_, name)| *name)
                            .unwrap_or(value)
                    }
                } else {
                    value
                };
                format!("Não alterar · salvo: {display}")
            })
            .unwrap_or_else(|| "Não alterar este ajuste".into());
        let automatic = "Escolher automaticamente";
        let mut labels = vec![keep_label, automatic.into()];
        let mut values = vec![String::new(), "auto".into()];
        for (value, name) in choices {
            labels.push((*name).to_owned());
            values.push((*value).to_owned());
        }
        let selected = if let Some(value) = initial.values.get(key) {
            if let Some(index) = values.iter().position(|candidate| candidate == value) {
                index as u32
            } else {
                labels.push(format!("Personalizado · {value}"));
                values.push(value.clone());
                (values.len() - 1) as u32
            }
        } else {
            0
        };
        let labels = labels
            .iter()
            .zip(&values)
            .map(|(title, value)| optiscaler_choice(key, value, title))
            .collect::<Vec<_>>();
        let refs = labels.iter().map(String::as_str).collect::<Vec<_>>();
        let dropdown = gtk::DropDown::from_strings(&refs);
        dropdown.set_selected(selected);
        dropdown.set_sensitive(initial.runtime.supported);
        dropdown.set_tooltip_text(Some(&format!(
            "{key}\nINI salvo: {}\n{}",
            ini_value.unwrap_or("ainda não instalado; opção aplicada pelo perfil ao iniciar"),
            initial
                .runtime
                .documentation
                .get(key)
                .map(String::as_str)
                .unwrap_or("Esta versão não contém documentação para esta chave.")
        )));
        fields.push(OptiScalerField {
            key: key.into(),
            section: section.into(),
            label: label.into(),
            dropdown,
            values,
            initial: selected,
        });
    };
    add_field(
        "Geração de quadros",
        "1. Solicitar geração de quadros",
        "FrameGen.Enabled",
        &[("true", "Ativada"), ("false", "Desativada")],
    );
    // If the prefix has not created OptiScaler.ini yet, present the current
    // OptiScaler schema so the user can prepare launch settings in advance.
    let modern_fg = initial.runtime.ini_path.is_none()
        || initial
            .runtime
            .ini
            .contains_key("FrameGen.FGNvngxReplacement");
    let mut inputs = vec![
        ("nofg", "Nenhuma · sem geração de quadros"),
        ("dlssg", "DLSS FG via Streamline"),
        ("fsrfg", "FSR FG"),
        ("upscaler", "OptiFG · a partir do upscaler"),
        ("fsrfg30", "FSR FG 3.0"),
    ];
    inputs.push(if modern_fg {
        ("nvngxfg", "NVNGX FG")
    } else {
        ("nukems", "Nukem's DLSSG")
    });
    if modern_fg && initial.runtime.declares_enum("FrameGen.FGInput", "xefg") {
        inputs.push(("xefg", "XeSS FG · confirmado pelo INI"));
    }
    add_field(
        "Geração de quadros",
        "2. Entrada: integração oferecida pelo jogo",
        "FrameGen.FGInput",
        &inputs,
    );
    let mut outputs = vec![
        ("nofg", "Nenhuma · sem geração de quadros"),
        ("fsrfg", "FSR FG"),
        ("xefg", "XeSS FG · não suporta Vulkan"),
    ];
    if modern_fg && initial.runtime.declares_enum("FrameGen.FGOutput", "dlssg") {
        outputs.push(("dlssg", "DLSS FG · requer componentes Streamline"));
    }
    if !modern_fg {
        outputs.push(("nukems", "Nukem's FSR3 FG"));
    }
    add_field(
        "Geração de quadros",
        "3. Saída: método que produz os quadros",
        "FrameGen.FGOutput",
        &outputs,
    );
    add_field(
        "Geração de quadros",
        "Substituição NVNGX",
        "FrameGen.FGNvngxReplacement",
        &[
            ("None", "Nenhum"),
            ("Nukems", "Nukem's"),
            ("Arturs", "Arturs"),
            ("FFX", "FFX"),
            ("Combo", "Combo"),
        ],
    );
    add_field(
        "FSR",
        "Implementação FSR desta versão",
        "FSR.UpscalerIndex",
        &[
            ("0", "Índice 0 desta versão"),
            ("1", "Índice 1 desta versão"),
            ("2", "Índice 2 desta versão"),
        ],
    );
    if let Some(key) = initial.runtime.fsr4_key() {
        let mut models = vec![
            ("1", "FP8 · exige hardware/driver compatível"),
            ("2", "INT8 · experimental em GPUs não suportadas"),
        ];
        if key == "FSR.Fsr4GpuSupport"
            && initial.runtime.declares(key, "3")
            && initial.runtime.declares(key, "4")
        {
            models.extend([
                ("3", "INT8 RDNA 2 · exige versão compatível"),
                ("4", "INT8 Lite · exige versão compatível"),
            ]);
        }
        add_field("FSR", "Modelo de processamento FSR 4", key, &models);
    }
    if initial.runtime.ini.contains_key("FSR.Fsr4ForceEnableInt8") {
        add_field(
            "FSR",
            "Modelo alternativo para FSR 4",
            "FSR.Fsr4ForceEnableInt8",
            &[
                ("true", "Compatibilidade experimental · INT8"),
                ("false", "Usar a seleção normal de modelo"),
            ],
        );
        add_field(
            "FSR",
            "Atualização para FSR 4 pelo driver",
            "FSR.Fsr4Update",
            &[("true", "Ativada"), ("false", "Desativada")],
        );
    }
    add_field(
        "Baixa latência",
        "Simulação de GPU para Streamline",
        "Spoofing.StreamlineSpoofing",
        &[("true", "Ativado"), ("false", "Desativado")],
    );
    add_field(
        "Baixa latência",
        "Reflex",
        "fakenvapi.ForceReflex",
        &[
            ("0", "Seguir o jogo"),
            ("1", "Forçar desativado"),
            ("2", "Forçar ativado"),
        ],
    );
    add_field(
        "Baixa latência",
        "LatencyFlex",
        "fakenvapi.ForceLatencyFlex",
        &[("true", "Ativado"), ("false", "Desativado")],
    );
    add_field(
        "Baixa latência",
        "Modo LatencyFlex",
        "fakenvapi.LatencyFlexMode",
        &[
            ("0", "Conservador"),
            ("1", "Agressivo"),
            ("2", "IDs do Reflex"),
        ],
    );
    add_field(
        "Interface",
        "Plugins ASI",
        "Plugins.LoadAsiPlugins",
        &[("true", "Ativados"), ("false", "Desativados")],
    );
    add_field(
        "Interface",
        "Escala do menu",
        "Menu.Scale",
        &[
            ("0.75", "75%"),
            ("1.0", "100%"),
            ("1.25", "125%"),
            ("1.5", "150%"),
            ("2.0", "200%"),
        ],
    );
    // End is reserved for FG by default. Existing custom values are retained.
    add_field(
        "Interface",
        "Atalho do menu · End reservado para FG",
        "Menu.ShortcutKey",
        &[("0x24", "Home"), ("0x2D", "Insert"), ("-1", "Desativado")],
    );
    add_field(
        "Diagnóstico",
        "Arquivo de log",
        "Log.LogToFile",
        &[("true", "Ativado"), ("false", "Desativado")],
    );
    add_field(
        "Diagnóstico",
        "Detalhe do log",
        "Log.LogLevel",
        &[
            ("0", "Trace"),
            ("1", "Debug"),
            ("2", "Info"),
            ("3", "Avisos"),
            ("4", "Erros"),
        ],
    );

    let mut sections = Vec::new();
    for field in &fields {
        if !sections.contains(&field.section.as_str()) {
            sections.push(field.section.as_str());
        }
    }
    let mut fsr_card = None;
    for section in sections {
        let rows = fields
            .iter()
            .filter(|field| field.section == section)
            .map(|field| (field.label.as_str(), &field.dropdown))
            .collect::<Vec<_>>();
        let card = if section == "Geração de quadros" {
            let card = add_optiscaler_section(&modules, section, &[]);
            let intro = optiscaler_text(
                "Função opcional: cria imagens intermediárias entre os quadros do jogo para deixar o movimento mais fluido. É separada da reconstrução de imagem (FSR, XeSS ou DLSS).",
            );
            intro.add_css_class("ember-optiscaler-muted");
            card.append(&intro);
            for field in fields.iter().filter(|field| {
                field.section == section && field.key != "FrameGen.FGNvngxReplacement"
            }) {
                let row = gtk::Box::new(gtk::Orientation::Vertical, 6);
                let label = optiscaler_text(&field.label);
                label.add_css_class("ember-optiscaler-field-label");
                row.append(&label);
                let purpose = optiscaler_text(match field.key.as_str() {
                    "FrameGen.Enabled" => {
                        "Define se você quer pedir quadros extras ao OptiScaler. Ativar aqui ainda depende de uma entrada e uma saída compatíveis."
                    }
                    "FrameGen.FGInput" => {
                        "Escolha a integração que existe nas opções do jogo, como DLSS Frame Generation ou FSR Frame Generation. É de onde o OptiScaler recebe os dados."
                    }
                    _ => {
                        "Escolha a tecnologia que o OptiScaler usará para criar os quadros extras. Ela pode ser diferente da integração que o jogo oferece na entrada."
                    }
                });
                purpose.add_css_class("ember-optiscaler-muted");
                row.append(&purpose);
                field.dropdown.set_hexpand(true);
                optiscaler_dropdown_factory(&field.dropdown);
                row.append(&field.dropdown);
                append_optiscaler_selection_help(&row, &field.dropdown);
                card.append(&row);
            }
            let example = gtk::Box::new(gtk::Orientation::Vertical, 6);
            let heading = optiscaler_text("Exemplo: entrada e saída podem ser diferentes");
            heading.add_css_class("ember-optiscaler-field-label");
            example.append(&heading);
            example.append(&optiscaler_text("Jogo oferece DLSS Frame Generation → OptiScaler usa esses dados → FSR produz os quadros extras."));
            let explanation = optiscaler_text(
                "DLSS na entrada identifica a integração do jogo; FSR na saída identifica quem gera os quadros. Este é um exemplo de combinação, não uma confirmação de funcionamento no jogo aberto.",
            );
            explanation.add_css_class("ember-optiscaler-muted");
            example.append(&explanation);
            card.append(&example);
            let advanced = gtk::Expander::new(Some("Compatibilidade avançada · NVNGX"));
            let body = gtk::Box::new(gtk::Orientation::Vertical, 8);
            body.append(&optiscaler_text("Substituição usada pela integração NVNGX. Mantenha o padrão se não precisar de um provedor específico."));
            if let Some(field) = fields
                .iter()
                .find(|field| field.key == "FrameGen.FGNvngxReplacement")
            {
                optiscaler_dropdown_factory(&field.dropdown);
                body.append(&field.dropdown);
                append_optiscaler_selection_help(&body, &field.dropdown);
            }
            advanced.set_child(Some(&body));
            card.append(&advanced);
            let note = optiscaler_text(
                "Não alterar mantém o valor salvo. Escolher automaticamente pede ao OptiScaler para decidir. Salvo: Automático mostra uma configuração, não confirma que a geração esteja ativa. Conclua, aplique o perfil e reinicie o jogo; confira a ativação no menu do OptiScaler dentro do jogo. End alterna o recurso por padrão.",
            );
            note.add_css_class("ember-optiscaler-muted");
            card.append(&note);
            card
        } else if matches!(section, "FSR" | "Baixa latência") {
            let title = if section == "FSR" {
                "Atualização e compatibilidade FSR 4"
            } else {
                section
            };
            add_optiscaler_section(&modules, title, &[])
        } else {
            add_optiscaler_section(&modules, section, &rows)
        };
        if section == "Baixa latência" {
            if let Some(grid) = card.last_child() {
                card.remove(&grid);
            }
            let intro = optiscaler_text(
                "Reduz o atraso entre seus comandos e a imagem. O resultado depende da integração do jogo e não significa mais FPS.",
            );
            intro.add_css_class("ember-optiscaler-muted");
            card.append(&intro);
            let advanced_body = gtk::Box::new(gtk::Orientation::Vertical, 12);
            for field in fields
                .iter()
                .filter(|field| field.section == "Baixa latência")
            {
                if let Some(parent) = field.dropdown.parent().and_downcast::<gtk::Box>() {
                    parent.remove(&field.dropdown);
                }
                let row = gtk::Box::new(gtk::Orientation::Vertical, 6);
                let label = optiscaler_text(&field.label);
                label.add_css_class("ember-optiscaler-field-label");
                row.append(&label);
                optiscaler_dropdown_factory(&field.dropdown);
                row.append(&field.dropdown);
                append_optiscaler_selection_help(&row, &field.dropdown);
                if matches!(
                    field.key.as_str(),
                    "Spoofing.StreamlineSpoofing" | "fakenvapi.LatencyFlexMode"
                ) {
                    advanced_body.append(&row);
                } else {
                    card.append(&row);
                }
            }
            let advanced = gtk::Expander::new(Some("Compatibilidade avançada · baixa latência"));
            advanced.set_child(Some(&advanced_body));
            card.append(&advanced);
            let note = optiscaler_text(
                "Não alterar preserva o valor salvo. Escolher automaticamente deixa a integração decidir. Conclua, aplique o perfil e reinicie o jogo para usar as alterações.",
            );
            note.add_css_class("ember-optiscaler-muted");
            card.append(&note);
        }
        if section == "FSR" {
            // Replace the generic grid with a readable primary/advanced layout.
            if let Some(grid) = card.last_child() {
                card.remove(&grid);
            }
            let intro = optiscaler_text(
                "Atualiza o reconstrutor FSR: solicita substituir o caminho FSR 3 pelo FSR 4 quando a GPU, o driver e os arquivos instalados permitirem. Primeiro escolha FSR em Reconstrução de imagem. Esta atualização não ativa a geração de quadros.",
            );
            intro.add_css_class("ember-optiscaler-muted");
            card.append(&intro);
            let advanced_body = gtk::Box::new(gtk::Orientation::Vertical, 12);
            for field in fields.iter().filter(|field| field.section == "FSR") {
                // Detach from the discarded grid before inserting in the new layout.
                if let Some(parent) = field.dropdown.parent().and_downcast::<gtk::Box>() {
                    parent.remove(&field.dropdown);
                }
                let row = gtk::Box::new(gtk::Orientation::Vertical, 6);
                let label = optiscaler_text(&field.label);
                label.add_css_class("ember-optiscaler-field-label");
                row.append(&label);
                optiscaler_dropdown_factory(&field.dropdown);
                row.append(&field.dropdown);
                append_optiscaler_selection_help(&row, &field.dropdown);
                let technical =
                    matches!(field.key.as_str(), "FSR.UpscalerIndex" | "FSR.Fsr4Update");
                if technical {
                    advanced_body.append(&row);
                } else {
                    card.append(&row);
                }
            }
            let advanced = gtk::Expander::new(Some("Compatibilidade avançada · FSR"));
            advanced.set_child(Some(&advanced_body));
            card.append(&advanced);
            let note = optiscaler_text(
                "As opções disponíveis vêm da versão instalada. Não alterar preserva o valor salvo; Escolher automaticamente deixa o OptiScaler decidir. FSR 4 também depende da GPU, do driver e dos componentes instalados.",
            );
            note.add_css_class("ember-optiscaler-muted");
            card.append(&note);
            if initial.runtime.is_optiscaler_094() && initial.runtime.ffx4_upgrade_supported {
                let compatibility = optiscaler_text(
                    "Compatibilidade INT8: com OptiScaler 0.9.4, o Adrenalina usa o SDK local 4.1.1 e desativa a atualização pelo driver ao solicitar INT8. Isso evita o seletor incompatível de 4.1.2 e o caminho que pode anunciar FP8. Versões personalizadas explícitas são preservadas. Confirme a imagem e o modelo ativo no jogo.",
                );
                compatibility.add_css_class("ember-optiscaler-muted");
                card.append(&compatibility);
            }
            fsr_card = Some(card.clone());
        }
    }
    let dll_choices = [
        "Não alterar o nome da DLL\nPreserva o nome já configurado para o carregamento do OptiScaler.",
        "dxgi.dll · padrão do Proton\nUsa o nome de carregamento padrão desta integração Proton. Só altera o nome solicitado; não confirma que o jogo carregou a DLL.",
        "d3d12.dll\nSolicita um nome alternativo de carregamento. Use apenas quando as instruções desse jogo ou dessa versão exigirem d3d12.dll.",
        "dbghelp.dll\nSolicita outro nome alternativo de carregamento. Use apenas quando as instruções desse jogo ou dessa versão exigirem dbghelp.dll.",
    ];
    let dll = gtk::DropDown::from_strings(&dll_choices);
    dll.set_sensitive(initial.runtime.supported);
    let injection = add_optiscaler_section(&modules, "Injeção Proton", &[("Nome da DLL", &dll)]);
    let upgrade = gtk::CheckButton::with_label("Solicitar upgrade FSR 4 pelo Proton");
    upgrade.set_active(!initial.fsr4_upgrade.is_empty() && initial.fsr4_upgrade != "0");
    upgrade.set_sensitive(initial.runtime.supported && initial.runtime.upgrade_supported);
    upgrade.set_tooltip_text(Some(
        "Solicita PROTON_FSR4_UPGRADE=1; o Proton pode baixar os componentes na próxima execução.",
    ));
    upgrade.set_child(Some(&optiscaler_text(
        "Solicitar upgrade FSR 4 pelo Proton",
    )));
    if let Some(card) = &fsr_card {
        upgrade.set_child(Some(&optiscaler_text(
            "Baixar componentes FSR 4 pelo Proton",
        )));
        card.append(&upgrade);
        let hint = optiscaler_text(
            "Prepara os arquivos na próxima execução. Isso não ativa o FSR 4 sozinho; a opção acima e o hardware também precisam ser compatíveis.",
        );
        hint.add_css_class("ember-optiscaler-muted");
        card.append(&hint);
    } else {
        injection.append(&upgrade);
    }
    let workaround = gtk::CheckButton::with_label("Contorno WMMA · RDNA 3 (experimental)");
    workaround.set_active(
        initial
            .dxil_config
            .split(',')
            .any(|v| v.trim() == "wmma_rdna3_workaround"),
    );
    workaround.set_sensitive(initial.runtime.supported);
    workaround.set_tooltip_text(Some(
        "Exige driver compatível. Adiciona wmma_rdna3_workaround a DXIL_SPIRV_CONFIG.",
    ));
    workaround.set_child(Some(&optiscaler_text(
        "Contorno WMMA · RDNA 3 (experimental)",
    )));
    injection.append(&workaround);
    if !initial.values.is_empty() {
        let details = gtk::Expander::new(Some("Opções de lançamento preservadas"));
        details.add_css_class("ember-optiscaler-help");
        let label = optiscaler_text(&initial.config_string());
        label.set_selectable(true);
        details.set_child(Some(&label));
        form.append(&details);
    }
    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let install = gtk::Button::with_label("Instalar componentes agora");
    install.set_sensitive(
        initial.runtime.supported
            && target.steam_app_id.is_some()
            && initial.runtime.proton_tool_path.is_some()
            && initial.runtime.compat_data_path.is_some(),
    );
    install.set_tooltip_text(Some(
        "Prepara o prefixo deste jogo pelo Proton, baixa os componentes e grava as opções sem iniciar o jogo.",
    ));
    let cancel = gtk::Button::with_label("Cancelar");
    let done = gtk::Button::with_label("Concluído");
    done.add_css_class("suggested-action");
    buttons.add_css_class("ember-optiscaler-footer");
    let footer_copy =
        optiscaler_text("Concluído prepara as opções. Use Aplicar mudanças no perfil para salvar.");
    footer_copy.add_css_class("ember-optiscaler-muted");
    buttons.append(&install);
    buttons.append(&footer_copy);
    buttons.append(&cancel);
    buttons.append(&done);
    let install_status = optiscaler_text("");
    install_status.add_css_class("ember-optiscaler-muted");
    content.append(&install_status);
    content.append(&error);
    content.append(&buttons);
    window.set_child(Some(&content));
    let close = window.clone();
    cancel.connect_clicked(move |_| close.close());

    let install_initial = dialog_initial.clone();
    let install_fields = fields.clone();
    let install_enabled = enabled.clone();
    let install_preferred = preferred.clone();
    let install_dll = dll.clone();
    let install_upgrade = upgrade.clone();
    let install_workaround = workaround.clone();
    let install_settings = settings.clone();
    let install_summary = summary.clone();
    let install_error = error.clone();
    let install_status_for_worker = install_status.clone();
    let install_target = target.clone();
    let installed_runtime_state = dialog_initial.clone();
    install.connect_clicked(move |button| {
        let mut selected = match collect_optiscaler_settings(
            &install_initial.borrow(),
            &install_fields,
            install_enabled.is_active(),
            install_preferred.selected(),
            install_dll.selected(),
            install_upgrade.is_active(),
            install_workaround.is_active(),
        ) {
            Ok(settings) => settings,
            Err(message) => {
                install_error.set_label(&message);
                return;
            }
        };
        if !selected.runtime.supported {
            install_error.set_label("Selecione um Proton com integração OptiScaler confirmada.");
            return;
        }
        selected.enabled = true;
        if let Err(message) = selected.validate() {
            install_error.set_label(&message);
            return;
        }
        selected.enabled = install_enabled.is_active();

        let Some(app_id) = install_target.steam_app_id.as_deref() else {
            install_error.set_label("A instalação antecipada está disponível para jogos Steam com Proton.");
            return;
        };
        let app_id = app_id.to_owned();
        let Some(proton_tool) = selected.runtime.proton_tool_path.clone() else {
            install_error.set_label("Não foi possível localizar o Proton compatível selecionado.");
            return;
        };
        let Some(compat_data) = selected.runtime.compat_data_path.clone() else {
            install_error.set_label("Não foi possível localizar o prefixo Steam deste jogo.");
            return;
        };
        if !app_id.bytes().all(|byte| byte.is_ascii_digit()) {
            install_error.set_label("Identificador Steam inválido.");
            return;
        }

        install_error.set_label("");
        install_status_for_worker.set_label(
            "Preparando o prefixo e baixando os componentes pelo Proton. O jogo não será iniciado.",
        );
        button.set_sensitive(false);
        let install_button = button.clone();
        let (tx, rx) = mpsc::channel();
        let target_for_worker = install_target.clone();
        let settings_for_worker = selected.clone();
        std::thread::spawn(move || {
            let home = std::env::var_os("HOME")
                .map(std::path::PathBuf::from)
                .unwrap_or_default();
            let result = install_optiscaler_components(
                &app_id,
                &proton_tool,
                &compat_data,
                &settings_for_worker,
            );
            let runtime = if result.is_ok() {
                Some(super::mangohud_setup::read_optiscaler_runtime(
                    &home,
                    &target_for_worker,
                ))
            } else {
                None
            };
            let _ = tx.send((result, runtime));
        });
        let status = install_status_for_worker.clone();
        let settings = install_settings.clone();
        let summary = install_summary.clone();
        let error_label_for_result = install_error.clone();
        let installed_runtime = installed_runtime_state.clone();
        gtk::glib::timeout_add_local(Duration::from_millis(100), move || match rx.try_recv() {
            Ok((Ok(()), Some(runtime))) if runtime.ini_path.is_some() => {
                installed_runtime.borrow_mut().runtime = runtime.clone();
                selected.runtime = runtime;
                update_optiscaler_summary(&selected, &summary);
                *settings.borrow_mut() = selected.clone();
                status.set_label(
                    "Componentes instalados no prefixo sem abrir o jogo. Clique em Concluído e depois em Aplicar mudanças; reabra esta janela para ver os controles confirmados pelo INI instalado.",
                );
                install_button.set_sensitive(true);
                gtk::glib::ControlFlow::Break
            }
            Ok((Err(message), _)) => {
                error_label_for_result.set_label(&message);
                status.set_label("");
                install_button.set_sensitive(true);
                gtk::glib::ControlFlow::Break
            }
            Ok((Ok(()), Some(_))) | Ok((Ok(()), None)) => {
                error_label_for_result.set_label("O Proton terminou, mas o INI não apareceu no prefixo. Confira o log do Proton e tente novamente.");
                status.set_label("");
                install_button.set_sensitive(true);
                gtk::glib::ControlFlow::Break
            }
            Err(mpsc::TryRecvError::Empty) => gtk::glib::ControlFlow::Continue,
            Err(mpsc::TryRecvError::Disconnected) => {
                error_label_for_result.set_label("A instalação foi interrompida antes de retornar um resultado.");
                install_button.set_sensitive(true);
                gtk::glib::ControlFlow::Break
            }
        });
    });

    let close = window.clone();
    let done_initial = dialog_initial.clone();
    done.connect_clicked(move |_| {
        let initial = done_initial.borrow().clone();
        let selected = match collect_optiscaler_settings(
            &initial,
            &fields,
            enabled.is_active(),
            preferred.selected(),
            dll.selected(),
            upgrade.is_active(),
            workaround.is_active(),
        ) {
            Ok(settings) => settings,
            Err(message) => {
                error.set_label(&message);
                return;
            }
        };
        update_optiscaler_summary(&selected, &summary);
        *settings.borrow_mut() = selected;
        close.close();
    });
    window.present();
}

fn collect_optiscaler_settings(
    initial: &OptiScalerSettings,
    fields: &[OptiScalerField],
    enabled: bool,
    preferred: u32,
    dll: u32,
    upgrade: bool,
    workaround: bool,
) -> Result<OptiScalerSettings, String> {
    let mut selected = initial.clone();
    selected.enabled = enabled;
    if selected.enabled != initial.enabled {
        selected.enable_value = if selected.enabled { "1" } else { "0" }.into();
    }
    for field in fields {
        if field.dropdown.selected() == field.initial {
            continue;
        }
        let value = &field.values[field.dropdown.selected() as usize];
        if value.is_empty() {
            selected.values.remove(&field.key);
        } else {
            selected.values.insert(field.key.clone(), value.clone());
        }
    }
    if preferred != 0 {
        let legacy094 = initial.runtime.is_optiscaler_094();
        let modern = !legacy094
            && (initial.runtime.ini_path.is_none()
                || initial.runtime.ini.contains_key("FSR.Fsr4GpuSupport")
                || initial.runtime.ini.contains_key("FSR.Fsr4ForceModel")
                || initial
                    .runtime
                    .declares_enum("Upscalers.Dx12Upscaler", "ffx"));
        let legacy = legacy094
            || initial.runtime.ini.contains_key("FSR.Fsr4ForceEnableInt8")
            || initial.runtime.declares("Upscalers.Dx12Upscaler", "fsr31");
        if preferred == 3 && !modern && !legacy {
            return Err(
                "Não foi possível identificar as opções FSR desta versão instalada.".into(),
            );
        }
        let (dx11, dx12, vulkan) = match preferred {
            2 => ("fsr22", "fsr22", "fsr22"),
            3 if modern => ("ffx_12", "ffx", "ffx_12"),
            3 => ("fsr31_12", "fsr31", "fsr31_12"),
            4 => ("xess", "xess", "xess"),
            5 => ("dlss", "dlss", "dlss"),
            _ => ("auto", "auto", "auto"),
        };
        for (key, value) in [
            ("Upscalers.Dx11Upscaler", dx11),
            ("Upscalers.Dx12Upscaler", dx12),
            ("Upscalers.VulkanUpscaler", vulkan),
        ] {
            selected.values.insert(key.into(), value.into());
        }
    }
    if dll != 0 {
        selected.dll_name = ["", "dxgi.dll", "d3d12.dll", "dbghelp.dll"][dll as usize].into();
    }
    let upgrade_was_active = !initial.fsr4_upgrade.is_empty() && initial.fsr4_upgrade != "0";
    if upgrade != upgrade_was_active {
        selected.fsr4_upgrade = if upgrade { "1" } else { "0" }.into();
    }
    let had_workaround = initial
        .dxil_config
        .split(',')
        .any(|value| value.trim() == "wmma_rdna3_workaround");
    if workaround != had_workaround {
        let mut tokens = initial
            .dxil_config
            .split(',')
            .map(str::trim)
            .filter(|value| !value.is_empty() && *value != "wmma_rdna3_workaround")
            .map(str::to_owned)
            .collect::<Vec<_>>();
        if workaround {
            tokens.push("wmma_rdna3_workaround".into());
        }
        selected.dxil_config = tokens.join(",");
    }
    selected.validate()?;
    Ok(selected)
}

fn install_optiscaler_components(
    app_id: &str,
    proton_tool: &std::path::Path,
    compat_data: &std::path::Path,
    settings: &OptiScalerSettings,
) -> Result<(), String> {
    use std::process::Command;

    let proton = proton_tool.join("proton");
    if !proton.is_file() || !proton_tool.join("protonfixes/upscalers.py").is_file() {
        return Err(
            "A ferramenta selecionada não contém a integração Proton-CachyOS esperada.".into(),
        );
    }
    let steam_root = proton_tool
        .parent()
        .and_then(std::path::Path::parent)
        .ok_or_else(|| {
            "Não foi possível localizar a biblioteca Steam desta ferramenta.".to_owned()
        })?;
    let mut command = Command::new("flatpak-spawn");
    command.arg("--host");
    for (key, value) in settings.environment() {
        if key != "PROTON_USE_OPTISCALER" {
            command.arg(format!("--env={key}={value}"));
        }
    }
    for (key, value) in [
        ("PROTON_USE_OPTISCALER", "1".to_owned()),
        ("STEAM_COMPAT_DATA_PATH", compat_data.display().to_string()),
        (
            "STEAM_COMPAT_CLIENT_INSTALL_PATH",
            steam_root.display().to_string(),
        ),
        ("STEAM_COMPAT_TOOL_PATHS", proton_tool.display().to_string()),
        ("STEAM_COMPAT_APP_ID", app_id.to_owned()),
        ("SteamAppId", app_id.to_owned()),
        ("SteamGameId", app_id.to_owned()),
        // Avoid running game-specific Proton fixes during prefix preparation.
        ("PROTONFIXES_DISABLE", "1".to_owned()),
    ] {
        command.arg(format!("--env={key}={value}"));
    }
    let output = command
        .arg(proton)
        .args(["run", "wineboot", "-u"])
        .output()
        .map_err(|error| format!("Não foi possível iniciar a preparação pelo Proton: {error}"))?;
    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let details = if stderr.trim().is_empty() {
            stdout.trim()
        } else {
            stderr.trim()
        };
        Err(format!(
            "O Proton não conseguiu preparar os componentes ({}): {}",
            output.status,
            details
                .chars()
                .rev()
                .take(1200)
                .collect::<String>()
                .chars()
                .rev()
                .collect::<String>()
        ))
    }
}

fn optiscaler_text(text: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.set_xalign(0.0);
    label.set_hexpand(true);
    label.set_wrap(true);
    label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    // A long path or configuration must not become the window's minimum width.
    label.set_width_chars(0);
    label.set_max_width_chars(1);
    label
}

// These explanations describe requested settings, not verified in-game support.
fn optiscaler_option_help(key: &str, value: &str) -> String {
    let text = if value.is_empty() {
        "Não substitui este ajuste pelo perfil do Adrenalina. Usa o valor já salvo no arquivo do OptiScaler."
    } else if value == "auto" {
        "Envia a opção Automático ao iniciar. O OptiScaler escolhe o comportamento conforme o jogo, a versão instalada e os componentes disponíveis."
    } else {
        match (key, value) {
            ("Upscaling", "keep") => {
                "Não troca o método de reconstrução já salvo. Cada tipo de renderização do jogo continua com sua configuração atual."
            }
            ("Upscaling", "fsr22") => {
                "Reconstrói a imagem com AMD FSR 2.2: o jogo renderiza em resolução menor para reduzir o trabalho da GPU. Não cria quadros extras."
            }
            ("Upscaling", "ffx") => {
                "Seleciona a família AMD FSR para reconstruir a imagem. A seção Atualização e compatibilidade FSR 4 controla a solicitação de substituir FSR 3 por FSR 4. Escolher este método não garante FSR 4 nem ativa geração de quadros."
            }
            ("Upscaling", "xess") => {
                "Reconstrói a imagem com Intel XeSS. A execução e o desempenho dependem da GPU e das bibliotecas instaladas. Não ativa geração de quadros."
            }
            ("Upscaling", "dlss") => {
                "Reconstrói a imagem com NVIDIA DLSS. Exige uma GPU NVIDIA RTX compatível e os componentes correspondentes; não é uma opção de reconstrução para a RX 6650 XT."
            }
            ("FrameGen.Enabled", "true") => {
                "Solicita quadros intermediários para aumentar a fluidez aparente. O jogo e os métodos de entrada e saída precisam ser compatíveis; isso não equivale a aumentar os FPS renderizados pelo jogo."
            }
            ("FrameGen.Enabled", "false") => {
                "Desliga a geração de quadros pelo OptiScaler. A reconstrução de imagem pode continuar ativa de forma independente."
            }
            ("FrameGen.FGInput", "nofg") => {
                "Não usa uma fonte de dados para geração de quadros. Escolha isto para não fornecer uma entrada de geração ao OptiScaler."
            }
            ("FrameGen.FGInput", "dlssg") => {
                "Recebe os dados da opção DLSS Frame Generation oferecida pelo jogo através do Streamline. A tecnologia que produzirá os quadros é escolhida no seletor seguinte."
            }
            ("FrameGen.FGInput", "fsrfg") => {
                "Recebe os dados da geração de quadros FSR oferecida pelo jogo. Use quando essa for a integração presente nas configurações do jogo."
            }
            ("FrameGen.FGInput", "fsrfg30") => {
                "Usa a integração antiga de geração de quadros FSR 3.0 do jogo. É uma escolha de compatibilidade para jogos que oferecem essa versão."
            }
            ("FrameGen.FGInput", "upscaler") => {
                "OptiFG aproveita os dados da reconstrução de imagem para tentar gerar quadros mesmo sem geração nativa no jogo. A compatibilidade e os artefatos visuais variam por jogo."
            }
            ("FrameGen.FGInput", "nvngxfg") => {
                "Recebe a integração de geração de quadros NVNGX do jogo. A substituição dessa integração pode ser escolhida em Compatibilidade avançada."
            }
            ("FrameGen.FGInput", "nukems") => {
                "Usa a integração DLSSG com a substituição Nukem disponível nesta versão. Requer os componentes correspondentes."
            }
            ("FrameGen.FGInput", "xefg") => {
                "Recebe os dados da geração de quadros XeSS oferecida pelo jogo. A opção só aparece quando a versão instalada declara essa entrada."
            }
            ("FrameGen.FGOutput", "nofg") => {
                "Não produz quadros extras pelo OptiScaler, mesmo que o jogo forneça dados de entrada."
            }
            ("FrameGen.FGOutput", "fsrfg") => {
                "Produz os quadros extras com a integração de geração FSR disponível. É independente da marca do método de entrada selecionado acima."
            }
            ("FrameGen.FGOutput", "xefg") => {
                "Produz quadros extras com XeSS Frame Generation. Esta integração não atende jogos com renderização Vulkan; exige componentes e jogo compatíveis."
            }
            ("FrameGen.FGOutput", "dlssg") => {
                "Encaminha a geração para a integração DLSSG. Exige os componentes Streamline/NVNGX; uma substituição configurada pode mudar quem efetivamente gera os quadros."
            }
            ("FrameGen.FGOutput", "nukems") => {
                "Produz quadros pela substituição DLSSG-para-FSR3 de Nukem. Requer a versão e os arquivos compatíveis."
            }
            ("FrameGen.FGNvngxReplacement", "None") => {
                "Não substitui o provedor NVNGX. Preserva o caminho original dessa integração e seus requisitos de hardware."
            }
            ("FrameGen.FGNvngxReplacement", provider) => {
                return format!(
                    "Seleciona {provider} como implementação de substituição NVNGX. Só se aplica quando essa integração é usada; exige os arquivos desse provedor. Não escolhe automaticamente uma combinação compatível."
                );
            }
            ("FSR.Fsr4ForceEnableInt8", "true") => {
                "Força o modelo FSR 4 que faz cálculos com inteiros de 8 bits (INT8). É uma tentativa de compatibilidade em vez do modelo FP8; pode falhar ou ter desempenho/qualidade diferentes. Não garante FSR 4 na RX 6650 XT."
            }
            ("FSR.Fsr4ForceEnableInt8", "false") => {
                "Não obriga o uso de INT8. Deixa a integração seguir sua seleção normal de modelo; isso não desliga a reconstrução FSR."
            }
            ("FSR.Fsr4Update", "true") => {
                "Solicita a substituição pelo provedor FSR 4 do driver. Com OptiScaler 0.9.4 e INT8, o Adrenalina desativa esse caminho e usa o SDK local compatível. Isso não é geração de quadros."
            }
            ("FSR.Fsr4Update", "false") => {
                "Não solicita a atualização pelo driver. A reconstrução pelo SDK local, inclusive FSR 4 INT8 quando compatível, continua podendo funcionar. Esse ajuste desligado não significa que o FSR 4 local está desligado."
            }
            ("FSR.Fsr4GpuSupport" | "FSR.Fsr4ForceModel", "1") => {
                "Solicita o modelo FP8, que usa números de ponto flutuante de 8 bits. Exige hardware/driver compatível; forçar a opção não adiciona esse suporte à GPU."
            }
            ("FSR.Fsr4GpuSupport" | "FSR.Fsr4ForceModel", "2") => {
                "Solicita o modelo INT8, que usa cálculos com inteiros de 8 bits. É uma alternativa experimental de compatibilidade, sem garantia de funcionamento ou ganho de desempenho."
            }
            ("FSR.Fsr4GpuSupport", "3") => {
                "Solicita a variante INT8 identificada por esta versão como RDNA 2. Exige a implementação correspondente; o nome da arquitetura não confirma que o jogo conseguirá usá-la."
            }
            ("FSR.Fsr4GpuSupport", "4") => {
                "Solicita a variante INT8 Lite declarada nesta versão. O resultado depende dos componentes instalados e da GPU."
            }
            ("FSR.UpscalerIndex", index) => {
                return format!(
                    "Escolhe a implementação interna de número {index}. O arquivo instalado não fornece aqui um nome confiável para esse índice. Mantenha a escolha automática se não souber qual implementação sua versão associa a ele."
                );
            }
            ("Spoofing.StreamlineSpoofing", "true") => {
                "Apresenta uma identificação de GPU modificada à integração Streamline para contornar verificações de compatibilidade. Não transforma a GPU em uma RTX nem adiciona recursos de hardware."
            }
            ("Spoofing.StreamlineSpoofing", "false") => {
                "Não solicita essa simulação de identificação para o Streamline. Verificações originais do jogo podem continuar limitando opções."
            }
            ("fakenvapi.ForceReflex", "0") => {
                "Segue a configuração de Reflex feita no próprio jogo, sem obrigar o recurso a ficar ligado ou desligado pelo perfil."
            }
            ("fakenvapi.ForceReflex", "1") => {
                "Solicita que a integração fakenvapi mantenha Reflex desligado, mesmo que a opção do jogo peça para ligar."
            }
            ("fakenvapi.ForceReflex", "2") => {
                "Solicita Reflex ligado pela integração fakenvapi para tentar reduzir o atraso dos comandos. Depende de o jogo usar a integração; não garante redução de latência."
            }
            ("fakenvapi.ForceLatencyFlex", "true") => {
                "Solicita LatencyFlex para controlar a fila de trabalho e tentar reduzir o atraso dos comandos. Requer integração compatível; não é um multiplicador de FPS."
            }
            ("fakenvapi.ForceLatencyFlex", "false") => {
                "Não força LatencyFlex por esta opção. A configuração de Reflex e outros mecanismos de latência permanecem separadas."
            }
            ("fakenvapi.LatencyFlexMode", "0") => {
                "Seleciona o modo conservador do LatencyFlex. É um comportamento de compatibilidade da integração, não uma quantidade de quadros a gerar."
            }
            ("fakenvapi.LatencyFlexMode", "1") => {
                "Seleciona o modo agressivo do LatencyFlex. Compare estabilidade e resposta no jogo; o nome não garante menor latência em todos os casos."
            }
            ("fakenvapi.LatencyFlexMode", "2") => {
                "Usa o modo que se baseia nos identificadores de quadros do Reflex. Só é relevante quando o jogo fornece esses dados à integração."
            }
            ("Plugins.LoadAsiPlugins", "true") => {
                "Permite carregar plugins de modificação no formato ASI através do OptiScaler. Não instala plugins nem é necessário apenas para escolher um upscaler."
            }
            ("Plugins.LoadAsiPlugins", "false") => {
                "Não carrega os plugins ASI por esse mecanismo do OptiScaler."
            }
            ("Menu.Scale", scale) => {
                return format!(
                    "Define o tamanho da interface do OptiScaler dentro do jogo com fator {scale}. Não altera a resolução do jogo ou a qualidade da reconstrução."
                );
            }
            ("Menu.ShortcutKey", "0x24") => {
                "Usa a tecla Home para abrir o menu do OptiScaler dentro do jogo. O vkBasalt também pode usar Home para alternar efeitos; evite usar o mesmo atalho nos dois."
            }
            ("Menu.ShortcutKey", "0x2D") => {
                "Usa a tecla Insert para abrir o menu do OptiScaler dentro do jogo. Não é o atalho de ativar a geração de quadros."
            }
            ("Menu.ShortcutKey", "-1") => {
                "Desativa este atalho de abertura do menu. Não desliga o OptiScaler nem a geração de quadros."
            }
            ("Log.LogToFile", "true") => {
                "Grava mensagens de diagnóstico do OptiScaler em arquivo para investigar carregamento e falhas. Não ativa nenhum efeito visual."
            }
            ("Log.LogToFile", "false") => {
                "Desliga a gravação de diagnóstico em arquivo por esta opção."
            }
            ("Log.LogLevel", "0") => {
                "Trace registra o máximo de detalhes para investigar problemas; pode gerar arquivos grandes e trabalho extra."
            }
            ("Log.LogLevel", "1") => {
                "Debug registra detalhes de execução para investigação de problemas, além das mensagens normais."
            }
            ("Log.LogLevel", "2") => {
                "Info registra mensagens normais de funcionamento e os problemas mais importantes."
            }
            ("Log.LogLevel", "3") => {
                "Registra avisos e erros, reduzindo as mensagens de funcionamento normal."
            }
            ("Log.LogLevel", "4") => {
                "Registra apenas erros, com menos contexto para investigar o que aconteceu."
            }
            _ => {
                return format!(
                    "Valor personalizado salvo: {value}. Ele é preservado sem conversão; consulte a documentação da versão instalada antes de substituí-lo."
                );
            }
        }
    };
    text.into()
}

fn optiscaler_choice(key: &str, value: &str, title: &str) -> String {
    format!("{title}\n{}", optiscaler_option_help(key, value))
}

fn append_optiscaler_selection_help(parent: &gtk::Box, dropdown: &gtk::DropDown) {
    let help = optiscaler_text("");
    help.add_css_class("ember-optiscaler-muted");
    let update = |dropdown: &gtk::DropDown, label: &gtk::Label| {
        let text = dropdown
            .selected_item()
            .and_downcast::<gtk::StringObject>()
            .map(|item| {
                item.string()
                    .split_once('\n')
                    .map(|(_, help)| help.to_owned())
                    .unwrap_or_default()
            })
            .unwrap_or_default();
        label.set_label(&text);
        label.set_visible(!text.is_empty());
    };
    update(dropdown, &help);
    let weak = help.downgrade();
    dropdown.connect_selected_notify(move |dropdown| {
        if let Some(help) = weak.upgrade() {
            update(dropdown, &help);
        }
    });
    parent.append(&help);
}

fn optiscaler_dropdown_factory(dropdown: &gtk::DropDown) {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let label = gtk::Label::new(None);
        label.set_xalign(0.0);
        label.set_hexpand(true);
        label.set_width_chars(0);
        label.set_max_width_chars(20);
        label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        item.set_child(Some(&label));
    });
    factory.connect_bind(|_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let Some(value) = item.item().and_downcast::<gtk::StringObject>() else {
            return;
        };
        let Some(label) = item.child().and_downcast::<gtk::Label>() else {
            return;
        };
        let text = value.string();
        label.set_label(
            text.split_once('\n')
                .map(|(title, _)| title)
                .unwrap_or(&text),
        );
        label.set_tooltip_text(Some(&text));
    });
    dropdown.set_factory(Some(&factory));
    let popup = gtk::SignalListItemFactory::new();
    popup.connect_setup(|_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let label = optiscaler_text("");
        label.set_max_width_chars(42);
        label.set_margin_top(6);
        label.set_margin_bottom(6);
        item.set_child(Some(&label));
    });
    popup.connect_bind(|_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let Some(value) = item.item().and_downcast::<gtk::StringObject>() else {
            return;
        };
        if let Some(label) = item.child().and_downcast::<gtk::Label>() {
            let text = value.string();
            if let Some((title, description)) = text.split_once('\n') {
                label.set_markup(&format!(
                    "<b>{}</b>\n<span size=\"small\">{}</span>",
                    gtk::glib::markup_escape_text(title),
                    gtk::glib::markup_escape_text(description)
                ));
            } else {
                label.set_label(&text);
            }
        }
    });
    dropdown.set_list_factory(Some(&popup));
}

fn add_optiscaler_section(
    parent: &gtk::FlowBox,
    title: &str,
    rows: &[(&str, &gtk::DropDown)],
) -> gtk::Box {
    let card = gtk::Box::new(gtk::Orientation::Vertical, 14);
    card.set_hexpand(true);
    card.set_vexpand(true);
    card.add_css_class("ember-optiscaler-card");
    let heading = gtk::Label::new(Some(title));
    heading.set_xalign(0.0);
    heading.add_css_class("ember-optiscaler-section-title");
    card.append(&heading);
    let grid = gtk::Grid::new();
    grid.set_column_spacing(14);
    grid.set_row_spacing(14);
    grid.set_column_homogeneous(true);
    for (index, (label_text, dropdown)) in rows.iter().enumerate() {
        let field = gtk::Box::new(gtk::Orientation::Vertical, 6);
        field.set_hexpand(true);
        let label = optiscaler_text(label_text);
        label.add_css_class("ember-optiscaler-field-label");
        field.append(&label);
        dropdown.set_hexpand(true);
        dropdown.set_size_request(0, -1);
        optiscaler_dropdown_factory(dropdown);
        field.append(*dropdown);
        append_optiscaler_selection_help(&field, dropdown);
        // A single field spans its card, and pairs use equal-width columns.
        let column = (index % 2) as i32;
        let row = (index / 2) as i32;
        let span = if rows.len() == 1 { 2 } else { 1 };
        grid.attach(&field, column, row, span, 1);
    }
    card.append(&grid);
    parent.insert(&card, -1);
    card
}

fn show_vkbasalt_effect_selector(
    parent: &gtk::Window,
    selected: Rc<RefCell<BTreeSet<String>>>,
    summary: gtk::Label,
) {
    let window = gtk::Window::builder()
        .title("Efeitos do vkBasalt")
        .transient_for(parent)
        .modal(true)
        .default_width(760)
        .default_height(700)
        .build();
    let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
    content.set_margin_top(18);
    content.set_margin_bottom(18);
    content.set_margin_start(18);
    content.set_margin_end(18);
    let description = gtk::Label::new(Some(
        "Escolha os efeitos para este jogo. Eles serão aplicados ao clicar em Aplicar mudanças; durante o jogo, pressione Home para comparar com a imagem original. Alguns shaders dependem de dados de profundidade e podem variar conforme o jogo.",
    ));
    description.set_halign(gtk::Align::Start);
    description.set_wrap(true);
    description.add_css_class("ember-muted");
    content.append(&description);

    let search = gtk::SearchEntry::new();
    search.set_placeholder_text(Some("Buscar efeito"));
    content.append(&search);

    let grid = gtk::Grid::new();
    grid.set_column_spacing(10);
    grid.set_row_spacing(5);
    grid.set_column_homogeneous(true);
    let mut checks = Vec::new();
    for (index, effect) in super::mangohud_setup::VK_BASALT_RESHADE_EFFECTS
        .iter()
        .enumerate()
    {
        let check = gtk::CheckButton::with_label(effect.name);
        check.add_css_class("ember-vkbasalt-effect-toggle");
        check.set_active(selected.borrow().contains(effect.name));
        let name = effect.name.to_owned();
        let selected_for_toggle = selected.clone();
        let summary_for_toggle = summary.clone();
        check.connect_toggled(move |check| {
            let mut active = selected_for_toggle.borrow_mut();
            if check.is_active() {
                active.insert(name.clone());
            } else {
                active.remove(&name);
            }
            update_vkbasalt_effects_summary(&active, &summary_for_toggle);
        });
        grid.attach(&check, (index % 4) as i32, (index / 4) as i32, 1, 1);
        checks.push((effect.name, check));
    }

    let search_checks = checks.clone();
    let search_grid = grid.clone();
    search.connect_search_changed(move |search| {
        let query = search.text().to_string().to_lowercase();
        while let Some(child) = search_grid.first_child() {
            search_grid.remove(&child);
        }
        let mut visible_index = 0;
        for (name, check) in &search_checks {
            if name.to_lowercase().contains(&query) {
                check.set_visible(true);
                search_grid.attach(check, visible_index % 4, visible_index / 4, 1, 1);
                visible_index += 1;
            } else {
                check.set_visible(false);
            }
        }
    });
    let scroll = gtk::ScrolledWindow::new();
    scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroll.set_vexpand(true);
    scroll.set_child(Some(&grid));
    scroll.add_css_class("ember-vkbasalt-effect-list");
    content.append(&scroll);

    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let clear = gtk::Button::with_label("Limpar seleção");
    let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    let done = gtk::Button::with_label("Concluído");
    done.add_css_class("suggested-action");
    buttons.append(&clear);
    buttons.append(&spacer);
    buttons.append(&done);
    content.append(&buttons);

    let clear_checks = checks;
    clear.connect_clicked(move |_| {
        for (_, check) in &clear_checks {
            check.set_active(false);
        }
    });
    let close_window = window.clone();
    done.connect_clicked(move |_| close_window.close());
    window.set_child(Some(&content));
    window.present();
}

fn setting_row(
    title: &str,
    icon_bytes: &'static [u8],
    control: &impl IsA<gtk::Widget>,
    description: &str,
) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    row.set_hexpand(true);
    row.set_halign(gtk::Align::Fill);
    row.add_css_class("ember-game-setting-row");
    row.append(&setting_image(icon_bytes));
    let copy = gtk::Box::new(gtk::Orientation::Vertical, 3);
    copy.set_hexpand(true);
    let title = gtk::Label::new(Some(title));
    title.set_halign(gtk::Align::Start);
    title.add_css_class("ember-game-setting-title");
    copy.append(&title);
    if !description.is_empty() {
        let description_label = gtk::Label::new(Some(description));
        description_label.set_halign(gtk::Align::Start);
        description_label.set_wrap(true);
        description_label.add_css_class("ember-muted");
        copy.append(&description_label);
    }
    row.append(&copy);
    control.set_valign(gtk::Align::Center);
    row.append(control);
    row
}

fn setting_icon(name: &str) -> gtk::Image {
    let icon = gtk::Image::from_icon_name(name);
    icon.set_pixel_size(18);
    icon.set_valign(gtk::Align::Center);
    icon.add_css_class("ember-game-setting-icon");
    icon
}

fn setting_image(bytes: &'static [u8]) -> gtk::Image {
    let texture = gtk::gdk::Texture::from_bytes(&gtk::glib::Bytes::from_static(bytes))
        .expect("generated game setting icon should be loadable");
    let icon = gtk::Image::from_paintable(Some(&texture));
    icon.set_pixel_size(24);
    icon.set_valign(gtk::Align::Center);
    icon.add_css_class("ember-game-setting-icon");
    icon
}

fn set_resolution_dropdown_factory(dropdown: &gtk::DropDown) {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, item| {
        let Ok(item) = item.clone().downcast::<gtk::ListItem>() else {
            return;
        };
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        row.set_hexpand(true);
        row.add_css_class("ember-resolution-option");
        let icon = gtk::DrawingArea::new();
        icon.set_content_width(20);
        icon.set_content_height(20);
        icon.set_valign(gtk::Align::Center);
        icon.add_css_class("ember-resolution-icon");
        icon.set_valign(gtk::Align::Center);
        let text = gtk::Box::new(gtk::Orientation::Vertical, 2);
        text.set_hexpand(true);
        let title = gtk::Label::new(None);
        title.set_halign(gtk::Align::Start);
        title.add_css_class("ember-resolution-option-title");
        let description = gtk::Label::new(None);
        description.set_halign(gtk::Align::Start);
        description.add_css_class("ember-resolution-option-description");
        text.append(&title);
        text.append(&description);
        let resolution = gtk::Label::new(None);
        resolution.set_halign(gtk::Align::End);
        resolution.set_valign(gtk::Align::Center);
        resolution.add_css_class("ember-resolution-badge");
        row.append(&icon);
        row.append(&text);
        row.append(&resolution);
        item.set_child(Some(&row));
    });
    factory.connect_bind(move |_, item| {
        let Ok(item) = item.clone().downcast::<gtk::ListItem>() else {
            return;
        };
        let Some(row) = item
            .child()
            .and_then(|child| child.downcast::<gtk::Box>().ok())
        else {
            return;
        };
        let Some(icon) = row
            .first_child()
            .and_then(|child| child.downcast::<gtk::DrawingArea>().ok())
        else {
            return;
        };
        let Some(text) = icon
            .next_sibling()
            .and_then(|child| child.downcast::<gtk::Box>().ok())
        else {
            return;
        };
        if let Some(value) = item
            .item()
            .and_then(|value| value.downcast::<gtk::StringObject>().ok())
        {
            let parts = value.string();
            let mut parts = parts.splitn(3, '|');
            let title = parts.next().unwrap_or_default();
            let description = parts.next().unwrap_or_default();
            let resolution_text = parts.next().unwrap_or_default();
            if let Some(title_label) = text
                .first_child()
                .and_then(|child| child.downcast::<gtk::Label>().ok())
            {
                title_label.set_text(title);
            }
            if let Some(description_label) = text
                .last_child()
                .and_then(|child| child.downcast::<gtk::Label>().ok())
            {
                description_label.set_text(description);
            }
            if let Some(resolution) = text
                .next_sibling()
                .and_then(|child| child.downcast::<gtk::Label>().ok())
            {
                resolution.set_text(resolution_text);
            }
        }
        let icon_index = item.position() as usize;
        icon.set_draw_func(move |_, context, width, height| {
            draw_resolution_icon(context, width, height, icon_index);
        });
    });
    dropdown.set_list_factory(Some(&factory));

    let selected_factory = gtk::SignalListItemFactory::new();
    selected_factory.connect_setup(|_, item| {
        let Ok(item) = item.clone().downcast::<gtk::ListItem>() else {
            return;
        };
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        row.add_css_class("ember-resolution-selected");
        row.set_valign(gtk::Align::Center);
        let icon = gtk::DrawingArea::new();
        icon.set_content_width(18);
        icon.set_content_height(18);
        icon.set_halign(gtk::Align::Center);
        icon.set_valign(gtk::Align::Center);
        icon.set_size_request(18, 18);
        icon.add_css_class("ember-resolution-icon");
        let label = gtk::Label::new(None);
        label.set_halign(gtk::Align::Start);
        label.set_valign(gtk::Align::Center);
        label.set_hexpand(true);
        label.set_single_line_mode(true);
        label.add_css_class("ember-resolution-selected-label");
        row.append(&icon);
        row.append(&label);
        item.set_child(Some(&row));
    });
    selected_factory.connect_bind(move |_, item| {
        let Ok(item) = item.clone().downcast::<gtk::ListItem>() else {
            return;
        };
        let Some(row) = item
            .child()
            .and_then(|child| child.downcast::<gtk::Box>().ok())
        else {
            return;
        };
        let Some(icon) = row
            .first_child()
            .and_then(|child| child.downcast::<gtk::DrawingArea>().ok())
        else {
            return;
        };
        let Some(label) = icon
            .next_sibling()
            .and_then(|child| child.downcast::<gtk::Label>().ok())
        else {
            return;
        };
        if let Some(value) = item
            .item()
            .and_then(|value| value.downcast::<gtk::StringObject>().ok())
        {
            let parts = value.string();
            let mut parts = parts.splitn(3, '|');
            let title = parts.next().unwrap_or_default();
            let _description = parts.next();
            let resolution = parts.next().unwrap_or_default();
            label.set_text(&format!("{title} · {resolution}"));
        }
        let icon_index = item.position() as usize;
        icon.set_draw_func(move |_, context, width, height| {
            draw_resolution_icon(context, width, height, icon_index);
        });
    });
    dropdown.set_factory(Some(&selected_factory));
}

fn draw_resolution_icon(context: &gtk::cairo::Context, width: i32, height: i32, kind: usize) {
    let scale = f64::from(width.min(height).max(1)) / 20.0;
    let center = 10.0 * scale;
    context.scale(scale, scale);
    context.set_line_width(1.7);
    context.set_line_cap(gtk::cairo::LineCap::Round);
    context.set_line_join(gtk::cairo::LineJoin::Round);
    let accent = match kind {
        0 => (0.82, 0.30, 0.35),
        1 => (0.76, 0.35, 0.39),
        2 => (0.70, 0.70, 0.72),
        3 => (0.84, 0.34, 0.39),
        4 => (0.86, 0.30, 0.36),
        _ => (0.62, 0.60, 0.63),
    };
    context.set_source_rgba(accent.0, accent.1, accent.2, 0.82);
    match kind {
        0 => {
            context.arc(
                center,
                center,
                7.0,
                std::f64::consts::PI,
                2.0 * std::f64::consts::PI,
            );
            let _ = context.stroke();
            context.move_to(center, center);
            context.line_to(14.8, 6.0);
            let _ = context.stroke();
            context.arc(center, center, 1.2, 0.0, 2.0 * std::f64::consts::PI);
            let _ = context.fill();
        }
        1 => {
            for (y, knob_x) in [(5.0, 7.0), (10.0, 13.0), (15.0, 9.0)] {
                context.move_to(3.0, y);
                context.line_to(17.0, y);
                let _ = context.stroke();
                context.arc(knob_x, y, 1.8, 0.0, 2.0 * std::f64::consts::PI);
                let _ = context.fill();
            }
        }
        2 => {
            context.rectangle(3.0, 3.5, 14.0, 10.0);
            let _ = context.stroke();
            context.move_to(center, 13.5);
            context.line_to(center, 17.0);
            context.move_to(7.0, 17.0);
            context.line_to(13.0, 17.0);
            let _ = context.stroke();
        }
        3 => {
            context.move_to(center, 2.5);
            context.line_to(17.5, center);
            context.line_to(center, 17.5);
            context.line_to(2.5, center);
            context.close_path();
            let _ = context.stroke();
            context.move_to(center, 6.0);
            context.line_to(center, 14.0);
            context.move_to(6.0, center);
            context.line_to(14.0, center);
            let _ = context.stroke();
        }
        4 => {
            context.move_to(center, 2.0);
            context.line_to(12.0, 8.0);
            context.line_to(18.0, center);
            context.line_to(12.0, 12.0);
            context.line_to(center, 18.0);
            context.line_to(8.0, 12.0);
            context.line_to(2.0, center);
            context.line_to(8.0, 8.0);
            context.close_path();
            let _ = context.stroke();
            context.arc(center, center, 1.3, 0.0, 2.0 * std::f64::consts::PI);
            let _ = context.fill();
        }
        _ => {
            for (x, y) in [(4.0, 5.0), (16.0, 8.0), (7.0, 15.0)] {
                context.arc(x, y, 1.5, 0.0, 2.0 * std::f64::consts::PI);
                let _ = context.stroke();
            }
            context.move_to(5.5, 5.5);
            context.line_to(14.5, 7.5);
            context.line_to(7.8, 13.7);
            let _ = context.stroke();
        }
    }
}

fn set_dropdown_icon_factory(dropdown: &gtk::DropDown, icon_names: &[&'static str]) {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, item| {
        let Ok(item) = item.clone().downcast::<gtk::ListItem>() else {
            return;
        };
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 9);
        let icon = gtk::Image::new();
        icon.set_pixel_size(16);
        icon.add_css_class("ember-game-setting-icon");
        let label = gtk::Label::new(None);
        label.set_halign(gtk::Align::Start);
        row.append(&icon);
        row.append(&label);
        item.set_child(Some(&row));
    });
    let icons = icon_names.to_vec();
    factory.connect_bind(move |_, item| {
        let Ok(item) = item.clone().downcast::<gtk::ListItem>() else {
            return;
        };
        let Some(row) = item
            .child()
            .and_then(|child| child.downcast::<gtk::Box>().ok())
        else {
            return;
        };
        let Some(icon) = row
            .first_child()
            .and_then(|child| child.downcast::<gtk::Image>().ok())
        else {
            return;
        };
        let Some(label) = icon
            .next_sibling()
            .and_then(|child| child.downcast::<gtk::Label>().ok())
        else {
            return;
        };
        if let Some(value) = item
            .item()
            .and_then(|value| value.downcast::<gtk::StringObject>().ok())
        {
            label.set_text(value.string().as_str());
        }
        icon.set_icon_name(icons.get(item.position() as usize).copied());
    });
    dropdown.set_factory(Some(&factory));
    dropdown.set_list_factory(Some(&factory));
}

fn update_resolution_controls(
    mode: &gtk::DropDown,
    game_width: &gtk::SpinButton,
    game_height: &gtk::SpinButton,
    output_width: &gtk::SpinButton,
    output_height: &gtk::SpinButton,
    render_row: &gtk::Box,
    _native_resolution: (i32, i32),
) {
    let active = resolution_mode_id(mode.selected());
    let preset = match active {
        Some("fps") => Some(0.5),
        Some("balanced") => Some(2.0 / 3.0),
        Some("quality") => Some(1.5),
        Some("max") => Some(2.0),
        Some("native") => Some(1.0),
        _ => None,
    };
    if let Some(scale) = preset {
        game_width.set_value(
            (f64::from(output_width.value_as_int()) * scale)
                .round()
                .clamp(320.0, 16384.0),
        );
        game_height.set_value(
            (f64::from(output_height.value_as_int()) * scale)
                .round()
                .clamp(320.0, 16384.0),
        );
    }
    let custom = active == Some("custom");
    render_row.set_visible(custom);
    game_width.set_sensitive(custom);
    game_height.set_sensitive(custom);
}

fn update_resolution_preset_labels(
    model: &gtk::StringList,
    output_width: &gtk::SpinButton,
    output_height: &gtk::SpinButton,
    game_width: &gtk::SpinButton,
    game_height: &gtk::SpinButton,
    native_resolution: (i32, i32),
) {
    let output = (output_width.value_as_int(), output_height.value_as_int());
    let scaled = |factor: f64| {
        (
            (f64::from(output.0) * factor).round() as i32,
            (f64::from(output.1) * factor).round() as i32,
        )
    };
    let custom = (game_width.value_as_int(), game_height.value_as_int());
    let options = [
        ("Mais FPS", "FSR 1.0 · 50% da saída", scaled(0.5)),
        ("Equilibrado", "FSR 1.0 · 67% da saída", scaled(2.0 / 3.0)),
        ("Nativa", "Sem upscaling", native_resolution),
        ("Mais qualidade", "Supersampling · 150%", scaled(1.5)),
        ("Qualidade máxima", "Supersampling · 200%", scaled(2.0)),
        ("Personalizada", "Escala manual", custom),
    ];
    let labels: Vec<String> = options
        .into_iter()
        .map(|(title, description, (width, height))| {
            format!("{title}|{description}|{width}×{height}")
        })
        .collect();
    let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
    model.splice(0, 6, &labels);
}

fn resolution_mode_id(selected: u32) -> Option<&'static str> {
    match selected {
        0 => Some("fps"),
        1 => Some("balanced"),
        2 => Some("native"),
        3 => Some("quality"),
        4 => Some("max"),
        5 => Some("custom"),
        _ => None,
    }
}

fn monitor_pixel_dimensions(width: i32, height: i32, scale: f64) -> Option<(i32, i32)> {
    if width <= 0 || height <= 0 || !scale.is_finite() || scale <= 0.0 {
        return None;
    }

    let width = (f64::from(width) * scale).round();
    let height = (f64::from(height) * scale).round();
    if width > f64::from(i32::MAX) || height > f64::from(i32::MAX) {
        return None;
    }

    Some((width as i32, height as i32))
}

#[cfg(test)]
mod monitor_pixel_dimension_tests {
    use super::monitor_pixel_dimensions;

    #[test]
    fn fractional_scale_uses_physical_pixels_instead_of_ceiling_scale_factor() {
        assert_eq!(
            monitor_pixel_dimensions(1536, 864, 5.0 / 3.0),
            Some((2560, 1440))
        );
    }

    #[test]
    fn integer_scale_is_supported() {
        assert_eq!(
            monitor_pixel_dimensions(1920, 1080, 1.0),
            Some((1920, 1080))
        );
        assert_eq!(monitor_pixel_dimensions(1280, 720, 2.0), Some((2560, 1440)));
    }

    #[test]
    fn invalid_monitor_geometry_or_scale_is_rejected() {
        assert_eq!(monitor_pixel_dimensions(0, 1080, 1.0), None);
        assert_eq!(monitor_pixel_dimensions(1920, 1080, f64::NAN), None);
        assert_eq!(monitor_pixel_dimensions(1920, 1080, 0.0), None);
    }
}

#[cfg(test)]
mod optiscaler_help_tests {
    use super::*;

    #[test]
    fn leaving_a_setting_alone_and_requesting_auto_have_different_explanations() {
        let keep = optiscaler_option_help("FSR.Fsr4ForceEnableInt8", "");
        let automatic = optiscaler_option_help("FSR.Fsr4ForceEnableInt8", "auto");
        assert!(keep.contains("Não substitui"));
        assert!(automatic.contains("Envia"));
        assert_ne!(keep, automatic);
    }

    #[test]
    fn int8_explains_the_number_format_and_does_not_claim_gpu_support() {
        let help = optiscaler_option_help("FSR.Fsr4ForceEnableInt8", "true");
        assert!(help.contains("inteiros de 8 bits"));
        assert!(help.contains("Não garante"));
        assert!(optiscaler_option_help("FSR.Fsr4ForceEnableInt8", "false").contains("não desliga"));
    }

    #[test]
    fn custom_values_stay_visible_without_an_invented_definition() {
        let text = optiscaler_choice("Future.NewSetting", "vendor-mode", "Personalizado");
        let (title, help) = text.split_once('\n').unwrap();
        assert_eq!(title, "Personalizado");
        assert!(help.contains("vendor-mode"));
        assert!(help.contains("preservado sem conversão"));
    }
}

#[cfg(test)]
mod apply_message_tests {
    use super::*;

    #[test]
    fn successful_completion_survives_sender_shutdown() {
        let (tx, rx) = mpsc::channel();
        tx.send(GameApplyMessage::Progress("Baixando".into(), Some(0.5)))
            .unwrap();
        tx.send(GameApplyMessage::Finished(Ok(
            "Proton instalado e selecionado".into(),
        )))
        .unwrap();
        drop(tx);
        let (messages, finished) = collect_apply_messages(&rx);
        assert!(finished);
        assert_eq!(messages.len(), 2);
        assert!(
            matches!(messages.last(), Some(GameApplyMessage::Finished(Ok(text))) if text == "Proton instalado e selecionado")
        );
    }

    #[test]
    fn real_error_is_preserved_after_sender_shutdown() {
        let (tx, rx) = mpsc::channel();
        tx.send(GameApplyMessage::Finished(Err("checksum inválido".into())))
            .unwrap();
        drop(tx);
        let (messages, finished) = collect_apply_messages(&rx);
        assert!(finished);
        assert_eq!(messages.len(), 1);
        assert!(
            matches!(&messages[0], GameApplyMessage::Finished(Err(text)) if text == "checksum inválido")
        );
    }

    #[test]
    fn early_sender_shutdown_reports_interruption() {
        let (tx, rx) = mpsc::channel();
        drop(tx);
        let (messages, finished) = collect_apply_messages(&rx);
        assert!(finished);
        assert!(
            matches!(&messages[0], GameApplyMessage::Finished(Err(text)) if text.contains("interrompida"))
        );
    }

    #[test]
    fn an_open_channel_without_messages_is_still_pending() {
        let (_tx, rx) = mpsc::channel();
        let (messages, finished) = collect_apply_messages(&rx);
        assert!(messages.is_empty());
        assert!(!finished);
    }
}

#[cfg(all(test, feature = "gtk-tests"))]
mod optiscaler_layout_tests {
    use super::*;

    #[test]
    fn optiscaler_dialog_fits_wide_and_compact_windows() {
        gtk::init().expect("GTK display required (Broadway is supported)");
        adw::init().unwrap();
        adw::StyleManager::default().set_color_scheme(adw::ColorScheme::ForceDark);
        let display = gtk::gdk::Display::default().unwrap();
        let css = gtk::CssProvider::new();
        css.load_from_data(include_str!("../ember.css"));
        gtk::style_context_add_provider_for_display(
            &display,
            &css,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        let parent = gtk::Window::new();
        parent.present();
        let mut settings = OptiScalerSettings::default();
        settings.runtime.supported = true;
        settings.runtime.ffx4_upgrade_supported = true;
        settings.runtime.optiscaler_version = Some([0, 9, 4, 0]);
        settings.runtime.ini_path = Some("/fixture/OptiScaler.ini".into());
        for (key, value) in [
            ("FrameGen.Enabled", "auto"),
            ("FrameGen.FGInput", "auto"),
            ("FrameGen.FGOutput", "auto"),
            ("FSR.UpscalerIndex", "auto"),
            ("FSR.Fsr4ForceEnableInt8", "auto"),
            ("FSR.Fsr4Update", "true"),
            ("fakenvapi.ForceReflex", "0"),
        ] {
            settings.runtime.ini.insert(key.into(), value.into());
        }
        settings.runtime.description =
            "Proton-CachyOS: integração confirmada. Confirme a injeção no menu/log do jogo.".into();
        show_optiscaler_config(
            &parent,
            Rc::new(RefCell::new(settings)),
            gtk::Label::new(None),
            GameTarget {
                title: "Layout test".into(),
                steam_app_id: Some("42".into()),
                steam_root: None,
                heroic_id: None,
                steam_shortcut: false,
                steam_shortcut_user: None,
            },
        );
        let window = gtk::Window::list_toplevels()
            .into_iter()
            .filter_map(|widget| widget.downcast::<gtk::Window>().ok())
            .find(|window| window.title().as_deref() == Some("Configurar OptiScaler"))
            .unwrap();
        let output = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../.test-artifacts/optiscaler-layout");
        std::fs::create_dir_all(&output).unwrap();
        for (name, width, height) in [("wide", 1280, 900), ("compact", 800, 700)] {
            window.set_default_size(width, height);
            for _ in 0..30 {
                while gtk::glib::MainContext::default().iteration(false) {}
                std::thread::sleep(Duration::from_millis(10));
            }
            let content = window.child().unwrap();
            content.allocate(width, height, -1, None);
            let minimum = content.measure(gtk::Orientation::Horizontal, -1).0;
            assert!(
                minimum <= width,
                "{name}: content minimum {minimum} exceeds {width}"
            );
            let scroll = content
                .first_child()
                .unwrap()
                .downcast::<gtk::ScrolledWindow>()
                .unwrap();
            let horizontal = scroll.hadjustment();
            assert!(
                horizontal.upper() <= horizontal.page_size() + 1.0,
                "{name}: unexpected horizontal overflow"
            );
            let snapshot = gtk::Snapshot::new();
            snapshot.render_background(
                &window.style_context(),
                0.0,
                0.0,
                width as f64,
                height as f64,
            );
            window.snapshot_child(&content, &snapshot);
            let node = snapshot.to_node().expect("visible dialog render node");
            let renderer = gtk::gsk::CairoRenderer::new();
            renderer.realize(None::<&gtk::gdk::Surface>).unwrap();
            renderer
                .render_texture(&node, None)
                .save_to_png(output.join(format!("{name}.png")))
                .unwrap();
            renderer.unrealize();
        }
        // Verify that changing the highlighted INT8 choice updates the visible
        // explanation, without applying a game profile or writing an INI.
        let mut queue = vec![window.clone().upcast::<gtk::Widget>()];
        let mut int8 = None;
        while let Some(widget) = queue.pop() {
            // Collapsed GtkExpander contents are not necessarily exposed through
            // the widget's first_child/next_sibling chain until expanded.
            if let Some(expander) = widget.downcast_ref::<gtk::Expander>() {
                expander.set_expanded(true);
                if let Some(child) = expander.child() {
                    queue.push(child);
                }
            }
            if let Some(dropdown) = widget.downcast_ref::<gtk::DropDown>() {
                let choice = dropdown
                    .model()
                    .and_then(|model| model.item(2))
                    .and_downcast::<gtk::StringObject>();
                if choice.is_some_and(|choice| {
                    choice
                        .string()
                        .starts_with("Compatibilidade experimental · INT8\n")
                }) {
                    int8 = Some(dropdown.clone());
                }
            }
            let mut child = widget.first_child();
            while let Some(current) = child {
                child = current.next_sibling();
                queue.push(current);
            }
        }
        let int8 = int8.expect("legacy INT8 selector");
        int8.set_selected(2);
        let row = int8.parent().unwrap();
        let help = row.last_child().unwrap().downcast::<gtk::Label>().unwrap();
        assert!(help.text().contains("inteiros de 8 bits"));
        assert!(help.text().contains("Não garante"));
        int8.set_selected(3);
        assert!(help.text().contains("não desliga"));
        int8.set_selected(2);
        let mut ancestor = row.parent();
        while let Some(widget) = ancestor {
            if let Some(expander) = widget.downcast_ref::<gtk::Expander>() {
                expander.set_expanded(true);
            }
            ancestor = widget.parent();
        }
        window.set_default_size(1280, 900);
        for _ in 0..30 {
            while gtk::glib::MainContext::default().iteration(false) {}
            std::thread::sleep(Duration::from_millis(10));
        }
        let content = window.child().unwrap();
        content.allocate(1280, 900, -1, None);
        let scroll = content
            .first_child()
            .unwrap()
            .downcast::<gtk::ScrolledWindow>()
            .unwrap();
        if let Some(bounds) = row.compute_bounds(&scroll.child().unwrap()) {
            scroll
                .vadjustment()
                .set_value((bounds.y() as f64 - 80.0).max(0.0));
        }
        for _ in 0..15 {
            while gtk::glib::MainContext::default().iteration(false) {}
            std::thread::sleep(Duration::from_millis(10));
        }
        content.allocate(1280, 900, -1, None);
        let snapshot = gtk::Snapshot::new();
        window.snapshot_child(&content, &snapshot);
        let node = snapshot.to_node().unwrap();
        let renderer = gtk::gsk::CairoRenderer::new();
        renderer.realize(None::<&gtk::gdk::Surface>).unwrap();
        renderer
            .render_texture(&node, None)
            .save_to_png(output.join("int8-explanation.png"))
            .unwrap();
        renderer.unrealize();
        // Open the real GtkDropDown popover, then snapshot its contents.
        int8.activate();
        for _ in 0..15 {
            while gtk::glib::MainContext::default().iteration(false) {}
            std::thread::sleep(Duration::from_millis(10));
        }
        let mut children = vec![int8.clone().upcast::<gtk::Widget>()];
        while let Some(widget) = children.pop() {
            if let Some(popover) = widget.downcast_ref::<gtk::Popover>() {
                if let Some(child) = popover.child() {
                    if child.width() > 0 && child.height() > 0 {
                        let snapshot = gtk::Snapshot::new();
                        popover.snapshot_child(&child, &snapshot);
                        if let Some(node) = snapshot.to_node() {
                            let renderer = gtk::gsk::CairoRenderer::new();
                            renderer.realize(None::<&gtk::gdk::Surface>).unwrap();
                            renderer
                                .render_texture(&node, None)
                                .save_to_png(output.join("int8-options.png"))
                                .unwrap();
                            renderer.unrealize();
                        }
                    }
                }
            }
            let mut child = widget.first_child();
            while let Some(current) = child {
                child = current.next_sibling();
                children.push(current);
            }
        }
        window.close();
        parent.close();
    }
}

#[cfg(test)]
mod steam_session_target_tests {
    use super::*;
    use std::path::PathBuf;

    fn target(root: PathBuf, app_id: &str) -> GameTarget {
        GameTarget {
            title: "Test game".into(),
            steam_app_id: Some(app_id.into()),
            steam_root: Some(root),
            heroic_id: None,
            steam_shortcut: false,
            steam_shortcut_user: None,
        }
    }

    #[test]
    fn full_session_action_is_limited_to_valid_steam_flatpak_games() {
        let home = Path::new("/home/test");
        assert!(is_steam_flatpak_target(
            home,
            &target(
                home.join(".var/app/com.valvesoftware.Steam/data/Steam"),
                "1091500",
            )
        ));
        assert!(!is_steam_flatpak_target(
            home,
            &target(home.join(".local/share/Steam"), "1091500")
        ));
        assert!(!is_steam_flatpak_target(
            home,
            &target(
                home.join(".var/app/com.valvesoftware.Steam/data/Steam"),
                "not-an-app-id",
            )
        ));
    }
}
