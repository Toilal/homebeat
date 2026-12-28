use instant_acme::{
    Account, AccountCredentials, AuthorizationStatus, CertificateIdentifier, ChallengeType,
    Identifier, NewAccount, NewOrder, Order, OrderStatus, RetryPolicy,
};
use serde::Deserialize;
use serde_json::Value;

use super::{
    Client, Error, MINUTE,
    certificate::Certificate,
    dns::{Dns, causes},
    settling::Settling,
};

const POLLING: RetryPolicy = RetryPolicy::new().timeout(MINUTE.saturating_mul(5));

impl From<instant_acme::Error> for Error {
    fn from(error: instant_acme::Error) -> Self {
        Self::new(format!("Let's Encrypt: {}", causes(&error)))
    }
}

/// The account kept, or a new one when it cannot be read, with what to keep of it.
pub async fn account(
    client: &Client,
    directory: &str,
    kept: Option<&Value>,
) -> Result<(Account, Value), Error> {
    if let Some(kept) = kept {
        match restore(client, kept).await {
            Ok(Some(account)) => return Ok((account, kept.clone())),
            Ok(None) => eprintln!("https: the account kept cannot be read, making another"),
            Err(error) => return Err(error.into()),
        }
    }
    let new = NewAccount {
        contact: &[],
        terms_of_service_agreed: true,
        only_return_existing: false,
    };
    let (account, credentials) = Account::builder_with_http(Box::new(client.clone()))
        .create(&new, directory.to_owned(), None)
        .await?;
    let credentials = serde_json::to_value(credentials).map_err(Error::new)?;
    Ok((account, credentials))
}

/// None when it cannot be read.
async fn restore(client: &Client, kept: &Value) -> Result<Option<Account>, instant_acme::Error> {
    let Ok(credentials) = AccountCredentials::deserialize(kept) else {
        return Ok(None);
    };
    let builder = Account::builder_with_http(Box::new(client.clone()));
    match builder.from_credentials(credentials).await {
        Ok(account) => Ok(Some(account)),
        Err(
            instant_acme::Error::KeyRejected
            | instant_acme::Error::Crypto
            | instant_acme::Error::Str(_),
        ) => Ok(None),
        Err(error) => Err(error),
    }
}

/// Whether Let's Encrypt refuses the account itself: removed, or deactivated.
pub fn refuses_account(error: &instant_acme::Error) -> bool {
    let instant_acme::Error::Api(problem) = error else {
        return false;
    };
    let kind = problem.r#type.as_deref().unwrap_or_default();
    matches!(
        kind.strip_prefix("urn:ietf:params:acme:error:"),
        Some("accountDoesNotExist" | "unauthorized")
    )
}

/// When Let's Encrypt would rather have the certificate renewed, if it says so.
pub async fn suggested_renewal(
    client: &Client,
    account: &Value,
    certificate: &Certificate,
) -> Option<i64> {
    let der = certificate.der()?;
    let id = CertificateIdentifier::try_from(&der).ok()?;
    let account = restore(client, account).await.ok()??;
    let (renewal, _) = account.renewal_info(&id).await.ok()?;
    Some(renewal.suggested_window.start.unix_timestamp())
}

pub async fn order(
    account: &Account,
    name: &str,
    replaced: Option<&Certificate>,
) -> Result<Order, instant_acme::Error> {
    let identifiers = [Identifier::Dns(name.to_owned())];
    let mut new = NewOrder::new(&identifiers);
    let replaced = replaced.and_then(Certificate::der);
    if let Some(id) = replaced
        .as_ref()
        .and_then(|der| CertificateIdentifier::try_from(der).ok())
    {
        new = new.replaces(id);
    }
    account.new_order(&new).await
}

/// Proves the name by its DNS, then gets the certificate ordered for it.
pub async fn certificate(
    mut order: Order,
    dns: &Dns,
    name: &str,
    settling: &Settling,
) -> Result<Certificate, Error> {
    let mut published = None;
    let proved = prove(&mut order, dns, name, settling, &mut published).await;
    if let Some(challenge) = published
        && let Err(error) = dns.remove_challenge(&challenge).await
    {
        // The next one replaces it.
        eprintln!("https: the challenge stays published: {}", error.message);
    }
    proved?;
    let key = order.finalize().await?;
    let chain = order.poll_certificate(&POLLING).await?;
    Certificate::new(name, chain, key).map_err(Error::new)
}

async fn prove(
    order: &mut Order,
    dns: &Dns,
    name: &str,
    settling: &Settling,
    published: &mut Option<String>,
) -> Result<(), Error> {
    let mut authorizations = order.authorizations();
    while let Some(authorization) = authorizations.next().await {
        let mut authorization = authorization?;
        if authorization.status == AuthorizationStatus::Valid {
            continue;
        }
        let mut challenge = authorization
            .challenge(ChallengeType::Dns01)
            .ok_or_else(|| Error::new("Let's Encrypt offers no check by DNS"))?;
        let value = challenge.key_authorization().dns_value();
        dns.publish_challenge(&value).await?;
        let value = published.insert(value);
        let record = format!("_acme-challenge.{name}");
        settling.wait(&record, value).await;
        challenge.set_ready().await?;
    }
    if order.poll_ready(&POLLING).await? == OrderStatus::Ready {
        return Ok(());
    }
    Err(refusal(order).await)
}

/// Why the name is not proved.
async fn refusal(order: &mut Order) -> Error {
    let mut authorizations = order.authorizations();
    while let Some(Ok(mut authorization)) = authorizations.next().await {
        let Ok(state) = authorization.refresh().await else {
            continue;
        };
        let mut problems = state.challenges.iter().filter_map(|c| c.error.as_ref());
        if let Some(detail) = problems.find_map(|problem| problem.detail.as_deref()) {
            return Error::new(format!("Let's Encrypt cannot check the name: {detail}"));
        }
    }
    Error::new("Let's Encrypt cannot check the name")
}
