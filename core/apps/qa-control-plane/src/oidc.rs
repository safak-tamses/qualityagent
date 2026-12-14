//! OIDC SSO (platform §15.1): yöneticiler kurumun kimlik sağlayıcısından (Okta, Entra ID, Google,
//! Keycloak…) aldıkları ID token ile control plane'e girer.
//!
//! Kiracı başına bir SSO bağlaması tutulur (`PUT /v1/sso`): issuer, client id ve kimin yönetici
//! olduğu (e-posta, alan adı ya da grup). Doğrulama:
//! 1. Token'ın `iss`'i ve `aud`'u bir kiracının bağlamasıyla eşleşir.
//! 2. İmza issuer'ın JWKS anahtarıyla doğrulanır (RS256 ya da ES256; `none` ve HMAC reddedilir).
//! 3. `exp` / `nbf` (60 sn tolerans), `email_verified` ve yetki kuralı denetlenir.
//!
//! JWKS, issuer'ın `/.well-known/openid-configuration` belgesinden bulunur ve 1 saat önbelleklenir;
//! bilinmeyen `kid` görülürse bir kez yeniden çekilir (anahtar rotasyonu).

use anyhow::{Context, Result, anyhow, bail};
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SsoConfig {
    /// ör. `https://acme.okta.com`, `https://login.microsoftonline.com/<tenant>/v2.0`.
    pub issuer: String,
    /// IdP'de kayıtlı uygulamanın client id'si (`aud`).
    pub client_id: String,
    /// Yönetici sayılan e-postalar.
    #[serde(default)]
    pub admin_emails: Vec<String>,
    /// Bu alan adlarındaki doğrulanmış e-postalar yönetici sayılır (ör. `acme.com`).
    #[serde(default)]
    pub admin_domains: Vec<String>,
    /// Bu gruplardan birinin üyesi yönetici sayılır.
    #[serde(default)]
    pub admin_groups: Vec<String>,
    /// Grup claim'inin adı (varsayılan `groups`).
    #[serde(default)]
    pub groups_claim: Option<String>,
}

impl SsoConfig {
    pub fn validate(&self) -> Result<()> {
        if !self.issuer.starts_with("https://")
            && !self.issuer.starts_with("http://127.0.0.1")
            && !self.issuer.starts_with("http://localhost")
        {
            bail!("issuer must be an https URL");
        }
        if self.client_id.trim().is_empty() {
            bail!("clientId is required");
        }
        if self.admin_emails.is_empty() && self.admin_domains.is_empty() && self.admin_groups.is_empty() {
            bail!("at least one of adminEmails, adminDomains or adminGroups is required");
        }
        Ok(())
    }

    /// Doğrulanmış claim'ler bu bağlamada yöneticiyi tanımlıyor mu; tanımlıyorsa kimlik (e-posta ya da sub).
    pub fn admit(&self, claims: &Value) -> Option<String> {
        let email = claims["email"].as_str().map(str::to_ascii_lowercase);
        let verified = claims["email_verified"].as_bool() != Some(false);
        let by_email = email.as_ref().is_some_and(|e| {
            verified
                && (self.admin_emails.iter().any(|a| a.eq_ignore_ascii_case(e))
                    || self.admin_domains.iter().any(|d| e.rsplit_once('@').is_some_and(|(_, dom)| dom.eq_ignore_ascii_case(d))))
        });
        let claim = self.groups_claim.as_deref().unwrap_or("groups");
        let by_group =
            claims[claim].as_array().is_some_and(|g| g.iter().filter_map(Value::as_str).any(|g| self.admin_groups.iter().any(|a| a == g)));
        (by_email || by_group).then(|| email.or_else(|| claims["sub"].as_str().map(str::to_owned)).unwrap_or_default())
    }
}

fn b64(s: &str) -> Result<Vec<u8>> {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(s.trim_end_matches('=')).context("invalid base64url")
}

/// JWT'nin imzasız gövdesi (yalnızca hangi bağlamaya bakılacağını seçmek için).
pub fn peek(token: &str) -> Option<Value> {
    let mut p = token.split('.');
    let (_, body, _) = (p.next()?, p.next()?, p.next()?);
    serde_json::from_slice(&b64(body).ok()?).ok()
}

pub fn looks_like_jwt(token: &str) -> bool {
    token.split('.').count() == 3 && token.starts_with("ey")
}

type Fetch = dyn Fn(&str) -> Result<Value> + Send + Sync;

