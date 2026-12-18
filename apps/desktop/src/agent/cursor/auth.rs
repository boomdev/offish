//! Browser sign-in for the Cursor CLI, stored in the same secret service as
//! the ChatGPT account but under a separate entry.

use crate::platform;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use std::{
    env,
    fs::File,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const WEBSITE: &str = "https://cursor.com";
const API: &str = "https://api2.cursor.sh";
const MAX_RESPONSE: usize = 256 * 1024;

#[derive(Clone)]
pub struct AccountStore(PathBuf);

#[derive(Serialize, Deserialize)]
struct Account {
    subject: String,
    token: String,
    refresh: String,
    expires_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    dpop_key: Option<String>,
}

pub(super) struct Material {
    pub token: String,
    pub refresh: String,
    pub dpop_key: Option<String>,
    pub subject: String,
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Binding {
    pub subject: String,
    token_hash: Option<[u8; 32]>,
}

impl Binding {
    fn new(subject: &str, token: &str) -> Self {
        Self {
            subject: subject.into(),
            token_hash: (!persistent_identity(subject)).then(|| Sha256::digest(token).into()),
        }
    }
}

impl Material {
    pub(super) fn binding(&self) -> Binding {
        Binding::new(&self.subject, &self.token)
    }
}

#[derive(Deserialize)]
struct PollBody {
    #[serde(rename = "accessToken")]
    access_token: String,
    #[serde(rename = "refreshToken")]
    refresh_token: String,
    #[serde(default, rename = "authId")]
    auth_id: Option<String>,
    #[serde(default, rename = "dpopKey")]
    dpop_key: Option<String>,
}

#[derive(Deserialize)]
struct RefreshBody {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
}

struct Attempt {
    uuid: String,
    verifier: String,
    challenge: String,
}

impl AccountStore {
    pub fn new(path: PathBuf) -> Self {
        Self(path)
    }

    pub fn connected(&self) -> io::Result<bool> {
        let _lock = self.lock()?;
        Ok(load::<Account>(&self.0, "cursor-account")?.is_some())
    }

    pub fn disconnect(&self) -> io::Result<()> {
        let _lock = self.lock()?;
        if lookup(&self.0, "cursor-account")?.is_some() {
            service(&self.0, "clear", "cursor-account", None)?;
        }
        Ok(())
    }

    pub fn connect(&self) -> io::Result<()> {
        let _lock = self.lock()?;
        let previous: Option<Account> = load(&self.0, "cursor-account")?;
        let attempt = Attempt::new()?;
        register_intent(&attempt)?;
        browser(&attempt.url())?;
        let polled = poll(&attempt)?;
        let subject = subject_of(&polled.access_token)
            .filter(|subject| persistent_identity(subject))
            .or_else(|| polled.auth_id.filter(|id| persistent_identity(id)))
            .unwrap_or_else(|| "cursor".into());
        if previous
            .as_ref()
            .is_some_and(|old| old.subject != subject && old.subject != "cursor")
        {
            return Err(io::Error::other(
                "Choose the connected Cursor account or disconnect it first.",
            ));
        }
        let account = Account {
            subject,
            expires_at: expiry(&polled.access_token).unwrap_or(0),
            token: require_token(polled.access_token)?,
            refresh: require_token(polled.refresh_token)?,
            dpop_key: polled.dpop_key.filter(|key| valid_token(key)),
        };
        save(&self.0, "cursor-account", &account)
    }

    pub(super) fn material(&self) -> io::Result<Material> {
        if let Some(material) = fixture_material() {
            return Ok(material);
        }
        let _lock = self.lock()?;
        let mut saved = self.saved_account()?;
        if needs_refresh(&saved) {
            saved = refresh(saved)?;
            save(&self.0, "cursor-account", &saved)?;
        }
        Ok(Material {
            token: saved.token,
            refresh: saved.refresh,
            dpop_key: saved.dpop_key,
            subject: saved.subject,
        })
    }

    pub(super) fn binding(&self) -> io::Result<Binding> {
        if let Some(material) = fixture_material() {
            return Ok(material.binding());
        }
        let _lock = self.lock()?;
        let saved = self.saved_account()?;
        Ok(Binding::new(&saved.subject, &saved.token))
    }

    fn saved_account(&self) -> io::Result<Account> {
        load(&self.0, "cursor-account")?
            .ok_or_else(|| io::Error::other("Connect your Cursor account first."))
    }

    /// Keeps a refresh token the CLI rotated during a turn.
    pub(super) fn store_rotation(
        &self,
        previous_refresh: &str,
        access: &str,
        refresh: &str,
    ) -> io::Result<()> {
        if fixture_material().is_some() {
            return Ok(());
        }
        let _lock = self.lock()?;
        let Some(mut saved) = load::<Account>(&self.0, "cursor-account")? else {
            return Ok(());
        };
        if saved.refresh != previous_refresh || saved.refresh == refresh {
            return Ok(());
        }
        saved.token = require_token(access.to_owned())?;
        saved.refresh = require_token(refresh.to_owned())?;
        saved.expires_at = expiry(&saved.token).unwrap_or(0);
        save(&self.0, "cursor-account", &saved)
    }

    fn lock(&self) -> io::Result<(File, platform::Lock)> {
        platform::create_private_dir(&self.0, true).map_err(|_| auth_error())?;
        let directory =
            platform::open_with(std::fs::OpenOptions::new().read(true), &self.0, true, false)
                .map_err(|_| auth_error())?;
        if !platform::private(&directory).map_err(|_| auth_error())? {
            return Err(auth_error());
        }
        let lock = platform::try_lock(&directory)
            .map_err(|_| io::Error::other("Another Cursor account operation is in progress."))?;
        Ok((directory, lock))
    }
}

fn fixture_material() -> Option<Material> {
    #[cfg(test)]
    if let Ok(token) = env::var("OFFISH_CURSOR_FIXTURE_TOKEN") {
        if valid_token(&token) {
            let subject =
                env::var("OFFISH_CURSOR_FIXTURE_SUBJECT").unwrap_or_else(|_| "fixture".into());
            if !valid_token(&subject) {
                return None;
            }
            return Some(Material {
                token,
                refresh: "fixture-refresh".into(),
                dpop_key: None,
                subject,
            });
        }
    }
    #[cfg(not(test))]
    let _ = env::var("OFFISH_CURSOR_FIXTURE_TOKEN");
    None
}

impl Attempt {
    fn new() -> io::Result<Self> {
        let verifier = random_token()?;
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        Ok(Self {
            uuid: uuid()?,
            verifier,
            challenge,
        })
    }

    fn url(&self) -> String {
        format!(
            "{WEBSITE}/loginDeepControl?challenge={}&uuid={}&mode=login&redirectTarget=cli&supportsSelectedTeamLogin=true",
            &self.challenge, &self.uuid
        )
    }
}

fn register_intent(attempt: &Attempt) -> io::Result<()> {
    let body = serde_json::json!({
        "uuid": attempt.uuid,
        "challenge": attempt.challenge,
        "deviceName": "Offish",
        "platform": platform_name(),
    });
    let payload = serde_json::to_vec(&body).map_err(|_| auth_error())?;
    let (status, bytes) = http("POST", &format!("{API}/auth/login_intent"), Some(&payload))?;
    if status == 404 {
        return Ok(());
    }
    if !(200..300).contains(&status) {
        return Err(auth_error());
    }
    let value: serde_json::Value = serde_json::from_slice(&bytes).map_err(|_| auth_error())?;
    let code = value
        .get("shortCode")
        .and_then(|code| code.as_str())
        .ok_or_else(auth_error)?;
    if code.is_empty() || code.len() > 32 {
        return Err(auth_error());
    }
    Ok(())
}

fn poll(attempt: &Attempt) -> io::Result<PollBody> {
    let body = serde_json::json!({
        "uuid": attempt.uuid,
        "verifier": attempt.verifier,
    });
    let payload = serde_json::to_vec(&body).map_err(|_| auth_error())?;
    let until = Instant::now() + Duration::from_secs(180);
    while Instant::now() < until {
        let (status, bytes) = http("POST", &format!("{API}/auth/poll"), Some(&payload))?;
        if status == 404 {
            thread::sleep(Duration::from_secs(1));
            continue;
        }
        if !(200..300).contains(&status) {
            return Err(io::Error::other(
                "Cursor sign-in was declined or did not finish.",
            ));
        }
        return serde_json::from_slice(&bytes).map_err(|_| auth_error());
    }
    Err(io::Error::other("Cursor sign-in timed out."))
}

fn refresh(saved: Account) -> io::Result<Account> {
    if saved.refresh.starts_with("session_rt_") && saved.dpop_key.is_none() {
        return Err(io::Error::other(
            "Cursor needs a new browser sign-in before the next turn.",
        ));
    }
    let body = serde_json::json!({
        "grant_type": "refresh_token",
        "refresh_token": saved.refresh,
    });
    let payload = serde_json::to_vec(&body).map_err(|_| auth_error())?;
    let (status, bytes) = http("POST", &format!("{API}/oauth/token"), Some(&payload))
        .map_err(|_| io::Error::other("Could not renew Cursor access. Try connecting again."))?;
    if !(200..300).contains(&status) {
        return Err(io::Error::other(
            "Could not renew Cursor access. Try connecting again.",
        ));
    }
    let tokens: RefreshBody = serde_json::from_slice(&bytes)
        .map_err(|_| io::Error::other("Could not renew Cursor access. Try connecting again."))?;
    let refresh = tokens
        .refresh_token
        .filter(|value| valid_token(value))
        .unwrap_or(saved.refresh);
    let token = require_token(tokens.access_token)?;
    Ok(Account {
        subject: saved.subject,
        token: token.clone(),
        refresh: require_token(refresh)?,
        expires_at: expiry(&token).unwrap_or(0),
        dpop_key: saved.dpop_key,
    })
}

fn needs_refresh(account: &Account) -> bool {
    account.expires_at != 0 && account.expires_at <= now().saturating_add(60)
}

fn subject_of(token: &str) -> Option<String> {
    let claims = jwt_claims(token)?;
    let subject = claims.get("sub")?.as_str()?.trim();
    (valid_token(subject) && subject.len() <= 256).then(|| subject.to_owned())
}

fn expiry(token: &str) -> Option<u64> {
    let exp = jwt_claims(token)?.get("exp")?.as_u64()?;
    (exp > now()).then_some(exp)
}

fn jwt_claims(token: &str) -> Option<serde_json::Value> {
    let mut parts = token.split('.');
    let _header = parts.next()?;
    let payload = parts.next()?;
    if parts.next().is_none() || parts.next().is_some() {
        return None;
    }
    let bytes = URL_SAFE_NO_PAD.decode(payload).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn require_token(value: String) -> io::Result<String> {
    valid_token(&value).then_some(value).ok_or_else(auth_error)
}

/// A verified account subject. The shared placeholder `cursor` is not one.
pub(super) fn persistent_identity(subject: &str) -> bool {
    valid_token(subject)
        && subject != "cursor"
        && subject.len() <= 256
        && !subject.contains(['/', '\\'])
}

pub(super) fn valid_token(value: &str) -> bool {
    !value.is_empty() && value.len() <= 32768 && value.bytes().all(|byte| byte.is_ascii_graphic())
}

fn random_token() -> io::Result<String> {
    let mut value = [0; 32];
    SystemRandom::new()
        .fill(&mut value)
        .map_err(|_| auth_error())?;
    Ok(URL_SAFE_NO_PAD.encode(value))
}

fn uuid() -> io::Result<String> {
    let mut bytes = [0; 16];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| auth_error())?;
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex = bytes
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    ))
}

