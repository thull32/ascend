//! Push notifications: the second channel for the daily reminder, beside
//! email. A learner turns them on per device; the browser subscribes with
//! its vendor's push service (Google, Mozilla, Apple or Microsoft) and gives
//! us an endpoint URL and two keys, stored in `push_subscriptions`. To
//! notify, we encrypt the message to those keys ([`crate::webpush`]) and
//! POST it to the endpoint, signed with our VAPID key. The push service
//! sees that a message went to the device and when, never what it says.
//!
//! The endpoint is a URL the client chose and the server will POST to, so it
//! is checked against the known push services when saved and again before
//! every send ([`known_push_service`]); redirects are not followed and a
//! send gives up after a few seconds. Tests replace the check
//! ([`PushService::with_endpoint_check`]) to point at a local stand-in; no
//! setting widens it in a deployment.
use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use sea_orm::*;
use secrecy::ExposeSecret;
use serde::{Deserialize, Serialize};
use url::Url;
use uuid::Uuid;

use crate::config::PushConfig;
use crate::error::{AppError, AppResult};
use crate::webpush::{self, ReceiverKeys, Vapid};

/// Devices with notifications on, per learner. Past it, the device heard
/// from least recently is dropped to make room.
pub const MAX_DEVICES: i64 = 10;
/// Real endpoints are a few hundred characters.
const MAX_ENDPOINT_LEN: usize = 2048;
/// VAPID tokens may last up to 24 hours; ours last 12.
const TOKEN_HOURS: i64 = 12;

/// Push services by exact host, and by suffix for vendors with many hosts.
const PUSH_HOSTS: &[&str] = &["fcm.googleapis.com", "updates.push.services.mozilla.com"];
const PUSH_HOST_SUFFIXES: &[&str] = &[".push.apple.com", ".notify.windows.com"];

/// Whether the server may POST to `endpoint`.
pub type EndpointCheck = Arc<dyn Fn(&Url) -> bool + Send + Sync>;

/// The production check: an `https` URL on the default port, no user info,
/// and a host name (never an IP address) of a known push service.
pub fn known_push_service(endpoint: &Url) -> bool {
    if endpoint.scheme() != "https" || !endpoint.username().is_empty() || endpoint.password().is_some() {
        return false;
    }
    // `port()` is None for the scheme's default port.
    if endpoint.port().is_some() {
        return false;
    }
    let Some(url::Host::Domain(host)) = endpoint.host() else { return false };
    PUSH_HOSTS.contains(&host) || PUSH_HOST_SUFFIXES.iter().any(|s| host.len() > s.len() && host.ends_with(s))
}

/// A browser's `PushSubscription`, as `toJSON()` gives it (its
/// `expirationTime` is ignored).
#[derive(Debug, Deserialize)]
pub struct NewSubscription {
    pub endpoint: String,
    pub keys: SubscriptionKeys,
}

#[derive(Debug, Deserialize)]
pub struct SubscriptionKeys {
    pub p256dh: String,
    pub auth: String,
}

/// What the service worker (`web/public/sw.js`) shows. A newer notification
/// with the same `tag` replaces an older one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notification {
    pub title: String,
    pub body: String,
    pub tag: String,
    /// Opened when the notification is clicked.
    pub url: String,
}

/// How a message should travel: how long the push service keeps it for an
/// offline device, and a topic under which a newer message replaces one not
/// yet delivered.
#[derive(Debug, Clone, Copy)]
pub struct Delivery {
    pub ttl: Duration,
    pub topic: Option<&'static str>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Sent {
    /// Devices the learner has notifications on.
    pub devices: usize,
    /// Of those, how many push services accepted the message.
    pub delivered: usize,
}

#[derive(Clone)]
pub struct PushService {
    db: DatabaseConnection,
    client: reqwest::Client,
    vapid: Option<Arc<(Vapid, String)>>,
    allowed: EndpointCheck,
}

fn stmt<I: IntoIterator<Item = Value>>(sql: &str, values: I) -> Statement {
    Statement::from_sql_and_values(DatabaseBackend::Postgres, sql, values)
}

fn not_set_up() -> AppError {
    AppError::Unavailable { message: "push notifications are not set up on this server".into(), retry_after_secs: None }
}

