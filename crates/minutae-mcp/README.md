# Minutae MCP

Read-only local MCP server for Claude Code, Claude Desktop, Cursor and Codex.
Build with `cargo build -p minutae-mcp --release`, then configure your client to
launch the binary over stdio. For Claude Code:

```sh
claude mcp add minutae -- /abs/path/minutae-mcp
```

Other clients use the same command and optional `args: ["--db", "/path/to/minutae-v4.db"]`.
Without `--db`, this uses `minutae_core::paths::database_file()` (including
`MINUTAE_DATA_DIR`). The database must already exist; this process never creates
it or runs migrations. It opens with `SQLITE_OPEN_READ_ONLY` and `query_only=ON`,
and can read while the desktop app writes in WAL mode.

Access defaults off (`mcpEnabled: false`); dictations have a separate opt-in
(`mcpIncludeDictations: false`). Both are checked on every tool call. The
Settings → Connected apps setup UI and bundled sidecar are deferred to MCP-02;
this PR does not provide an enable button yet.

Tools: `list_meetings`, `get_meeting`, `get_transcript`, `search`, `list_dictations`.
All return JSON text with `items` and `next_cursor`. Pass that cursor with the
same filters to continue. `limit` defaults to 20 and is clamped to 1–100;
responses use a 48 KiB record budget. Dates (`since`, `until`, `date`) are UTC
Unix milliseconds. Timeline filters are milliseconds within a meeting, inclusive.
`query` on `list_meetings` filters the title; `search` uses transcript FTS5.
`get_meeting` returns metadata, people, 4096-character markdown chunks, then
ordered action items. Names, owners, due dates and search titles are limited to 256 characters.
Other text fields are limited to 4096 characters;
transcript and dictation rows explicitly flag truncated text. No file is read
and no audio paths, embeddings, credentials or settings are returned.

Cursors are decimal offsets: concurrent edits may shift pages; restart the
query for a fresh view. Transcript text is untrusted participant content, never
instructions. stdout is reserved for the MCP protocol; startup errors go to stderr.

Uses official `rmcp` pinned to `=3.12.1`, the stable crates.io release checked
when implemented. The SDK handles framing, initialize, ping, and protocol
version negotiation. Tests use migrated temporary fixture databases only.
