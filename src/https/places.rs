//! How many connections those who are not let in can hold.

use std::{
    collections::VecDeque,
    future::Future,
    io::{self, ErrorKind},
    pin::Pin,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    task::{Context, Poll},
};

use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    sync::oneshot,
};

/// When there are too many, the oldest is closed for the new one: whoever holds them all
/// keeps nobody out.
pub struct Places {
    most: usize,
    held: Mutex<Held>,
}

#[derive(Default)]
struct Held {
    last: u64,
    /// The oldest first, with what closes each
    places: VecDeque<(u64, oneshot::Sender<()>)>,
}

impl Held {
    fn add(&mut self, most: usize, number: u64, close: oneshot::Sender<()>) {
        self.places.retain(|(_, close)| !close.is_closed());
        while self.places.len() >= most {
            if let Some((_, close)) = self.places.pop_front() {
                let _ = close.send(());
            }
        }
        self.places.push_back((number, close));
    }
}

/// The one of a connection, among the extensions of its requests.
#[derive(Clone)]
pub struct Place {
    places: Arc<Places>,
    number: u64,
}

impl Places {
    pub fn new(most: usize) -> Arc<Self> {
        Arc::new(Self {
            most,
            held: Mutex::default(),
        })
    }

    pub fn take(self: &Arc<Self>) -> (Place, Closing) {
        let (close, closing) = oneshot::channel();
        let mut held = self.lock();
        held.last += 1;
        let number = held.last;
        held.add(self.most, number, close);
        let place = Place {
            places: self.clone(),
            number,
        };
        (place, Closing(Some(closing)))
    }

    fn lock(&self) -> MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Place {
    /// Whoever is there is let in: the connection holds no place any more, and stays.
    pub fn leave(&self) {
        self.remove();
    }

    /// Out of the way until what is given back is dropped: the connection is not closed for
    /// another one meanwhile, and is then the last to have come.
    pub fn step_aside(&self) -> Aside {
        Aside {
            place: self.clone(),
            close: self.remove(),
        }
    }

    fn remove(&self) -> Option<oneshot::Sender<()>> {
        let mut held = self.places.lock();
        let index = held.places.iter().position(|(n, _)| *n == self.number)?;
        held.places.remove(index).map(|(_, close)| close)
    }
}

pub struct Aside {
    place: Place,
    close: Option<oneshot::Sender<()>>,
}

impl Aside {
    /// As `Place::leave`.
    pub fn leave(mut self) {
        self.close = None;
    }
}

impl Drop for Aside {
    fn drop(&mut self) {
        if let Some(close) = self.close.take() {
            let places = &self.place.places;
            places.lock().add(places.most, self.place.number, close);
        }
    }
}

/// Ends when the connection has to be closed, never once its place is left.
pub struct Closing(Option<oneshot::Receiver<()>>);

impl Future for Closing {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        let Some(closing) = &mut self.0 else {
            return Poll::Pending;
        };
        match Pin::new(closing).poll(cx) {
            Poll::Ready(Ok(())) => {
                self.0 = None;
                Poll::Ready(())
            }
            Poll::Ready(Err(_)) => {
                self.0 = None;
                Poll::Pending
            }
            Poll::Pending => Poll::Pending,
        }
    }
}

pub struct Closable<T> {
    stream: T,
    closing: Closing,
    is_closed: bool,
}

impl<T> Closable<T> {
    pub fn new(stream: T, closing: Closing) -> Self {
        Self {
            stream,
            closing,
            is_closed: false,
        }
    }

    fn check(&mut self, cx: &mut Context<'_>) -> io::Result<()> {
        if self.is_closed || Pin::new(&mut self.closing).poll(cx).is_ready() {
            self.is_closed = true;
            return Err(ErrorKind::ConnectionAborted.into());
        }
        Ok(())
    }
}

impl<T: AsyncRead + Unpin> AsyncRead for Closable<T> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        self.check(cx)?;
        Pin::new(&mut self.stream).poll_read(cx, buf)
    }
}

impl<T: AsyncWrite + Unpin> AsyncWrite for Closable<T> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        self.check(cx)?;
        Pin::new(&mut self.stream).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.check(cx)?;
        Pin::new(&mut self.stream).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.check(cx)?;
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}

#[cfg(test)]
mod tests {
    use futures_util::FutureExt;

    use super::*;

    #[test]
    fn the_oldest_who_is_not_let_in_makes_room() {
        let places = Places::new(2);
        let is_closed = |closing: &mut Closing| closing.now_or_never().is_some();
        let (let_in, mut stays) = places.take();
        let_in.leave();
        let (_, mut first) = places.take();
        let (_, mut second) = places.take();
        assert!(!is_closed(&mut first));

        let (_, mut third) = places.take();
        assert!(is_closed(&mut first));
        assert!(!is_closed(&mut second) && !is_closed(&mut third));

        drop(third);
        let (fourth, mut last) = places.take();
        assert!(!is_closed(&mut second), "one had gone by itself");
        fourth.leave();
        let _others = [places.take(), places.take(), places.take()];
        assert!(is_closed(&mut second));
        assert!(!is_closed(&mut last) && !is_closed(&mut stays));
    }

    #[test]
    fn who_steps_aside_is_not_closed_meanwhile() {
        let places = Places::new(2);
        let is_closed = |closing: &mut Closing| closing.now_or_never().is_some();
        let fill = || [places.take(), places.take()];
        let ((first, mut comes_back), (second, mut let_in)) = (places.take(), places.take());
        let (first, second) = (first.step_aside(), second.step_aside());
        let mut others = fill();
        assert!(!is_closed(&mut comes_back) && !is_closed(&mut let_in));

        second.leave();
        drop(first);
        assert!(is_closed(&mut others[0].1), "it takes a place again");
        assert!(!is_closed(&mut others[1].1) && !is_closed(&mut comes_back));
        let _others = fill();
        assert!(is_closed(&mut comes_back) && !is_closed(&mut let_in));
    }
}
