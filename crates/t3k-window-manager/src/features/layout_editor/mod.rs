// ─────────────────────────────────────────────────────────────────────────────
// features/layout_editor/mod.rs — 1:1 全屏原生 WYSIWYG 布局编辑器
// ─────────────────────────────────────────────────────────────────────────────

mod state;
pub use state::*;

#[cfg(feature = "windows-pal")]
mod win_render;
#[cfg(feature = "windows-pal")]
mod interaction;
#[cfg(feature = "windows-pal")]
mod win_host;
#[cfg(feature = "windows-pal")]
pub use win_host::*;

#[cfg(test)]
mod tests;
