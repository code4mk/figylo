use tauri::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tauri::{AppHandle, Emitter, Manager, Wry};
use tauri_plugin_shell::ShellExt;

pub const MENU_CHECK_UPDATES: &str = "app_check_updates";
pub const MENU_HELP_DOCS: &str = "help_docs";
pub const MENU_HELP_RELEASES: &str = "help_releases";
pub const MENU_HELP_ISSUE: &str = "help_report_issue";
pub const MENU_HELP_LICENSE: &str = "help_license";

const URL_DOCS: &str = "https://github.com/code4mk/figylo#readme";
const URL_RELEASES: &str = "https://github.com/code4mk/figylo/releases";
const URL_ISSUE: &str = "https://github.com/code4mk/figylo/issues/new";
const URL_LICENSE: &str = "https://github.com/code4mk/figylo/blob/main/LICENSE";

pub const MENU_NEW_WINDOW: &str = "shell_new_window";
pub const MENU_ALL_SERVICES: &str = "shell_all_services";
pub const MENU_TERMINAL: &str = "shell_terminal";
pub const MENU_BROWSER: &str = "shell_browser";
pub const MENU_EDITOR: &str = "shell_editor";
pub const MENU_CLAUDE: &str = "shell_claude";
pub const MENU_FIGY_CODE: &str = "shell_figy_code";
pub const MENU_DRAWING: &str = "shell_drawing";
pub const MENU_API: &str = "shell_api";
pub const MENU_AUTH: &str = "shell_auth";
pub const MENU_MONITOR: &str = "shell_monitor";
pub const MENU_SETTINGS: &str = "shell_settings";
pub const MENU_TOGGLE_THEME: &str = "shell_toggle_theme";
pub const MENU_COPY: &str = "edit_copy";
pub const MENU_PASTE: &str = "edit_paste";
#[cfg(target_os = "macos")]
pub const MENU_CLOSE_WINDOW: &str = "window_close";
#[cfg(target_os = "macos")]
pub const MENU_UNDO: &str = "edit_undo";
#[cfg(target_os = "macos")]
pub const MENU_REDO: &str = "edit_redo";
#[cfg(target_os = "macos")]
pub const MENU_SELECT_ALL: &str = "edit_select_all";

const EVENT_NEW_WINDOW: &str = "menu://new-window";
const EVENT_ALL_SERVICES: &str = "menu://all-services";
const EVENT_TERMINAL: &str = "menu://terminal";
const EVENT_BROWSER: &str = "menu://browser";
const EVENT_EDITOR: &str = "menu://editor";
const EVENT_CLAUDE: &str = "menu://claude";
const EVENT_FIGY_CODE: &str = "menu://figy-code";
const EVENT_DRAWING: &str = "menu://drawing";
const EVENT_API: &str = "menu://api";
const EVENT_AUTH: &str = "menu://auth";
const EVENT_MONITOR: &str = "menu://monitor";
const EVENT_SETTINGS: &str = "menu://settings";
const EVENT_TOGGLE_THEME: &str = "menu://toggle-theme";
const EVENT_CHECK_UPDATES: &str = "menu://check-updates";
const EVENT_COPY: &str = "menu://copy";
const EVENT_PASTE: &str = "menu://paste";
#[cfg(target_os = "macos")]
const EVENT_CLOSE_WINDOW: &str = "menu://close-window";
#[cfg(target_os = "macos")]
const EVENT_UNDO: &str = "menu://undo";
#[cfg(target_os = "macos")]
const EVENT_REDO: &str = "menu://redo";
#[cfg(target_os = "macos")]
const EVENT_SELECT_ALL: &str = "menu://select-all";

