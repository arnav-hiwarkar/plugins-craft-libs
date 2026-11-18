#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

//! The cloud controls every Craft frontend shares: the share dialog, the account menu, the
//! presence bar, the overflow and split menus, and the Open and Save pages against cloud storage.
//! `craft_ui` re-exports them under its `share` and `cloud` features.

#[cfg(feature = "share")]
pub mod account;
mod buttons;
#[cfg(feature = "cloud")]
pub mod cloud;
pub mod menu;
pub mod presence;
#[cfg(feature = "share")]
pub mod share;
