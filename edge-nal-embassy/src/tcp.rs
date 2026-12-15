use core::fmt::Display;
use core::future::{poll_fn, Future};
use core::net::SocketAddr;
use core::pin::pin;
use core::ptr::NonNull;
use core::task::Poll;

use maitake_sync::Mutex;

use edge_nal::{Close, Readable, TcpBind, TcpConnect, TcpShutdown, TcpSplit};

use embassy_futures::join::join;

use embassy_net::error::Full;
use embassy_net::iface::IfaceHandle;
use embassy_net::tcp::{
    AcceptError, ConnectError, Error, ListenError, TcpListener, TcpReader, TcpWriter,
};
use embassy_net::Stack;

use embassy_sync::blocking_mutex::raw::NoopRawMutex;

use embassy_time::Duration;

use embedded_io_async::{ErrorKind, ErrorType, Read, Write};

use crate::sealed::SealedDynPool;
use crate::{to_emb_bind_socket, to_emb_socket, DynPool, Pool};

/// How long a peer may stay silent while a connection that `accept` waits for is set up.
///
/// The stack retransmits without a limit, so without a timeout, a peer that goes quiet
/// during the handshake would hold the socket for good.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

/// A type that implements the `TcpConnect` and `TcpBind` factory traits from `edge-nal`
/// Uses the provided Embassy networking stack and TCP buffers pool to create TCP sockets.
///
/// The type is `Copy` and `Clone`, so it can be easily passed around.
#[derive(Copy, Clone)]
pub struct Tcp<'d> {
    /// The Embassy networking stack to use for creating TCP sockets.
    stack: Stack<'d>,
    /// The interface the sockets and listeners are bound to, or `None` for all.
    iface: Option<IfaceHandle>,
    /// The pool of TCP socket buffers to use for creating TCP sockets.
    buffers: &'d dyn DynPool<TcpSocketBuffers>,
}

impl<'d> Tcp<'d> {
    /// Create a new `Tcp` instance for the provided Embassy networking stack, using the provided TCP buffers.
    pub fn new(stack: Stack<'d>, buffers: &'d dyn DynPool<TcpSocketBuffers>) -> Self {
        Self {
            stack,
            iface: None,
            buffers,
        }
    }

    /// Bind every socket and listener this instance creates to one interface.
    pub fn bound_to(self, iface: IfaceHandle) -> Self {
        Self {
            iface: Some(iface),
            ..self
        }
    }
}

impl<'d> TcpConnect for Tcp<'d> {
    type Error = TcpError;

    type Socket<'a>
        = TcpSocket<'d>
    where
        Self: 'a;

    async fn connect(&self, remote: SocketAddr) -> Result<Self::Socket<'_>, Self::Error> {
        let mut socket = TcpSocket::new(*self)?;

        socket
            .socket
            .connect(to_emb_socket(remote).ok_or(TcpError::UnsupportedProto)?)
            .await?;

        Ok(socket)
    }
}

impl<'d> TcpBind for Tcp<'d> {
    type Error = TcpError;

    type Accept<'a>
        = TcpAccept<'d>
    where
        Self: 'a;

    async fn bind(&self, local: SocketAddr) -> Result<Self::Accept<'_>, Self::Error> {
        let mut listener = TcpListener::new(self.stack)?;
        listener.bind_to_iface(self.iface)?;
        listener.listen(to_emb_bind_socket(local).ok_or(TcpError::UnsupportedProto)?)?;

        Ok(TcpAccept {
            tcp: *self,
            listener: Mutex::new_with_raw_mutex(listener, NoopRawMutex::new()),
        })
    }
}

/// A type that represents an acceptor for incoming TCP client connections.
/// Implements the `TcpAccept` factory trait from `edge-nal`
pub struct TcpAccept<'d> {
    tcp: Tcp<'d>,
    /// The listener keeps one waker, so one task at a time waits on it. The other tasks in
    /// `accept` wait for the lock, in the order they came.
    ///
    /// The stack is neither `Send` nor `Sync`, so only one executor takes the lock.
    listener: Mutex<TcpListener<'d>, NoopRawMutex>,
}

