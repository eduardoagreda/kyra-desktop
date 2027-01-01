# Kyra on macOS, Linux and Windows: design

## Intent

Anyone can use Kyra, on the computer they have. Today it is whole on macOS, runs on Linux without a
package for most distributions, and has no Windows code at all. Whoever downloads it has nobody to
ask, so installing it and keeping it up to date must work without help.

## Goals

- Kyra works on macOS as today, Ubuntu 24.04 or later (`.deb`), Arch and its derivatives, and
  Windows 11: terminals that outlive the window, review, documents, agents' status, shortcuts.
- What depends on the system is in one place. The rest of the code does not ask which system it is on.
- Another program that needs the same pieces can use them without Kyra installed, as is done today
  with `kyra-mcp-proxy`.
- Every change is compiled and tested on the three systems before it is merged.

## Non-goals

- Windows 10, Windows on ARM, `.rpm`, Flatpak, app stores. Each waits for someone who needs it.
- Terminals inside WSL as something of their own. `wsl.exe` can be run in a lane like any program.
- New features. A person who knows Kyra on a Mac finds the same one.

## What would make this a failure

- Something changes on macOS: how it looks, what it does, what it uses at rest.
- Conditions on the system spread through the code, so that each later change has to be thought three
  times.
- A system is announced as supported and nobody has seen it on a screen.

## Approaches

1. **One crate with the pieces that depend on the system (chosen).** The macOS and Linux code moves
   there first, with no change in behavior and the tests of today as the proof; Windows is added after.
   It costs a move before anything new is seen, and another program that uses the crate gets a fix only
   with a tag of Kyra.
2. Each crate solves its own. It starts sooner, but the service, the app and the proxy already repeat
   the private files and the ending of processes, and a third system would triple that.
3. On Windows, the service inside WSL. It reuses nearly everything, and asks everyone to install WSL and
   leaves out whoever works in PowerShell.

## The crate `kyra-os`

`crates/kyra-os`: no dependency on another crate of Kyra, synchronous, no Tauri. A module per piece; in
each, what it promises is written once and each system has its file. Its public functions take and
return its own types: no `libc::pid_t`, no descriptor, no mode bits. A process number is `u32` there; who
uses the crate converts it at its own edge where a type of today is public (`DaemonClient::serving_pid`).

| Piece | What it promises | macOS and Linux (moved from) | Windows |
| --- | --- | --- | --- |
| `channel` | A two-way stream between programs of one person: listen, connect, a limit of time to read and to write, close from another thread, and which process is at the other end | Unix socket, mode 0600 (`ipc/server.rs`, `daemon/client.rs`, `daemon/input.rs`, `entry.rs`) | Named pipe |
| `private` | A folder and a file only their owner reads; a file is replaced whole or not at all | 0700, 0600, rename (`private_file.rs`, `atomic.rs`, `instance.rs`, `snapshot.rs`) | Access list with only the owner; rename |
| `lock` | One holder for each folder, freed when its process ends, however it ends | `flock` (`instance.rs`) | `LockFileEx` |
| `processes` | The table of processes, and of one: name, folder, memory | `libproc`, `/proc` (`place/`) | Toolhelp and the process's own data |
| `stop` | Ends a program and all it started, and never the shell: asking first and waiting (an agent), or at once (`git`) | Process groups (`sessions/agent.rs`, `review/git.rs`) | Table of processes (an agent); job object (`git`) |
| `run` | Runs a program to its end with a limit of time and of output, and leaves nothing of it running | `poll`, `waitid`, pipes that do not block (`review/git.rs`) | Threads that read; job object |
| `files` | Opens a file without following a link; when it changed and whether it is a program; a path as `git` writes it, and back | `O_NOFOLLOW`, change time, mode bits, bytes of a path (`review/file.rs`, `changes.rs`, `docs.rs`, `reviewed.rs`, `watch.rs`, `in_main.rs`) | Reparse points not followed, change time, extension, UTF-8 with `/` |
| `detached` | Starts the service so that it outlives who started it and inherits nothing of theirs | `setsid`, descriptors closed (`entry.rs`, `daemon/client.rs`) | Creation flags, no inherited handles |
| `ending` | Asks the service to end, and lets the service say its last words | SIGTERM (`shutdown.rs`, `daemon/client.rs`) | A named event; the close of the session of Windows |

