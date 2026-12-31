//! The interface `io.github.Eggkeep.LoginScreen1` that the page *Login page* calls (ADR-0039).
//!
//! `GetState` says what is set and asks nobody. `SetEnabled`, `SetWallpaper` and `RemoveWallpaper` change the computer
//! for everybody, so polkit is asked first, about the caller's own bus connection; it then asks the person for an
//! administrator's password or PIN. Without a yes nothing is changed
//! (`without_a_yes_of_polkit_nothing_changes`).
//!
//! C4 component: `loginScreenApi`

pub mod polkit;

use std::fs::File;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use zbus::connection::Builder;
use zbus::message::Header;
use zbus::OwnedFd;
use zbus::{interface, Connection};

use crate::switch::{turn, Files};
use crate::wallpaper::{Refused, Store};
use polkit::{check, Answer};

/// The service's name on the system bus, and its interface.
pub const BUS_NAME: &str = "io.github.Eggkeep.LoginScreen1";
/// The object that is served.
pub const OBJECT_PATH: &str = "/io/github/Eggkeep/LoginScreen1";
/// The polkit action of every change.
pub const CHANGE_ACTION: &str = "io.github.Eggkeep.login-screen.change";

/// The errors of the interface. A caller matches the name; the text is fixed and names no file and no person.
#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "io.github.Eggkeep.LoginScreen1.Error")]
pub enum LoginError {
    /// An error of the bus connection itself.
    #[zbus(error)]
    ZBus(zbus::Error),
    /// polkit said no: a wrong password, or the rules of the computer.
    NotAuthorised(String),
    /// The person closed the window that asks for an administrator.
    Dismissed(String),
    /// polkit did not answer.
    Unavailable(String),
    /// The file is no PNG or JPEG picture.
    NotAPicture(String),
    /// The picture has more bytes than the service takes.
    TooLarge(String),
    /// The change was allowed and did not work.
    Failed(String),
}

impl From<Refused> for LoginError {
    fn from(refused: Refused) -> Self {
        match refused {
            Refused::NotAPicture => Self::NotAPicture("not a PNG or JPEG picture".into()),
            Refused::TooLarge => Self::TooLarge("the picture is larger than 20 MB".into()),
            Refused::Io(e) => {
                eprintln!("eggkeep-login-settings: the wallpaper: {e}");
                Self::Failed("the wallpaper could not be stored".into())
            }
        }
    }
}

/// When the last call ended and how many run, so that the service can end when nobody needs it.
#[derive(Clone, Debug)]
pub struct Activity(Arc<Mutex<(usize, Instant)>>);

impl Default for Activity {
    fn default() -> Self {
        Self(Arc::new(Mutex::new((0, Instant::now()))))
    }
}

impl Activity {
    /// Counts a call until the value it returns is dropped.
    fn call(&self) -> Running {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).0 += 1;
        Running(self.clone())
    }

    /// Whether no call runs and the last one ended at least `limit` ago
    /// (`a_call_that_waits_for_the_person_keeps_the_service`).
    #[must_use]
    pub fn idle_for(&self, limit: Duration) -> bool {
        let (running, last) = *self.0.lock().unwrap_or_else(PoisonError::into_inner);
        running == 0 && last.elapsed() >= limit
    }
}

/// One call that runs.
struct Running(Activity);

impl Drop for Running {
    fn drop(&mut self) {
        let mut state = self.0 .0.lock().unwrap_or_else(PoisonError::into_inner);
        state.0 -= 1;
        state.1 = Instant::now();
    }
}

/// The object served at [`OBJECT_PATH`].
struct LoginScreen {
    /// Where the wallpaper is kept.
    store: Store,
    /// The files that say which login screen is shown.
    files: Files,
    /// The calls that run.
    activity: Activity,
}

/// Asks polkit whether the caller of `header` may change the login screen.
async fn allowed(connection: &Connection, header: &Header<'_>) -> Result<(), LoginError> {
    let sender = header
        .sender()
        .ok_or_else(|| LoginError::NotAuthorised("no caller".into()))?;
    match check(connection, sender.as_str(), CHANGE_ACTION).await {
        Answer::Yes => Ok(()),
        Answer::No => Err(LoginError::NotAuthorised("not allowed".into())),
        Answer::Dismissed => Err(LoginError::Dismissed("the question was closed".into())),
        Answer::Unavailable => Err(LoginError::Unavailable("polkit did not answer".into())),
    }
}

#[interface(name = "io.github.Eggkeep.LoginScreen1")]
impl LoginScreen {
    /// Whether Eggkeep's login screen is on from the next start of the computer, and whether it has a wallpaper.
    fn get_state(&self) -> (bool, bool) {
        let _running = self.activity.call();
        (self.files.is_on(), self.store.is_set())
    }

    /// Turns Eggkeep's login screen on or off, from the next start of the computer.
    async fn set_enabled(
        &self,
        on: bool,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<(), LoginError> {
        let _running = self.activity.call();
        allowed(connection, &header).await?;
        match turn(connection, &self.files, on).await {
            Ok(true) => Ok(()),
            Ok(false) => Err(LoginError::Failed("the login screen did not change".into())),
            Err(e) => {
                eprintln!("eggkeep-login-settings: systemd: {e}");
                Err(LoginError::Failed("the login screen did not change".into()))
            }
        }
    }

    /// Makes the picture in the open file `picture` the wallpaper.
    async fn set_wallpaper(
        &self,
        picture: OwnedFd,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<(), LoginError> {
        let _running = self.activity.call();
        allowed(connection, &header).await?;
        let file = File::from(std::os::fd::OwnedFd::from(picture));
        Ok(self.store.set(file)?)
    }

    /// Takes the wallpaper away.
    async fn remove_wallpaper(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<(), LoginError> {
        let _running = self.activity.call();
        allowed(connection, &header).await?;
        Ok(self.store.remove().map_err(Refused::Io)?)
    }
}

/// Owns [`BUS_NAME`] on the bus of `builder` and serves the interface.
///
/// # Errors
///
/// Any error of the bus: the connection, or the name already owned.
pub async fn serve(
    builder: Builder<'_>,
    store: Store,
    files: Files,
    activity: Activity,
) -> zbus::Result<Connection> {
    let object = LoginScreen {
        store,
        files,
        activity,
    };
    builder
        .name(BUS_NAME)
        .serve_at(OBJECT_PATH, object)
        .build()
        .await
}

#[cfg(test)]
mod tests;
