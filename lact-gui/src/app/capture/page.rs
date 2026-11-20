use super::{
    process::{CaptureControl, Mode, capture_file, remembered_token_path},
    region::{crop_image, record_region},
    settings::{append_capture_settings, muted, panel, selector, video_mode},
    toolbar::{capture_toolbar, hide_before_capture},
};
use crate::I18N;
use crate::config::CaptureArea;
use adw::prelude::*;
use gtk::{gdk, gio, glib};
use i18n_embed_fl::fl;
use relm4::RelmWidgetExt;
use std::{
    cell::{Cell, RefCell},
    fs,
    path::PathBuf,
    rc::Rc,
};

pub fn view(parent: &adw::ApplicationWindow) -> gtk::Widget {
    gio::spawn_blocking(cleanup_capture_cache);
    if let Some(application) = parent.application() {
        install_notification_actions(&application);
    }
    let page = gtk::Box::new(gtk::Orientation::Vertical, 12);
    let toast_overlay = adw::ToastOverlay::new();
    page.set_margin_all(14);
    let title = gtk::Label::new(Some(&fl!(I18N, "capture-page-title")));
    title.set_xalign(0.0);
    title.add_css_class("title-1");
    let heading = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    heading.add_css_class("ember-gaming-panel");
    let icon = super::super::page_navigation::module_icon(include_bytes!(
        "../../../assets/module-icons/capture.svg"
    ));
    icon.set_pixel_size(40);
    heading.append(&icon);
    let intro = gtk::Box::new(gtk::Orientation::Vertical, 4);
    intro.set_hexpand(true);
    intro.append(&title);
    intro.append(&muted(&fl!(I18N, "capture-page-intro")));
    heading.append(&intro);
    let capture_menu = gtk::Button::with_label(&fl!(I18N, "capture-open"));
    capture_menu.add_css_class("suggested-action");
    capture_menu.set_valign(gtk::Align::Center);
    heading.append(&capture_menu);
    let stop = gtk::Button::with_label(&fl!(I18N, "capture-stop-save"));
    stop.set_sensitive(false);
    stop.set_visible(false);
    stop.set_valign(gtk::Align::Center);
    heading.append(&stop);
    page.append(&heading);

    let photos = panel(
        &fl!(I18N, "capture-photo-title"),
        &fl!(I18N, "capture-photo-help"),
    );
    let delay_labels = [
        fl!(I18N, "capture-delay-none"),
        fl!(I18N, "capture-delay-3"),
        fl!(I18N, "capture-delay-5"),
        fl!(I18N, "capture-delay-10"),
    ];
    let delay_items = delay_labels.iter().map(String::as_str).collect::<Vec<_>>();
    let (delay_row, delay) = selector(&fl!(I18N, "capture-delay"), &delay_items);
    delay.set_selected(crate::CONFIG.read().capture_photo_delay.min(3));
    delay.connect_selected_notify(|delay| {
        crate::CONFIG
            .write()
            .edit(|config| config.capture_photo_delay = delay.selected());
    });
    photos.append(&delay_row);

    let videos = panel(
        &fl!(I18N, "capture-recording-title"),
        &fl!(I18N, "capture-recording-help"),
    );
    let area_labels = [
        fl!(I18N, "capture-region"),
        fl!(I18N, "capture-screen"),
        fl!(I18N, "capture-window"),
    ];
    let area_items = area_labels.iter().map(String::as_str).collect::<Vec<_>>();
    let (area_row, video_area) = selector(&fl!(I18N, "capture-area"), &area_items);
    video_area.set_selected(crate::CONFIG.read().capture_video.area.index());
    video_area.connect_selected_notify(|dropdown| {
        let area = dropdown.selected();
        crate::CONFIG
            .write()
            .edit(|config| config.capture_video.area = CaptureArea::from_index(area));
    });
    videos.append(&area_row);
    let quick_settings = panel(
        &fl!(I18N, "capture-settings-title"),
        &fl!(I18N, "capture-settings-help"),
    );
    quick_settings.set_margin_all(8);
    append_capture_settings(&videos, &photos, &quick_settings);
    let capture_settings = gtk::Box::new(gtk::Orientation::Vertical, 10);
    capture_settings.append(&videos);
    capture_settings.append(&photos);
    let settings_expander = gtk::Expander::new(Some(&fl!(I18N, "capture-settings-title")));
    settings_expander.add_css_class("ember-capture-settings-expander");
    settings_expander.set_child(Some(&capture_settings));
    page.append(&settings_expander);
    let shortcuts = panel(
        &fl!(I18N, "capture-shortcuts-title"),
        &fl!(I18N, "capture-shortcuts-help"),
    );
    page.append(&shortcuts);

    let files = panel(
        &fl!(I18N, "capture-files-title"),
        &fl!(I18N, "capture-files-help"),
    );
    let status = muted("");
    status.set_selectable(true);
    files.append(&status);
    let hud_status = gtk::Label::new(None);
    hud_status.add_css_class("ember-capture-hud");
    hud_status.set_visible(false);
    let open = gtk::Button::with_label(&fl!(I18N, "capture-open-last"));
    open.set_halign(gtk::Align::Start);
    open.set_sensitive(false);
    let show_folder = gtk::Button::with_label(&fl!(I18N, "capture-show-folder"));
    let copy = gtk::Button::with_label(&fl!(I18N, "capture-copy"));
    let delete = gtk::Button::with_label(&fl!(I18N, "capture-delete"));
    for button in [&show_folder, &copy, &delete] {
        button.set_sensitive(false);
    }
    let file_actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    file_actions.append(&open);
    file_actions.append(&show_folder);
    file_actions.append(&copy);
    file_actions.append(&delete);
    files.append(&file_actions);
    page.append(&files);
    let last = Rc::new(RefCell::new(None::<(PathBuf, bool)>));
    let recent = panel(
        &fl!(I18N, "capture-recent-title"),
        &fl!(I18N, "capture-recent-help"),
    );
    let gallery = gtk::FlowBox::new();
    gallery.set_selection_mode(gtk::SelectionMode::None);
    gallery.set_max_children_per_line(6);
    gallery.set_min_children_per_line(1);
    gallery.set_homogeneous(true);
    gallery.add_css_class("ember-capture-gallery");
    let gallery_scroll = gtk::ScrolledWindow::builder()
        .min_content_height(130)
        .max_content_height(220)
        .hscrollbar_policy(gtk::PolicyType::Automatic)
        .vscrollbar_policy(gtk::PolicyType::Never)
        .child(&gallery)
        .build();
    recent.append(&gallery_scroll);
    page.append(&recent);
    open.connect_clicked({
        let (last, status) = (last.clone(), status.clone());
        move |_| {
            let Some((path, _)) = last.borrow().clone() else {
                return;
            };
            let uri = gio::File::for_path(path).uri();
            let status = status.clone();
            glib::MainContext::default().spawn_local(async move {
                if let Err(error) = gio::AppInfo::launch_default_for_uri_future(
                    &uri,
                    None::<&gio::AppLaunchContext>,
                )
                .await
                {
                    status.set_text(&fl!(I18N, "capture-open-error", error = error.to_string()));
                }
            });
        }
    });
    show_folder.connect_clicked({
        let (last, status) = (last.clone(), status.clone());
        move |_| {
            let Some((path, is_photo)) = last.borrow().clone() else {
                return;
            };
            launch_capture_uri(
                &status,
                gio::File::for_path(path.parent().unwrap_or(&path))
                    .uri()
                    .to_string(),
            );
        }
    });
    copy.connect_clicked({
        let (last, status, copy) = (last.clone(), status.clone(), copy.downgrade());
        let clipboard = gtk::prelude::WidgetExt::display(parent).clipboard();
        move |_| {
            let Some((path, is_photo)) = last.borrow().clone() else {
                return;
            };
            if let Some(copy) = copy.upgrade() {
                copy.set_sensitive(false);
            }
            status.set_text(&fl!(I18N, "capture-copying-media"));
            let status = status.clone();
            let copy = copy.clone();
            let clipboard = clipboard.clone();
            glib::MainContext::default().spawn_local(async move {
                match copy_capture_to_clipboard(path, is_photo, clipboard).await {
                    Ok(()) => status.set_text(&fl!(I18N, "capture-media-copied")),
                    Err(error) => {
                        status.set_text(&fl!(I18N, "capture-copy-error", error = error))
                    }
                }
                if let Some(copy) = copy.upgrade() {
                    copy.set_sensitive(true);
                }
            });
        }
    });
    delete.connect_clicked({
        let (last, status, open, show_folder, copy, delete, gallery) = (
            last.clone(),
            status.clone(),
            open.clone(),
            show_folder.clone(),
            copy.clone(),
            delete.clone(),
            gallery.downgrade(),
        );
        move |_| {
            let Some((path, _)) = last.borrow().clone() else {
                return;
            };
            let (last, status) = (last.clone(), status.clone());
            let gallery = gallery.clone();
            let (open, show_folder, copy, delete) = (
                open.clone(),
                show_folder.clone(),
                copy.clone(),
                delete.clone(),
            );
            glib::MainContext::default().spawn_local(async move {
                let delete_path = path.clone();
                match gio::spawn_blocking(move || fs::remove_file(delete_path)).await {
                    Ok(Ok(())) => {
                        *last.borrow_mut() = None;
                        status.set_text(&fl!(I18N, "capture-deleted"));
                        for button in [&open, &show_folder, &copy, &delete] {
                            button.set_sensitive(false);
                        }
                        if let Some(gallery) = gallery.upgrade() {
                            gallery.remove_all();
                            load_recent_captures(
                                &gallery,
                                last.clone(),
                                status.clone(),
                                open.clone(),
                                show_folder.clone(),
                                copy.clone(),
                                delete.clone(),
                            );
                        }
                    }
                    Ok(Err(error)) => status.set_text(&fl!(
                        I18N,
                        "capture-delete-error",
                        error = error.to_string()
                    )),
                    Err(_) => status.set_text(&fl!(
                        I18N,
                        "capture-delete-error",
                        error = "worker task failed"
                    )),
                }
            });
        }
    });

    load_recent_captures(
        &gallery,
        last.clone(),
        status.clone(),
        open.clone(),
        show_folder.clone(),
        copy.clone(),
        delete.clone(),
    );

    let active = Rc::new(RefCell::new(None::<(Mode, Rc<CaptureControl>)>));
    let closing = Rc::new(Cell::new(false));
    parent.connect_close_request({
        let (active, closing) = (active.clone(), closing.clone());
        move |_| {
            if let Some((_, flag)) = active.borrow().as_ref() {
                flag.stop.cancel();
                closing.set(true);
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        }
    });
    stop.connect_clicked({
        let (active, status) = (active.clone(), status.clone());
        move |button| {
            if let Some((_, flag)) = active.borrow().as_ref() {
                flag.stop.cancel();
                button.set_sensitive(false);
                status.set_text(&fl!(I18N, "capture-finalizing"));
            }
        }
    });

    let clipboard_for_start = gtk::prelude::WidgetExt::display(parent).clipboard();
    let menu_weak = capture_menu.downgrade();
    let application = parent.application();
    let parent = parent.downgrade();
    let panel_stop = stop.clone();
    let current = active.clone();
    let hud_for_start = hud_status.clone();
    let toast_for_start = toast_overlay.clone();
    let gallery_for_start = gallery.clone();
    let start = Rc::new(move |mode| {
        if active.borrow().is_some() {
            return;
        }
        let (Some(menu), Some(parent)) = (menu_weak.upgrade(), parent.upgrade()) else {
            return;
        };
        let flag = Rc::new(CaptureControl::default());
        let (cursor, remember_source) = {
            let config = crate::CONFIG.read();
            (config.capture_cursor, config.capture_remember_source)
        };
        let source = match mode {
            Mode::Photo { source, .. } | Mode::Video { source, .. } => source,
        };
        let token_path = remember_source.then(|| remembered_token_path(source));
        *active.borrow_mut() = Some((mode, flag.clone()));
        menu.set_sensitive(false);
        stop.set_sensitive(true);
        stop.set_visible(true);
        let stop_label = if matches!(mode, Mode::Video { region: false, .. }) {
            fl!(I18N, "capture-stop-save")
        } else {
            fl!(I18N, "capture-cancel")
        };
        stop.set_label(&stop_label);
        let status_text = match mode {
            Mode::Photo { delay: 0, .. } => {
                fl!(I18N, "capture-photo-select-source")
            }
            Mode::Photo { .. } => fl!(I18N, "capture-photo-select-source-delayed"),
            Mode::Video { region: true, .. } => {
                fl!(I18N, "capture-video-select-monitor-region")
            }
            Mode::Video { .. } => {
                fl!(I18N, "capture-video-confirm-source")
            }
        };
        status.set_text(&status_text);
        if matches!(mode, Mode::Video { .. }) {
            let control = flag.clone();
            let hud_status = hud_for_start.clone();
            let active_state = active.clone();
            glib::timeout_add_local(std::time::Duration::from_secs(1), move || {
                if active_state.borrow().is_none() {
                    hud_status.set_visible(false);
                    return glib::ControlFlow::Break;
                }
                if let Some(elapsed) = control.elapsed() {
                    let total = elapsed.as_secs();
                    let time = format!("{:02}:{:02}", total / 60, total % 60);
                    let message = if control.pause.get() {
                        fl!(I18N, "capture-hud-paused", time = time)
                    } else {
                        fl!(I18N, "capture-hud-recording", time = time)
                    };
                    hud_status.set_text(&message);
                    hud_status.set_visible(true);
                }
                glib::ControlFlow::Continue
            });
        }

        let (
            active,
            status,
            stop,
            open,
            show_folder,
            copy,
            delete,
            last,
            closing,
            hud_status,
            toast_overlay,
            gallery,
            clipboard,
        ) = (
            active.clone(),
            status.clone(),
            stop.clone(),
            open.clone(),
            show_folder.clone(),
            copy.clone(),
            delete.clone(),
            last.clone(),
            closing.clone(),
            hud_for_start.clone(),
            toast_for_start.clone(),
            gallery_for_start.clone(),
            clipboard_for_start.clone(),
        );
        glib::MainContext::default().spawn_local(async move {
            let result = if matches!(mode, Mode::Video { region: true, .. }) {
                record_region(
                    parent.upcast_ref(),
                    mode,
                    cursor,
                    flag,
                    remember_source,
                    &status,
                    &stop,
                )
                .await
            } else {
                capture_file(mode, cursor, flag, token_path.as_deref(), None).await
            };
            stop.set_sensitive(false);
            stop.set_visible(false);
            hud_status.set_visible(false);
            stop.set_label(&fl!(I18N, "capture-stop-save"));
            let warning = result
                .as_ref()
                .ok()
                .and_then(Option::as_ref)
                .and_then(|capture| capture.warning.clone());
            let result = match result {
                Ok(Some(capture)) if closing.get() && capture.preview.is_some() => {
                    let _ = gio::spawn_blocking(move || fs::remove_file(capture.path)).await;
                    Ok(None)
                }
                Ok(Some(capture)) => crop_image(parent.upcast_ref(), capture).await,
                result => result.map(|capture| capture.map(|capture| capture.path)),
            };
            match result {
                Ok(Some(path)) => {
                    let saved_message = warning.unwrap_or_else(|| fl!(
                        I18N,
                        "capture-file-saved",
                        path = path.display().to_string()
                    ));
                    status.set_text(&saved_message);
                    let is_photo = matches!(mode, Mode::Photo { .. });
                    *last.borrow_mut() = Some((path.clone(), is_photo));
                    open.set_sensitive(true);
                    show_folder.set_sensitive(true);
                    copy.set_visible(true);
                    copy.set_sensitive(true);
                    {
                        let path_to_copy = path.clone();
                        let clipboard = clipboard.clone();
                        let status = status.clone();
                        let saved_message = saved_message.clone();
                        glib::MainContext::default().spawn_local(async move {
                            if let Err(error) =
                                copy_capture_to_clipboard(path_to_copy, is_photo, clipboard).await
                                && status.text() == saved_message
                            {
                                let error = fl!(I18N, "capture-copy-error", error = error);
                                status.set_text(&format!("{saved_message}\n{error}"));
                            }
                        });
                    }
                    delete.set_sensitive(true);
                    gallery.remove_all();
                    load_recent_captures(
                        &gallery,
                        last.clone(),
                        status.clone(),
                        open.clone(),
                        show_folder.clone(),
                        copy.clone(),
                        delete.clone(),
                    );
                    if let Some(application) = parent.application() {
                        let title = if is_photo {
                            fl!(I18N, "capture-done")
                        } else {
                            fl!(I18N, "capture-recording-done")
                        };
                        let notification = gio::Notification::new(&title);
                        notification.set_body(Some(&path.display().to_string()));
                        let target = path.to_string_lossy().to_string().to_variant();
                        notification
                            .set_default_action_and_target_value("app.capture-open", Some(&target));
                        notification.add_button_with_target_value(
                            &fl!(I18N, "capture-show-folder"),
                            "app.capture-show-folder",
                            Some(&target),
                        );
                        application.send_notification(Some("capture-result"), &notification);
                    }
                    let toast = adw::Toast::builder()
                        .title(fl!(I18N, "capture-saved-toast"))
                        .button_label(fl!(I18N, "capture-open"))
                        .build();
                    toast.connect_button_clicked({
                        let path = path.clone();
                        let status = status.clone();
                        move |_| {
                            launch_capture_uri(
                                &status,
                                gio::File::for_path(&path).uri().to_string(),
                            )
                        }
                    });
                    toast_overlay.add_toast(toast);
                }
                Ok(None) => status.set_text(&fl!(I18N, "capture-cancelled")),
                Err(error) => status.set_text(&format!("{error:#}")),
            }
            active.borrow_mut().take();
            menu.set_sensitive(true);
            if closing.replace(false) {
                parent.close();
            }
        });
    });
    let panel = capture_toolbar(
        start.clone(),
        &panel_stop,
        application.as_ref(),
        &video_area,
        &quick_settings,
        &hud_status,
    );
    let toggle_recording = Rc::new({
        let (current, stop, panel) = (current.clone(), panel_stop.downgrade(), panel.downgrade());
        move || {
            let mode = current.borrow().as_ref().map(|(mode, _)| *mode);
            match mode {
                Some(Mode::Video { .. }) => {
                    if let Some(stop) = stop.upgrade().filter(|stop| stop.is_sensitive()) {
                        stop.emit_clicked();
                    }
                }
                Some(Mode::Photo { .. }) => {}
                None => {
                    if let Some(panel) = panel.upgrade() {
                        let start = start.clone();
                        glib::MainContext::default().spawn_local(async move {
                            hide_before_capture(&panel).await;
                            start(video_mode());
                        });
                    }
                }
            }
        }
    });
    let toggle_pause = Rc::new(move || {
        if let Some((Mode::Video { .. }, control)) = current.borrow().as_ref() {
            control.toggle_pause();
        }
    });
    let open_panel = Rc::new(move |activation_token: Option<String>| {
        if panel.is_visible() {
            panel.set_visible(false);
            return;
        }
        if let Some(token) = activation_token {
            panel.set_startup_id(&token);
        }
        panel.present();
    });
    capture_menu.connect_clicked({
        let open_panel = open_panel.clone();
        move |_| open_panel(None)
    });
    shortcuts.append(&super::super::capture_shortcut::controls(
        open_panel,
        toggle_recording,
        toggle_pause,
    ));

    toast_overlay.set_child(Some(&page));
    toast_overlay.upcast()
}

fn install_notification_actions(application: &gtk::Application) {
    for (name, show_folder) in [("capture-open", false), ("capture-show-folder", true)] {
        if application.lookup_action(name).is_some() {
            continue;
        }
        let action = gio::SimpleAction::new(name, Some(&String::static_variant_type()));
        action.connect_activate(move |_, target| {
            let Some(path) = target.and_then(|target| target.get::<String>()) else {
                return;
            };
            let path = PathBuf::from(path);
            let file = if show_folder {
                gio::File::for_path(path.parent().unwrap_or(&path))
            } else {
                gio::File::for_path(path)
            };
            let uri = file.uri();
            glib::MainContext::default().spawn_local(async move {
                let _ = gio::AppInfo::launch_default_for_uri_future(
                    &uri,
                    None::<&gio::AppLaunchContext>,
                )
                .await;
            });
        });
        application.add_action(&action);
    }
}

fn launch_capture_uri(status: &gtk::Label, uri: String) {
    let status = status.clone();
    glib::MainContext::default().spawn_local(async move {
        if let Err(error) =
            gio::AppInfo::launch_default_for_uri_future(&uri, None::<&gio::AppLaunchContext>).await
        {
            status.set_text(&fl!(I18N, "capture-open-error", error = error.to_string()));
        }
    });
}

fn cleanup_capture_cache() {
    let cache = glib::user_cache_dir().join("captura");
    let entries = match fs::read_dir(&cache) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
        Err(error) => {
            tracing::warn!(%error, "Could not scan stale capture files");
            return;
        }
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let stale_capture =
            name.ends_with(".png") || name.ends_with(".log") || name.ends_with(".portal-token");
        if stale_capture && entry.file_type().is_ok_and(|kind| kind.is_file()) {
            let old_enough = entry
                .metadata()
                .and_then(|metadata| metadata.modified())
                .and_then(|modified| modified.elapsed().map_err(std::io::Error::other))
                .is_ok_and(|age| age > std::time::Duration::from_secs(24 * 60 * 60));
            if old_enough && let Err(error) = fs::remove_file(path) {
                tracing::debug!(%error, "Could not remove stale capture file");
            }
        }
    }
}

