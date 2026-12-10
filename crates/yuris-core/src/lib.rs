//! Core of a YU-RIS engine reimplementation.
//!
//! This crate reads the files a player already owns: YPF archives, YBN
//! scripts and their command tables. It depends only on the standard library
//! and never touches windows, GPUs, audio devices or the file system layout of
//! a particular platform. Hosts supply those through traits.
//!
//! Nothing here contains game data. Tests use synthetic fixtures.

#![forbid(unsafe_code)]
// Malformed input becomes an error, never a panic. Tests may still unwrap.
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub mod math;
pub mod vm;
pub mod x87;
pub mod ybn;
pub mod ypf;
mod zlib;
