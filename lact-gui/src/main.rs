// GUI-only entry point for the Adrenalina Flatpak.
fn main() -> anyhow::Result<()> {
    if std::env::args().any(|arg| arg == "--display-adjustment-service") {
        return lact_gui::run_display_adjustment_service();
    }
    if std::env::args().any(|arg| arg == "--gamescope-test-client") {
        return lact_gui::run_gamescope_test_client();
    }
    lact_gui::run(lact_schema::args::GuiArgs::default())
}
