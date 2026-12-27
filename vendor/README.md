# Changed dependencies

Both are from crates.io (Apache-2.0, by the GPUI authors). Everything else in them is as it was.

`gpui_platform_windows` 0.3.0: the thread that asks windows for a frame on every vsync now sleeps
while nothing moves. The new part is `src/calm.rs`; the places that use it say `crate::calm::`.
A hidden or minimized window no longer keeps that thread awake, see `schedule_frame` in `src/window.rs`.

`gpui_renderer_d3d11` 0.3.0: a window can leave parts of itself unpainted, and what lies below
shows through. That is where the waves are, which another thread draws at its own pace. The picture
of the window is put above other layers, it starts out transparent, and the sharp text (ClearType)
writes how much it covers. The changes are in `src/directx_renderer.rs` and `src/shaders.hlsl`.
