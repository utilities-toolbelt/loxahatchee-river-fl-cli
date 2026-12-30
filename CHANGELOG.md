# Changelog

## v0.9.1 — unreleased

- Built on cli-common v0.60.0: `self-update` re-signs with the Apple Development identity when
  the keychain has one, else `pk-cli-codesign`, and keeps the code identifier `lrfl`. It used to
  put every update back on `pk-cli-codesign`, so each update raised the keychain dialog again.

## v0.9.0 — 2026-12-13

**Breaking**

- **A login is a profile, and every command that uses a login or a saved account needs
  `--profile <NAME>`**: `auth login|logout|status|whoami|retry|key`, `accounts`,
  `config set-account|clear`, and any read that names no account. There is no default,
  also with one profile. A read that names its account (`lrfl balance 1234567-0`) needs
  none and reads no keychain item.
- **Run `lrfl profiles adopt <NAME>` once**, then `lrfl --profile <NAME> auth key` at the
  screen. See "Upgrading" in the README, the way back included.
- `$LRFL_EMAIL`, `$LRFL_PASSWORD` and `$LRFL_ACCOUNT` are no longer read, by the
  commands or by `lrfl mcp`; `--email` is a flag of `auth login` alone.
- **The Claude Desktop extension has an lrfl profile field instead of an account
  field.** Filled, that profile's account is the default; empty, every request names
  its account. Before installing it, give a profile the extension's account (README,
  "Upgrading the extension"); the old extension keeps working until then.
- `auth logout` removes the profile's password; `--forget` also removes the `mcp --http`
  token, and no longer the default account.
- `config show --json` keeps `default_account` and `path`. With `--profile` it adds
  `profile` and `email`; without it, `default_account` is null and `profiles` lists the
  profile names, no logins. Its text form is lines again, not JSON.
- `auth login --json` keeps `store`: `keychain` for the adopted profile, `vault` for any
  other. It adds `profile`. `auth logout --json` adds `profile`.
- `--email` on any command but `auth login` is refused with the way on, and
  `$LRFL_EMAIL`, `$LRFL_PASSWORD` and `$LRFL_ACCOUNT`, when set, are named once on stderr
  as no longer read.
- `profiles adopt` takes over the account saved before profiles once; the plain file is
  not read after that, so `config clear` clears for good, and says when that file still
  names one.

**The stored password**

- **A password the portal refused, a locked login, or an expired or temporary password
  is not sent again** by any command until a person acts: `auth login` with another
  password, or `auth retry`. Up to now every command sent it again. `auth status` has
  `password_block`.
- A 500 at the sign-in, which the portal sometimes gives for wrong credentials, gets one
  more try after about 15 minutes, then none until `auth retry` (README).
- `auth login` stores a new password with the try it gets.

**New**

- Several logins side by side: `lrfl profiles add|list|rename|remove|adopt|leftovers`.
- `auth retry`, `auth key`, `auth reset`.
- cli-common v0.57.0, up from v0.29.0.

## v0.8.4 — 2026-11-04

- `auth logout --forget` speaks to a server on `$LRFL_MCP_TOKEN` too, which never had a keychain item to remove.
- cli-common v0.29.0, up from v0.27.0.

## v0.8.3 — 2026-11-03

- `auth logout --forget` is new. It also removes the connector token `mcp-http-token` and the
  default account, and says what that does not end: a running `lrfl mcp --http` keeps the token it
  started with. It works with no login to clear, and then its `--json` answer has no `login`. Every
  step is attempted, and every failure reported.
- cli-common v0.27.0, up from v0.24.0.

## v0.8.2 — 2026-11-03

### Security
- The login password is no longer re-sent to another host. On a 307 or 308 reqwest
  re-sends a POST's body, and `lrfl` allowed that to any https host. The login now
  refuses any redirect to another host, with exit 5 and the reason.

## v0.8.1 — 2026-11-03

### Security
- A bill document URL the portal returns must be `https`, or `http` only to this machine,
  before it is fetched or opened (exit 5). A plain `http` URL would have sent the
  document path and any matching cookies in the clear, and the bill PDF back the same way.
- A redirect that leaves `https` is now an error rather than followed.
- A network failure's message names the host, not the whole URL.

