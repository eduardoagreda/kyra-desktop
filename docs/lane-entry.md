# Opening a lane from another program

Another program run by the same user can open a Kyra lane by running the session service's binary. This is
the only supported way: the socket the app talks to is private and may change in any release.

The binary sits next to the app: `/Applications/Kyra.app/Contents/MacOS/kyra-sessiond`.

## Is the entry there?

```sh
kyra-sessiond entry
```

prints one JSON line and exits 0:

```json
{"entry":1}
```

`entry` is the version of this contract. A new field keeps the number; a changed or removed one raises it.
A Kyra older than 0.2.3 has no entry: the command exits non-zero and prints a usage error on stderr.

## Open a lane

```sh
kyra-sessiond open --cwd <absolute folder> [--title <text>] -- <command> [args...]
```

- `--cwd` is required and must be an existing folder, given as an absolute path.
- `--title` names the lane in Kyra's lane list; without it the lane is named after its folder.
- Everything after `--` is the command, run as is (no shell). To run through the user's shell, pass it
  yourself, for example `-- /bin/zsh -lc 'exec claude "$1"' kyra-entry "work SOL-1234"`.

The lane starts at 80×24 with `TERM=xterm-256color` and `COLORTERM=truecolor`; Kyra resizes it when shown.
When no session service listens (no socket, or the connection is refused), `open` starts one, as the app
would, and waits up to 5 seconds for it. Any other connection error is reported at once as `unreachable`.
A lane opened this way appears in Kyra within a few seconds, or as soon as Kyra opens.

### Results

On success, exit 0 and one line:

```json
{"entry":1,"id":"<session id>"}
```

A session service started before Kyra 0.2.3 opens the lane but drops its title. `open` then still succeeds and
adds a warning; the title shows once the session service restarts with a newer Kyra:

```json
{"entry":1,"id":"<session id>","warning":"title_ignored"}
```

When the session service refuses or cannot be reached, exit 1 and one line:

```json
{"entry":1,"error":{"code":"bad_cwd","message":"Folder not found: /no/such/folder"}}
```

| `code` | Meaning |
|---|---|
| `bad_cwd` | The folder is relative, missing, or not a folder. |
| `spawn_failed` | The command could not be started. |
| `unreachable` | The request was never sent: no session service answered, none could be started, or the socket refused this user. |
| `no_reply` | The request was sent but no answer came within 10 seconds. The lane may have been opened. |
| `unexpected` | The session service answered something this version does not know. |

Wrong arguments exit 2, print the usage on stderr and nothing on stdout.
