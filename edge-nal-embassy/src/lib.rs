#![no_std]
#![allow(async_fn_in_trait)]
#![warn(clippy::large_futures)]
#![allow(clippy::uninlined_format_args)]
#![allow(unknown_lints)]

#[cfg(feature = "tcp")]
use core::cell::{Cell, UnsafeCell};
#[cfg(feature = "tcp")]
use core::mem::MaybeUninit;
#[cfg(any(feature = "tcp", feature = "udp"))]
use core::net::{IpAddr, SocketAddr};
#[cfg(feature = "tcp")]
use core::ptr::NonNull;

#[cfg(any(feature = "tcp", feature = "udp"))]
use embassy_net::wire::{IpAddr as EmbIpAddr, ListenSocketAddr, SocketAddr as EmbSocketAddr};

#[cfg(feature = "dns")]
pub use dns::*;
#[cfg(feature = "tcp")]
pub use tcp::*;
#[cfg(feature = "udp")]
pub use udp::*;

#[cfg(feature = "tcp")]
use crate::sealed::SealedDynPool;

// This mod MUST go first, so that the others see its macros.
pub(crate) mod fmt;

#[cfg(feature = "dns")]
mod dns;
#[cfg(feature = "tcp")]
mod tcp;
#[cfg(feature = "udp")]
mod udp;

/// A const-generics-erased trait variant of `Pool`
///
/// Allows for types like `Tcp` and `TcpSocket` that do reference the pool to erase the
/// const-generics set on the Pool object type when used for TCP buffers.
///
/// To erase the type of the pool itself, these types use `&dyn DynPool<B>`
#[cfg(feature = "tcp")]
pub trait DynPool<B>: SealedDynPool<B> {}

#[cfg(feature = "tcp")]
impl<T, B> DynPool<B> for &T where T: DynPool<B> {}

#[cfg(feature = "tcp")]
mod sealed {
    use core::ptr::NonNull;

    /// The sealed trait variant of `DynPool`.
    pub trait SealedDynPool<B> {
        /// Allocate an object from the pool.
        ///
        /// Returns `None` if the pool is exhausted.
        fn alloc(&self) -> Option<B>;

        /// Free an object back to the pool.
        ///
        /// # Safety
        /// - `buffer_token` must be a pointer obtained from `alloc` that hasn't been freed yet.
        unsafe fn free(&self, buffer_token: NonNull<u8>);
    }

    impl<T, B> SealedDynPool<B> for &T
    where
        T: SealedDynPool<B>,
    {
        fn alloc(&self) -> Option<B> {
            (**self).alloc()
        }

        unsafe fn free(&self, buffer_token: NonNull<u8>) {
            (**self).free(buffer_token)
        }
    }
}

/// A simple fixed-size pool allocator for `T`.
#[cfg(feature = "tcp")]
pub struct Pool<T, const N: usize> {
    used: [Cell<bool>; N],
    data: [UnsafeCell<MaybeUninit<T>>; N],
}

#[cfg(feature = "tcp")]
impl<T, const N: usize> Pool<T, N> {
    #[allow(clippy::declare_interior_mutable_const)]
    const VALUE: Cell<bool> = Cell::new(false);
    #[allow(clippy::declare_interior_mutable_const)]
    const UNINIT: UnsafeCell<MaybeUninit<T>> = UnsafeCell::new(MaybeUninit::uninit());

    /// Create a new pool.
    pub const fn new() -> Self {
        Self {
            used: [Self::VALUE; N],
            data: [Self::UNINIT; N],
        }
    }
}

#[cfg(feature = "tcp")]
impl<T, const N: usize> Default for Pool<T, N> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(feature = "tcp")]
impl<T, const N: usize> Pool<T, N> {
    /// Allocate an object from the pool.
    ///
    /// # Returns
    /// - `Some(NonNull<T>)` if an object was successfully allocated.
    /// - `None` if the pool is exhausted.
    fn alloc(&self) -> Option<NonNull<T>> {
        for n in 0..N {
            // this can't race because Pool is not Sync.
            if !self.used[n].get() {
                self.used[n].set(true);
                let p = self.data[n].get() as *mut T;
                return Some(unsafe { NonNull::new_unchecked(p) });
            }
        }
        None
    }

