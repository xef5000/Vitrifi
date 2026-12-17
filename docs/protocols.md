# Read-only stdio integrations

Run one subprocess per client and workspace. `--root` defaults to the process working directory; an editor's `rootUri` does not override it. Both servers use JSON-RPC 2.0 on stdin/stdout, not a network port. Neither exposes verification, build, source generation or file editing. Use a trusted client: workspace metadata and diagnostics can contain project-specific information.

## MCP

Example stdio client configuration (replace the paths):

```json
{
  "mcpServers": {
    "vitrifi": {
      "command": "/absolute/path/to/vitrifi",
      "args": ["mcp", "--root", "/absolute/path/to/project"]
    }
  }
}
```

Send one UTF-8 JSON object per line. After `initialize` and `notifications/initialized`, use `tools/list` to discover the [eight tools](mcp.md), including assurance, decisions, semantic diff, documentation and vet. `ping` is supported. Example calls:

```jsonl
{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"vitrifi_map","arguments":{}}}
{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"vitrifi_contract","arguments":{"path":"discounts.vitrifi"}}}
{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"vitrifi_impact","arguments":{"path":"domain/discounts.py"}}}
```

Try these with `--root examples/checkout`. All three return JSON as `result.content[0].text`. The map describes the whole project; contract selects an existing source or architecture file. Impact follows reverse dependencies from that file to affected operations, requirements, recommended checks and candidate effects. For example, changing `domain/discounts.py` can affect `applyDiscount` through `applyCoupon`; `Behavior` is a recommended check. Impact does not run those checks, and candidate effects are not runtime observations. Use repository-relative paths without `..`; paths resolving outside the root are rejected. Check `result.isError` for tool failures and inspect the snapshot's own diagnostics and limitations for analysis gaps. A successful read is not a passing verification.

## Language server

Configure your LSP client to launch `vitrifi lsp --root /absolute/path/to/project` for `*.vitrifi`. Use standard `Content-Length` framing (UTF-8 byte count and CRLF headers), `initialize`/`initialized`, then `shutdown`/`exit` to finish. The server advertises full-document synchronization, [hover and definition navigation](lsp.md). `textDocument/didOpen` and `textDocument/didChange` publish parser diagnostics for the supplied text, including unsaved edits, with UTF-16 positions. Closing the document clears diagnostics. The suffix selects the authored feature, `.target.vitrifi`, `.workflow.vitrifi` or `.decision.vitrifi` parser.

Custom requests `vitrifi/map` (no parameters), `vitrifi/contract` and `vitrifi/impact` (both accept `{"path":"discounts.vitrifi"}`) return the corresponding JSON reports directly. Like MCP they read fresh **on-disk** state, not unsaved buffers. Buffer diagnostics do not link imports, run conformance checks or validate evidence. Run the CLI separately for those checks.

Both servers process requests sequentially. No batch messages, incremental changes, file watching or cancellation. Input frames are limited to 8 MiB (LSP headers: 8 KiB); invalid framing terminates the session.
