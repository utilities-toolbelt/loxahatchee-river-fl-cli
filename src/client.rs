//! Thin, polite client over the Edmunds/SunGard "WIPP" utility-billing API that
//! powers the Loxahatchee River District payments portal
//! (`wipp.edmundsgovtech.cloud`, tenant id `LOXA`).
//!
//! All reads here are the same anonymous, guest-view calls the portal itself
//! makes before you log in — looking up an account by number to show its
//! balance and pay it. No credentials are involved.
//!
//! Two things gate the API and are handled here:
//! * an AWS WAF that rejects non-browser `User-Agent`s (we send a browser UA
//!   with a polite tool suffix), and
//! * the tenant selector header `X-Wipp-Id`.
//!
//! Some operations are **asynchronous** on the mainframe side: the request
//! returns `202 { requestId }` and you poll `GET /requests/{id}` until it flips
//! to `200` with the result. [`Wipp::await_request`] implements that loop.

use std::thread::sleep;
use std::time::Duration;

use pk_cli_core::transport::{require_secure_url, same_host_redirects, secure_redirects};
use serde_json::Value;

use pk_cli_auth::password_guard::{Unsigned, Why};
use pk_cli_core::Reason;
use pk_cli_secrets::Secret;

use crate::acct::AccountId;
use crate::error::AppError;

/// Production WIPP core API base (baked into the portal's own JS bundle).
pub const BASE: &str = "https://api.edmundsgovtech.cloud/wipp-core/v1";
/// wipp-core's proxy to the SunGard/FIS identity provider — used for login.
pub const FIS_PROXY: &str = "https://api.edmundsgovtech.cloud/wipp-core/proxy/fis";
/// Default tenant id — the Loxahatchee River District.
pub const DEFAULT_WIPP_ID: &str = "LOXA";
/// Public web origin (used to build portal deep links for `pay` / `open`).
pub const PORTAL_ORIGIN: &str = "https://wipp.edmundsgovtech.cloud";

/// A browser-shaped User-Agent with a polite tool suffix. The tenant's WAF
/// blocks obvious non-browser agents (a bare client string gets a 403), so we
/// present as a browser while still identifying the tool.
const UA: &str = concat!(
    "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 ",
    "(KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36 ",
    "loxahatchee-river-fl/",
    env!("CARGO_PKG_VERSION"),
);

/// How long to keep polling an async `/requests/{id}` before giving up.
const POLL_BUDGET: Duration = Duration::from_secs(20);
/// Delay between poll attempts.
const POLL_INTERVAL: Duration = Duration::from_millis(700);

/// Refuse a bill document URL off `https`. The portal supplies it, it holds the
/// account's document path, and the jar's cookies can go with it, so a response
/// that names plain `http` is the provider misbehaving: exit 5, not a usage error.
pub fn require_secure_document_url(url: &str) -> Result<(), AppError> {
    require_secure_url(url).map_err(|e| AppError::Upstream(e.to_string()))
}

/// Client bound to a single tenant (`wipp_id`).
pub struct Wipp {
    client: reqwest::blocking::Client,
    /// For the login, whose body holds the password. reqwest re-sends a body on a
    /// 307 or 308, and `secure_redirects` allows that to any https host. It shares
    /// the cookie jar, so the session it establishes reaches the other requests.
    login_client: reqwest::blocking::Client,
    wipp_id: String,
    /// [`BASE`], or a test's portal.
    base: String,
    /// [`FIS_PROXY`], or a test's portal.
    fis: String,
}

/// The test's portal on this machine, under `$LRFL_TEST_PORTAL`, in a build with the
/// feature `test-keys` alone, which no release has.
#[cfg(feature = "test-keys")]
fn test_portal() -> Option<String> {
    std::env::var("LRFL_TEST_PORTAL")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .map(|v| v.trim_end_matches('/').to_string())
}

#[cfg(not(feature = "test-keys"))]
fn test_portal() -> Option<String> {
    None
}

