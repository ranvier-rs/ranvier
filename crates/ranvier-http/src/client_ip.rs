use crate::contract::Contract;
use crate::{FromRequest, Problem, Reply, Request, Response, Stopping};
use ipnet::IpNet;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

/// The address of the client, for a log or a limit.
///
/// It is the one that has connected. If that is a proxy which the server
/// [trusts](crate::Server::trust_proxies), it is the one that the proxy says in
/// `x-forwarded-for`. Whatever else is in that header comes from the client, who can write
/// there what they like.
///
/// A request that no server has received has none, unless a test puts one into its
/// extensions: `request.extension(ClientIp(address))`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ClientIp(pub IpAddr);

/// Who has connected, and what a request has to know of its server.
pub(crate) struct Peer {
    pub(crate) address: IpAddr,
    /// Whom the server believes.
    pub(crate) proxies: Proxies,
    pub(crate) stopping: Stopping,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Proxies(Arc<[IpNet]>);

impl Proxies {
    pub(crate) fn read<P: AsRef<str>>(proxies: impl IntoIterator<Item = P>) -> io::Result<Self> {
        let read = |text: P| {
            let text = text.as_ref();
            let alone = || text.parse::<IpAddr>().map(IpNet::from);
            text.parse::<IpNet>().or_else(|_| alone()).map_err(|_| {
                let why = format!("{text:?} is neither an address nor a range like 10.0.0.0/8");
                io::Error::new(io::ErrorKind::InvalidInput, why)
            })
        };
        proxies
            .into_iter()
            .map(read)
            .collect::<io::Result<_>>()
            .map(Self)
    }

    fn have(&self, address: IpAddr) -> bool {
        self.0.iter().any(|proxy| proxy.contains(&address))
    }
}

impl Peer {
    /// From the last proxy back to the first address that is none of ours. That one
    /// was written by a proxy of ours, and nothing before it was.
    fn client(&self, request: &Request) -> IpAddr {
        let lines = request.headers().get_all("x-forwarded-for").iter().rev();
        // The client can write anything into a line, and a proxy appends to it.
        let said = lines.flat_map(|line| line.as_bytes().rsplit(|byte| *byte == b','));
        let mut client = self.address.to_canonical();
        for address in said {
            if !self.proxies.have(client) {
                break;
            }
            let address = std::str::from_utf8(address).unwrap_or_default();
            let Some(address) = read(address.trim()) else {
                break;
            };
            client = address.to_canonical();
        }
        client
    }
}

/// Some proxies write the port too.
fn read(text: &str) -> Option<IpAddr> {
    let with_port = || text.parse().ok().map(|address: SocketAddr| address.ip());
    let in_brackets = || text.strip_prefix('[')?.strip_suffix(']')?.parse().ok();
    text.parse().ok().or_else(with_port).or_else(in_brackets)
}

impl<S: Send + Sync> FromRequest<S> for ClientIp {
    fn describe(_: &mut Contract) {}

    async fn from_request(request: &mut Request, _: &Arc<S>) -> Result<Self, Response> {
        if let Some(own) = request.extensions().get::<Self>() {
            return Ok(*own);
        }
        let peer = request.extensions().get::<Arc<Peer>>();
        peer.map(|peer| Self(peer.client(request))).ok_or_else(|| {
            tracing::error!("a request that no server has received has no ClientIp");
            Problem::new(500, "something went wrong").into_response()
        })
    }
}