fn platform_name() -> &'static str {
    if cfg!(windows) { "windows" } else { "linux" }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn http(method: &str, url: &str, body: Option<&[u8]>) -> io::Result<(u16, Vec<u8>)> {
    let mut curl = curl();
    curl.args([
        "-q",
        "--proto",
        "=https",
        "--silent",
        "--max-time",
        "20",
        "--max-filesize",
        "262144",
        "-X",
        method,
        "-w",
        "\nOFFISH_HTTP %{http_code}",
    ]);
    if body.is_some() {
        curl.args([
            "--header",
            "Content-Type: application/json",
            "--data-binary",
            "@-",
        ]);
    }
    let (code, output) = run(curl.arg(url), body).map_err(|_| auth_error())?;
    if code != 0 {
        return Err(auth_error());
    }
    let output = String::from_utf8(output).map_err(|_| auth_error())?;
    let (body, status) = output
        .rsplit_once("\nOFFISH_HTTP ")
        .ok_or_else(auth_error)?;
    let status = status.trim().parse().map_err(|_| auth_error())?;
    Ok((status, body.as_bytes().to_vec()))
}

#[cfg(target_os = "linux")]
fn curl() -> Command {
    let mut curl = Command::new("/usr/bin/curl");
    curl.env_clear();
    curl
}

