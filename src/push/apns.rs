//! APNs for the tenx iOS app (`mobile/ios`): a WKWebView has no Web Push,
//! so the app registers with Apple itself and hands its device token to
//! the page, which posts it to `POST /push/apns/subscribe`.
//!
//! - The key: Apple's `AuthKey_<id>.p8`, put in place by `tenx web apns-key`
//!   as `~/.config/tenx/apns-key.p8` (600), with its key id, team and topic
//!   (the app's bundle id) in `apns.json`. Without it nothing is sent.
//! - Devices: `apns-devices.json` (600), one per device token, each with
//!   the APNs environment it belongs to (an Xcode build: sandbox;
//!   TestFlight: production).
//! - The provider token is kept in `apns-token.json` and reused for
//!   `tenx_core::apns::TOKEN_REUSE_SECS`: APNs refuses a sender that signs a
//!   new one every few minutes, and every `tenx notify` is a new process.
//! - Sent with the system `curl` over HTTP/2; a token APNs calls unknown or
//!   unregistered is forgotten, a bad one first tried at the other
//!   environment (`tenx_core::apns::next`).
//! - Every sign-up, refusal, move and removal is a line in `web.log`
//!   (`log`), whichever process sent: `tenx notify` sends too, and its
//!   stderr is an agent's shell. A device is named by the first 8
//!   characters of its token, never the whole token.

use super::{write_private, Message};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::SystemTime;
use tenx_core::apns::{self, Env};

/// How long APNs keeps a notification for a device that is offline.
const EXPIRY_SECS: u64 = 4 * 3600;

pub(crate) use tenx_core::apns::Device;

/// `apns.json`: which key, whose team, which app.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub(crate) struct Config {
    pub(crate) key_id: String,
    pub(crate) team_id: String,
    pub(crate) topic: String,
}

/// `apns-token.json`: the provider token last signed, and for what.
#[derive(Serialize, Deserialize)]
struct SavedToken {
    key_id: String,
    team_id: String,
    iat: u64,
    jwt: String,
}

pub(crate) struct Apns {
    dir: PathBuf,
    /// Sign-ups this process logged already, by token and the environment
    /// the app reported: the page posts one again on every load, and one
    /// line per device, environment and run is enough.
    logged: Mutex<std::collections::HashSet<(String, Env)>>,
    /// Write log lines to stderr as well: not when stderr is `web.log`
    /// itself (`tenx web` under its service), and not for `tenx notify` in
    /// an agent's shell (`quiet`).
    echo: bool,
}

/// Whether this process's stderr is the file at `path` — `tenx web` under
/// its service, whose stderr is `web.log`.
fn stderr_is(path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let Ok(file) = std::fs::metadata(path) else { return false };
    // SAFETY: fstat only fills in the struct it is given.
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstat(2, &mut st) } != 0 {
        return false;
    }
    st.st_dev as u64 == file.dev() && st.st_ino as u64 == file.ino()
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_secs()
}

impl Apns {
    pub(crate) fn new(dir: PathBuf) -> Apns {
        let echo = !stderr_is(&dir.join(super::LOG_FILE));
        Apns { dir, logged: Mutex::default(), echo }
    }

    /// Log to `web.log` only, unless stderr is a terminal: for `tenx notify`,
    /// whose stderr is usually an agent's shell, where a device's refusal is
    /// noise the agent can't act on.
    pub(crate) fn quiet(&mut self) {
        use std::io::IsTerminal;
        self.echo = self.echo && std::io::stderr().is_terminal();
    }

    fn devices_path(&self) -> PathBuf {
        self.dir.join("apns-devices.json")
    }

    fn token_path(&self) -> PathBuf {
        self.dir.join("apns-token.json")
    }

    /// A line in `web.log`, the file `tenx web`'s service writes its output
    /// to, with the time — and on stderr too, unless stderr is that file
    /// (`tenx web` under its service), so it is never written twice.
    fn log(&self, line: &str) {
        let stamped = format!("{} tenx apns: {line}\n", tenx_core::mcppush::rfc3339(SystemTime::now()));
        let written = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(self.dir.join(super::LOG_FILE))
            .and_then(|mut f| f.write_all(stamped.as_bytes()));
        if written.is_err() || self.echo {
            eprint!("{stamped}");
        }
    }

    /// A device that is gone: its next sign-up is logged again.
    fn forget_logged(&self, token: &str) {
        self.logged.lock().unwrap_or_else(|e| e.into_inner()).retain(|(t, _)| t != token);
    }

    /// `apns-devices.json` is written by `tenx web` and by every `tenx
    /// notify`: an `flock(2)` across processes around each read-and-write.
    fn lock(&self) -> Result<crate::git::RepoLock> {
        std::fs::create_dir_all(&self.dir).with_context(|| format!("create {}", self.dir.display()))?;
        crate::git::lock_file(&self.dir.join("apns-devices.lock"))
    }

