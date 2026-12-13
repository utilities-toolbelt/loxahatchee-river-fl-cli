//! The binary against a portal of the test's own on 127.0.0.1: which password is sent,
//! how often, and above all what is not sent a second time. The keychain is files in a
//! temporary home, and every value is invented.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use assert_cmd::assert::Assert;
use assert_cmd::Command;
use serde_json::{json, Value};

/// What the portal does with the password at hop 1.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Answer {
    Session,
    Wrong,
    Locked,
    /// A 500, which the portal sometimes gives for wrong credentials too.
    Ambiguous,
    /// A 503: nothing said of the password.
    Down,
    /// An expired password (`CC0206`): a person must reset it at the portal.
    Expired,
}

struct Portal {
    url: String,
    answer: Arc<Mutex<Answer>>,
    /// Each login name and password that was sent.
    sent: Arc<Mutex<Vec<(String, String)>>>,
}

impl Portal {
    fn start(answer: Answer) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let portal = Portal {
            url: format!("http://{}", listener.local_addr().unwrap()),
            answer: Arc::new(Mutex::new(answer)),
            sent: Arc::default(),
        };
        let (answer, sent) = (portal.answer.clone(), portal.sent.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (answer, sent) = (*answer.lock().unwrap(), sent.clone());
                std::thread::spawn(move || serve(stream, answer, &sent));
            }
        });
        portal
    }

    fn answers(&self, answer: Answer) {
        *self.answer.lock().unwrap() = answer;
    }

    fn sent(&self) -> usize {
        self.sent.lock().unwrap().len()
    }

    fn last(&self) -> Option<(String, String)> {
        self.sent.lock().unwrap().last().cloned()
    }
}

fn serve(mut stream: TcpStream, answer: Answer, sent: &Mutex<Vec<(String, String)>>) {
    let mut raw = Vec::new();
    let mut buffer = [0; 4096];
    let (head, body) = loop {
        let n = stream.read(&mut buffer).unwrap_or(0);
        raw.extend_from_slice(&buffer[..n]);
        let text = String::from_utf8_lossy(&raw).to_string();
        if let Some((head, body)) = text.split_once("\r\n\r\n") {
            let length = head
                .lines()
                .find_map(|l| {
                    let (k, v) = l.split_once(':')?;
                    k.eq_ignore_ascii_case("content-length")
                        .then(|| v.trim().parse::<usize>().ok())?
                })
                .unwrap_or(0);
            if body.len() >= length {
                break (head.to_string(), body.to_string());
            }
        }
        if n == 0 {
            return;
        }
    };
    let path = head.split(' ').nth(1).unwrap_or("").to_string();
    let (mut status, mut extra) = ("200 OK", String::new());
    let reply = if path.ends_with("/fis/rest/1.0/sessions") {
        let v: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
        let field = |k: &str| v[k].as_str().unwrap_or("").to_string();
        sent.lock()
            .unwrap()
            .push((field("loginName"), field("password")));
        match answer {
            Answer::Session => {
                extra = "Set-Cookie: fis=live; Path=/\r\n".into();
                json!({})
            }
            Answer::Wrong => {
                status = "400 Bad Request";
                json!({"message": "Invalid credentials"})
            }
            Answer::Locked => {
                status = "400 Bad Request";
                json!({"message": "The user account is locked"})
            }
            Answer::Ambiguous => {
                status = "500 Internal Server Error";
                json!({})
            }
            Answer::Down => {
                status = "503 Service Unavailable";
                json!({})
            }
            Answer::Expired => {
                status = "400 Bad Request";
                json!({"errorCode": "CC0206"})
            }
        }
    } else if path.contains("/fis/rest/1.0/idptoken/openid-connect") {
        // header.payload.signature, the payload naming the login.
        // `{}`, `{"email":"me@example.com"}` and `sig`, in base64.
        let token = ["e30", "eyJlbWFpbCI6Im1lQGV4YW1wbGUuY29tIn0", "c2ln"].join(".");
        json!({ "id_token": token })
    } else if path.ends_with("/accounts/billingAccounts") {
        if !head.to_ascii_lowercase().contains("authorization: bearer") {
            status = "401 Unauthorized";
            json!({})
        } else {
            json!([{"wippId": "LOXA", "accountType": "UTILITY", "accountId": "1234567-8"}])
        }
    } else if path.contains("/wippUtil/") {
        serde_json::from_str(include_str!("fixtures/utility_account.json")).unwrap()
    } else {
        status = "404 Not Found";
        json!({})
    };
    let reply = reply.to_string();
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\n{extra}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
        reply.len()
    );
}

