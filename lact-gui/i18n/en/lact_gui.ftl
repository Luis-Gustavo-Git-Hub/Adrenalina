language = Language
language-system-default = System Default
language-restart-notice = Restart the LACT GUI to apply language changes.

experimental-features = Experimental Features
nvidia-pstate-offsets = NVIDIA per-P-state offsets
nvidia-pstate-offsets-description = Expose offsets for non-P0 states. Disabled by default because no known device/driver version supports it.

info-page = Hardware Info
oc-page = Overclocking
thermals-page = Thermals
software-page = Software Info
displays-page = Display Info
detach-page = Detach {$page}
page-detached = This page is open in another window.
show-page-window = Focus Window
reattach-page = Return to Main Window

hardware-info = Hardware Information

system-section = System
lact-daemon = LACT Daemon
lact-gui = LACT GUI
kernel-version = Kernel Version

instance = Instance
device-name = Device Name
platform-name = Platform Name
api-version = API Version
version = Version
driver-name = Driver Name
driver-version = Driver Version
compute-units = Compute Units
cl-c-version = OpenCL C Version
workgroup-size = Workgroup Size
global-memory = Global Memory
local-memory = Local Memory
features = Features
extensions = Extensions
show-button = Show
device-not-found = {$kind} device not found
cache-info = Cache Information
hw-ip-info = Hardware IP Information
hw-queues = Queues
amd-cache-desc = {$size} L{$level} {$types} cache { $shared ->
    [1] local to each CU
    *[other] shared between {$shared} CUs
}
nvidia-cache-desc = {$size} L{$level}
cache-data = Data
cache-instruction = Data
cache-cpu = CPU

monitoring-section = Monitoring
thresholds-section = Thresholds &amp; Limits
fan-control-section = Fan Control
temperatures = Temperatures
oc-missing-fan-control-warning = Warning: Overclocking support is disabled, fan control functionality is not available.
fan-speed = Fan Speed
no-fan-detected = No fan detected
no-sensors-found = No sensors found
throttling = Throttling
auto-page = Automatic
curve-page = Curve
static-page = Static
target-temp = Target temperature (°C)
acoustic-limit = Acoustic Limit (RPM)
acoustic-target = Acoustic Target (RPM)
min-fan-speed = Minimum Fan Speed (%)
zero-rpm = Zero RPM
zero-rpm-stop-temp = Zero RPM stop temperature (°C)
static-speed = Static Speed (%)
reset-button = Reset
reset-now-button = Reset Now
default-button = Default
pmfw-reset-warning = Warning: this resets the fan firmware settings!

temperature-sensor = Temperature Sensor
spindown-delay = Spindown Delay (ms)
spindown-delay-tooltip = How long the GPU needs to remain at a lower temperature value before ramping down the fan
speed-change-threshold = Speed Change Threshold (°C)
automatic-mode-threshold = Automatic Mode Threshold (°C)
automatic-mode-threshold-tooltip = Switch fan control to auto mode when the temperature is below this point.

    Many Nvidia GPUs only support stopping the fan in the automatic fan control mode, while a custom curve has a limited speed range such as 30-100%.

    This option allows to work around this limitation by only using the custom curve when above a specific temperature, with the card's builtin auto mode that supports zero RPM being used below it.

amd-oc = AMD Overclocking
amd-oc-disabled = AMD Overclocking is not enabled! <a href="https://github.com/ilya-zlobintsev/LACT/wiki/Overclocking-(AMD)">Some functionality will not be available.</a>
amd-oc-status = AMD Overclocking is currently: <b>{$status ->
    [true] Enabled
    [false] Disabled
    *[other] Unknown
}</b>
amd-oc-detected-system-config = Detected system configuration: <b>{$config ->
    [unsupported] Unsupported
    *[other] {$config}
}</b>
amd-oc-description =
    {$config ->
        [rpm-ostree] This option will toggle AMD overdrive support by setting boot flags through <b>rpm-ostree</b>.
        [unsupported]
            The current system is not recognized as supported for automatic overdrive configuration.
            You may attempt to enable overclocking from LACT, but a manual initramfs regeneration may be required for it to take effect.
            If that fails, a fallback option is to add <b>amdgpu.ppfeaturemask=0xffffffff</b> as a boot parameter in your bootloader.
        *[other] This option will toggle AMD overdrive support by creating a file at <b>{$path}</b> and updating the initramfs.
    }

    See <a href="https://github.com/ilya-zlobintsev/LACT/wiki/Overclocking-(AMD)">the wiki</a> for more information.
