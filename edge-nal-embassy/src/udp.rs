use core::fmt::Display;
use core::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use edge_nal::{
    MulticastV4, MulticastV6, Readable, UdpBind, UdpReceive, UdpSend, UdpSplit, UdpSplitMulticast,
};

use embassy_net::error::Full;
use embassy_net::iface::IfaceHandle;
#[cfg(feature = "multicast")]
use embassy_net::iface::{Iface, MulticastError};
use embassy_net::udp::{BindError, RecvError, SendError};
use embassy_net::Stack;

use embedded_io_async::{ErrorKind, ErrorType};

#[cfg(feature = "multicast")]
use crate::to_emb_addr;
use crate::{to_emb_bind_socket, to_emb_socket};

/// A type that implements the `UdpBind` factory trait from `edge-nal`.
/// The packet buffers come from the pool of the provided Embassy networking stack.
///
/// The type is `Copy` and `Clone`, so it can be easily passed around.
#[derive(Copy, Clone)]
pub struct Udp<'d> {
    /// The Embassy networking stack to use for creating UDP sockets.
    stack: Stack<'d>,
    /// The interface the sockets are bound to, or `None` for all of them.
    iface: Option<IfaceHandle>,
}

impl<'d> Udp<'d> {
    /// Create a new `Udp` instance for the provided Embassy networking stack.
    pub fn new(stack: Stack<'d>) -> Self {
        Self { stack, iface: None }
    }

    /// Bind every socket that this instance creates to one interface of the stack.
    pub fn bound_to(self, iface: IfaceHandle) -> Self {
        Self {
            iface: Some(iface),
            ..self
        }
    }
}

impl<'d> UdpBind for Udp<'d> {
    type Error = UdpError;

    type Socket<'a>
        = UdpSocket<'d>
    where
        Self: 'a;

    async fn bind(&self, local: SocketAddr) -> Result<Self::Socket<'_>, Self::Error> {
        let local = to_emb_bind_socket(local).ok_or(UdpError::UnsupportedProto)?;

        let mut socket = embassy_net::udp::UdpSocket::new(self.stack)?;
        socket.bind_to_iface(self.iface)?;
        // Port 0 accepts every remote.
        socket.bind(local, 0)?;

        Ok(UdpSocket {
            #[cfg(feature = "multicast")]
            udp: *self,
            socket,
        })
    }
}

/// A type that represents a UDP socket.
/// Implements the `UdpReceive` and `UdpSend` traits from `edge-nal`, as well as the
/// `UdpSplit` and `UdpSplitMulticast` factory traits.
pub struct UdpSocket<'d> {
    /// The factory that created the socket, which knows the interface to join groups on.
    #[cfg(feature = "multicast")]
    udp: Udp<'d>,
    /// The underlying Embassy UDP socket.
    socket: embassy_net::udp::UdpSocket<'d>,
}

impl<'d> UdpSocket<'d> {
    /// A datagram longer than `buffer` is dropped with `UdpError::Truncated`.
    async fn receive_into(&self, buffer: &mut [u8]) -> Result<(usize, SocketAddr), UdpError> {
        let (packet, meta) = self.socket.recv().await?;
        let buffer = buffer.get_mut(..packet.len()).ok_or(UdpError::Truncated)?;
        buffer.copy_from_slice(&packet);

        Ok((packet.len(), meta.remote_addr.into()))
    }

    async fn send_to(&self, remote: SocketAddr, data: &[u8]) -> Result<(), UdpError> {
        let remote = to_emb_socket(remote).ok_or(UdpError::UnsupportedProto)?;
        self.socket.send_slice(data, remote).await?;

        Ok(())
    }

    #[cfg(feature = "multicast")]
    /// The interface that multicast groups are joined on: the socket's own, else the one
    /// with the `local` address, else the only interface of the stack.
    fn multicast_iface(&self, local: Option<IpAddr>) -> Result<Iface<'d>, UdpError> {
        let stack = self.udp.stack;

