pub mod commands;
pub mod filesystem;
pub mod git;
pub mod http;
pub mod json;
pub mod lsp;
pub mod menu;
pub mod secrets;
pub mod spawn;
pub mod state;
pub mod agent;
pub mod store;
pub mod sync;
pub mod terminal;
pub mod updater;
pub mod vault;

use agent::workspace::Workspace;
use commands::agent::AgentState;
use commands::browser::BrowserState;
use commands::figy_files::FigyState;
use commands::fs::FsState;
use commands::json::JsonState;
use commands::fs_watch::WatchState;
use http::ApiState;
use lsp::registry::LspState;
use state::app_state::AppState;
use commands::sync::SyncState;
use store::StoreState;
use vault::VaultState;
use tauri::{AppHandle, Manager, RunEvent};
use updater::UpdaterState;

/// Ends every shell before the process goes away.
///
/// Nothing else does. On POSIX that was survivable by accident: the process
/// exits, the kernel closes the pty, the shell takes SIGHUP and follows. Windows
/// has no hangup and no parent-child lifetime link, so a shell left running when
/// Figylo quit simply kept running — an orphaned `powershell.exe` per tab,
/// still attached to a pseudoconsole with no owner.
///
/// `PtyInstance::shutdown` is what does the work; this only makes sure it is
/// reached. It must not block: see the note on `PtyInstance::drop`.
fn shutdown_terminals(app: &AppHandle) {
    let state = app.state::<AppState>();
    let Ok(mut manager) = state.terminal_manager.lock() else {
        return;
    };
    if let Some(manager) = manager.as_mut() {
        manager.shutdown_all();
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    /*
      Our own lines at `info`, everything else at `warn`.

      `env_logger::init()` alone shows `error` and nothing more, so a
      `log::warn!` written to explain why a feature quietly fell back
      — the tool picker's, for one — went nowhere at all and the
      feature stayed unexplained. `RUST_LOG` still overrides this.
    */
    env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("warn,my_terminal_lib=info"),
    )
    .init();

    tauri::Builder::default()
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(AppState::new())
        .manage(BrowserState::default())
        .manage(FsState::default())
        .manage(FigyState::default())
        .manage(Workspace::default())
        .manage(AgentState::default())
        .manage(WatchState::default())
        .manage(LspState::default())
        .manage(JsonState::default())
        .manage(ApiState::default())
        .manage(commands::vault::ScanState::default())
        .manage(StoreState::default())
        .manage(VaultState::default())
        .manage(SyncState::default())
        .manage(UpdaterState::default())
        .setup(|app| {
            let menu = menu::build_app_menu(app.handle())?;
            app.set_menu(menu)?;
            commands::browser::start_url_watcher(app.handle().clone());
            // A project connected in an earlier session starts syncing again
            // without the window having to be opened.
            commands::sync::start_ticking(app.handle().clone());
            Ok(())
        })
        .on_menu_event(|app, event| {
            menu::handle_menu_event(app, event);
        })
        /*
          A window going away takes everything that was keyed to it.

          Each of these is a per-window map on the Rust side, and a window can
          close without the frontend getting to tidy up — the user hits the
          close button and the webview is gone. Left alone, a closed window's
          shells keep running, its editor's workspace roots stay writable, and
          its recursive file watcher keeps a watch descriptor per directory of
          a tree nobody is looking at.

          `Destroyed` rather than `CloseRequested`: the second can still be
          vetoed, and ending somebody's shells for a close that then doesn't
          happen is the one mistake here that costs work.
        */
        .on_window_event(|window, event| {
            if !matches!(event, tauri::WindowEvent::Destroyed) {
                return;
            }
            let app = window.app_handle();
            let label = window.label();
            commands::terminal::close_sessions_of_window(app, label);
            commands::fs::forget_window(&app.state::<FsState>(), label);
            commands::figy_files::forget_window(&app.state::<FigyState>(), label);
            app.state::<Workspace>().forget(label);
            commands::agent::forget_window(&app.state::<AgentState>(), label);
            commands::fs_watch::forget_window(&app.state::<WatchState>(), label);
            commands::lsp::forget_window(app, label);
        })
        .invoke_handler(tauri::generate_handler![
            commands::terminal::create_terminal_session,
            commands::terminal::write_terminal_session,
            commands::terminal::resize_terminal_session,
            commands::terminal::close_terminal_session,
            commands::terminal::get_default_shell,
            commands::terminal::get_default_working_directory,
            commands::window::new_window,
            commands::claude::claude_probe,
            commands::claude::claude_transcript_head,
            commands::claude::claude_past_conversations,
            commands::claude::claude_search_conversations,
            commands::claude::claude_current_account,
            commands::claude::claude_session_exists,
            commands::figy_files::figy_open_project,
            commands::figy_files::figy_find_files,
            commands::figy_files::figy_count_dir,
            commands::figy_files::figy_read_image,
            commands::json::json_open,
            commands::json::json_rows,
            commands::json::json_search,
            commands::json::json_graph,
            commands::json::json_text,
            commands::json::json_close,
            commands::figy_files::figy_set_extra_dirs,
            commands::agent::agent_tools,
            commands::agent::agent_call_tool,
            commands::agent::agent_configure,
            commands::agent::agent_status,
            commands::agent::agent_send,
            commands::agent::agent_approve,
            commands::agent::agent_grants,
            commands::agent::agent_permissions,
            commands::agent::agent_permission_add,
            commands::agent::agent_permission_remove,
            commands::agent::agent_revoke,
            commands::agent::agent_lsp_reply,
            commands::agent::agent_answer,
            commands::agent::agent_cancel,
            commands::agent::agent_clear,
            commands::agent::agent_usage,
            commands::agent::agent_rules,
            commands::agent::agent_background,
            commands::agent::agent_background_kill,
            commands::agent::agent_background_output,
            commands::agent::agent_context,
            commands::agent::agent_compact_preview,
            commands::agent::agent_compact,
            commands::agent::agent_test_router,
            commands::agent::agent_test_cache,
            commands::agent::atlas_settings,
            commands::agent::atlas_save,
            commands::agent::atlas_test_milvus,
            commands::agent::atlas_create_collection,
            commands::agent::atlas_offered,
            commands::agent::agent_background_running,
            commands::agent::atlas_test_embedder,
            commands::agent::atlas_estimate,
            commands::agent::atlas_index,
            commands::agent::atlas_embed,
            commands::agent::atlas_cancel_embedding,
            commands::agent::atlas_spend,
            commands::agent::atlas_status,
            commands::agent::atlas_forget,
            commands::agent::agent_conversations,
            commands::agent::agent_resume,
            commands::agent::agent_rename_conversation,
            commands::agent::agent_forget_conversation,
            commands::autocomplete::list_path_completions,
            commands::autocomplete::get_home_dir,
            commands::autocomplete::read_project_file,
            commands::autocomplete::read_shell_history,
            commands::shell_exec::execute_shell_command,
            commands::specs::list_installed_specs,
            commands::specs::read_spec_file,
            commands::specs::save_spec_file,
            commands::specs::save_spec_icon,
            commands::specs::remove_spec,
            commands::specs::get_spec_icon_path,
            commands::background::save_background,
            commands::background::read_background,
            commands::background::remove_background,
            commands::background::prune_backgrounds,
            commands::background::read_library,
            commands::background::write_library,
            commands::settings::read_settings,
            commands::settings::write_settings,
            commands::system::get_system_stats,
            commands::browser::browser_open_tab,
            commands::browser::browser_close_tab,
            commands::browser::browser_close_all,
            commands::browser::browser_set_bounds,
            commands::browser::browser_set_visible,
            commands::browser::browser_navigate,
            commands::browser::browser_go_back,
            commands::browser::browser_go_forward,
            commands::browser::browser_reload,
            commands::browser::browser_stop,
            commands::browser::browser_focus,
            commands::browser::browser_set_zoom,
            commands::browser::browser_set_theme,
            commands::fs::fs_set_roots,
            commands::fs::fs_list_dir,
            commands::fs::fs_stat,
            commands::fs::fs_read_text,
            commands::fs::fs_read_image,
            commands::fs::fs_read_pdf,
            commands::fs::fs_write_text,
            commands::fs::fs_create,
            commands::fs::fs_rename,
            commands::fs::fs_delete,
            commands::fs::fs_reveal,
            commands::fs::fs_list_files,
            commands::fs::fs_search,
            commands::fs::fs_cancel_search,
            commands::fs_watch::fs_watch_root,
            commands::fs_watch::fs_unwatch,
            commands::git::git_status,
            commands::git::git_ignored,
            commands::git::git_file_hunks,
            commands::git::git_blame,
            commands::git::git_file_diff,
            commands::git::git_stage,
            commands::git::git_unstage,
            commands::git::git_discard,
            commands::git::git_commit,
            commands::git::git_log,
            commands::git::git_commit_detail,
            commands::git::git_commit_diff,
            commands::git::git_fetch,
            commands::git::git_pull,
            commands::git::git_push,
            commands::git::git_remote_url,
            commands::git::git_conflict_marks,
            commands::git::git_resolve_with,
            commands::git::git_mark_resolved,
            commands::git::git_merge_abort,
            commands::git::git_branches,
            commands::git::git_switch,
            commands::git::git_stash_list,
            commands::git::git_stash_push,
            commands::git::git_stash_restore,
            commands::git::git_stash_files,
            commands::git::git_stash_drop,
            commands::lsp::lsp_detect,
            commands::lsp::lsp_start,
            commands::lsp::lsp_send,
            commands::lsp::lsp_stop,
            commands::lsp::lsp_status,
            commands::vault::vault_bootstrap,
            commands::vault::vault_path,
            commands::vault::vault_collection_create,
            commands::vault::vault_collection_update,
            commands::vault::vault_collection_delete,
            commands::vault::vault_collection_restore,
            commands::vault::vault_collection_reorder,
            commands::vault::vault_collection_select,
            commands::vault::vault_add,
            commands::vault::vault_add_uri,
            commands::vault::vault_update,
            commands::vault::vault_move,
            commands::vault::vault_reorder,
            commands::vault::vault_delete,
            commands::vault::vault_restore,
            commands::vault::vault_codes,
            commands::vault::vault_used,
            commands::vault::vault_advance,
            commands::vault::vault_resync,
            commands::vault::vault_reveal,
            commands::vault::vault_import_preview,
            commands::vault::vault_import_apply,
            commands::vault::vault_export_backup,
            commands::vault::vault_restore_backup,
            commands::vault::vault_export_plain,
            commands::vault::vault_qr,
            commands::vault::vault_backed_up_at,
            commands::vault::vault_events,
            commands::vault::vault_event_days,
            commands::vault::vault_drift,
            commands::vault::vault_scan_file,
            commands::vault::vault_scan_forget,
            commands::vault::vault_add_scanned,
            commands::api::api_send,
            commands::api::api_cancel,
            commands::api::api_bootstrap,
            commands::api::api_workspaces,
            commands::api::api_workspace_create,
            commands::api::api_workspace_rename,
            commands::api::api_workspace_open,
            commands::api::api_workspace_delete,
            commands::api::api_collection_create,
            commands::api::api_collection_rename,
            commands::api::api_collection_delete,
            commands::api::api_item_create,
            commands::api::api_item_rename,
            commands::api::api_item_move,
            commands::api::api_item_delete,
            commands::api::api_item_duplicate,
            commands::api::api_request_load,
            commands::api::api_request_save,
            commands::api::api_session_save,
            commands::api::api_history_add,
            commands::api::api_history_list,
            commands::api::api_history_body,
            commands::api::api_history_clear,
            commands::api::api_import_collection,
            commands::api::api_export_collection,
            commands::api::api_import_environment,
            commands::api::api_environments,
            commands::api::api_environment_delete,
            commands::api::api_environment_save,
            commands::api::api_item_auth_save,
            commands::api::api_item_events_save,
            commands::api::api_item_scope_save,
            commands::api::api_collection_scope_save,
            commands::api::api_collection_overview_save,
            commands::api::api_examples,
            commands::api::api_example_save,
            commands::api::api_example_rename,
            commands::api::api_example_delete,
            commands::api::api_read_file,
            commands::api::api_list_json_files,
            commands::api::api_write_file,
            commands::sync::api_sync_status,
            commands::sync::api_sync_has_key,
            commands::sync::api_sync_test_direct,
            commands::sync::api_sync_migrate,
            commands::sync::api_sync_connect_direct,
            commands::sync::api_sync_disconnect,
            commands::sync::api_sync_settings,
            commands::sync::api_sync_now,
            commands::sync::api_sync_stop,
            commands::sync::api_sync_setup_sql,
            commands::sync::api_sync_restore,
            updater::check_for_updates,
            updater::get_current_version,
            updater::running_foreground_commands,
            updater::restart_app,
        ])
        .build(tauri::generate_context!())
        .expect("error while running tauri application")
        .run(|app, event| {
            // `Exit` rather than `ExitRequested`: by here every window is gone
            // and nothing can veto the quit, so it is the last point at which
            // the shells are still ours to close.
            if matches!(event, RunEvent::Exit) {
                shutdown_terminals(app);
                // Language servers for the same reason, and with more at stake:
                // a `rust-analyzer` left behind holds a gigabyte for a window
                // that no longer exists.
                commands::lsp::shutdown_servers(app);
            }
        });
}