enable-amd-oc-description = This will enable the overdrive feature of the amdgpu driver by creating a file at <b>{$path}</b> and updating the initramfs. Are you sure you want to do this?
disable-amd-oc = Disable AMD Overclocking
enable-amd-oc = Enable AMD Overclocking
disable-amd-oc-description = This will disable AMD overclocking support (overdrive) on next reboot.
amd-oc-updating-configuration = Updating configuration (this may take a while)
amd-oc-updating-done = Configuration updated, please reboot to apply changes.

reset-config = Reset Configuration
reset-config-description = This will reset all GPU settings to their defaults and permanently delete all profiles

apply-button = Apply
confirm = Confirm
confirm-settings = Confirm Settings
revert-button = Revert
settings-confirmation = Do you want to keep the new settings? (Reverting in {$seconds_left} seconds)

power-cap = Power Limit
power-section = Power

watt = W
ghz = GHz
mhz = MHz
mv = mV
bytes = bytes
kibibyte = KiB
mebibyte = MiB
gibibyte = GiB

stats-section = Statistics
gpu-clock = GPU Core Clock
core-section = Core
gpu-clock-avg = GPU Core Clock (Average)
gpu-clock-target = GPU Core Clock (Target)
gpu-voltage = GPU Voltage
gpu-temp = Temperature
gpu-usage = GPU Usage
vram-clock = VRAM Clock
vram-section = VRAM
power-usage = Power Usage
extra-clocks = Extra Clocks
no-throttling = No
unknown-throttling = Unknown
missing-stat = N/A
vram-usage = VRAM Usage:
gtt-usage = GTT Usage:

igpu-section = Integrated Graphics
uma-carveout = UMA Carveout Size
uma-carveout-caption = Amount of memory reserved as dedicated VRAM. Requires a reboot to take effect.

performance-level-auto = Automatic
performance-level-high = Highest Clocks
performance-level-low = Lowest Clocks
performance-level-manual = Manual
performance-level-profile-standard = Profiling Standard
performance-level-profile-min-sclk = Profiling Lowest GPU Clock
performance-level-profile-min-mclk = Profiling Lowest VRAM Clock
performance-level-profile-peak = Profiling Peak
performance-level-auto-description = Automatically adjust GPU and VRAM clocks. (Default)
performance-level-high-description = Always use the highest clockspeeds for GPU and VRAM
performance-level-low-description = Always use the lowest clockspeeds for GPU and VRAM
performance-level-manual-description = Manual performance control
performance-level-profile-standard-description = Fixed profiling mode
performance-level-profile-min-sclk-description = Forces the GPU clock to lowest level
performance-level-profile-min-mclk-description = Forces the VRAM clock to lowest level
performance-level-profile-peak-description = Forces GPU and VRAM clocks to highest levels

performance-level = Performance Level
power-profile-mode = Power Profile Mode
manual-level-needed = Performance level has to be set to "manual" to use power states and modes
power-mizer-mode = PowerMizer Mode
power-mizer-mode-auto = Auto
power-mizer-mode-adaptive = Adaptive
power-mizer-mode-prefer-maximum-performance = Prefer Maximum Performance
power-mizer-mode-prefer-consistent-performance = Prefer Consistent Performance
power-mizer-mode-auto-description = Let the driver choose the performance policy.
power-mizer-mode-adaptive-description = Adjust GPU clocks based on GPU usage.
power-mizer-mode-prefer-maximum-performance-description = Favor maximum performance within driver limits.
power-mizer-mode-prefer-consistent-performance-description = Lock to GPU base clocks.

overclock-section = Clockspeed and Voltage
advanced-features = Advanced features
show-all-pstates = All P-States
enable-locked-clocks = Locked Clocks
enable-vf-curve = Custom VF Curve
pstate-list-description = <b>The following values are clock offsets for each P-State, going from highest to lowest.</b>
no-clocks-data = No clocks data available
reset-oc-tooltip = Warning: this resets all clock settings to defaults!
vf-curve-editor = VF Curve Editor
nvidia-vf-curve-warning = The voltage-frequency curve editor relies on undocumented driver functionality.
    <span weight = "heavy" underline = "single">Use at your own risk</span>.
