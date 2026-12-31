//! The Agent Link: the QML plugin `io.github.Eggkeep.AgentLink` through which Eggkeep's
//! Plasma screens (the greeter, the part in KDE's lock screen) reach the Eggkeep Agent, because
//! QML cannot speak D-Bus itself (ADR-0028). It gives QML seven objects: `AgentLink`, that follows a
//! sign-in attempt and hands the shared Auth Prompt its state as JSON, `AgentSettings`, through
//! which the settings page reads and changes the caller's own settings (#322), `PasskeyRequest`, through
//! which the prompt window shows and answers a waiting passkey request (#646), `LoginPage`, through which the settings page
//! changes the login screen (ADR-0039), `Power`, through which the greeter restarts the computer and shuts it down
//! (#965), `Keyboard`, which says whether Caps Lock is on (#973) and which keyboard layout is in use (#974), and `Greetd`, through which
//! Eggkeep's greeter talks to greetd, the login service that runs PAM and starts the desktop
//! (ADR-0028, amendment of 2026-11-22).
//!
//! Written in Rust with cxx-qt. One module, `bridge`, is allowed `unsafe` code: it holds only the
//! cxx-qt bridge declaration, which cxx-qt expands into glue between Rust and C++ (invariant 4,
//! `scripts/ci/unsafe-allowlist.txt`). Everything else is under `deny(unsafe_code)`.
//!
//! C4 container: `plasma` ([workspace.dsl](https://github.com/Eggkeep/eggkeep-architecture/blob/main/workspace.dsl))
#![deny(unsafe_code)]

mod answers;
mod bridge;
mod fold;
mod greetd;
mod greeter;
mod keyboard;
mod link;
mod login;
mod pages;
mod passkey;
mod power;
mod sessions;
mod settings;
#[cfg(test)]
mod testbus;
