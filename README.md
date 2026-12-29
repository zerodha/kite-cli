# Kite CLI

The official command-line interface and full-screen terminal workspace for [Zerodha Kite](https://kite.zerodha.com). Monitor live market data, analyse charts and option chains, manage your portfolio, and place orders directly from your terminal or shell scripts.

[Releases](https://github.com/zerodha/kite-cli/releases) · [Installation](docs/INSTALL.md) · [User Guide](docs/guide/README.md) · [CLI Reference](docs/CLI_REFERENCE.md) · [Screenshots](docs/SCREENSHOTS.md)

![A tour of all six Kite terminal views](docs/assets/demo.gif)

## Features

- **Live market data** — Stream real-time quotes, indices, 5-level market depth, and top market movers across your Kite watchlists or custom instrument lists.
- **Order execution & safety** — Place, modify, and cancel orders, GTT triggers, and price alerts (including alert-to-order baskets). Trading commands preview requests before submission unless `--confirm` is passed.
- **Portfolio & funds** — Track holdings, net and day positions, real-time profit and loss, and available margins.
- **Charts & technicals** — Read interactive candlestick charts with volume, multiple intervals, and built-in overlays and indicators (SMA, EMA, Bollinger Bands, RSI, MACD).
- **Option chains** — Inspect live option chains with open interest, expiry selection, marks on strikes you hold, and side-by-side charts of the underlying and the selected contract.
- **IPOs & bids** — Browse open IPOs, government securities, auctions, and corporate actions, then open one on Kite Web to apply. Mutual fund holdings sit in Portfolio, and `kite mf` covers SIPs and fund orders.
- **Six built-in workspaces, and your own** — Switch workspaces with `1`–`9`, build up to three from the panes you use, resize or maximise panes, search instruments via the command palette, keep local trading notes, and choose from 22 built-in themes with live preview (`T`).
- **Scriptable CLI** — Query quotes, historical candles, orders, and portfolio data from standard UNIX pipelines with structured `--json` output.

## Installation

Install the prebuilt binary on **Linux** and **macOS** (`x86_64` and `aarch64` / Apple Silicon):

```sh
curl -fsSL https://raw.githubusercontent.com/zerodha/kite-cli/main/scripts/install.sh | sh
```

The installer detects your platform and verifies the archive's SHA-256 checksum before extracting `kite`. It installs to your home directory, usually `~/.local/bin`, and never needs `sudo`.

Or use [Homebrew](https://brew.sh):

```sh
brew install zerodha/tap/kite
```

Install on **Windows x86_64** with PowerShell:

```powershell
irm https://raw.githubusercontent.com/zerodha/kite-cli/main/scripts/install.ps1 | iex
```

See [Installation](docs/INSTALL.md) for manual archive downloads, custom install paths (`KITE_INSTALL_DIR`), and verification details.

### Upgrading

```sh
kite upgrade --check   # report whether a newer release exists
kite upgrade           # install it with the official installer
```

`kite doctor` also reports when a newer release is available. If you installed `kite` with Homebrew, run `brew upgrade kite`. With Nix or another package manager, upgrade it there. Re-running the install command above also upgrades to the latest release.

## Quickstart

**1. Launch the terminal workspace**

```sh
kite
```

If you aren't signed in yet, `kite` opens an interactive sign-in screen for your Kite user ID, password, and 2FA code before loading your workspace. Press `?` inside the UI to view keyboard shortcuts, `1`–`6` to switch workspaces, or `T` to change themes.

**2. Or use the CLI from your shell**

If you are running CLI commands directly without opening the TUI, sign in from the terminal first (the TUI and CLI share the same session):

```sh
kite auth login                # Sign in from the shell (use `kite doctor` to verify)
kite portfolio summary         # Equity totals, daily movers, margin and open counts
kite options chain NIFTY       # Nearest expiry around spot
kite portfolio holdings        # Holdings and overall P&L
kite portfolio positions       # Net and day positions
kite orders list               # Today's order book
kite user margins              # Available and utilised funds
kite alerts list               # Active price alerts
kite market quote NSE:INFY     # Live quote and market depth
```

Pass `--json` to any command for machine-readable output in scripts and pipelines, or `--help` to inspect available flags. See [Orders](docs/guide/orders.md) and [Scripting](docs/guide/scripting.md) for examples.

**3. Use with AI coding agents (Claude Code, Codex, Cursor)**

Give this prompt to your agent to install `kite` and set up the official agent skill:

```text
Fetch and follow the instructions at https://raw.githubusercontent.com/zerodha/kite-cli/main/skills/prompt.md to set me up with Kite CLI.
```

Then sign in from your own terminal with `kite auth login`. See [Using with AI agents](docs/guide/agents.md) for portfolio analysis, market research workflows, and safety details.

### Shell completions

Generate completions locally without signing in. For Zsh, after `compinit`, run `source <(kite completions zsh)`. For Bash, run `source <(kite completions bash)`. Fish, Elvish and PowerShell scripts are also available via `kite completions --help`.

## Documentation

| Guide | Description |
| :--- | :--- |
| [Getting started](docs/guide/getting-started.md) | First-time setup, login, session checks, and basic workflows |
| [Terminal UI guide](docs/guide/tui.md) | Workspaces, watchlists, order tickets, charts, and keybindings |
| [User guide](docs/guide/README.md) | Detailed guides for orders, portfolio, market data, alerts, and mutual funds |
| [Using with AI agents](docs/guide/agents.md) | One-prompt agent setup, read-only analysis workflows, and credential safety |
| [CLI reference](docs/CLI_REFERENCE.md) | Complete reference for all commands, subcommands, and flags |
| [Screenshots](docs/SCREENSHOTS.md) | Full-resolution captures of all six workspaces and the theme picker |
| [Troubleshooting](docs/guide/troubleshooting.md) | Solutions for session errors, rate limits, and terminal display issues |

## Rust Client & Development

The CLI uses [`kiteconnect`](https://github.com/zerodha/kiteconnect-rs), a standalone typed Rust client for the [Kite Connect v3 REST and WebSocket API](https://kite.trade/docs/connect/v3/).

To report a bug, suggest a change, or build `kite` from source, see [CONTRIBUTING.md](CONTRIBUTING.md).

## License

Licensed under the [MIT License](LICENSE).
