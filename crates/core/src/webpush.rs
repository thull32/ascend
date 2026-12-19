//! Web push messages, the cryptography only: the `aes128gcm` content
//! encoding of RFC 8291 (on RFC 8188) and the VAPID token of RFC 8292.
//! Sending, storage and which endpoints are allowed live in
//! [`crate::services::push`].
//!
//! Pure Rust on RustCrypto (`p256`, `aes-gcm`, `hkdf`, `sha2`): no OpenSSL
//! and no C code, so the build and the distroless image stay as they are.
//!
//! * **Encryption.** Each message gets a fresh sender key pair and salt. The
//!   ECDH secret with the browser's `p256dh` key is combined with the
//!   subscription's `auth` secret, then HKDF gives the content key and nonce.
//!   A message is one record: the plaintext, the `0x02` delimiter, no
//!   further padding.
//! * **VAPID.** An ES256 JWT naming the push service's origin (`aud`), an
//!   expiry under 24 hours (`exp`) and how to reach the operator (`sub`),
//!   sent with the public key as `Authorization: vapid t=..., k=...`.
use aes_gcm::Aes128Gcm;
use aes_gcm::aead::{Aead, KeyInit};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hkdf::Hkdf;
use p256::ecdsa::signature::Signer;
use p256::ecdsa::{Signature, SigningKey};
use p256::elliptic_curve::Generate;
use p256::elliptic_curve::sec1::ToSec1Point;
use p256::{PublicKey, SecretKey};
use rand::RngExt;
use sha2::Sha256;