impl Wipp {
    pub fn new(wipp_id: String) -> Result<Self, AppError> {
        // The FIS login exchanges a session cookie (hop 1) for a JWT (hop 2).
        let jar = std::sync::Arc::new(reqwest::cookie::Jar::default());
        let client = |redirects| {
            reqwest::blocking::Client::builder()
                .user_agent(UA)
                .timeout(Duration::from_secs(25))
                .cookie_provider(jar.clone())
                .redirect(redirects)
                .build()
                .map_err(|e| AppError::Other(format!("failed to build HTTP client: {e}")))
        };
        Ok(Self {
            client: client(secure_redirects())?,
            login_client: client(same_host_redirects())?,
            wipp_id,
            base: test_portal().map_or_else(|| BASE.to_string(), |p| format!("{p}/wipp-core/v1")),
            fis: test_portal().map_or_else(|| FIS_PROXY.to_string(), |p| format!("{p}/fis")),
        })
    }

    pub fn wipp_id(&self) -> &str {
        &self.wipp_id
    }

    /// `GET {BASE}{path}` with the tenant header. `path` must be pre-encoded and
    /// begin with `/`. Returns `(status, parsed-json-or-null)`.
    fn get(&self, path: &str, query: &[(&str, &str)]) -> Result<(u16, Value), AppError> {
        let url = format!("{}{path}", self.base);
        let resp = self
            .client
            .get(&url)
            .header("X-Wipp-Id", &self.wipp_id)
            .header("Accept", "application/json, text/plain, */*")
            .query(query)
            .send()?;
        parse_response(resp)
    }

    /// `GET {BASE}{path}` with the tenant header and a bearer token, for
    /// authenticated (logged-in) endpoints.
    fn get_authed(&self, path: &str, bearer: &str) -> Result<(u16, Value), AppError> {
        let url = format!("{}{path}", self.base);
        let resp = self
            .client
            .get(&url)
            .header("X-Wipp-Id", &self.wipp_id)
            .header("Accept", "application/json, text/plain, */*")
            .bearer_auth(bearer)
            .send()?;
        parse_response(resp)
    }

    /// Map a non-success status + body into the right [`AppError`], for the
    /// endpoints where a plain GET is expected to succeed directly.
    fn require_ok(&self, status: u16, body: Value, ctx: &str) -> Result<Value, AppError> {
        match status {
            200 => Ok(body),
            404 => Err(AppError::NotFound(
                body_message(&body).unwrap_or_else(|| ctx.to_string()),
            )),
            _ => Err(AppError::Upstream(format!(
                "HTTP {status} from {ctx}: {}",
                body_message(&body).unwrap_or_else(|| "no detail".into())
            ))),
        }
    }

    /// Tenant configuration: district name, which services are billed, overpay
    /// limits, contact message, etc. `GET /metadata/{wippId}`.
    pub fn metadata(&self) -> Result<Value, AppError> {
        let (s, b) = self.get(&format!("/metadata/{}", self.wipp_id), &[])?;
        self.require_ok(s, b, "metadata")
    }

    /// Which bill types this tenant accepts. `GET /capabilities/{wippId}`.
    pub fn capabilities(&self) -> Result<Value, AppError> {
        let (s, b) = self.get(&format!("/capabilities/{}", self.wipp_id), &[])?;
        self.require_ok(s, b, "capabilities")
    }

    /// Feature flags & third-party integrations for the tenant.
    /// `GET /wipp/additional-metadata/{wippId}`.
    pub fn additional_metadata(&self) -> Result<Value, AppError> {
        let (s, b) = self.get(&format!("/wipp/additional-metadata/{}", self.wipp_id), &[])?;
        self.require_ok(s, b, "additional-metadata")
    }

