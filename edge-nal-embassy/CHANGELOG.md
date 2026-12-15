# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]
* Breaking: update to `embassy-net` on `xarxa` (git, not released yet); needs Rust 1.100
* Breaking: `Udp::new` takes only the stack, and `UdpBuffers` is gone: the UDP packets come from the stack's packet pool
* New `Tcp::bound_to` and `Udp::bound_to`, which bind the sockets to one interface of the stack
* `TcpAccept::accept` takes the connection attempts from a `TcpListener`, so a SYN waits until `accept` takes it
* Fix: tasks waiting in `accept` on one `TcpAccept` were stranded when the one registered with the listener was dropped, and woke each other in a loop when more than 8 waited; they now wait in line for the listener
* New dependencies `maitake-sync` and `embassy-sync`: the tasks in `accept` wait in a `maitake-sync` mutex, locked with the `NoopRawMutex` of `embassy-sync`. On targets without atomic CAS (for example `riscv32imc`, `thumbv6m` and ESP32-S2), enable the `critical-section` or `unsafe-assume-single-core` feature of `portable-atomic`
* Multicast groups are joined on the socket's interface, or on the one with the given IPv4 address, or on the only interface of the stack
* A received datagram longer than the buffer is reported with `UdpError::Truncated`

## [0.9.1] - 2026-11-28
* Fix: `TcpBuffers` and `UdpBuffers` handed out the buffers of a pool slot via references to the whole slot, aliasing each other - undefined behavior flagged by Miri; the buffers are now addressed via raw pointers projected from the slot
* Unit tests for the socket buffers pool, runnable under Miri (`cargo miri test -p edge-nal-embassy --all-features`); CI runs them under Miri
* New `slaac` feature, passed through to `embassy-net`
* Fix: `TcpAccept::accept` panicked when a connection closed (a reset, or the interface losing its address) before `accept` returned it; it now listens for the next connection (#112)
* Fix: `TcpAccept::accept` returned the local address instead of the peer's
* Fix: a peer that went quiet during the handshake held a socket that `accept` waits on for good; `accept` gives up on it after 10 s
* The connection-reset errors map to `ErrorKind::ConnectionReset`, and a connect timeout to `ErrorKind::TimedOut`

## [0.9.0] - 2026-06-25
* Breaking: new trait: `UdpSplitMulticast` which is now required on the socket provided by `UdpBind` and `UdpConnect`
* Update to `embassy-net` 0.9
* Remove the unused `heapless` dependency
* Raise MSRV to 1.91 to compile `smoltcp`

## [0.8.0] - 2026-01-01
* Update the `edge-nal` and `embedded-io-async` dependencies

## [0.7.0] - 2025-11-23
* Erase the const generics from the edge-nal-embassy types #78
* Make `Tcp`, `Udp` and `Dns` `Copy`
* Change the TX_SZ and RX_SZ defaults for UDP buffers to 1472 bytes which is a bit smaller yet enough if the overall Ethernet MTU is 1500 bytes (which it typically is; Ethernet MTU might be lower, but is rarely higher)

## [0.6.0] - 2025-05-29
* Optional `defmt` support via two new features (one has to specify one, or the other, or neither, but not both):
  * `log` - uses the `log` crate for all logging
  * `defmt` - uses the `defmt` crate for all logging, and implements `defmt::Format` for all library types that otherwise implement `Debug` and/or `Display`
* Updated to `embassy-net` 0.7
* Re-export all `embassy-net` features as `edge-nal-embassy` features; `all` feature that enables all features of `embassy-net`

## [0.5.0] - 2025-01-15
* Updated dependencies for compatibility with `embassy-time-driver` v0.2

## [0.4.1] - 2025-01-05
* Fix regression: ability to UDP/TCP bind to socket 0.0.0.0

## [0.4.0] - 2024-01-02
* Proper TCP socket shutdown; Generic TCP timeout utils; built-in HTTP server timeouts; update docu (#34)
* fix a typo (#44)
* Document the N generic for Udp as done for Tcp (#47)
* Update to embassy-net 0.5 (#50)

## [0.3.0] - 2024-09-10
* First release (with version 0.3.0 to align with the other `edge-net` crates)