struct Home {
    dir: tempfile::TempDir,
    portal: String,
}

impl Home {
    /// As the release before profiles left it: the login and the account in plain files,
    /// and the password in the keychain item named by the login.
    fn before_profiles(portal: &Portal) -> Self {
        let home = Home {
            dir: tempfile::tempdir().unwrap(),
            portal: portal.url.clone(),
        };
        home.write("loxahatchee-cli/session-email", "me@example.com");
        home.write("loxahatchee-cli/account", "1234567-8");
        home.write("lrfl/test-keys/me@example.com", "dummy-one");
        home
    }

    fn adopted(portal: &Portal) -> Self {
        let home = Self::before_profiles(portal);
        home.lrfl(&["profiles", "adopt", "home"]).success();
        home
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.dir.path().join(rel)
    }

    fn write(&self, rel: &str, value: &str) {
        let path = self.path(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, value).unwrap();
    }

    fn item(&self, login: &str) -> Option<String> {
        std::fs::read_to_string(self.path("lrfl/test-keys").join(login)).ok()
    }

    fn lrfl(&self, args: &[&str]) -> Assert {
        self.lrfl_with(args, "")
    }

    fn lrfl_with(&self, args: &[&str], stdin: &str) -> Assert {
        self.lrfl_at(args, stdin, None)
    }

    /// At `now`, Unix seconds, on the tests' clock.
    fn lrfl_at(&self, args: &[&str], stdin: &str, now: Option<u64>) -> Assert {
        let mut cmd = Command::cargo_bin("lrfl").unwrap();
        cmd.env_remove("LRFL_TEST_NOW");
        if let Some(now) = now {
            cmd.env("LRFL_TEST_NOW", now.to_string());
        }
        cmd.env("HOME", self.dir.path())
            .env("XDG_CONFIG_HOME", self.dir.path())
            .env("LRFL_TEST_KEYS", "1")
            .env("LRFL_TEST_PORTAL", &self.portal)
            .env_remove("LRFL_EMAIL")
            .env_remove("LRFL_PASSWORD")
            .env_remove("LRFL_ACCOUNT")
            .args(args)
            .write_stdin(stdin)
            .assert()
    }

    /// A read with the login as profile `home`: the exit code and the error's reason.
    fn read(&self) -> (i32, String) {
        let out = self.lrfl(&["--profile", "home", "--json", "accounts"]);
        let out = out.get_output();
        let v: Value = serde_json::from_slice(&out.stdout).unwrap_or(Value::Null);
        let reason = v["error"]["reason"].as_str().unwrap_or("").to_string();
        (out.status.code().unwrap(), reason)
    }
}

fn text(assert: &Assert) -> String {
    let out = assert.get_output();
    String::from_utf8_lossy(&[out.stdout.clone(), out.stderr.clone()].concat()).to_string()
}

/// A guest read of a named account sends no password and reads nothing stored: with
/// every key and setting out of reach, it still works, with or without profiles. That
/// keeps utiman's calls working with either release.
#[test]
fn a_named_account_needs_no_profile_and_reads_no_keychain_item() {
    let portal = Portal::start(Answer::Session);
    let home = Home::adopted(&portal);
    // Nothing under lrfl/ can be read: any key read would fail the command.
    std::fs::remove_dir_all(home.path("lrfl")).unwrap();
    home.write("lrfl", "not a directory");
    for args in [
        &["--json", "balance", "1234567-8"][..],
        &["--json", "account", "1234567-8"],
        &["--profile", "home", "--json", "balance", "1234567-8"],
    ] {
        home.lrfl(args).success();
    }
    assert_eq!(portal.sent(), 0);
}

