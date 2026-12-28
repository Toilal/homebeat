use std::{fmt::Write, net::Ipv4Addr, time::Duration};

use axum::{
    body::Bytes,
    http::{
        HeaderMap, HeaderValue, Method, Request, StatusCode,
        header::{AUTHORIZATION, CONTENT_TYPE, RETRY_AFTER},
    },
};
use http_body_util::BodyExt;
use instant_acme::BodyWrapper;
use serde::Deserialize;
use serde_json::json;
use tokio::{sync::Mutex, time::timeout};

use super::{Client, Error, Services, is_public};
use crate::settings::{self, DnsService, Token};

const ANSWERING: Duration = Duration::from_secs(30);
/// When a page waits for the answer
const LOOKING: Duration = Duration::from_secs(10);
pub const DESEC: &str = "https://desec.io";
/// Seconds, above the least deSEC takes.
const TTL: u32 = 3600;

/// The service that holds the name.
pub struct Dns {
    service: DnsService,
    token: Token,
    base: String,
    /// Gives the address it is asked from
    seen: String,
    client: Client,
    /// The challenge that may be there, whoever asked for it still waiting or not. Held while it
    /// is written or removed.
    published: Mutex<Option<String>>,
}

impl Dns {
    pub fn new(config: &settings::Https, services: &Services, client: Client) -> Self {
        let base = match config.service {
            DnsService::Desec { .. } => &services.desec,
            DnsService::Duckdns { .. } => &services.duckdns,
        };
        Self {
            service: config.service.clone(),
            token: config.token.clone(),
            base: base.clone(),
            seen: services.seen.clone(),
            client,
            published: Mutex::default(),
        }
    }

    pub async fn publish_address(&self, address: Ipv4Addr) -> Result<(), Error> {
        match &self.service {
            DnsService::Desec { zone, subname } => {
                let records = [address.to_string()];
                self.write_desec(zone, subname, "A", &records).await
            }
            DnsService::Duckdns { domain } => self
                .update_duckdns(domain, &format!("ip={address}"))
                .await
                .map(drop),
        }
    }

    /// The one the internet sees, which is the one of the box. DuckDNS takes it at once.
    pub async fn public_address(&self) -> Result<Ipv4Addr, Error> {
        let answer = match &self.service {
            DnsService::Desec { .. } => {
                let request = Request::get(&self.seen).body(BodyWrapper::default());
                let (status, headers, body) = self.call("deSEC", request).await?;
                if !status.is_success() {
                    return Err(Error {
                        retry_after: retry_after(&headers),
                        ..Error::new(format!("deSEC answers {status}"))
                    });
                }
                body
            }
            DnsService::Duckdns { domain } => {
                self.update_duckdns(domain, "ip=&verbose=true").await?
            }
        };
        let answer = String::from_utf8_lossy(&answer);
        let found = answer.lines().find_map(|line| line.trim().parse().ok());
        let found = found.ok_or_else(|| Error::new("the public address cannot be found"))?;
        if is_public(found) {
            Ok(found)
        } else {
            Err(Error::new(format!("{found} is not a public address")))
        }
    }

    pub async fn publish_challenge(&self, value: &str) -> Result<(), Error> {
        let mut published = self.published.lock().await;
        *published = Some(value.to_owned());
        let written = self.write_challenge(value).await;
        if written.as_ref().is_err_and(|error| !error.is_in_doubt) {
            *published = None;
        }
        written
    }

    /// If there is one. It is tried once: the next challenge replaces one that stays.
    pub async fn remove_challenge(&self) {
        let mut published = self.published.lock().await;
        let Some(value) = &*published else { return };
        if let Err(error) = self.clear_challenge(value).await {
            eprintln!("https: the challenge may stay published: {}", error.message);
        }
        *published = None;
    }

    /// Waits for what is being written: a removal sent meanwhile could come first.
    pub async fn written(&self) {
        drop(self.published.lock().await);
    }

    async fn write_challenge(&self, value: &str) -> Result<(), Error> {
        match &self.service {
            DnsService::Desec { zone, subname } => {
                let records = [format!("\"{value}\"")];
                self.write_desec(zone, &challenge(subname), "TXT", &records)
                    .await
            }
            DnsService::Duckdns { domain } => self
                .update_duckdns(domain, &format!("txt={value}"))
                .await
                .map(drop),
        }
    }

    async fn clear_challenge(&self, value: &str) -> Result<(), Error> {
        match &self.service {
            DnsService::Desec { zone, subname } => {
                self.write_desec(zone, &challenge(subname), "TXT", &[])
                    .await
            }
            // Without `txt`, `clear` would remove the address.
            DnsService::Duckdns { domain } => self
                .update_duckdns(domain, &format!("txt={value}&clear=true"))
                .await
                .map(drop),
        }
    }