    /// Full utility account record (owner, service location, and per-service
    /// charge detail). `GET /wippUtil/{encodedAccountId}`.
    pub fn utility_account(&self, id: &AccountId) -> Result<Value, AppError> {
        let (s, b) = self.get(&format!("/wippUtil/{}", id.encoded()), &[])?;
        match s {
            200 => Ok(b),
            401 | 404 => Err(AppError::NotFound(format!(
                "no utility account {}",
                id.dashed()
            ))),
            _ => Err(AppError::Upstream(format!(
                "HTTP {s} looking up account {}: {}",
                id.dashed(),
                body_message(&b).unwrap_or_else(|| "no detail".into())
            ))),
        }
    }

    /// Search utility accounts by street/property location. The district matches
    /// server-side (case-insensitive substring on the property location); no
    /// geocoding or third party is involved. `GET /wippUtil/search?propertyLoc=…`
    /// returns a Spring page (`{ content: [ … ], totalElements, … }`).
    pub fn search_by_location(&self, query: &str, size: u32) -> Result<Value, AppError> {
        let size = size.to_string();
        let (s, b) = self.get(
            "/wippUtil/search",
            &[("propertyLoc", query), ("size", &size)],
        )?;
        match s {
            200 => Ok(b),
            _ => Err(AppError::Upstream(format!(
                "HTTP {s} searching {query:?}: {}",
                body_message(&b).unwrap_or_else(|| "no detail".into())
            ))),
        }
    }

    /// Resolve the hosted PDF bill URL for an account's current bill.
    /// `GET /wippUtil/{id}/retrieveThirdPartyBillUrl?dueDate=YYYY-MM-DD` → `{ url }`
    /// (an onlinebiller.com document link). `due_date` must be the bill's current
    /// due date, taken from the account's charges.
    pub fn bill_url(&self, id: &AccountId, due_date: &str) -> Result<String, AppError> {
        let (s, b) = self.get(
            &format!("/wippUtil/{}/retrieveThirdPartyBillUrl", id.encoded()),
            &[("dueDate", due_date)],
        )?;
        let body = self.require_ok(s, b, "bill url")?;
        body.get("url")
            .and_then(Value::as_str)
            .filter(|u| !u.is_empty())
            .map(str::to_string)
            .ok_or_else(|| AppError::NotFound(format!("no bill available for {}", id.dashed())))
    }

    /// Download raw bytes from a URL (the hosted PDF bill). Uses the browser UA.
    ///
    /// Guards against the archive's "no document(s) found" placeholder — for
    /// unknown/expired periods, `docs.onlinebiller.com` returns a 200 HTML page
    /// with an error banner instead of an actual PDF. When the response fails
    /// the [`looks_like_real_pdf`] check, this returns [`AppError::NotFound`]
    /// so the CLI can tell the user the period isn't retained upstream.
    pub fn fetch_bill_pdf(&self, url: &str, due_date: &str) -> Result<Vec<u8>, AppError> {
        require_secure_document_url(url)?;
        let resp = self.client.get(url).send()?;
        let status = resp.status().as_u16();
        if !(200..300).contains(&status) {
            return Err(AppError::Upstream(format!(
                "HTTP {status} fetching the bill PDF for {due_date}"
            )));
        }
        let content_type = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        let bytes = resp.bytes()?.to_vec();
        if !looks_like_real_pdf(&bytes, &content_type) {
            return Err(AppError::NotFound(format!(
                "no bill PDF available for {due_date} — the district's document \
                 archive returned a placeholder ({} bytes, content-type: {})",
                bytes.len(),
                if content_type.is_empty() {
                    "unknown"
                } else {
                    &content_type
                }
            )));
        }
        Ok(bytes)
    }

    /// Download raw bytes from a URL. Used for hosted PDFs whose content-type
    /// is trusted (e.g. the current bill via [`Wipp::bill_url`], which the
    /// portal itself calls without a PDF-shape check).
    pub fn fetch_bytes(&self, url: &str) -> Result<Vec<u8>, AppError> {
        require_secure_document_url(url)?;
        let resp = self.client.get(url).send()?;
        let status = resp.status().as_u16();
        if !(200..300).contains(&status) {
            return Err(AppError::Upstream(format!(
                "HTTP {status} fetching the bill PDF"
            )));
        }
        Ok(resp.bytes()?.to_vec())
    }

