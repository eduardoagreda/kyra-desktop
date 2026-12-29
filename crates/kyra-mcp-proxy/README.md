# kyra-mcp-proxy

A generic MCP proxy. One MCP endpoint sits in front of many local and remote
MCP servers ("connectors"), names their tools `<connector>__<tool>`, and gates
which tools a client may see and call.

## What a program supplies

A program embeds the crate by building a `Host`:

- `secrets`: a `Secrets` store (`get`, `put`, `delete`).
- `approver`: an `Approver` that asks the person to allow a tool call or to
  pair a connecting program.
- `browser`: a function that opens a URL in the person's browser.
- `dir`: the directory where the proxy keeps its files.
- `extra`: optional `Extra` tools the host adds next to the connectors' own.
- `name_limit`: the longest qualified tool name the host's client accepts.
- `app_name`: the name shown in "Open {app_name} to approve this."

## Pairing

Only programs the person allowed use the proxy. A client connects with a
`ClientIdentity`: its name and the `Proof` of who it is.

- `Proof::Host` is the host itself and needs no pairing.
- A program in the settings' `paired` list with the same proof passes,
  whatever name it gives: a program that only copies a paired one's name
  does not. A signed program's proof (`Proof::Signed`) is its designated
  requirement, naming the program as well as its team, so pairing one
  program never pairs another of the same team; the host derives it.
- Any other program, on its connection's first `list_tools` or
  `call_tool`, waits for `Approver::pairing`, asked once per connection
  until it is answered:
  - `Allow` (or `AllowReadOnly`) adds it to `paired` in the signed settings.
    A pairing that cannot be saved lets that connection through, with any
    other of the same proof that was waiting for the answer, and is
    among `Proxy::problems` as `(program name, reason)`, kept by the
    program's proof; `Proxy::unsaved_pairings()` gives those programs'
    identities, proof included. The next connection asks again, and a
    pairing saved then, a refusal, or `Proxy::unpair` of that proof (or of
    the same unsigned program) clears the problem.
  - `Refuse`: the connection lists no tools, and its calls answer
    "<name> is not paired with {app_name}."
  - `Unavailable`, nobody answered (there was nobody to ask, or the question
    expired or was withdrawn): the connection lists no tools, and its calls
    answer "Open {app_name} to pair <name>.". Nothing is saved. The
    connection does not ask again by itself: its later requests get that
    answer without reaching the host, until the host calls
    `Proxy::someone_can_be_asked()`; its first request after that asks. A new
    connection asks on its first request.

`Unavailable` and `Refuse` differ: answer `Refuse` only for the person's own
no. A closed app answers `Unavailable` at once, showing nothing.

`Proxy::unanswered_pairings()` gives the programs left without an answer:
those with an open connection waiting, not paired now, each once, in the
order they were first left. The host shows them as pending for as long as
they are listed, and calls `Proxy::someone_can_be_asked()` when the person
opens one or the app can ask again (such as when it connects): the connections
waiting to be paired are told to list their tools again, and ask then. No
other client is told, since nothing changed for it.
There is no event for the list: the host reads it when it answers
`Unavailable` and when it shows its screen. A connection is listed once that
answer has reached the proxy, so a read made while answering does not have it
yet.

A verified program (signed or unsigned) has one pairing question at a time:
its connections that are waiting share it and its answer. For an unsigned
program that is one per path and file hash. An unverified one is asked for
each connection, so a host that queues those questions de-duplicates them by
program.

An unsigned program (`Proof::Unsigned`) is paired by its path and file
hash: once the file changes it is asked again, and allowing it replaces the
pairing of the old file.

A program the host cannot identify reliably, such as a script run by an
interpreter (node, python, sh), connects with `Proof::Unverified { detail }`,
`detail` being what the host knows of it ("node /path/to/script.js"), never a
secret. It is never remembered: `Approver::pairing` is asked on every new
connection (once per connection, and the host can tell this case by the
proof, to say it is asked every time); `Allow` lets only that connection
through and saves nothing, a refusal is not remembered either, and no other
proof, an unverified one included, ever matches it. Unpairing one changes
nothing.

## Settings