impl<'d> edge_nal::TcpAccept for TcpAccept<'d> {
    type Error = TcpError;

    type Socket<'a>
        = TcpSocket<'d>
    where
        Self: 'a;

    async fn accept(&self) -> Result<(SocketAddr, Self::Socket<'_>), Self::Error> {
        loop {
            // A socket whose handshake failed can stay open until its RST is sent, so each
            // attempt gets a new socket.
            let mut socket = TcpSocket::new(self.tcp)?;
            socket.socket.set_timeout(Some(HANDSHAKE_TIMEOUT));

            let token = self.listener.lock().await.accept().await?;

            // The peer can reset the connection, or go silent, during the handshake. Then
            // the next attempt is accepted.
            match socket.socket.accept(token).await {
                Ok(()) => {}
                Err(AcceptError::ConnectionReset) => {
                    debug!("A connection closed before it was accepted, accepting the next one");
                    continue;
                }
                Err(e) => return Err(e.into()),
            }

            if let Some(remote) = socket.socket.remote_addr() {
                socket.socket.set_timeout(None);

                return Ok((remote.into(), socket));
            }
        }
    }
}

/// A type that represents a TCP socket
/// Implements the `Read` and `Write` traits from `embedded-io-async`, as well as the `TcpSplit` factory trait from `edge-nal`
pub struct TcpSocket<'d> {
    /// The underlying Embassy TCP socket.
    socket: embassy_net::tcp::TcpSocket<'d, 'd>,
    /// The pool of TCP socket buffers used by this socket.
    stack_buffers: &'d dyn DynPool<TcpSocketBuffers>,
    /// The token used to identify the socket buffers in the pool.
    buffer_token: NonNull<u8>,
}

impl<'d> TcpSocket<'d> {
    fn new(tcp: Tcp<'d>) -> Result<Self, TcpError> {
        let socket_buffers = tcp.buffers.alloc().ok_or(TcpError::NoBuffers)?;

        // SAFETY: The buffers are exclusively owned by this socket until `free` is called from
        // `Drop`, and the slices are built from the raw pointers (rather than from `&mut u8`
        // references to their first byte) so that they cover the whole buffers.
        let socket = embassy_net::tcp::TcpSocket::new(
            tcp.stack,
            unsafe {
                core::slice::from_raw_parts_mut(
                    socket_buffers.rx_buf.as_ptr(),
                    socket_buffers.rx_buf_len,
                )
            },
            unsafe {
                core::slice::from_raw_parts_mut(
                    socket_buffers.tx_buf.as_ptr(),
                    socket_buffers.tx_buf_len,
                )
            },
        );
        let mut socket = match socket {
            Ok(socket) => socket,
            Err(Full) => {
                // SAFETY: no socket was created with the buffers.
                unsafe { tcp.buffers.free(socket_buffers.token) };
                return Err(TcpError::NoSockets);
            }
        };
        let socket_buffers_token = socket_buffers.token;
        if let Err(e) = socket.bind_to_iface(tcp.iface) {
            drop(socket);
            // SAFETY: the socket that used the buffers is gone.
            unsafe { tcp.buffers.free(socket_buffers_token) };
            return Err(e.into());
        }

        Ok(Self {
            socket,
            stack_buffers: tcp.buffers,
            buffer_token: socket_buffers_token,
        })
    }

    async fn close(&mut self, what: Close) -> Result<(), TcpError> {
        async fn discard_all_data(rx: &mut TcpReader<'_, '_>) -> Result<(), TcpError> {
            let mut buf = [0; 32];

            while rx.read(&mut buf).await? > 0 {}

            Ok(())
        }

        if matches!(what, Close::Both | Close::Write) {
            self.socket.close();
        }

        let (mut rx, mut tx) = self.socket.split();

        match what {
            Close::Read => discard_all_data(&mut rx).await?,
            Close::Write => tx.flush().await?,
            Close::Both => {
                let mut flush = pin!(tx.flush());
                let mut read = pin!(discard_all_data(&mut rx));

                match join(&mut flush, &mut read).await {
                    (Err(e), _) => Err(e)?,
                    (_, Err(e)) => Err(e)?,
                    _ => (),
                }
            }
        }

        Ok(())
    }

