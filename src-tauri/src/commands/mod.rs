//! Tauri command handlers split out of `lib.rs` by domain.
//!
//! These are thin delegating wrappers: they validate the IPC shape, then call the owning domain
//! module. Anything that needs the process-wide statics in `lib.rs` (size-estimate cancellation,
//! pending right-click analyze) deliberately stayed there.

/// Keep file access and lock contention off the UI thread and async workers.
/// The closure owns the entire transaction including any guarded writeback.
pub(crate) async fn settings_io<T: Send + 'static>(
    action: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(action)
        .await
        .map_err(|_| "settings:unavailable".to_string())?
}

pub mod ai_cmd;
pub mod backup_cmd;
pub mod history_cmd;
pub mod ignore_cmd;
pub mod manage_cmd;
pub mod update;

pub use ai_cmd::*;
pub use backup_cmd::*;
pub use history_cmd::*;
pub use ignore_cmd::*;
pub use manage_cmd::*;
pub use update::*;