    /// Free an object back to the pool.
    ///
    /// Safety: p must be a pointer obtained from `alloc` that hasn't been freed yet.
    ///
    /// # Arguments
    /// - `p`: A pointer to the object to free.
    unsafe fn free(&self, p: NonNull<T>) {
        let origin = self.data.as_ptr() as *mut T;
        let n = p.as_ptr().offset_from(origin);
        assert!(n >= 0);
        assert!((n as usize) < N);
        self.used[n as usize].set(false);
    }
}

/// Convert a standard library `SocketAddr`, if the stack supports its IP version.
#[cfg(any(feature = "tcp", feature = "udp"))]
pub(crate) fn to_emb_socket(socket: SocketAddr) -> Option<EmbSocketAddr> {
    Some(EmbSocketAddr::new(to_emb_addr(socket.ip())?, socket.port()))
}

/// Convert a standard library `SocketAddr` to the address to listen on. An unspecified IP
/// listens on every address.
#[cfg(any(feature = "tcp", feature = "udp"))]
pub(crate) fn to_emb_bind_socket(socket: SocketAddr) -> Option<ListenSocketAddr> {
    let addr = if socket.ip().is_unspecified() {
        None
    } else {
        Some(to_emb_addr(socket.ip())?)
    };

    Some(ListenSocketAddr {
        addr,
        port: socket.port(),
    })
}

/// Convert a standard library `IpAddr`, if the stack supports its version.
#[cfg(any(feature = "tcp", feature = "udp"))]
pub(crate) fn to_emb_addr(addr: IpAddr) -> Option<EmbIpAddr> {
    match addr {
        #[cfg(feature = "proto-ipv4")]
        IpAddr::V4(addr) => Some(addr.into()),
        #[cfg(feature = "proto-ipv6")]
        IpAddr::V6(addr) => Some(addr.into()),
        #[allow(unreachable_patterns)]
        _ => None,
    }
}

#[cfg(test)]
pub(crate) mod test {
    extern crate std;

    #[cfg(feature = "medium-ethernet")]
    use core::cell::RefCell;
    use core::task::Waker;

    use std::boxed::Box;
    #[cfg(feature = "medium-ethernet")]
    use std::{collections::VecDeque, rc::Rc, vec::Vec};

    use embassy_net::driver::{
        Capabilities, Driver, DriverBuf, HardwareAddress, LinkState, NotSupported, RxWanted,
    };
    use embassy_net::wire::{IpCidr, Ipv4Addr, Ipv4Cidr};
    use embassy_net::{Runner, Stack, StackStorage, StaticPool};

    #[cfg(feature = "tcp")]
    use super::Pool;

    /// A no-op `defmt` logger, so that the tests link when the `defmt` feature is enabled.
    #[cfg(feature = "defmt")]
    mod defmt_logger {
        #[defmt::global_logger]
        struct Logger;

        unsafe impl defmt::Logger for Logger {
            fn acquire() {}
            unsafe fn flush() {}
            unsafe fn release() {}
            unsafe fn write(_bytes: &[u8]) {}
        }

        #[defmt::panic_handler]
        fn panic() -> ! {
            core::panic!("defmt panic")
        }

        defmt::timestamp!("{=u64:us}", 0);
    }

    /// A network driver that never sends or receives anything.
    ///
    /// Used to construct a `Stack` for the socket tests, which only exercise
    /// the socket buffers management and never actually communicate.
    pub(crate) struct DummyDriver;

    impl Driver for DummyDriver {
        fn capabilities(&self) -> Capabilities {
            Capabilities::default()
        }

        fn hardware_address(&self) -> HardwareAddress {
            HardwareAddress::Ethernet([2, 0, 0, 0, 0, 1])
        }

        fn link_state(&mut self) -> LinkState {
            LinkState::Down
        }

        fn register_waker(&mut self, _waker: &Waker) -> Result<(), NotSupported> {
            Ok(())
        }

        fn rx_wanted(&mut self) -> RxWanted {
            RxWanted::default()
        }

        fn rx_give(&mut self, _buf: DriverBuf) {}

        fn receive(&mut self) -> Option<DriverBuf> {
            None
        }

        fn can_transmit(&mut self) -> bool {
            false
        }

        fn transmit(&mut self, buf: DriverBuf) -> Result<(), DriverBuf> {
            Err(buf)
        }
    }