    async fn abort(&mut self) -> Result<(), TcpError> {
        self.socket.abort();
        self.socket.flush().await?;

        Ok(())
    }
}

impl Drop for TcpSocket<'_> {
    fn drop(&mut self) {
        self.socket.close();
        // SAFETY: the socket field, which uses the buffers, is dropped right after this, and
        // nothing runs in between.
        unsafe {
            self.stack_buffers.free(self.buffer_token);
        }
    }
}

impl ErrorType for TcpSocket<'_> {
    type Error = TcpError;
}

impl Read for TcpSocket<'_> {
    async fn read(&mut self, buf: &mut [u8]) -> Result<usize, Self::Error> {
        Ok(self.socket.read(buf).await?)
    }
}

impl Write for TcpSocket<'_> {
    async fn write(&mut self, buf: &[u8]) -> Result<usize, Self::Error> {
        Ok(self.socket.write(buf).await?)
    }

    async fn flush(&mut self) -> Result<(), Self::Error> {
        self.socket.flush().await?;

        Ok(())
    }
}

impl Readable for TcpSocket<'_> {
    async fn readable(&mut self) -> Result<(), Self::Error> {
        // `wait_read_ready` returns when data is available or the peer closed the
        // connection; `may_recv` covers a FIN that arrived before this call.
        poll_fn(|cx| {
            if !self.socket.may_recv() {
                return Poll::Ready(());
            }

            let read_ready_future = core::pin::pin!(self.socket.wait_read_ready());
            read_ready_future.poll(cx)
        })
        .await;

        Ok(())
    }
}

impl TcpShutdown for TcpSocket<'_> {
    async fn close(&mut self, what: Close) -> Result<(), Self::Error> {
        TcpSocket::close(self, what).await
    }

    async fn abort(&mut self) -> Result<(), Self::Error> {
        TcpSocket::abort(self).await
    }
}

/// A type that represents the read half of a split TCP socket.
/// Implements the `Read` trait from `embedded-io-async`.
pub struct TcpSocketRead<'a, 'd>(TcpReader<'a, 'd>);

impl ErrorType for TcpSocketRead<'_, '_> {
    type Error = TcpError;
}

impl Read for TcpSocketRead<'_, '_> {
    async fn read(&mut self, buf: &mut [u8]) -> Result<usize, Self::Error> {
        self.0.read(buf).await.map_err(TcpError::from)
    }
}

impl Readable for TcpSocketRead<'_, '_> {
    async fn readable(&mut self) -> Result<(), Self::Error> {
        poll_fn(|cx| {
            if !self.0.may_recv() {
                return Poll::Ready(());
            }

            let read_ready_future = core::pin::pin!(self.0.wait_read_ready());
            read_ready_future.poll(cx)
        })
        .await;

        Ok(())
    }
}

/// A type that represents the write half of a split TCP socket.
/// Implements the `Write` trait from `embedded-io-async`.
pub struct TcpSocketWrite<'a, 'd>(TcpWriter<'a, 'd>);

impl ErrorType for TcpSocketWrite<'_, '_> {
    type Error = TcpError;
}

impl Write for TcpSocketWrite<'_, '_> {
    async fn write(&mut self, buf: &[u8]) -> Result<usize, Self::Error> {
        self.0.write(buf).await.map_err(TcpError::from)
    }

    async fn flush(&mut self) -> Result<(), Self::Error> {
        self.0.flush().await.map_err(TcpError::from)
    }
}

impl<'d> TcpSplit for TcpSocket<'d> {
    type Read<'a>
        = TcpSocketRead<'a, 'd>
    where
        Self: 'a;

    type Write<'a>
        = TcpSocketWrite<'a, 'd>
    where
        Self: 'a;

    fn split(&mut self) -> (Self::Read<'_>, Self::Write<'_>) {
        let (read, write) = self.socket.split();

        (TcpSocketRead(read), TcpSocketWrite(write))
    }
}