The connectors, their modes and marks, and the paired programs are kept in
`connectors.json`, readable by its owner only, with no secret value in it. Its
first line is a signature, made with a key kept in `Secrets`, over the exact
bytes that follow: a JSON object holding the version `v` and the `settings`.

A file that is not used is renamed to `connectors.json.set-aside-<time>` and
the proxy starts with no connectors, which can be added again. That is a file
that does not verify, one a newer version wrote, or one with a field this
version does not know. A save looks at the file again, and sets such a file
aside before writing. Two set-aside copies are kept: the one just made and,
of the others, the latest stamped no later than now (or, when all are stamped
ahead, the latest).

A remote address's query is a secret (see Remote connectors), and a connector
that had one is marked `query_secret`; only its file holds that field, so an
older version sets such a file aside as a newer one.

The accepted tools are in a connector's `accepted`. Only its file holds that
field, so an older version sets a file that has one aside as a newer one, and
starts with no connectors.

A connector that waits for the person (see Connectors that wait) is marked
`unconfirmed`. Only its file holds that field, so a file with none is as before
and an older version reads it. An older version sets a file with a waiting
connector aside as a newer one: it starts with no connectors and never runs
the waiting one.

A stored address that still has a query, from before, is converted when the
proxy starts: the query goes to `Secrets` first and the settings are saved
second. If either fails, the connector stays as it was, keeps working, is among
`Proxy::problems`, and is tried again at the next start.

A file of version 1 is read and left as it is until a change is saved, or
until the proxy starts and finds a connector with no list to take a baseline
from, which it records at once (see What runs without asking). That
save keeps the old file as `connectors.json.v1` and writes version 2; the
change saved after it deletes the copy. A file with a query in an address is
converted without a copy, which would hold the query in plain text. If the copy or the new file cannot be
written, both are tried once more; failing again, the change is not made and
`connectors.json` is not changed. The secrets and the stored tool list that an
`add` had deleted under the new connector's name are put back; one that cannot
be put back stays missing, and no connector is using it.

## Stored tool lists

Listings come from the tool lists each connector last reported, kept under
`tools/` and read through `Proxy::catalog()`. Whether a tool asks the person
first is read from them, so each file is signed with the key that signs the
settings, for its own connector. A list that does not verify (changed on
disk, copied from another connector, or stored before lists were signed) is
never used: the connector lists no tools and its calls are refused. Its server
is asked again once, when the host calls `Proxy::check_unverified_lists` or
the next time a client lists tools, and again if a list stored after that does
not verify either, though no sooner than a minute after it was last asked. It
is told among `Proxy::problems` only if that fails, with the reason, until a
later listing succeeds. `Proxy::refresh_tools` asks at any time.

One limit: a list that stops verifying a second time within that minute leaves
the connector with no tools, and nothing among `Proxy::problems`, until the
minute ends and its server is asked again.

A connector's tools are also listed again while the proxy runs, when its
server says they changed (`notifications/tools/list_changed`) and when a call
starts its server, which said nothing while it was stopped. At most one such
listing a minute is made for a connector, and what is said meanwhile is listed
at the end of that minute. It asks only a server that is running: it never
starts one, nor keeps an idle one from stopping. A listing that fails changes
nothing stored and is tried once more a minute later. Until a listing of that
connector succeeds, it is among `Proxy::problems` and its accepted tools ask
before they run; a restart of the proxy forgets this. A listing that changes
nothing a client is offered tells no client, and a
waiting connector is never listed. The list is masked and compared like any
other, so an accepted tool that changed asks from then on; the call that
started the server is judged by the list stored before it.

One limit: what a server changes within the minute after a listing is seen at
the end of that minute, so for up to that long an accepted tool can still run
as the server now has it. The same holds while a listing is being asked for.

## Managing connectors

Only the host app changes the settings, when the person asks; no MCP tool
does. Each change is saved in the signed settings file before it is used,
one at a time:

