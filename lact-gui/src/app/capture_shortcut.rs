use crate::I18N;
use adw::prelude::*;
use gtk::{gio, glib};
use i18n_embed_fl::fl;
use std::{cell::RefCell, collections::HashMap, rc::Rc};

const BUS: &str = "org.freedesktop.portal.Desktop";
const DESKTOP: &str = "/org/freedesktop/portal/desktop";
const INTERFACE: &str = "org.freedesktop.portal.GlobalShortcuts";
const SESSION: &str = "org.freedesktop.portal.Session";
const REQUEST: &str = "org.freedesktop.portal.Request";
// Keep the existing portal ID so upgrades reuse the user’s shortcut.
const PANEL: &str = "capture-image";
const RECORD: &str = "capture-record";
const PAUSE: &str = "capture-pause";
const SHORTCUTS: [(&str, &str, &str); 3] = [
    (PANEL, "capture-shortcut-open-panel", "CTRL+SHIFT+F12"),
    (RECORD, "capture-shortcut-toggle-recording", "ALT+1"),
    (PAUSE, "capture-shortcut-toggle-pause", "ALT+2"),
];
type Options = HashMap<&'static str, glib::Variant>;
type Response = HashMap<String, glib::Variant>;
type Path = glib::variant::ObjectPath;

fn token() -> String {
    format!("capture_{}", glib::uuid_string_random().replace('-', ""))
}

async fn request(
    bus: &gio::DBusConnection,
    method: &str,
    arguments: impl FnOnce(Options) -> glib::Variant,
) -> anyhow::Result<Response> {
    let handle = token();
    let sender = bus
        .unique_name()
        .ok_or_else(|| anyhow::anyhow!(fl!(I18N, "capture-error-dbus-session")))?;
    let sender = sender.trim_start_matches(':').replace('.', "_");
    let path = format!("{DESKTOP}/request/{sender}/{handle}");
    let (send, receive) = futures::channel::oneshot::channel();
    let send = RefCell::new(Some(send));
    let _subscription = bus.subscribe_to_signal(
        Some(BUS),
        Some(REQUEST),
        Some("Response"),
        Some(&path),
        None,
        gio::DBusSignalFlags::NONE,
        move |signal| {
            if let Some(send) = send.borrow_mut().take() {
                let _ = send.send(signal.parameters.get::<(u32, Response)>());
            }
        },
    );
    let args = arguments(HashMap::from([("handle_token", handle.to_variant())]));
    let reply = bus
        .call_future(
            Some(BUS),
            DESKTOP,
            INTERFACE,
            method,
            Some(&args),
            None,
            gio::DBusCallFlags::NONE,
            10_000,
        )
        .await?;
    anyhow::ensure!(
        reply
            .get::<(Path,)>()
            .is_some_and(|(actual,)| actual.as_str() == path),
        fl!(I18N, "capture-error-unexpected-portal-request")
    );

    use futures::{FutureExt, select};
    let timeout = glib::timeout_future_seconds(120).fuse();
    futures::pin_mut!(timeout);
    let (code, response) = select! {
        value = receive.fuse() => value?.ok_or_else(|| anyhow::anyhow!(fl!(I18N, "capture-error-invalid-portal-response")))?,
        () = timeout => {
            close(bus, &path, REQUEST);
            anyhow::bail!(fl!(I18N, "capture-error-portal-timeout"));
        }
    };
    anyhow::ensure!(code == 0, fl!(I18N, "capture-error-shortcut-unconfirmed"));
    Ok(response)
}

fn close(bus: &gio::DBusConnection, path: &str, interface: &str) {
    bus.call(
        Some(BUS),
        path,
        interface,
        "Close",
        None,
        None,
        gio::DBusCallFlags::NONE,
        3000,
        gio::Cancellable::NONE,
        |_| {},
    );
}

struct ShortcutSession {
    bus: gio::DBusConnection,
    path: Path,
    subscriptions: Vec<gio::SignalSubscription>,
}

impl Drop for ShortcutSession {
    fn drop(&mut self) {
        close(&self.bus, self.path.as_str(), SESSION);
    }
}

fn trigger(shortcuts: &[(String, Response)], id: &str) -> Option<String> {
    shortcuts
        .iter()
        .find(|(shortcut, _)| shortcut == id)
        .and_then(|(_, properties)| properties.get("trigger_description")?.get::<String>())
        .filter(|text| !text.is_empty())
}

