//! The server's API (`docs/cloud-api.md`). Every call blocks, so none of
//! this runs on the UI thread.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::json;
use ureq::http::{Response, StatusCode};
use ureq::tls::{RootCerts, TlsConfig};
use ureq::{Agent, Body, RequestBuilder};

/// Longer than any document or picture the server takes.
const MAX_BYTES: u64 = 64 << 20;

#[derive(Clone, Debug, PartialEq)]
pub enum Fail {
    /// No answer, or a server in trouble: trying again later can help.
    Offline,
    /// The session ended.
    SignIn,
    /// The server answered no, and will again. Holds the HTTP status.
    Refused(u16),
}

/// What a person may do with a file.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    View,
    Edit,
    Owner,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct User {
    pub id: String,
    pub email: String,
    pub name: String,
}

/// A file as the server lists it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Meta {
    pub id: String,
    pub name: String,
    pub updated_at: String,
    pub current_version: u64,
    pub role: Role,
    pub owner_name: Option<String>,
}

/// A document's content as the server had it at some version.
#[derive(Clone, Debug, PartialEq)]
pub struct Saved {
    pub version: u64,
    pub json: String,
}

#[derive(Debug, PartialEq)]
pub enum Put {
    Saved(u64),
    /// Someone else saved since the version this one builds on.
    Stale,
}

#[derive(Deserialize)]
struct SignedIn {
    token: String,
    user: User,
}

#[derive(Deserialize)]
struct Created {
    id: String,
}

#[derive(Clone)]
pub struct Client {
    agent: Agent,
    server: String,
    token: String,
}

impl Client {
    pub fn new(server: &str, token: &str) -> Client {
        let tls = TlsConfig::builder().root_certs(RootCerts::PlatformVerifier).build();
        let agent = Agent::config_builder()
            .tls_config(tls)
            .user_agent(concat!("Ligma/", env!("CARGO_PKG_VERSION")))
            .http_status_as_error(false)
            // The API never redirects, and the token must not follow one.
            .max_redirects(0)
            .timeout_resolve(Some(Duration::from_secs(10)))
            .timeout_connect(Some(Duration::from_secs(10)))
            .timeout_recv_response(Some(Duration::from_secs(30)))
            // A slow connection may take its time, but not stand still.
            .timeout_per_read(Some(Duration::from_secs(20)))
            .timeout_per_write(Some(Duration::from_secs(20)))
            .build()
            .new_agent();
        Client { agent, server: server.to_string(), token: token.to_string() }
    }

    pub fn with_token(&self, token: &str) -> Client {
        Client { token: token.to_string(), ..self.clone() }
    }

    #[cfg(test)]
    pub fn token(&self) -> &str {
        &self.token
    }

    fn url(&self, path: &str) -> String {
        format!("{}/api/{path}", self.server)
    }

    fn signed<B>(&self, request: RequestBuilder<B>) -> RequestBuilder<B> {
        if self.token.is_empty() { request } else { request.header("Authorization", format!("Bearer {}", self.token)) }
    }

    fn get(&self, path: &str) -> Result<Response<Body>, Fail> {
        check(self.signed(self.agent.get(self.url(path))).call())
    }

    fn post(&self, path: &str, kind: &str, body: &[u8]) -> Result<Response<Body>, Fail> {
        check(self.signed(self.agent.post(self.url(path))).content_type(kind).send(body))
    }

    /// Trades the code from the browser for a session.
    pub fn sign_in(&self, code: &str, verifier: &str) -> Result<(String, User), Fail> {
        let body = json!({ "code": code, "code_verifier": verifier }).to_string();
        let s: SignedIn = parse(self.post("auth/token", JSON, body.as_bytes())?)?;
        Ok((s.token, s.user))
    }

    pub fn sign_out(&self) -> Result<(), Fail> {
        self.post("auth/logout", JSON, b"{}").map(drop)
    }

    pub fn list(&self) -> Result<Vec<Meta>, Fail> {
        parse(self.get("documents")?)
    }