- `Proxy::settings()` returns a copy of the settings in use.
- `Proxy::add(connector, secrets)` adds a connector and stores each
  `(name, value)` secret under `connector/<name>/<secret>`: a local
  connector's secret variables, or a remote one's `header`. The query of a
  remote address is taken out of it and stored as `query`. A connector
  that is not valid or not new, or a secret it does not use, stores
  nothing. Whatever an earlier connector by the same name left in the
  secrets is deleted first: a secret given no value is not set, and an
  OAuth connector needs signing in. A connector usable without signing in
  has its tools listed once; a listing that fails is among
  `Proxy::problems`, and one the connector was removed during keeps nothing.
  Two things are refused: an address with a user name or password ("use a
  header"), and the variables that put other code into a program,
  `DYLD_INSERT_LIBRARIES`, `LD_PRELOAD` and `LD_AUDIT`. The connector is
  always stored read only with no marks and nothing accepted, whatever it was
  handed in with.
- `Proxy::add_from_before(connector, secrets)` adds one the person already
  had elsewhere: see What runs without asking. Its error is `Kinded`.
- `Proxy::add_waiting(connector, secrets)`, `Proxy::review(name)` and
  `Proxy::confirm(name, fingerprint)`: see Connectors that wait.
- `Proxy::remove(name)` deletes the connector, every secret it may hold
  (secret variables, a header, OAuth credentials, an address's query), its stored tool list and
  its problems, and stops its server once no call uses it. An error means
  the connector was not removed, or, once the removal was saved, that a
  secret could not be deleted (named, never its value); a stored tool list
  that could not be deleted is among `Proxy::problems`.
- A connector removed, or added again by its name, is another one. A sign-in
  begun for the first ends with an error and stores nothing, and a connection
  of the first that retries or renews its sign-in neither reads nor writes the
  secrets of the second.
- `Proxy::tools(name)` and `Proxy::decide(name, choices)`: see Deciding about
  tools.
- `Proxy::set_mode(name, mode)` sets which tools are offered.
- `Proxy::refresh_tools(name)` asks the server for its tools now, starting it
  if needed, stores them and returns how many there are.
- `Proxy::unmark(name, tool)` takes a read-only mark or acceptance off (a
  connector that waits has none and says it waits): the
  tool asks again.
- `Proxy::unpair(proof)` forgets a paired program, or one whose pairing
  could not be saved: its connections, open ones included, ask to pair
  again. Unpairing a program that is neither changes nothing.

A change that cannot be saved is an error and changes nothing. Once a change
is saved it is not an error; anything left over that could not be cleared
is among `Proxy::problems`.

A connector stored before those two refusals existed, and that one of them
covers, is kept in the file but not used: it lists no tools, starts and
contacts nothing, its calls answer the rule it breaks, and `Proxy::state` and
`Proxy::problems` name that rule. Removing it settles it, and it can then be
added again without what is refused. The other connectors are not affected.

## Kinds of failure

A host that says failures in its own words reads their kind, not their text:
the texts may be reworded, the kinds stay. Each of these adds to a function
that keeps working as before:

- `Proxy::problems_with_kinds()`: the same problems in the same order, each a
  `Problem` with its `connector`, `reason` and `kind`, and `after_sign_in` for
  a listing that failed once a sign-in had succeeded.
- `Proxy::state_kind(name)`: the kind of what `Proxy::state` says keeps a
  connector from being used; none for one that is ready or waits.
- `add_kinded`, `add_waiting_kinded`, `confirm_kinded`, `sign_in_kinded` and
  `refresh_tools_kinded`: the error as `Kinded`, its `error` and its `kind`.

A settings file that was set aside is not among them: `Proxy::start` answers
`Loaded::SetAside`. `ProblemKind` is `non_exhaustive`:

| `ProblemKind` | When |
| --- | --- |
| `NoSuchConnector` | there is no connector by that name |
| `Waiting` | it waits for the person to confirm it |
| `NotAllowed` | it breaks a rule, so it is not added or used |
| `Invalid` | what was asked does not fit: a name or definition, a secret it does not use, a confirmation or sign-in it takes none of |
| `ConnectorChanged` | it was removed, added again or changed, meanwhile or since it was shown |
| `NeedsSignIn` | it signs in with OAuth and has no credentials |
| `SignInFailed` | the sign-in did not finish, for none of the reasons told apart |
| `TokenExchangeFailed` | the server answered the exchange of the sign-in code, but not with a token |
| `BrowserNotOpened` | the person's browser could not be opened to sign in |
| `SignInTimedOut` | the person did not finish signing in at the browser in the time allowed |
| `CredentialsRefused` | the server refused what it was sent (HTTP 401 or 403, when a session starts or later) or the sign-in, or asks for credentials there are none of |
| `SecretMissing` | a secret it needs is not set, or cannot be sent |
| `SecretStore` | the secret store failed |
| `ServerDidNotStart` | a local server's program could not be run |
| `ServerDidNotAnswer` | the server did not answer in time |
| `ServerUnreachable` | a remote server: not reached, any other HTTP status, or a redirect not followed |
| `NotMcp` | what answered did not speak MCP, a local program that exits without speaking included |
| `SessionRefused` | the server answered the start of a session with an error |
| `ServerStopped` | the server stopped, or the connection broke, during a request |
| `ListingFailed` | the server answered the listing with an error |
| `ListNotVerified` | the stored list did not verify and the server could not be asked again |
| `ListUnreadable` | a stored list cannot be read, parsed or masked |
| `ToolsNotRelisted` | the server said its tools changed, or was started again, and they are not listed yet |
| `ToolLeftOut` | a tool is left out of the listing |
| `NotSaved` | settings, a tool list, what was accepted or a pairing could not be saved |
| `LeftBehind` | something of a removed or changed connector could not be cleared |

A sign-in's kind has two limits. The library that speaks the protocol keeps some failures only as text, so a
registration or an exchange of the code is told apart by that library's own words, never the server's. And it gives up
on a request after 30 seconds: with a `start_timeout` above that, a server that does not answer a sign-in is told as
`ServerUnreachable`.

## Deciding about tools

A person can decide about a connector's tools before any is called, all at
once or one by one. `tools(name)` gives each stored tool as a `ConnectorTool`:

- `tool`, with the connector's secrets masked;
- `suggestion`: `Reads`, `Writes` or `Destructive`, which is what its server
  says of it and never a decision;
- `standing`: what the person decided, against the tool as it is now:
  `NotAccepted`, `Accepted`, or `Changed` when what was accepted is not this
  tool any more. `Changed` holds a `ToolChange`, the tool `before` (as it was
  accepted) and `after` (as it is stored), each with its name, description,
  input schema and annotations; none when the accepted version is not at hand,
  as for a mark that had no stored list to be tied to;
- `fingerprint`, which stands for its description, input schema and
  annotations, whatever the order of their keys. A secret's value is no part
  of it.

`decide(name, choices)` takes several decisions, each a `Choice` of a tool, the
`fingerprint` that was shown and whether it is accepted as read only. All are
taken or none: a tool that changed since it was shown, one the connector does
not have, a destructive one accepted as read only, or a save that fails leaves
every decision as it was. "Select all" is the host's to build; it cannot reach
a destructive tool. A connector that waits for the person has no tools to
show: ask after `confirm`, once they are listed.

The decisions are kept in the signed settings, each tool's name with the
accepted fingerprint. The accepted version of each is kept under `accepted/`,
masked like any listing, and read only to show a change; one altered on disk
does not match its fingerprint and is not shown. `add`, `add_waiting` and `confirm` never carry one in
from outside, and `remove` takes them away.
`Catalog::fingerprints(name)` reads the stored fingerprints as lightly as
`brief`, so a host at rest can compare them with `Connector::accepted`.

## Connectors that wait

`add` is for what the person typed themselves: it runs at once. A connector a
host got from elsewhere, such as another program's settings file, goes to
`add_waiting`. It takes the same things, refuses for the same reasons and
stores the same way, the secrets included, but the connector waits:
`Proxy::state` answers `ConnectorState::Waiting`, nothing of it is run,
connected to or signed in, no client is listed its tools or can call one, and
this holds across restarts. `refresh_tools` and `sign_in` refuse it.

To let the person decide, a host shows them `review(name)`, a `Review`:

- `kind`: for a local connector, the `command`, every one of the `args` and
  every variable with its plain value or the fact that it is a secret one
  (`EnvValue`), and `changes_what_is_loaded`; for a remote one, the `address`
  without its query, `has_query`, and how it signs in (`auth`).
- `secrets_set`: the names of the secrets stored for it.
- `fingerprint`.

No secret value is in it. Arguments and plain variables are shown in full: a
token among them is for the person to notice.

`confirm(name, fingerprint)` is their yes. The fingerprint stands for the whole
definition and every stored secret, value included (as a keyed digest), so a
yes is refused, and the connector stays waiting, if anything changed since:
review it again. A yes that cannot be saved also leaves it waiting, with
nothing run. Once saved it is like any other connector, and its tools are
listed once. `remove(name)` is their no: it deletes the connector and its
secrets.

## Approvals

A client's call reaches its connector's server only through the gate; the
host's own do not pass it (see Calls of the host):

1. A program that is not paired gets the error its pairing answered.
2. One of the host's `extra` tools goes to `Extra::call`.
3. A tool that is unknown, or that the connector's mode does not offer,
   answers "<name> is not available".
4. A tool that reads runs: one the person accepted as read only, still the
   tool they accepted, and not declared destructive. That its server declares
   it read only is a suggestion and never enough (see What runs without
   asking).
5. Any other tool waits for `Approver::tool`, which gets the client's name,
   the connector, the tool, the arguments, whether the tool can be marked, and
   its `standing`. For one that changed since it was accepted the host shows
   the `before` and `after` of `Standing::Changed`, where the person can
   confirm in one step (`AllowReadOnly`) that it still only reads.

   The approval carries the whole call in `fields`, one `Field` for each
   argument. They come in the order the arguments map iterates: by name. A
   program that turns on serde_json's `preserve_order` feature gets the order
   the agent wrote. Each `Field` has:

   - `name`: the argument's name, masked.
   - `value`: the whole value, masked.
   - `kind`: `Text`, `Number`, `Flag` (yes or no), `Nothing` (`null`), `List`
     or `Group` (an object), read from the masked value: a number that was
     masked is a `Text`.
   - `size`: the characters of a text, the items of a list or the entries of
     an object; for a number, a yes/no or nothing, the characters of its JSON
     text.
   - `bytes`: what the field takes to travel, the bytes of the name written
     as JSON plus those of the value written as compact JSON.
   - `masked`: whether masking changed the name or anything in the value.
   - `folded`: whether the content is more than 600 characters
     (`FOLD_CHARS`). A text counts its characters; a list or an object those
     of its compact JSON, with no indentation.

   A host does not offer `Allow` or `AllowReadOnly` while a folded field has
   not been opened. The proxy cannot check it: it cannot know what was seen.

   In the fields, every value of the connector's secrets (secret variables, a
   header's value, OAuth tokens, an address's query) is shown as `••••`
   wherever it occurs, however short; one parameter's value of the query is
   masked on its own only when it has 8 characters or more. Everything is
   masked before anything is measured, and two names that mask to the same
   text are both kept, the second as `•••• (2)`.

   A call whose fields add up to more than `APPROVAL_BYTES` (65,536 bytes) is
   not asked. Each field counts its `bytes` and `FIELD_BYTES` (96) more, for
   the kind, sizes and marks that travel with it, so a call of very many tiny
   arguments is over it too. Such a call is refused: the agent is answered
   "<connector>__<tool> was not asked: its arguments are too large to show,
   and an approval shows at most 65536 bytes.", nothing is marked and nothing
   reaches the server. The answer does not say their size: measured after
   masking, it would tell the agent whether they held a secret. A host that
   carries approvals in frames with a byte limit sizes them for several such
   approvals waiting at once. This ceiling is on calls that ask; a tool that
   reads runs whatever its size.

   `ToolApproval` and `Field` may gain fields: a host's tests build an
   approval with `ToolApproval::new(client, connector, tool, arguments)`, not
   by naming every field. It makes the fields as the proxy would for arguments
   that hold no secret, with no ceiling. The answer:
   - `Allow` runs this call only.
   - `AllowReadOnly` accepts the tool as it was shown as read only in the
     signed settings, then runs it; later calls do not ask until it changes. A
     tool its server declares destructive is never accepted, so this answer
     runs it once, like `Allow`. One that cannot be saved is not kept: the
     call runs, the next one asks again, and the failure is among
     `Proxy::problems`.
   - `Refuse` answers "The person did not allow <connector>__<tool>."
   - `Unavailable` answers "Open {app_name} to approve this."

Nothing is sent to a server before the person allows it, and only if the
connector's mode still offers the tool once the person has answered, and the
stored tool is still the one they were shown: one that changed meanwhile does
not run.

## What runs without asking

Only what the person accepted, as it was when they accepted it. What is
compared is the tool's description, input schema and annotations. A tool that
changed in any of them asks again, and nothing expires with time.

- A connector added now has nothing accepted. In read-only mode, the default,
  it offers no tool until the person accepts some, so a host must bring a way
  to decide: see Deciding about tools.
- Read-only mode offers accepted tools. One that changed since stays offered
  there, so that a call can ask about that tool alone, without touching the
  connector's mode. A tool never accepted is hidden. In read-and-send mode
  every tool is offered and anything not accepted asks.
- A connector from before this record keeps what ran without asking: at the
  first start its marked and declared read-only tools are accepted as stored
  that day.
- One with no list that can be used that day is recorded as pending one
  (`pending` in its settings, saved at once, also over a version 1 file). No
  later list is taken as accepted, however it arrives and however often the
  proxy starts: the declared read-only and marked tools of the next list the
  proxy stores are offered and ask. Allowing one of them accepts that tool
  alone, and `Proxy::decide` accepts what it names. A mark whose tool is in no
  list asks as well. An older version sets a settings file with these fields
  aside.
  If that first save fails, the connector is pending all the same, and
  `Secrets` keeps `connector/<name>/pending baseline` so a restart knows it.
- A record that cannot be saved is not lost: it is taken again at the next
  start, and the proxy stores no new list over the one it came from until it
  is.

A host that brings connectors over from an older installation of its own, and
could not put them in the settings before the proxy started, adds them with
`Proxy::add_from_before`. Each is stored as one found at start with no list:
its mode and marks kept, nothing accepted, and pending. `Proxy::add` is for
what is new to the person, and leaves nothing of it offered in read-only mode
until accepted.

## Calls of the host

`Proxy::call_as_host(connector, tool, arguments)` is for what the program
that embeds the crate needs from a connector itself, with no agent involved.
It ignores the connector's mode, its marks and what was accepted, it does not
look for the tool in the stored list, and it asks nobody.

The rest is as for any call. A connector that waits, is refused or needs a
sign-in answers with why and is not contacted; its secrets are masked in the
answer and in the error; and the call has the same time limit. A call that
failed is not repeated, whatever the tool. Nothing is accepted or marked
because of it; a call that starts its server has the tools listed again, as
any other does.

No MCP client reaches it. Keep it so: never give it a connector, a tool or an
argument that came from a client, which would get an answer the person was
never asked about.

## Secrets in results

Before a connector's result reaches the client, every secret of that connector
that has 8 characters or more is replaced by `••••`: a secret variable, a
header's value, an OAuth access or refresh token (the one before and the one
after a refresh made during the call), the whole query of its address and each
of its parameters' values, as written and as a server reads it. In a header
value of a scheme and a credential (`Bearer <token>`), the credential is masked
on its own too, and for `Basic` so are the `user:password` it encodes and the
password. A JSON-RPC error the server answers, a refusal to start a session
included, is masked the same way, message and data, and the whole query is
masked there whatever its length. Results that are errors are covered too, and
every text in them: text content, embedded text resources, the name, title,
description and address of a resource link, structured content and `_meta`,
keys included. A result with nothing to mask is passed on unchanged. The host's
own `extra` tools are not a connector and are not touched.

