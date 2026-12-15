# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]
* Fix: a panic when `receive` reports a datagram larger than the buffer; such datagrams are now dropped with a warning (#127)
* Fix: the client keeps waiting for its reply after a reply meant for another client, instead of sending its request again at once or using up a retry (#127)
* Fix the decoding of pad options, which do not have a length (#126)
* The client skips replies which fail to decode with a warning, like the server does, instead of returning the error (#126)
* Fix: the broadcast flag used the wrong bit of the `flags` field (#125)
* Fix the captive-portal URL option (114) being decoded as a `HostName` option (#124)
* The client requests the captive-portal URL option (114), which the edge-dhcp server sends only when requested (#124)

## [0.8.1] - 2026-11-28
* Unit tests for the packet codec, the options builders, `Settings`, and the client and server state machines
* Fix a wrong encoding of a sequence of more than one IP address (#102)

## [0.8.0] - 2026-06-25
* Breaking: update the `edge-nal` dependency
* Breaking: update the `rand_core` dependency to 0.10

## [0.7.0] - 2026-01-01
* Update the `edge-nal` and `edge-raw` dependencies
* Update the `rand_core` dependency

## [0.6.0] - 2025-05-29
* Optional `defmt` support via two new features (one has to specify one, or the other, or neither, but not both):
  * `log` - uses the `log` crate for all logging
  * `defmt` - uses the `defmt` crate for all logging, and implements `defmt::Format` for all library types that otherwise implement `Debug` and/or `Display`

## [0.5.0] - 2025-01-15
* Updated dependencies for compatibility with `embassy-time-driver` v0.2

## [0.4.0] - 2025-01-02
* Reduce logging level (#32)
* Support for Captive Portal URLs (#31)
* Option to erase the generics from the IO errors
* Make embassy-time optional

## [0.3.0] - 2024-09-10
* Migrated the client and the server to the `edge-nal` traits
* Migrated the server to only require `UdpSend` and `UdpReceive`, without the need to manipulate raw IP payloads anymore
* Raised MSRV to 1.77
