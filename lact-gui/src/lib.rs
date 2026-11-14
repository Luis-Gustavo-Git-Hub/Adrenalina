mod app;
mod config;
mod service_setup;

use std::{
    panic,
    sync::{LazyLock, atomic::AtomicBool, atomic::Ordering},
};

use anyhow::Context;
use app::{APP_BROKER, AppModel, msg::AppMsg};
use config::UiConfig;
use i18n_embed::{
    LanguageLoader,
    fluent::{FluentLanguageLoader, fluent_language_loader},
    unic_langid::LanguageIdentifier,
};
use lact_schema::{args::GuiArgs, i18n};
use relm4::{
    RelmApp, SharedState,
    gtk::{glib, glib::MainContext},
};
use rust_embed::RustEmbed;
use tracing::metadata::LevelFilter;
use tracing_subscriber::EnvFilter;

static CONFIG: SharedState<UiConfig> = SharedState::new();
static PANICKED: AtomicBool = AtomicBool::new(false);

const GUI_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const APP_ID: &str = "io.github.HawkofLight.EmberGPU";
pub const REPO_URL: &str = "https://github.com/ilya-zlobintsev/LACT";

pub(crate) static I18N: LazyLock<FluentLanguageLoader> = LazyLock::new(|| {
    i18n::loader(
        fluent_language_loader!(),
        &Localizations,
        cfg!(test).then(|| vec!["en-US".parse().unwrap()]),
    )
});

#[derive(RustEmbed)]
#[folder = "i18n"]
pub struct Localizations;

pub fn run(args: GuiArgs) -> anyhow::Result<()> {
    let env_filter = EnvFilter::builder()
        .with_default_directive(LevelFilter::INFO.into())
        .parse(args.log_level.as_deref().unwrap_or_default())
        .context("Invalid log level")?;
    if let Some(log_file) = app::diagnostics::make_log_writer() {
        tracing_subscriber::fmt()
            .with_env_filter(env_filter)
            .with_writer(move || app::diagnostics::LogWriter::new(log_file.clone()))
            .try_init()
            .map_err(|err| anyhow::anyhow!("Could not initialize file logging: {err}"))?;
    } else {
        tracing_subscriber::fmt()
            .with_env_filter(env_filter)
            .try_init()
            .map_err(|err| anyhow::anyhow!("Could not initialize logging: {err}"))?;
    }

    // Start importing MangoHud logs before connecting to the daemon or building
    // the first page. This keeps FPS session capture independent of navigation.
    app::initialize_fps_source();

    // handle panic
    let old_hook = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        old_hook(info);

        if PANICKED.swap(true, Ordering::SeqCst) {
            return;
        }

        let panic_msg = if let Some(msg) = info.payload().downcast_ref::<&str>() {
            msg.to_string()
        } else if let Some(msg) = info.payload().downcast_ref::<String>() {
            msg.clone()
        } else {
            "Unknown panic".to_string()
        };

        let location = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "unknown location".to_string());

        let full_msg = format!("Application panicked at {location}:\n{panic_msg}");

        let main_context = MainContext::default();
        if main_context.is_owner() {
            APP_BROKER.send(AppMsg::Crash(full_msg));
            // when panic happens in the main thread, it buble up and kills the mainLoop
            // which results in the application being unresponsive.
            // this hack "revives" it
            let loop_ = glib::MainLoop::new(Some(&main_context), false);
            glib::idle_add_local_once(move || {
                loop_.run();
            });
        } else {
            main_context.invoke_with_priority(glib::Priority::HIGH, move || {
                APP_BROKER.send(AppMsg::Crash(full_msg));
            });
        }
    }));

    if let Some(existing_config) = UiConfig::load() {
        *CONFIG.write() = existing_config;
    }

    // Initialize system localization before applying the saved override.
    if let Some(language) = &CONFIG.read().language
        && let Err(err) = select_language(language, &I18N, &i18n::LANGUAGE_LOADER)
    {
        tracing::warn!(%language, "Could not apply saved language: {err:#}");
    }

    RelmApp::new(APP_ID)
        .with_broker(&APP_BROKER)
        .with_args(vec![])
        .run_async::<AppModel>(args);
    Ok(())
}