voltage = Voltage
frequency = Frequency
vf-active-curve = Active Curve
vf-base-curve = Base Curve
vf-curve-visible-range = Visible Range (%):
vf-curve-visible-range-to = to
vf-curve-flatten-right = Flatten curve to the right
vf-curve-flatten-selection = Flatten selection
vf-curve-editing-disabled = VF curve editing is disabled on the OC page

gpu-clock-offset = Clock Offset
max-clock = Maximum Clock
max-gpu-voltage = Maximum Voltage
min-clock = Minimum Clock
min-gpu-voltage = Minimum Voltage
gpu-voltage-offset = Voltage Offset
gpu-voltage-boost = Voltage Boost
gpu-voltage-boost-tooltip = Controls how much of the additional voltage headroom defined by the driver is available. 100% means all of this headroom, not 100% of total GPU voltage. More headroom may sustain higher clockspeeds but increases power draw and heat.
pstate-clock-offset = P-State {$pstate} Clock Offset
pstate-clock = P-State {$pstate} Clock
pstate-clock-voltage = P-State {$pstate} Voltage

pstate = Power State
pstates = Power States
gpu-pstates = GPU Power States
vram-pstates = VRAM Power States
pstates-manual-needed = To enable P-State configuration, the performance level must be set to Manual.
enable-pstate-config = P-State Configuration

menu = Menu
show-historical-charts = Show Graphs
show-process-monitor = Show Process Monitor
generate-debug-snapshot = Generate Debug Snapshot
dump-vbios = Dump VBIOS
reset-all-config = Reset All Configuration
stats-update-interval = Update Interval (ms)

historical-data-title = Historical Data
graphs-per-row = Graphs Per Row:
time-period-seconds = Time Period (Seconds):
reset-all-graphs-tooltip = Reset All Graphs To Default
add-graph = Add Graph
delete-graph = Delete Graph
edit-graphs = Edit
export-csv = Export as CSV
edit-graph-sensors = Edit Graph Sensors

error-heading = Error
daemon-info-heading = Daemon info

reconnecting-to-daemon = Service connection lost, reconnecting...
daemon-connection-lost = Connection Lost
embedded-daemon-limited-mode = Limited mode: monitoring is active; GPU controls require the LACT system service.
daemon-install-command-help = Install the LACT package with your distribution's package manager. Immutable systems may require layering the package and rebooting. Then start the system service with this command:
daemon-flatpak-install-help = Install the headless daemon bundled with this Flatpak as a system service. Flatpak will request administrator authorization; the LACT graphical interface will not be installed separately. Close and reopen Adrenalina afterward.
daemon-flatpak-install = Install daemon from Flatpak
daemon-flatpak-installing = Installing daemon…
daemon-flatpak-install-success = Daemon installed and started. Close and reopen Adrenalina to connect with full controls.
daemon-flatpak-install-failed = Could not install the daemon from Flatpak
daemon-flatpak-install-unavailable = Daemon installation is available only in the Adrenalina Flatpak build.
embedded-control-unavailable = GPU controls require the LACT system service. Install your distribution's package and run the command shown on the overclocking page.
daemon-setup-unavailable = Automatic service setup could not be opened. Use the command shown on the overclocking page.
configure-lact-service = Configure LACT service
copy-command = Copy command
service-explanation =
    Applying GPU settings requires the LACT system service.
    Without it, LACT runs in standalone mode, where only information and monitoring are available.
service-setup-title = Service Setup
app-menu-diagnostics = DIAGNOSTICS
app-menu-application = APPLICATION
setup-error = Setup error: {$error}
service-connection-status = Connection Status
service-status = Service Status
service-permission-denied =
    Permission denied, service is not configured to allow connections from your user.
    See <a href="https://github.com/ilya-zlobintsev/lact#configuration">GitHub</a> for more information
service-connected = connected
service-disconnected = not connected
service-version = Service Version
gui-version = GUI Version
service-version-mismatch = mismatched
service-logs = Service Logs

service-start = Start
service-stop = Stop
service-restart = Restart
service-autostart = Autostart on boot
service-autostart-disable = Also disable autostart

version-mismatch-description =
    Version mismatch between GUI and Daemon ({$gui_version}-{$gui_commit} vs {$daemon_version}-{$daemon_commit})!
    If you have updated LACT, you need to restart the service.

plot-show-detailed-info = Show detailed info