        if let Some(handle) = self.udp.iface {
            // The interface can have been removed since.
            return stack
                .ifaces()
                .find(|iface| iface.handle() == handle)
                .ok_or(UdpError::NoInterface);
        }

        if let Some(local) = local {
            let local = to_emb_addr(local).ok_or(UdpError::UnsupportedProto)?;

            return stack
                .ifaces()
                .find(|iface| iface.has_ip_addr(local))
                .ok_or(UdpError::NoInterface);
        }

        let mut ifaces = stack.ifaces();
        match (ifaces.next(), ifaces.next()) {
            (Some(iface), None) => Ok(iface),
            _ => Err(UdpError::NoInterface),
        }
    }

    #[cfg(feature = "multicast")]
    fn join(&self, group: IpAddr, local: Option<IpAddr>) -> Result<(), UdpError> {
        let group = to_emb_addr(group).ok_or(UdpError::UnsupportedProto)?;
        self.multicast_iface(local)?.join_multicast_group(group)?;

        Ok(())
    }

    #[cfg(feature = "multicast")]
    fn leave(&self, group: IpAddr, local: Option<IpAddr>) -> Result<(), UdpError> {
        let group = to_emb_addr(group).ok_or(UdpError::UnsupportedProto)?;
        self.multicast_iface(local)?.leave_multicast_group(group)?;

        Ok(())
    }

    #[cfg(not(feature = "multicast"))]
    fn join(&self, _group: IpAddr, _local: Option<IpAddr>) -> Result<(), UdpError> {
        Err(UdpError::UnsupportedProto)
    }

    #[cfg(not(feature = "multicast"))]
    fn leave(&self, _group: IpAddr, _local: Option<IpAddr>) -> Result<(), UdpError> {
        Err(UdpError::UnsupportedProto)
    }
}

/// The IPv4 address that names an interface, or `None` for any interface.
fn v4_interface(interface: Ipv4Addr) -> Option<IpAddr> {
    (!interface.is_unspecified()).then_some(IpAddr::V4(interface))
}

/// Only interface index 0, any interface, is supported: the stack does not number its
/// interfaces.
fn v6_interface(interface: u32) -> Result<Option<IpAddr>, UdpError> {
    match interface {
        0 => Ok(None),
        _ => Err(UdpError::NoInterface),
    }
}

impl ErrorType for UdpSocket<'_> {
    type Error = UdpError;
}

impl UdpReceive for UdpSocket<'_> {
    async fn receive(&mut self, buffer: &mut [u8]) -> Result<(usize, SocketAddr), Self::Error> {
        self.receive_into(buffer).await
    }
}

impl UdpSend for UdpSocket<'_> {
    async fn send(&mut self, remote: SocketAddr, data: &[u8]) -> Result<(), Self::Error> {
        self.send_to(remote, data).await
    }
}

impl Readable for UdpSocket<'_> {
    async fn readable(&mut self) -> Result<(), Self::Error> {
        self.socket.wait_recv_ready().await;
        Ok(())
    }
}

impl ErrorType for &UdpSocket<'_> {
    type Error = UdpError;
}

impl UdpReceive for &UdpSocket<'_> {
    async fn receive(&mut self, buffer: &mut [u8]) -> Result<(usize, SocketAddr), Self::Error> {
        self.receive_into(buffer).await
    }
}

impl UdpSend for &UdpSocket<'_> {
    async fn send(&mut self, remote: SocketAddr, data: &[u8]) -> Result<(), Self::Error> {
        self.send_to(remote, data).await
    }
}

impl Readable for &UdpSocket<'_> {
    async fn readable(&mut self) -> Result<(), Self::Error> {
        self.socket.wait_recv_ready().await;
        Ok(())
    }
}