    pub fn create(&self, name: &str) -> Result<String, Fail> {
        let body = json!({ "name": name }).to_string();
        parse::<Created>(self.post("documents", JSON, body.as_bytes())?).map(|c| c.id)
    }

    pub fn rename(&self, id: &str, name: &str) -> Result<(), Fail> {
        let body = json!({ "name": name }).to_string();
        let request = self.signed(self.agent.patch(self.url(&format!("documents/{id}"))));
        check(request.content_type(JSON).send(body)).map(drop)
    }

    pub fn meta(&self, id: &str) -> Result<Meta, Fail> {
        parse(self.get(&format!("documents/{id}/meta"))?)
    }

    pub fn load(&self, id: &str) -> Result<Saved, Fail> {
        let answer = self.get(&format!("documents/{id}"))?;
        let version = version_of(&answer)?;
        Ok(Saved { version, json: text(answer)? })
    }

    /// What was saved as one particular version.
    pub fn load_version(&self, id: &str, version: u64) -> Result<String, Fail> {
        text(self.get(&format!("documents/{id}/versions/v{version}"))?)
    }

    /// Saves on top of version `base`.
    pub fn save(&self, id: &str, json: &str, base: u64) -> Result<Put, Fail> {
        let request = self.signed(self.agent.put(self.url(&format!("documents/{id}"))));
        let answer = request.header("If-Match", format!("\"v{base}\"")).content_type(JSON).send(json);
        match check(answer) {
            Ok(answer) => Ok(Put::Saved(version_of(&answer)?)),
            Err(Fail::Refused(412)) => Ok(Put::Stale),
            Err(e) => Err(e),
        }
    }

    /// Puts a document in the version history without making it current.
    pub fn keep_copy(&self, id: &str, json: &str) -> Result<(), Fail> {
        self.post(&format!("documents/{id}/copies"), JSON, json.as_bytes()).map(drop)
    }

    pub fn picture(&self, key: &str) -> Result<Vec<u8>, Fail> {
        bytes(self.get(&format!("assets/{key}"))?)
    }

    pub fn add_picture(&self, bytes: &[u8]) -> Result<(), Fail> {
        let kind = image::guess_format(bytes).map_err(|_| Fail::Refused(415))?.to_mime_type();
        self.post("assets", kind, bytes).map(drop)
    }
}

const JSON: &str = "application/json";

fn check(answer: Result<Response<Body>, ureq::Error>) -> Result<Response<Body>, Fail> {
    let answer = answer.map_err(|_| Fail::Offline)?;
    match answer.status() {
        s if s.is_success() => Ok(answer),
        StatusCode::UNAUTHORIZED => Err(Fail::SignIn),
        StatusCode::REQUEST_TIMEOUT | StatusCode::TOO_MANY_REQUESTS => Err(Fail::Offline),
        // Whatever redirects an API call is not the server: a hotel's
        // network asking to log in, say.
        s if s.is_client_error() => Err(Fail::Refused(s.as_u16())),
        _ => Err(Fail::Offline),
    }
}

fn version_of(answer: &Response<Body>) -> Result<u64, Fail> {
    let tag = answer.headers().get("ETag").and_then(|v| v.to_str().ok());
    tag.and_then(|t| t.trim_start_matches("W/").trim_matches('"').strip_prefix('v')?.parse().ok()).ok_or(Fail::Offline)
}

fn bytes(mut answer: Response<Body>) -> Result<Vec<u8>, Fail> {
    answer.body_mut().with_config().limit(MAX_BYTES).read_to_vec().map_err(|_| Fail::Offline)
}

fn text(answer: Response<Body>) -> Result<String, Fail> {
    String::from_utf8(bytes(answer)?).map_err(|_| Fail::Offline)
}

fn parse<T: serde::de::DeserializeOwned>(answer: Response<Body>) -> Result<T, Fail> {
    serde_json::from_slice(&bytes(answer)?).map_err(|_| Fail::Offline)
}
