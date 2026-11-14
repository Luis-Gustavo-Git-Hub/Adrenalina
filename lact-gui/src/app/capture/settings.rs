use super::process::Mode;
use crate::I18N;
use crate::config::{
    CaptureArea, CaptureCodec, CaptureFps, CaptureImageFormat, CaptureQuality, CaptureResolution,
    CaptureVideoConfig,
};
use adw::prelude::*;
use i18n_embed_fl::fl;

pub(super) fn muted(text: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.set_xalign(0.0);
    label.set_wrap(true);
    label.add_css_class("ember-muted");
    label
}

pub(super) fn panel(title: &str, description: &str) -> gtk::Box {
    let panel = gtk::Box::new(gtk::Orientation::Vertical, 10);
    panel.add_css_class("ember-gaming-panel");
    let label = gtk::Label::new(Some(title));
    label.set_xalign(0.0);
    label.add_css_class("ember-section-title");
    panel.append(&label);
    panel.append(&muted(description));
    panel
}

fn setting_row(text: &str, control: &(impl IsA<gtk::Widget> + IsA<gtk::Accessible>)) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    row.add_css_class("ember-game-setting-row");
    let label = gtk::Label::new(Some(text));
    label.set_xalign(0.0);
    label.set_wrap(true);
    label.set_hexpand(true);
    control.update_relation(&[gtk::accessible::Relation::LabelledBy(&[label.upcast_ref()])]);
    control.set_valign(gtk::Align::Center);
    row.append(&label);
    row.append(control);
    row
}

pub(super) fn selector(text: &str, items: &[&str]) -> (gtk::Box, gtk::DropDown) {
    let dropdown = gtk::DropDown::from_strings(items);
    (setting_row(text, &dropdown), dropdown)
}

pub(super) fn capture_settings_menu(options: &gtk::Box) -> gtk::MenuButton {
    let gear = gtk::MenuButton::builder()
        .icon_name("emblem-system-symbolic")
        .build();
    gear.add_css_class("flat");
    gear.set_tooltip_text(Some(&fl!(I18N, "capture-settings")));
    gear.update_property(&[gtk::accessible::Property::Label(&fl!(
        I18N,
        "capture-settings"
    ))]);
    let popover = gtk::Popover::new();
    popover.set_child(Some(options));
    gear.set_popover(Some(&popover));
    gear
}