#[cfg(windows)]
fn curl() -> Command {
    let mut curl = Command::new(platform::secret::system_curl());
    curl.env_clear();
    platform::process::system_env(&mut curl);
    platform::process::hide_console(&mut curl);
    curl
}

#[cfg(target_os = "linux")]
pub(in crate::agent) fn browser(url: &str) -> io::Result<()> {
    let mut child = Command::new("/usr/bin/xdg-open")
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| io::Error::other("Could not open the system browser."))?;
    thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(windows)]
fn browser(url: &str) -> io::Result<()> {
    platform::secret::open_browser(url)
}

fn lookup(directory: &Path, entry: &str) -> io::Result<Option<Vec<u8>>> {
    service(directory, "lookup", entry, None)
}

fn load<T: DeserializeOwned>(directory: &Path, entry: &str) -> io::Result<Option<T>> {
    lookup(directory, entry)?
        .map(|value| serde_json::from_slice(&value).map_err(|_| auth_error()))
        .transpose()
}

fn save(directory: &Path, entry: &str, value: &impl Serialize) -> io::Result<()> {
    let json = serde_json::to_vec(value).map_err(|_| auth_error())?;
    service(directory, "store", entry, Some(&json)).map(|_| ())
}

#[cfg(windows)]
fn service(
    directory: &Path,
    action: &str,
    entry: &str,
    input: Option<&[u8]>,
) -> io::Result<Option<Vec<u8>>> {
    use platform::secret;
    let result = match action {
        "lookup" => secret::lookup(directory, entry),
        "store" => secret::store(directory, entry, input.unwrap_or_default()).map(|()| None),
        _ => secret::clear(directory, entry).map(|()| None),
    };
    result.map_err(|_| io::Error::other("Windows could not protect the Cursor credentials."))
}