    /// Per-service active/inactive status. This is an **async** mainframe call:
    /// submit, then poll. `GET /wippUtil/{id}/determineAccountStatus` → poll.
    pub fn account_status(&self, id: &AccountId) -> Result<Value, AppError> {
        let (s, b) = self.get(
            &format!("/wippUtil/{}/determineAccountStatus", id.encoded()),
            &[],
        )?;
        self.await_request(s, b, "account status")
    }

    /// Payment history since `after` (an ISO `YYYY-MM-DD` date).
    /// `GET /billingAccounts/wippUtil/{id}/payments?paymentsAfterDate=…`.
    pub fn payment_history(&self, id: &AccountId, after: &str) -> Result<Value, AppError> {
        let (s, b) = self.get(
            &format!("/billingAccounts/wippUtil/{}/payments", id.encoded()),
            &[("paymentsAfterDate", after)],
        )?;
        self.require_ok(s, b, "payment history")
    }

    /// Drive an async request to completion. The initial call either already
    /// returned `200` with the result, or `202 { requestId }` that we poll on
    /// `GET /requests/{id}` (also `202` while processing, `200` when done).
    fn await_request(&self, status: u16, body: Value, ctx: &str) -> Result<Value, AppError> {
        if status == 200 {
            return Ok(body);
        }
        if status != 202 {
            return Err(AppError::Upstream(format!(
                "HTTP {status} starting {ctx}: {}",
                body_message(&body).unwrap_or_else(|| "no detail".into())
            )));
        }
        let request_id = body
            .get("requestId")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::Other(format!("{ctx}: server did not return a requestId")))?
            .to_string();