### Changed
- cli-common v0.24.0, up from v0.21.0.

## v0.8.0 — 2026-11-03

### Added
- **`lrfl mcp`**: read-only tools for Claude, the `utility/v1` set from cli-common's
  `pk-cli-utility`: `loxahatchee_balance`, `loxahatchee_bills`, `loxahatchee_payments`
  and `loxahatchee_usage`. They run over stdio for Claude Code and Claude Desktop, and
  with `--http` on 127.0.0.1 behind a bearer token for Claude on the web and mobile
  through your own Cloudflare Worker and tunnel.
- Releases attach `lrfl-<version>.mcpb`, a Claude Desktop extension, and a Windows
  x86_64 tarball.
- `self-update` says to restart a running `lrfl mcp --http` and to install the new
  `.mcpb`.
- **`lrfl documents list`** and **`lrfl documents download <id>`** — the same
  bill PDFs, exposed under cli-common's shared **`documents/v1`** profile so the
  file surface is spelled identically across the CLI family. A document's id is
  its ISO due date; `list` emits `document-list/v1` and `download` emits
  `document-download/v1` (or `document-download-batch/v1` with `--all -o DIR`).
  `bills get` stays as the utility-flavored alias for the same file. `lrfl info`
  now advertises the `documents/v1` profile. `documents download --all` reports
  any period with no PDF on file in the batch's `skipped` array (each with a
  machine `code` of `no_file`) rather than silently coming up short.

### Changed
- The bill-PDF download core (URL fetch, filename, directory batch with skip
  collection) moved into a shared `download` module that both `bills` and
  `documents` render over, so the two spellings of the same download can't
  drift. `bills download --all` now lists periods newest-first (was oldest) and
  its `skipped` entries are unchanged in shape.
- cli-common dependency pin moved **v0.2.0 → v0.7.0** — v0.5.0 introduced the
  `documents/v1` profile (`pk-cli-documents`) and v0.7.0 added the batch
  `skipped` reporting (`DownloadBatch::with_skipped` / `SkippedDocument`) this
  release consumes.
- **`lrfl bills list`** and **`lrfl bills get <YYYY-MM-DD>`** — expose the
  historical bill surface (piekstra-cli/1's `bills list` + `bills get <id>`
  shape). `list` enumerates every discoverable period from the account payload
  (current + up to 3 prior per service, keyed by ISO due date, with a
  `statement-list/v1` envelope in `--json`); `get` downloads that period's
  official PDF from the district's hosted archive (`-o -` streams to stdout,
  `--all -o DIR` fetches every listed period into a directory). A `bills get`
  call with a due date the archive doesn't have on file exits cleanly with
  `NotFound` (exit 4) rather than saving the archive's HTML placeholder as a
  `.pdf`. Closes #13.
- `lrfl bill --save PATH` (the current-period shortcut) is unchanged and still
  works.

### Changed
- `$LRFL_PASSWORD` now comes before the keychain, the family's order, so a variable set
  for one run costs no keychain prompt. **On upgrade:** a variable left over from an old
  setup, which the keychain used to shadow, now wins, so unset it. `lrfl auth login` warns
  when it differs from the password just stored, and a refused password from the variable
  says so. Set but empty, it is now an error naming it.
- `bills list --json`: a statement for several services on one due date now carries
  their total, not the first service's amount.
- cli-common v0.21.0, up from v0.7.0. Rust 1.89 or later.

## v0.6.0 — 2026-07-20

### Changed
- **Adopted the `utility/v1` domain profile** (cli-common v0.2.0; `pk-cli-*`
  deps bumped v0.1.3 → v0.2.0, `pk-cli-utility` added). **Breaking for `--json`
  consumers; human/text output is unchanged:**
  - `summary --json` and `balance --json` now emit the canonical
    **`utility-summary/v1`** card: `balance` as string-decimal `Money`
    (was `balance_due` f64), the earliest per-service `due_date` (ISO), and
    `account`. Per-service detail stays in `account --json` / `charges --json`;
    status and last payment stay in `status --json` / `history --json`.
  - `history --json` now emits a **`payment-list/v1`** envelope: records under
    `items`, each a `payment/v1` (`date` ISO, `amount` as `Money`, `method`,
    `confirmation` = transaction id) — was `{ account, payments: [...] }`.
  - `info` advertises `"profiles": ["utility/v1"]`.
