//! Waits for the name servers of the DNS service to have the challenge.

use std::{
    io::{self, ErrorKind},
    net::{Ipv4Addr, Ipv6Addr, SocketAddr},
    time::Duration,
};

use ring::rand::{SystemRandom, generate};
use tokio::{
    net::{UdpSocket, lookup_host},
    time::{sleep, timeout},
};

use super::MINUTE;
use crate::settings::DnsService;

const ANSWERING: Duration = Duration::from_secs(3);
/// Bytes of the header, before the question
const HEADER: usize = 12;
const TXT: [u8; 2] = [0, 16];
const INTERNET: [u8; 2] = [0, 1];

/// From the challenge being published to Let's Encrypt being told to look.
#[derive(Clone)]
pub struct Settling {
    /// With their ports
    pub name_servers: Vec<String>,
    /// Between two rounds of questions
    pub every: Duration,
    /// Once they all have it: each is many machines behind one address.
    pub margin: Duration,
    /// Whatever they answer
    pub longest: Duration,
}

impl Settling {
    pub fn of(service: &DnsService) -> Self {
        let (name_servers, longest) = match service {
            // The second is minutes behind the first.
            DnsService::Desec { .. } => (
                vec!["ns1.desec.io:53".to_owned(), "ns2.desec.org:53".to_owned()],
                5 * MINUTE,
            ),
            DnsService::Duckdns { .. } => (
                (1..=9).map(|n| format!("ns{n}.duckdns.org:53")).collect(),
                MINUTE,
            ),
        };
        Self {
            name_servers,
            every: Duration::from_secs(5),
            margin: Duration::from_secs(30),
            longest,
        }
    }

    pub async fn wait(&self, name: &str, value: &str) {
        let settled = async {
            while !self.is_everywhere(name, value).await {
                sleep(self.every).await;
            }
            sleep(self.margin).await;
        };
        let _ = timeout(self.longest, settled).await;
    }

    async fn is_everywhere(&self, name: &str, value: &str) -> bool {
        for server in &self.name_servers {
            let asked = timeout(ANSWERING, gives(server, name, value)).await;
            if !matches!(asked, Ok(Ok(true))) {
                return false;
            }
        }
        true
    }
}

/// Whether that name server itself has the value in a `TXT` record of the name.
async fn gives(server: &str, name: &str, value: &str) -> io::Result<bool> {
    let addresses: Vec<_> = lookup_host(server).await?.collect();
    let address = addresses.iter().find(|address| address.is_ipv4());
    let address = address.or(addresses.first()).ok_or(ErrorKind::NotFound)?;
    let any: SocketAddr = match address {
        SocketAddr::V4(_) => (Ipv4Addr::UNSPECIFIED, 0).into(),
        SocketAddr::V6(_) => (Ipv6Addr::UNSPECIFIED, 0).into(),
    };
    let socket = UdpSocket::bind(any).await?;
    socket.connect(address).await?;
    let id = generate(&SystemRandom::new()).map_err(io::Error::other)?;
    let query = query(id.expose(), name);
    socket.send(&query).await?;
    let mut buffer = [0; 1500];
    loop {
        let length = socket.recv(&mut buffer).await?;
        if let Some(values) = values(&query, &buffer[..length]) {
            return Ok(values.iter().any(|given| given == value.as_bytes()));
        }
    }
}

fn query(id: [u8; 2], name: &str) -> Vec<u8> {
    let mut query = id.to_vec();
    // One question, and nothing else.
    query.extend([0, 0, 0, 1, 0, 0, 0, 0, 0, 0]);
    for label in name.split('.') {
        query.extend(u8::try_from(label.len()));
        query.extend(label.as_bytes());
    }
    query.push(0);
    query.extend(TXT);
    query.extend(INTERNET);
    query
}

/// Those of the `TXT` records in the answer, or none when it is not a whole one to that query.
fn values(query: &[u8], answer: &[u8]) -> Option<Vec<Vec<u8>>> {
    let (header, mut rest) = answer.split_at_checked(HEADER)?;
    let is_answer = header[2] & 0x80 != 0;
    // A resolver put in the way by the network answers without it.
    let has_authority = header[2] & 0x04 != 0;
    let is_cut = header[2] & 0x02 != 0;
    let question = take(&mut rest, query.len() - HEADER)?;
    if header[..2] != query[..2]
        || !is_answer
        || !has_authority
        || is_cut
        || !question.eq_ignore_ascii_case(&query[HEADER..])
    {
        return None;
    }
    let mut values = Vec::new();
    for _ in 0..number(&header[6..8]) {
        skip_name(&mut rest)?;
        let kind = take(&mut rest, 2)?;
        // The class, and how long to keep it.
        take(&mut rest, 6)?;
        let length = number(take(&mut rest, 2)?);
        let mut data = take(&mut rest, length)?;
        if kind == TXT {
            let mut value = Vec::new();
            while let Some(length) = take(&mut data, 1) {
                value.extend(take(&mut data, length[0].into())?);
            }
            values.push(value);
        }
    }
    Some(values)
}

fn skip_name(rest: &mut &[u8]) -> Option<()> {
    loop {
        match take(rest, 1)?[0] {
            0 => return Some(()),
            length @ 1..64 => take(rest, length.into())?,
            // The end is written elsewhere.
            0xc0.. => return take(rest, 1).map(drop),
            _ => return None,
        };
    }
}

fn take<'a>(rest: &mut &'a [u8], length: usize) -> Option<&'a [u8]> {
    let (taken, after) = rest.split_at_checked(length)?;
    *rest = after;
    Some(taken)
}

fn number(bytes: &[u8]) -> usize {
    bytes
        .iter()
        .fold(0, |number, byte| number << 8 | usize::from(*byte))
}