enum Outcome {
    Delivered,
    /// 404 or 410: the subscription is gone for good.
    Gone,
    Failed(String),
}

impl PushService {
    /// Enabled when `config` holds a VAPID key pair (`VAPID_*`, checked
    /// when the configuration was loaded).
    pub fn new(db: DatabaseConnection, config: Option<&PushConfig>) -> anyhow::Result<Self> {
        let vapid = match config {
            Some(c) => Some(Arc::new((
                Vapid::from_base64(c.private_key.expose_secret(), &c.public_key)
                    .map_err(|e| anyhow::anyhow!("VAPID keys: {e}"))?,
                c.subject.clone(),
            ))),
            None => None,
        };
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(3))
            .timeout(Duration::from_secs(8))
            .user_agent(concat!("ascend/", env!("CARGO_PKG_VERSION")))
            .build()?;
        Ok(Self { db, client, vapid, allowed: Arc::new(known_push_service) })
    }

    /// Replaces the endpoint check; for tests that stand up a push service.
    pub fn with_endpoint_check(mut self, check: EndpointCheck) -> Self {
        self.allowed = check;
        self
    }

    pub fn enabled(&self) -> bool {
        self.vapid.is_some()
    }

    /// The key browsers subscribe with (`applicationServerKey`).
    pub fn public_key(&self) -> AppResult<&str> {
        self.vapid.as_ref().map(|v| v.0.public_key()).ok_or_else(not_set_up)
    }

    fn check_endpoint(&self, endpoint: &str) -> AppResult<Url> {
        let refused = || AppError::validation("the endpoint is not a push service this site sends to");
        if endpoint.len() > MAX_ENDPOINT_LEN {
            return Err(refused());
        }
        let url = Url::parse(endpoint).map_err(|_| refused())?;
        if (self.allowed)(&url) { Ok(url) } else { Err(refused()) }
    }

    /// Saves a device's subscription for the learner and returns how many
    /// devices they now have. Saving one already stored refreshes its keys;
    /// one stored for another account moves to this one (the device belongs
    /// to whoever turned notifications on there last).
    pub async fn subscribe(&self, user_id: Uuid, sub: NewSubscription) -> AppResult<usize> {
        if !self.enabled() {
            return Err(not_set_up());
        }
        self.check_endpoint(&sub.endpoint)?;
        ReceiverKeys::parse(&sub.keys.p256dh, &sub.keys.auth).map_err(|e| AppError::validation(e.to_string()))?;
        let txn = self.db.begin().await?;
        // One learner's saves queue here, so the cap holds under concurrency.
        txn.execute_raw(stmt("SELECT 1 FROM users WHERE id = $1 FOR UPDATE", [user_id.into()])).await?;
        txn.execute_raw(stmt(
            "INSERT INTO push_subscriptions (id, user_id, endpoint, p256dh, auth) VALUES ($1, $2, $3, $4, $5) \
             ON CONFLICT (endpoint) DO UPDATE SET p256dh = EXCLUDED.p256dh, auth = EXCLUDED.auth, \
               created_at = CASE WHEN push_subscriptions.user_id = EXCLUDED.user_id \
                            THEN push_subscriptions.created_at ELSE now() END, \
               last_success_at = CASE WHEN push_subscriptions.user_id = EXCLUDED.user_id \
                                 THEN push_subscriptions.last_success_at END, \
               user_id = EXCLUDED.user_id",
            [
                Uuid::now_v7().into(),
                user_id.into(),
                sub.endpoint.clone().into(),
                sub.keys.p256dh.trim().into(),
                sub.keys.auth.trim().into(),
            ],
        ))
        .await?;
        txn.execute_raw(stmt(
            "DELETE FROM push_subscriptions WHERE id IN ( \
               SELECT id FROM push_subscriptions WHERE user_id = $1 AND endpoint <> $2 \
               ORDER BY coalesce(last_success_at, created_at) DESC, created_at DESC OFFSET $3)",
            [user_id.into(), sub.endpoint.into(), (MAX_DEVICES - 1).into()],
        ))
        .await?;
        let devices = count(&txn, user_id).await?;
        txn.commit().await?;
        Ok(devices)
    }

    /// Forgets one of the learner's devices; whether it was stored.
    pub async fn unsubscribe(&self, user_id: Uuid, endpoint: &str) -> AppResult<bool> {
        let done = self
            .db
            .execute_raw(stmt(
                "DELETE FROM push_subscriptions WHERE user_id = $1 AND endpoint = $2",
                [user_id.into(), endpoint.into()],
            ))
            .await?;
        Ok(done.rows_affected() > 0)
    }

    /// The endpoints of the learner's devices, so a browser can tell whether
    /// its own subscription is stored for this account.
    pub async fn endpoints(&self, user_id: Uuid) -> AppResult<Vec<String>> {
        self.db
            .query_all_raw(stmt(
                "SELECT endpoint FROM push_subscriptions WHERE user_id = $1 ORDER BY created_at",
                [user_id.into()],
            ))
            .await?
            .iter()
            .map(|r| r.try_get("", "endpoint").map_err(Into::into))
            .collect()
    }

    /// Sends `message` to every device of the learner. A device whose push
    /// service says it is gone (404, 410) is forgotten; any other failure is
    /// logged and the device kept. Nothing is retried.
    pub async fn send(&self, user_id: Uuid, message: &Notification, how: Delivery) -> AppResult<Sent> {
        let Some(vapid) = self.vapid.as_ref() else { return Ok(Sent::default()) };
        let rows = self
            .db
            .query_all_raw(stmt(
                "SELECT id, endpoint, p256dh, auth FROM push_subscriptions WHERE user_id = $1",
                [user_id.into()],
            ))
            .await?;
        let payload = serde_json::to_vec(message).map_err(AppError::internal)?;
        let mut sent = Sent { devices: rows.len(), delivered: 0 };
        for r in rows {
            let (id, endpoint): (Uuid, String) = (r.try_get("", "id")?, r.try_get("", "endpoint")?);
            let (p256dh, auth): (String, String) = (r.try_get("", "p256dh")?, r.try_get("", "auth")?);
            let outcome = match (self.check_endpoint(&endpoint), ReceiverKeys::parse(&p256dh, &auth)) {
                (Ok(url), Ok(keys)) => self.post(&vapid.0, &vapid.1, url, &keys, &payload, how).await,
                // Saved under another check, or damaged: it can never be sent to.
                _ => Outcome::Gone,
            };
            match outcome {
                Outcome::Delivered => {
                    sent.delivered += 1;
                    self.db
                        .execute_raw(stmt(
                            "UPDATE push_subscriptions SET last_success_at = now() WHERE id = $1",
                            [id.into()],
                        ))
                        .await?;
                }
                Outcome::Gone => {
                    sent.devices -= 1;
                    self.db.execute_raw(stmt("DELETE FROM push_subscriptions WHERE id = $1", [id.into()])).await?;
                }
                Outcome::Failed(why) => tracing::warn!(reason = %why, "push notification failed"),
            }
        }
        Ok(sent)
    }

    async fn post(
        &self,
        vapid: &Vapid,
        subject: &str,
        url: Url,
        keys: &ReceiverKeys,
        payload: &[u8],
        how: Delivery,
    ) -> Outcome {
        let body = match webpush::encrypt(payload, keys) {
            Ok(b) => b,
            Err(e) => return Outcome::Failed(e.to_string()),
        };
        let host = url.host_str().unwrap_or_default().to_string();
        // Longest first, so a whole URL is replaced before its parts.
        let secret = [
            Some(url.as_str().to_string()),
            Some(url.path().to_string()),
            url.query().map(str::to_string),
            url.path_segments().and_then(|mut s| s.next_back()).map(str::to_string),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
        let audience = url.origin().ascii_serialization();
        let expires = Utc::now().timestamp() + TOKEN_HOURS * 3600;
        let mut request = self
            .client
            .post(url)
            .header("authorization", vapid.authorization(&audience, subject, expires))
            .header("ttl", how.ttl.as_secs().to_string())
            .header("content-encoding", "aes128gcm")
            .header("content-type", "application/octet-stream")
            .header("urgency", "normal")
            .body(body);
        if let Some(topic) = how.topic {
            request = request.header("topic", topic);
        }
        match request.send().await {
            Ok(r) if r.status().is_success() => Outcome::Delivered,
            Ok(r) if matches!(r.status().as_u16(), 404 | 410) => Outcome::Gone,
            // The body may explain (a bad token, a quota); never the content.
            Ok(r) => {
                let status = r.status();
                let detail = redact(&r.text().await.unwrap_or_default(), &secret);
                Outcome::Failed(format!("{host} answered {status}: {}", detail.chars().take(200).collect::<String>()))
            }
            // The endpoint is a capability: the error must not carry it.
            Err(e) => Outcome::Failed(format!(
                "{host}: {}",
                if e.is_timeout() { "timed out".into() } else { e.without_url().to_string() }
            )),
        }
    }
}