#[test]
fn a_command_without_a_profile_names_them_and_sends_nothing() {
    let portal = Portal::start(Answer::Session);
    let home = Home::before_profiles(&portal);
    let said = text(&home.lrfl(&["accounts"]).code(2));
    assert!(said.contains("profiles adopt"), "{said}");
    home.lrfl(&["profiles", "adopt", "home"]).success();
    for args in [
        &["accounts"][..],
        &["balance"],
        &["auth", "status"],
        &["auth", "login"],
        &["auth", "logout"],
        &["auth", "retry", "--force"],
        &["config", "set-account", "1234567-8"],
    ] {
        let said = text(&home.lrfl(args).code(2));
        assert!(
            said.contains("--profile") && said.contains("home"),
            "{args:?}: {said}"
        );
    }
    assert_eq!(portal.sent(), 0);
    for args in [
        &["profiles", "list"][..],
        &["info"],
        &["config", "show"],
        &["district", "--help"],
    ] {
        home.lrfl(args).success();
    }
}

/// Adopting moves nothing, and the release before profiles finds its files and its item.
#[test]
fn the_adopted_login_stays_where_the_release_before_finds_it() {
    let portal = Portal::start(Answer::Session);
    let home = Home::adopted(&portal);
    assert_eq!(home.read().0, 0);
    assert_eq!(
        portal.last(),
        Some(("me@example.com".into(), "dummy-one".into()))
    );
    assert_eq!(home.item("me@example.com").as_deref(), Some("dummy-one"));
    let read = |f: &str| std::fs::read_to_string(home.path(f)).unwrap();
    assert_eq!(read("loxahatchee-cli/session-email"), "me@example.com");
    assert_eq!(read("loxahatchee-cli/account"), "1234567-8");
    // The profile's account is the one saved before profiles.
    home.lrfl(&["--profile", "home", "--json", "balance"])
        .success();
    let shown = home
        .lrfl(&["--profile", "home", "--json", "config", "show"])
        .success();
    let v: Value = serde_json::from_slice(&shown.get_output().stdout).unwrap();
    assert_eq!(v["email"], "me@example.com");
    assert_eq!(v["default_account"], "1234567-8");
}

/// Each answer to the password, the reason a later command stops with, and how often the
/// password goes out in three commands.
#[test]
fn a_password_that_did_not_sign_in_is_not_sent_again() {
    for (answer, reason, code, sent) in [
        (Answer::Wrong, "password_refused", 3, 1),
        (Answer::Locked, "account_locked", 3, 1),
        (Answer::Expired, "password_needs_person", 3, 1),
        // Once more after the pause, which three commands in a row do not reach.
        (Answer::Ambiguous, "password_outcome_unknown", 5, 1),
        // Not judged: the next command tries again.
        (Answer::Down, "", 5, 3),
    ] {
        let portal = Portal::start(answer);
        let home = Home::adopted(&portal);
        let first = home.read();
        assert_eq!(first.0, code, "{answer:?}");
        for _ in 0..2 {
            let later = home.read();
            if answer != Answer::Down {
                assert_eq!(later.1, reason, "{answer:?}");
            }
        }
        assert_eq!(portal.sent(), sent, "{answer:?}");
        let out = home.lrfl(&["--profile", "home", "--json", "auth", "status"]);
        let v: Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
        match answer {
            Answer::Down => assert!(v.get("password_block").is_none(), "{v}"),
            _ => assert_eq!(v["password_block"]["reason"], reason, "{v}"),
        }
    }
}