struct RecentCapture {
    path: PathBuf,
    photo: bool,
    width: i32,
    height: i32,
    stride: usize,
    has_alpha: bool,
    pixels: Vec<u8>,
}

fn load_recent_captures(
    gallery: &gtk::FlowBox,
    last: Rc<RefCell<Option<(PathBuf, bool)>>>,
    status: gtk::Label,
    open: gtk::Button,
    show_folder: gtk::Button,
    copy: gtk::Button,
    delete: gtk::Button,
) {
    let gallery = gallery.downgrade();
    glib::MainContext::default().spawn_local(async move {
        let Ok(recent) = gio::spawn_blocking(scan_recent_captures).await else {
            return;
        };
        let Some(gallery) = gallery.upgrade() else {
            return;
        };
        for capture in recent {
            let card = gtk::Button::new();
            card.add_css_class("ember-capture-gallery-item");
            let content = gtk::Box::new(gtk::Orientation::Vertical, 5);
            let picture = gtk::Picture::new();
            picture.set_content_fit(gtk::ContentFit::Cover);
            picture.set_size_request(148, 84);
            let texture = gdk::MemoryTexture::new(
                capture.width,
                capture.height,
                if capture.has_alpha {
                    gdk::MemoryFormat::R8g8b8a8
                } else {
                    gdk::MemoryFormat::R8g8b8
                },
                &glib::Bytes::from_owned(capture.pixels),
                capture.stride,
            );
            picture.set_paintable(Some(&texture));
            let label = gtk::Label::new(capture.path.file_name().and_then(|name| name.to_str()));
            label.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
            label.set_max_width_chars(20);
            content.append(&picture);
            content.append(&label);
            card.set_child(Some(&content));
            card.connect_clicked({
                let (last, status, open, show_folder, copy, delete) = (
                    last.clone(),
                    status.clone(),
                    open.clone(),
                    show_folder.clone(),
                    copy.clone(),
                    delete.clone(),
                );
                let path = capture.path.clone();
                let photo = capture.photo;
                move |_| {
                    *last.borrow_mut() = Some((path.clone(), photo));
                    status.set_text(&path.display().to_string());
                    open.set_sensitive(true);
                    show_folder.set_sensitive(true);
                    copy.set_visible(true);
                    copy.set_sensitive(true);
                    delete.set_sensitive(true);
                }
            });
            gallery.insert(&card, -1);
        }
    });
}