/// An accelerator spelled for the platform it runs on.
///
/// macOS can give the app ⌘ and leave Ctrl to the shell. Nothing else has a ⌘,
/// and a bare Ctrl+letter is already the shell's — Ctrl+C interrupts, Ctrl+D is
/// EOF, Ctrl+K kills the line — so binding one in the menu would take it away
/// from the terminal underneath. Off macOS the app uses Ctrl+Shift instead,
/// exactly as GNOME Terminal and Konsole do, and Ctrl+Alt where a macOS ⌘X/⌘⇧X
/// pair would otherwise collapse onto the same chord.
///
/// **Windows registers none of them.** Tauri installs a message hook that runs
/// `TranslateAcceleratorW` over every menu accelerator before tao dispatches
/// the message, and returning "translated" stops the dispatch dead — so a key
/// that matches an accelerator never reaches WebView2, and `WM_COMMAND` goes to
/// whichever HWND had focus. When that's the webview's own child window rather
/// than the frame, muda never sees the command either and the keystroke is
/// simply lost. `src/services/shortcuts.ts` implements every one of these in
/// the webview already, so on Windows the accelerator is dropped and the chord
/// is shown as label text instead (see `hint`), leaving the key free to arrive.
///
/// This mirrors `src/services/shortcuts.ts`, which spells the same bindings for
/// the in-app handlers and the labels. Change one, change the other.
fn accel(mac: &str, other: &str) -> Option<String> {
    if cfg!(target_os = "windows") {
        return None;
    }
    Some(if cfg!(target_os = "macos") {
        mac.to_string()
    } else {
        other.to_string()
    })
}

/// A menu item's text, with the shortcut appended where the accelerator was
/// dropped.
///
/// A tab in a Win32 menu string right-aligns everything after it — the standard
/// way a shortcut hint is drawn — and unlike an accelerator it claims no key.
fn label(text: &str, hint: &str) -> String {
    if cfg!(target_os = "windows") {
        format!("{text}\t{hint}")
    } else {
        text.to_string()
    }
}