/// A shared error type that is used by the TCP factory traits implementation as well as the TCP socket.
#[derive(PartialEq, Eq, Clone, Copy, Debug)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum TcpError {
    /// A general TCP error.
    General(Error),
    /// An error that occurred while connecting.
    Connect(ConnectError),
    /// An error that occurred while listening.
    Listen(ListenError),
    /// An error that occurred while accepting a connection.
    Accept(AcceptError),
    /// No TCP socket buffers available.
    NoBuffers,
    /// The stack has no room for another TCP socket or listener.
    NoSockets,
    /// The provided socket address uses an unsupported protocol.
    UnsupportedProto,
}

impl From<Error> for TcpError {
    fn from(e: Error) -> Self {
        TcpError::General(e)
    }
}

impl From<ConnectError> for TcpError {
    fn from(e: ConnectError) -> Self {
        TcpError::Connect(e)
    }
}

impl From<ListenError> for TcpError {
    fn from(e: ListenError) -> Self {
        TcpError::Listen(e)
    }
}

impl From<AcceptError> for TcpError {
    fn from(e: AcceptError) -> Self {
        TcpError::Accept(e)
    }
}

impl From<Full> for TcpError {
    fn from(_: Full) -> Self {
        TcpError::NoSockets
    }
}

impl Display for TcpError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            TcpError::General(e) => write!(f, "TCP general error: {:?}", e),
            TcpError::Connect(e) => write!(f, "TCP connect error: {:?}", e),
            TcpError::Listen(e) => write!(f, "TCP listen error: {:?}", e),
            TcpError::Accept(e) => write!(f, "TCP accept error: {:?}", e),
            TcpError::NoBuffers => write!(f, "TCP no buffers available"),
            TcpError::NoSockets => write!(f, "TCP no sockets available"),
            TcpError::UnsupportedProto => write!(f, "TCP unsupported protocol"),
        }
    }
}

impl core::error::Error for TcpError {}

impl embedded_io_async::Error for TcpError {
    fn kind(&self) -> ErrorKind {
        match self {
            TcpError::General(Error::ConnectionReset)
            | TcpError::Connect(ConnectError::ConnectionReset)
            | TcpError::Accept(AcceptError::ConnectionReset) => ErrorKind::ConnectionReset,
            TcpError::Connect(ConnectError::TimedOut) => ErrorKind::TimedOut,
            TcpError::Connect(_) | TcpError::Listen(_) | TcpError::Accept(_) => ErrorKind::Other,
            TcpError::NoBuffers | TcpError::NoSockets => ErrorKind::OutOfMemory,
            TcpError::UnsupportedProto => ErrorKind::InvalidInput,
        }
    }
}

/// A type that holds the TCP socket buffers.
#[derive(Debug)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct TcpSocketBuffers {
    /// A token used to identify the buffer in the pool.
    token: NonNull<u8>,
    /// The buffer for receiving data.
    rx_buf: NonNull<u8>,
    /// The buffer for transmitting data.
    tx_buf: NonNull<u8>,
    /// The length of the receive buffer.
    rx_buf_len: usize,
    /// The length of the transmit buffer.
    tx_buf_len: usize,
}

/// A type alias for a pool of TCP socket buffers.
pub type TcpBuffers<const N: usize, const TX_SZ: usize = 1024, const RX_SZ: usize = 1024> =
    Pool<([u8; TX_SZ], [u8; RX_SZ]), N>;

impl<const N: usize, const TX_SZ: usize, const RX_SZ: usize> SealedDynPool<TcpSocketBuffers>
    for TcpBuffers<N, TX_SZ, RX_SZ>
{
    fn alloc(&self) -> Option<TcpSocketBuffers> {
        let socket_buffers = Pool::alloc(self)?;

        // The buffers are addressed via raw pointers projected from the pool slot rather than via
        // references to the slot as a whole: a reference to the whole slot would alias - and under
        // the aliasing rules invalidate - the other buffer handed out from the same slot.
        //
        // SAFETY: `socket_buffers` points to a live slot of the pool.
        let (tx_buf, rx_buf) = unsafe {
            let slot = socket_buffers.as_ptr();

            (
                core::ptr::addr_of_mut!((*slot).0) as *mut u8,
                core::ptr::addr_of_mut!((*slot).1) as *mut u8,
            )
        };

        Some(TcpSocketBuffers {
            token: socket_buffers.cast::<u8>(),
            rx_buf: unwrap!(NonNull::new(rx_buf)),
            tx_buf: unwrap!(NonNull::new(tx_buf)),
            rx_buf_len: RX_SZ,
            tx_buf_len: TX_SZ,
        })
    }

    unsafe fn free(&self, buffer_token: NonNull<u8>) {
        unsafe {
            Pool::free(self, buffer_token.cast::<([u8; TX_SZ], [u8; RX_SZ])>());
        }
    }
}

