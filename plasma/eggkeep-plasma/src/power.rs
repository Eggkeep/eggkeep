//! The Rust behind the `Power` QML object, through which Eggkeep's login screen restarts the computer and shuts it down
//! (#965).
//!
//! systemd-logind, the service that knows the sessions, does both, and polkit decides whether the caller may.
//! `refresh()` asks logind whether it would, and sets `canRestart` and `canShutDown`; only a plain "yes" counts, because
//! the login screen could not show polkit's question for a password. `restart()` and `shutDown()` ask for it, and
//! `failed` says that the last one was refused. Every call runs on a thread of its own, and nothing here starts a program
//! (ADR-0026).
//!
//! C4 component: `agentLink` ([workspace.dsl](https://github.com/Eggkeep/eggkeep-architecture/blob/main/workspace.dsl))

use core::pin::Pin;

use cxx_qt::Threading;
use zbus::Connection;

use crate::bridge::qobject::Power;

/// logind's name on the system bus.
const LOGIND: &str = "org.freedesktop.login1";
/// Its object.
const OBJECT: &str = "/org/freedesktop/login1";
/// The interface that restarts and shuts down.
const MANAGER: &str = "org.freedesktop.login1.Manager";

/// The Rust side of `Power`.
#[derive(Default)]
pub struct PowerRust {
    /// Whether the computer may be restarted from here.
    pub(crate) can_restart: bool,
    /// Whether it may be shut down from here.
    pub(crate) can_shut_down: bool,
    /// Whether the last restart or shutdown was refused, or logind did not answer.
    pub(crate) failed: bool,
}

/// What logind would do for this program.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Offered {
    /// See [`PowerRust::can_restart`].
    restart: bool,
    /// See [`PowerRust::can_shut_down`].
    shut_down: bool,
}

/// What the person wants.
#[derive(Clone, Copy, Debug)]
enum Wish {
    /// The computer starts again.
    Restart,
    /// The computer switches off.
    ShutDown,
}

/// Whether logind answers the question `member` with "yes" (`only_yes_offers_a_restart_or_a_shutdown`).
async fn yes(connection: &Connection, member: &str) -> bool {
    let reply = connection
        .call_method(Some(LOGIND), OBJECT, Some(MANAGER), member, &())
        .await;
    reply.is_ok_and(|reply| reply.body().deserialize::<&str>() == Ok("yes"))
}

/// Asks logind what it would do. What is not known is not offered (`without_logind_nothing_is_offered`).
async fn read(connection: &Connection) -> Offered {
    Offered {
        restart: yes(connection, "CanReboot").await,
        shut_down: yes(connection, "CanPowerOff").await,
    }
}

/// Asks logind for `wish` and returns whether it agreed. The `false` tells polkit not to ask the person for a password
/// (`logind_is_asked_without_a_question_to_the_person`).
async fn ask(connection: &Connection, wish: Wish) -> bool {
    let member = match wish {
        Wish::Restart => "Reboot",
        Wish::ShutDown => "PowerOff",
    };
    connection
        .call_method(Some(LOGIND), OBJECT, Some(MANAGER), member, &(false,))
        .await
        .is_ok()
}

impl Power {
    /// Asks whether the computer may be restarted and shut down from here.
    pub fn refresh(self: Pin<&mut Self>) {
        let qt_thread = self.qt_thread();
        std::thread::spawn(move || {
            let offered = futures_lite::future::block_on(async {
                match Connection::system().await {
                    Ok(connection) => read(&connection).await,
                    Err(_) => Offered::default(),
                }
            });
            let _ = qt_thread.queue(move |mut object| {
                object.as_mut().set_can_restart(offered.restart);
                object.as_mut().set_can_shut_down(offered.shut_down);
            });
        });
    }

    /// Restarts the computer.
    pub fn restart(self: Pin<&mut Self>) {
        self.run(Wish::Restart);
    }

    /// Shuts the computer down.
    pub fn shut_down(self: Pin<&mut Self>) {
        self.run(Wish::ShutDown);
    }

    /// Asks for `wish` on a thread of its own.
    fn run(mut self: Pin<&mut Self>, wish: Wish) {
        self.as_mut().set_failed(false);
        let qt_thread = self.qt_thread();
        std::thread::spawn(move || {
            let agreed = futures_lite::future::block_on(async {
                match Connection::system().await {
                    Ok(connection) => ask(&connection, wish).await,
                    Err(_) => false,
                }
            });
            let _ = qt_thread.queue(move |object| object.set_failed(!agreed));
        });
    }
}

#[cfg(test)]
mod tests;