pub fn build_app_menu(app: &AppHandle) -> tauri::Result<Menu<Wry>> {
    // These three feed the app submenu and its About item, which exist only on
    // macOS — elsewhere they'd be unused bindings, and the Linux build would
    // warn about every one of them.
    #[cfg(target_os = "macos")]
    let pkg_info = app.package_info();
    #[cfg(target_os = "macos")]
    let config = app.config();
    #[cfg(target_os = "macos")]
    let about_metadata = tauri::menu::AboutMetadata {
        name: Some(pkg_info.name.clone()),
        version: Some(pkg_info.version.to_string()),
        copyright: config.bundle.copyright.clone(),
        authors: config.bundle.publisher.clone().map(|p| vec![p]),
        ..Default::default()
    };

    /*
      ⌘N, which is what every app on macOS puts New Window on, and Ctrl+Shift+N
      elsewhere. Both were free: the shell's own Ctrl+N is next-history-entry
      and this is Ctrl+Shift+N, and nothing in the app had claimed either.

      Unlike everything below it, this one never reaches the frontend — there
      is no window yet to tell. `handle_menu_event` builds it directly.
    */
    let new_window = MenuItem::with_id(
        app,
        MENU_NEW_WINDOW,
        label("New Window…", "Ctrl+Shift+N"),
        true,
        accel("CmdOrCtrl+N", "Ctrl+Shift+N"),
    )?;
    // The way back to the screen the app opens on. It heads the list of
    // services because it is the list of services — the entries under it open
    // one over the primary, which is the other thing you can do with them.
    let all_services = MenuItem::with_id(
        app,
        MENU_ALL_SERVICES,
        "All Services",
        true,
        None::<&str>,
    )?;
    // The terminal is a service like the other six and belongs in the list
    // with them, chord and all. `S` for shell: `T` and `D`, the letters it
    // would want, are new-tab and split.
    let terminal = MenuItem::with_id(
        app,
        MENU_TERMINAL,
        label("Figy Terminal", "Ctrl+Shift+S"),
        true,
        accel("CmdOrCtrl+Shift+S", "Ctrl+Shift+S"),
    )?;
    let browser = MenuItem::with_id(
        app,
        MENU_BROWSER,
        label("Figy Browser", "Ctrl+Shift+B"),
        true,
        accel("CmdOrCtrl+Shift+B", "Ctrl+Shift+B"),
    )?;
    let editor = MenuItem::with_id(
        app,
        MENU_EDITOR,
        label("Figy Code Editor", "Ctrl+Shift+E"),
        true,
        accel("CmdOrCtrl+Shift+E", "Ctrl+Shift+E"),
    )?;
    let claude = MenuItem::with_id(
        app,
        MENU_CLAUDE,
        label("Claude Code", "Ctrl+Shift+A"),
        true,
        accel("CmdOrCtrl+Shift+A", "Ctrl+Shift+A"),
    )?;
    let figy_code = MenuItem::with_id(
        app,
        MENU_FIGY_CODE,
        label("Figy Harness", "Ctrl+Shift+G"),
        true,
        accel("CmdOrCtrl+Shift+G", "Ctrl+Shift+G"),
    )?;
    let drawing = MenuItem::with_id(
        app,
        MENU_DRAWING,
        label("Figy Drawing", "Ctrl+Shift+X"),
        true,
        accel("CmdOrCtrl+Shift+X", "Ctrl+Shift+X"),
    )?;
    let api = MenuItem::with_id(
        app,
        MENU_API,
        label("Figy Man", "Ctrl+Shift+H"),
        true,
        accel("CmdOrCtrl+Shift+H", "Ctrl+Shift+H"),
    )?;
    let auth = MenuItem::with_id(
        app,
        MENU_AUTH,
        label("Figy Auth", "Ctrl+Shift+O"),
        true,
        accel("CmdOrCtrl+Shift+O", "Ctrl+Shift+O"),
    )?;
    let monitor = MenuItem::with_id(
        app,
        MENU_MONITOR,
        label("System Monitor", "Ctrl+Shift+M"),
        true,
        accel("CmdOrCtrl+Shift+M", "Ctrl+Shift+M"),
    )?;
    let toggle_theme = MenuItem::with_id(
        app,
        MENU_TOGGLE_THEME,
        label("Toggle Light/Dark Theme", "Ctrl+Shift+L"),
        true,
        accel("CmdOrCtrl+Shift+L", "Ctrl+Shift+L"),
    )?;
    let settings = MenuItem::with_id(
        app,
        MENU_SETTINGS,
        label("Settings…", "Ctrl+,"),
        true,
        accel("CmdOrCtrl+,", "Ctrl+,"),
    )?;

    // macOS convention puts this directly under "About", with no accelerator.
    let check_updates = MenuItem::with_id(
        app,
        MENU_CHECK_UPDATES,
        "Check for Updates…",
        true,
        None::<&str>,
    )?;

    let help_docs = MenuItem::with_id(
        app,
        MENU_HELP_DOCS,
        "Figylo Documentation",
        true,
        None::<&str>,
    )?;
    let help_releases =
        MenuItem::with_id(app, MENU_HELP_RELEASES, "Release Notes", true, None::<&str>)?;
    let help_issue = MenuItem::with_id(
        app,
        MENU_HELP_ISSUE,
        "Report an Issue…",
        true,
        None::<&str>,
    )?;
    let help_license =
        MenuItem::with_id(app, MENU_HELP_LICENSE, "View License", true, None::<&str>)?;

    // Off macOS the Edit menu is built by hand rather than from
    // `PredefinedMenuItem`, whose accelerators are fixed at CmdOrCtrl and so
    // resolve to the bare Ctrl chords the shell needs for itself: Ctrl+C
    // (SIGINT), Ctrl+V, Ctrl+X, Ctrl+A (start of line), Ctrl+Z and Ctrl+Y
    // (PSReadLine's undo and yank). A menu that owns those is a menu that has
    // taken interrupt away from the terminal, so only Copy and Paste survive,
    // on the app's own Ctrl+Shift chords, routed to the focused pane.
    #[cfg(not(target_os = "macos"))]
    let copy_item = MenuItem::with_id(
        app,
        MENU_COPY,
        label("Copy", "Ctrl+Shift+C"),
        true,
        accel("CmdOrCtrl+C", "Ctrl+Shift+C"),
    )?;
    #[cfg(not(target_os = "macos"))]
    let paste_item = MenuItem::with_id(
        app,
        MENU_PASTE,
        label("Paste", "Ctrl+Shift+V"),
        true,
        accel("CmdOrCtrl+V", "Ctrl+Shift+V"),
    )?;

    let sep0 = PredefinedMenuItem::separator(app)?;
    let sep1 = PredefinedMenuItem::separator(app)?;

    let shell_menu = Submenu::with_id_and_items(
        app,
        // The id stays `shell` — it is what the webview's listeners are keyed
        // on. Only the label changed.
        "shell",
        "Menu",
        true,
        &[
            /*
              New Tab, the splits, Close Pane, Clear Terminal and the palette
              used to be here. They are the terminal's own verbs, not the
              app's — this menu only had them because the terminal used to
              *be* the window — and they moved into the Shell dropdown in the
              terminal's own bar, beside the thing they act on.

              Their chords are untouched. The webview binds every one of them
              in `AppShell`, which is what was answering them off macOS all
              along, where this menu registers no accelerators at all.

              What is left is what belongs to the application: another window,
              the services it can open, and its own settings.
            */
            &new_window,
            &sep0,
            &all_services,
            &terminal,
            &browser,
            &editor,
            &claude,
            &figy_code,
            &drawing,
            &api,
            &auth,
            &sep1,
            &monitor,
            &toggle_theme,
            &settings,
        ],
    )?;

    /*
      On macOS the predefined Close Window item carries ⌘W, and a menu
      accelerator is translated before the webview ever sees the key — so with
      the editor open ⌘W closed the whole window, unsaved buffers and all,
      where every editor closes the current tab. Routed through the frontend
      instead, which closes the editor's tab while the editor is up and the
      window otherwise.

      Off macOS the predefined item is Alt+F4, which collides with nothing, so
      it stays exactly as it was.
    */
    #[cfg(target_os = "macos")]
    let close_window = MenuItem::with_id(
        app,
        MENU_CLOSE_WINDOW,
        "Close Window",
        true,
        Some("CmdOrCtrl+W"),
    )?;

    /*
      Undo and redo are routed the same way, and for the same reason. The
      predefined items own ⌘Z and ⇧⌘Z, so the chord never reaches the webview —
      it becomes `undo:` on the WKWebView, which runs WebKit's undo manager
      over a DOM the code editor rewrites underneath it. CodeMirror keeps its
      own history and has to be asked directly, so the frontend decides: the
      editor when it has focus, the webview's own undo for any other field.

      Cut, copy and paste stay predefined. Those genuinely are the webview's
      to perform — CodeMirror listens for the `copy`, `cut` and `paste` DOM
      events they produce — and on macOS an Edit menu holding them is what
      makes the clipboard work in a WKWebView at all.

      **Select All is not one of them, though it reads like one.** The
      predefined item owns ⌘A, so the chord becomes WebKit's `selectAll:` over
      the DOM — and CodeMirror only *has* the visible lines in the DOM. It
      renders a window onto the document, so selecting the DOM selects the
      viewport, and ⌘A followed by ⌘C on a long file copied the part that
      happened to be on screen. Routed through the frontend, the editor sets
      its own selection over the whole document, which is what copy then
      reads.
    */
    #[cfg(target_os = "macos")]
    let undo_item = MenuItem::with_id(app, MENU_UNDO, "Undo", true, Some("CmdOrCtrl+Z"))?;
    #[cfg(target_os = "macos")]
    let redo_item = MenuItem::with_id(app, MENU_REDO, "Redo", true, Some("CmdOrCtrl+Shift+Z"))?;
    #[cfg(target_os = "macos")]
    let select_all_item =
        MenuItem::with_id(app, MENU_SELECT_ALL, "Select All", true, Some("CmdOrCtrl+A"))?;

    // `PredefinedMenuItem::minimize` carries CmdOrCtrl+M, and off macOS that is
    // Ctrl+M — which is carriage return. A menu that holds it swallows every
    // Enter the user presses, so the item is macOS-only. Maximize has no
    // accelerator but goes with it; both are a click away on the title bar.
    let window_menu = Submenu::with_id_and_items(
        app,
        "window",
        "Window",
        true,
        &[
            #[cfg(target_os = "macos")]
            &PredefinedMenuItem::minimize(app, None)?,
            #[cfg(target_os = "macos")]
            &PredefinedMenuItem::maximize(app, None)?,
            #[cfg(target_os = "macos")]
            &PredefinedMenuItem::separator(app)?,
            #[cfg(target_os = "macos")]
            &close_window,
            #[cfg(not(target_os = "macos"))]
            &PredefinedMenuItem::close_window(app, None)?,
        ],
    )?;

    let help_menu = Submenu::with_id_and_items(
        app,
        "help",
        "Help",
        true,
        &[
            // On macOS this lives under the app menu instead, per platform convention.
            #[cfg(not(target_os = "macos"))]
            &check_updates,
            #[cfg(not(target_os = "macos"))]
            &PredefinedMenuItem::separator(app)?,
            &help_docs,
            &help_releases,
            &PredefinedMenuItem::separator(app)?,
            &help_issue,
            &help_license,
        ],
    )?;

    let menu = Menu::with_items(
        app,
        &[
            #[cfg(target_os = "macos")]
            &Submenu::with_id_and_items(
                app,
                "figyterm",
                pkg_info.name.clone(),
                true,
                &[
                    &PredefinedMenuItem::about(app, None, Some(about_metadata))?,
                    &check_updates,
                    &PredefinedMenuItem::separator(app)?,
                    &PredefinedMenuItem::services(app, None)?,
                    &PredefinedMenuItem::separator(app)?,
                    &PredefinedMenuItem::hide(app, None)?,
                    &PredefinedMenuItem::hide_others(app, None)?,
                    &PredefinedMenuItem::separator(app)?,
                    &PredefinedMenuItem::quit(app, None)?,
                ],
            )?,
            &shell_menu,
            #[cfg(target_os = "macos")]
            &Submenu::with_id_and_items(
                app,
                "edit",
                "Edit",
                true,
                &[
                    &undo_item,
                    &redo_item,
                    &PredefinedMenuItem::separator(app)?,
                    &PredefinedMenuItem::cut(app, None)?,
                    &PredefinedMenuItem::copy(app, None)?,
                    &PredefinedMenuItem::paste(app, None)?,
                    &select_all_item,
                ],
            )?,
            #[cfg(not(target_os = "macos"))]
            &Submenu::with_id_and_items(app, "edit", "Edit", true, &[&copy_item, &paste_item])?,
            #[cfg(target_os = "macos")]
            &Submenu::with_id_and_items(
                app,
                "view",
                "View",
                true,
                &[&PredefinedMenuItem::fullscreen(app, None)?],
            )?,
            &window_menu,
            &help_menu,
        ],
    )?;

    Ok(menu)
}