The terminal keeps its own adapter in the service (`pty/mod.rs`), the only place that names
`portable-pty`, with a file per system: the program in front, the hard end and the error of a closed
terminal exist only on Unix there. The proxy keeps ending its programs through `rmcp`, which already does
it on the three systems.

What stays where it is, because only one place uses it: the menu, the network (`network.rs`), the look
for `git`, the opening of a link, the updating of the app. There, a file per system replaces
conditions in the middle of a function when Windows arrives.

The pieces are contracts, so each has one set of tests that runs the same on the three systems, besides
those particular to one.

## Windows, piece by piece

**Channel.** The pipe's name comes from the person's account and Kyra's home folder, so two accounts, or
two homes, never meet. Only the owner may open it, and it refuses other computers. A name can be taken
by another program first: the service refuses to start when its name exists already, and the client
checks that the process at the other end belongs to the same person before sending anything.

**Files.** Under `%LOCALAPPDATA%\Kyra`. `KYRA_HOME` still wins. A rename over a file another program has
open can be refused: it is tried again for up to one second, and then the error is told.

**What a lane started.** Each lane has a job object of its own that ends nothing by itself: it only keeps the list of
what the lane started. The process table is not enough, since Git Bash starts a program through a process that ends at
once, and what it leaves has no parent in the table. The shell is put in the job before it runs its first instruction.

**Stopping an agent.** Windows has no request to end that every program hears. The agent and its
descendants are ended, taking the list again until nothing of it is left. A parent's number may have
been given to a newer process, so a child counts only when it is younger than its parent.

**Closing a lane.** As today: its terminal is closed, which its programs hear, and the shell is ended if it
is still there after the 500 ms of today. What a person started apart from the terminal, such as an
editor or a server, goes on, as on macOS: the job of the lane is let go, not ended.

**The terminal itself.** Windows puts a console of its own (ConPTY) between a program and Kyra, and it
reads what passes. Tried on build 26100: what programs say passes whole, the status (`OSC 7501`), the folder, the title
and links; keys, accents, the mouse and a paste reach them whole. Two things need the service. That console asks where
the cursor is before it shows anything, and waits for as long as nobody answers: the service answers, with a window or
without. And it swallows the answer to a program that asks whether its status is understood, unless the answer goes as
keys of Windows' own input mode (`ESC [ ... _`), which that console asks for when it starts: the service sends it so.

**What runs in a lane.** There is no "program in front". It is the agent closest to the shell among what
the lane started; with no agent, the newest of its programs. An agent installed through Node is
recognized by its command line, not by `node.exe`, and `sh.exe` running an agent's script is not the agent.

**The folder of a lane.** PowerShell does not move its process when the person changes folder, so
reading the process does not tell it. Kyra starts PowerShell, `cmd` and Git Bash with a prompt that also says the
folder, in the sequence Windows Terminal uses (`OSC 9;9`), and keeps the person's own prompt. Git Bash says it as
Windows writes it (`pwd -W`). Git Bash starts with a file of Kyra's (`--rcfile`) that reads what a login
shell reads and only then adds Kyra's part to `PROMPT_COMMAND`, so that a `.bashrc` that assigns it does not take the
folder away. A shell that says nothing keeps the folder it began in. With an agent in
front, the folder is the agent's own.

**Shells.** Git Bash, whose commands are those of macOS and Linux; without it, PowerShell 7 if it is installed,
otherwise Windows PowerShell. Settings has the choice. The first time Kyra opens and does not find Git Bash, it says
that it is needed and offers two ways on: install it, or skip it and use PowerShell. Installing takes the latest
version of Git for Windows from its own project, only after the person accepts, checks who signed it before running it,
and Windows may ask for an administrator. If it fails, or there is no internet, Kyra says so and offers to try again
or to use PowerShell. Whoever skipped it is not asked again; Settings still offers it.

