use super::process::{Capture, CaptureControl, Mode, capture_file, remembered_token_path};
use crate::config::CaptureImageFormat;
use crate::I18N;
use adw::prelude::*;
use gtk::{gdk, gio, glib};
use i18n_embed_fl::fl;
use std::{
    cell::{Cell, RefCell},
    fs,
    path::PathBuf,
    rc::Rc,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Crop {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
}

#[derive(Clone, Copy)]
pub(super) struct VideoCrop {
    region: Crop,
    source_size: (i32, i32),
}

impl VideoCrop {
    pub(super) fn argument(self) -> String {
        let Crop {
            x,
            y,
            width,
            height,
        } = self.region;
        let (source_width, source_height) = self.source_size;
        format!("{x}:{y}:{width}:{height}:{source_width}:{source_height}")
    }
}

fn video_crop(mut area: Crop) -> Option<Crop> {
    area.width -= area.width % 2;
    area.height -= area.height % 2;
    (area.width >= 16 && area.height >= 16).then_some(area)
}

#[derive(Clone, Copy)]
struct RegionViewport {
    scale: f64,
    left: f64,
    top: f64,
}

impl RegionViewport {
    fn new(view: (i32, i32), image: (i32, i32)) -> Option<Self> {
        if view.0 <= 0 || view.1 <= 0 || image.0 <= 0 || image.1 <= 0 {
            return None;
        }
        let scale =
            (f64::from(view.0) / f64::from(image.0)).min(f64::from(view.1) / f64::from(image.1));
        Some(Self {
            scale,
            left: (f64::from(view.0) - f64::from(image.0) * scale) / 2.0,
            top: (f64::from(view.1) - f64::from(image.1) * scale) / 2.0,
        })
    }

    fn image_point(self, x: f64, y: f64) -> (f64, f64) {
        ((x - self.left) / self.scale, (y - self.top) / self.scale)
    }
}

fn image_crop(image: (i32, i32), start: (f64, f64), end: (f64, f64)) -> Option<Crop> {
    let x = |value: f64| value.clamp(0.0, f64::from(image.0)).round() as i32;
    let y = |value: f64| value.clamp(0.0, f64::from(image.1)).round() as i32;
    let (x1, x2) = (x(start.0.min(end.0)), x(start.0.max(end.0)));
    let (y1, y2) = (y(start.1.min(end.1)), y(start.1.max(end.1)));
    (x2 > x1 && y2 > y1).then_some(Crop {
        x: x1,
        y: y1,
        width: x2 - x1,
        height: y2 - y1,
    })
}

#[derive(Clone, Copy)]
enum RegionDrag {
    Select {
        start: (f64, f64),
    },
    Move(Crop),
    Resize {
        fixed: (f64, f64),
        corner: (f64, f64),
    },
    ResizeEdge {
        crop: Crop,
        edge: RegionEdge,
    },
}

#[derive(Clone, Copy)]
enum RegionEdge {
    Left,
    Top,
    Right,
    Bottom,
}

impl RegionDrag {
    fn from_hit(crop: Option<Crop>, point: (f64, f64), handle_radius: f64) -> Self {
        let Some(crop) = crop else {
            return Self::Select { start: point };
        };
        let left = f64::from(crop.x);
        let top = f64::from(crop.y);
        let right = f64::from(crop.x + crop.width);
        let bottom = f64::from(crop.y + crop.height);
        for (corner, fixed) in [
            ((left, top), (right, bottom)),
            ((right, top), (left, bottom)),
            ((right, bottom), (left, top)),
            ((left, bottom), (right, top)),
        ] {
            if (point.0 - corner.0).abs() <= handle_radius
                && (point.1 - corner.1).abs() <= handle_radius
            {
                return Self::Resize { fixed, corner };
            }
        }
        let middle_x = (left + right) / 2.0;
        let middle_y = (top + bottom) / 2.0;
        for (edge, handle, within) in [
            (
                RegionEdge::Left,
                (left, middle_y),
                (point.1 - middle_y).abs(),
            ),
            (RegionEdge::Top, (middle_x, top), (point.0 - middle_x).abs()),
            (
                RegionEdge::Right,
                (right, middle_y),
                (point.1 - middle_y).abs(),
            ),
            (
                RegionEdge::Bottom,
                (middle_x, bottom),
                (point.0 - middle_x).abs(),
            ),
        ] {
            if (point.0 - handle.0).abs() <= handle_radius
                && (point.1 - handle.1).abs() <= handle_radius
                && within <= f64::from(crop.width.max(crop.height)) / 2.0
            {
                return Self::ResizeEdge { crop, edge };
            }
        }
        if (left..=right).contains(&point.0) && (top..=bottom).contains(&point.1) {
            Self::Move(crop)
        } else {
            Self::Select { start: point }
        }
    }

    fn update(self, image: (i32, i32), delta: (f64, f64)) -> Option<Crop> {
        let offset = |point: (f64, f64)| (point.0 + delta.0, point.1 + delta.1);
        match self {
            Self::Select { start } => image_crop(image, start, offset(start)),
            Self::Resize { fixed, corner } => image_crop(image, fixed, offset(corner)),
            Self::ResizeEdge { mut crop, edge } => {
                match edge {
                    RegionEdge::Left => {
                        let right = crop.x + crop.width;
                        crop.x = (f64::from(crop.x) + delta.0)
                            .round()
                            .clamp(0.0, f64::from(right - 1))
                            as i32;
                        crop.width = right - crop.x;
                    }
                    RegionEdge::Top => {
                        let bottom = crop.y + crop.height;
                        crop.y = (f64::from(crop.y) + delta.1)
                            .round()
                            .clamp(0.0, f64::from(bottom - 1))
                            as i32;
                        crop.height = bottom - crop.y;
                    }
                    RegionEdge::Right => {
                        let right = (f64::from(crop.x + crop.width) + delta.0)
                            .round()
                            .clamp(f64::from(crop.x + 1), f64::from(image.0))
                            as i32;
                        crop.width = right - crop.x;
                    }
                    RegionEdge::Bottom => {
                        let bottom = (f64::from(crop.y + crop.height) + delta.1)
                            .round()
                            .clamp(f64::from(crop.y + 1), f64::from(image.1))
                            as i32;
                        crop.height = bottom - crop.y;
                    }
                }
                Some(crop)
            }
            Self::Move(mut crop) => {
                crop.x = (f64::from(crop.x) + delta.0).round() as i32;
                crop.y = (f64::from(crop.y) + delta.1).round() as i32;
                crop.x = crop.x.clamp(0, image.0 - crop.width);
                crop.y = crop.y.clamp(0, image.1 - crop.height);
                Some(crop)
            }
        }
    }
}

fn selected_region(selection: Option<Crop>, video: bool) -> Option<Crop> {
    selection.and_then(|area| if video { video_crop(area) } else { Some(area) })
}

async fn select_region(
    parent: &gtk::Window,
    texture: &gdk::Texture,
    video_stop: Option<Rc<CaptureControl>>,
) -> Option<Crop> {
    let video = video_stop.is_some();
    let image = (texture.width(), texture.height());
    let dialog = gtk::Window::builder()
        .transient_for(parent)
        .modal(true)
        .decorated(false)
        .title(&fl!(I18N, "capture-select-region"))
        .build();
    dialog.add_css_class("ember-region-selector");

    let picture = gtk::Picture::for_paintable(texture);
    picture.set_content_fit(gtk::ContentFit::Contain);
    picture.set_can_shrink(true);
    let overlay = gtk::Overlay::new();
    overlay.set_child(Some(&picture));
    let canvas = gtk::DrawingArea::new();
    canvas.set_cursor_from_name(Some("crosshair"));
    overlay.add_overlay(&canvas);
    dialog.set_child(Some(&overlay));

    let selection = Rc::new(Cell::new(None::<Crop>));
    let controls = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    controls.add_css_class("ember-region-controls");
    controls.set_halign(gtk::Align::Center);
    controls.set_valign(gtk::Align::End);
    controls.set_margin_bottom(24);
    let close = gtk::Button::from_icon_name("window-close-symbolic");
    close.set_tooltip_text(Some(&fl!(I18N, "capture-cancel-esc")));
    controls.append(&close);
    let label = gtk::Label::new(Some(&if video {
        fl!(I18N, "capture-video-region")
    } else {
        fl!(I18N, "capture-photo-region")
    }));
    controls.append(&label);
    let dimensions = gtk::Label::new(None);
    dimensions.add_css_class("ember-muted");
    dimensions.add_css_class("ember-region-dimensions");
    controls.append(&dimensions);
    let keyboard_help = gtk::Label::new(Some(&fl!(I18N, "capture-region-keyboard-help")));
    keyboard_help.add_css_class("ember-region-keyboard-help");
    controls.append(&keyboard_help);
    let confirm = gtk::Button::from_icon_name(if video {
        "media-record-symbolic"
    } else {
        "camera-photo-symbolic"
    });
    confirm.add_css_class("suggested-action");
    confirm.add_css_class("ember-capture-shutter");
    confirm.set_tooltip_text(Some(&if video {
        fl!(I18N, "capture-start-recording-enter")
    } else {
        fl!(I18N, "capture-save-region-enter")
    }));
    controls.append(&confirm);
    overlay.add_overlay(&controls);
    let refresh = Rc::new({
        let (selection, dimensions, confirm) = (selection.clone(), dimensions, confirm.clone());
        move || {
            let selected = selected_region(selection.get(), video);
            confirm.set_sensitive(selected.is_some());
            if let Some(area) = selected {
                dimensions.set_text(&format!("{} × {}", area.width, area.height));
            } else {
                dimensions.set_text(&fl!(I18N, "capture-select-area"));
            }
        }
    });
    refresh();

    let drag = gtk::GestureDrag::new();
    let drag_mode = Rc::new(Cell::new(None::<(RegionDrag, f64)>));
    drag.connect_drag_begin({
        let (selection, drag_mode) = (selection.clone(), drag_mode.clone());
        move |gesture, x, y| {
            let Some(canvas) = gesture.widget() else {
                return;
            };
            let Some(view) = RegionViewport::new((canvas.width(), canvas.height()), image) else {
                return;
            };
            drag_mode.set(Some((
                RegionDrag::from_hit(selection.get(), view.image_point(x, y), 11.0 / view.scale),
                view.scale,
            )));
        }
    });
    drag.connect_drag_update({
        let (selection, refresh) = (selection.clone(), refresh.clone());
        move |gesture, dx, dy| {
            let Some((mode, scale)) = drag_mode.get() else {
                return;
            };
            selection.set(mode.update(image, (dx / scale, dy / scale)));
            refresh();
            if let Some(canvas) = gesture.widget() {
                canvas.queue_draw();
            }
        }
    });
    canvas.add_controller(drag);
    canvas.set_draw_func({
        let selection = selection.clone();
        move |_, cr, width, height| {
            let Some(view) = RegionViewport::new((width, height), image) else {
                return;
            };
            let rectangle = selection.get().map(|area| {
                (
                    view.left + f64::from(area.x) * view.scale,
                    view.top + f64::from(area.y) * view.scale,
                    f64::from(area.width) * view.scale,
                    f64::from(area.height) * view.scale,
                )
            });

            cr.set_fill_rule(gtk::cairo::FillRule::EvenOdd);
            cr.rectangle(0.0, 0.0, f64::from(width), f64::from(height));
            if let Some((x, y, w, h)) = rectangle {
                cr.rectangle(x, y, w, h);
            }
            cr.set_source_rgba(0.0, 0.0, 0.0, 0.52);
            let _ = cr.fill();
            if let Some((x, y, w, h)) = rectangle {
                cr.set_source_rgb(0.93, 0.11, 0.14);
                cr.set_line_width(2.0);
                cr.rectangle(x, y, w, h);
                let _ = cr.stroke();
                for (x, y) in [
                    (x, y),
                    (x + w / 2.0, y),
                    (x + w, y),
                    (x + w, y + h / 2.0),
                    (x + w, y + h),
                    (x + w / 2.0, y + h),
                    (x, y + h),
                    (x, y + h / 2.0),
                ] {
                    cr.arc(x, y, 5.5, 0.0, std::f64::consts::TAU);
                    let _ = cr.fill();
                }
            }
        }
    });

    let (send, receive) = futures::channel::oneshot::channel();
    let send = Rc::new(RefCell::new(Some(send)));
    let finish = Rc::new(move |result| {
        if let Some(send) = send.borrow_mut().take() {
            let _ = send.send(result);
        }
    });
    close.connect_clicked({
        let finish = finish.clone();
        move |_| finish(None)
    });
    confirm.connect_clicked({
        let (selection, finish) = (selection.clone(), finish.clone());
        move |_| {
            if let Some(area) = selected_region(selection.get(), video) {
                finish(Some(area));
            }
        }
    });
    dialog.connect_close_request({
        let finish = finish.clone();
        move |_| {
            finish(None);
            glib::Propagation::Proceed
        }
    });
    let keys = gtk::EventControllerKey::new();
    keys.connect_key_pressed({
        let selection = selection.clone();
        let canvas = canvas.downgrade();
        let refresh = refresh.clone();
        move |_, key, _, modifiers| {
            let arrow = match key {
                gdk::Key::Left => Some((-1.0, 0.0)),
                gdk::Key::Right => Some((1.0, 0.0)),
                gdk::Key::Up => Some((0.0, -1.0)),
                gdk::Key::Down => Some((0.0, 1.0)),
                _ => None,
            };
            if let (Some((dx, dy)), Some(mut area)) = (arrow, selection.get()) {
                if modifiers.contains(gdk::ModifierType::SHIFT_MASK) {
                    area.width = (area.width + dx as i32).clamp(1, image.0 - area.x);
                    area.height = (area.height + dy as i32).clamp(1, image.1 - area.y);
                } else {
                    area.x = (area.x + dx as i32).clamp(0, image.0 - area.width);
                    area.y = (area.y + dy as i32).clamp(0, image.1 - area.height);
                }
                selection.set(Some(area));
                refresh();
                if let Some(canvas) = canvas.upgrade() {
                    canvas.queue_draw();
                }
                return glib::Propagation::Stop;
            }
            match key {
                gdk::Key::Escape => finish(None),
                gdk::Key::Return | gdk::Key::KP_Enter => confirm.emit_clicked(),
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        }
    });
    dialog.add_controller(keys);
    dialog.fullscreen();
    dialog.present();
    let cancel = video_stop.as_ref().map(|control| {
        let dialog = dialog.downgrade();
        control.stop.connect_local("cancelled", false, move |_| {
            if let Some(dialog) = dialog.upgrade() {
                dialog.close();
            }
            None
        })
    });
    let result = receive.await.ok().flatten();
    if let (Some(control), Some(cancel)) = (video_stop, cancel) {
        control.stop.disconnect(cancel);
    }
    dialog.close();
    result
}

pub(super) async fn crop_image(
    parent: &gtk::Window,
    capture: Capture,
) -> anyhow::Result<Option<PathBuf>> {
    let Some(texture) = capture.preview else {
        return Ok(Some(capture.path));
    };
    let bounds = select_region(parent, &texture, None).await;
    gio::spawn_blocking(move || {
        let result = (|| -> anyhow::Result<Option<PathBuf>> {
            if let Some(area) = bounds {
                let image = gdk_pixbuf::Pixbuf::from_file(&capture.path)?;
                let region = image.new_subpixbuf(area.x, area.y, area.width, area.height);
                match capture.destination.extension().and_then(|ext| ext.to_str()) {
                    Some("jpg") => {
                        region.savev(&capture.destination, "jpeg", &[("quality", "95")])?;
                    }
                    Some("webp") => {
                        region.savev(&capture.destination, "webp", &[("quality", "90")])?;
                    }
                    _ => region.savev(&capture.destination, "png", &[])?
                }
                return Ok(Some(capture.destination));
            }
            Ok(None)
        })();
        let _ = fs::remove_file(capture.path);
        result
    })
    .await
    .map_err(|_| anyhow::anyhow!(fl!(I18N, "capture-save-region-error")))?
}

pub(super) async fn record_region(
    parent: &gtk::Window,
    mode: Mode,
    cursor: bool,
    flag: Rc<CaptureControl>,
    remember_source: bool,
    status: &gtk::Label,
    stop: &gtk::Button,
) -> anyhow::Result<Option<Capture>> {
    let persistent_token = remember_source.then(|| remembered_token_path("monitor"));
    let token_path = persistent_token.clone().unwrap_or_else(|| {
        glib::user_cache_dir()
            .join("captura")
            .join(format!("{}.portal-token", glib::uuid_string_random()))
    });
    let result = async {
        let preview = capture_file(
            Mode::Photo {
                source: "monitor",
                delay: 0,
                crop: true,
                format: CaptureImageFormat::Png,
            },
            cursor,
            flag.clone(),
            Some(&token_path),
            None,
        )
        .await?;
        let Some(Capture {
            path,
            preview: Some(texture),
            ..
        }) = preview
        else {
            return Ok(None);
        };
        let source_size = (texture.width(), texture.height());
        let selected = if flag.stop.is_cancelled() {
            None
        } else {
            select_region(parent, &texture, Some(flag.clone())).await
        };
        let _ = gio::spawn_blocking(move || fs::remove_file(path)).await;
        let Some(region) = selected.filter(|_| !flag.stop.is_cancelled()) else {
            return Ok(None);
        };
        status.set_text(&fl!(I18N, "capture-region-starting"));
        stop.set_label(&fl!(I18N, "capture-stop-save"));
        Ok(capture_file(
            mode,
            cursor,
            flag,
            Some(&token_path),
            Some(VideoCrop {
                region,
                source_size,
            }),
        )
        .await?)
    }
    .await;
    if persistent_token.is_none() {
        let _ = gio::spawn_blocking(move || fs::remove_file(token_path)).await;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn region_uses_image_coordinates_and_clamps_letterboxing() {
        assert_eq!(
            {
                let viewport = RegionViewport::new((800, 600), (1600, 800)).unwrap();
                image_crop(
                    (1600, 800),
                    viewport.image_point(600.0, 400.0),
                    viewport.image_point(200.0, 10.0),
                )
            },
            Some(Crop {
                x: 400,
                y: 0,
                width: 800,
                height: 600
            })
        );
        assert_eq!(
            {
                let viewport = RegionViewport::new((800, 600), (1600, 800)).unwrap();
                image_crop(
                    (1600, 800),
                    viewport.image_point(10.0, 20.0),
                    viewport.image_point(70.0, 90.0),
                )
            },
            None
        );
    }
    #[test]
    fn recording_region_rounds_inward_and_rejects_tiny_areas() {
        let crop = Crop {
            x: 17,
            y: 29,
            width: 641,
            height: 359,
        };
        let region = video_crop(crop).unwrap();
        assert_eq!(
            (region.x, region.y, region.width, region.height),
            (17, 29, 640, 358)
        );
        assert_eq!(
            VideoCrop {
                region,
                source_size: (1920, 1080)
            }
            .argument(),
            "17:29:640:358:1920:1080"
        );
        assert!(video_crop(Crop { width: 15, ..crop }).is_none());
    }
    #[test]
    fn region_handles_resize_and_movement_within_the_monitor() {
        let original = Crop {
            x: 100,
            y: 80,
            width: 400,
            height: 300,
        };
        let image = (800, 600);
        let corner = RegionDrag::from_hit(Some(original), (500.0, 380.0), 10.0);
        assert_eq!(
            corner.update(image, (700.0, 40.0)),
            Some(Crop {
                x: 100,
                y: 80,
                width: 700,
                height: 340
            })
        );
        let center = RegionDrag::from_hit(Some(original), (250.0, 230.0), 10.0);
        assert_eq!(
            center.update(image, (-999.0, 999.0)),
            Some(Crop {
                x: 0,
                y: 300,
                ..original
            })
        );
    }
}