/// A refused password waits for a person: another password, or one more try.
#[test]
fn a_refused_password_needs_a_new_one_or_a_retry() {
    let portal = Portal::start(Answer::Wrong);
    let home = Home::adopted(&portal);
    assert_eq!(home.read().1, "password_refused");
    home.lrfl(&["--profile", "home", "auth", "retry"]).code(6);
    assert_eq!(portal.sent(), 1);

    portal.answers(Answer::Session);
    let retry = ["--profile", "home", "--json", "auth", "retry", "--force"];
    let v: Value =
        serde_json::from_slice(&home.lrfl(&retry).success().get_output().stdout).unwrap();
    assert_eq!(v["sent"], true, "{v}");
    let v: Value =
        serde_json::from_slice(&home.lrfl(&retry).success().get_output().stdout).unwrap();
    assert_eq!(v["sent"], false);
    assert_eq!(portal.sent(), 2);
    assert_eq!(home.read().0, 0);
}

/// A new password is stored with the try it gets: refused, it is on record and not sent
/// again; taken, it is the one that is stored, in the adopted item.
#[test]
fn a_new_password_is_stored_with_its_try() {
    let portal = Portal::start(Answer::Wrong);
    let home = Home::adopted(&portal);
    let login = ["--profile", "home", "auth", "login"];
    home.lrfl_with(&login, "dummy-two\n").code(3);
    assert_eq!(
        portal.last(),
        Some(("me@example.com".into(), "dummy-two".into()))
    );
    assert_eq!(home.read().1, "password_refused");
    assert_eq!(portal.sent(), 1);
    portal.answers(Answer::Session);
    home.lrfl_with(&login, "dummy-three\n").success();
    assert_eq!(home.item("me@example.com").as_deref(), Some("dummy-three"));
    assert_eq!(home.read().0, 0);
}

/// Two logins, each with its own login name, password and record.
#[test]
fn profiles_keep_their_passwords_apart() {
    let portal = Portal::start(Answer::Session);
    let home = Home::adopted(&portal);
    home.lrfl(&["profiles", "add", "work"]).success();
    let work = |args: &[&str], stdin: &str| {
        home.lrfl_with(&[&["--profile", "work"][..], args].concat(), stdin)
    };
    work(
        &["auth", "login", "--email", "you@example.com"],
        "dummy-two\n",
    )
    .success();
    assert_eq!(
        portal.last(),
        Some(("you@example.com".into(), "dummy-two".into()))
    );
    assert_eq!(home.item("you@example.com"), None, "in the vault");
    let said = text(&work(&["auth", "login", "--email", "other@example.com"], "x\n").code(2));
    assert!(said.contains("another profile"), "{said}");
    work(&["auth", "logout"], "").success();
    work(&["--json", "accounts"], "").code(3);
    assert_eq!(home.read().0, 0);
    home.lrfl(&["profiles", "remove", "home", "--force"])
        .success();
    assert_eq!(home.item("me@example.com"), None);
}

/// `auth logout` sends nothing: the portal keeps no session to end.
#[test]
fn a_logout_sends_nothing() {
    let portal = Portal::start(Answer::Session);
    let home = Home::adopted(&portal);
    home.lrfl(&["--profile", "home", "auth", "logout"])
        .success();
    assert_eq!(home.item("me@example.com"), None);
    assert_eq!(portal.sent(), 0);
}

/// `auth reset` takes the passwords from before profiles with the vault, so a refused
/// password does not outlive its record.
#[test]
fn a_reset_takes_the_adopted_password_with_its_record() {
    let portal = Portal::start(Answer::Wrong);
    let home = Home::adopted(&portal);
    assert_eq!(home.read().1, "password_refused");
    home.lrfl(&["auth", "reset", "--force"]).success();
    assert_eq!(home.item("me@example.com"), None);
    // No password and no record of one: nothing is held back, nothing is sent.
    assert_eq!(home.read(), (3, "no_credential".to_string()));
    let out = home.lrfl(&["--profile", "home", "--json", "auth", "status"]);
    let v: Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
    assert!(v.get("password_block").is_none(), "{v}");
    assert_eq!(v["credential_in_keychain"], false, "{v}");
    assert_eq!(portal.sent(), 1);
}

