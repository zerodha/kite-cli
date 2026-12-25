# Security policy

Please don't report security problems in public issues or pull requests.

Report them through [Zerodha's bug bounty programme](https://zerodha.com/bug-bounty/). Its terms cover rewards and disclosure. Say that the report is about Kite CLI, and include:

- the version, from `kite --version`, and your operating system
- the steps to reproduce the problem
- what an attacker could do with it

Remove access tokens, passwords, 2FA codes and account details from the report. If you exposed a session by accident, end it with `kite auth logout`.

## Supported versions

Fixes go into the latest release. Run `kite upgrade` to get it.

## Not a security problem

- **Kite CLI places an order when it is given `--confirm`.** Commands that change your account print a dry run without it. The flag guards against mistakes, not against a program that can already run `kite` as you. To limit such a program, run it in a sandbox that controls its network access.
- **Your access token is in Kite CLI's config file.** On Linux and macOS only your user can read the file. Anyone who can read your files can use the session until it ends.

For other bugs, [open an issue](https://github.com/zerodha/kite-cli/issues).
