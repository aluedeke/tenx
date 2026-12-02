//! Apple Push Notification service (APNs) for the tenx iOS app
//! (`mobile/ios`), the half without I/O: the key Apple hands out as a `.p8`
//! file, the provider token signed with it (an ES256 JWT), the request a
//! notification is, and what APNs' answer means for the device token.
//!
//! Sending is the binary's job (`src/push/apns.rs`, `curl --http2`).

use crate::webpush::{b64, Delivery};
use p256::ecdsa::signature::Signer;
use p256::ecdsa::{Signature, SigningKey};
use p256::pkcs8::DecodePrivateKey;
use serde::{Deserialize, Serialize};

/// The bundle id of the tenx iOS app (`mobile/ios/fastlane/Appfile`): the
/// `apns-topic` every notification is sent with, unless configured otherwise.
pub const DEFAULT_TOPIC: &str = "it.luedeke.mobile.tenx";

/// The team the app is signed by (`mobile/ios/fastlane/Fastfile`): the
/// provider token's issuer, unless configured otherwise.
pub const DEFAULT_TEAM: &str = "RUJR5DY35F";

/// How long a provider token is reused. APNs refuses one older than an hour
/// and answers `TooManyProviderTokenUpdates` to a sender that makes a new one
/// more often than every 20 minutes — and every `tenx notify` is a new
/// process, so the token is kept on disk and reused for 40 minutes.
pub const TOKEN_REUSE_SECS: u64 = 40 * 60;

/// A signed-up iOS device: its token and the APNs environment it is sent
/// at (`apns-devices.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Device {
    pub token: String,
    pub env: Env,
}

/// The devices after a send, applied to a fresh read of the file: the ones
/// APNs refused for good (`gone`) removed, the ones that took the
/// notification at the other environment (`moved`) saved with it. Matched
/// by token *and* environment, as they were when sent: a device that signed
/// up again while the send went on is its new sign-up, and stays as it is.
pub fn settle(devices: &mut Vec<Device>, gone: &[Device], moved: &[(Device, Env)]) {
    devices.retain(|d| !gone.contains(d));
    for d in devices.iter_mut() {
        if let Some((_, env)) = moved.iter().find(|(was, _)| was == d) {
            d.env = *env;
        }
    }
}

/// Which APNs a device token belongs to: an app Xcode built and ran
/// (`development`, the sandbox) or one from TestFlight or the App Store.
/// A token is only valid at the server of its own environment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Env {
    Sandbox,
    Production,
}

impl Env {
    pub fn host(self) -> &'static str {
        match self {
            Env::Sandbox => "https://api.sandbox.push.apple.com",
            Env::Production => "https://api.push.apple.com",
        }
    }

    /// The other APNs: where a token APNs calls bad may belong after all.
    pub fn other(self) -> Env {
        match self {
            Env::Sandbox => Env::Production,
            Env::Production => Env::Sandbox,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Env::Sandbox => "sandbox",
            Env::Production => "production",
        }
    }
}

/// The 32-byte private key out of Apple's `AuthKey_<id>.p8` (a PKCS#8 PEM).
pub fn parse_p8(pem: &str) -> Result<Vec<u8>, String> {
    let key = p256::SecretKey::from_pkcs8_pem(pem.trim()).map_err(|e| format!("not an APNs key (.p8): {e}"))?;
    Ok(key.to_bytes().to_vec())
}

/// The key id out of the file name Apple gives the download, `AuthKey_<id>.p8`.
pub fn key_id_from_name(name: &str) -> Option<String> {
    let id = name.strip_prefix("AuthKey_")?.strip_suffix(".p8")?;
    valid_key_id(id).then(|| id.to_string())
}

/// A key or team id: ten upper-case letters and digits.
pub fn valid_key_id(id: &str) -> bool {
    id.len() == 10 && id.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
}

