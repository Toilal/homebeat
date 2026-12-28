//! What the secure port answers to those who come in plain `http`.

use std::{
    io::{self, ErrorKind},
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
    time::Duration,
};

use axum::{
    Router,
    http::{Uri, header::CONNECTION},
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
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    net::TcpStream,
    sync::{OwnedSemaphorePermit, Semaphore},
    time::timeout,
};

/// The first byte of a TLS connection.
const HANDSHAKE: u8 = 0x16;

/// Lets TLS connections in, and leads the others to the `https` address.
#[derive(Clone)]
pub struct Redirect {
    tls: RustlsAcceptor,
    pages: Router,
    limit: Duration,
    /// How many connections can still be opened
    left: Arc<Semaphore>,
}

impl Redirect {
    /// `limit` is how long a connection has to say what it wants. Past `connections` at once,
    /// the next ones are closed: a stranger could otherwise take all the memory.
    pub fn new(tls: RustlsConfig, address: String, limit: Duration, connections: usize) -> Self {
        let pages = Router::new().fallback(async move |uri: Uri| {
            let location = location(&address, &uri);
            let redirect = response::Redirect::temporary(&location);
            ([(CONNECTION, "close")], redirect)
        });
        Self {
            tls: RustlsAcceptor::new(tls),
            pages,
            limit,
            left: Arc::new(Semaphore::new(connections)),
        }
    }
}

impl<S: Send + 'static> Accept<TcpStream, S> for Redirect {
    type Stream = Counted<<RustlsAcceptor as Accept<TcpStream, S>>::Stream>;
    type Service = <RustlsAcceptor as Accept<TcpStream, S>>::Service;
    type Future = Pin<Box<dyn Future<Output = io::Result<(Self::Stream, Self::Service)>> + Send>>;

    fn accept(&self, stream: TcpStream, service: S) -> Self::Future {
        let Self {
            tls,
            pages,
            limit,
            left,
        } = self.clone();
        let opening = async move {
            let permit = left.try_acquire_owned().map_err(io::Error::other)?;
            let mut first = [0];
            if stream.peek(&mut first).await? == 0 {
                return Err(ErrorKind::UnexpectedEof.into());
            }
            if first[0] == HANDSHAKE {
                let (stream, service) = tls.accept(stream, service).await?;
                let _permit = permit;
                return Ok((Counted { stream, _permit }, service));
            }
            let server = Builder::new(TokioExecutor::new()).http1_only();
            let answer =
                server.serve_connection(TokioIo::new(stream), TowerToHyperService::new(pages));
            let _ = answer.await;
            Err(io::Error::other("plain http"))
        };
        Box::pin(async move { timeout(limit, opening).await? })
    }
}

/// Among those open, until it is closed.
pub struct Counted<T> {
    stream: T,
    _permit: OwnedSemaphorePermit,
}

impl<T: AsyncRead + Unpin> AsyncRead for Counted<T> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_read(cx, buf)
    }
}

impl<T: AsyncWrite + Unpin> AsyncWrite for Counted<T> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.stream).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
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