The same holds for what a server says when its tools cannot be listed: the
reason kept among `Proxy::problems` and the error of `Proxy::refresh_tools`
are masked from 8 characters, and so is what a sign-in that failed says. A
local server's refusal to start is masked as its error output is (see Local
connectors). If the secrets cannot be read around a listing, what the server
said is withheld.

If the secrets cannot be read before the call, it is not made. If they cannot
be read after it, the result or the error is withheld, and the error says so.
What the secret store's own errors say is shown to the host app
(`Proxy::state`, `Proxy::problems`) and never to a calling client, which sees
`••••` in its place.

Each secret is looked for as it is stored and as a server may write it:

- without the blanks and line ends around it (the 8 characters are counted on
  that);
- escaped inside a JSON string, as when a server puts JSON in a text: with `/`
  as it is or as `\/`, characters beyond ASCII as they are or as `\uXXXX` in
  small or capital digits, and `<`, `>`, `&` as they are or as `\u003c` and the
  like;
- for a secret of several lines, such as a key: also each of its lines of 16
  characters or more on its own, since a server may quote one line or end the
  lines otherwise. The `-----BEGIN` and `-----END` lines are left.

In a `data:…;base64,` address only what really is base64 is left unsearched.

What this does not stop:

- A secret shorter than 8 characters can pass.
- A server that disguises a secret is not stopped: encoded in any other way
  (base64 included, so images, audio, blob resources and base64 `data:`
  addresses are passed on as they are; percent-encoding; JSON inside a JSON
  string, escaped twice; `\uXXXX` for quotes or other ASCII), split into
  pieces, or repeated only in part.

