# remain

Local leftover AI subscription quota on this Windows PC.

It reuses logins you already have. It does not store tokens. It does not send
usage to a third-party server.

## GUI popup

Double-click **remain** on the Desktop, or Start Menu **remain**.

That opens `remain-gui.exe`. The window shows leftover percent for Codex,
Claude, Antigravity, Cursor, and Grok. Teal is plenty left. Amber is under
50%. Red is under 20%. Refresh reads local logins again. Auto-refresh is
every 120 seconds.

```powershell
remain-gui
remain --gui
```

The gauge icon is on the window, the `.exe`, and the shortcuts.

5h bars show leftover percent per hour until reset. Week and month bars
show leftover percent per day. Claude skips an idle 5h window (0% used,
no reset) so a nearly-full week does not look like 100% leftover.

| Provider | Source |
|---|---|
| Codex / ChatGPT Plus | `~\.codex\auth.json` → `chatgpt.com/backend-api/wham/usage` |
| Claude | `~\.claude\.credentials.json` → Anthropic OAuth usage |
| Antigravity (agy) | hidden `agy -p /usage --output-format json` (no console window) |
| Cursor | `%APPDATA%\Cursor` session → `api2.cursor.sh/auth/usage-summary` |
| Grok CLI | `~\.grok\auth.json` → `cli-chat-proxy.grok.com/v1/billing?format=credits` |

## Build

```powershell
cd D:\Projects\remain
cargo build --release
```

Binaries: `D:\Projects\remain\target\release\remain.exe` and `remain-gui.exe`.  
Copied to `C:\Users\ekava\.cargo\bin` (on PATH) and `C:\Users\ekava\bin`.

## Use

```powershell
remain
remain --json
remain --only codex
remain --only agy,claude
remain --only cursor,grok
```

If a token is expired, sign in again with that vendor (`codex login`, Claude Code, `agy`, Cursor, `grok`).