display-title = Display {$identifier}
display-manufacturer = Manufacturer
display-product-code = Product Code
display-model = Model
display-physical-size = Physical Size
display-connection = Connection
display-manufacture-date = Manufacture Date
display-adjustments-title = Software display adjustments
display-brightness = Brightness (%)
display-saturation = Saturation (%)
display-controls-checking = Checking display color control support…
display-controls-ready = Brightness and saturation are controlled by the compositor.
display-controls-unsupported = Mutter reports supports-color-transform=false for this output.
display-controls-unavailable = Display controls are unavailable: { $error }
display-controls-kwin-unavailable = Per-display adjustments use Mutter's API. On KDE, configure global saturation in the KWin module.
display-controls-compositor-unavailable = This desktop does not have a compatible saturation backend.
display-controls-game-warning = Fullscreen games may bypass compositor filters when using direct scanout; behavior depends on the compositor and game.
display-saturation-module = Software saturation
display-saturation-description = Applies a global adjustment through a KWin effect. 100% keeps original colors; some games may bypass compositor effects.
display-saturation-checking = Checking for the KWin saturation effect…
display-saturation-ready = KWin effect installed and active.
display-saturation-not-installed = Install the KWin integration to adjust saturation.
display-saturation-unavailable = KWin integration is unavailable: { $error }
display-saturation-install = Install integration
display-saturation-update = Update integration
display-saturation-remove = Remove integration
display-saturation-installing = Installing the saturation effect for your user…
display-saturation-removing = Removing the saturation effect…
display-saturation-removed = Integration removed and its Adrenalina settings deleted.
display-saturation-operation-failed = Could not change the saturation integration: { $error }
display-saturation-applied = Saturation applied globally by the KWin session.
display-saturation-gnome-description = Installs a GNOME Shell extension to adjust global saturation and per-Steam-game profiles. The extension stays active; games without a profile use the global value.
display-saturation-gnome-ready = GNOME extension is active. Global saturation and per-game profiles are working.
display-saturation-gnome-restart-needed = Extension installed and registered. Log out of GNOME and back in to activate it.
display-saturation-gnome-not-installed = The GNOME extension is not installed yet.
display-saturation-gnome-removed = Extension removed; saved profiles were preserved.
display-saturation-gnome-applied = Global saturation saved and synced with the GNOME extension.
display-saturation-apply = Apply
display-saturation-applying = Applying saturation and syncing profiles…
game-saturation-profile = Saturation for this game
game-saturation-profile-help = The profile applies when this Steam game's window receives focus. Other games use the global saturation setting.
game-saturation-profile-save = Save profile
game-saturation-profile-saving = Saving saturation profile…
game-saturation-profile-saved = Profile saved. It will apply when this game is focused once the extension is installed.
game-saturation-profile-failed = Could not save the saturation profile.
display-controls-applied = Display adjustment applied.
display-controls-error = Could not apply display adjustment: { $error }
display-controls-diagnose = Diagnose
display-controls-test = Test gray
display-controls-vivid = Vivid
display-controls-reset = Restore default
display-background-enable = Enable automatic restore
display-background-disable = Disable automatic restore
display-background-enabled = Automatic restore is enabled for login, resume, and monitor changes.
display-background-disabled = Automatic restore is disabled.
display-background-requesting = Requesting background access from the desktop portal…
display-background-error = Could not enable background restore: { $error }
displays-missing = No Displays Detected

settings-profile = Settings Profile
auto-switch-profiles = Switch automatically
add-profile = Add new profile
import-profile = Import profile from file

create-profile = Create Profile
name = Name
profile-copy-from = Copy settings from:
create = Create
cancel = Cancel
close = Close
save = Save
default-profile = Default
rename-profile = Rename Profile
rename-profile-from = Rename profile <b>{$old_name}</b> to:
delete-profile = Delete Profile
edit-rules = Edit Rules
edit-rule = Edit Rule
remove-rule = Remove Rule
profile-rules = Profile Rules
export-to-file = Export To File
move-up = Move Up
move-down = Move Down
profile-activation = Activation
profile-hooks = Hooks
profile-activation-desc = Activate profile '{$name}' when:
any-rules-matched = Any of the following rules are matched:
all-rules-matched = All of the following rules are matched:
activation-settings-status = Selected activation settings are currently <b>{ $matched ->
    [true] matched
    *[false] not matched
}</b>
activation-auto-switching-disabled = Automatic profile switching is currently disabled
profile-hook-command = Run a command when the profile '{$cmd}' is:
profile-hook-activated = Activated:
profile-hook-deactivated = Deactivated:
profile-hook-note = Note: these commands are executed as root by the LACT daemon, and do not have access to the desktop environment. As such, they cannot be used directly to launch graphical applications.