impl<const N: usize, const TX_SZ: usize, const RX_SZ: usize> DynPool<TcpSocketBuffers>
    for TcpBuffers<N, TX_SZ, RX_SZ>
{
}

#[cfg(test)]
mod test {
    extern crate std;

    use embassy_net::StackStorage;

    use crate::sealed::SealedDynPool;

    use super::{Tcp, TcpBuffers, TcpError, TcpSocket};

    #[test]
    fn buffers_alloc_free() {
        let pool = TcpBuffers::<2, 8, 4>::new();

        let a = SealedDynPool::alloc(&pool).unwrap();
        let b = SealedDynPool::alloc(&pool).unwrap();
        assert!(SealedDynPool::alloc(&pool).is_none());

        assert_eq!(a.tx_buf_len, 8);
        assert_eq!(a.rx_buf_len, 4);

        // SAFETY: the pointers come from live allocations of the pool, with the given lengths
        unsafe {
            let a_tx = core::slice::from_raw_parts_mut(a.tx_buf.as_ptr(), a.tx_buf_len);
            let a_rx = core::slice::from_raw_parts_mut(a.rx_buf.as_ptr(), a.rx_buf_len);
            let b_tx = core::slice::from_raw_parts_mut(b.tx_buf.as_ptr(), b.tx_buf_len);
            let b_rx = core::slice::from_raw_parts_mut(b.rx_buf.as_ptr(), b.rx_buf_len);

            // All four buffers are live at the same time and must not overlap
            a_tx.fill(1);
            a_rx.fill(2);
            b_tx.fill(3);
            b_rx.fill(4);
            assert!(a_tx.iter().all(|v| *v == 1));
            assert!(a_rx.iter().all(|v| *v == 2));
            assert!(b_tx.iter().all(|v| *v == 3));
            assert!(b_rx.iter().all(|v| *v == 4));

            SealedDynPool::free(&pool, a.token);
        }

        // A freed slot is handed out again
        let c = SealedDynPool::alloc(&pool).unwrap();
        assert_eq!(c.token, a.token);
        assert!(SealedDynPool::alloc(&pool).is_none());

        // SAFETY: `b` and `c` are live allocations of the pool
        unsafe {
            SealedDynPool::free(&pool, b.token);
            SealedDynPool::free(&pool, c.token);
        }

        assert!(SealedDynPool::alloc(&pool).is_some());
    }

    #[test]
    fn socket_new_and_drop() {
        let mut storage = StackStorage::new();
        let mut driver = crate::test::DummyDriver;
        let (stack, _runner) = crate::test::stack(&mut storage, &mut driver);

        let pool = TcpBuffers::<1, 16, 16>::new();
        let tcp = Tcp::new(stack, &pool);

        let Ok(socket) = TcpSocket::new(tcp) else {
            panic!("socket creation failed");
        };

        // The only slot of the pool is taken by the socket
        assert!(TcpSocket::new(tcp).is_err());

        // Dropping the socket returns its buffers to the pool
        drop(socket);
        assert!(TcpSocket::new(tcp).is_ok());
    }