    /// Creates, replaces, or without records removes: only the requests for many do all three.
    async fn write_desec(
        &self,
        zone: &str,
        subname: &str,
        kind: &str,
        records: &[String],
    ) -> Result<(), Error> {
        let body = json!([{ "subname": subname, "type": kind, "ttl": TTL, "records": records }]);
        let request = Request::builder()
            .method(Method::PATCH)
            .uri(format!("{}/api/v1/domains/{zone}/rrsets/", self.base))
            .header(AUTHORIZATION, desec_header(&self.token)?)
            .header(CONTENT_TYPE, "application/json")
            .body(BodyWrapper::from(body.to_string().into_bytes()));
        let (status, headers, body) = self.call("deSEC", request).await?;
        let refusal = match status {
            status if status.is_success() => return Ok(()),
            StatusCode::UNAUTHORIZED => "deSEC refuses the token".to_owned(),
            StatusCode::FORBIDDEN => {
                format!("the token may not write the {kind} record of `{subname}` at deSEC")
            }
            StatusCode::NOT_FOUND => format!("deSEC has no domain {zone} in this account"),
            StatusCode::TOO_MANY_REQUESTS => "deSEC asks to wait".to_owned(),
            _ => {
                let answer = self.redact(&String::from_utf8_lossy(&body));
                let answer: String = answer.chars().take(200).collect();
                format!("deSEC answers {status}: {answer}")
            }
        };
        Err(Error {
            retry_after: retry_after(&headers),
            is_in_doubt: status.is_server_error(),
            ..Error::new(refusal)
        })
    }

    async fn update_duckdns(&self, domain: &str, change: &str) -> Result<Bytes, Error> {
        let token = self.token.secret();
        let request = Request::get(format!(
            "{}/update?domains={domain}&token={token}&{change}",
            self.base
        ))
        .body(BodyWrapper::default());
        let (status, headers, body) = self.call("DuckDNS", request).await?;
        if status.is_success() && body.starts_with(b"OK") {
            return Ok(body);
        }
        let is_refusal = status.is_success();
        let refusal = if is_refusal {
            format!("DuckDNS refuses the token, or the name {domain}")
        } else {
            format!("DuckDNS answers {status}")
        };
        Err(Error {
            retry_after: retry_after(&headers),
            is_refusal,
            is_in_doubt: status.is_server_error(),
            ..Error::new(refusal)
        })
    }

    async fn call(
        &self,
        service: &str,
        request: axum::http::Result<Request<BodyWrapper<Bytes>>>,
    ) -> Result<(StatusCode, HeaderMap, Bytes), Error> {
        let answer = call(&self.client, service, request);
        let answer = timeout(ANSWERING, answer)
            .await
            .unwrap_or_else(|_| Err(Error::new(format!("{service} does not answer"))));
        answer.map_err(|error| Error {
            message: self.redact(&error.message),
            is_in_doubt: true,
            ..error
        })
    }

    fn redact(&self, message: &str) -> String {
        message.replace(self.token.secret(), "…")
    }
}

async fn call(
    client: &Client,
    service: &str,
    request: axum::http::Result<Request<BodyWrapper<Bytes>>>,
) -> Result<(StatusCode, HeaderMap, Bytes), Error> {
    let failed = |error: &dyn std::error::Error| {
        Error::new(format!("{service} cannot be reached: {}", causes(error)))
    };
    let request = request.map_err(|error| failed(&error))?;
    let response = client.request(request).await;
    let (head, body) = response.map_err(|error| failed(&error))?.into_parts();
    let body = body.collect().await.map_err(|error| failed(&error))?;
    Ok((head.status, head.headers, body.to_bytes()))
}

fn desec_header(token: &Token) -> Result<HeaderValue, Error> {
    let mut header = HeaderValue::try_from(format!("Token {}", token.secret()))
        .map_err(|_| Error::new("the token has characters it cannot have"))?;
    header.set_sensitive(true);
    Ok(header)
}

#[derive(Debug, PartialEq)]
pub enum NoDomains {
    /// deSEC does not take the token
    Unknown,
    Unavailable(String),
}

/// Those of the account the token is of.
pub async fn domains(desec: &str, token: &Token) -> Result<Vec<String>, NoDomains> {
    #[derive(Deserialize)]
    struct Domain {
        name: String,
    }
    let unavailable = |error: Error| NoDomains::Unavailable(error.message);
    let client = super::client().map_err(|error| NoDomains::Unavailable(error.to_string()))?;
    let request = Request::get(format!("{desec}/api/v1/domains/"))
        .header(AUTHORIZATION, desec_header(token).map_err(unavailable)?)
        .body(BodyWrapper::default());
    let answer = timeout(LOOKING, call(&client, "deSEC", request)).await;
    let answer = answer.unwrap_or_else(|_| Err(Error::new("deSEC does not answer")));
    let (status, _, body) = answer.map_err(unavailable)?;
    if matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
        return Err(NoDomains::Unknown);
    }
    let domains = serde_json::from_slice::<Vec<Domain>>(&body);
    match domains {
        Ok(domains) if status.is_success() => {
            Ok(domains.into_iter().map(|domain| domain.name).collect())
        }
        _ => Err(NoDomains::Unavailable(format!("deSEC answers {status}"))),
    }
}

fn challenge(subname: &str) -> String {
    if subname.is_empty() {
        "_acme-challenge".to_owned()
    } else {
        format!("_acme-challenge.{subname}")
    }
}

fn retry_after(headers: &HeaderMap) -> Option<Duration> {
    let seconds = headers.get(RETRY_AFTER)?.to_str().ok()?.parse().ok()?;
    Some(Duration::from_secs(seconds))
}

/// An error with what caused it, which the outer one alone does not say.
pub fn causes(error: &dyn std::error::Error) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(error) = source {
        let _ = write!(text, ": {error}");
        source = error.source();
    }
    text
}