profile-rule-process-tab = A process is running
profile-rule-gamemode-tab = Gamemode is active
profile-rule-process-name = Process Name:
profile-rule-args-contain = Arguments Contain:
profile-rule-specific-process = With a specific process:

theme = Theme
theme-auto = Automatic
preferences = Preferences
ui = UI
daemon = Daemon
about = About

color-scheme = Color Scheme
color-scheme-auto = System
color-scheme-light = Light
color-scheme-dark = Dark

view-logs-diagnostics = Logs and Diagnostics
diagnostics-title = Logs and Diagnostics — Adrenalina
diagnostics-description = View recent Adrenalina logs or export a ZIP with app logs, lactd service records, and system information.
diagnostics-privacy = Logs may contain game names, file paths, hardware details, or other local system information. Review the ZIP before sharing it.
diagnostics-refresh = Refresh
diagnostics-export = Export diagnostic ZIP
diagnostics-save-title = Save diagnostic package
diagnostics-invalid-path = Could not access the selected path.
diagnostics-saved = Package saved to
diagnostics-export-failed = Export failed:
diagnostics-dialog-failed = Could not open the file chooser:
diagnostics-empty-log = No Adrenalina logs yet. The log will fill as you use the app.
diagnostics-test-auto = Automatic
diagnostics-test-wayland = Native Wayland
diagnostics-test-sdl = SDL / X11
diagnostics-test-backend-help = Backend used for the test window.
diagnostics-test-button = Test Gamescope · 10 s
diagnostics-copy = Copy diagnostics
diagnostics-test-prompt = Opening the Gamescope preview at { $width }×{ $height } for 10 seconds. Move the pointer to the screen edges during the test, then report whether it stayed inside. This test does not go through Steam Pressure Vessel.
diagnostics-test-interrupted = The test process was interrupted.
diagnostics-test-failed = Gamescope test failed: { $error }
diagnostics-copy-failed = Could not build the diagnostic report.
diagnostics-copied = Diagnostics copied to the clipboard.
diagnostics-test-missing = The bundled Gamescope was not found in /app/gamescope.
diagnostics-test-no-wayland = The app cannot access the Wayland socket.
diagnostics-test-exited = Gamescope exited with code { $status }. Check the launch log for details.
diagnostics-test-timeout = The test exceeded 15 seconds and was stopped.
diagnostics-test-success = Test ended normally. Backend { $backend}; requested output { $width }×{ $height }; window remained open for about { $seconds } s. Check that it covered the screen and the pointer stayed inside when moved to the edges.
diagnostics-test-surface = Inner window area: { $actual_width }×{ $actual_height}; requested output: { $width }×{ $height}; sizes match: { $matches}. GTK-reported fullscreen state: { $fullscreen}. GTK does not expose global window position on Wayland, so visually check screen coverage. Pointer capture is checked in the interactive prompt below.
diagnostics-test-surface-unknown = The test window did not report its inner size. Visually check screen coverage; pointer capture is checked in the interactive prompt below.
diagnostics-test-fullscreen-unknown = not reported
diagnostics-test-cursor-question = Did the pointer stay inside the window when you tried to move it out?
diagnostics-test-cursor-captured = Yes, it stayed inside
diagnostics-test-cursor-escaped = No, it escaped
diagnostics-test-cursor-result-captured = Manual test: the pointer stayed captured by Gamescope.
diagnostics-test-cursor-result-escaped = Manual test: the pointer escaped from Gamescope.
diagnostics-yes = yes
diagnostics-no = no
diagnostics-log-read-failed = Could not read the Adrenalina log.
gamescope-probe-title = Gamescope test
gamescope-probe-heading = Fullscreen and mouse test
gamescope-probe-instructions = Move the pointer to the screen edges.
    It should remain inside Gamescope.
    This window closes automatically in 10 seconds.