    /// A connection that the peer resets before `accept` gets to it is skipped, and
    /// `accept` returns the next one, with the address of its peer.
    #[cfg(all(feature = "medium-ethernet", feature = "proto-ipv4"))]
    #[test]
    fn accept_skips_a_connection_reset_before_it() {
        use core::net::SocketAddr;
        use core::pin::pin;

        use edge_nal::{TcpAccept as _, TcpBind as _, TcpConnect as _};

        use embassy_futures::join::join;
        use embassy_futures::select::{select3, Either3};
        use embassy_futures::{block_on, poll_once, yield_now};

        use crate::to_emb_socket;

        /// Lets the packets in flight reach the other stack.
        async fn settle() {
            for _ in 0..8 {
                yield_now().await;
            }
        }

        let (mut server_driver, mut client_driver) = crate::test::pipe();

        let mut server_storage = StackStorage::new();
        let (server_stack, mut server_runner) =
            crate::test::stack_on(&mut server_storage, &mut server_driver, 1);

        let mut client_storage = StackStorage::new();
        let (client_stack, mut client_runner) =
            crate::test::stack_on(&mut client_storage, &mut client_driver, 2);

        let server_buffers = TcpBuffers::<1, 256, 256>::new();
        let client_buffers = TcpBuffers::<2, 256, 256>::new();

        let server = Tcp::new(server_stack, &server_buffers);
        let client = Tcp::new(client_stack, &client_buffers);

        let local = SocketAddr::from(([10, 0, 0, 1], 80));

        let scenario = async {
            let acceptor = server.bind(local).await.unwrap();
            let mut accept = pin!(acceptor.accept());

            // The server listens
            assert!(poll_once(&mut accept).is_pending());

            // A client sends its SYN, which the listener queues, and drops its socket while
            // nothing polls `accept`
            let mut socket = TcpSocket::new(client).unwrap();
            socket
                .socket
                .start_connect(to_emb_socket(local).unwrap())
                .unwrap();
            settle().await;
            drop(socket);

            // `accept` takes the stale attempt, which the client resets, and waits for the
            // next connection...
            assert!(poll_once(&mut accept).is_pending());

            // ...and returns it, with the address of its peer
            // `accept` panics at once on an error, which `connect` would otherwise wait out
            let accepted = async { accept.await.unwrap() };
            let ((remote, _accepted), connected) = join(accepted, client.connect(local)).await;
            let connected = connected.unwrap();

            assert_eq!(Some(remote), connected.socket.local_addr().map(Into::into));
        };

        match block_on(select3(server_runner.run(), client_runner.run(), scenario)) {
            Either3::Third(()) => (),
            _ => unreachable!(),
        }
    }

    /// Counts the wakes of a future that the test polls by hand.
    struct WakeCount(std::sync::atomic::AtomicUsize);

    impl WakeCount {
        fn new() -> std::sync::Arc<Self> {
            std::sync::Arc::new(Self(std::sync::atomic::AtomicUsize::new(0)))
        }

        fn get(&self) -> usize {
            self.0.load(std::sync::atomic::Ordering::SeqCst)
        }
    }

    impl std::task::Wake for WakeCount {
        fn wake(self: std::sync::Arc<Self>) {
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    }