/// `text` without the endpoint's path and query, which name the device and
/// act as its credential; logs may show the host only.
fn redact(text: &str, secret: &[String]) -> String {
    secret.iter().filter(|s| s.len() > 1).fold(text.to_string(), |t, s| t.replace(s.as_str(), "<endpoint>"))
}

async fn count<C: ConnectionTrait>(db: &C, user_id: Uuid) -> AppResult<usize> {
    let row = db
        .query_one_raw(stmt(
            "SELECT count(*)::bigint AS n FROM push_subscriptions WHERE user_id = $1",
            [user_id.into()],
        ))
        .await?;
    let n: i64 = match row {
        Some(r) => r.try_get("", "n")?,
        None => 0,
    };
    Ok(usize::try_from(n).unwrap_or(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn allowed(s: &str) -> bool {
        known_push_service(&Url::parse(s).unwrap())
    }

    #[test]
    fn failure_text_never_carries_the_endpoint() {
        let url = Url::parse("https://wns2-par02p.notify.windows.com/w/?token=BQYAAAsecret").unwrap();
        let secret = vec![url.as_str().to_string(), url.path().to_string(), url.query().unwrap().to_string()];
        let text = format!("bad token for {url} (token=BQYAAAsecret)");
        let out = redact(&text, &secret);
        assert!(!out.contains("BQYAAAsecret") && !out.contains("/w/"), "{out}");
        assert_eq!(redact("quota exceeded", &secret), "quota exceeded");
    }

    #[tokio::test]
    async fn a_connection_error_names_the_host_only() {
        let service = PushService::new(DatabaseConnection::default(), None).unwrap();
        let (public, _) = crate::webpush::generate_keys();
        let keys = ReceiverKeys::parse(&public, &crate::webpush::b64(&[1u8; 16])).unwrap();
        let (vpub, vpriv) = crate::webpush::generate_keys();
        let vapid = Vapid::from_base64(&vpriv, &vpub).unwrap();
        // Nothing listens on port 9.
        let url = Url::parse("http://127.0.0.1:9/push/a-device-token").unwrap();
        let how = Delivery { ttl: Duration::from_secs(60), topic: None };
        match service.post(&vapid, "mailto:ops@example.com", url, &keys, b"{}", how).await {
            Outcome::Failed(why) => assert!(!why.contains("a-device-token") && !why.contains("/push/"), "{why}"),
            _ => panic!("expected a failure"),
        }
    }

    #[test]
    fn only_the_known_push_services_are_sent_to() {
        for ok in [
            "https://fcm.googleapis.com/fcm/send/abc:def",
            "https://updates.push.services.mozilla.com/wpush/v2/gAAAA",
            "https://web.push.apple.com/QGuQyavXutnMHT",
            "https://wns2-par02p.notify.windows.com/w/?token=BQYAAA",
            "https://FCM.googleapis.com:443/fcm/send/x",
        ] {
            assert!(allowed(ok), "{ok}");
        }
        for refused in [
            "http://fcm.googleapis.com/fcm/send/x",
            "https://fcm.googleapis.com:8443/fcm/send/x",
            "https://user:pw@fcm.googleapis.com/fcm/send/x",
            "https://fcm.googleapis.com.evil.test/x",
            "https://evilfcm.googleapis.com/x",
            "https://push.apple.com/x",
            "https://evil.test/.push.apple.com",
            "https://127.0.0.1/x",
            "https://[::1]/x",
            "https://169.254.169.254/latest/meta-data",
            "https://localhost/x",
            "https://metadata.google.internal/x",
            "ftp://fcm.googleapis.com/x",
        ] {
            assert!(!allowed(refused), "{refused}");
        }
    }
}