/// Small, visible client used by the Diagnostics Gamescope probe. It is
/// launched as a child process so the test exercises the same nested display
/// path as a real game while keeping the main GTK loop responsive.
pub fn run_gamescope_test_client() -> anyhow::Result<()> {
    use i18n_embed_fl::fl;
    use relm4::gtk::prelude::*;

    let app = relm4::gtk::Application::new(
        Some("io.github.hawkoflight.EmberGPU.GamescopeProbe"),
        relm4::gtk::gio::ApplicationFlags::NON_UNIQUE,
    );
    app.connect_activate(|app| {
        let window = relm4::gtk::ApplicationWindow::builder()
            .application(app)
            .title(fl!(I18N, "gamescope-probe-title"))
            .default_width(800)
            .default_height(450)
            .decorated(false)
            .build();
        let content = relm4::gtk::Box::new(relm4::gtk::Orientation::Vertical, 16);
        content.set_halign(relm4::gtk::Align::Center);
        content.set_valign(relm4::gtk::Align::Center);
        content.add_css_class("view");
        let title = relm4::gtk::Label::new(Some(&fl!(I18N, "gamescope-probe-heading")));
        title.add_css_class("title-1");
        let instructions = relm4::gtk::Label::new(Some(&fl!(I18N, "gamescope-probe-instructions")));
        instructions.set_justify(relm4::gtk::Justification::Center);
        let pointer = relm4::gtk::Label::new(Some(&fl!(
            I18N,
            "gamescope-probe-pointer",
            x = "—",
            y = "—"
        )));
        pointer.add_css_class("title-2");
        content.append(&title);
        content.append(&instructions);
        content.append(&pointer);
        let motion = relm4::gtk::EventControllerMotion::new();
        let pointer_label = pointer.clone();
        motion.connect_motion(move |_, x, y| {
            pointer_label.set_text(&fl!(
                I18N,
                "gamescope-probe-pointer",
                x = format!("{x:.0}"),
                y = format!("{y:.0}")
            ));
        });
        window.add_controller(motion);
        window.set_child(Some(&content));
        window.present();
        window.fullscreen();
        let probe_window = window.clone();
        relm4::gtk::glib::timeout_add_seconds_local_once(2, move || {
            println!(
                "ADRENALINA_GAMESCOPE_PROBE_SURFACE={}x{}",
                probe_window.width(),
                probe_window.height()
            );
            println!(
                "ADRENALINA_GAMESCOPE_PROBE_FULLSCREEN={}",
                probe_window.is_fullscreen()
            );
        });
        let app = app.clone();
        let window = window.clone();
        relm4::gtk::glib::timeout_add_seconds_local_once(10, move || {
            window.close();
            app.quit();
        });
    });
    // The command-line switch was consumed by `main`, so do not feed it back
    // to GTK's option parser. `Application::run()` parses process arguments
    // and otherwise exits with "Unknown option --gamescope-test-client".
    app.run_with_args(&[] as &[&str]);
    Ok(())
}

/// Entry point used only by the portal's headless login worker.
pub fn run_display_adjustment_service() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::new("info"))
        .try_init()
        .ok();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .context("could not create display service runtime")?;
    runtime.block_on(app::pages::display_controls::run_background_service())
}

fn select_language(
    language: &str,
    gui_loader: &FluentLanguageLoader,
    schema_loader: &FluentLanguageLoader,
) -> anyhow::Result<()> {
    let language: LanguageIdentifier = language.parse().context("Invalid language identifier")?;
    anyhow::ensure!(
        gui_loader
            .available_languages(&Localizations)?
            .contains(&language),
        "Language is not available in GUI localizations"
    );
    let requested = [language];
    i18n_embed::select(gui_loader, &Localizations, &requested)?;
    i18n_embed::select(schema_loader, &i18n::Localizations, &requested)?;
    Ok(())
}