## Secrets in tool listings

A server's tool listing can repeat a secret too, so what a client is given of a
tool (title, description, input and output schemas, annotations, `_meta`) has
the connector's secrets masked as a result does, from 8 characters. A tool
whose name holds one is left out, since a masked name could not be called, and
`Proxy::problems` says so without showing the name.

Masking happens before a list is stored, so the file under `tools/` holds no
secret and listing reads none. The secrets are read before the server is asked
and after; if they cannot be, the new list is not stored. A list stored by an
earlier version is masked, with the secrets as they are now, the first time
`Proxy::check_unverified_lists`, a client's listing or a call reads it, and
stored back; no server is started for it. While its secrets cannot be read,
that connector alone lists no tools and is told as a problem.
`Proxy::problems` reads such a list without changing the file. A list a host
stores itself with `Catalog::store` is treated the same way. An earlier version
of this crate does not trust a masked list and asks the server again.

Two things remain: a secret that changed since an earlier version stored the
list (a renewed OAuth token) is not recognised in it until the tools are listed
again (`Proxy::refresh_tools`), and a tool the person marked as read only
before stays named in the settings.

## Local connectors

A local connector is a program run as an MCP server over stdio, started on
the first call and shared by every client. A start that fails answers the
calling client only "<name> did not start; see the app": a server's error
output may hold secrets the proxy cannot know. The reason, with the last
lines of the server's error output (the connector's secret values shown as
`••••` in both), is among `Proxy::problems` and in `Proxy::state` until a start
works.

