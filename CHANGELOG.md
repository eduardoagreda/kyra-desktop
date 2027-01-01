# Changelog

Each version has a section here. When the middle or the first number of the version changes, Kyra shows what changed
since the version you last opened, once. A change of the last number alone shows nothing.

## 0.9.0

This version brings Kyra to Windows, as a trial, and changes shortcuts on Linux. On macOS nothing changes in how Kyra
works, but for the fix below.

### A fix on every system

- After a change in Settings that could not be saved, as with a full disk, quitting does what the window shows, not what
  was chosen before.

### Shortcuts on Windows and Linux

On Linux some keys moved. On Windows they are these from the start.

- Ctrl+T opens a terminal, Ctrl+, opens Settings and Ctrl+Q quits. Ctrl+Shift+T, Ctrl+Shift+, and Ctrl+Shift+Q no
  longer do.
- In a terminal, Ctrl+Shift+Q sends what Ctrl+Q sent before, so an output paused with Ctrl+S goes on.
- Ctrl+C copies what is selected in a terminal and clears the selection. With nothing selected it reaches the program,
  as before.
- Ctrl+V pastes. In a terminal, Ctrl+Shift+C and Ctrl+Shift+V still copy and paste.
- Ctrl+Shift+W closes the terminal, Ctrl+Shift+L goes to the folder and, on Linux, Ctrl+Shift+D shows the review, as
  before: a shell and the agents use Ctrl+W, Ctrl+L and Ctrl+D.
- On Linux, Ctrl+Z undoes in a text field, and Ctrl+Shift+Z does again. In a terminal Ctrl+Z reaches the program.
- On Linux, with a layout that is not Latin, Ctrl and a letter reach the program, by the place of the key.
- The menu of the right click, with its Reload and Print, opens only in a terminal, in a text field and, on Linux, on
  selected text.

### Updating on Linux

- The service that keeps your terminals goes on running through an update, and this version changes it: with terminals
  open, Kyra tells you that the running service is of another version, and restarting it closes them.

### Fixes on Linux

- A key of the menu held down, such as Ctrl+T, acts once: it no longer opens one terminal after another. Ctrl+V held
  goes on pasting.
- The review of changes no longer leaves out for a moment a binary file that changed while the list was being made.

### Kyra on Windows 11

- Each release carries an installer for Windows 11 on Intel and AMD, for your account alone: it asks for no
  administrator. It is not signed, so Windows warns you when you open it: the README says what the warning is and how to
  check the download.
- Your terminals keep running when the app closes, with Git Bash or PowerShell, as you choose in Settings. Each lane
  shows the agent in its terminal and follows the folder you are in.
- If Git Bash is missing, Kyra offers to install it.
- A web address a terminal shows opens in the browser with Ctrl+click.
- Not on Windows yet: the review of changes, the documents beside it, and updating from inside the app. Kyra tells you
  of a new version and opens its page: you download the installer and run it. It says first that it closes Kyra and
  every open terminal.
- Removing Kyra leaves what it kept, in `%LOCALAPPDATA%\Kyra`, and says so.

## 0.8.0

### Test versions

- Settings, Updates, can include test versions: what is still being tried, before it is finished. It is off unless you
  turn it on, and they may fail.
- With it on, Kyra tells you of the newest one. On a Kyra installed from its `.deb`, "Download" opens its page. On a Mac
  Kyra only says there is one: it does not install them.
- The final version is offered over the ones that tried it. If you turn the choice off, you keep the version you have
  until a newer one is published.

## 0.7.1

- Ctrl+C stops a program that prints without pause. While the terminal said "Restoring…", which such a program can keep
  up for as long as it runs, the key was lost.
- Moving the trackpad or the wheel sideways, or the wheel with Shift, reaches a program that follows the mouse.
- The newest emojis, as 🫡, take the two cells the shell counts for them, and no longer overlap what comes next.

## 0.7.0

This version is about Linux. On macOS nothing changes in how Kyra works.

### Kyra on Ubuntu

- Each release carries a `.deb` for Ubuntu 24.04 or later, one for Intel and AMD and another for ARM. The README says how
  to install it and how to remove it.
- On a Kyra installed from its `.deb`, the notice of a new version has "Download", which opens the page of that release.
  Your terminals stay open while you install it.

### Fixed on Linux

- A letter with an accent, or `ñ`, reaches the terminal once, however fast you type. With Ubuntu's input method the
  letters before it were typed again.
- The key pressed right after a letter written with AltGr, as Enter after `€`, reaches the terminal.
- After a click on the lane on screen, what you type goes to its terminal.
- Ctrl+Shift+, opens Settings.
- The menu bar and its menus are dark, as the rest of Kyra, and the desktop no longer shows through the bar.
- "About" says the version.

