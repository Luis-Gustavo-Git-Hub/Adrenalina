# GPU Screen Recorder in Adrenalina

Source: https://repo.dec05eba.com/gpu-screen-recorder
Revision: f97d1e392816503282d20a0804c3ce3fd2943767 (6.1.7).

This directory is GPL-3.0-only, as described in LICENSE. Adrenalina runs the
recorder as a separate executable. The Rust UI remains under its MIT license.

Integration changes restrict the portal picker to the requested source and
apply a bounded screenshot delay after the capture session opens. Screenshot
completion also handles source loss and cancellation before writing output.
For recording, an optional bounded portal crop sets the encoder dimensions
and samples only the chosen region. A change in the source size or rotation
ends the capture, so the crop remains tied to the original preview geometry.
When invoked by Adrenalina, portal closure or loss of the PipeWire source
ends recording instead of reconnecting to that source. The Flatpak
build disables system services, NVIDIA modprobe rules, and elevated KMS access.
