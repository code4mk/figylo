<p align="center">
  <img src="public/figylo-mark.png" alt="" height="72" />
</p>

<h1 align="center">Figylo</h1>

<p align="center">
  <strong>Seven programs in one window — a terminal, two coding agents, an editor,
  a REST client, a drawing board and a browser.</strong><br />
  Fully local, cross-platform, MIT licensed.
</p>

<p align="center">
  <a href="https://figylo.dev"><strong>figylo.dev</strong></a> ·
  <a href="https://figylo.dev/download">Download</a> ·
  <a href="https://figylo.dev/services">Services</a> ·
  <a href="https://figylo.dev/shortcuts">Shortcuts</a> ·
  <a href="https://figylo.dev/faq">FAQ</a>
</p>

---

Figylo is a desktop app built with **Tauri 2**, **React** and **Rust**. It runs on
macOS, Linux and Windows, keeps everything on your machine, and needs no account and no
network.

Every launch opens on the services screen. Open one in a window, or set a **primary**
from that window's own title bar and it fills the app with the rest floating over it.

| Service | Shortcut |
|---------|----------|
| **Figy Terminal** — panes, tabs, history search, IDE-level autocomplete | `⌘⇧S` |
| **Claude Code** — a project-shaped window for the Claude Code CLI | `⌘⇧A` |
| **Figy Harness** — Figylo's own coding agent, with language-server tools | `⌘⇧G` |
| **Figy Code Editor** — CodeMirror 6, a file tree, project search, git and LSP | `⌘⇧E` |
| **Figy Man** — a REST client that imports and exports your collections | `⌘⇧H` |
| **Figy Drawing** — an Excalidraw canvas with a notes pane, autosaved | `⌘⇧X` |
| **Figy Browser** — a real native webview with tabs, not an iframe | `⌘⇧B` |

Full descriptions, screenshots and every shortcut: **[figylo.dev](https://figylo.dev)**.

## Install

You only install once — Figylo updates itself from then on. The exceptions are the
packages meant to be managed by something else: a Linux `.deb`/`.rpm` and the Windows
`.msi` stay with whatever installed them.

**macOS**

```bash
curl -fsSL https://raw.githubusercontent.com/code4mk/figyterm/main/install.sh | sh
```

One line, no security dialog, no `xattr` step. [Read the script first](install.sh) —
you should read anything you pipe to a shell.

**Linux**

```bash
curl -fsSL https://raw.githubusercontent.com/code4mk/figyterm/main/install-linux.sh | sh
```

Installs the AppImage to `~/.local/bin` with a desktop entry.
[Read the script first](install-linux.sh).

**Windows** — download `Figylo_*_x64-setup.exe` from
[Releases](https://github.com/code4mk/figyterm/releases) and run it. It installs for the
current user and needs no administrator rights.

Manual downloads, package installs, and what to do when Gatekeeper or SmartScreen
objects: **[docs/INSTALLATION.md](docs/INSTALLATION.md)**.

## Development

```bash
git clone https://github.com/code4mk/figyterm.git
cd figyterm
npm install

npm run tauri dev      # hot-reload frontend + Rust rebuild
npx tsc --noEmit       # type check
npm test               # test suite
npm run tauri build    # production build
```

Needs Node 18+, Rust 1.86+ and the Tauri 2 prerequisites for your platform — plus
WebKitGTK dev packages on Linux, and the MSVC C++ workload with WebView2 on Windows.
See [docs/INSTALLATION.md](docs/INSTALLATION.md#building-from-source).

## Documentation

| | |
|---|---|
| [CONTRIBUTING.md](docs/CONTRIBUTING.md) | How to get started |
| [SPECS.md](docs/SPECS.md) | Writing a command completion spec |
| [CODE-EDITOR.md](docs/CODE-EDITOR.md) · [LSP.md](docs/LSP.md) | The editor, and language servers |
| [CLAUDE-CODE.md](docs/CLAUDE-CODE.md) · [CODE-AGENT.md](docs/CODE-AGENT.md) | The two agent windows |
| [API-CLIENT.md](docs/API-CLIENT.md) · [DRAWING.md](docs/DRAWING.md) | Figy Man, and Figy Drawing |
| [LINUX-SUPPORT.md](docs/LINUX-SUPPORT.md) · [WINDOWS-SUPPORT.md](docs/WINDOWS-SUPPORT.md) | Per-platform notes |
| [UPDATE-SYSTEM.md](docs/UPDATE-SYSTEM.md) · [RELEASING.md](docs/RELEASING.md) | Updates and releases |

## License

[MIT](LICENSE) © [code4mk](https://code4mk.org)
