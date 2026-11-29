//! `edge-nal`'s TCP traits over the `openthread` crate's `TcpSocket` and `TcpListener`.

use core::net::SocketAddr;

use edge_nal::io::{ErrorType, Read, Write};
use edge_nal::{Close, Readable, TcpAccept, TcpBind, TcpConnect, TcpShutdown, TcpSplit};

use openthread::{OpenThread, TcpListener, TcpSocket};

use crate::{socket_addr_v6, OtNalError};

/// An `edge-nal` TCP stack, backed by an `openthread` `OpenThread` instance.
///
/// Implements `edge-nal`'s `TcpConnect` and `TcpBind` factory traits, producing [`OtTcpSocket`]s.
///
/// The `OpenThread` instance needs TCP resources, see `openthread::OtOptions::tcp`. Each pending
/// [`TcpAccept::accept`] holds a socket from them.
pub struct OtTcpStack<'a>(OpenThread<'a>);

impl<'a> OtTcpStack<'a> {
    /// Create a new TCP stack over the given `OpenThread` instance.
    pub const fn new(ot: OpenThread<'a>) -> Self {
        Self(ot)
    }

    /// Get a reference to the underlying `OpenThread` instance.
    pub fn openthread(&self) -> &OpenThread<'a> {
        &self.0
    }
}

impl<'a> TcpConnect for OtTcpStack<'a> {
    type Error = OtNalError;

    type Socket<'t>
        = OtTcpSocket<'a>
    where
        Self: 't;

    async fn connect(&self, remote: SocketAddr) -> Result<Self::Socket<'_>, Self::Error> {
        Ok(OtTcpSocket(
            TcpSocket::connect(self.0.clone(), &socket_addr_v6(remote)?).await?,
        ))
    }
}

impl<'a> TcpBind for OtTcpStack<'a> {
    type Error = OtNalError;

    type Accept<'t>
        = OtTcpAccept<'a>
    where
        Self: 't;

    async fn bind(&self, local: SocketAddr) -> Result<Self::Accept<'_>, Self::Error> {
        Ok(OtTcpAccept(TcpListener::bind(
            self.0.clone(),
            &socket_addr_v6(local)?,
        )?))
    }
}

/// An `edge-nal` TCP acceptor, backed by an `openthread` `TcpListener`.
pub struct OtTcpAccept<'a>(TcpListener<'a>);

impl<'a> OtTcpAccept<'a> {
    /// Get a reference to the underlying `openthread` `TcpListener`.
    pub fn inner(&self) -> &TcpListener<'a> {
        &self.0
    }
}

impl<'a> TcpAccept for OtTcpAccept<'a> {
    type Error = OtNalError;

    type Socket<'t>
        = OtTcpSocket<'a>
    where
        Self: 't;

    async fn accept(&self) -> Result<(SocketAddr, Self::Socket<'_>), Self::Error> {
        let (socket, peer) = self.0.accept().await?;

        Ok((peer.into(), OtTcpSocket(socket)))
    }
}

/// An `edge-nal` TCP socket, backed by an `openthread` `TcpSocket`.
pub struct OtTcpSocket<'a>(TcpSocket<'a>);

impl<'a> OtTcpSocket<'a> {
    /// Get a reference to the underlying `openthread` `TcpSocket`.
    pub fn inner(&self) -> &TcpSocket<'a> {
        &self.0
    }
}

impl ErrorType for OtTcpSocket<'_> {
    type Error = OtNalError;
}

impl Read for OtTcpSocket<'_> {
    async fn read(&mut self, buf: &mut [u8]) -> Result<usize, Self::Error> {
        Ok(self.0.read(buf).await?)
    }
}

impl Write for OtTcpSocket<'_> {
    async fn write(&mut self, buf: &[u8]) -> Result<usize, Self::Error> {
        Ok(self.0.write(buf).await?)
    }

    async fn flush(&mut self) -> Result<(), Self::Error> {
        Ok(self.0.flush().await?)
    }
}

impl Readable for OtTcpSocket<'_> {
    async fn readable(&mut self) -> Result<(), Self::Error> {
        Ok(self.0.wait_read_available().await?)
    }
}

impl TcpShutdown for OtTcpSocket<'_> {
    /// Closing the write half waits until the peer has acknowledged the data, though not
    /// necessarily the FIN; closing both waits until the connection is closed.
    async fn close(&mut self, what: Close) -> Result<(), Self::Error> {
        match what {
            Close::Read => {
                let mut buf = [0; 32];

                while self.0.read(&mut buf).await? > 0 {}
            }
            Close::Write => {
                self.0.send_end_of_stream()?;
                self.0.flush().await?;
            }
            Close::Both => self.0.close().await?,
        }

        Ok(())
    }

    async fn abort(&mut self) -> Result<(), Self::Error> {
        Ok(self.0.abort()?)
    }
}

impl TcpSplit for OtTcpSocket<'_> {
    type Read<'t>
        = &'t Self
    where
        Self: 't;

    type Write<'t>
        = &'t Self
    where
        Self: 't;

    fn split(&mut self) -> (Self::Read<'_>, Self::Write<'_>) {
        (&*self, &*self)
    }
}

impl ErrorType for &OtTcpSocket<'_> {
    type Error = OtNalError;
}

impl Read for &OtTcpSocket<'_> {
    async fn read(&mut self, buf: &mut [u8]) -> Result<usize, Self::Error> {
        Ok(self.0.read(buf).await?)
    }
}

impl Write for &OtTcpSocket<'_> {
    async fn write(&mut self, buf: &[u8]) -> Result<usize, Self::Error> {
        Ok(self.0.write(buf).await?)
    }

    async fn flush(&mut self) -> Result<(), Self::Error> {
        Ok(self.0.flush().await?)
    }
}

impl Readable for &OtTcpSocket<'_> {
    async fn readable(&mut self) -> Result<(), Self::Error> {
        Ok(self.0.wait_read_available().await?)
    }
}