/// The record size written in the header. One record carries the whole
/// message, so this only has to be at least the message's size.
const RECORD_SIZE: u32 = 4096;
/// Salt (16) + record size (4) + key id length (1) + sender key (65).
const HEADER_LEN: usize = 86;
/// AES-GCM's tag.
const TAG_LEN: usize = 16;
/// Push services accept 4096 octets of body; the header, the delimiter and
/// the tag leave this much for the message.
pub const MAX_PLAINTEXT: usize = 4096 - HEADER_LEN - 1 - TAG_LEN;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum Error {
    #[error("{0}")]
    Key(&'static str),
    #[error("the message is longer than one push record allows")]
    TooLong,
    #[error("the message could not be decrypted: {0}")]
    Decrypt(&'static str),
}

/// Unpadded base64url, the encoding of every key and token here.
pub fn b64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

/// Decodes base64url, padded or not. Browsers send it unpadded; some tools
/// print keys padded or in the standard alphabet, which is accepted too.
pub fn unb64(s: &str) -> Option<Vec<u8>> {
    let s: String = s
        .trim()
        .trim_end_matches('=')
        .chars()
        .map(|c| match c {
            '+' => '-',
            '/' => '_',
            c => c,
        })
        .collect();
    URL_SAFE_NO_PAD.decode(s).ok()
}

/// The uncompressed SEC1 form (65 octets) push uses for public keys.
fn uncompressed(key: &PublicKey) -> [u8; 65] {
    let point = key.to_sec1_point(false);
    let mut out = [0u8; 65];
    out.copy_from_slice(point.as_bytes());
    out
}

/// A subscription's keys, as the browser's `PushSubscription` gives them.
#[derive(Clone, Debug)]
pub struct ReceiverKeys {
    public: PublicKey,
    public_bytes: [u8; 65],
    auth: [u8; 16],
}

impl ReceiverKeys {
    /// Parses `keys.p256dh` (an uncompressed P-256 point) and `keys.auth`
    /// (16 octets), both base64url.
    pub fn parse(p256dh: &str, auth: &str) -> Result<Self, Error> {
        let public_bytes: [u8; 65] = unb64(p256dh)
            .and_then(|b| b.try_into().ok())
            .ok_or(Error::Key("p256dh must be a 65-octet P-256 public key in base64url"))?;
        if public_bytes[0] != 0x04 {
            return Err(Error::Key("p256dh must be an uncompressed point"));
        }
        let public =
            PublicKey::from_sec1_bytes(&public_bytes).map_err(|_| Error::Key("p256dh is not a P-256 point"))?;
        let auth: [u8; 16] =
            unb64(auth).and_then(|b| b.try_into().ok()).ok_or(Error::Key("auth must be 16 octets in base64url"))?;
        Ok(Self { public, public_bytes, auth })
    }
}

/// Encrypts `plaintext` for one subscription: the request body to POST,
/// sent with `Content-Encoding: aes128gcm`.
pub fn encrypt(plaintext: &[u8], to: &ReceiverKeys) -> Result<Vec<u8>, Error> {
    let mut salt = [0u8; 16];
    rand::rng().fill(&mut salt);
    encrypt_with(plaintext, to, &SecretKey::generate(), salt)
}

fn encrypt_with(plaintext: &[u8], to: &ReceiverKeys, sender: &SecretKey, salt: [u8; 16]) -> Result<Vec<u8>, Error> {
    if plaintext.len() > MAX_PLAINTEXT {
        return Err(Error::TooLong);
    }
    let as_public = uncompressed(&sender.public_key());
    let shared = sender.diffie_hellman(&to.public);
    let (cek, nonce) = derive(shared.raw_secret_bytes(), &to.auth, &to.public_bytes, &as_public, &salt);
    let mut record = Vec::with_capacity(plaintext.len() + 1);
    record.extend_from_slice(plaintext);
    record.push(0x02);
    let cipher = Aes128Gcm::new_from_slice(&cek).map_err(|_| Error::Key("content key"))?;
    let sealed = cipher.encrypt(&nonce.into(), record.as_slice()).map_err(|_| Error::TooLong)?;
    let mut body = Vec::with_capacity(HEADER_LEN + sealed.len());
    body.extend_from_slice(&salt);
    body.extend_from_slice(&RECORD_SIZE.to_be_bytes());
    body.push(65);
    body.extend_from_slice(&as_public);
    body.extend_from_slice(&sealed);
    Ok(body)
}

/// The content key and nonce (RFC 8291, section 3.4).
fn derive(ecdh: &[u8], auth: &[u8], ua_public: &[u8; 65], as_public: &[u8; 65], salt: &[u8]) -> ([u8; 16], [u8; 12]) {
    let mut key_info = Vec::with_capacity(14 + 65 + 65);
    key_info.extend_from_slice(b"WebPush: info\0");
    key_info.extend_from_slice(ua_public);
    key_info.extend_from_slice(as_public);
    let mut ikm = [0u8; 32];
    Hkdf::<Sha256>::new(Some(auth), ecdh).expand(&key_info, &mut ikm).expect("32 octets is a valid HKDF length");
    let prk = Hkdf::<Sha256>::new(Some(salt), &ikm);
    let mut cek = [0u8; 16];
    prk.expand(b"Content-Encoding: aes128gcm\0", &mut cek).expect("16 octets is a valid HKDF length");
    let mut nonce = [0u8; 12];
    prk.expand(b"Content-Encoding: nonce\0", &mut nonce).expect("12 octets is a valid HKDF length");
    (cek, nonce)
}

/// Decrypts a message the way the browser does, given the subscription's
/// private key and auth secret. The server never holds those; this is for
/// tests, which play the browser.
pub fn decrypt(body: &[u8], receiver_private: &[u8], auth: &[u8]) -> Result<Vec<u8>, Error> {
    if body.len() < HEADER_LEN + TAG_LEN + 1 {
        return Err(Error::Decrypt("too short"));
    }
    let receiver = SecretKey::from_slice(receiver_private).map_err(|_| Error::Key("receiver private key"))?;
    let salt = &body[..16];
    let record_size = u32::from_be_bytes(body[16..20].try_into().expect("four octets"));
    if body[20] != 65 {
        return Err(Error::Decrypt("the key id is not a P-256 public key"));
    }
    let as_public: [u8; 65] = body[21..HEADER_LEN].try_into().expect("65 octets");
    let sender = PublicKey::from_sec1_bytes(&as_public).map_err(|_| Error::Decrypt("sender key"))?;
    let sealed = &body[HEADER_LEN..];
    if sealed.len() > record_size as usize {
        return Err(Error::Decrypt("more than one record"));
    }
    let shared = receiver.diffie_hellman(&sender);
    let ua_public = uncompressed(&receiver.public_key());
    let (cek, nonce) = derive(shared.raw_secret_bytes(), auth, &ua_public, &as_public, salt);
    let cipher = Aes128Gcm::new_from_slice(&cek).map_err(|_| Error::Key("content key"))?;
    let mut record = cipher.decrypt(&nonce.into(), sealed).map_err(|_| Error::Decrypt("authentication failed"))?;
    // Padding: zeros after the delimiter, which for the last record is 0x02.
    while record.last() == Some(&0) {
        record.pop();
    }
    match record.pop() {
        Some(0x02) => Ok(record),
        _ => Err(Error::Decrypt("bad padding delimiter")),
    }
}

/// A fresh P-256 key pair as (public, private), base64url: for VAPID
/// (`ascend-api --generate-vapid-keys`) or a test's subscription.
pub fn generate_keys() -> (String, String) {
    let secret = SecretKey::generate();
    (b64(&uncompressed(&secret.public_key())), b64(&secret.to_bytes()))
}

/// The application server's VAPID identity (RFC 8292).
#[derive(Clone)]
pub struct Vapid {
    key: SigningKey,
    public: String,
}

impl std::fmt::Debug for Vapid {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Vapid").field("public", &self.public).finish_non_exhaustive()
    }
}

impl Vapid {
    /// Loads a key pair from base64url: the private scalar (32 octets) and
    /// the uncompressed public key (65 octets), which must match.
    pub fn from_base64(private: &str, public: &str) -> Result<Self, Error> {
        let secret = unb64(private)
            .filter(|b| b.len() == 32)
            .and_then(|b| SecretKey::from_slice(&b).ok())
            .ok_or(Error::Key("the private key must be a P-256 scalar: 32 octets in base64url"))?;
        let given = unb64(public).ok_or(Error::Key("the public key is not base64url"))?;
        let derived = uncompressed(&secret.public_key());
        if given.as_slice() != derived.as_slice() {
            return Err(Error::Key("the public key does not belong to the private key"));
        }
        Ok(Self { key: SigningKey::from(secret), public: b64(&derived) })
    }

    /// The public key browsers subscribe with (`applicationServerKey`).
    pub fn public_key(&self) -> &str {
        &self.public
    }

    /// The `Authorization` header for a push service at `audience` (the
    /// endpoint's origin), valid until `expires` (Unix seconds).
    pub fn authorization(&self, audience: &str, subject: &str, expires: i64) -> String {
        let header = b64(br#"{"typ":"JWT","alg":"ES256"}"#);
        let claims = serde_json::json!({ "aud": audience, "exp": expires, "sub": subject });
        let signing_input = format!("{header}.{}", b64(claims.to_string().as_bytes()));
        let signature: Signature = self.key.sign(signing_input.as_bytes());
        format!("vapid t={signing_input}.{}, k={}", b64(&signature.to_bytes()), self.public)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> Vec<u8> {
        unb64(&s.split_whitespace().collect::<String>()).unwrap()
    }

    /// RFC 8291, section 5 and Appendix A.
    const AUTH: &str = "BTBZMqHH6r4Tts7J_aSIgg";
    const UA_PRIVATE: &str = "q1dXpw3UpT5VOmu_cf_v6ih07Aems3njxI-JWgLcM94";
    const UA_PUBLIC: &str = "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4";
    const AS_PRIVATE: &str = "yfWPiYE-n46HLnH0KqZOF1fJJU3MYrct3AELtAQ-oRw";
    const AS_PUBLIC: &str = "BP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A8";
    const SALT: &str = "DGv6ra1nlYgDCS1FRnbzlw";
    const PLAINTEXT: &str = "When I grow up, I want to be a watermelon";
    const BODY: &str = "DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27ml
        mlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A_yl95bQpu6cVPT
        pK4Mqgkf1CXztLVBSt2Ks3oZwbuwXPXLWyouBWLVWGNWQexSgSxsj_Qulcy4a-fN";

    #[test]
    fn rfc_8291_appendix_a() {
        let to = ReceiverKeys::parse(UA_PUBLIC, AUTH).unwrap();
        let sender = SecretKey::from_slice(&d(AS_PRIVATE)).unwrap();
        assert_eq!(uncompressed(&sender.public_key()).to_vec(), d(AS_PUBLIC));

        // The intermediate values.
        let shared = sender.diffie_hellman(&to.public);
        assert_eq!(shared.raw_secret_bytes().to_vec(), d("kyrL1jIIOHEzg3sM2ZWRHDRB62YACZhhSlknJ672kSs"));
        let as_public: [u8; 65] = d(AS_PUBLIC).try_into().unwrap();
        let (cek, nonce) = derive(shared.raw_secret_bytes(), &to.auth, &to.public_bytes, &as_public, &d(SALT));
        assert_eq!(cek.to_vec(), d("oIhVW04MRdy2XN9CiKLxTg"));
        assert_eq!(nonce.to_vec(), d("4h_95klXJ5E_qnoN"));

        // The message.
        let salt: [u8; 16] = d(SALT).try_into().unwrap();
        let body = encrypt_with(PLAINTEXT.as_bytes(), &to, &sender, salt).unwrap();
        assert_eq!(body, d(BODY));
        assert_eq!(decrypt(&d(BODY), &d(UA_PRIVATE), &d(AUTH)).unwrap(), PLAINTEXT.as_bytes());
    }

    #[test]
    fn a_message_round_trips_with_the_subscriptions_private_key() {
        let (public, private) = generate_keys();
        let auth = b64(&[7u8; 16]);
        let to = ReceiverKeys::parse(&public, &auth).unwrap();
        let message = br#"{"title":"Your Ascend study for today"}"#;
        let first = encrypt(message, &to).unwrap();
        let second = encrypt(message, &to).unwrap();
        assert_ne!(first, second, "a fresh key and salt every time");
        for body in [first, second] {
            assert_eq!(decrypt(&body, &d(&private), &[7u8; 16]).unwrap(), message);
        }
        // Another subscription's keys cannot read it.
        let (_, other) = generate_keys();
        let body = encrypt(message, &to).unwrap();
        assert!(decrypt(&body, &d(&other), &[7u8; 16]).is_err());
        assert!(decrypt(&body, &d(&private), &[8u8; 16]).is_err());
        // One record at most.
        assert_eq!(encrypt(&vec![b'a'; MAX_PLAINTEXT + 1], &to), Err(Error::TooLong));
        assert_eq!(encrypt(&vec![b'a'; MAX_PLAINTEXT], &to).unwrap().len(), 4096);
    }

    #[test]
    fn malformed_subscription_keys_are_refused() {
        let (public, _) = generate_keys();
        let auth = b64(&[1u8; 16]);
        assert!(ReceiverKeys::parse(&public, &auth).is_ok());
        assert!(ReceiverKeys::parse(&format!("{public}="), &format!("{auth}==")).is_ok(), "padding is accepted");
        assert!(ReceiverKeys::parse("not base64!", &auth).is_err());
        assert!(ReceiverKeys::parse(&b64(&[4u8; 65]), &auth).is_err(), "not on the curve");
        assert!(ReceiverKeys::parse(&public, &b64(&[1u8; 15])).is_err());
    }

    #[test]
    fn the_vapid_token_is_an_es256_jwt_for_the_push_service() {
        use p256::ecdsa::VerifyingKey;
        use p256::ecdsa::signature::Verifier;
        let (public, private) = generate_keys();
        let vapid = Vapid::from_base64(&private, &public).unwrap();
        assert_eq!(vapid.public_key(), public);
        let header = vapid.authorization("https://fcm.googleapis.com", "mailto:ops@example.com", 1_900_000_000);
        let (token, key) = header.strip_prefix("vapid t=").unwrap().split_once(", k=").unwrap();
        assert_eq!(key, public);
        let (signing_input, signature) = token.rsplit_once('.').unwrap();
        let (jwt_header, claims) = signing_input.split_once('.').unwrap();
        let jwt_header: serde_json::Value = serde_json::from_slice(&d(jwt_header)).unwrap();
        assert_eq!(jwt_header, serde_json::json!({"typ": "JWT", "alg": "ES256"}));
        let claims: serde_json::Value = serde_json::from_slice(&d(claims)).unwrap();
        assert_eq!(
            claims,
            serde_json::json!({"aud": "https://fcm.googleapis.com", "exp": 1_900_000_000, "sub": "mailto:ops@example.com"})
        );
        let verifying = VerifyingKey::from_sec1_bytes(&d(&public)).unwrap();
        let signature = Signature::from_slice(&d(signature)).unwrap();
        assert!(verifying.verify(signing_input.as_bytes(), &signature).is_ok());
    }

    #[test]
    fn a_vapid_pair_must_match() {
        let (public, private) = generate_keys();
        let (other_public, _) = generate_keys();
        assert!(Vapid::from_base64(&private, &other_public).is_err());
        assert!(Vapid::from_base64(&public, &private).is_err(), "swapped");
        assert!(Vapid::from_base64("", &public).is_err());
        assert!(Vapid::from_base64(&b64(&[0u8; 32]), &public).is_err(), "zero is not a key");
    }
}