## 0.6.0

### Kyra knows when there is no internet

- Without an internet connection for three seconds, a notice says so and stays. When the connection is back, another one
  in green says it and goes by itself. A Wi-Fi that is connected to a router with no internet is not told.

### A new version is found sooner

- Kyra looks for a new version when it opens, when the connection comes back and when you return to its window, at most
  once an hour. Before, it looked when it opened and once a day.
- Enter no longer closes the notice of a new version, which may come up while you type. "Later" and Esc do.
- That notice does not open over an update under way.

### Notices

- A notice that stays until you close it is no longer the first to go when several come together.

## 0.5.0

### A document, straight from the terminal

- Cmd+click on the path of a Markdown file in a terminal (Ctrl+click on Linux) opens it rendered, with the terminal
  below. It can be in any folder of the computer, inside a repository or not. A path is a link only when the file exists.
- Cmd+D (Ctrl+Shift+D on Linux) hides the document and shows it again where you left it.
- While it is on screen, it follows what is written in the file. A link in it to another Markdown file opens that one.
- A document of another repository says which one it is from.

### Documents without marks

- Documents no longer show in color what changed in them: they are read as a guide, not reviewed as code. Code keeps its
  colors, and the dot of a document that changed since you last opened it stays.

## 0.4.0

### An update that ends when you say

- Each step of an update stays on screen long enough to be read, signing included.
- With the new version ready, Kyra says that it will restart in ten seconds and how many terminals that closes, with
  "Restart now" and "Later". While something runs in a lane, or an agent works, nothing is counted: it waits for you.
- After "Later", the mark under the lanes says that the version is ready and brings the restart back. If you close Kyra
  first, the next time you open it the new version is the one that opens, with no question. Your terminals close then,
  with whatever runs in them.
- An agent that worked after it saved what it learned is asked again before a restart from Kyra.

### Lanes that open again

- Every update restarts the session service, so nothing goes on running from the version that was replaced.
- The terminals that were open are opened again in the folders they were in, instead of staying in gray. What ran in
  them ends and is not run again: a lane that was opened to run a program comes back as a terminal in its folder.

### Safer to leave for later

- A version that waits is checked again before it is put in place: it must be the very one Kyra signed. One that cannot
  be put in place is tried once, and Kyra opens as it was and says so.

An update is carried out by the version you have, so the one that brings you to 0.4.0 does not pause yet: it restarts as
soon as it is installed. Your terminals are already opened again after it.

## 0.3.2

- Before an update, every agent Kyra recognizes in your lanes is asked to save what it learned. Until now only the one
  in the lane on screen could be asked: the others left the window stuck at "Saving what was learned", flickering.
- While they save, and while the update goes on, Kyra stays free to use: a card in the corner says how each agent and
  each step is going. Hidden, it comes back when it needs you and when the install starts.
- An agent that could not be asked is named, tried again, and no longer holds the update: you can go on without it.
- An update you did not complete keeps what it downloaded, also when Kyra closes. The next "Update" to that version
  checks the package again and uses it; it is downloaded again only when it does not pass the check.
- Settings is ordered in three tabs, Appearance, Quitting and Updates, with names and choices aligned. The mark of an
  available version opens it at Updates.

An update is carried out by the version you have, so the one that brings you to 0.3.2 still goes the earlier way. Before
you press "Update", let the agents in the other lanes save and quit them, and leave one at most, in the lane on screen.

## 0.3.1

Nothing changes in how Kyra looks or works. The part that talks to connectors, which Roshi-Dot uses too, lets the app
that holds it call a connector for itself; agents cannot.

## 0.3.0

### Kyra updates itself

- Kyra asks for its latest release when it opens and once a day while it stays open. When there is a newer one, a
  notice shows both versions and what each version in between brought. Closing it decides nothing: the version stays
  named under the lanes and in Settings, where the check can be turned off or asked for.
- On a Mac with Apple Silicon, the notice of a new version has an "Update" button. Kyra downloads the version, checks
  that it is the one the project published, signs it for this Mac and installs it, and shows those four steps as they
  go. Hiding the progress leaves a notice that brings it back; the update goes on.
- Before it installs, Kyra looks at the agents in your lanes. While some are working, you choose to wait for them or
  to stop them. Then each agent Kyra recognizes is asked to save what it learned, and the install starts once they
  have. The request they get can be rewritten in Settings.
- The new version is signed with the identity the installed Kyra was signed with. A Kyra that was signed for this Mac
  only gets an identity of its own, kept in a keychain of Kyra's, so macOS does not ask again for the permissions you
  already gave.
- An update keeps your terminals and your preferences. If the new version does not open
  within a minute, the earlier one and its state are put back, and Kyra says once that the update was undone and why.