#[cfg(target_os = "linux")]
fn service(
    _directory: &Path,
    action: &str,
    entry: &str,
    input: Option<&[u8]>,
) -> io::Result<Option<Vec<u8>>> {
    linux_secret(action, entry, input, "Offish Cursor")
}

#[cfg(target_os = "linux")]
pub(in crate::agent) fn linux_secret(
    action: &str,
    entry: &str,
    input: Option<&[u8]>,
    label: &str,
) -> io::Result<Option<Vec<u8>>> {
    let mut command = Command::new("/usr/bin/timeout");
    command.args(["15", "/usr/bin/secret-tool", action]);
    if action == "store" {
        command.arg(format!("--label={label}"));
    }
    command.args(["application", "org.offish.desktop", "entry", entry]);
    let (state, bytes) = run(&mut command, input).map_err(|_| auth_error())?;
    match (action, state) {
        (_, 0) => Ok(Some(bytes)),
        ("lookup", 1) if bytes.is_empty() => Ok(None),
        _ => Err(io::Error::other(
            "The Linux Secret Service could not complete the operation.",
        )),
    }
}

pub(in crate::agent) fn run(
    command: &mut Command,
    input: Option<&[u8]>,
) -> io::Result<(i32, Vec<u8>)> {
    let mut child = command
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let collected = (|| {
        if let Some(input) = input {
            child.stdin.take().expect("piped stdin").write_all(input)?;
        }
        let mut output = Vec::new();
        child
            .stdout
            .take()
            .expect("piped stdout")
            .take(MAX_RESPONSE as u64 + 1)
            .read_to_end(&mut output)?;
        if output.len() > MAX_RESPONSE {
            return Err(auth_error());
        }
        Ok((child.wait()?.code().unwrap_or(-1), output))
    })();
    if collected.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    collected
}

fn auth_error() -> io::Error {
    io::Error::other("Could not finish secure Cursor sign-in.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_challenge_is_the_unpadded_hash_of_the_verifier() {
        let attempt = Attempt {
            uuid: "00000000-0000-4000-8000-000000000000".into(),
            verifier: "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk".into(),
            challenge: URL_SAFE_NO_PAD.encode(Sha256::digest(
                b"dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk",
            )),
        };
        assert!(attempt.challenge.chars().all(|char| char != '='));
        assert!(attempt.url().contains(&attempt.challenge));
        assert!(attempt.url().contains("redirectTarget=cli"));
    }

    #[test]
    fn jwt_subject_and_expiry_come_from_the_payload() {
        let header = URL_SAFE_NO_PAD.encode(br#"{"alg":"none"}"#);
        let payload = URL_SAFE_NO_PAD.encode(br#"{"sub":"user_123","exp":4102444800}"#);
        let token = format!("{header}.{payload}.sig");
        assert_eq!(subject_of(&token).as_deref(), Some("user_123"));
        assert_eq!(expiry(&token), Some(4_102_444_800));
    }
}