**Review.** `git` is looked for in `PATH` and in where Git for Windows installs. Git's paths are UTF-8
with `/`; they become Windows paths in one function, which refuses names Windows gives another meaning
(`CON`, a colon, a final dot). A link is never followed where today it is not.

**Shortcuts and look.** On Windows and Linux, `Ctrl` and the letter: `Ctrl+T` a new terminal, `Ctrl+V` paste,
`Ctrl+,` Settings, `Ctrl+Q` quit. `Ctrl+C` copies what is selected; with nothing selected it reaches the program, which
is how a command is stopped. Three keep `Ctrl+Shift`, since a shell and the agents use the plain ones: `W` closes the
terminal (`Ctrl+W` deletes a word), `L` goes to the folder (`Ctrl+L` clears the screen) and `D` shows the review
(`Ctrl+D` ends the session). The window has the buttons of Windows. Whether the transparent background holds is seen on
a screen; if not, that setting is hidden there.

## Installing and updating

| | First install | New version |
| --- | --- | --- |
| macOS | As today | As today |
| Ubuntu | `.deb` from the release page | Kyra tells it and opens the page of the release; installing needs the administrator's password, so the person does it |
| Arch | `PKGBUILD`, as today | Kyra tells it |
| Windows | Installer for the person alone, no administrator | From the app, as on macOS: signature checked, lanes saved, a pause of 10 seconds, restart, the earlier version back if the new one does not open |

A program that is running cannot be written over on Windows: the service and the app end before the
files change. That update has its own design, once Kyra runs there; until it exists, Windows only tells
the new version, as Ubuntu does.

The Windows installer goes out unsigned at first, and Windows warns whoever opens it. The README says
what the warning is and how to check the download. A certificate is bought or requested when Windows is
no longer marked as a trial.

A release carries what was built for every system or is not made. `update.json` keeps its macOS fields
as they are, because installed versions read them, and the other systems are added beside.

## Stages

Each is a plan of its own and leaves `main` ready to publish. The next one starts when the former is
merged.

1. **The crate.** The pieces move, one per change, with macOS and Linux behaving the same. Nothing for
   the person to notice.
2. **Linux, whole.** `.deb` for x86_64 and ARM, built in CI; seen on a screen in Ubuntu, with Wayland; the
   keyboard with AltGr and dead keys; the notices of the network.
3. **Windows, without a window.** CI compiles and tests `kyra-os`, the protocol, the service and the
   proxy. It starts as a job that may fail, and becomes required at the end of the stage.
4. **Windows, the app.** Shells, review, shortcuts, installer. Published marked as a trial, until someone
   has used it on a real computer.
5. **Windows updates itself.** Its own design.

Before stage 3 was planned, a throwaway trial on Windows Server 2025 (build 26100, that of Windows 11 24H2) answered
what this design supposed, and what did not hold is corrected above. A pipe has the limits of time and the close from
another thread the service needs, says who is at the other end, and refuses a second owner of its name. `claude` and
`codex` are recognized. The prompt of each shell says the folder. Not seen: an agent telling its status, which without
an account it does not do on macOS either, and that an agent ended this way can be continued afterwards. Both are the
first things looked at on a real computer.

## How it is checked

- **macOS does not change:** in stage 1 the tests that exist pass without edits, except the ones that
  move with their code, whose expectations stay; the memory at rest is measured before and after (`scripts/measure-ram.sh`).
- **CI:** macOS, Ubuntu x86_64 and, from stage 3, Windows x86_64. The `.deb` for ARM is built on its own
  machine, and is the one a virtual machine on a Mac with Apple Silicon opens.
- **On a screen:** Linux in a virtual machine, one at a time; Windows on a real computer. A virtual
  machine does not measure speed or graphics.
- A list of what to look at goes with each trial version: open, type with accents, close the window and
  come back, an agent and its status, stop it, review a change, open a document, each shortcut.

## Left to the builder

The names and signatures inside `kyra-os`; the crates for Windows calls, as long as `kyra-os` is the only
one that names them for its pieces; the order in which the pieces move; the wording of the warnings.
