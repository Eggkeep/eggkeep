//! The service behind the page *Login page* in System Settings (ADR-0039).
//!
//! In plain words: the login screen belongs to everybody who uses the computer, and the settings page runs as one
//! person. So the page asks this service, and the service has polkit ask for an administrator before it changes
//! anything. It can turn Eggkeep's own login screen on and off, keep a wallpaper for it, and say what is set. It runs
//! under an account of its own, holds no secret and never looks into a picture.
//!
//! C4 container: `loginSettings`

#![forbid(unsafe_code)]

pub mod api;
pub mod switch;
pub mod wallpaper;