- **`self-update` gains `-y/--yes` and `--json`** (the `self-update/v1` DTO)
  by adopting the shared `pk-cli-selfupdate` argument surface; `--check`
  behaves as before. This restores the family-standard
  `self-update --check --json` probe that consumers (e.g. utiman) rely on — the
  previous hand-rolled `--check`-only surface didn't emit JSON.

## v0.5.0 — 2026-07-19

### Added
- **`lrfl search --full`** — fold each match's full bill detail (owner, mailing
  address, AutoPay, service period, and balance) straight into search results,
  parsed from the same official PDF `lrfl bill` uses. Because it fetches a bill
  per match, `--full` is capped to a small result set (narrow the query or lower
  `--limit`); it implies `--balances`. Human output nests the detail under each
  match; `--json` nests a `bill` object.
- `search` help now points at the `search → bill`/`account`/`balance` workflow so
  it's discoverable from `--help`, not just inferable.

### Changed
- Docs no longer lean on `RedactOwnerName` as a privacy rationale — it's cosmetic
  (blanks the owner in the JSON API/portal UI only), since the same account's
  anonymous PDF bill still carries owner + mailing address. Clarified across
  README, `docs/wipp-api.md`, and `CLAUDE.md`.

### Fixed
- Replaced non-synthetic sample data in a `bill` unit test and the `search`
  example with synthetic placeholders (repo-hygiene: keep real account/address
  data out of the source tree).

## v0.4.0 — 2026-07-19

### Added
- **`lrfl bill [ACCT]`** — the account's current bill, parsed from the official
  PDF (onlinebiller.com). Surfaces data the WIPP API redacts/omits: the bill-to
  **owner name + full mailing address** and **AutoPay status**, plus service
  address, statement date, service period, last payment, and total due. `--open`
  opens the PDF in a browser; `--save PATH` downloads it; `--json` emits the
  fields. (Owner shows for owner-billed accounts; occupant-billed ones read
  `OCCUPANT`.) Adds a pure-Rust PDF text dependency (`pdf-extract`).

## v0.3.1 — 2026-07-19

### Added
- **`lrfl search -b/--balances`** — also fetch each match's **balance due**. The
  search response has no balance, so this fans out one account lookup per match;
  use a focused query or a small `--limit`. Balances appear as a column in human
  output and as `balance_due` in `--json`. (Named to match `accounts --balances`.)

## v0.3.0 — 2026-07-19

### Added
- **`lrfl search <address>`** — find accounts by street/property address. The
  district matches server-side (case-insensitive substring on the property
  location); no login and no external geocoding are involved. `--limit N` caps
  results; `--json` emits `{ query, count, truncated, matches }`.
- **Full per-service detail** in the human `account` view: principal, interest,
  not-yet-due principal, billed-YTD, last paid, billing period, meter
  reading/usage, and early-pay discount — plus the **interest-through date**
  (`propertyInfo.interestDate`). This data was already in `--json`; now it's
  surfaced in human output too.

### Changed
- **Owner name and mailing address are shown by default.** The CLI faithfully
  renders whatever the portal returns and no longer imposes privacy the provider
  itself doesn't (the portal already serves anonymous account-number lookups and
  blanks fields on its own via `RedactOwnerName`).
- Docs corrected to state the honest reason `pay` hands off — the portal exposes
  no programmatic card API (reCAPTCHA + a processor-hosted card form) — rather
  than any PCI-compliance or repo-privacy framing.

### Removed
- **BREAKING:** the `--show-owner` global flag. Owner details are shown by
  default now, so the flag (and the redaction path behind it) is gone.

## v0.2.1 — 2026-07-11
- Homebrew formula and release polish.

## v0.2.0 — 2026-07-11
- De-duplicated the auth commands; breaking CLI cleanups toward piekstra-cli/1.

## v0.1.0 — 2026-07-11
- Initial release: anonymous guest-view account/billing/charges/history, the
  SunGard/FIS login flow, and `self-update` from GitHub releases.