A server gets `PATH`, `HOME`, `USER` and `LANG` from the host, then every
variable its connector names. Only `DYLD_INSERT_LIBRARIES`, `LD_PRELOAD` and
`LD_AUDIT` are refused; others, such as `PATH`, `NODE_OPTIONS`, `PYTHONPATH`
or the other `DYLD_*` and `LD_*`, also change what a program loads, and
`settings::changes_what_is_loaded(name)` says so, for a host to point out
before the person agrees. This removes the quiet case only: a command such as
`env` or `sh` can set anything, so the person's look at the whole command is
the protection.

A host that must make descriptors no child process may inherit, and cannot
make them so in one step (on macOS a socket pair is marked close-on-exec only
after it exists), gives the proxy a lock of its own with
`Proxy::set_start_guard`, right after `Proxy::start`. The proxy holds it while
it starts a local connector's program, and at no other time: not while the
server is waited for, and not for a remote connector or a sign-in, which start
no program. The one rule for the host: while it holds the lock it neither calls
the proxy nor awaits anything. A start that finds it held for the whole start
timeout fails ("the host held back program starts"), so a host that breaks the
rule gets a failed start and not a deadlock.

With or without that lock, the crate starts one program at a time, so that no
local server inherits another's pipes. The host's lock covers program starts
only: the sockets the crate opens itself, to remote servers and for the
sign-in's return, are opened without it, and where the system cannot make a
socket close-on-exec in one step, a program the host starts at that instant may
inherit one.

