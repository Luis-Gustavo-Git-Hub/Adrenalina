use super::{
    process::Mode,
    settings::{capture_settings_menu, photo_mode, video_mode},
};
use crate::I18N;
use crate::config::CaptureArea;
use adw::prelude::*;
use gtk::{gdk, glib};
use i18n_embed_fl::fl;
use relm4::RelmWidgetExt;
use std::{rc::Rc, time::Duration};

fn tool_button(label: &str, icon: &str) -> gtk::ToggleButton {
    let button = gtk::ToggleButton::new();
    let content = gtk::Box::new(gtk::Orientation::Vertical, 5);
    let image = gtk::Image::from_icon_name(icon);
    image.set_pixel_size(25);
    content.append(&image);
    content.append(&gtk::Label::new(Some(label)));
    button.set_child(Some(&content));
    button.update_property(&[gtk::accessible::Property::Label(label)]);
    button
}

pub(super) fn capture_toolbar(
    start: Rc<dyn Fn(Mode)>,
    stop: &gtk::Button,
    application: Option<&gtk::Application>,
    video_area: &gtk::DropDown,
    quick_settings: &gtk::Box,
    hud_status: &gtk::Label,
) -> gtk::Window {
    let panel = gtk::Window::builder()
        .title(&fl!(I18N, "capture-quick-title"))
        .decorated(false)
        .resizable(false)
        .hide_on_close(true)
        .build();
    panel.set_application(application);
    panel.add_css_class("ember-capture-toolbar");
    let keys = gtk::EventControllerKey::new();
    keys.connect_key_pressed({
        let panel = panel.downgrade();
        move |_, key, _, _| {
            if key == gdk::Key::Escape
                && let Some(panel) = panel.upgrade()
            {
                panel.set_visible(false);
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        }
    });
    panel.add_controller(keys);

    let tools = gtk::Box::new(gtk::Orientation::Vertical, 10);
    let heading = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let title = gtk::Label::new(Some(&fl!(I18N, "capture-quick-title")));
    title.set_hexpand(true);
    title.set_xalign(0.0);
    title.add_css_class("ember-section-title");
    heading.append(&title);
    heading.append(&capture_settings_menu(quick_settings));
    let close = gtk::Button::from_icon_name("window-close-symbolic");
    close.add_css_class("flat");
    close.set_tooltip_text(Some(&fl!(I18N, "capture-close-panel")));
    heading.append(&close);
    let handle = gtk::WindowHandle::new();
    handle.set_child(Some(&heading));
    tools.append(&handle);
    close.connect_clicked({
        let panel = panel.downgrade();
        move |_| {
            if let Some(panel) = panel.upgrade() {
                panel.set_visible(false);
            }
        }
    });

    let areas = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    areas.set_homogeneous(true);
    let region = tool_button(&fl!(I18N, "capture-region"), "edit-select-all-symbolic");
    let screen = tool_button(&fl!(I18N, "capture-screen"), "video-display-symbolic");
    let window = tool_button(&fl!(I18N, "capture-window"), "focus-windows-symbolic");
    screen.set_group(Some(&region));
    window.set_group(Some(&region));
    let area_buttons = [&region, &screen, &window];
    let photo_area = crate::CONFIG.read().capture_photo_area.index();
    for (index, button) in area_buttons.into_iter().enumerate() {
        button.add_css_class("ember-capture-area");
        button.set_active(index as u32 == photo_area);
        areas.append(button);
    }
    tools.append(&areas);

    let footer = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    footer.set_valign(gtk::Align::Center);
    let type_buttons = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    type_buttons.add_css_class("linked");
    let photo = gtk::ToggleButton::with_label(&fl!(I18N, "capture-photo"));
    let video = gtk::ToggleButton::with_label(&fl!(I18N, "capture-video"));
    photo.set_active(true);
    video.set_group(Some(&photo));
    type_buttons.append(&photo);
    type_buttons.append(&video);
    footer.append(&type_buttons);
    let shutter = gtk::Button::from_icon_name("camera-photo-symbolic");
    shutter.add_css_class("suggested-action");
    shutter.add_css_class("ember-capture-shutter");
    shutter.set_tooltip_text(Some(&fl!(I18N, "capture-take-photo")));
    footer.append(&shutter);
    tools.append(&footer);

    for (index, button) in area_buttons.into_iter().enumerate() {
        let (photo, video_area) = (photo.downgrade(), video_area.downgrade());
        button.connect_toggled(move |button| {
            if !button.is_active() {
                return;
            }
            if let Some(photo) = photo.upgrade() {
                if photo.is_active() {
                    crate::CONFIG.write().edit(|config| {
                        config.capture_photo_area = CaptureArea::from_index(index as u32)
                    });
                } else if let Some(video_area) = video_area.upgrade() {
                    video_area.set_selected(index as u32);
                }
            }
        });
    }
    photo.connect_toggled({
        let buttons = area_buttons.map(|button| button.downgrade());
        let video_area = video_area.downgrade();
        move |photo| {
            let area = if photo.is_active() {
                crate::CONFIG.read().capture_photo_area.index()
            } else {
                let Some(video_area) = video_area.upgrade() else {
                    return;
                };
                video_area.selected()
            };
            if let Some(button) = buttons[area.min(2) as usize].upgrade() {
                button.set_active(true);
            }
        }
    });
    video_area.connect_selected_notify({
        let buttons = area_buttons.map(|button| button.downgrade());
        let photo = photo.downgrade();
        move |dropdown| {
            if photo.upgrade().is_some_and(|photo| !photo.is_active())
                && let Some(button) = buttons[dropdown.selected().min(2) as usize].upgrade()
            {
                button.set_active(true);
            }
        }
    });
    region.set_tooltip_text(Some(&fl!(I18N, "capture-region-preview-help")));
    video.connect_toggled({
        let shutter = shutter.downgrade();
        move |button| {
            let recording = button.is_active();
            let Some(shutter) = shutter.upgrade() else {
                return;
            };
            shutter.set_icon_name(if recording {
                "media-record-symbolic"
            } else {
                "camera-photo-symbolic"
            });
            shutter.set_tooltip_text(Some(&if recording {
                fl!(I18N, "capture-start-recording")
            } else {
                fl!(I18N, "capture-take-photo")
            }));
        }
    });
    shutter.connect_clicked({
        let panel = panel.downgrade();
        move |_| {
            let Some(panel) = panel.upgrade() else {
                return;
            };
            let mode = if video.is_active() {
                video_mode()
            } else {
                photo_mode()
            };
            let start = start.clone();
            glib::MainContext::default().spawn_local(async move {
                hide_before_capture(&panel).await;
                start(mode);
            });
        }
    });
    tools.set_margin_all(12);
    let running = panel_content_for_stop(stop, hud_status);
    let stack = gtk::Stack::new();
    stack.set_hhomogeneous(false);
    stack.set_vhomogeneous(false);
    stack.add_named(&tools, Some("ready"));
    stack.add_named(&running, Some("running"));
    stop.connect_visible_notify({
        let stack = stack.downgrade();
        move |stop| {
            if let Some(stack) = stack.upgrade() {
                stack.set_visible_child_name(if stop.is_visible() {
                    "running"
                } else {
                    "ready"
                });
            }
        }
    });
    panel.set_child(Some(&stack));
    panel
}

fn panel_content_for_stop(stop: &gtk::Button, hud_status: &gtk::Label) -> gtk::Box {
    let content = gtk::Box::new(gtk::Orientation::Vertical, 10);
    content.set_margin_all(12);
    content.append(hud_status);
    let button = gtk::Button::new();
    button.add_css_class("suggested-action");
    stop.bind_property("label", &button, "label")
        .sync_create()
        .build();
    stop.bind_property("sensitive", &button, "sensitive")
        .sync_create()
        .build();
    button.connect_clicked({
        let stop = stop.downgrade();
        move |_| {
            if let Some(stop) = stop.upgrade() {
                stop.emit_clicked();
            }
        }
    });
    content.append(&button);
    content
}

pub(super) async fn hide_before_capture(panel: &gtk::Window) {
    if panel.is_visible() {
        let (hidden_tx, hidden_rx) = futures::channel::oneshot::channel();
        let hidden_tx = Rc::new(std::cell::RefCell::new(Some(hidden_tx)));
        let handler = panel.connect_local("unmap", false, move |_| {
            if let Some(sender) = hidden_tx.borrow_mut().take() {
                let _ = sender.send(());
            }
            None
        });
        panel.set_visible(false);
        if panel.is_mapped() {
            let _ = hidden_rx.await;
        }
        panel.disconnect(handler);
    }
    // Let the compositor commit the unmap before asking the portal for a frame.
    let (settled_tx, settled_rx) = futures::channel::oneshot::channel();
    glib::timeout_add_local_once(Duration::from_millis(50), move || {
        let _ = settled_tx.send(());
    });
    let _ = settled_rx.await;
}
