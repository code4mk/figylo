/// The agent's IPC surface. The agent itself is in `src/agent/`.
pub mod agent;
pub mod api;
pub mod autocomplete;
/// The welcome screen's wallpaper, stored so a launch doesn't wait on a download.
pub mod background;
pub mod browser;
/// Linux needs its own container to position child webviews; see the module docs.
#[cfg(target_os = "linux")]
pub mod browser_layout;
pub mod claude;
/// Figy Code's own file index, kept apart from the editor's roots on purpose.
pub mod figy_files;
pub mod fs;
pub mod fs_watch;
pub mod git;
pub mod json;
pub mod lsp;
pub mod shell_exec;
pub mod specs;
pub mod sync;
pub mod system;
pub mod terminal;
/// Figy Auth's vault, which is a database of its own — see `src/vault/`.
pub mod vault;
pub mod window;