        let deadline = std::time::Instant::now() + POLL_BUDGET;
        loop {
            let (s, b) = self.get(&format!("/requests/{request_id}"), &[])?;
            match s {
                200 => return Ok(b),
                202 => {
                    if std::time::Instant::now() >= deadline {
                        return Err(AppError::Upstream(format!(
                            "{ctx} was still processing after {}s",
                            POLL_BUDGET.as_secs()
                        )));
                    }
                    sleep(POLL_INTERVAL);
                }
                other => {
                    return Err(AppError::Upstream(format!(
                        "HTTP {other} polling {ctx}: {}",
                        body_message(&b).unwrap_or_else(|| "no detail".into())
                    )))
                }
            }
        }
    }

    /// Portal deep link to the guest account view (where "Pay Now" lives).
    pub fn account_view_url(&self, id: &AccountId) -> String {
        format!(
            "{PORTAL_ORIGIN}/view/wippUtil/{}?wippId={}",
            id.dashed(),
            self.wipp_id
        )
    }

    // --- Authenticated (logged-in) endpoints --------------------------------
    //
    // The Loxahatchee portal authenticates its users through the SunGard/FIS
    // ("Link2Gov") identity provider, proxied by wipp-core. Login is two hops
    // over one cookie session:
    //   1. POST {FIS_PROXY}/rest/1.0/sessions {loginName, password}  → session cookies
    //   2. GET  {FIS_PROXY}/rest/1.0/idptoken/openid-connect?...     → an `id_token` JWT
    // That JWT is then the `Authorization: Bearer` for the wipp-core API. The
    // client is built with a cookie store so hop 2 sees hop 1's session.

    /// Log in via the FIS session flow and return the resulting `id_token` (a
    /// short-lived JWT used as the bearer for authenticated calls). One request with the
    /// password; what an [`Unsigned`] says of it is kept by `send_password`, which alone
    /// calls this ([`crate::signin::Signin`]).
    pub fn fis_login(&self, login_name: &str, password: &Secret) -> Result<String, Unsigned> {
        self.fis_login_at(&self.fis, login_name, password.expose())
    }

    fn fis_login_at(
        &self,
        proxy: &str,
        login_name: &str,
        password: &str,
    ) -> Result<String, Unsigned> {
        // Hop 1: establish the session (Set-Cookie captured by the cookie store). The one
        // request with the password.
        let body = serde_json::json!({ "loginName": login_name, "password": password });
        let sent = self
            .login_client
            .post(format!("{proxy}/rest/1.0/sessions"))
            .header("X-Wipp-Id", &self.wipp_id)
            .header("api-type", "auth")
            .header("Accept", "application/json, text/plain, */*")
            .json(&body)
            .send();
        let resp = match sent {
            Ok(resp) => resp,
            // Nothing reached the portal.
            Err(e) if e.is_connect() || e.is_builder() => return Err(Unsigned::untried(e.into())),
            Err(e) => {
                let e = AppError::from(e).because(Reason::PasswordOutcomeUnknown);
                return Err(Unsigned::because(Why::OutcomeUnknown, e));
            }
        };
        let (s1, b1) = parse_response(resp).map_err(Unsigned::untried)?;
        if s1 != 200 {
            return Err(judged(s1, &b1));
        }

        // Hop 2: exchange the session for an OpenID id_token. The password was taken, so
        // what fails here says nothing of it.
        let (s2, b2) = parse_response(
            self.login_client
                .get(format!(
                    "{proxy}/rest/1.0/idptoken/openid-connect?client_id=Enroll.User"
                ))
                .header("X-Wipp-Id", &self.wipp_id)
                .header("api-type", "auth")
                .header("Accept", "application/json, text/plain, */*")
                .send()
                .map_err(|e| Unsigned::untried(e.into()))?,
        )
        .map_err(Unsigned::untried)?;
        if s2 != 200 {
            return Err(Unsigned::untried(AppError::Upstream(format!(
                "the portal took the password, but its token exchange failed: {}",
                fis_error(s2, &b2)
            ))));
        }
        b2.get("id_token")
            .and_then(Value::as_str)
            .filter(|t| !t.is_empty())
            .map(str::to_string)
            .ok_or_else(|| {
                Unsigned::untried(AppError::Upstream(
                    "the portal took the password, but returned no id_token".into(),
                ))
            })
    }

    /// Utility accounts linked to the logged-in user.
    /// `GET /accounts/billingAccounts` → `[{ wippId, accountType, accountId }]`.
    pub fn billing_accounts(&self, bearer: &str) -> Result<Value, AppError> {
        let (s, b) = self.get_authed("/accounts/billingAccounts", bearer)?;
        self.require_authed(s, b, "billing accounts")
    }

    /// Like [`Wipp::require_ok`] but maps `401`/`403` to an auth error so callers
    /// can prompt the user to log in again.
    fn require_authed(&self, status: u16, body: Value, ctx: &str) -> Result<Value, AppError> {
        match status {
            200 => Ok(body),
            401 | 403 => Err(AppError::Auth(format!(
                "session expired or unauthorized for {ctx} — run the command again"
            ))),
            404 => Err(AppError::NotFound(
                body_message(&body).unwrap_or_else(|| ctx.to_string()),
            )),
            _ => Err(AppError::Upstream(format!(
                "HTTP {status} from {ctx}: {}",
                body_message(&body).unwrap_or_else(|| "no detail".into())
            ))),
        }
    }
}