    /// When the task that waits on the listener drops its `accept`, the next task in
    /// `accept` is woken, and it accepts the next connection.
    #[cfg(all(feature = "medium-ethernet", feature = "proto-ipv4"))]
    #[test]
    fn accept_wakes_the_next_waiter_when_one_is_dropped() {
        use core::future::Future;
        use core::net::SocketAddr;
        use core::pin::pin;
        use core::task::{Context, Poll};
        use std::task::Waker;

        use edge_nal::{TcpAccept as _, TcpBind as _};

        use embassy_futures::select::{select3, Either3};
        use embassy_futures::{block_on, yield_now};

        use crate::to_emb_socket;

        let (mut server_driver, mut client_driver) = crate::test::pipe();

        let mut server_storage = StackStorage::new();
        let (server_stack, mut server_runner) =
            crate::test::stack_on(&mut server_storage, &mut server_driver, 1);

        let mut client_storage = StackStorage::new();
        let (client_stack, mut client_runner) =
            crate::test::stack_on(&mut client_storage, &mut client_driver, 2);

        let server_buffers = TcpBuffers::<2, 256, 256>::new();
        let client_buffers = TcpBuffers::<1, 256, 256>::new();

        let server = Tcp::new(server_stack, &server_buffers);
        let client = Tcp::new(client_stack, &client_buffers);

        let local = SocketAddr::from(([10, 0, 0, 1], 80));

        let scenario = async {
            let acceptor = server.bind(local).await.unwrap();

            let first_wakes = WakeCount::new();
            let first_waker = Waker::from(first_wakes.clone());
            let second_wakes = WakeCount::new();
            let second_waker = Waker::from(second_wakes.clone());

            let mut second = pin!(acceptor.accept());
            {
                // The first task waits on the listener, the second one behind it. The first
                // task is polled last, so it is the one whose waker the listener keeps.
                let mut first = pin!(acceptor.accept());
                let mut cx = Context::from_waker(&first_waker);
                assert!(first.as_mut().poll(&mut cx).is_pending());
                let mut cx = Context::from_waker(&second_waker);
                assert!(second.as_mut().poll(&mut cx).is_pending());
                let mut cx = Context::from_waker(&first_waker);
                assert!(first.as_mut().poll(&mut cx).is_pending());
            }

            // A client connects after the first task is gone
            let mut socket = TcpSocket::new(client).unwrap();
            socket
                .socket
                .start_connect(to_emb_socket(local).unwrap())
                .unwrap();

            // An executor polls the second task whenever it is woken
            let mut seen = 0;
            for _ in 0..100 {
                if second_wakes.get() != seen {
                    seen = second_wakes.get();
                    let mut cx = Context::from_waker(&second_waker);
                    if let Poll::Ready(accepted) = second.as_mut().poll(&mut cx) {
                        let (remote, _accepted) = accepted.unwrap();
                        assert_eq!(Some(remote), socket.socket.local_addr().map(Into::into));
                        assert_eq!(first_wakes.get(), 0);
                        return;
                    }
                }
                yield_now().await;
            }

            panic!("the second task did not accept the connection");
        };

        match block_on(select3(server_runner.run(), client_runner.run(), scenario)) {
            Either3::Third(()) => (),
            _ => unreachable!(),
        }
    }

    /// Tasks that wait in `accept` are not woken while no connection comes in, however
    /// many there are.
    #[test]
    fn accept_waiters_stay_asleep_without_traffic() {
        use core::future::Future;
        use core::net::SocketAddr;
        use core::task::{Context, Poll};
        use std::boxed::Box;
        use std::task::Waker;
        use std::vec::Vec;

        use edge_nal::{TcpAccept as _, TcpBind as _};

        // More than the 8 waiters that a fixed waker array would hold. `accept` takes a
        // socket before it waits, so this needs `XARXA_TCP_SOCKET_COUNT` of 9 or more,
        // which `.cargo/config.toml` sets.
        const WAITERS: usize = 9;

        let mut storage = StackStorage::new();
        let mut driver = crate::test::DummyDriver;
        let (stack, _runner) = crate::test::stack(&mut storage, &mut driver);

        let buffers = TcpBuffers::<WAITERS, 16, 16>::new();
        let server = Tcp::new(stack, &buffers);
        let local = SocketAddr::from(([10, 0, 0, 1], 80));
        let acceptor = embassy_futures::block_on(server.bind(local)).unwrap();

        let wakes: Vec<_> = (0..WAITERS).map(|_| WakeCount::new()).collect();
        let wakers: Vec<_> = wakes.iter().map(|w| Waker::from(w.clone())).collect();
        let mut waiters: Vec<_> = (0..WAITERS).map(|_| Box::pin(acceptor.accept())).collect();

        for (waiter, waker) in waiters.iter_mut().zip(&wakers) {
            let mut cx = Context::from_waker(waker);
            match waiter.as_mut().poll(&mut cx) {
                Poll::Pending => {}
                Poll::Ready(Err(TcpError::NoSockets)) => panic!(
                    "fewer than {} sockets: run cargo in the repo, for XARXA_TCP_SOCKET_COUNT",
                    WAITERS
                ),
                Poll::Ready(r) => panic!("accept returned {:?}", r.map(|(addr, _)| addr)),
            }
        }

        assert!(wakes.iter().all(|w| w.get() == 0));
    }
}
