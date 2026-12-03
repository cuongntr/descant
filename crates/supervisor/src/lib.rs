//! Process groups, bounded writes, identity-checked kill and reaping of worker processes.
//!
//! The one crate allowed `unsafe`, for system calls; each block says why it is sound.
#![allow(unsafe_code)]