pub struct Verifier {
    fetch: Box<Fetch>,
    jwks: Mutex<HashMap<String, (Instant, Vec<Value>)>>,
    now: Box<dyn Fn() -> i64 + Send + Sync>,
}

impl Default for Verifier {
    fn default() -> Self {
        Self::new(Box::new(http_get))
    }
}

fn http_get(url: &str) -> Result<Value> {
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(10))).build().into();
    Ok(agent.get(url).call()?.body_mut().read_json()?)
}

impl Verifier {
    pub fn new(fetch: Box<Fetch>) -> Self {
        Self {
            fetch,
            jwks: Mutex::new(HashMap::new()),
            now: Box::new(|| std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)),
        }
    }

    #[cfg(test)]
    pub fn with_clock(mut self, now: i64) -> Self {
        self.now = Box::new(move || now);
        self
    }

    pub fn discovery(&self, issuer: &str) -> Result<Value> {
        (self.fetch)(&format!("{}/.well-known/openid-configuration", issuer.trim_end_matches('/')))
    }

    fn keys(&self, issuer: &str, refresh: bool) -> Result<Vec<Value>> {
        if !refresh
            && let Some((at, k)) = self.jwks.lock().unwrap_or_else(|p| p.into_inner()).get(issuer)
            && at.elapsed() < Duration::from_secs(3600)
        {
            return Ok(k.clone());
        }
        let d = self.discovery(issuer)?;
        if d["issuer"].as_str().map(|i| i.trim_end_matches('/')) != Some(issuer.trim_end_matches('/')) {
            bail!("discovery document issuer does not match");
        }
        let uri = d["jwks_uri"].as_str().ok_or_else(|| anyhow!("discovery document has no jwks_uri"))?;
        let keys = (self.fetch)(uri)?["keys"].as_array().cloned().unwrap_or_default();
        self.jwks.lock().unwrap_or_else(|p| p.into_inner()).insert(issuer.to_owned(), (Instant::now(), keys.clone()));
        Ok(keys)
    }

    /// Token'ı `cfg` bağlamasına göre doğrular; geçerliyse claim'ler.
    pub fn verify(&self, token: &str, cfg: &SsoConfig) -> Result<Value> {
        let parts: Vec<&str> = token.split('.').collect();
        let [h, b, s] = parts.as_slice() else { bail!("not a JWT") };
        let header: Value = serde_json::from_slice(&b64(h)?)?;
        let claims: Value = serde_json::from_slice(&b64(b)?)?;
        let sig = b64(s)?;
        let alg = header["alg"].as_str().unwrap_or("");
        if !matches!(alg, "RS256" | "ES256") {
            bail!("unsupported alg {alg}");
        }
        if claims["iss"].as_str().map(|i| i.trim_end_matches('/')) != Some(cfg.issuer.trim_end_matches('/')) {
            bail!("issuer mismatch");
        }
        let aud_ok = match &claims["aud"] {
            Value::String(a) => a == &cfg.client_id,
            Value::Array(a) => a.iter().any(|x| x == &cfg.client_id),
            _ => false,
        };
        if !aud_ok {
            bail!("audience mismatch");
        }
        let now = (self.now)();
        if claims["exp"].as_i64().is_none_or(|e| e + 60 < now) {
            bail!("token expired");
        }
        if claims["nbf"].as_i64().is_some_and(|n| n - 60 > now) {
            bail!("token not yet valid");
        }
        let kid = header["kid"].as_str();
        let pick = |keys: &[Value]| {
            keys.iter().find(|k| kid.is_none_or(|kid| k["kid"] == kid) && k["kty"] == if alg == "RS256" { "RSA" } else { "EC" }).cloned()
        };
        let key = match pick(&self.keys(&cfg.issuer, false)?) {
            Some(k) => k,
            None => pick(&self.keys(&cfg.issuer, true)?).ok_or_else(|| anyhow!("no matching signing key"))?,
        };
        let msg = format!("{h}.{b}");
        let ok = match alg {
            "RS256" => {
                let pk = ring::signature::RsaPublicKeyComponents {
                    n: b64(key["n"].as_str().unwrap_or(""))?,
                    e: b64(key["e"].as_str().unwrap_or(""))?,
                };
                pk.verify(&ring::signature::RSA_PKCS1_2048_8192_SHA256, msg.as_bytes(), &sig).is_ok()
            }
            _ => {
                if key["crv"] != "P-256" {
                    bail!("unsupported curve");
                }
                let mut point = vec![4u8];
                point.extend(b64(key["x"].as_str().unwrap_or(""))?);
                point.extend(b64(key["y"].as_str().unwrap_or(""))?);
                ring::signature::UnparsedPublicKey::new(&ring::signature::ECDSA_P256_SHA256_FIXED, point)
                    .verify(msg.as_bytes(), &sig)
                    .is_ok()
            }
        };
        if !ok {
            bail!("bad signature");
        }
        Ok(claims)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
pub mod tests {
    use super::*;
    use ring::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair};
    use serde_json::json;

    pub const ISSUER: &str = "https://idp.example";

    /// Test IdP'si: ES256 anahtarı, discovery ve JWKS.
    pub struct Idp {
        key: EcdsaKeyPair,
        rng: ring::rand::SystemRandom,
    }

    impl Idp {
        pub fn new() -> Self {
            let rng = ring::rand::SystemRandom::new();
            let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng).unwrap();
            Self { key: EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, pkcs8.as_ref(), &rng).unwrap(), rng }
        }

        pub fn fetcher(&self) -> Box<Fetch> {
            let pt = self.key.public_key().as_ref().to_vec();
            let e = |b: &[u8]| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b);
            let jwk = json!({"kty": "EC", "crv": "P-256", "kid": "k1", "x": e(&pt[1..33]), "y": e(&pt[33..])});
            Box::new(move |url: &str| match url {
                u if u.ends_with("/.well-known/openid-configuration") => Ok(json!({
                    "issuer": ISSUER, "jwks_uri": format!("{ISSUER}/jwks"),
                    "authorization_endpoint": format!("{ISSUER}/authorize"), "token_endpoint": format!("{ISSUER}/token"),
                })),
                u if u.ends_with("/jwks") => Ok(json!({"keys": [jwk.clone()]})),
                u => bail!("unexpected {u}"),
            })
        }

        pub fn token(&self, claims: Value) -> String {
            let e = |v: &Value| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(v.to_string());
            let msg = format!("{}.{}", e(&json!({"alg": "ES256", "kid": "k1", "typ": "JWT"})), e(&claims));
            let sig = self.key.sign(&self.rng, msg.as_bytes()).unwrap();
            format!("{msg}.{}", base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(sig.as_ref()))
        }
    }

    pub fn cfg() -> SsoConfig {
        SsoConfig {
            issuer: ISSUER.into(),
            client_id: "qacp".into(),
            admin_domains: vec!["acme.com".into()],
            admin_groups: vec!["qa-admins".into()],
            ..Default::default()
        }
    }

    #[test]
    fn id_tokens_are_verified_and_admitted() {
        let idp = Idp::new();
        let v = Verifier::new(idp.fetcher()).with_clock(1_000_000);
        let base = json!({"iss": ISSUER, "aud": "qacp", "exp": 1_000_600, "sub": "u1", "email": "Ada@Acme.com", "email_verified": true});
        let claims = v.verify(&idp.token(base.clone()), &cfg()).unwrap();
        assert_eq!(cfg().admit(&claims).as_deref(), Some("ada@acme.com"));

        let mut other = base.clone();
        other["email"] = json!("eve@evil.com");
        assert_eq!(cfg().admit(&v.verify(&idp.token(other.clone()), &cfg()).unwrap()), None, "foreign domain");
        other["groups"] = json!(["qa-admins"]);
        assert_eq!(cfg().admit(&other).as_deref(), Some("eve@evil.com"), "group membership admits");
        let mut unverified = base.clone();
        unverified["email_verified"] = json!(false);
        assert_eq!(cfg().admit(&unverified), None);

        for (field, value, why) in [
            ("aud", json!("other-app"), "audience mismatch"),
            ("iss", json!("https://evil.example"), "issuer mismatch"),
            ("exp", json!(999_000), "token expired"),
        ] {
            let mut c = base.clone();
            c[field] = value;
            assert_eq!(v.verify(&idp.token(c), &cfg()).unwrap_err().to_string(), why);
        }
        // İmzası başka bir anahtarla atılmış token.
        let forged = Idp::new().token(base.clone());
        assert_eq!(v.verify(&forged, &cfg()).unwrap_err().to_string(), "bad signature");
        // `alg: none` reddedilir.
        let e = |v: &Value| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(v.to_string());
        let none = format!("{}.{}.", e(&json!({"alg": "none"})), e(&base));
        assert!(v.verify(&none, &cfg()).is_err());
        assert!(cfg().validate().is_ok());
        assert!(SsoConfig { issuer: "http://idp".into(), ..cfg() }.validate().is_err());
    }
}
