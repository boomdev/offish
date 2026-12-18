//! OpenCode Console v2 device authorization. Only the short user code crosses IPC.
use crate::{
    agent::cursor::auth::{browser, linux_secret, run},
    platform,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io,
    path::PathBuf,
    process::Command,
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use url::Url;

const SERVER: &str = "https://opencode.ai/console";
#[cfg(not(test))]
const ENTRY: &str = "opencode-console-v1";
#[cfg(test)]
const ENTRY: &str = "opencode-console-test-only";
const LABEL: &str = "Offish OpenCode Console";
const CLIENT: &str = "opencode-cli";
static ROOT: OnceLock<PathBuf> = OnceLock::new();
static PUBLIC: AtomicBool = AtomicBool::new(false);
static PENDING: Mutex<Option<Login>> = Mutex::new(None);
static NEXT: AtomicU64 = AtomicU64::new(1);

pub fn initialize(directory: PathBuf) {
    let _ = ROOT.set(directory);
}
fn invalid() -> io::Error {
    io::Error::other("OpenCode Console returned an invalid response. Sign in again.")
}
fn reconnect() -> io::Error {
    io::Error::other("Reconnect OpenCode Console to continue.")
}
fn cancelled() -> io::Error {
    io::Error::other("OpenCode sign-in cancelled or expired.")
}
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn field(s: &str) -> bool {
    !s.is_empty() && s.len() <= 16384 && s.bytes().all(|b| b.is_ascii_graphic())
}

#[derive(Serialize, Deserialize)]
pub(super) struct Account {
    pub user: String,
    pub org: Option<String>,
    pub access: String,
    refresh: String,
    pub expires: u64,
}

#[derive(Deserialize)]
struct Token {
    access_token: String,
    refresh_token: String,
    expires_in: u64,
    org_id: Option<String>,
}
impl Account {
    pub(super) fn subject(&self) -> String {
        let hash = Sha256::digest(json!([self.user, self.org]).to_string().as_bytes());
        format!(
            "console:{}",
            hash.iter().map(|b| format!("{b:02x}")).collect::<String>()
        )
    }
    // Only the access token travels to the disposable CLI home. Offish alone
    // redeems the rotating refresh token under its cross-process lock.
    pub(super) fn import(&self) -> io::Result<Vec<u8>> {
        if !self.valid() || self.expires <= now() + 200 {
            return Err(reconnect());
        }
        let mut metadata = json!({"server":SERVER,"accountID":self.user});
        if let Some(org) = &self.org {
            metadata["orgID"] = json!(org)
        }
        let entry = json!([{
            "id":"cred_offish", "integrationID":"opencode", "active":true, "label":"Offish",
            "value":{"type":"oauth","methodID":"device","access":self.access,
                "refresh":"offish-managed","expires":self.expires.checked_mul(1000).ok_or_else(invalid)?,
                "metadata":metadata}
        }]);
        let mut bytes = serde_json::to_vec(&entry)?;
        bytes.push(b'\n');
        Ok(bytes)
    }

    fn valid(&self) -> bool {
        field(&self.user)
            && self.org.as_deref().is_none_or(field)
            && field(&self.access)
            && field(&self.refresh)
    }
    fn rotate(&mut self, token: Token) -> io::Result<()> {
        if token.org_id.is_some() && self.org != token.org_id {
            return Err(reconnect());
        }
        if token.expires_in <= 210 || !field(&token.access_token) || !field(&token.refresh_token) {
            return Err(invalid());
        }
        self.expires = now()
            .checked_add(token.expires_in)
            .filter(|n| *n <= u64::MAX / 1000)
            .ok_or_else(invalid)?;
        self.access = token.access_token;
        self.refresh = token.refresh_token;
        Ok(())
    }
}
fn lock() -> io::Result<(File, platform::Lock)> {
    let dir = ROOT.get().ok_or_else(reconnect)?;
    platform::create_private_dir(dir, true)?;
    let handle = platform::open_with(std::fs::OpenOptions::new().read(true), dir, true, false)?;
    if !platform::private(&handle)? {
        return Err(reconnect());
    }
    let guard = platform::try_lock(&handle)
        .map_err(|_| io::Error::other("Another OpenCode account operation is in progress."))?;
    Ok((handle, guard))
}
fn secret(action: &str, input: Option<&[u8]>) -> io::Result<Option<Vec<u8>>> {
    linux_secret(action, ENTRY, input, LABEL)
        .map_err(|_| io::Error::other("Unlock the Linux Secret Service to manage OpenCode."))
}
fn load() -> io::Result<Option<Account>> {
    secret("lookup", None)?
        .map(|data| {
            let account: Account = serde_json::from_slice(&data).map_err(|_| reconnect())?;
            if !account.valid() {
                return Err(reconnect());
            }
            Ok(account)
        })
        .transpose()
}
fn save(account: &Account) -> io::Result<()> {
    secret("store", Some(&serde_json::to_vec(account)?))?;
    PUBLIC.store(false, Ordering::Release);
    Ok(())
}

pub fn connected() -> io::Result<bool> {
    super::available()?;
    let _guard = lock()?;
    Ok(load()?.is_some() || PUBLIC.load(Ordering::Acquire))
}

pub fn public() -> io::Result<()> {
    super::available()?;
    let _guard = lock()?;
    if load()?.is_some() {
        return Err(io::Error::other(
            "Disconnect OpenCode before using public models.",
        ));
    }
    PUBLIC.store(true, Ordering::Release);
    Ok(())
}

pub fn disconnect() -> io::Result<()> {
    let mut pending = PENDING.lock().map_err(|_| cancelled())?;
    *pending = None;
    let _guard = lock()?;
    PUBLIC.store(false, Ordering::Release);
    if secret("lookup", None)?.is_some() {
        secret("clear", None)?;
    }
    Ok(())
}

// Keep the lock across refresh and replacement. Two processes must never
// redeem the same refresh token or restore an account after disconnect.
pub(super) fn account(renew: bool) -> io::Result<Option<Account>> {
    account_with(renew, |body| post("token", body))
}

fn account_with(
    renew: bool,
    exchange: impl FnOnce(Value) -> io::Result<(u16, Value)>,
) -> io::Result<Option<Account>> {
    let _guard = lock()?;
    let Some(mut account) = load()? else {
        return if PUBLIC.load(Ordering::Acquire) {
            Ok(None)
        } else {
            Err(reconnect())
        };
    };
    if renew && account.expires <= now() + 240 {
        let (code, body) = exchange(json!({
            "grant_type":"refresh_token","client_id":CLIENT,"refresh_token":account.refresh
        }))?;
        if code != 200 {
            return Err(reconnect());
        }
        account.rotate(serde_json::from_value(body).map_err(|_| invalid())?)?;
        save(&account)?;
    }
    Ok(Some(account))
}

fn request(path: &str, body: Option<Value>, access: Option<&str>) -> io::Result<(u16, Value)> {
    let error =
        || io::Error::other("Cannot reach OpenCode Console. Check the network and try again.");
    let mut curl = Command::new("/usr/bin/curl");
    curl.env_clear().args([
        "-q",
        "--silent",
        "--proto",
        "=https",
        "--max-time",
        "20",
        "--max-filesize",
        "262144",
        "-H",
        "Accept: application/json",
        "-w",
        "\n%{http_code}",
    ]);
    let input = match (body, access) {
        (Some(data), None) => {
            curl.args([
                "-H",
                "Content-Type: application/json",
                "--data-binary",
                "@-",
            ]);
            serde_json::to_vec(&data)?
        }
        (None, Some(token)) if field(token) => {
            curl.args(["-H", "@-"]);
            format!("Authorization: Bearer {token}\n").into_bytes()
        }
        _ => return Err(invalid()),
    };
    let (state, out) =
        run(curl.arg(format!("{SERVER}/{path}")), Some(&input)).map_err(|_| error())?;
    if state != 0 {
        return Err(error());
    }
    let s = std::str::from_utf8(&out).map_err(|_| invalid())?;
    let (body, status) = s.rsplit_once('\n').ok_or_else(invalid)?;
    Ok((
        status.parse().map_err(|_| invalid())?,
        serde_json::from_str(body).map_err(|_| invalid())?,
    ))
}
fn post(endpoint: &str, body: Value) -> io::Result<(u16, Value)> {
    request(&format!("auth/device/{endpoint}"), Some(body), None)
}
fn profile(path: &str, token: &Token) -> io::Result<Value> {
    let (code, data) = request(path, None, Some(&token.access_token))?;
    if code != 200 {
        return Err(reconnect());
    }
    Ok(data)
}

fn identify(token: Token, user: Value, orgs: Value) -> io::Result<Account> {
    let user = user["id"]
        .as_str()
        .filter(|s| field(s))
        .ok_or_else(invalid)?
        .to_owned();
    let orgs = orgs.as_array().ok_or_else(invalid)?;
    let org = match &token.org_id {
        Some(id) if field(id) && orgs.iter().any(|o| o["id"] == *id) => Some(id.clone()),
        Some(_) => return Err(reconnect()),
        None if orgs.is_empty() => None,
        None if orgs.len() == 1 => Some(
            orgs[0]["id"]
                .as_str()
                .filter(|s| field(s))
                .ok_or_else(invalid)?
                .to_owned(),
        ),
        None => {
            return Err(io::Error::other(
                "Choose one organization in OpenCode Console and reconnect.",
            ));
        }
    };
    let mut account = Account {
        user,
        org,
        access: String::new(),
        refresh: String::new(),
        expires: 0,
    };
    account.rotate(token)?;
    Ok(account)
}

#[derive(Serialize)]
pub struct Challenge {
    id: u64,
    code: String,
}
#[derive(Deserialize)]
struct Device {
    device_code: String,
    user_code: String,
    verification_uri_complete: String,
    expires_in: u64,
    interval: u64,
}
struct Login {
    id: u64,
    device: String,
    expires: Instant,
    interval: Duration,
    ready: Instant,
    busy: bool,
}
fn verification(uri: &str) -> io::Result<Url> {
    let root = Url::parse(&format!("{SERVER}/")).map_err(|_| invalid())?;
    let url = root.join(uri).map_err(|_| invalid())?;
    if url.origin() != root.origin()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.path() != "/console/device"
    {
        return Err(invalid());
    }
    Ok(url)
}

fn request_device() -> io::Result<(Device, Url)> {
    let (status, reply) = post(
        "code",
        json!({"client_id":CLIENT,"supports_org_scope":true}),
    )?;
    if status != 200 {
        return Err(io::Error::other(
            "OpenCode Console could not start device sign-in.",
        ));
    }
    let device: Device = serde_json::from_value(reply).map_err(|_| invalid())?;
    let url = verification(&device.verification_uri_complete)?;
    if !field(&device.device_code)
        || !field(&device.user_code)
        || device.user_code.len() > 32
        || !(1..=3600).contains(&device.expires_in)
        || !(1..=60).contains(&device.interval)
    {
        return Err(invalid());
    }
    Ok((device, url))
}

pub fn begin() -> io::Result<Challenge> {
    super::available()?;
    let (device, url) = request_device()?;
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let start = Instant::now();
    let interval = Duration::from_secs(device.interval);
    let mut pending = PENDING.lock().map_err(|_| cancelled())?;
    browser(url.as_str())?;
    *pending = Some(Login {
        id,
        device: device.device_code,
        expires: start + Duration::from_secs(device.expires_in),
        interval,
        ready: start + interval,
        busy: false,
    });
    Ok(Challenge {
        id,
        code: device.user_code,
    })
}

pub fn cancel(id: u64) {
    if let Ok(mut pending) = PENDING.lock()
        && pending.as_ref().is_some_and(|p| p.id == id)
    {
        *pending = None;
    }
}

fn polling(status: u16, data: &Value, interval: Duration) -> io::Result<Duration> {
    match (status, data["error"].as_str()) {
        (400 | 200, Some("authorization_pending")) => Ok(interval),
        (400 | 200, Some("slow_down")) => Ok(interval + Duration::from_secs(5)),
        (_, Some("access_denied")) => Err(io::Error::other("OpenCode sign-in was declined.")),
        _ => Err(cancelled()),
    }
}
pub fn poll(id: u64) -> io::Result<bool> {
    let (device, ready) = {
        let mut pending = PENDING.lock().map_err(|_| cancelled())?;
        let login = pending
            .as_mut()
            .filter(|p| p.id == id && !p.busy && Instant::now() < p.expires)
            .ok_or_else(cancelled)?;
        login.busy = true;
        (login.device.clone(), login.ready.min(login.expires))
    };
    thread::sleep(ready.saturating_duration_since(Instant::now()));
    if !PENDING
        .lock()
        .map_err(|_| cancelled())?
        .as_ref()
        .is_some_and(|p| p.id == id && Instant::now() < p.expires)
    {
        return Err(cancelled());
    }
    let (status, data) = post(
        "token",
        json!({"grant_type":"urn:ietf:params:oauth:grant-type:device_code","device_code":device,"client_id":CLIENT}),
    )?;
    let account = if status == 200 && data.get("access_token").is_some() {
        let token: Token = serde_json::from_value(data.clone()).map_err(|_| invalid())?;
        let user = profile("api/user", &token)?;
        let orgs = profile("api/orgs", &token)?;
        Some(identify(token, user, orgs)?)
    } else {
        None
    };
    let mut pending = PENDING.lock().map_err(|_| cancelled())?;
    let login = pending
        .as_mut()
        .filter(|p| p.id == id && Instant::now() < p.expires)
        .ok_or_else(cancelled)?;
    if let Some(account) = account {
        let _guard = lock()?;
        if let Some(previous) = load()?
            && previous.subject() != account.subject()
        {
            return Err(io::Error::other(
                "Disconnect the previous OpenCode account before switching accounts or organizations.",
            ));
        }
        save(&account)?;
        *pending = None;
        return Ok(true);
    }
    login.interval = polling(status, &data, login.interval)?;
    login.ready = Instant::now() + login.interval;
    login.busy = false;
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn token() -> Token {
        Token {
            access_token: "access-example".into(),
            refresh_token: "refresh-example".into(),
            expires_in: 3600,
            org_id: Some("org".into()),
        }
    }
    fn fixture() -> Account {
        identify(token(), json!({"id":"member"}), json!([{"id":"org"}])).unwrap()
    }

    #[test]
    fn only_console_device_urls_and_public_challenge_cross_the_boundary() {
        assert_eq!(
            verification("/console/device?user_code=123")
                .unwrap()
                .host_str(),
            Some("opencode.ai")
        );
        for url in [
            "//other.invalid/console/device",
            "https://user@opencode.ai/console/device",
            "http://opencode.ai/console/device",
            "/console/device/../other",
        ] {
            assert!(verification(url).is_err());
        }
        assert_eq!(
            serde_json::to_value(Challenge {
                id: 1,
                code: "test".into()
            })
            .unwrap(),
            json!({"id":1,"code":"test"})
        );
    }
    #[test]
    fn device_poll_respects_slow_down_and_terminal_failures() {
        let wait = Duration::from_secs(5);
        assert_eq!(
            polling(400, &json!({"error":"authorization_pending"}), wait).unwrap(),
            wait
        );
        assert_eq!(
            polling(400, &json!({"error":"slow_down"}), wait).unwrap(),
            wait * 2
        );
        for problem in ["access_denied", "expired_token", "provider-private-text"] {
            let error = polling(400, &json!({"error":problem}), wait).unwrap_err();
            assert!(!error.to_string().contains(problem));
        }
    }
    #[test]
    fn renewed_tokens_preserve_the_account_and_organization() {
        let mut a = fixture();
        let id = a.subject();
        assert!(!id.contains("member"));
        let mut t = token();
        t.org_id = None;
        t.access_token = "rotated".into();
        t.refresh_token = "new-refresh".into();
        a.rotate(t).unwrap();
        assert_eq!(a.refresh, "new-refresh");
        assert_eq!(a.subject(), id);
        let mut t = token();
        t.org_id = Some("other".into());
        assert!(a.rotate(t).is_err());
        assert_eq!(a.access, "rotated");
        a.org = None;
        assert_ne!(a.subject(), id);
        assert!(identify(token(), json!({"id":"member"}), json!([{"id":"different"}])).is_err());
        let mut t = token();
        t.org_id = None;
        assert!(identify(t, json!({"id":"member"}), json!([{"id":"a"},{"id":"b"}])).is_err());
        assert!(!field("header\ninvalid"));
    }

    #[test]
    fn cli_entry_has_no_refresh_token_or_unrelated_credentials() {
        let mut a = fixture();
        let data = a.import().unwrap();
        let payload: Value = serde_json::from_slice(&data).unwrap();
        let value = &payload[0]["value"];
        assert_eq!(value["access"], a.access);
        assert_eq!(value["metadata"]["orgID"], "org");
        assert_eq!(value["metadata"]["accountID"], "member");
        assert_eq!(value["methodID"], "device");
        assert_eq!(value["expires"], a.expires * 1000);
        assert!(!payload.to_string().contains(&a.refresh));
        assert_eq!(data.iter().filter(|b| **b == b'\n').count(), 1);
        a.expires = now() + 10;
        assert!(a.import().is_err());
    }

    #[test]
    #[ignore = "contacts the public Console device endpoint without opening a browser or sending a prompt"]
    fn live_console_pending_without_browser() {
        let (device, _) = request_device().unwrap();
        thread::sleep(Duration::from_secs(device.interval));
        let (status,reply)=post("token",json!({"grant_type":"urn:ietf:params:oauth:grant-type:device_code","device_code":device.device_code,"client_id":CLIENT})).unwrap();
        assert_eq!(
            polling(status, &reply, Duration::from_secs(device.interval)).unwrap(),
            Duration::from_secs(device.interval)
        );
    }

    #[test]
    #[ignore = "requires OpenCode v2 and bubblewrap, offline synthetic Console credential"]
    fn installed_console_import_is_disposable() {
        use super::super::{OPENCODE, Session, discover, zen};
        let public = discover().unwrap();
        let stop = AtomicBool::new(false);
        let account = fixture();
        let session = Session::configured(OPENCODE, &stop, None, false, Some(&account)).unwrap();
        assert!(
            session
                .models
                .iter()
                .any(|id| zen(id) && !public.contains(id))
        );
        let args = std::fs::read(format!("/proc/{}/cmdline", session.child.id())).unwrap();
        let env = std::fs::read(format!("/proc/{}/environ", session.child.id())).unwrap();
        for bytes in [args, env] {
            let text = String::from_utf8_lossy(&bytes);
            assert!(!text.contains(&account.access) && !text.contains(&account.refresh));
        }
        drop(session);
        assert_eq!(public, discover().unwrap());
        let session = Session::configured(
            OPENCODE,
            &stop,
            Some("opencode/deepseek-v4.1-flash-free"),
            false,
            Some(&account),
        )
        .unwrap();
        assert_eq!(
            session
                .prompt("Verify synthetic authorization", &stop)
                .unwrap(),
            "verified"
        );
    }

    #[test]
    #[ignore = "requires a disposable Secret Service and OFFISH_TEST_KEYRING=isolated"]
    fn isolated_secret_service_roundtrip() {
        assert_eq!(
            std::env::var("OFFISH_TEST_KEYRING").as_deref(),
            Ok("isolated")
        );
        initialize(PathBuf::from(std::env::var_os("HOME").unwrap()).join("test-store"));
        if std::env::var_os("OFFISH_REOPEN_TEST").is_some() {
            let restored = account_with(true, |_| panic!("refresh should be persisted"))
                .unwrap()
                .unwrap();
            assert_eq!(restored.access, "rotated-access");
            assert_eq!(restored.refresh, "rotated-refresh");
            assert_eq!(restored.subject(), fixture().subject());
            return;
        }
        assert!(!connected().unwrap());
        public().unwrap();
        assert!(account(false).unwrap().is_none());
        let public_subject = super::super::subject().unwrap();
        let mut saved = fixture();
        saved.expires = now() + 20;
        save(&saved).unwrap();
        assert!(account_with(true, |_| Ok((400, json!({"error":"invalid_grant"})))).is_err());
        assert!(!PUBLIC.load(Ordering::Acquire));
        let renewed=account_with(true,|data|{
            assert_eq!(data["grant_type"],"refresh_token");
            assert_eq!(data["refresh_token"],saved.refresh);
            Ok((200,json!({"access_token":"rotated-access","refresh_token":"rotated-refresh","expires_in":3600})))
        }).unwrap().unwrap();
        assert_eq!(renewed.subject(), saved.subject());
        assert!(
            Command::new(std::env::current_exe().unwrap())
                .args(["--ignored", "isolated_secret_service_roundtrip"])
                .env("OFFISH_REOPEN_TEST", "1")
                .status()
                .unwrap()
                .success()
        );
        assert!(public().is_err());
        assert!(super::super::check_subject(&public_subject).is_err());
        super::super::check_subject(&saved.subject()).unwrap();
        disconnect().unwrap();
        assert!(super::super::check_subject(&saved.subject()).is_err());
        assert!(!connected().unwrap());
        assert!(account(true).is_err());
    }
}
