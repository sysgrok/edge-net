# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]
* Update to `embassy-sync` 0.9
* Breaking: `ws::upgrade_request_headers` leaves out `Content-Length: 0`, which some servers refuse, for example Python `websockets` before 16.0; `UPGRADE_REQUEST_HEADERS_LEN` is 6 (#121)
* Fix: a GET, HEAD, DELETE, OPTIONS, TRACE or CONNECT request without body headers, including a WebSocket upgrade request, is sent without a body and without body headers; the client sent it chunked. A body for such a request needs a `Content-Length` or `Transfer-Encoding` header
* Fix: the docs of `Server::run` claimed a default keep-alive timeout of 50 seconds; there is none. The server examples now close idle connections and time out reads and writes, so that a peer which is gone does not keep a handler task busy (#38)
* Fix: headers with an empty name, such as the entries `ws::upgrade_request_headers` returns for a missing `Host` or `Origin`, are no longer sent as `: ` lines

## [0.9.0] - 2026-11-28
* Fix: the HTTP server and client abort a connection whose close fails, for example on a timeout, so that the peer gets a reset instead of a connection that is never closed
* Unit tests for `Method`, `Headers`, the connection and body type resolution, the WebSocket upgrade helpers, and the request/response header and body I/O
* Fix: reduce the memory taken by the HTTP server by 2x (#105)
* Breaking: fix a panic on an invalid `Content-Length` header; `BodyType::from_header(s)` and `Headers::content_len` now return a `Result` (#109)
* Fix: the HTTP server builds its tasks in place rather than on the stack first, so it takes less stack
* Fix: `io::server::Connection` and `io::client::Connection` no longer expect a body after a response to HEAD, or a 1xx, 204 or 304 response; writing a body to such a response fails with `TooLongBody`; the client rejects interim 1xx responses, which it did not handle before (#111)
* Fix: HEAD, 1xx, 204 and 304 responses are sent and read without a body; the client skips interim 1xx responses (#111)
* Breaking: the server rejects interim 1xx responses, and body headers in 1xx and 204 responses (#111)
* Breaking: `ws::upgrade_response_headers` no longer returns `Content-Length: 0` (#111)

## [0.8.0] - 2026-06-25
* Breaking: update the `edge-nal` dependency
* Update the `embassy-sync` dependency to 0.8
* Remove the unused `embassy-time` dependency

## [0.7.0] - 2026-01-01
* Update the `embedded-io-async` and `edge-nal` dependencies
* Remove the `embedded-svc` feature

## [0.6.1] - 2025-08-28
* Updated the internal call to `embassy_futures::select_slice` which changed in `embassy-futures` V0.1.2 due to a soundness fix

## [0.6.0] - 2025-05-29
* Optional `defmt` support via two new features (one has to specify one, or the other, or neither, but not both):
  * `log` - uses the `log` crate for all logging
  * `defmt` - uses the `defmt` crate for all logging, and implements `defmt::Format` for all library types that otherwise implement `Debug` and/or `Display`

## [0.5.1] - 2025-02-02
* Fix multiple websocket-related connection issues (#58)

## [0.5.0] - 2025-01-15
* Updated dependencies for compatibility with `embassy-time-driver` v0.2

## [0.4.0] - 2025-01-02
* Connection type support (#33)
* Proper TCP socket shutdown; Generic TCP timeout utils; built-in HTTP server timeouts; update docu (#34)
* Always send a SP after status code, even if no reason is given (#36)
* edge-http: make fields in {Req,Resp}Headers non-optional (#37)
* Combine Handler and TaskHandler; eradicate all explicit timeouts, now that both TcpAccept and Handler are implemented for WithTimeout
* Fix memory consumption when using a handler with a timeout
* (edge-http) Server non-static handler (#40)
* Option to erase the generics from the IO errors
* HTTP client: Close method for connections

## [0.3.0] - 2024-09-10
* Migrated the client and the server to the `edge-nal` traits
* Fixed a nasty bug where when multiple HTTP requests were carried over a single TCP connection, in certain cases the server was "eating" into the data of the next HTTP request
* #20 - Removed a misleading warning log "Connection(IncompleteHeaders)"

## [0.2.1] - 2024-02-01
* Fixed a wrong header name which caused WS client socket upgrade to fail

## [0.2.0] - 2024-02-01
* Remove unnecessary lifetimes when implementing the `embedded-svc` traits
* Server: new trait, `TaskHandler` which has an extra `task_id` parameter of type `usize`. This allows the request handling code to take advantage of the fact that - since the number of handlers when running a `Server` instance is fixed - it can store data related to handlers in a simple static array of the same size as the number of handlers that the server is running
* Breaking change: structures `Server` and `ServerBuffers` united, because `Server` was actually stateless. Turbofish syntax for specifying max number of HTTP headers and queue size is no longer necessary
* Breaking change: introduce an optional timeout for HTTP server connections and for the server itself
* Breaking change: remove the `const W: usize` parameter from the `Server` struct, as the accept queue is no longer necessary (using an async mutex now internally)
* Fix a bug where the Websockets' `Sec-Key-Accept` header was computed incorrectly
* Implement `Sec-Key-Accept` header validation in the HTTP client
* Breaking change: `UpgradeError::SecKeyTooLong` removed as it is no longer used