    /// One end of an in-memory Ethernet link between two stacks: what one end sends, the
    /// other receives.
    ///
    /// Used by the tests that need two stacks to actually communicate. Nothing is woken
    /// when a packet arrives, so the stacks' runners must be busy-polled, as
    /// `embassy_futures::block_on` does.
    #[cfg(feature = "medium-ethernet")]
    pub(crate) struct PipeDriver {
        mac: [u8; 6],
        tx: Rc<RefCell<VecDeque<Vec<u8>>>>,
        rx: Rc<RefCell<VecDeque<Vec<u8>>>>,
        /// The buffer the stack gave to receive the next packet into.
        rx_buf: Option<DriverBuf>,
    }

    #[cfg(feature = "medium-ethernet")]
    impl Driver for PipeDriver {
        fn capabilities(&self) -> Capabilities {
            Capabilities::default()
        }

        fn hardware_address(&self) -> HardwareAddress {
            HardwareAddress::Ethernet(self.mac)
        }

        fn register_waker(&mut self, _waker: &Waker) -> Result<(), NotSupported> {
            Ok(())
        }

        fn rx_wanted(&mut self) -> RxWanted {
            let starved = self.rx_buf.is_none();

            RxWanted {
                count: starved as usize,
                starved,
            }
        }

        fn rx_give(&mut self, buf: DriverBuf) {
            self.rx_buf = Some(buf);
        }

        fn receive(&mut self) -> Option<DriverBuf> {
            let buf = self.rx_buf.as_mut()?;
            let packet = self.rx.borrow_mut().pop_front()?;

            buf.set_len(packet.len());
            buf.copy_from_slice(&packet);

            self.rx_buf.take()
        }

        fn can_transmit(&mut self) -> bool {
            true
        }

        fn transmit(&mut self, buf: DriverBuf) -> Result<(), DriverBuf> {
            self.tx.borrow_mut().push_back(buf.to_vec());

            Ok(())
        }
    }

    /// The two ends of an in-memory Ethernet link.
    #[cfg(feature = "medium-ethernet")]
    pub(crate) fn pipe() -> (PipeDriver, PipeDriver) {
        let a = Rc::new(RefCell::new(VecDeque::new()));
        let b = Rc::new(RefCell::new(VecDeque::new()));

        (
            PipeDriver {
                mac: [2, 0, 0, 0, 0, 1],
                tx: a.clone(),
                rx: b.clone(),
                rx_buf: None,
            },
            PipeDriver {
                mac: [2, 0, 0, 0, 0, 2],
                tx: b,
                rx: a,
                rx_buf: None,
            },
        )
    }

    /// Create a `Stack` backed by `DummyDriver`, for the socket tests.
    pub(crate) fn stack<'d>(
        storage: &'d mut StackStorage<'d>,
        driver: &'d mut DummyDriver,
    ) -> (Stack<'d>, Runner<'d>) {
        stack_on(storage, driver, 1)
    }

    /// Create a `Stack` with one interface on `driver`, with the address 10.0.0.`host`/24.
    pub(crate) fn stack_on<'d>(
        storage: &'d mut StackStorage<'d>,
        driver: &'d mut dyn Driver,
        host: u8,
    ) -> (Stack<'d>, Runner<'d>) {
        let pool = Box::leak(Box::new(StaticPool::<1514, 16>::new()));
        let (stack, runner) = Stack::new(storage, pool, 0);

        let iface = stack.add_iface_borrowed(driver).unwrap();
        iface
            .set_ip_addrs([IpCidr::V4(Ipv4Cidr::new(Ipv4Addr::new(10, 0, 0, host), 24))])
            .unwrap();

        (stack, runner)
    }

    #[cfg(feature = "tcp")]
    #[test]
    fn pool_alloc_free() {
        let pool = Pool::<u32, 2>::new();

        let a = pool.alloc().unwrap();
        let b = pool.alloc().unwrap();
        assert!(pool.alloc().is_none());
        assert_ne!(a, b);

        // SAFETY: both slots are allocated and nothing else references them
        unsafe {
            a.as_ptr().write(1);
            b.as_ptr().write(2);
            assert_eq!(a.as_ptr().read(), 1);
            assert_eq!(b.as_ptr().read(), 2);

            pool.free(a);
        }

        // A freed slot is handed out again, with the other slot still allocated
        let c = pool.alloc().unwrap();
        assert_eq!(c, a);
        assert!(pool.alloc().is_none());

        // SAFETY: `b` and `c` are allocated
        unsafe {
            assert_eq!(b.as_ptr().read(), 2);

            pool.free(b);
            pool.free(c);
        }

        assert!(pool.alloc().is_some());
        assert!(pool.alloc().is_some());
        assert!(pool.alloc().is_none());
    }
}