/// What hop 1's refusal says of the password. A 400 or 401 is the portal's answer to
/// wrong credentials, and a text with "lock" a locked login. An expired or temporary
/// password needs a person at the portal. A 500 is sometimes the portal's answer to wrong
/// credentials too, so it is not judged either way: one more try after the pause, then
/// none until a person acts. Any other status says nothing of the password.
fn judged(status: u16, body: &Value) -> Unsigned {
    let said = fis_error(status, body);
    let code = body.get("errorCode").and_then(Value::as_str).unwrap_or("");
    let text = body_message(body).unwrap_or_default().to_ascii_lowercase();
    let why = match (status, code) {
        (_, "CC0206" | "CC0219") => Why::NeedsPerson,
        (400 | 401 | 403, _) if text.contains("lock") => Why::Locked,
        (400 | 401, _) => Why::Refused,
        (500, _) => Why::OutcomeUnknown,
        _ => return Unsigned::untried(AppError::Upstream(format!("login failed: {said}"))),
    };
    let e = match why {
        Why::OutcomeUnknown => AppError::Upstream(format!("login failed: {said}")),
        _ => AppError::Auth(format!("login failed: {said}")),
    };
    Unsigned::because(why, e.because(why.reason()))
}

/// Turn a failed FIS login response into a friendly message. FIS surfaces some
/// states as `CCnnnn` error codes; a 400, 401 or 500 on hop 1 is almost always a
/// wrong login name or password.
fn fis_error(status: u16, body: &Value) -> String {
    let code = body.get("errorCode").and_then(Value::as_str).unwrap_or("");
    match code {
        "CC0206" => "password has expired — reset it in the portal".into(),
        "CC0219" => "a temporary password is set — finish resetting it in the portal".into(),
        _ => {
            let detail = body_message(body).unwrap_or_else(|| format!("HTTP {status}"));
            // Hop 1 rejects wrong credentials with a 400/401 (and occasionally a
            // 500); in every case the actionable cause is the same.
            if matches!(status, 400 | 401 | 500) {
                format!("{detail} — double-check your login name and password")
            } else {
                detail
            }
        }
    }
}

/// Read a blocking response into `(status, json-or-bare-string)`, treating 429
/// as a dedicated rate-limit error.
fn parse_response(resp: reqwest::blocking::Response) -> Result<(u16, Value), AppError> {
    let status = resp.status().as_u16();
    if status == 429 {
        return Err(AppError::Upstream(
            "rate limited by the portal (HTTP 429) — slow down and retry".into(),
        ));
    }
    let text = resp.text()?;
    // The API returns JSON on success and a bare `(NNN) message` string on some
    // errors; tolerate both so callers get a useful message.
    let value = serde_json::from_str::<Value>(&text).unwrap_or(Value::String(text));
    Ok((status, value))
}

/// Pull a human message out of an error body, whether it arrived as a JSON
/// `{message}` / `{error}` object or as the API's bare `(NNN) text` string.
fn body_message(body: &Value) -> Option<String> {
    if let Some(s) = body.as_str() {
        let s = s.trim();
        return (!s.is_empty()).then(|| s.to_string());
    }
    body.get("message")
        .or_else(|| body.get("error"))
        .and_then(Value::as_str)
        .map(str::to_string)
}

/// Sniff whether a response body is a real PDF (vs. the district's
/// document-archive HTML placeholder that `docs.onlinebiller.com` serves as
/// `200 text/html` when a requested due date isn't on file).
///
/// A body is treated as a real PDF when it either:
///   * starts with the `%PDF` magic bytes (authoritative — this is the format's
///     required file header, so a stray or misconfigured content-type can't
///     mask a good PDF); or
///   * has a `Content-Type` beginning with `application/pdf` **and** a
///     non-empty body (covers the rare server that trims the magic prefix or
///     wraps the bytes; an empty body with the right content-type is still
///     rejected — an empty PDF is not a real PDF).
///
/// `starts_with` (never `contains`) is deliberate: a text/html placeholder can
/// legitimately mention `%PDF` in its body without being a PDF.
fn looks_like_real_pdf(bytes: &[u8], content_type: &str) -> bool {
    if bytes.starts_with(b"%PDF") {
        return true;
    }
    !bytes.is_empty() && content_type.trim_start().starts_with("application/pdf")
}

#[cfg(test)]
mod tests {
    use super::{looks_like_real_pdf, require_secure_document_url, Wipp};