- An update that fails says which step ended and why, and that Kyra is as it was. "Update" starts over. "Report this
  failure" opens a new issue of the repository in your browser, already written, for you to read and send: Kyra sends
  nothing by itself, and your user name is left out of it.
- On Linux, and on a Mac with an Intel processor, Kyra still tells you about a new version and says that it cannot
  install it by itself.

### Links in a terminal

- A web address in a terminal opens in your browser with Cmd+click, or Ctrl+click on Linux. So does a link a program
  prints with its own text, such as the ones an agent shows.

### The session service

- The session service says its version, and Kyra tells you when the one that is running is of another version than
  the app, and can restart it. A new version that restarts the service says so before you update.

### Releases

- Each release carries the app, its signature with the project's key and an `update.json` with the version and its
  notes. A release Kyra would refuse to read is not published.

## 0.2.9

### Approvals, in the MCP proxy

- An approval now carries the whole call, one field for each argument: its name, its whole value, what kind of value
  it is, its size and whether a secret is hidden in it. Long ones, over 600 characters, arrive folded, and an app can
  hold back "Allow" until you have opened them.
- The short text of 600 characters is gone. A program that showed it shows the fields instead.
- A secret is masked in all of it, however far into a value it is.
- Two argument names that mask to the same text are both shown, the second as `•••• (2)`. One of them used to be lost.
- A call whose arguments take more than 65,536 bytes is refused without asking, since nobody could see all of it.
  Each argument counts 96 bytes besides its own, so a call of thousands of tiny arguments is refused as well.
  Tools that only read are not affected.

### Pairing, in the MCP proxy

- A pairing nobody answered is no longer kept as a refusal. The program does not keep asking on its own: it asks again
  once the app can ask, when it is told to look for its tools again. No need to reconnect it. Programs already paired
  are not told anything. A refusal of yours is kept as before.
- The programs still waiting for your answer are kept, so the app can show them as pending until you decide.
- A program the app can identify asks once at a time, however many connections it has open.

## 0.2.8

### Addresses and variables, in the MCP proxy

- A key written after the `?` of a server's address is now kept with the other secrets, not in the settings file, and an
  error no longer repeats the address. Addresses already saved are converted the next time the proxy starts.
- A connection that fails still says why: the HTTP status, a server that could not be reached or took too long, too
  many redirects, an answer that is not MCP, or the server's own refusal.
- An address with a user name or password is refused: use a header. So are the variables `DYLD_INSERT_LIBRARIES`,
  `LD_PRELOAD` and `LD_AUDIT`, which put other code into a program. A connector already saved with one of these is kept,
  not used, and shown as a problem.
- A saved list of a server's tools that cannot be trusted is still not used, but it is no longer shown as a problem
  right away: the server can be asked again first, and only a failure is shown.
- Secrets of 8 characters or more that a server repeats in a tool's result or error are now shown to the agent as
  `••••`, the token of a `Bearer` or `Basic` header too. A shorter one, or one the server disguises (encoded, split),
  can still pass. It is also caught without the blanks around it, escaped as JSON writes it, and, for a key of several
  lines, line by line.
- The same goes for what a server says when its tools cannot be listed, when it refuses to start and when a sign-in
  fails: neither the problem shown nor the error repeats those secrets.
- In approvals, a short value after the `?` of an address is no longer masked on its own, so ordinary text is not
  covered up; the whole of what follows the `?` still is.
- A secret a server repeats in the description of its tools is now shown to the agent as `••••` too, and is no longer
  written to disk with the list of tools. A tool whose name holds a secret is left out and shown as a problem.
- Removing a connector while it signed in could leave that sign-in to the next connector of the same name. It now ends
  with an error and nothing is stored.
- A connector brought in from somewhere else can now wait for you: nothing of it runs, connects or reaches an agent
  until you have been shown what it would run and said yes, and a yes does not count if it changed meanwhile.
- A connector added to the proxy always starts as read only, whatever it came with.
- A tool stops running without asking when its server changes its description, what it takes or how it describes
  itself, and the question can show what it was and what it is now.
- What a server calls read only is now only a suggestion: a newly added connector runs nothing on its own until you
  have accepted its tools, one by one or several at once. What already ran without asking goes on doing so, until it
  changes.
- An earlier version of the proxy does not read the settings once they record what you accepted: it sets them aside and
  starts with no connectors.
- A server that says its tools changed is listed again, at most once a minute, and so is one that a call starts.
  A server that is stopped is not started for it. If the listing fails, its accepted tools ask until one succeeds.
- Every failure the proxy tells of now also has a kind, so a program that uses it can say it in its own words without
  reading the text.
- A program can bring over a connector you already had after the proxy has started, and it is treated as one found at
  the start: what its server calls read only is offered again, and asks before it runs.