async fn copy_capture_to_clipboard(
    path: PathBuf,
    is_photo: bool,
    clipboard: gdk::Clipboard,
) -> Result<(), String> {
    let file = gio::File::for_path(&path);
    let uri = format!("{}\r\n", file.uri());
    let file_list = gdk::FileList::from_array(std::slice::from_ref(&file));
    let mut providers = vec![
        gdk::ContentProvider::for_value(&file_list.to_value()),
        gdk::ContentProvider::for_bytes(
            "text/uri-list",
            &glib::Bytes::from_owned(uri.into_bytes()),
        ),
    ];

    if is_photo {
        let decoded = gio::spawn_blocking(move || {
            let pixbuf = gdk_pixbuf::Pixbuf::from_file(&path).map_err(|error| error.to_string())?;
            Ok::<_, String>((
                pixbuf.width(),
                pixbuf.height(),
                pixbuf.rowstride() as usize,
                pixbuf.has_alpha(),
                pixbuf.read_pixel_bytes().as_ref().to_vec(),
            ))
        })
        .await
        .map_err(|_| "worker task failed".to_owned())??;
        let (width, height, stride, has_alpha, pixels) = decoded;
        let texture = gdk::MemoryTexture::new(
            width,
            height,
            if has_alpha {
                gdk::MemoryFormat::R8g8b8a8
            } else {
                gdk::MemoryFormat::R8g8b8
            },
            &glib::Bytes::from_owned(pixels),
            stride,
        );
        providers.push(gdk::ContentProvider::for_value(&texture.to_value()));
    }

    let provider = gdk::ContentProvider::new_union(&providers);
    clipboard
        .set_content(Some(&provider))
        .map_err(|error| error.to_string())?;
    // Ask the desktop clipboard manager to retain the copied media if the app
    // exits before another application requests the clipboard contents.
    let _ = clipboard.store_future(glib::Priority::DEFAULT).await;
    Ok(())
}

