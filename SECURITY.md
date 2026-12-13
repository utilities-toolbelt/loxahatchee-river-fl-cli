# Security policy

## Reporting a vulnerability

Please report security issues **privately** — do not open a public issue.

- Preferred: open a [GitHub private security advisory](https://docs.github.com/en/code-security/security-advisories)
  on this repo ("Security" tab → "Report a vulnerability").
- Or contact the maintainer.

We aim to acknowledge within a few days and coordinate a fix/disclosure with you.

## Notes for this tool

Guest reads are anonymous and store nothing; a read that names its account reads no
keychain item and no setting. If you `lrfl --profile <NAME> auth login`, the tool holds
one secret per profile: its portal **password**. The profile that adopted the login of
a release before 0.9.0 keeps it in the **OS keychain** item it was in
(`com.piekstra.loxahatchee-river-fl`, named by the login); every other profile keeps it
in an owner-only vault file under `~/.config/lrfl/vault/`, encrypted under a key in the
keychain (`piekstra.lrfl` / `vault-key`). The district's SunGard/FIS login is
cookie-based and hands the client no long-lived token to keep instead, so the password
is the durable credential; it is never written to disk in plaintext. A fresh,
short-lived session token is minted per command and kept only in memory. Non-secret
state (each profile's account number and login email) lives in
`~/.config/loxahatchee-cli/config.json`, beside the two plain files of the releases
before profiles, which stay as they were.

**A refused password is not sent again.** What came of each try is kept beside the
password. A password the portal refused, a locked login, or an expired or temporary
password stops every later command until a person stores another password or confirms
one more try (`auth retry`). A 500 at the sign-in, which the portal sometimes gives for
wrong credentials, gets one more try after about 15 minutes and then stops too.

The main concerns are therefore:

- **Credential handling.** Secrets are wrapped in a type that refuses to print
  itself (`Debug`/`Display` redacted) and is zeroized on drop; nothing secret is
  logged or written to disk. No environment variable supplies a password.
- **No secrets or PII in the repo.** Owner name/address is redacted by default;
  tests and fixtures use synthetic data; CI runs `gitleaks`.
- **Dependency advisories** (`cargo audit` / `cargo deny`).
- **Payments stay on the official gateway.** This tool never captures card data;
  it hands off to the district's PCI-compliant Pay Now page.

## The MCP server

`lrfl mcp` serves read-only tools to an MCP client (Claude Code, Claude Desktop) over
stdio; the server opens no port unless run with `--http` (below). **What the tools
return goes to Claude on every path**, as part of your conversation: your balance, due
date, bills, payments, metered use and account number.

The tools read an account by its number through the district's anonymous lookup, so
the server signs in nowhere, reads no password and holds none, whether or not you have
run `lrfl auth login`. A call may name any account number, as `lrfl balance <ACCOUNT>`
may, because the district answers that lookup without a sign-in.

The Claude Desktop extension (`.mcpb`) takes an lrfl profile and nothing else, and
reads no keychain item: a profile gives only its account. No variable or file chooses
an account for the server.

`lrfl mcp --http --port <PORT>` serves the same tools over HTTP for the user's own
Cloudflare Worker, which reaches it through the user's own Cloudflare Tunnel
(cli-common's `connector/`). It binds 127.0.0.1 only, with no flag for another address,
and refuses to start without a bearer token of 32 or more characters, from
`LRFL_MCP_TOKEN` or the keychain item `mcp-http-token` (`piekstra.lrfl`, a different
service from your portal password's), which `lrfl mcp --new-token` makes from 256 random bits
and replaces only with `--overwrite`. **A copy of the token lives in your Cloudflare
Worker**, as its `HOME_LOXAHATCHEE_TOKEN` secret. Every request must carry the token
(compared in constant time) and a `Host` of `127.0.0.1` or `localhost`, and must not
carry an `Origin`; there are no CORS headers. Only the read-only tools are served (all
four are). That token is the only credential the server reads. The Worker sends tool
calls and receives results.

**Tool results also cross Cloudflare on this path**, through your tunnel and your
Worker, on their way to Claude. Who holds what, and what a leaked token can do, is in
the connector's
[threat model](https://github.com/piekstra/cli-common/blob/main/connector/README.md#threat-model).

`lrfl auth logout` removes the portal password and does not touch `mcp-http-token` or
stop `lrfl mcp --http`. `lrfl auth logout --forget` removes the token from the keychain
too, and says so, but a running server keeps the token it started with. To revoke the connector's access, run `lrfl mcp --new-token
--overwrite` and restart the server (`launchctl kickstart -k gui/$(id -u)/com.piekstra.lrfl-mcp-http`);
the old token works until the restart. To stop serving, run `launchctl bootout
gui/$(id -u)/com.piekstra.lrfl-mcp-http` and stop the tunnel.
A token supplied through `$LRFL_MCP_TOKEN` is not stored, so the logout cannot reach it: to end it, unset the variable and stop the server.

## Supported versions

Pre-1.0: only the latest release receives fixes.