gamescope-probe-pointer = Pointer: { $x }, { $y }
game-gamescope-heading = GAMESCOPE
game-gamescope-settings-button = Gamescope settings
game-gamescope-settings-title = Gamescope settings
game-gamescope-settings-description = Configure fullscreen, output resolution, monitor, and mouse and keyboard capture for this game. Click Apply changes on the game page to save.
game-gamescope-enabled = Use Gamescope for this game
game-gamescope-enabled-help = Enable to apply fullscreen and mouse capture options. It also works at native resolution without upscaling.
game-gamescope-window-fullscreen = Fullscreen
game-gamescope-window-borderless = Borderless
game-gamescope-windowed = Windowed
game-gamescope-window-mode = Window mode
game-gamescope-window-mode-help = Sets how the Gamescope window appears on the desktop.
game-gamescope-backend-auto = Automatic (compatible)
game-gamescope-backend-wayland = Native Wayland
game-gamescope-backend-sdl = SDL / X11
game-gamescope-backend = Window backend
game-gamescope-backend-help = Wayland uses physical pixels. SDL/X11 may use XWayland's logical resolution.
game-gamescope-grab-cursor = Lock mouse to the game
game-gamescope-grab-cursor-help = Keeps the pointer inside the game even when the cursor is visible in menus.
game-gamescope-monitor-auto = Automatic · window monitor
game-gamescope-monitor-detected = detected monitor
game-gamescope-monitor-number = Monitor { $number }
game-gamescope-monitor-item = { $name } · { $width } × { $height }
game-gamescope-monitor = Output monitor
game-gamescope-monitor-help = Choose where Gamescope opens. The default follows this window's monitor.
game-gamescope-force-window-fullscreen = Force inner windows to fullscreen
game-gamescope-force-window-fullscreen-help = Resizes game windows to the Gamescope output; some games may not work with this option.
game-gamescope-scaler-auto = Automatic
game-gamescope-scaler-fit = Fit
game-gamescope-scaler-fill = Fill
game-gamescope-scaler-stretch = Stretch
game-gamescope-scaler-integer = Integer scaling
game-gamescope-scaler = Scaler
game-gamescope-scaler-help = Fits the game image to the output when aspect ratios or resolutions differ.
game-gamescope-output-auto = Update output when launching
game-gamescope-output-auto-help = Detects the current resolution at startup. X11 uses XWayland geometry; Wayland uses physical pixels detected by the system.
game-gamescope-grab-keyboard = Grab keyboard
game-gamescope-grab-keyboard-help = Enables --grab. Super+G grabs the keyboard and Super+F toggles Gamescope fullscreen.
game-gamescope-refresh-auto = Automatic
game-gamescope-refresh = Refresh rate
game-gamescope-refresh-help = Optional. Choose a rate supported by the selected display.
game-gamescope-adaptive-sync = Adaptive sync (VRR)
game-gamescope-adaptive-sync-help = Requests VRR when supported by the display and compositor.
game-gamescope-full-steam-heading = Full Steam session in Gamescope
game-gamescope-full-steam-action = Start full session
game-gamescope-full-steam-help = Waits for you to close the Steam Flatpak, then starts this game in a private session with the Gamescope options above. Launch is canceled if Steam remains open after 45 seconds. The per-game wrapper skips a nested Gamescope. Close the game and Steam to end the session.
game-gamescope-full-steam-launch = Start this game
game-gamescope-full-steam-idle = Full-session launch is available for games installed through Steam Flatpak.
game-gamescope-full-steam-preparing = Preparing Gamescope and waiting for Steam to close…
game-gamescope-full-steam-started = The session started or is waiting for Steam to close. Check the Gamescope log if the game does not open.
game-gamescope-full-steam-exited = Session ended with code { $code }. See the Gamescope log.
game-gamescope-full-steam-failed = Could not start the Gamescope session: { $error }
game-gamescope-full-steam-interrupted = The session ended without reporting a result.
game-gamescope-update-output = Update to current display
game-gamescope-output-updated = Output updated to { $width } × { $height }
game-gamescope-render-resolution = Render resolution
game-gamescope-output-info = Gamescope output: { $name } · { $width } × { $height } · scale { $scale }×
game-gamescope-output-saved = Saved resolution:
game-gamescope-output-current = Current display:

# Crash page
crash-page-title = Application Crashed
exit = Exit

daemon-flatpak-install-unsupported = Automatic installation is unavailable on this system. Monitoring remains available.

