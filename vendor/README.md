# Changed dependencies

`gpui_platform_windows` is version 0.3.0 from crates.io (Apache-2.0, by the GPUI authors) with one
change: the thread that asks windows for a frame on every vsync now sleeps while nothing moves.
The new part is `src/calm.rs`; the places that use it say `crate::calm::`.