/// A device token as the app reports it: hex, 32 bytes or more.
pub fn valid_device_token(token: &str) -> bool {
    token.len() >= 64 && token.len() <= 200 && token.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The provider token: an ES256 JWT with the key id in its header and the
/// team as its issuer, issued at `iat` (Unix seconds).
pub fn provider_token(private: &[u8], key_id: &str, team_id: &str, iat: u64) -> Result<String, String> {
    let key = SigningKey::from_slice(private).map_err(|_| "not a P-256 private key".to_string())?;
    let header = b64(serde_json::json!({ "alg": "ES256", "kid": key_id }).to_string().as_bytes());
    let claims = b64(serde_json::json!({ "iss": team_id, "iat": iat }).to_string().as_bytes());
    let signing_input = format!("{header}.{claims}");
    let sig: Signature = key.sign(signing_input.as_bytes());
    Ok(format!("{signing_input}.{}", b64(&sig.to_bytes())))
}

/// A saved provider token may be sent again: made for this key and team,
/// and younger than `TOKEN_REUSE_SECS`.
pub fn token_reusable(saved_iat: u64, now: u64) -> bool {
    saved_iat <= now && now - saved_iat < TOKEN_REUSE_SECS
}

/// The notification's JSON: an alert with a title and a body, grouped and
/// replaced by `tag` (a newer one for the same task stands in for the
/// older), and the page address a tap opens (`url`, read by the app).
pub fn payload(title: &str, body: &str, tag: &str, url: &str) -> String {
    serde_json::json!({
        "aps": {
            "alert": { "title": title, "body": body },
            "sound": "default",
            "thread-id": tag,
        },
        "url": url,
    })
    .to_string()
}

/// `apns-collapse-id` may be at most 64 bytes; the task's id usually is.
pub fn collapse_id(tag: &str) -> Option<&str> {
    (!tag.is_empty() && tag.len() <= 64).then_some(tag)
}

/// The `reason` of APNs' JSON answer (`{"reason":"BadDeviceToken"}`), or
/// empty when there is none (a 200 has no body).
pub fn reason(body: &str) -> String {
    serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|v| v.get("reason").and_then(|r| r.as_str()).map(str::to_string))
        .unwrap_or_default()
}

/// What APNs' answer means for the device token: its HTTP status and the
/// `reason` of its JSON body (`reason`).
pub fn delivery(status: u16, reason: &str) -> Delivery {
    match status {
        200 => Delivery::Sent,
        // The app was deleted, or the user turned its notifications off for good.
        410 => Delivery::Gone,
        // A token from the other environment, or another app's.
        400 if matches!(reason, "BadDeviceToken" | "DeviceTokenNotForTopic") => Delivery::Gone,
        _ => Delivery::Failed,
    }
}

/// What to do with a device after APNs answered a send to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Next {
    /// Delivered. `moved`: at the other environment than the one the device
    /// signed up with, so the device is saved with that one from now on.
    Sent { moved: bool },
    /// Send again at this environment before giving the device up.
    Retry(Env),
    /// APNs says the token is no good: forget the device.
    Remove,
    /// Not delivered this time (a refused provider token, too many
    /// requests, APNs down): keep the device and try next time.
    Keep,
}

/// The decision after APNs answered `status` and `reason` to a send at
/// `tried`, for a device saved with `saved`.
///
/// `BadDeviceToken` is also what a token of the other environment gets: the
/// app guesses its environment from its build (`#if DEBUG`), and a release
/// build signed for development — run from Xcode, or installed ad hoc —
/// holds a sandbox token and says "production". So a bad token is tried
/// once at the other environment before it is removed, and kept there when
/// it works. `DeviceTokenNotForTopic` (another app's token) and 410 (the app
/// is gone) are final. A retry that fails for any other reason keeps the
/// device as it was.
pub fn next(saved: Env, tried: Env, status: u16, reason: &str) -> Next {
    let first = tried == saved;
    match delivery(status, reason) {
        Delivery::Sent => Next::Sent { moved: !first },
        Delivery::Gone if first && status == 400 && reason == "BadDeviceToken" => Next::Retry(saved.other()),
        Delivery::Gone => Next::Remove,
        Delivery::Failed => Next::Keep,
    }
}

/// Whether a 403 means the provider token is refused (expired, or signed
/// wrongly), so it is thrown away and a new one signed next time. Only at the
/// device's saved environment: a key limited to one environment gets a 403
/// at the other one, and the token is fine.
pub fn provider_token_refused(saved: Env, tried: Env, status: u16) -> bool {
    status == 403 && saved == tried
}