    /// The key and its config, when `tenx web apns-key` put them in place.
    pub(crate) fn configured(&self) -> Option<(Config, Vec<u8>)> {
        let config: Config = serde_json::from_str(&std::fs::read_to_string(self.dir.join("apns.json")).ok()?).ok()?;
        let key = apns::parse_p8(&std::fs::read_to_string(self.dir.join("apns-key.p8")).ok()?).ok()?;
        Some((config, key))
    }

    pub(crate) fn devices(&self) -> Vec<Device> {
        std::fs::read_to_string(self.devices_path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }

    fn write_devices(&self, devices: &[Device]) -> Result<()> {
        write_private(&self.devices_path(), &serde_json::to_string_pretty(devices)?)
    }

    /// Save a device the app signed up. A token already saved keeps the
    /// environment it is saved with: a token belongs to one environment for
    /// good, and the saved one may be what a send learned against the app's
    /// guess (`tenx_core::apns::Next::Sent`), which the page posts again on
    /// every load. Logged when new, and once per process for a repeat.
    pub(crate) fn subscribe(&self, device: Device) -> Result<()> {
        anyhow::ensure!(apns::valid_device_token(&device.token), "not an APNs device token");
        let _lock = self.lock()?;
        let mut devices = self.devices();
        let first = self.logged.lock().unwrap_or_else(|e| e.into_inner()).insert((device.token.clone(), device.env));
        if let Some(saved) = devices.iter().find(|d| d.token == device.token) {
            if first {
                let says = if saved.env == device.env { String::new() } else { format!(", says {}", device.env.name()) };
                self.log(&format!("{} signed up again{says}; already saved, {} device(s)", apns::describe(&saved.token, saved.env), devices.len()));
            }
            return Ok(());
        }
        let name = apns::describe(&device.token, device.env);
        devices.push(device);
        let written = self.write_devices(&devices);
        let outcome = match &written {
            Ok(()) => format!("{} device(s) now", devices.len()),
            Err(e) => format!("not saved: {e:#}"),
        };
        self.log(&format!("{name} signed up; {outcome}"));
        written
    }

    pub(crate) fn unsubscribe(&self, token: &str) -> Result<()> {
        let _lock = self.lock()?;
        let mut devices = self.devices();
        let Some(env) = devices.iter().find(|d| d.token == token).map(|d| d.env) else { return Ok(()) };
        devices.retain(|d| d.token != token);
        self.forget_logged(token);
        let written = self.write_devices(&devices);
        self.log(&format!("{} signed off; {} device(s) left", apns::describe(token, env), devices.len()));
        written
    }

    /// Send `msg` to every device; forget the ones APNs says are gone. No
    /// key in place: nothing is sent, and the devices are kept.
    pub(crate) fn send_all(&self, msg: &Message) -> (usize, usize) {
        let devices = self.devices();
        if devices.is_empty() {
            return (0, 0);
        }
        let Some((config, key)) = self.configured() else {
            self.log(&format!("{} iOS device(s) signed up, but no APNs key — run `tenx web apns-key <AuthKey_….p8>`", devices.len()));
            return (0, devices.len());
        };
        let jwt = match self.provider_token(&config, &key) {
            Ok(jwt) => jwt,
            Err(e) => {
                self.log(&format!("provider token: {e:#}"));
                return (0, devices.len());
            }
        };
        let payload = apns::payload(&msg.title, &msg.body, &msg.tag, &msg.url);
        let mut sent = 0;
        let mut gone = Vec::new();
        let mut moved = Vec::new();
        for device in &devices {
            let mut env = device.env;
            loop {
                let (status, body) = match self.send(&config, &jwt, &device.token, env, &msg.tag, &payload) {
                    Ok(answer) => answer,
                    Err(e) => {
                        self.log(&format!("{}: {e:#}", apns::describe(&device.token, env)));
                        break;
                    }
                };
                if apns::provider_token_refused(device.env, env, status) {
                    let _ = std::fs::remove_file(self.token_path());
                }
                let name = apns::describe(&device.token, env);
                let reason = apns::reason(&body);
                let answer = apns::describe_answer(status, &reason);
                match apns::next(device.env, env, status, &reason) {
                    apns::Next::Sent { moved: false } => sent += 1,
                    apns::Next::Sent { moved: true } => {
                        sent += 1;
                        self.log(&format!("{name} took it: the token is {}'s, not {}'s; saved so", env.name(), device.env.name()));
                        moved.push((device.clone(), env));
                    }
                    apns::Next::Retry(other) => {
                        self.log(&format!("{name} refused: {answer}; trying {}", other.name()));
                        env = other;
                        continue;
                    }
                    apns::Next::Remove => {
                        self.log(&format!("{name} refused: {answer}; removed"));
                        self.forget_logged(&device.token);
                        gone.push(device.clone());
                    }
                    apns::Next::Keep => self.log(&format!("{name} not delivered: {answer}; kept")),
                }
                break;
            }
        }
        if !gone.is_empty() || !moved.is_empty() {
            // Read again: a device may have signed up while this sent.
            let written = self.lock().and_then(|_lock| {
                let mut devices = self.devices();
                apns::settle(&mut devices, &gone, &moved);
                self.write_devices(&devices).map(|()| devices.len())
            });
            match written {
                Ok(left) if !gone.is_empty() => self.log(&format!("{left} device(s) left")),
                Ok(_) => {}
                Err(e) => self.log(&format!("could not save the devices: {e:#}")),
            }
        }
        (sent, devices.len())
    }

    /// The saved provider token while it is young enough, else a new one.
    fn provider_token(&self, config: &Config, key: &[u8]) -> Result<String> {
        let now = now_secs();
        let saved: Option<SavedToken> = std::fs::read_to_string(self.token_path()).ok().and_then(|t| serde_json::from_str(&t).ok());
        if let Some(t) = saved {
            if t.key_id == config.key_id && t.team_id == config.team_id && apns::token_reusable(t.iat, now) {
                return Ok(t.jwt);
            }
        }
        let jwt = apns::provider_token(key, &config.key_id, &config.team_id, now).map_err(anyhow::Error::msg)?;
        let saved = SavedToken { key_id: config.key_id.clone(), team_id: config.team_id.clone(), iat: now, jwt: jwt.clone() };
        write_private(&self.token_path(), &serde_json::to_string(&saved)?)?;
        Ok(jwt)
    }

    /// One send to `token` at `env`: APNs' HTTP status and body.
    fn send(&self, config: &Config, jwt: &str, token: &str, env: Env, tag: &str, payload: &str) -> Result<(u16, String)> {
        let url = format!("{}/3/device/{token}", env.host());
        let mut cmd = Command::new("curl");
        cmd.args(["-sS", "--http2", "--max-time", "15", "-w", "\n%{http_code}", "-X", "POST"])
            .args(["-H", &format!("authorization: bearer {jwt}")])
            .args(["-H", &format!("apns-topic: {}", config.topic)])
            .args(["-H", "apns-push-type: alert"])
            .args(["-H", "apns-priority: 10"])
            .args(["-H", &format!("apns-expiration: {}", now_secs() + EXPIRY_SECS)]);
        if let Some(id) = apns::collapse_id(tag) {
            cmd.args(["-H", &format!("apns-collapse-id: {id}")]);
        }
        let mut child = cmd
            .args(["--data-binary", "@-", &url])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .context("run curl")?;
        child.stdin.take().context("curl's stdin")?.write_all(payload.as_bytes())?;
        let out = child.wait_with_output()?;
        let text = String::from_utf8_lossy(&out.stdout);
        let (body, status) = text.rsplit_once('\n').unwrap_or(("", &text));
        let status: u16 = status.trim().parse().unwrap_or(0);
        if status == 0 {
            bail!("no answer from {}: {}", env.host(), String::from_utf8_lossy(&out.stderr).trim());
        }
        Ok((status, body.trim().to_string()))
    }
}

/// `tenx web apns-key <file>`: check Apple's key and put it in place.
pub(crate) fn install_key(file: &Path, key_id: Option<&str>, team_id: &str, topic: &str) -> Result<()> {
    let pem = std::fs::read_to_string(file).with_context(|| format!("read {}", file.display()))?;
    apns::parse_p8(&pem).map_err(anyhow::Error::msg)?;
    let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let key_id = match key_id {
        Some(id) => id.to_string(),
        None => apns::key_id_from_name(&name).context("no key id in the file name (AuthKey_<id>.p8) — pass --key-id")?,
    };
    anyhow::ensure!(apns::valid_key_id(&key_id), "not a key id: {key_id} (ten letters and digits)");
    anyhow::ensure!(apns::valid_key_id(team_id), "not a team id: {team_id} (ten letters and digits)");
    let dir = super::config_dir()?;
    write_private(&dir.join("apns-key.p8"), &pem)?;
    let config = Config { key_id: key_id.clone(), team_id: team_id.to_string(), topic: topic.to_string() };
    write_private(&dir.join("apns.json"), &serde_json::to_string_pretty(&config)?)?;
    let _ = std::fs::remove_file(dir.join("apns-token.json"));
    let devices = Apns::new(dir).devices().len();
    println!("APNs key {key_id} (team {team_id}, app {topic}) is in place; {devices} iOS device(s) signed up.");
    println!("You can delete {} now: tenx keeps its own copy.", file.display());
    Ok(())
}