nav-home = Home
nav-gaming = Gaming
nav-performance = Performance
nav-system = System
apply-changes = Apply changes
game-library = Game Library
download-missing-covers = Download missing covers
download-missing-covers-description = Fetches missing Steam artwork. This is the library's only network feature.
automatic-fps-measurement = Measure FPS automatically
automatic-fps-measurement-description = When compatible games are found, configures MangoHud to record FPS and frametime. Turning this off stops new changes.
retry-game-scan = Try again
fps-measurement = FPS measurement
fps-measurement-description = Records data with MangoHud for this game. Applying the changes stops collection when disabled.
fps-measurement-restore = Revert FPS measurement
fps-measurement-restore-help = Restores MangoHud options saved before Adrenalina configured automatic measurement, for all games.
fps-measurement-restore-none = There are no automatic measurement settings to revert.
fps-measurement-restore-all-done = Measurement settings reverted for { $count } game(s).
fps-measurement-restoring = Restoring previous MangoHud options…
fps-measurement-restored = FPS measurement was reverted to the previous preferences.
fps-measurement-restore-failed = Could not revert measurement: { $error }
fps-measurement-restore-error = Could not revert FPS measurement.
fps-measurement-overlay-help = Shows the overlay. Turn off measurement above to stop FPS recording too.
fps-measurement-launch-failed = Could not start { $game }: { $cause }. Check that this Steam installation is available and try again.
fps-measurement-invalid-appid = Could not start the game: it has no valid Steam AppID.
fps-measurement-invalid-launcher = Could not start { $game }: invalid launcher ID. Open the game from its store.
fps-measurement-heroic-failed = Could not start { $game }: { $error }. Check that Heroic is installed and try launching from the store.
library-searching = Scanning for games…
library-search-placeholder = Search games by name
library-all-stores = All stores
library-store-steam = Steam
library-store-epic = Epic
library-store-gog = GOG
library-store-amazon = Amazon
library-store-heroic = Heroic
library-sort-recent = Recently played
library-sort-name = Name
library-sort-playtime = Most playtime
library-sort-fps = Highest average FPS
library-only-measured = Only games with FPS data
library-empty-filter = No games match these filters.
library-no-installed-games = No installed games were found in Steam or Heroic.
library-scan-failed = Game scan failed: { $error }
library-scan-failed-generic = Game scan failed. Try again.
library-read-failed = Could not read the game library.
library-count = Library ({ $visible }) · { $missing } without artwork{ $new_games }
home-your-games = YOUR GAMES
home-click-to-play = Click to play
home-launch-game-tooltip = Play { $game } · { $store }
library-add-favorite = Add to favorites
library-remove-favorite = Remove from favorites
library-new-games-auto = · { $count } new; automatic FPS measurement
library-new-games = · { $count } new
not-available = N/A
game-last-session = Last session
game-average-fps = Average FPS
game-measured-time = Measured time
game-sessions = Sessions
game-launch-preferences = LAUNCH PREFERENCES
game-graphics = GRAPHICS
game-display-resolution = DISPLAY AND RESOLUTION
game-chill = Chill
game-chill-help = Limits the frame rate to a fixed value.
game-sharpening = Sharpening
game-sharpening-help = Enhances details with vkBasalt.
game-vsync = Wait for vertical refresh
game-vsync-help = Synchronizes frames with the display.
game-vkbasalt-effects = vkBasalt effects
game-optiscaler = OptiScaler

nav-capture = Capture


