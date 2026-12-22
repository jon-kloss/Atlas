# Writing a project adapter

A project adapter describes a framework that Atlas can recognise while indexing.
Commit the manifest and its queries under `.atlas/adapters/`. Atlas reads them
as data with the grammars compiled into the app. It never runs the project,
installs packages or loads a grammar from the repository.

## A minimal HTTP route

Save this as `.atlas/adapters/board.toml`. Only top-level `.toml` files in
that directory are manifests.

```toml
[adapter]
name = "board"
language = "typescript"
detect = { import = "board" }

[[entry_point]]
kind = "http_route"
query = "board.scm"
```

Save the query beside it as `.atlas/adapters/board.scm`.

```scheme
(program
  (expression_statement
    (call_expression
      function: (member_expression
        !optional_chain
        object: (identifier) @target @name
        property: (property_identifier) @method)
      arguments: (arguments . (string) @path . (identifier) @handler .)))
  (#eq? @method "get"))
```

This example looks for a top-level call on the default value import from
the exact module `board`. The imported object's local name can change.
To try it, save this inert fixture as `cards.ts` in the repository.

```typescript
import cards from "board";
function listCards() {}
cards.get("/cards", listCards);
cards.post("/ignored", listCards);
other.get("/ignored", listCards);
```

Run `atlas doctor .` to validate the configuration, then `atlas index .` to
index the source. No installation of `board` is needed. Expect one entry,
`GET /cards` on line 3, with one Likely **Receives** edge from the function
`listCards` on line 2. The last two calls have the wrong method and receiver.
Removing the registration and indexing again removes its evidence.

## Captures and effects

Use a lowercase language identifier for a built-in grammar, such as
`typescript`. The grammar must accept the query. Detection also depends on
the language of the source file. A valid query can still find no entries.
The HTTP binder needs a local function declaration and a literal path
starting with `/`. A dynamic path or an unresolved handler gives no entry.

| Capture | Use |
| --- | --- |
| `@method` | HTTP verb on the registration call |
| `@path` | Quoted path literal |
| `@handler` | Local handler identifier |
| `@target` | Local name of the imported value |
| `@name` | Name of the receiver, also useful in equality predicates |
| `@resource` | Optional value for matching within the query |

Every `http_route` pattern must capture method, path and handler.
For the HTTP binder above, also capture target and name, once each.
Doctor warns when either is missing from a project HTTP pattern. Other
patterns in the same manifest can still create entries.
Use `#eq?` or `#any-of?` to narrow matches. Unknown captures, custom
predicates and directives reject the manifest.

An `[[edge]]` with `kind = "sends"`, `match = "http_route"` and a
`query` path must capture method and path in each pattern. Atlas validates
this declaration separately. The HTTP registration pass only creates the
entry and its Receives edge. Capturing a resource alone creates no resource
node, read, write or outbound request.

## Disable or diagnose an adapter

Adapters are enabled by default. Add this table to `.atlas/atlas.toml`
to switch off the example for every language and either origin.

```toml
[adapters]
disabled = ["board"]
```

Names are case sensitive. Remove a name to re-enable it. For a given
language and name, one built-in wins over any project manifests. Multiple
built-ins block that name without falling back to a project. With no
built-in, duplicate project manifests for the same pair are all skipped.
Atlas reports every conflicting manifest. Invalid settings skip project
adapters and leave built-ins enabled.

Read **Framework adapters** in `atlas doctor .`, or
`framework_adapters.diagnostics` in `atlas doctor . --json`. Project manifest
filenames are relative to `.atlas/adapters/`. For example,
`board.toml: entry_point[0] board.scm:2:4` locates the first entry rule
and line 2, column 4 of its query. TOML byte offsets and rule indexes
start at zero. Check the first bad rule, fix it and run the command again.
An invalid manifest leaves other adapters and the base index usable.

Use UTF-8 regular files. Query paths use up to 64 slash-separated components relative
to the adapter directory. Absolute paths, dot segments, links, junctions
and device names are rejected. Limits are 64 KiB per manifest, 8 KiB per
query and 1 MiB for `atlas.toml`. To bound recursive query compilation, use
at most 256 occurrences of `(`, `[` and `:` combined per query, including
strings and comments.