fn activation(parameters: &glib::Variant, expected: &Path) -> Option<(String, Option<String>)> {
    let (path, id, _, options) = parameters.get::<(Path, String, u64, Response)>()?;
    if path != *expected || !SHORTCUTS.iter().any(|(shortcut, _, _)| *shortcut == id) {
        return None;
    }
    let token = options
        .get("activation_token")
        .and_then(glib::Variant::get::<String>)
        .filter(|token| !token.is_empty());
    Some((id, token))
}

fn shortcut_description(id: &str) -> String {
    match id {
        "capture-shortcut-open-panel" => fl!(I18N, "capture-shortcut-open-panel"),
        "capture-shortcut-toggle-recording" => fl!(I18N, "capture-shortcut-toggle-recording"),
        _ => fl!(I18N, "capture-shortcut-toggle-pause"),
    }
}

fn set_triggers(label: &gtk::Label, shortcuts: &[(String, Response)]) {
    let descriptions = SHORTCUTS.map(|(id, description, _)| {
        let keys = trigger(shortcuts, id).unwrap_or_else(|| fl!(I18N, "capture-no-shortcut"));
        format!("{} · {keys}", shortcut_description(description))
    });
    label.set_text(&descriptions.join("\n"));
}

async fn bind(
    label: &gtk::Label,
    open_panel: Rc<dyn Fn(Option<String>)>,
    toggle_recording: Rc<dyn Fn()>,
    toggle_pause: Rc<dyn Fn()>,
) -> anyhow::Result<ShortcutSession> {
    let bus = gio::bus_get_future(gio::BusType::Session).await?;
    let response = request(&bus, "CreateSession", |mut options| {
        options.insert("session_handle_token", token().to_variant());
        (options,).to_variant()
    })
    .await?;
    let path = response
        .get("session_handle")
        .and_then(glib::Variant::str)
        .ok_or_else(|| anyhow::anyhow!(fl!(I18N, "capture-error-session-missing")))?;
    let path = Path::try_from(path)?;
    let mut session = ShortcutSession {
        bus,
        path,
        subscriptions: Vec::new(),
    };
    session.subscriptions.push(session.bus.subscribe_to_signal(
        Some(BUS),
        Some(INTERFACE),
        Some("Activated"),
        Some(DESKTOP),
        None,
        gio::DBusSignalFlags::NONE,
        {
            let expected = session.path.clone();
            move |signal| match activation(signal.parameters, &expected) {
                Some((id, token)) if id == PANEL => open_panel(token),
                Some((id, _)) if id == RECORD => toggle_recording(),
                Some((id, _)) if id == PAUSE => toggle_pause(),
                _ => {}
            }
        },
    ));
    session.subscriptions.push(session.bus.subscribe_to_signal(
        Some(BUS),
        Some(INTERFACE),
        Some("ShortcutsChanged"),
        Some(DESKTOP),
        None,
        gio::DBusSignalFlags::NONE,
        {
            let expected = session.path.clone();
            let label = label.downgrade();
            move |signal| {
                if let Some((path, shortcuts)) =
                    signal.parameters.get::<(Path, Vec<(String, Response)>)>()
                    && path == expected
                    && let Some(label) = label.upgrade()
                {
                    set_triggers(&label, &shortcuts);
                }
            }
        },
    ));
    let response = request(&session.bus, "BindShortcuts", |options| {
        let shortcuts = SHORTCUTS.map(|(id, description, keys)| {
            let properties = HashMap::from([
                (
                    "description",
                    shortcut_description(description).to_variant(),
                ),
                ("preferred_trigger", keys.to_variant()),
            ]);
            (id, properties)
        });
        (session.path.clone(), shortcuts.to_vec(), "", options).to_variant()
    })
    .await?;
    let shortcuts = response
        .get("shortcuts")
        .and_then(glib::Variant::get::<Vec<(String, Response)>>)
        .unwrap_or_default();
    set_triggers(label, &shortcuts);
    Ok(session)
}