#[cfg(test)]
pub mod tests {
    use std::{sync::Arc, time::Instant};

    use tokio::sync::Mutex;

    use super::*;

    const NAME: &str = "_acme-challenge.home.example.org";

    /// Gives these values to any query, in as many records, the name written as servers do.
    pub fn answer(query: &[u8], values: &[&str]) -> Vec<u8> {
        let mut answer = query.to_vec();
        answer[2] = 0x84;
        answer[7] = values.len().try_into().unwrap();
        for value in values {
            let length = u8::try_from(value.len()).unwrap();
            answer.extend([0xc0, 12, 0, 16, 0, 1, 0, 0, 14, 16, 0, length + 1, length]);
            answer.extend(value.as_bytes());
        }
        answer
    }

    /// A name server that sends what is made of each query, and where it is.
    pub async fn name_server(
        mut answers: impl FnMut(&[u8]) -> Vec<Vec<u8>> + Send + 'static,
    ) -> String {
        let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let address = socket.local_addr().unwrap().to_string();
        tokio::spawn(async move {
            let mut buffer = [0; 1500];
            loop {
                let (length, from) = socket.recv_from(&mut buffer).await.unwrap();
                for answer in answers(&buffer[..length]) {
                    socket.send_to(&answer, from).await.unwrap();
                }
            }
        });
        address
    }

    fn settling(name_servers: Vec<String>) -> Settling {
        Settling {
            name_servers,
            every: Duration::from_millis(10),
            margin: Duration::ZERO,
            longest: Duration::from_secs(60),
        }
    }

    async fn time(settling: &Settling) -> Duration {
        let start = Instant::now();
        settling.wait(NAME, "new").await;
        start.elapsed()
    }

    #[tokio::test]
    async fn it_waits_until_every_name_server_has_the_new_value() {
        let first = name_server(|query| vec![answer(query, &["new"])]).await;
        let asked = Arc::new(Mutex::new(0));
        let count = asked.clone();
        let second = name_server(move |query| {
            let mut asked = count.try_lock().unwrap();
            *asked += 1;
            vec![match *asked {
                1 => answer(query, &[]),
                2 => answer(query, &["old"]),
                _ => answer(query, &["old", "new"]),
            }]
        })
        .await;
        let margin = Duration::from_millis(200);
        let settling = Settling {
            margin,
            ..settling(vec![first, second])
        };
        let took = time(&settling).await;
        assert!(took >= margin && took < settling.longest / 2, "{took:?}");
        assert_eq!(*asked.lock().await, 3);
    }

    #[tokio::test]
    async fn the_longest_time_is_the_most_it_waits() {
        let longest = Duration::from_millis(200);
        let has_it = name_server(|query| vec![answer(query, &["new"])]).await;
        let silent = name_server(|_| Vec::new()).await;
        let closed = {
            let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
            socket.local_addr().unwrap().to_string()
        };
        let resolver = name_server(|query| {
            let mut answer = answer(query, &["new"]);
            answer[2] = 0x80;
            vec![answer]
        })
        .await;
        let unknown = "homebeat.invalid:53".to_owned();
        for (name_server, margin) in [
            (silent, Duration::ZERO),
            (closed, Duration::ZERO),
            (resolver, Duration::ZERO),
            (unknown, Duration::ZERO),
            (has_it, Duration::from_secs(60)),
        ] {
            let settling = Settling {
                longest,
                margin,
                ..settling(vec![name_server.clone()])
            };
            let took = time(&settling).await;
            let expected = longest..Duration::from_secs(20);
            assert!(expected.contains(&took), "{name_server}: {took:?}");
        }
    }

    #[tokio::test]
    async fn an_answer_to_another_query_is_left_out() {
        let server = name_server(|query| {
            let mut other = query.to_vec();
            other[0] ^= 1;
            vec![answer(&other, &["new"]), answer(query, &["old"])]
        })
        .await;
        assert!(!gives(&server, NAME, "new").await.unwrap());
        assert!(gives(&server, NAME, "old").await.unwrap());
    }

    #[test]
    fn an_answer_is_read_whole_or_not_at_all() {
        let query = query([1, 2], NAME);
        let whole = answer(&query, &["old", "new"]);
        assert_eq!(
            values(&query, &whole),
            Some(vec![b"old".to_vec(), b"new".to_vec()])
        );
        for length in 0..whole.len() {
            assert_eq!(values(&query, &whole[..length]), None, "{length}");
        }
        assert_eq!(values(&query, &query), None);
        let changed = |at: usize, to: u8| {
            let mut answer = whole.clone();
            answer[at] = to;
            answer
        };
        for (what, answer) in [
            ("cut", changed(2, 0x86)),
            ("without authority", changed(2, 0x80)),
            ("another query", changed(1, 3)),
            ("another name", changed(HEADER + 1, b'x')),
            (
                "a string longer than its record",
                changed(query.len() + 12, 9),
            ),
            ("a length that is none", changed(query.len(), 0x80)),
        ] {
            assert_eq!(values(&query, &answer), None, "{what}");
        }
    }

    #[test]
    fn records_of_another_kind_and_long_values_are_read() {
        let query = query([1, 2], "example.org");
        let mut answer = answer(&query, &[]);
        answer[7] = 2;
        // `a CNAME`, with its name in full, then a value in two strings.
        answer.extend(b"\x01a\0\0\x05\0\x01\0\0\0\0\0\x03\x01b\0");
        answer.extend(b"\xc0\x0c\0\x10\0\x01\0\0\0\0\0\x06\x02ne\x02ws");
        assert_eq!(values(&query, &answer), Some(vec![b"news".to_vec()]));
    }
}