# Capture and GPU Screen Recorder
capture-page-title = Capture
capture-photo = Photo
capture-in-progress = Capture in progress
capture-remember-source = Remember the selected screen or window
capture-hud-recording = ● Recording · { $time }
capture-hud-paused = Ⅱ Paused · { $time }
capture-page-intro = Take screenshots and record gameplay with GPU Screen Recorder.
capture-open = Open capture
capture-stop-save = Stop and save
capture-cancel = Cancel capture
capture-photo-title = SCREENSHOT
capture-photo-help = Open capture to choose a source. For Region, drag the crop in the preview.
capture-delay = Delay after selecting the source
capture-delay-none = No delay
capture-delay-3 = 3 seconds
capture-delay-5 = 5 seconds
capture-delay-10 = 10 seconds
capture-recording-title = RECORDING
capture-recording-help = Choose an area and video format. Resolution keeps the recorded area aspect ratio.
capture-area = Recording area
capture-region = Region
capture-screen = Full screen
capture-window = Window
capture-settings-title = SETTINGS
capture-settings-help = The same settings used by the Capture panel.
capture-files-title = FILES
capture-files-help = Screenshots and videos are saved in Pictures/Adrenalina and Videos/Adrenalina.
capture-open-last = Open last file
capture-open-error = Could not open the file. { $error }
capture-codec = Codec
capture-resolution = Maximum resolution
capture-fps = Frames per second
capture-fps-30 = 30 FPS
capture-fps-60 = 60 FPS
capture-quality = Quality
capture-quality-medium = Medium
capture-quality-high = High
capture-quality-very-high = Very high
capture-quality-ultra = Ultra
capture-system-audio = Record system audio
capture-show-cursor = Show cursor in screenshots and videos
capture-settings = Capture settings
capture-select-region = Select region
capture-video-region = Region · Video
capture-photo-region = Region · Screenshot
capture-cancel-esc = Cancel (Esc)
capture-start-recording-enter = Start recording (Enter)
capture-save-region-enter = Save region (Enter)
capture-select-area = Select an area
capture-save-region-error = Could not save the selected region.
capture-region-starting = Starting region recording. If prompted, choose the same monitor.
capture-quick-title = Quick capture
capture-close-panel = Close capture panel
capture-video = Video
capture-region-preview-help = Select a region in the monitor preview
capture-start-recording = Start recording
capture-take-photo = Take screenshot
capture-shortcuts-title = SHORTCUTS
capture-shortcuts-help = Shortcuts work while Adrenalina is open, even when the capture panel is closed.
capture-shortcuts-disabled = Capture shortcuts are disabled.
capture-shortcuts-configure = Configure shortcuts
capture-shortcuts-disable = Disable
capture-shortcuts-change = Change shortcuts
capture-shortcut-open-panel = Open capture panel
capture-shortcut-toggle-recording = Start or stop recording
capture-shortcut-toggle-pause = Pause or resume recording
capture-error-dbus-session = D-Bus session is unavailable
capture-error-unexpected-portal-request = The portal returned an unexpected request
capture-error-invalid-portal-response = Invalid response from the portal
capture-error-portal-timeout = The portal did not respond in time
capture-error-shortcut-unconfirmed = The portal did not confirm the shortcut
capture-error-session-missing = The portal did not create a session
capture-no-shortcut = No shortcut
capture-shortcut-config-error = The desktop did not open shortcut settings. Disable and configure again.
capture-shortcut-waiting = Waiting for shortcut settings in the desktop…
capture-shortcut-failed = Shortcuts were not enabled. Check the desktop dialog or try again.
capture-remux-error = MP4 conversion failed; the complete MKV was kept at { $path }. { $error }
capture-video-interrupted = Recording was interrupted. Partial MKV retained at { $path }. { $reason }
capture-recorder-error = GPU Screen Recorder could not complete the capture. { $reason }
capture-remux-cli-error = MP4 remux failed: { $details }
capture-finalizing = Finishing capture…
capture-photo-select-source = Select the screenshot source in the sharing window.
capture-photo-select-source-delayed = Select a source. The delay starts after capture opens.
capture-video-select-monitor-region = Choose the monitor to mark the recording region.
capture-video-confirm-source = Confirm the recording source. Press Alt+1 or Stop and save to finish.
capture-recording-done = Recording complete
capture-done = Capture complete
capture-saved-notification = The file was saved in the Adrenalina folder.
capture-failed = Capture failed
capture-cancelled = Capture cancelled.
capture-file-saved = File saved at { $path }
capture-region-keyboard-help = Arrows move · Shift + arrows resize
capture-show-folder = Show folder
capture-copy = Copy media
capture-copying-media = Preparing capture to paste…
capture-media-copied = Capture copied. Paste the image or file into a conversation.
capture-copy-error = Could not prepare capture to paste: { $error }
capture-delete = Delete file
capture-path-copied = Path copied.
capture-delete-error = Could not delete file: { $error }
capture-deleted = File deleted.
capture-saved-toast = Capture saved
capture-recent-title = Recent captures
capture-recent-help = Select a file to open, show its folder, or delete it.
capture-microphone = Record microphone
capture-photo-format = Photo format
capture-format-png = PNG (lossless)
capture-format-jpeg = JPEG (smaller file)
capture-format-webp = WebP (smaller file)
