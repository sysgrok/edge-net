use core::fmt::{self, Debug};
use core::net::{SocketAddr, SocketAddrV4};

use edge_nal::UdpReceive;

use crate as dhcp;

pub mod client;
pub mod server;

pub const DEFAULT_SERVER_PORT: u16 = 67;
pub const DEFAULT_CLIENT_PORT: u16 = 68;

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum Error<E> {
    Io(E),
    Format(dhcp::Error),
}

pub type ErrorKind = Error<edge_nal::io::ErrorKind>;

impl<E> Error<E>
where
    E: edge_nal::io::Error,
{
    pub fn erase(&self) -> Error<edge_nal::io::ErrorKind> {
        match self {
            Self::Io(e) => Error::Io(e.kind()),
            Self::Format(e) => Error::Format(*e),
        }
    }
}

impl<E> From<dhcp::Error> for Error<E> {
    fn from(value: dhcp::Error) -> Self {
        Self::Format(value)
    }
}

impl<E> fmt::Display for Error<E>
where
    E: fmt::Display,
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(err) => write!(f, "IO error: {err}"),
            Self::Format(err) => write!(f, "Format error: {err}"),
        }
    }
}

#[cfg(feature = "defmt")]
impl<E> defmt::Format for Error<E>
where
    E: defmt::Format,
{
    fn format(&self, f: defmt::Formatter<'_>) {
        match self {
            Self::Io(err) => defmt::write!(f, "IO error: {}", err),
            Self::Format(err) => defmt::write!(f, "Format error: {}", err),
        }
    }
}

impl<E> core::error::Error for Error<E> where E: core::error::Error {}

/// Receive a datagram that fits into `buf`, dropping truncated ones.
async fn receive_untruncated<S>(
    socket: &mut S,
    buf: &mut [u8],
) -> Result<(usize, SocketAddr), S::Error>
where
    S: UdpReceive,
{
    loop {
        let (len, remote) = socket.receive(buf).await?;

        // For a truncated datagram, `receive` returns its full length
        if len <= buf.len() {
            break Ok((len, remote));
        }

        warn!(
            "Dropping a truncated datagram of {} bytes from {}",
            len, remote
        );
    }
}