/// Sends a menu action to the window the user was looking at, and only it.
///
/// `app.emit` goes to **every** window, which with one window was the same
/// thing and with two is not: New Tab opened a tab in each of them, Toggle
/// Theme fought itself, and Close Pane closed a pane in a window nobody was
/// looking at. A menu is a statement about the front window.
///
/// With nothing focused there is no right answer — which happens on macOS if
/// the menu is reached while another application is in front — so it falls
/// back to the old behaviour rather than to silence, since a menu item that
/// does nothing at all is the worse failure.
fn emit_focused(app: &AppHandle, event: &str) -> tauri::Result<()> {
    match app.get_focused_window() {
        Some(window) => app.emit_to(window.label(), event, ()),
        None => app.emit(event, ()),
    }
}

pub fn handle_menu_event(app: &AppHandle, event: MenuEvent) {
    let id = event.id().as_ref();

    /*
      New Window asks for a name first, and the only place to ask is a window
      that already exists — so this goes to the front one like everything else
      and comes back as `new_window` once the prompt is answered.

      With no window at all there is nobody to ask, so it opens one outright
      and lets the name be picked for it. That is barely reachable (closing
      the last window exits), but a New Window that does nothing because there
      is no window is the wrong way round.
    */
    if id == MENU_NEW_WINDOW {
        let result = if app.webview_windows().is_empty() {
            crate::commands::window::open_window(app, None).map(|_| ())
        } else {
            emit_focused(app, EVENT_NEW_WINDOW)
        };
        if let Err(err) = result {
            log::warn!("menu event '{id}' could not open a window: {err}");
        }
        return;
    }

    // Help entries are pure "open a URL" actions; no need to round-trip
    // through the frontend for them.
    let external_url = match id {
        MENU_HELP_DOCS => Some(URL_DOCS),
        MENU_HELP_RELEASES => Some(URL_RELEASES),
        MENU_HELP_ISSUE => Some(URL_ISSUE),
        MENU_HELP_LICENSE => Some(URL_LICENSE),
        _ => None,
    };
    if let Some(url) = external_url {
        // Deprecated in favour of tauri-plugin-opener, but the frontend already
        // opens external links through plugin-shell (see BrowserModal.tsx), so
        // stay on one plugin until both sides migrate together.
        #[allow(deprecated)]
        if let Err(err) = app.shell().open(url, None) {
            log::warn!("menu event '{id}' could not open '{url}': {err}");
        }
        return;
    }

    let result = match id {
        MENU_ALL_SERVICES => emit_focused(app, EVENT_ALL_SERVICES),
        MENU_TERMINAL => emit_focused(app, EVENT_TERMINAL),
        MENU_BROWSER => emit_focused(app, EVENT_BROWSER),
        MENU_EDITOR => emit_focused(app, EVENT_EDITOR),
        MENU_CLAUDE => emit_focused(app, EVENT_CLAUDE),
        MENU_FIGY_CODE => emit_focused(app, EVENT_FIGY_CODE),
        MENU_DRAWING => emit_focused(app, EVENT_DRAWING),
        MENU_API => emit_focused(app, EVENT_API),
        MENU_AUTH => emit_focused(app, EVENT_AUTH),
        MENU_MONITOR => emit_focused(app, EVENT_MONITOR),
        MENU_SETTINGS => emit_focused(app, EVENT_SETTINGS),
        MENU_TOGGLE_THEME => emit_focused(app, EVENT_TOGGLE_THEME),
        MENU_CHECK_UPDATES => emit_focused(app, EVENT_CHECK_UPDATES),
        MENU_COPY => emit_focused(app, EVENT_COPY),
        MENU_PASTE => emit_focused(app, EVENT_PASTE),
        #[cfg(target_os = "macos")]
        MENU_CLOSE_WINDOW => emit_focused(app, EVENT_CLOSE_WINDOW),
        #[cfg(target_os = "macos")]
        MENU_UNDO => emit_focused(app, EVENT_UNDO),
        #[cfg(target_os = "macos")]
        MENU_REDO => emit_focused(app, EVENT_REDO),
        #[cfg(target_os = "macos")]
        MENU_SELECT_ALL => emit_focused(app, EVENT_SELECT_ALL),
        _ => Ok(()),
    };
    if let Err(err) = result {
        log::warn!("menu event '{id}' failed: {err}");
    }
}