/// A 500 at the sign-in is not judged: one more try once the pause has passed, then
/// none until a person acts. Exactly two sends.
#[test]
fn an_unknown_outcome_gets_one_more_try_after_the_pause_then_none() {
    let portal = Portal::start(Answer::Ambiguous);
    let home = Home::adopted(&portal);
    let at = |now: u64| {
        let out = home.lrfl_at(&["--profile", "home", "--json", "accounts"], "", Some(now));
        let v: Value = serde_json::from_slice(&out.get_output().stdout).unwrap_or(Value::Null);
        v["error"]["reason"].as_str().unwrap_or("").to_string()
    };
    let t = 1_800_000_000;
    at(t);
    assert_eq!(portal.sent(), 1);
    assert_eq!(at(t + 60), "password_outcome_unknown");
    assert_eq!(portal.sent(), 1, "sent again within the pause");
    at(t + 16 * 60);
    assert_eq!(portal.sent(), 2, "not sent once more after the pause");
    for later in [t + 17 * 60, t + 24 * 3600] {
        assert_eq!(at(later), "password_outcome_unknown");
    }
    assert_eq!(portal.sent(), 2, "sent a third time");
}

/// The account of the release before profiles is taken over once, at `profiles adopt`;
/// `config clear` then clears it for good, and says the old file still names one.
#[test]
fn the_earlier_account_is_taken_once_and_clears_for_good() {
    let portal = Portal::start(Answer::Session);
    let home = Home::adopted(&portal);
    let shown = |home: &Home| {
        let out = home.lrfl(&["--profile", "home", "--json", "config", "show"]);
        serde_json::from_slice::<Value>(&out.success().get_output().stdout).unwrap()
    };
    assert_eq!(shown(&home)["default_account"], "1234567-8");
    // The adopt and the account are one write of config.json: both are in it.
    let cfg = std::fs::read_to_string(home.path("loxahatchee-cli/config.json")).unwrap();
    let cfg: Value = serde_json::from_str(&cfg).unwrap();
    let found = cfg.to_string();
    assert!(
        found.contains("\"seeded\":true") && found.contains("1234567-8"),
        "{cfg}"
    );
    let said = text(
        &home
            .lrfl(&["--profile", "home", "config", "clear"])
            .success(),
    );
    assert!(said.contains("still names 1234567-8"), "{said}");
    assert!(shown(&home)["default_account"].is_null());
    // Another profile change does not bring it back.
    home.lrfl(&["profiles", "add", "work"]).success();
    assert!(shown(&home)["default_account"].is_null());
    let v: Value = serde_json::from_slice(
        &home
            .lrfl(&["--json", "config", "show"])
            .success()
            .get_output()
            .stdout,
    )
    .unwrap();
    assert_eq!(v["profiles"], json!(["home", "work"]), "{v}");
    assert!(
        v.get("email").is_none() && v["default_account"].is_null(),
        "{v}"
    );
}

/// What the releases before 0.9.0 took: `--email` on another command is refused with
/// the way on, and a removed variable is named once on stderr.
#[test]
fn what_is_no_longer_taken_says_what_to_do_instead() {
    let portal = Portal::start(Answer::Session);
    let home = Home::adopted(&portal);
    let said = text(
        &home
            .lrfl(&["--email", "me@example.com", "balance", "1234567-8"])
            .code(2),
    );
    assert!(said.contains("auth login --email"), "{said}");
    let out = Command::cargo_bin("lrfl")
        .unwrap()
        .env("HOME", home.dir.path())
        .env("XDG_CONFIG_HOME", home.dir.path())
        .env("LRFL_TEST_KEYS", "1")
        .env("LRFL_TEST_PORTAL", &home.portal)
        .env("LRFL_ACCOUNT", "1234567-8")
        .args(["--json", "balance", "1234567-8"])
        .assert()
        .success();
    let stderr = String::from_utf8_lossy(&out.get_output().stderr).to_string();
    assert_eq!(
        stderr.matches("$LRFL_ACCOUNT is no longer read").count(),
        1,
        "{stderr}"
    );
}