fn scan_recent_captures() -> Vec<RecentCapture> {
    use std::time::SystemTime;

    let mut paths = [
        glib::user_special_dir(glib::UserDirectory::Pictures)
            .unwrap_or_else(|| glib::home_dir().join("Pictures"))
            .join("Adrenalina"),
        glib::user_special_dir(glib::UserDirectory::Videos)
            .unwrap_or_else(|| glib::home_dir().join("Videos"))
            .join("Adrenalina"),
    ]
    .into_iter()
    .flat_map(|folder| fs::read_dir(folder).into_iter().flatten().flatten())
    .filter_map(|entry| {
        let path = entry.path();
        let extension = path.extension()?.to_str()?.to_ascii_lowercase();
        matches!(
            extension.as_str(),
            "png" | "jpg" | "jpeg" | "webp" | "mp4" | "mkv"
        )
        .then(|| {
            let modified = entry
                .metadata()
                .and_then(|metadata| metadata.modified())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            (path, !matches!(extension.as_str(), "mp4" | "mkv"), modified)
        })
    })
    .collect::<Vec<_>>();
    paths.sort_by_key(|(_, _, modified)| std::cmp::Reverse(*modified));
    paths
        .into_iter()
        .take(12)
        .filter_map(|(path, photo, _)| {
            let (width, height, stride, has_alpha, pixels) = if photo {
                let pixbuf = gdk_pixbuf::Pixbuf::from_file_at_scale(&path, 300, 170, true).ok()?;
                (
                    pixbuf.width(),
                    pixbuf.height(),
                    pixbuf.rowstride() as usize,
                    pixbuf.has_alpha(),
                    pixbuf.read_pixel_bytes().as_ref().to_vec(),
                )
            } else {
                (1, 1, 3, false, vec![40, 40, 44])
            };
            Some(RecentCapture {
                path,
                photo,
                width,
                height,
                stride,
                has_alpha,
                pixels,
            })
        })
        .collect()
}