    /// A stub on 127.0.0.1. Answers each request with `respond(request)` as a raw
    /// HTTP response, and keeps each request so a test can see what arrived.
    fn stub(
        respond: impl Fn(&str) -> String + Send + 'static,
    ) -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = seen.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut raw = Vec::new();
                let mut buf = [0u8; 4096];
                let request = loop {
                    let n = stream.read(&mut buf).unwrap_or(0);
                    raw.extend_from_slice(&buf[..n]);
                    let text = String::from_utf8_lossy(&raw).into_owned();
                    let complete = text.split_once("\r\n\r\n").is_some_and(|(head, body)| {
                        let length = head
                            .lines()
                            .find_map(|l| {
                                let (name, value) = l.split_once(':')?;
                                name.eq_ignore_ascii_case("content-length")
                                    .then(|| value.trim().parse::<usize>().ok())?
                            })
                            .unwrap_or(0);
                        body.len() >= length
                    });
                    if n == 0 || complete {
                        break text;
                    }
                };
                let response = respond(&request);
                log.lock().unwrap().push(request);
                let _ = stream.write_all(response.as_bytes());
            }
        });
        (base, seen)
    }

    fn redirect_to(location: &str) -> String {
        format!("HTTP/1.1 302 Found\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
    }

    fn ok_json(body: &str) -> String {
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
    }

    #[test]
    fn a_password_is_not_re_sent_to_another_host_on_a_307() {
        let (other, reached) = stub(|_| {
            "HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string()
        });
        let target = format!("{other}/collect");
        let (base, _) = stub(move |_| {
            format!("HTTP/1.1 307 Temporary Redirect\r\nLocation: {target}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
        });
        let err = Wipp::new("LOXA".into())
            .unwrap()
            .fis_login_at(&base, "user", "dummy-password")
            .unwrap_err()
            .error;
        assert!(err.to_string().contains("another host"), "{err}");
        assert!(reached.lock().unwrap().is_empty());
    }

    #[test]
    fn a_redirect_that_leaves_https_is_refused() {
        let (base, seen) = stub(|_| redirect_to("http://docs.example.invalid/bill"));
        let err = Wipp::new("LOXA".into())
            .unwrap()
            .fetch_bytes(&format!("{base}/start"))
            .unwrap_err();
        assert!(err.to_string().contains("leaves https"), "{err}");
        assert_eq!(seen.lock().unwrap().len(), 1);
    }

    #[test]
    fn a_document_url_on_this_machine_is_fetched() {
        let (base, _) = stub(|_| ok_json("%PDF-1.7"));
        let bytes = Wipp::new("LOXA".into())
            .unwrap()
            .fetch_bytes(&format!("{base}/bill"))
            .unwrap();
        assert_eq!(bytes, b"%PDF-1.7");
    }

    #[test]
    fn the_document_guard_takes_https_and_this_machine_only() {
        for url in ["https://docs.example.invalid/b", "http://127.0.0.1:9/b"] {
            assert!(require_secure_document_url(url).is_ok(), "{url}");
        }
        for url in ["ftp://docs.example.invalid/b", "not a url"] {
            assert!(require_secure_document_url(url).is_err(), "{url}");
        }
    }

    /// The portal names the document URL, so a response naming plain http must
    /// not be fetched. This host resolves nowhere, and `only https` is the guard's
    /// wording, so a network failure can't pass for the refusal.
    #[test]
    fn a_document_url_off_https_is_refused_before_anything_is_sent() {
        let api = Wipp::new("LOXA".into()).unwrap();
        let url = "http://docs.example.invalid/bill?account=1234567";
        for err in [
            api.fetch_bytes(url).unwrap_err(),
            api.fetch_bill_pdf(url, "2026-01-01").unwrap_err(),
        ] {
            assert_eq!(err.exit_code(), 5, "{err}");
            assert!(err.to_string().contains("only https"), "{err}");
            assert!(!err.to_string().contains("1234567"), "{err}");
        }
    }

    /// The happy path: real PDF bytes, correct `application/pdf` type.
    #[test]
    fn real_pdf_bytes_with_application_pdf_content_type_pass() {
        let bytes = b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n2 0 obj\n";
        assert!(looks_like_real_pdf(bytes, "application/pdf"));
    }

    /// Some CDN/S3 configurations serve PDFs as octet-stream. The magic bytes
    /// override the content-type so the caller still writes the file.
    #[test]
    fn real_pdf_bytes_with_octet_stream_content_type_pass() {
        let bytes = b"%PDF-1.4\n";
        assert!(looks_like_real_pdf(bytes, "application/octet-stream"));
    }

    /// The exact observed placeholder: a 200 HTML error page from
    /// `docs.onlinebiller.com` when the due date isn't on file. This is the
    /// case the guard exists to catch — regressing it would save a
    /// ~366-byte HTML file as `.pdf`.
    #[test]
    fn html_placeholder_with_text_html_content_type_is_rejected() {
        let placeholder = b"<!DOCTYPE html><html><head><link rel=\"stylesheet\" \
            type=\"text/css\" href=\"css/infosend.css\"></head><body>\
            <div id=\"logo\"></div><table class=\"DocumentList\"><tr><td \
            id=\"error_message\" class=\"error_message\">An error has occurred, \
            please contact Loxahatchee River District support with the following \
            information:<br><br>No document(s) found.</td></tr></table></body></html>";
        assert!(!looks_like_real_pdf(
            placeholder,
            "text/html; charset=UTF-8"
        ));
    }

    /// An empty body served with `application/pdf` is not a real PDF — refusing
    /// it means an empty file never gets written and the caller sees the same
    /// "no bill available" `NotFound` the archive placeholder would produce.
    #[test]
    fn empty_bytes_with_application_pdf_content_type_are_rejected() {
        assert!(!looks_like_real_pdf(b"", "application/pdf"));
    }

    /// Regression guard: HTML that happens to mention `%PDF` in its body (e.g.
    /// documentation or an error page quoting a filename) must NOT be treated
    /// as a real PDF. This is why the magic check uses `starts_with`, never
    /// `contains`.
    #[test]
    fn html_with_embedded_pdf_string_is_rejected() {
        let body = b"<html><body>Attach a %PDF-1.7 file to submit.</body></html>";
        assert!(!looks_like_real_pdf(body, "text/html"));
    }

    /// A PDF byte body with no content-type header still passes on magic alone —
    /// matches the observed behavior of `docs.onlinebiller.com` for legitimate
    /// bills. Guards against an over-strict future rewrite that would drop the
    /// magic short-circuit.
    #[test]
    fn real_pdf_bytes_with_missing_content_type_pass() {
        assert!(looks_like_real_pdf(b"%PDF-1.7\n", ""));
    }

    /// Every row of the mapping, the order of the arms included: an expired or
    /// temporary password needs a person whatever the status says.
    #[test]
    fn each_answer_of_hop_one_is_judged_as_the_readme_says() {
        use pk_cli_auth::password_guard::Why;
        use serde_json::json;
        let locked = json!({"message": "The user account is locked"});
        for (status, body, why) in [
            (400, json!({}), Some(Why::Refused)),
            (401, json!({}), Some(Why::Refused)),
            (400, locked.clone(), Some(Why::Locked)),
            (401, locked.clone(), Some(Why::Locked)),
            (403, locked.clone(), Some(Why::Locked)),
            (403, json!({}), None),
            (400, json!({"errorCode": "CC0206"}), Some(Why::NeedsPerson)),
            (401, json!({"errorCode": "CC0219"}), Some(Why::NeedsPerson)),
            (
                400,
                json!({"errorCode": "CC0206", "message": "locked"}),
                Some(Why::NeedsPerson),
            ),
            (500, json!({}), Some(Why::OutcomeUnknown)),
            (503, json!({}), None),
            (302, json!({}), None),
        ] {
            assert_eq!(super::judged(status, &body).why, why, "{status} {body}");
        }
    }
}
