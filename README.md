<p align="center">
  <img src="apps/desktop/src-tauri/icons/128x128@2x.png" width="128" alt="Kyra, a smiling husky">
</p>

<h1 align="center">Kyra</h1>

<p align="center">Terminals for coding agents, with the review of what they change beside them.</p>

When agents write most of the code, you usually see it late: in the pull request, once the work is done. Kyra is a
desktop app that shows it **while it happens**. You run `claude`, `codex` or any other command in a normal terminal, and
Kyra shows the code they change next to the document where it was decided.

Kyra never touches what you type, has no accept or reject buttons, and does not talk to any model provider. The agent
works, and you decide.

> **Status:** early, version 0.9.0. It is built for macOS on Apple Silicon and used there every day. It also builds and
> runs on Linux. On a Mac, you build it from source to install it the first time, and an installed Kyra on Apple Silicon
> then takes each new version from its release. On Ubuntu, each release carries a [`.deb` to install](#ubuntu), and for
> Windows 11 an [installer on trial](#windows), without the review of changes.

## What it does

**Terminals that stay**
- One lane per terminal, with its folder, branch and worktree. The lane on screen has a bar on its edge and bold letters, and the others are dimmed.
- Icons in each lane say what it shows: the agent in its terminal (Claude or Codex), the code of a repo and a document. Settings can show them as a line with their names.
- Settings can make the window see-through, down to 30%, with the macOS glass behind it (Liquid Glass on macOS 26 and later); on Linux what is behind it shows as it is, with no blur.
- A separate process holds the terminals, so they keep running when the app closes.
- A web address a terminal shows opens in the browser with Cmd+click (Ctrl+click on Linux), and so does a link a program prints with its own text.
- The path of a Markdown file in a terminal, of any folder, opens it with Cmd+click (Ctrl+click on Linux), rendered above the terminal.
- If that process stops, the lanes it had stay in the list, in gray, with the folder each one was in.
- Another program of yours can open a lane in a folder, with a name and a command: see [`docs/lane-entry.md`](docs/lane-entry.md).

**Live review**
- The changes of the lane's branch compared with the main one, updated as files are saved.
- How many files changed, and whether the branch is in main already, even when its pull request was squashed.
- "Mark as reviewed" leaves only what changed since. "Show whole branch" brings everything back.
- It follows the worktree an agent creates, or you pick one. A click on the lane on screen brings it back to what its terminal has.
- Opening the document of an issue (`SOL-1234`) takes the review to its code, in every repository that has a worktree for it, each one a click away in its own color.

**Documents beside the code**
- The Markdown files of the work (`odd/`, `docs/`) with tables, images and Mermaid diagrams.
- Side by side with the code, or one at a time.
- All the documentation the repository versions, in a tree of its folders: over the document, beside it or in the left column, as chosen in Settings.
- The captures and videos of the end-to-end tests, found by the issue number (`SOL-1234`) in the branch or worktree name.

**Internet**
- Kyra tells when the internet connection is gone, and when it is back. A cut of less than three seconds is not told.

**New versions**
- Kyra asks for its latest release when it opens, when the network comes back and when its window comes to the front, at most once an hour. When there is a newer one, it shows what each version in between brought.
- Settings can include test versions, the pre-releases of what is still being tried: off unless you turn it on. Kyra says there is one and, when it was installed from its `.deb`, opens its page; it does not install them by itself. The final version is offered over them.
- That notice opens by itself once per version and closing it decides nothing: while the version is not installed, a line under the lanes says it is available, and Settings shows it and its changes.
- Settings can turn the check off, or check now.
- On a Mac with Apple Silicon, "Update" downloads the version, checks it against the project's key, signs it for this Mac and installs it, showing each step. On an Intel Mac, and on Linux unless Kyra was installed from its `.deb`, Kyra says it cannot install the version by itself.
- On Windows, "Download" opens the page of the release: you download the new installer and run it.
- On a Kyra installed from its `.deb`, "Download" opens the page of the release: you download the new `.deb`, install it, then close Kyra and open it again.
- Before installing, the agents in your lanes are asked to save what they learned; while some are working, you choose to wait for them or to stop them. A card in the corner says how it goes, and Kyra stays free to use meanwhile.
- An update that was not completed keeps its package: the next one to that version checks it again instead of downloading it.
- Once ready, an update counts ten seconds before Kyra restarts, or waits until the next time you open it. Your terminals are opened again in their folders, and your preferences are kept. A new version that does not open within a minute is undone: the earlier one comes back and says so.
- A failed update can be reported as a GitHub issue already written, which you read and send from your browser.

Kyra only reads your repositories. It never commits, fetches or writes in them.

## Shortcuts

| Action | macOS | Windows and Linux |
|---|---|---|
| New terminal | Cmd+T | Ctrl+T |
| Go to folder | Cmd+L | Ctrl+Shift+L |
| Show or hide the review (not on Windows yet) | Cmd+D | Ctrl+Shift+D |
| Close the terminal | Cmd+W | Ctrl+Shift+W |
| Copy what is selected in a terminal | Cmd+C | Ctrl+C |
| Paste | Cmd+V | Ctrl+V |
| Open a web address or a document in a terminal | Cmd+click | Ctrl+click |
| Settings | Cmd+, | Ctrl+, |
| Quit | Cmd+Q | Ctrl+Q |

On Windows and Linux, Ctrl+C with nothing selected reaches the program, which is how a command is stopped, and in a
terminal Ctrl+Shift+C and Ctrl+Shift+V copy and paste too. As Ctrl+Q quits, Ctrl+Shift+Q in a terminal lets an output
paused with Ctrl+S go on.

## Install it

### Ubuntu

For Ubuntu 24.04 or later. From the [latest release](https://github.com/eduardoagreda/kyra-desktop/releases/latest),
download the file of your computer's processor: `Kyra-<version>-linux-x86_64.deb` (Intel or AMD) or
`Kyra-<version>-linux-aarch64.deb` (ARM). Then, in the folder where it is:

```sh
sudo apt install ./Kyra-<version>-linux-x86_64.deb
```

To remove it, quit Kyra first. The process that holds your terminals outlives the app, and ending it closes them:

```sh
pkill -u "$USER" -x kyra-sessiond
sudo apt remove kyra
```

Your data stays: the list of your terminals and your reviews in `~/.local/share/kyra`, and your preferences, with the
worktrees you picked, in `~/.config/dev.kyra.desktop` (under `$XDG_DATA_HOME` and `$XDG_CONFIG_HOME` if you set them).
The web view leaves a small cache in `~/.local/share/dev.kyra.desktop`.

### Windows

A trial, for Windows 11 on Intel or AMD. It has the terminals, not the review of changes nor the documents, and it does
not update itself. From the [latest release](https://github.com/eduardoagreda/kyra-desktop/releases/latest), download
`Kyra_<version>_x64-setup.exe` and run it. It installs Kyra for your account alone, in `%LOCALAPPDATA%\Programs\Kyra`,
and asks for no administrator. If the computer lacks Microsoft's WebView2, which Windows 11 brings, the installer
downloads it.

The installer is not signed, so Windows may stop it with "Windows protected your PC": that says Windows does not know who
made the file, not that it found something in it. Choose "More info" and then "Run anyway". Before that, you can check
that the file is the one the release published: in PowerShell, in the folder where it is,

```powershell
(Get-FileHash .\Kyra_<version>_x64-setup.exe).Hash
```

prints a number that has to be the one in `Kyra_<version>_x64-setup.exe.sha256`, published beside it (capital letters do
not matter).

Stopping an agent ends it and what it started. Git Bash does not tell Windows what started the programs it puts in the
background, so in a terminal of Git Bash those you put there after the agent began count as the agent's too, and end with
it: with two agents in one such terminal, stopping the older one ends the newer one. In PowerShell what you put in the
background does not count as the agent's.

To install a new version, run its installer. It says first that Kyra has to close, and every open terminal with it, with
whatever runs in them.

To remove it, use Windows' list of installed apps. What Kyra kept stays in `%LOCALAPPDATA%\Kyra` (the list of your
terminals and what it needs to open them again). Your preferences stay in `%APPDATA%\dev.kyra.desktop`, unless you tick
the box that deletes the application data as you remove it. Git for Windows stays, also when Kyra installed it.

On a Mac, install Kyra the first time by [building it](#macos).

## Build it

You need git, [Rust](https://rustup.rs), [Node.js](https://nodejs.org), [pnpm](https://pnpm.io) and the
[Tauri prerequisites](https://tauri.app/start/prerequisites/) of your system.

### macOS

```sh
cd apps/desktop
pnpm install
./scripts/prepare-sidecar.sh release
pnpm tauri build --bundles app --config '{"bundle":{"macOS":{"signingIdentity":"-"}}}'
```

The app is left in `target/release/bundle/macos/Kyra.app`, at the root of the repository. `--config` signs it for this
computer only; leave it out if you have an "Apple Development" certificate.

### Arch Linux and derivatives

```sh
cd packaging/arch
makepkg -si
```

## Develop

```sh
cd apps/desktop
pnpm install
./scripts/prepare-sidecar.sh   # again whenever the session service changes
KYRA_HOME=/tmp/kyra-dev pnpm tauri dev
```

`KYRA_HOME` keeps the terminals of the development build apart from those of an installed Kyra.

```sh
pnpm test                # interface, in apps/desktop
pnpm check               # types, in apps/desktop
cargo test --workspace   # Rust, at the root
```

### A new version

Every version, whichever of its numbers changes, gets its own section. Write what changed in a new section of [`CHANGELOG.md`](CHANGELOG.md) and the same in Spanish in
[`CHANGELOG.es.md`](CHANGELOG.es.md) (a test checks that both have the same versions), then set the version everywhere at once:

```sh
scripts/bump-version.sh 0.3.0      # refuses any version without its own "## 0.3.0" section
bash scripts/bump-version.test.sh  # the script's own tests
```

When the middle or the first number changes, Kyra shows that section once, the first time it opens; when versions
were skipped, it shows all of them since the one last opened. A change of the last number alone shows nothing then; its section waits for the next middle number.

### Languages

Kyra speaks English and Spanish: the language of the system, or the one chosen in Settings. The texts are in
`apps/desktop/src/lib/i18n/messages.ts`, English first; Spanish must have every key, or the check fails. Screens
move there one at a time, so some still show only English.

## How it is built

Tauri 2 and Rust, with Svelte 5, TypeScript and xterm.js for the interface.

| Folder | What it holds |
|---|---|
| `apps/desktop/src` | The interface |
| `apps/desktop/src-tauri` | The app: the review, the documents and the connection with the session service |
| `crates/kyra-sessiond` | The session service, which holds the terminals |
| `crates/kyra-protocol` | The messages between the two |
| `crates/kyra-gitdir` | Finds the repository, branch and worktrees of a folder |
| `crates/kyra-os` | What Kyra asks of the operating system |
| `crates/kyra-mcp-proxy` | One MCP endpoint in front of many local and remote MCP servers, with a gate on the tools a client sees |
| `docs/` | The design and the memory measurements |

`docs/` is written in English. How versions are numbered is in [docs/versioning.md](docs/versioning.md).

## The name

Kyra is the author's husky.

## License

[MIT](LICENSE)