impl UdpSplit for UdpSocket<'_> {
    type Receive<'a>
        = &'a Self
    where
        Self: 'a;

    type Send<'a>
        = &'a Self
    where
        Self: 'a;

    fn split(&mut self) -> (Self::Receive<'_>, Self::Send<'_>) {
        (&*self, &*self)
    }
}

impl UdpSplitMulticast for UdpSocket<'_> {
    type MulticastV4<'a>
        = &'a Self
    where
        Self: 'a;

    type MulticastV6<'a>
        = &'a Self
    where
        Self: 'a;

    fn split_multicast(
        &mut self,
    ) -> (
        Self::Receive<'_>,
        Self::Send<'_>,
        Self::MulticastV4<'_>,
        Self::MulticastV6<'_>,
    ) {
        (&*self, &*self, &*self, &*self)
    }
}

impl MulticastV4 for UdpSocket<'_> {
    async fn join_v4(
        &mut self,
        multicast_addr: Ipv4Addr,
        interface: Ipv4Addr,
    ) -> Result<(), Self::Error> {
        self.join(IpAddr::V4(multicast_addr), v4_interface(interface))
    }

    async fn leave_v4(
        &mut self,
        multicast_addr: Ipv4Addr,
        interface: Ipv4Addr,
    ) -> Result<(), Self::Error> {
        self.leave(IpAddr::V4(multicast_addr), v4_interface(interface))
    }
}

impl MulticastV4 for &UdpSocket<'_> {
    async fn join_v4(
        &mut self,
        multicast_addr: Ipv4Addr,
        interface: Ipv4Addr,
    ) -> Result<(), Self::Error> {
        self.join(IpAddr::V4(multicast_addr), v4_interface(interface))
    }

    async fn leave_v4(
        &mut self,
        multicast_addr: Ipv4Addr,
        interface: Ipv4Addr,
    ) -> Result<(), Self::Error> {
        self.leave(IpAddr::V4(multicast_addr), v4_interface(interface))
    }
}

impl MulticastV6 for UdpSocket<'_> {
    async fn join_v6(
        &mut self,
        multicast_addr: Ipv6Addr,
        interface: u32,
    ) -> Result<(), Self::Error> {
        self.join(IpAddr::V6(multicast_addr), v6_interface(interface)?)
    }

    async fn leave_v6(
        &mut self,
        multicast_addr: Ipv6Addr,
        interface: u32,
    ) -> Result<(), Self::Error> {
        self.leave(IpAddr::V6(multicast_addr), v6_interface(interface)?)
    }
}

impl MulticastV6 for &UdpSocket<'_> {
    async fn join_v6(
        &mut self,
        multicast_addr: Ipv6Addr,
        interface: u32,
    ) -> Result<(), Self::Error> {
        self.join(IpAddr::V6(multicast_addr), v6_interface(interface)?)
    }

    async fn leave_v6(
        &mut self,
        multicast_addr: Ipv6Addr,
        interface: u32,
    ) -> Result<(), Self::Error> {
        self.leave(IpAddr::V6(multicast_addr), v6_interface(interface)?)
    }
}

/// A shared error type that is used by the UDP factory trait implementation as well as the UDP socket.
#[derive(PartialEq, Eq, Clone, Copy, Debug)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum UdpError {
    /// An error that occurred while receiving data.
    Recv(RecvError),
    /// An error that occurred while sending data.
    Send(SendError),
    /// An error that occurred while binding the socket.
    Bind(BindError),
    /// An error that occurred while joining or leaving a multicast group.
    #[cfg(feature = "multicast")]
    Multicast(MulticastError),
    /// The stack has no room for another UDP socket.
    NoSockets,
    /// No single interface of the stack matches the one asked for.
    NoInterface,
    /// The received datagram did not fit the buffer.
    Truncated,
    /// The provided socket address uses an unsupported protocol.
    UnsupportedProto,
}

impl From<RecvError> for UdpError {
    fn from(e: RecvError) -> Self {
        UdpError::Recv(e)
    }
}