pub(super) fn append_capture_settings(videos: &gtk::Box, photos: &gtk::Box, quick: &gtk::Box) {
    let config = crate::CONFIG.read().capture_video;
    let choices: [(String, Vec<String>, u32, fn(&mut CaptureVideoConfig, u32)); 4] = [
        (
            fl!(I18N, "capture-codec"),
            vec!["H.264".into(), "HEVC (H.265)".into(), "AV1".into()],
            config.codec.index(),
            |c, i| c.codec = CaptureCodec::from_index(i),
        ),
        (
            fl!(I18N, "capture-resolution"),
            vec![
                "Original".into(),
                "720p".into(),
                "1080p".into(),
                "1440p".into(),
                "2160p".into(),
            ],
            config.resolution.index(),
            |c, i| c.resolution = CaptureResolution::from_index(i),
        ),
        (
            fl!(I18N, "capture-fps"),
            vec![fl!(I18N, "capture-fps-30"), fl!(I18N, "capture-fps-60")],
            config.fps.index(),
            |c, i| c.fps = CaptureFps::from_index(i),
        ),
        (
            fl!(I18N, "capture-quality"),
            vec![
                fl!(I18N, "capture-quality-medium"),
                fl!(I18N, "capture-quality-high"),
                fl!(I18N, "capture-quality-very-high"),
                fl!(I18N, "capture-quality-ultra"),
            ],
            config.quality.index(),
            |c, i| c.quality = CaptureQuality::from_index(i),
        ),
    ];
    for (title, labels, selected, update) in choices {
        let items = labels.iter().map(String::as_str).collect::<Vec<_>>();
        let (row, field) = selector(&title, &items);
        field.set_selected(selected.min(labels.len() as u32 - 1));
        field.connect_selected_notify(move |field| {
            crate::CONFIG
                .write()
                .edit(|config| update(&mut config.capture_video, field.selected()));
        });
        let (quick_row, quick_field) = selector(&title, &items);
        field
            .bind_property("selected", &quick_field, "selected")
            .bidirectional()
            .sync_create()
            .build();
        videos.append(&row);
        quick.append(&quick_row);
    }
    let image_format_labels = [
        fl!(I18N, "capture-format-png"),
        fl!(I18N, "capture-format-jpeg"),
        fl!(I18N, "capture-format-webp"),
    ];
    let image_format_items = image_format_labels
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>();
    let (image_format_row, image_format) =
        selector(&fl!(I18N, "capture-photo-format"), &image_format_items);
    image_format.set_selected(crate::CONFIG.read().capture_photo_format.index());
    image_format.connect_selected_notify(|dropdown| {
        crate::CONFIG.write().edit(|config| {
            config.capture_photo_format = CaptureImageFormat::from_index(dropdown.selected());
        });
    });
    photos.append(&image_format_row);
    for (title, value, section, update) in [
        (
            fl!(I18N, "capture-system-audio"),
            config.sound,
            videos,
            (|config, active| config.capture_video.sound = active)
                as fn(&mut crate::config::UiConfig, bool),
        ),
        (
            fl!(I18N, "capture-show-cursor"),
            crate::CONFIG.read().capture_cursor,
            photos,
            |config, active| config.capture_cursor = active,
        ),
    ] {
        let toggle = gtk::Switch::builder().active(value).build();
        toggle.connect_active_notify(move |toggle| {
            crate::CONFIG
                .write()
                .edit(|config| update(config, toggle.is_active()));
        });
        let quick_toggle = gtk::Switch::new();
        toggle
            .bind_property("active", &quick_toggle, "active")
            .bidirectional()
            .sync_create()
            .build();
        section.append(&setting_row(&title, &toggle));
        quick.append(&setting_row(&title, &quick_toggle));
    }
    let microphone = gtk::Switch::builder().active(config.microphone).build();
    microphone.connect_active_notify(|microphone| {
        crate::CONFIG
            .write()
            .edit(|config| config.capture_video.microphone = microphone.is_active());
    });
    let quick_microphone = gtk::Switch::new();
    microphone
        .bind_property("active", &quick_microphone, "active")
        .bidirectional()
        .sync_create()
        .build();
    let microphone_title = fl!(I18N, "capture-microphone");
    videos.append(&setting_row(&microphone_title, &microphone));
    quick.append(&setting_row(&microphone_title, &quick_microphone));
    let remember = gtk::Switch::builder()
        .active(crate::CONFIG.read().capture_remember_source)
        .build();
    remember.connect_active_notify(|remember| {
        crate::CONFIG
            .write()
            .edit(|config| config.capture_remember_source = remember.is_active());
    });
    let quick_remember = gtk::Switch::new();
    remember
        .bind_property("active", &quick_remember, "active")
        .bidirectional()
        .sync_create()
        .build();
    let remember_title = fl!(I18N, "capture-remember-source");
    videos.append(&setting_row(&remember_title, &remember));
    quick.append(&setting_row(&remember_title, &quick_remember));
}

pub(super) fn photo_mode() -> Mode {
    let config = crate::CONFIG.read();
    Mode::Photo {
        source: if config.capture_photo_area == CaptureArea::Window {
            "window"
        } else {
            "monitor"
        },
        delay: [0, 3, 5, 10]
            .get(config.capture_photo_delay as usize)
            .copied()
            .unwrap_or(0),
        crop: config.capture_photo_area == CaptureArea::Region,
        format: config.capture_photo_format,
    }
}

pub(super) fn video_mode() -> Mode {
    let settings = crate::CONFIG.read().capture_video;
    Mode::Video {
        source: if settings.area == CaptureArea::Window {
            "window"
        } else {
            "monitor"
        },
        region: settings.area == CaptureArea::Region,
        settings,
    }
}