A secret variable is part of the running server's environment: while it runs,
other programs of the same person can read it, and whatever the server starts
inherits it. A server stops after sitting unused (5 minutes by default). A host
should say this where it shows a secret variable.

## Remote connectors

A remote connector is an MCP server reached over streamable HTTP. It signs in
one of three ways:

- **None.**
- **A header** whose value the person pastes once, kept as the secret
  `connector/<name>/header`.
- **OAuth**, following the MCP authorization spec: protected resource
  metadata, PKCE, and dynamic client registration under the host's
  `app_name` unless a client id is given. The credentials are kept as the
  secret `connector/<name>/oauth`.

`Proxy::sign_in` is the only thing that opens the person's browser; the host
calls it when the person asks. It waits up to 5 minutes for the browser to
come back to `http://127.0.0.1:<port>/callback`; any other request to that
address, or one carrying another `state`, is answered and ignored. Each
network step of the sign-in (discovery, registration, the token exchange) is
bounded by the proxy's start timeout. The browser is told "Signed in" only
once the token exchange succeeded. The proxy then lists the connector's
tools once and stores them; a listing that fails then is reported among
`Proxy::problems`, and the connector stays signed in. Until then the connector lists no tools and a
call answers "<name>: sign in first, in {app_name}'s connectors". A token the
server refuses is refreshed once; refused again, the credentials are dropped
and the connector needs a new sign-in. `Proxy::state` tells which, without
contacting the server, and `Proxy::sign_out` forgets the credentials.

