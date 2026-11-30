# loxahatchee-river-fl

Check your **Loxahatchee River District** utility account — balance, charges,
service status, and payment history — from the command line, and jump straight
to the district's secure page to pay.

It's a thin, polite client over the same **WIPP** (Edmunds GovTech / SunGard)
API that the district's payment portal at
[`wipp.edmundsgovtech.cloud`](https://wipp.edmundsgovtech.cloud/home?wippId=LOXA)
uses. Every read is an anonymous **guest-view** lookup by account number — the
same call the portal makes before you log in — so there's **no account,
password, or API key** to configure.

Built to be **human- and agent-friendly**: every command has a `--json` mode and
stable exit codes, so a person or a script can chain it into a pipeline.

> The crate/repo is `loxahatchee-river-fl`; the binary is **`lrfl`**.

## Install

```sh
cargo build --release            # binary at ./target/release/lrfl
# or
cargo install --path . --locked  # installs the `lrfl` binary onto your PATH
```

Requires a recent stable Rust toolchain.

## Quick start

```sh
# Remember your account so later commands need no argument:
lrfl config set-account 1234567-0

lrfl balance                 # what do I owe?
lrfl charges                 # per-service detail, meter readings, usage
lrfl history --years 2       # recent payments
lrfl status                  # which services are active
lrfl pay --open              # compute the amount and open the Pay Now page

lrfl search "MAPLE"          # find accounts by address (no account number needed)
lrfl search "MAPLE" --full   # …with owner, mailing addr, AutoPay & balance folded in
lrfl bill 1234567-0          # the current bill (owner, mailing addr, AutoPay) from the PDF

lrfl bills list              # every discoverable period (current + up to 3 prior per service)
lrfl bills get 2025-11-12    # download that period's official PDF (`-o -` streams to stdout)
lrfl bills get --all -o ./bills/    # download every listed period into ./bills/
```

`search` gives you an account number; feed it to `bill`, `account`, or `balance`
for full detail — or pass `--full` to `search` to fold that detail into each
match in one shot (it fetches a bill per match, so it caps to a small result set).

You can always pass an account explicitly (`lrfl balance 1234567-0`), or set
`$LRFL_ACCOUNT` instead of saving a default.

## Commands

| Command | What it shows |
|---------|---------------|
| `lrfl summary [ACCT]` | One-shot overview: balance, per-service status, last payment |
| `lrfl balance [ACCT]` | Amount due, per service and total |
| `lrfl account [ACCT]` | Full record: balance, service location, owner name/address |
| `lrfl charges [ACCT]` | Principal/interest, due dates, billed-YTD, meter readings & usage |
| `lrfl status [ACCT]` | Each service's active/inactive status |
| `lrfl history [ACCT]` | Posted payments (`--since YYYY-MM-DD` or `--years N`) |
| `lrfl pay [ACCT]` | Compute the amount due and hand off to the portal's Pay Now page (`--open`) |
| `lrfl open [ACCT]` | Open the account's portal page in your browser |
| `lrfl bill [ACCT]` | The current bill from the official PDF: bill-to owner, mailing address, AutoPay, period, total due (`--open` opens the PDF, `--save PATH` downloads it) |
| `lrfl bills list [ACCT]` | Historical bill periods: current + up to 3 prior per service (`statement-list/v1` with `--json`) |
| `lrfl bills get <YYYY-MM-DD> [ACCT]` | Download a past period's official PDF; `-o PATH` (`-` for stdout). With `--json`, emits `bill-download/v1` (single id) or `bill-download-batch/v1` (`--all -o DIR`) — see the JSON section |
| `lrfl documents list [ACCT]` | The same bill PDFs as the shared `documents/v1` profile (`document-list/v1` with `--json`; a document's id is its ISO due date) |
| `lrfl documents download <ID> [ACCT]` | Download a statement PDF by id; `-o PATH` (`-` for stdout), or `--all -o DIR`. With `--json`, emits `document-download/v1` / `document-download-batch/v1` |
| `lrfl search <ADDR>` | Find accounts by street/property address (`--limit N`; `-b/--balances` adds each match's balance; `--full` folds in each match's bill detail) — no login |
| `lrfl district` | District info: billed services, payment options, contact |
| `lrfl config …` | `set-account`, `show`, `clear` the saved default account |
| `lrfl login` / `logout` / `whoami` | Manage a logged-in session (credential in the OS keychain) |
| `lrfl accounts [-b/--balances]` | Utility accounts linked to your login (with amounts due) — requires login |
| `lrfl self-update` | Update `lrfl` to the latest GitHub release (`--check` to only check) |
| `lrfl completions <shell>` | Print a shell completion script |
| `lrfl mcp [--http --port N] [--new-token]` | Serve read-only tools to Claude over MCP (see [Use with Claude](#use-with-claude)) |

### Logging in

Guest reads (`balance`, `charges`, `history`, …) need no login. Logging in adds
`whoami` and `accounts` (the utility accounts linked to your portal login):

```sh
lrfl login                    # prompts for email + password (no-echo)
lrfl whoami                   # who you're logged in as (name, user id)
lrfl accounts --balances      # linked accounts, with what you owe on each
lrfl logout                   # removes the stored session
lrfl auth logout --forget     # also the connector token and the default account
```

Once you're logged in, the account-scoped commands need **no account argument** —
`lrfl balance`, `charges`, `history`, `status`, `pay` fall back to the utility
account linked to your login (as long as you haven't set a different default with
`config set-account`). If your login has more than one linked account, they'll ask
you to pick one.

Loxahatchee logins go through the district's SunGard/FIS identity provider, whose
session is cookie-based with no long-lived token to persist. So `lrfl` stores your
**password in the OS keychain** (macOS Keychain) and performs a fresh login to
mint a short-lived token at the start of each authenticated command — nothing
expirable is kept, and the password is never written to disk in plaintext.
`--email` / `$LRFL_EMAIL` pick the account; `$LRFL_PASSWORD` can supply the
password in headless/CI use. You can pipe the password on stdin
(`printf '%s' "$PW" | lrfl login --email you@example.com`) for scripting.

> On macOS the first authenticated command after installing (or upgrading) the
> binary shows a Keychain permission prompt — click **Always Allow** so future
> runs don't ask again. This is macOS tying keychain access to each build.

### Staying up to date

```sh
lrfl self-update --check      # is a newer release available?
lrfl self-update              # download + replace the binary in place
```

### Shell completions

```sh
lrfl completions zsh  > ~/.zfunc/_lrfl      # then ensure ~/.zfunc is in $fpath
lrfl completions bash > /usr/local/etc/bash_completion.d/lrfl
```

### Account numbers

A utility account is `NNNNNNN-N` — the base number and its check digit, exactly
as shown on your bill and in the portal URL (e.g. `1234567-0`).

### Paying

The portal exposes no way to submit a card programmatically: the payment step is
guarded by reCAPTCHA and card entry happens on the payment processor's own hosted
page (BluePay/FIS). So `lrfl pay` automates everything up to that wall — it
authenticates, computes exactly what you owe, and hands you the district's secure
Pay Now page for the account (`--open` launches it); you enter the card and submit
there. The card never passes through `lrfl`, because there's no supported path for
it to — reCAPTCHA and a processor-hosted form are exactly the wall that stops it.

## JSON & scripting

```sh
# Just the number you owe (utility-summary/v1 — string-decimal dollars):
lrfl balance --json | jq -r '.balance.amount'

# Total paid in the last 3 years (payment-list/v1 — records under .items):
lrfl history --json | jq '[.items[].amount.amount | tonumber] | add'

# Machine-readable service status:
lrfl status --json | jq '{sewer, overall}'

# List past bill periods (statement-list/v1 — canonical `.items`, plus a
# per-service `.periods` array with the current/paid flags and readings):
lrfl bills list --json | jq '.items[] | {id, amount: .amount.amount}'

# Download one period's PDF and grab the saved path + size (bill-download/v1 —
# fields: schema, account, period_id, source_url, path, bytes):
lrfl bills get 2025-11-12 --json -o /tmp/nov.pdf | jq '{path, bytes}'

# Archive every period the district has on file and count what was saved vs.
# skipped (bill-download-batch/v1 — fields: schema, account, count,
# bytes_total, dir, items[{period_id, source_url, path, bytes}],
# skipped[{period_id, reason}]):
lrfl bills get --all --json -o ./bills/ | jq '{count, bytes_total, skipped}'

# The same PDFs under the shared documents/v1 profile — one uniform surface
# across the CLI family (id = ISO due date):
lrfl documents list --json | jq '.items[] | {id, name, date}'
lrfl documents download 2025-11-12 --json -o /tmp/nov.pdf | jq '{id, path, bytes}'
```

In `--json` mode the JSON document is the only thing on **stdout**; diagnostics
go to **stderr**, so `| jq` is always safe.

## Use with Claude

`lrfl mcp` serves four read-only tools to Claude over MCP: `loxahatchee_balance`,
`loxahatchee_bills`, `loxahatchee_payments` and `loxahatchee_usage`. Nothing can make
a payment or change your account. The tools read an account by its number, as the
commands do, so they need no sign-in and hold no password; set a default, or name the
number when you ask. Bills are the current period and up to three before it. Usage
exists only for metered services, in the district's own meter units.

**Claude Code.** After `lrfl config set-account 1234567-0`:

```sh
claude mcp add loxahatchee -- lrfl mcp
```

Or install the `loxahatchee-river-fl-cli` plugin from
[claude-plugins](https://github.com/piekstra/claude-plugins), which runs the same
command.

**Claude Desktop.** Download `lrfl-<version>.mcpb` from the
[latest release](https://github.com/utilities-toolbelt/loxahatchee-river-fl-cli/releases/latest)
and open it. It asks for your account number and nothing else, and passes it to the
bundled `lrfl` as `$LRFL_ACCOUNT`.

Any other MCP client that launches a local server can run `lrfl mcp`.

**Claude on the web and mobile.** claude.ai reaches tools through a remote connector,
so `lrfl` serves the same tools from your computer to a connector you deploy into your
own Cloudflare account:

```console
$ lrfl mcp --new-token            # once: a bearer token, saved in the keychain and printed for the Worker
$ lrfl mcp --http --port 8734     # serve on 127.0.0.1 only
```

The connector, [cli-common's `connector/`](https://github.com/piekstra/cli-common/tree/main/connector#tools-from-your-computer-home-modules),
reaches that port through a Cloudflare Tunnel in your account; its README walks
through the tunnel, the VPC service, a launchd agent that keeps the server running,
and the `HOME_LOXAHATCHEE_TOKEN` secret, with the threat model. `--http` binds
127.0.0.1 only, refuses to start without the token, refuses any request whose `Host`
is not loopback or that carries an `Origin`, and serves the read-only tools only. Tool
results leave your computer on this path: your balance, bills, payments, usage and
account number pass through Cloudflare and reach Claude ([`SECURITY.md`](SECURITY.md)).
While the computer sleeps, the tools answer that it is offline.

After `lrfl self-update`, restart the server: a running one keeps the old code, and its
launchd agent restarts it only when it exits. Its start line names the version.

```console
$ launchctl kickstart -k gui/$(id -u)/com.piekstra.lrfl-mcp-http
```

`self-update` does not reach a Claude Desktop extension, which runs its own copy.
Install the new release's `.mcpb` too.

## Privacy

The CLI shows whatever the district's portal returns for an account — owner name
and mailing address included. It doesn't impose privacy the provider itself
doesn't: the portal answers anonymous account-number lookups and address
searches, no login required. The district's JSON API happens to blank the owner
name (its `RedactOwnerName` flag), but that's cosmetic, not a privacy boundary —
the same account's official PDF bill, fetched over the same anonymous channel,
still carries the owner and mailing address, so `lrfl bill` (and `search --full`)
surface them. The tool faithfully renders what the provider makes available; it
doesn't invent redaction the provider doesn't enforce. If you paste output
somewhere public, sanitizing it is your call.

The only secret the tool stores is your portal **password**, in the OS keychain
(the FIS session model exposes no long-lived token to keep instead) — never in a
plaintext file, and redacted/zeroized in memory. Non-secret state — your default
account number and login email — lives in plain files under
`~/.config/loxahatchee-cli/`. Guest reads store nothing at all.

## Global flags

| Flag | Description |
|------|-------------|
| `--json` | Machine-readable JSON on stdout |
| `-v, --verbose` | Extra diagnostics on stderr |
| `-q, --quiet` | Suppress non-error stderr |
| `--no-color` | Disable ANSI color (reserved) |
| `--wipp-id <ID>` | WIPP tenant id (default `LOXA`; or `$LRFL_WIPP_ID`) |
| `--email <EMAIL>` | Login email for authenticated commands (or `$LRFL_EMAIL`) |
| `-V, --version` | Print version |
| `-h, --help` | Help |

## Exit codes

| Code | Meaning |
|------|---------|
| `0` | success |
| `1` | generic error (incl. keychain failure) |
| `2` | usage error (bad args / no account) |
| `3` | authentication required or failed |
| `4` | not found (no such account) |
| `5` | network / upstream error |
| `6` | rate-limited (HTTP 429) |
| `7` | timed out waiting on an async server request |

## How it works

The portal is a SunGard/Edmunds "WIPP" tenant (`LOXA`). Its API lives at
`api.edmundsgovtech.cloud/wipp-core/v1`, selects a tenant with the `X-Wipp-Id`
header, and (via an AWS WAF) expects a browser User-Agent. Account lookups are
plain guest reads; a couple of endpoints (like service status) are asynchronous —
you submit and poll `GET /requests/{id}` until it's ready. See
[`docs/wipp-api.md`](docs/wipp-api.md) for the discovered endpoints.

## Scope & disclaimer

A personal-use tool for viewing your own publicly available utility-account data
at human scale. Not affiliated with or endorsed by the Loxahatchee River
District, Edmunds GovTech, or SunGard. Endpoints are undocumented and may change.

## License

Copyright (C) 2026 Caleb Piekstra. Licensed under the GNU Affero General Public
License, version 3 only (AGPL-3.0-only); see [LICENSE](LICENSE). Releases up to
and including v0.8.4 were published under MIT OR Apache-2.0.
