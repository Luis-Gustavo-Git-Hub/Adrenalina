# Project instructions

## Architecture and scope

- This repository is LACT with the EmberGPU desktop identity. Keep the MIT license and existing branding.
- Do not change the daemon or client protocol unless the task explicitly requires it.
- Keep GTK4 UI work in `lact-gui`; hardware control and daemon behavior belong to their existing layers.
- Preserve compatibility with existing user configuration. Add serde defaults when introducing persisted fields.

## GTK and background work

- Do not block the GTK main thread with filesystem access, image decoding, network requests, or long-running work. Use a worker thread and send results back to the UI context.
- Cache decoded/reusable UI resources where practical. Scale images to their displayed size before handing them to widgets.
- Handle missing, unreadable, malformed, and stale data without crashing; log useful context and continue.

## Flatpak and user data

- Keep sandbox permissions minimal. Prefer explicit read-only filesystem grants; document each new permission in the README.
- Network access must be optional, user visible, and disabled by default unless the task states otherwise. Explain the corresponding Flatpak permission.
- Store generated cache data under the application's private cache directory; do not grant broad write access to user files.

## Tests and fixtures

- Add focused unit tests for parsing, selection, and failure cases. Use `tests/fixtures/` for representative on-disk layouts rather than depending on a live user's library.
- Run the relevant Cargo build, Clippy, and tests after Rust changes. For Flatpak changes, build with the repository manifest and report environmental limitations clearly.
- Do not change tests to hide a failure unrelated to the requested behavior; identify the failing environment or subsystem.
- Always compile the final source state after making code changes, before reporting completion. A successful build from before the last edit does not count. For a Flatpak delivery, compile with the repository manifest and package/install that same final build; verify the installed app/ref before claiming installation succeeded.

## Documentation and changes

- Update the README when a feature changes user-visible behavior, data sources, permissions, or setup steps.
- Keep commits focused. Do not include unrelated pre-existing workspace changes in a commit.

## UI requests and delivery

- Treat a user screenshot as the acceptance target: identify the exact visible controls and region before editing, then remove or move the requested UI itself rather than making an adjacent cosmetic change.
- When moving a control into Preferences, remove the old copy and make the action available from Preferences. Ensure the action's scope matches its label (for example, a global restore must clearly restore all affected games), and report partial failures instead of claiming full success.
- After UI changes, inspect the final diff and build the app before saying the request is complete. If the user has asked for installation or a distributable, install/package the build made from the final source state and verify the installed app/package; do not provide an older artifact.
- Preserve unrelated existing workspace changes. Do not overwrite or clean user files to make a build succeed without checking what will be removed.

## Visual identity and layout

- Match the existing Adrenalina dark theme: near-black chrome (`#141416`), charcoal surfaces (`#1b1c1f` / `#242426`), warm red accent (`#ed1c24`), light primary text, and muted gray secondary text. Main content pages may use the existing subtle dark-to-burgundy gradient; keep panels legible against it.
- Reuse the established GTK/CSS patterns and semantic classes (`ember-section-title`, `ember-muted`, `ember-gaming-panel`, `ember-game-setting-row`, and the relevant page-specific classes) before adding new colors, shadows, radii, or one-off widget styling. Put new reusable styling in `lact-gui/src/ember.css` rather than scattering visual values through Rust.
- Keep module and settings rows compact, consistently aligned, and sized to their content. Align icons, title/help text, and controls on a shared row; keep selectors and buttons at a consistent height. Avoid oversized empty panels, excessive vertical lists, and controls that drift away from their labels. Use available horizontal space and let layouts adapt cleanly at narrower window sizes.
- Use the app's own distinct, crisp icon assets for prominent module/effect identities; do not substitute unrelated desktop/system icons. Keep icons at sufficient source resolution and align them optically with adjacent text.
- Preserve clear hierarchy: short section headings, readable control names, muted explanatory text, restrained borders, and red for active/primary/destructive states. Avoid using red as a large text or background block when a small accent communicates the state.
- For visual work, compare the finished screen with the supplied screenshot and nearby modules, including alignment, spacing, clipping, and empty space. Do not call a UI request complete based only on the code compiling.
