//! What the secure port answers to those who come in plain `http`.

use std::{
    io::{self, ErrorKind},
    pin::Pin,
    sync::Arc,
    time::Duration,
};

use axum::{
    Extension, Router,
    http::{Uri, header::CONNECTION},
    middleware::AddExtension,
    response,
};
use axum_server::{
    accept::Accept,
    tls_rustls::{RustlsAcceptor, RustlsConfig},
};
use hyper_util::{
    rt::{TokioExecutor, TokioIo},
    server::conn::auto::Builder,
    service::TowerToHyperService,
};
use tokio::{net::TcpStream, time::timeout};
use tower::Layer;

use super::places::{Closable, Place, Places};

/// The first byte of a TLS connection.
const HANDSHAKE: u8 = 0x16;

/// Lets TLS connections in, and leads the others to the `https` address.
#[derive(Clone)]
pub struct Redirect {
    tls: RustlsAcceptor,
    pages: Router,
    limit: Duration,
    places: Arc<Places>,
}

impl Redirect {
    /// `limit` is how long a connection has to say what it wants, `strangers` how many can be
    /// open before the password.
    pub fn new(tls: RustlsConfig, address: String, limit: Duration, strangers: usize) -> Self {
        let pages = Router::new().fallback(async move |uri: Uri| {
            let location = location(&address, &uri);
            let redirect = response::Redirect::temporary(&location);
            ([(CONNECTION, "close")], redirect)
        });
        Self {
            tls: RustlsAcceptor::new(tls),
            pages,
            limit,
            places: Places::new(strangers),
        }
    }
}

impl<S: Send + 'static> Accept<TcpStream, S> for Redirect {
    type Stream = Closable<<RustlsAcceptor as Accept<TcpStream, S>>::Stream>;
    type Service = AddExtension<<RustlsAcceptor as Accept<TcpStream, S>>::Service, Place>;
    type Future = Pin<Box<dyn Future<Output = io::Result<(Self::Stream, Self::Service)>> + Send>>;

    fn accept(&self, stream: TcpStream, service: S) -> Self::Future {
        let Self {
            tls,
            pages,
            limit,
            places,
        } = self.clone();
        let (place, mut closing) = places.take();
        let opening = async move {
            let mut first = [0];
            if stream.peek(&mut first).await? == 0 {
                return Err(ErrorKind::UnexpectedEof.into());
            }
            if first[0] == HANDSHAKE {
                let (stream, service) = tls.accept(stream, service).await?;
                return Ok((stream, Extension(place).layer(service)));
            }
            let server = Builder::new(TokioExecutor::new()).http1_only();
            let answer =
                server.serve_connection(TokioIo::new(stream), TowerToHyperService::new(pages));
            let _ = answer.await;
            Err(io::Error::other("plain http"))
        };
        Box::pin(async move {
            let (stream, service) = tokio::select! {
                () = &mut closing => return Err(ErrorKind::ConnectionAborted.into()),
                opened = timeout(limit, opening) => opened??,
            };
            Ok((Closable::new(stream, closing), service))
        })
    }
}

/// Never where the request says it goes: the certificate is for one name.
fn location(address: &str, uri: &Uri) -> String {
    let page = uri.path_and_query().map(|page| page.as_str());
    let page = page.filter(|page| page.starts_with('/')).unwrap_or("/");
    format!("{address}{page}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_is_kept_and_the_host_is_not() {
        for (asked, expected) in [
            ("/settings?a=1&b=%20", "/settings?a=1&b=%20"),
            ("//example.org/", "//example.org/"),
            ("http://example.org/settings", "/settings"),
            ("http://example.org", "/"),
            ("example.org:443", "/"),
            ("*", "/"),
        ] {
            let location = location("https://home.example.org", &asked.parse().unwrap());
            assert_eq!(
                location,
                format!("https://home.example.org{expected}"),
                "{asked}"
            );
        }
    }
}