- A program that uses the proxy can hold back the start of local servers for a moment, so that none of them gets hold
  of a connection that program is still setting up.
- A server that rejects a key or a sign-in is now told as refused credentials, not as a server that cannot be reached or
  that stopped. A secret store that fails during a sign-in is told as such.
- A connector from before that was still waiting for your yes keeps waiting.
- The proxy's documentation now says what one of its libraries writes to logs, which can include secrets, and that a
  program using the proxy must drop those logs.
- Kyra does not use the proxy yet, so nothing changes in what you see.

## 0.2.7

### The last letter of a row, whole

- In the terminal, the last letter of a full row no longer loses its right side.

## 0.2.6

### A terminal scrollbar that stays out of the way

- The terminal's scrollbar no longer hides the last letters of a full row, and the white strip that showed at the
  right edge on a Mac set to always show scroll bars is gone. The scrollbar is now thin and in the terminal's own
  colours, and it stays visible through a translucent window.
- Selected text in the terminal shows in Kyra's violet.

### Settings that can grow, for the MCP proxy

- The MCP proxy keeps its settings in a new format that later versions can add to, signed over exactly what is stored.
  A settings file from before is converted the first time a change is saved. Kyra does not use the proxy yet, so
  nothing changes in what you see.

## 0.2.5

### A safer MCP proxy

- The MCP proxy, the internal piece that will let your agents reach your MCP connectors, is harder to trick: a call
  you approve after the program gave it up no longer runs, signing in only opens web addresses, and the tool lists it
  keeps on disk are signed, so a list changed behind your back is not used. Kyra does not use the proxy yet, so
  nothing changes in what you see.

## 0.2.4

### Groundwork for connecting your tools

- A new internal piece, the MCP proxy, prepares Kyra to offer your agents one place to reach your MCP connectors (local
  programs and remote services, with sign-in), with your approval on every call that is not read-only. Kyra does not
  use it yet, so nothing changes in what you see.

## 0.2.3

### Other programs can open a lane

- `kyra-sessiond open` opens a lane in a folder, with a name and a command, for another program of yours (see
  `docs/lane-entry.md`). It appears in the list of lanes with that name.
- Dialogs stay solid at any opacity of the window, so the terminal behind never shows through their text.
- The list of files of the documents and code pane stays solid at any opacity of the window.

## 0.2.2

### The whole interface in your language

- Everything Kyra shows is in English or Spanish now: the lanes, the terminals, the review of the code, the
  documents, the evidence of the tests, the dialogs, the notices and the native menu.
- The cards of an issue (a SOL) use four colors instead of two, to tell apart up to four repositories.
- A state of an agent that Kyra does not know yet is shown as it comes, instead of breaking the list of lanes.

## 0.2.1

### English and Spanish

- Choose the language in Settings: English, Spanish, or the one of the system.
- Settings, this list of changes and the changelog are in both languages.

## 0.2.0

### Review what your agents change, beside their terminal

- Every lane has its review from the start: the branch's changes next to the terminal, the file you open, and the
  files changed since you read them. **Cmd+D** hides or shows it.
- Mark the whole review as read with one button; later changes show up again on their own.
- The review says how many files changed and whether the branch is already in `main`.
- When the agent creates a worktree, the review follows it. You can also pick which checkout a lane reviews.

### Documents next to the code

- The lane's decision document is shown beside its changes, with diagrams, tables and images drawn as they should be.
- The documentation versioned in the repository is in a tree, over the document, beside it or in the left column.
- Follow an issue (a SOL) from its document to its code in every repository it touches, and see the captures and
  videos its end-to-end tests left.
- Big documents open at once: what is on screen first, the rest in the background.

### Lanes

- Each lane says whether its agent is working, finished or needs you, with the agent's mark (Claude, Codex).
- Icons say what each lane shows, or a line of them, as chosen in Settings.
- The lane on screen is in bold; a click on it brings you back to its terminal.
- Kyra tells you when the work is happening in another repository, and you can review it from the same lane.
- Terminals the session service lost come back as grey, read-only lanes.

### Settings and the window

- A Settings dialog: review layout, where the tree of documents goes, what each lane shows, and the quit questions.
- A window opacity from 30% to 100% that lets the desktop show through a glass effect, behind the terminal too.

### Linux

- Kyra builds and runs on Linux, with an Arch package. Shortcuts use Ctrl+Shift there, so the terminal keeps its keys.

## 0.1.0

The foundation: terminals for coding agents that survive closing the window.

- A session service keeps every terminal running when Kyra quits, and Kyra reattaches to them when it opens.
- Lanes on the left, one per terminal, with its folder, git branch and worktree, and the program in front.
- A folder field with suggestions to open a terminal anywhere (**Cmd+T**).
- Quitting asks first, and can stop the agents to free memory.
