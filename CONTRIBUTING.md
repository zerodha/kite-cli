# Contributing

Thanks for taking an interest in Kite CLI. Bug reports and ideas from the people who use it decide much of what we work on.

> [!IMPORTANT]
> Please open an issue, not a pull request. We don't accept code from outside the team.

`kite` places real orders, so we review every change closely and look after it for years. A clear description of the problem helps us more than a patch. If we agree on a change, we'll write it.

## Report a bug

Search the [existing issues](https://github.com/zerodha/kite-cli/issues?q=is%3Aissue) first. If yours is new, [open one](https://github.com/zerodha/kite-cli/issues/new) with:

- the version, from `kite --version`, your operating system, and your terminal if the bug is in the TUI
- the command you ran or the keys you pressed
- what you expected and what happened, with the full error message

You can have up to 3 issues open at a time, and open up to 5 a day. Any more are closed automatically, so start with the ones that matter most to you. Report what you ran into while using `kite`, not what you found by scanning the code.

Remove access tokens, passwords, 2FA codes and account details from output and screenshots.

Report security problems [privately](SECURITY.md), not in an issue.

## Suggest a change

Open an issue that describes what you're trying to do and what gets in your way today. Keep each issue to one idea.

We keep `kite` small, so we won't take up every suggestion. We may also close an issue that we can't reproduce or that needs more detail. You can add to a closed issue at any time.

Kite CLI is [MIT licensed](LICENSE), so you're welcome to fork it and make it your own.

## Development

The rest of this page is for the team, and for anyone who builds `kite` from source.

### Set up

The shared API fixtures from [`kiteconnect-mocks`](https://github.com/zerodha/kiteconnect-mocks) live in a git submodule at `mock_responses/`. The tests need it. Initialize it once after you clone:

```bash
git submodule update --init --recursive
```

`rustup` installs the Rust version pinned in `rust-toolchain.toml` on the first build.

With Nix, run `nix develop`, or run `direnv allow` once to load the shell automatically.
The shell uses the same Rust pin through `rust-overlay` and includes rustfmt, Clippy,
Rust sources, rust-analyzer, cargo-watch, and just. Cargo downloads go to your usual
Cargo home, which all checkouts share, and build outputs stay in the ignored `target/`.
You can delete a `.cargo-home/` directory left by an older shell.

Run `nix flake update` to refresh the pinned Nix inputs. To update Rust, also set an
explicit stable version in `rust-toolchain.toml`; Nix and rustup both read this file.
Run `nix flake check` and the checks below before sharing an update.

### Tasks

The `justfile` has the common tasks:

```bash
just build          # debug build
just run -- <args>  # cargo run with args
just fmt            # format code
just lint           # clippy on all targets, as CI runs it
just test           # run all tests
just test-mocks     # run the kiteconnect-mocks integration tests
just install        # install to ~/.cargo/bin
```

Before you send a change, run what CI runs:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
scripts/test-release-tools.sh
```

### Tests

- Tests run against `httpmock` servers and the fixtures in `mock_responses/`. They never call a real Kite account.
- `tests/cli_output.rs` runs the built binary against a mock server and compares stdout, stderr and exit codes with the files in `tests/fixtures/cli-output/`. If you change human output on purpose, update those files in the same change.
- Assert literal expected values. Do not assert only that a call did not fail.

### Documentation

- The user guide is in `docs/guide/`. Every example output in it comes from running the binary against the fixtures. Do not write example output by hand.
- `docs/CLI_REFERENCE.md` is generated. After you change help text in `src/cli.rs`, run `cargo build && python3 scripts/gen-cli-reference.py`.
- Add user-visible changes to `CHANGELOG.md` under `[Unreleased]`.

### Code layout

```text
src/main.rs           binary entrypoint
src/cli.rs            clap command tree and help text
src/commands/         one handler module per Kite noun
src/app/              config, sessions, output and error display
src/app_api/          CLI-only Kite routes: sign-in, screener
src/instruments/      instrument cache, search, resolve and option-chain helpers
src/tui.rs, src/tui/  terminal trading UI
src/orders.rs         order rules the CLI and TUI share
src/positions.rs      position grouping the CLI and TUI share
src/watchlists.rs     watchlist types and requests the CLI and TUI share
src/util.rs           form builders, JSON input, dry-run payloads, atomic file writes
mock_responses/       kiteconnect-mocks submodule used by the tests
tests/                integration tests
scripts/              repository checks and the CLI reference generator
```

The Kite Connect API client is the [`kiteconnect`](https://github.com/zerodha/kiteconnect-rs) crate. Change it in that repository.
Keep CLI-only routes in `src/app_api/` or the TUI module that uses them.

API methods return `Call<T>`. Await a call for typed data, or use `.raw()` for JSON.
Use `.request()` to inspect a request without sending it.
CLI handlers return `Output` and use the shared runtime for sessions and configuration.
Trading writes use the shared confirmation path.

TUI input, ticker events, and API results reach `App::update` through one event channel.
Rendering reads the app state. Session tasks stop when the session ends.
Place pane logic in `app/panes/` and rendering in `ui/views/`.
Keep numeric table cells complete, or hide their column when space is insufficient.

### Release builds

`just dist` builds a static x86_64 Linux archive in `dist/`. Tagged releases are built by `.github/workflows/release.yml`. Both need `KITE_API_ROOT`, `KITE_DEFAULT_API_KEY` and `KITE_TICKER_URL` at build time. The release archive includes `docs/INSTALL.md`, so keep that file short and self-contained.

Release automation uses pinned `rlsr` through `.github/workflows/release.yml`.
It builds target archives and a shared `checksums.txt` file.
The release tag must match the CLI version and a dated section in `CHANGELOG.md`.

Each release waits for a maintainer to approve the `sign-windows` job, which signs `kite.exe` with SSL.com's eSigner. Its secrets are in the `release-signing` environment: `ESIGNER_USERNAME`, `ESIGNER_PASSWORD`, `ESIGNER_CREDENTIAL_ID` and `ESIGNER_TOTP_SECRET`. To test signing without a release, run the workflow by hand on `main` with `sign` on.

[zerodha/homebrew-tap](https://github.com/zerodha/homebrew-tap) picks up a stable release by itself within about an hour. To update it at once, run `gh workflow run formula.yml --repo zerodha/homebrew-tap`.