The query of an address is kept as the secret `connector/<name>/query`, not in
the stored address, and put back when connecting and signing in. Without it the
connector is a problem and nothing connects. A server's own error is masked as
its results are (see Secrets in results). A part of the path that is a key is
not recognised and stays in the settings in plain text. Signing in with OAuth
uses the whole address, so the query reaches the server's sign-in as part of
the resource it names.

A connection that fails says why in words of the proxy, never in the HTTP
library's, which could repeat the address. It names at most the server's host
and port:

- "the server answered HTTP <status>"
- "the server could not be reached"
- "the server did not answer in time", or "the server did not answer within
  <time> of connecting"
- "the server redirected too many times", or "the server redirected to another
  origin"
- "the server answered something that is not MCP"
- "the server refused to start a session: <the server's own message>", masked
  like any other server error

An address with a user name or password is refused; use a header.

Whichever way it signs in, a remote connector follows a redirect only
within the origin it started from: a redirect to another origin fails with
"<name>: the server redirected to another origin", and nothing is sent there.

rmcp's `auth` feature does discovery, registration, the token exchange and
refreshing. Two pieces are written in this crate (`src/remote.rs`): the
credential store over the host's `Secrets`, and the loopback listener that
receives the browser's callback.

## Credentials

Credentials live only behind `Secrets`. The proxy never puts them in a file,
an argument list, an error message or an approval, and writes no log
of its own.

Its dependency rmcp does log, and what it logs can hold them. **A host that
collects `tracing` logs must drop everything of the `rmcp` target, at every
level.** In the pinned version (3.16.0):

- `rmcp::service`, at `info`, logs what each server says of itself when a
  session opens, its instructions included, which may repeat a secret it was
  given.
- `rmcp::transport::common::reqwest::streamable_http_client`, at `error` and
  `warn`, logs the `Content-Type` a server answers with, and the error of
  reading its JSON, which may quote it.
- `rmcp::transport::worker`, at `error`, logs why a remote session broke, and
  `rmcp::transport::streamable_http_client` the errors of its event stream.
  The proxy takes a server's answer out of the HTTP errors it hands rmcp, so
  these no longer hold the body of a refusal, but an error rmcp makes itself
  may still quote the server.
- `rmcp::transport::auth`, at `debug`, logs the authorization code it
  exchanges and the token response, and for an OAuth connector the addresses
  it discovers from, query included.

The `debug` and `trace` messages of the HTTP libraries under it were not
checked: keep those off too.