pub fn controls(
    open_panel: Rc<dyn Fn(Option<String>)>,
    toggle_recording: Rc<dyn Fn()>,
    toggle_pause: Rc<dyn Fn()>,
) -> gtk::Box {
    let controls = gtk::Box::new(gtk::Orientation::Vertical, 6);
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let configure = gtk::Button::with_label(&fl!(I18N, "capture-shortcuts-configure"));
    let disable = gtk::Button::with_label(&fl!(I18N, "capture-shortcuts-disable"));
    disable.set_visible(false);
    row.append(&configure);
    row.append(&disable);
    controls.append(&row);
    let label = gtk::Label::new(Some(&fl!(I18N, "capture-shortcuts-disabled")));
    label.set_xalign(0.0);
    label.set_wrap(true);
    label.add_css_class("ember-muted");
    controls.append(&label);

    let session = Rc::new(RefCell::new(None::<ShortcutSession>));
    disable.connect_clicked({
        let (session, configure, label) = (session.clone(), configure.downgrade(), label.clone());
        move |button| {
            session.borrow_mut().take();
            crate::CONFIG
                .write()
                .edit(|config| config.capture_shortcut_enabled = false);
            button.set_visible(false);
            if let Some(configure) = configure.upgrade() {
                configure.set_label(&fl!(I18N, "capture-shortcuts-configure"));
            }
            label.set_text(&fl!(I18N, "capture-shortcuts-disabled"));
        }
    });
    configure.connect_clicked({
        let disable = disable.downgrade();
        move |button| {
            let (session, label, open_panel, button, disable) = (
                session.clone(),
                label.clone(),
                open_panel.clone(),
                button.clone(),
                disable.clone(),
            );
            let (toggle_recording, toggle_pause) = (toggle_recording.clone(), toggle_pause.clone());
            button.set_sensitive(false);
            let existing = session
                .borrow()
                .as_ref()
                .map(|s| (s.bus.clone(), s.path.clone()));
            glib::MainContext::default().spawn_local(async move {
                if let Some((bus, path)) = existing {
                    let args = (path, "", Options::new()).to_variant();
                    if let Err(error) = bus
                        .call_future(
                            Some(BUS),
                            DESKTOP,
                            INTERFACE,
                            "ConfigureShortcuts",
                            Some(&args),
                            None,
                            gio::DBusCallFlags::NONE,
                            10_000,
                        )
                        .await
                    {
                        tracing::warn!(%error, "Could not configure the capture shortcut");
                        label.set_text(&fl!(I18N, "capture-shortcut-config-error"));
                    }
                } else {
                    label.set_text(&fl!(I18N, "capture-shortcut-waiting"));
                    match bind(&label, open_panel, toggle_recording, toggle_pause).await {
                        Ok(bound) => {
                            *session.borrow_mut() = Some(bound);
                            crate::CONFIG
                                .write()
                                .edit(|config| config.capture_shortcut_enabled = true);
                            button.set_label(&fl!(I18N, "capture-shortcuts-change"));
                            if let Some(disable) = disable.upgrade() {
                                disable.set_visible(true);
                            }
                        }
                        Err(error) => {
                            tracing::warn!(%error, "Could not register the capture shortcut");
                            label.set_text(&fl!(I18N, "capture-shortcut-failed"));
                        }
                    }
                }
                button.set_sensitive(true);
            });
        }
    });
    if crate::CONFIG.read().capture_shortcut_enabled {
        let configure = configure.downgrade();
        glib::idle_add_local_once(move || {
            if let Some(configure) = configure.upgrade() {
                configure.emit_clicked();
            }
        });
    }
    controls
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn displays_the_trigger_granted_to_the_panel_action() {
        assert_eq!(
            trigger(
                &[(
                    PANEL.into(),
                    HashMap::from([("trigger_description".into(), "Ctrl+F8".to_variant()),])
                )],
                PANEL
            )
            .as_deref(),
            Some("Ctrl+F8")
        );
        assert_eq!(
            trigger(
                &[
                    ("another".into(), Response::new()),
                    (PANEL.into(), Response::new())
                ],
                PANEL
            ),
            None
        );
    }
    #[test]
    fn accepts_the_panels_activation_token_only_for_its_own_session() {
        let path = Path::try_from("/capture/test").unwrap();
        let options = HashMap::from([("activation_token", "test-token".to_variant())]);
        assert_eq!(
            activation(
                &(path.clone(), PANEL, 10_u64, options.clone()).to_variant(),
                &path
            ),
            Some((PANEL.into(), Some("test-token".into())))
        );
        assert_eq!(
            activation(
                &(path.clone(), "another", 10_u64, options.clone()).to_variant(),
                &path
            ),
            None
        );
        let foreign = Path::try_from("/capture/another").unwrap();
        assert_eq!(
            activation(&(foreign, PANEL, 10_u64, options).to_variant(), &path),
            None
        );
        assert_eq!(
            activation(
                &(path.clone(), PANEL, 10_u64, Options::new()).to_variant(),
                &path
            ),
            Some((PANEL.into(), None))
        );
    }
}