/// A device token as it may appear in a log: its first 8 characters, never
/// the whole token (the token is what a notification is addressed with).
/// Counted in characters, so a token that is not hex is still cut.
pub fn token_prefix(token: &str) -> String {
    token.chars().take(8).collect()
}

/// The device in a log line: `7bfbcfbb… (production)`.
pub fn describe(token: &str, env: Env) -> String {
    format!("{}… ({})", token_prefix(token), env.name())
}

/// A log line for APNs' answer: `400 BadDeviceToken` — the status, and the
/// reason when there is one.
pub fn describe_answer(status: u16, reason: &str) -> String {
    if reason.is_empty() {
        status.to_string()
    } else {
        format!("{status} {reason}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::webpush::unb64;
    use p256::ecdsa::signature::Verifier;
    use p256::pkcs8::{EncodePrivateKey, LineEnding};

    fn key() -> p256::SecretKey {
        p256::SecretKey::from_slice(&[7u8; 32]).unwrap()
    }

    #[test]
    fn reads_the_private_key_of_a_p8_file() {
        let pem = key().to_pkcs8_pem(LineEnding::LF).unwrap();
        assert_eq!(parse_p8(&pem).unwrap(), vec![7u8; 32]);
        assert!(parse_p8("-----BEGIN PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----").is_err());
    }

    #[test]
    fn key_id_comes_from_apples_file_name() {
        assert_eq!(key_id_from_name("AuthKey_ZSRCM3A69Y.p8").as_deref(), Some("ZSRCM3A69Y"));
        assert_eq!(key_id_from_name("key.p8"), None);
        assert_eq!(key_id_from_name("AuthKey_short.p8"), None);
    }

    #[test]
    fn provider_token_is_es256_with_kid_and_issuer() {
        let jwt = provider_token(&[7u8; 32], "ZSRCM3A69Y", "RUJR5DY35F", 1_700_000_000).unwrap();
        let parts: Vec<&str> = jwt.split('.').collect();
        assert_eq!(parts.len(), 3);
        let header: serde_json::Value = serde_json::from_slice(&unb64(parts[0]).unwrap()).unwrap();
        assert_eq!(header["alg"], "ES256");
        assert_eq!(header["kid"], "ZSRCM3A69Y");
        let claims: serde_json::Value = serde_json::from_slice(&unb64(parts[1]).unwrap()).unwrap();
        assert_eq!(claims["iss"], "RUJR5DY35F");
        assert_eq!(claims["iat"], 1_700_000_000u64);
        let public = *SigningKey::from(key()).verifying_key();
        let sig = Signature::from_slice(&unb64(parts[2]).unwrap()).unwrap();
        assert!(public.verify(format!("{}.{}", parts[0], parts[1]).as_bytes(), &sig).is_ok());
    }

    #[test]
    fn a_token_is_reused_for_forty_minutes() {
        assert!(token_reusable(1000, 1000));
        assert!(token_reusable(1000, 1000 + TOKEN_REUSE_SECS - 1));
        assert!(!token_reusable(1000, 1000 + TOKEN_REUSE_SECS));
        // A clock that went back: make a new one.
        assert!(!token_reusable(2000, 1000));
    }

    #[test]
    fn payload_carries_alert_thread_and_url() {
        let p: serde_json::Value = serde_json::from_str(&payload("Fix login", "Tests pass", "work/fix-login", "/?task=work/fix-login")).unwrap();
        assert_eq!(p["aps"]["alert"]["title"], "Fix login");
        assert_eq!(p["aps"]["alert"]["body"], "Tests pass");
        assert_eq!(p["aps"]["thread-id"], "work/fix-login");
        assert_eq!(p["url"], "/?task=work/fix-login");
    }

    #[test]
    fn device_tokens_and_ids_are_checked() {
        assert!(valid_device_token(&"ab".repeat(32)));
        assert!(!valid_device_token("abc"));
        assert!(!valid_device_token(&"zz".repeat(32)));
        assert!(valid_key_id("RUJR5DY35F"));
        assert!(!valid_key_id("rujr5dy35f"));
        assert_eq!(collapse_id("work/x"), Some("work/x"));
        assert_eq!(collapse_id(&"x".repeat(65)), None);
    }

    #[test]
    fn answers_decide_whether_the_device_is_kept() {
        assert_eq!(delivery(200, ""), Delivery::Sent);
        assert_eq!(delivery(410, "Unregistered"), Delivery::Gone);
        assert_eq!(delivery(400, "BadDeviceToken"), Delivery::Gone);
        assert_eq!(delivery(400, "DeviceTokenNotForTopic"), Delivery::Gone);
        assert_eq!(delivery(400, "BadCollapseId"), Delivery::Failed);
        assert_eq!(delivery(403, "ExpiredProviderToken"), Delivery::Failed);
        assert_eq!(delivery(429, ""), Delivery::Failed);
    }

    #[test]
    fn a_bad_token_is_tried_at_the_other_environment_once() {
        let bad = "BadDeviceToken";
        use Env::*;
        assert_eq!(next(Production, Production, 400, bad), Next::Retry(Sandbox));
        assert_eq!(next(Sandbox, Sandbox, 400, bad), Next::Retry(Production));
        // Bad at both: gone.
        assert_eq!(next(Production, Sandbox, 400, bad), Next::Remove);
        // Good at the other one: kept there.
        assert_eq!(next(Production, Sandbox, 200, ""), Next::Sent { moved: true });
        assert_eq!(next(Production, Production, 200, ""), Next::Sent { moved: false });
        // The other environment fails for another reason: keep it as it was.
        assert_eq!(next(Production, Sandbox, 429, "TooManyRequests"), Next::Keep);
        assert_eq!(next(Production, Sandbox, 410, "Unregistered"), Next::Remove);
    }

    #[test]
    fn final_answers_remove_without_a_retry() {
        use Env::*;
        assert_eq!(next(Production, Production, 410, "Unregistered"), Next::Remove);
        assert_eq!(next(Sandbox, Sandbox, 400, "DeviceTokenNotForTopic"), Next::Remove);
        assert_eq!(next(Sandbox, Sandbox, 403, "ExpiredProviderToken"), Next::Keep);
        assert_eq!(next(Sandbox, Sandbox, 500, ""), Next::Keep);
    }

    #[test]
    fn logs_name_a_device_by_its_first_eight_characters() {
        let token = "7bfbcfbb".to_string() + &"0a".repeat(28);
        let line = describe(&token, Env::Production);
        assert_eq!(line, "7bfbcfbb… (production)");
        assert!(!line.contains(&token));
        assert_eq!(token_prefix("abc"), "abc");
        assert_eq!(token_prefix("abcdefgé123"), "abcdefgé");
        assert_eq!(describe_answer(400, "BadDeviceToken"), "400 BadDeviceToken");
        assert_eq!(describe_answer(500, ""), "500");
        assert_eq!(reason(r#"{"reason":"BadDeviceToken"}"#), "BadDeviceToken");
        assert_eq!(reason("oops"), "");
        assert_eq!(Env::Sandbox.other(), Env::Production);
    }

    #[test]
    fn settling_leaves_a_fresh_sign_up_alone() {
        let dev = |t: &str, env| Device { token: t.repeat(64), env };
        let mut devices = vec![dev("a", Env::Production), dev("b", Env::Production), dev("c", Env::Sandbox), dev("d", Env::Sandbox)];
        let gone = [dev("a", Env::Production), dev("c", Env::Production)];
        let moved = [(dev("b", Env::Production), Env::Sandbox), (dev("d", Env::Production), Env::Production)];
        settle(&mut devices, &gone, &moved);
        // a removed, b moved; c and d signed up again with another
        // environment while the send went on: left as they are.
        assert_eq!(devices, vec![dev("b", Env::Sandbox), dev("c", Env::Sandbox), dev("d", Env::Sandbox)]);
    }

    #[test]
    fn only_a_403_at_the_saved_environment_refuses_the_provider_token() {
        assert!(provider_token_refused(Env::Production, Env::Production, 403));
        assert!(!provider_token_refused(Env::Production, Env::Sandbox, 403));
        assert!(!provider_token_refused(Env::Production, Env::Production, 400));
    }

    #[test]
    fn env_names_are_the_ones_on_disk() {
        for env in [Env::Sandbox, Env::Production] {
            assert_eq!(serde_json::to_string(&env).unwrap(), format!("\"{}\"", env.name()));
        }
    }
}