impl From<SendError> for UdpError {
    fn from(e: SendError) -> Self {
        UdpError::Send(e)
    }
}

impl From<BindError> for UdpError {
    fn from(e: BindError) -> Self {
        UdpError::Bind(e)
    }
}

#[cfg(feature = "multicast")]
impl From<MulticastError> for UdpError {
    fn from(e: MulticastError) -> Self {
        UdpError::Multicast(e)
    }
}

impl From<Full> for UdpError {
    fn from(_: Full) -> Self {
        UdpError::NoSockets
    }
}

impl Display for UdpError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            UdpError::Recv(e) => write!(f, "UDP receive error: {:?}", e),
            UdpError::Send(e) => write!(f, "UDP send error: {:?}", e),
            UdpError::Bind(e) => write!(f, "UDP bind error: {:?}", e),
            #[cfg(feature = "multicast")]
            UdpError::Multicast(e) => write!(f, "UDP multicast error: {:?}", e),
            UdpError::NoSockets => write!(f, "UDP no sockets available"),
            UdpError::NoInterface => write!(f, "UDP no matching interface"),
            UdpError::Truncated => write!(f, "UDP datagram truncated"),
            UdpError::UnsupportedProto => write!(f, "UDP unsupported protocol"),
        }
    }
}

impl core::error::Error for UdpError {}

impl embedded_io_async::Error for UdpError {
    fn kind(&self) -> ErrorKind {
        match self {
            UdpError::Recv(_)
            | UdpError::Send(_)
            | UdpError::Bind(_)
            | UdpError::NoInterface
            | UdpError::Truncated => ErrorKind::Other,
            #[cfg(feature = "multicast")]
            UdpError::Multicast(_) => ErrorKind::Other,
            UdpError::NoSockets => ErrorKind::OutOfMemory,
            UdpError::UnsupportedProto => ErrorKind::InvalidInput,
        }
    }
}

#[cfg(test)]
mod test {
    /// A datagram sent from one stack arrives at the other, with the sender's address, and
    /// a datagram longer than the receive buffer is reported as truncated.
    #[cfg(all(feature = "medium-ethernet", feature = "proto-ipv4"))]
    #[test]
    fn a_datagram_crosses_between_two_stacks() {
        use core::net::SocketAddr;

        use edge_nal::{UdpBind as _, UdpReceive as _, UdpSend as _};

        use embassy_futures::block_on;
        use embassy_futures::select::{select3, Either3};

        use embassy_net::StackStorage;

        use super::Udp;

        let (mut a_driver, mut b_driver) = crate::test::pipe();

        let mut a_storage = StackStorage::new();
        let (a_stack, mut a_runner) = crate::test::stack_on(&mut a_storage, &mut a_driver, 1);

        let mut b_storage = StackStorage::new();
        let (b_stack, mut b_runner) = crate::test::stack_on(&mut b_storage, &mut b_driver, 2);

        let a_addr = SocketAddr::from(([10, 0, 0, 1], 1000));
        let b_addr = SocketAddr::from(([10, 0, 0, 2], 2000));

        let scenario = async {
            let mut a = Udp::new(a_stack).bind(a_addr).await.unwrap();
            let mut b = Udp::new(b_stack).bind(b_addr).await.unwrap();

            a.send(b_addr, b"hello").await.unwrap();

            let mut buffer = [0; 8];
            let (len, remote) = b.receive(&mut buffer).await.unwrap();

            assert_eq!((len, remote), (5, a_addr));
            assert_eq!(&buffer[..len], b"hello");

            a.send(b_addr, b"hello").await.unwrap();

            let mut short = [0; 4];
            assert_eq!(b.receive(&mut short).await, Err(super::UdpError::Truncated));
        };

        match block_on(select3(a_runner.run(), b_runner.run(), scenario)) {
            Either3::Third(()) => (),
            _ => unreachable!(),
        }
    }
}
