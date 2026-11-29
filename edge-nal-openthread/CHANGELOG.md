# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]
* New: the TCP traits, with the `tcp` feature: `OtTcpStack`, `OtTcpAccept` and `OtTcpSocket`
* Errors report the `ErrorKind` of `openthread`'s `OtError`, e.g. `ConnectionRefused`, `ConnectionReset` and `TimedOut` for TCP; an IPv4 address is `Unsupported`

## [0.4.0] - 2026-11-28
* Update to openthread v0.5

## [0.3.0] - 2026-09-14
* Update to openthread v0.4

## [0.2.0] - 2026-08-20
* Update to openthread v0.3

## [0.1.0] - 2026-06-25
* Initial release
