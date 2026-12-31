//! The Rust behind the `LoginPage` QML object, through which the page *Login page* in System Settings changes the login
//! screen (ADR-0039).
//!
//! The login screen belongs to everybody who uses the computer, so the page asks the service
//! `io.github.Eggkeep.LoginScreen1`, which has polkit ask for an administrator. `refresh()` reads what is set,
//! `setEnabled(on)` turns Eggkeep's login screen on or off from the next start, `setWallpaper(file)` hands a picture over
//! as an open file, opened here with the person's own rights, and `removeWallpaper()` takes it away.
//!
//! The person's own picture is not Eggkeep's: `setPicture(file)` and `removePicture()` go to AccountsService, Ubuntu's
//! service for what the desktop knows about a person, as KDE's page *Users* does. It takes one megabyte at most, so the
//! page draws a small copy into `pictureCopy` first.
//!
//! `result` says how the last change went: empty, `saving`, `saved`, `cancelled`, or the name of the error. Every call
//! runs on a thread of its own, and nothing here starts a program (ADR-0026).
//!
//! C4 component: `agentLink` ([workspace.dsl](https://github.com/Eggkeep/eggkeep-architecture/blob/main/workspace.dsl))

use core::pin::Pin;
use std::fs::File;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QString, QUrl};
use zbus::{Connection, Fd, Message, OwnedObjectPath};

use crate::bridge::qobject::LoginPage;

/// The service's name on the system bus, which is also its interface (`BUS_NAME` in `crates/eggkeep-login-settings`).
const SERVICE: &str = "io.github.Eggkeep.LoginScreen1";
/// Its object.
const OBJECT: &str = "/io/github/Eggkeep/LoginScreen1";
/// AccountsService.
const ACCOUNTS: &str = "org.freedesktop.Accounts";

/// The Rust side of `LoginPage`.
#[derive(Default)]
pub struct LoginPageRust {
    /// Whether the service answered: the package of the login screen is installed.
    pub(crate) installed: bool,
    /// Whether `refresh()` has had an answer yet.
    pub(crate) known: bool,
    /// Whether Eggkeep's login screen is shown from the next start of the computer.
    pub(crate) enabled: bool,
    /// Whether it has a wallpaper.
    pub(crate) wallpaper: bool,
    /// The path of the person's picture, or empty.
    pub(crate) picture: QString,
    /// Where the page puts the small copy of a picture before `setPicture`.
    pub(crate) picture_copy: QString,
    /// Grows with each answer, so that the page loads a picture again whose name stays the same.
    pub(crate) version: i32,
    /// How the last change went.
    pub(crate) result: QString,
}

/// What is set now.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct State {
    /// See [`LoginPageRust::installed`].
    installed: bool,
    /// See [`LoginPageRust::enabled`].
    enabled: bool,
    /// See [`LoginPageRust::wallpaper`].
    wallpaper: bool,
    /// See [`LoginPageRust::picture`].
    picture: String,
}

/// One change that the person asked for.
enum Change {
    /// Eggkeep's login screen on or off.
    Enabled(bool),
    /// This open file becomes the wallpaper.
    Wallpaper(File),
    /// No wallpaper.
    NoWallpaper,
    /// This file becomes the person's picture; an empty path takes it away.
    Picture(PathBuf),
}

/// Calls `member` of the service.
async fn call<B>(connection: &Connection, member: &str, body: &B) -> zbus::Result<Message>
where
    B: serde::Serialize + zbus::zvariant::DynamicType,
{
    connection
        .call_method(Some(SERVICE), OBJECT, Some(SERVICE), member, body)
        .await
}

/// The uid of the person this program runs as.
fn my_uid() -> u32 {
    std::fs::metadata("/proc/self").map_or(u32::MAX, |own| own.uid())
}

/// AccountsService's object for the person this program runs as.
async fn account(connection: &Connection) -> zbus::Result<OwnedObjectPath> {
    let uid = i64::from(my_uid());
    connection
        .call_method(
            Some(ACCOUNTS),
            "/org/freedesktop/Accounts",
            Some(ACCOUNTS),
            "FindUserById",
            &(uid,),
        )
        .await?
        .body()
        .deserialize()
}

/// Reads what is set (`what_is_set_is_read_from_both_services`).
async fn read(connection: &Connection) -> State {
    let mut state = State::default();
    if let Ok(reply) = call(connection, "GetState", &()).await {
        if let Ok((enabled, wallpaper)) = reply.body().deserialize::<(bool, bool)>() {
            state.installed = true;
            state.enabled = enabled;
            state.wallpaper = wallpaper;
        }
    }
    if let Ok(path) = account(connection).await {
        let proxy =
            zbus::Proxy::new(connection, ACCOUNTS, path, "org.freedesktop.Accounts.User").await;
        if let Ok(proxy) = proxy {
            state.picture = proxy.get_property("IconFile").await.unwrap_or_default();
        }
    }
    state
}

impl State {
    /// Without a picture whose file is not there: AccountsService names one in the home directory also when there is
    /// none (`a_picture_that_is_not_there_is_none`).
    fn with_a_real_picture(mut self) -> Self {
        if !Path::new(&self.picture).is_file() {
            self.picture.clear();
        }
        self
    }
}

/// The word for `result` of a call that failed (`an_error_is_told_by_its_name`).
fn word(error: &zbus::Error) -> String {
    match error {
        zbus::Error::MethodError(name, ..) => match name.rsplit('.').next().unwrap_or_default() {
            "Dismissed" => "cancelled".to_string(),
            last => last.to_string(),
        },
        _ => "Failed".to_string(),
    }
}

/// The change that makes the file at `path` the wallpaper, or the word for `result` when this person may not read it
/// (`a_picture_is_handed_over_as_an_open_file`).
fn wallpaper_from(path: &Path) -> Result<Change, String> {
    File::open(path)
        .map(Change::Wallpaper)
        .map_err(|_| "NotReadable".to_string())
}

/// Makes `change` and returns the word for `result`.
async fn make(connection: &Connection, change: Change) -> String {
    let made = match change {
        Change::Enabled(on) => call(connection, "SetEnabled", &(on,)).await,
        Change::NoWallpaper => call(connection, "RemoveWallpaper", &()).await,
        Change::Wallpaper(file) => call(connection, "SetWallpaper", &(Fd::from(&file),)).await,
        Change::Picture(path) => match account(connection).await {
            Ok(user) => {
                let path = path.to_string_lossy().into_owned();
                connection
                    .call_method(
                        Some(ACCOUNTS),
                        user,
                        Some("org.freedesktop.Accounts.User"),
                        "SetIconFile",
                        &(path,),
                    )
                    .await
            }
            Err(e) => Err(e),
        },
    };
    match made {
        Ok(_) => "saved".to_string(),
        Err(e) => word(&e),
    }
}

/// The file for the small copy of the person's picture, in their own cache folder.
fn copy_path() -> Option<PathBuf> {
    let cache = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from);
    let cache = cache.filter(|p| p.is_absolute());
    let cache = cache.or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".cache")))?;
    let _ = std::fs::create_dir_all(&cache);
    Some(cache.join("eggkeep-picture.png"))
}

/// The path of a file's address.
fn path_of(file: &QUrl) -> PathBuf {
    file.to_local_file()
        .map(|f| PathBuf::from(f.to_string()))
        .unwrap_or_default()
}

impl LoginPage {
    /// Reads what is set now.
    pub fn refresh(self: Pin<&mut Self>) {
        self.run(false, || None);
    }

    /// Turns Eggkeep's login screen on or off, from the next start of the computer.
    pub fn change_enabled(self: Pin<&mut Self>, on: bool) {
        self.run(true, move || Some(Ok(Change::Enabled(on))));
    }

    /// Makes `file` the wallpaper.
    pub fn change_wallpaper(self: Pin<&mut Self>, file: &QUrl) {
        let path = path_of(file);
        self.run(true, move || Some(wallpaper_from(&path)));
    }

    /// Takes the wallpaper away.
    pub fn remove_wallpaper(self: Pin<&mut Self>) {
        self.run(true, || Some(Ok(Change::NoWallpaper)));
    }

    /// Makes the small copy at `pictureCopy` the person's picture.
    pub fn take_picture_copy(self: Pin<&mut Self>) {
        let path = PathBuf::from(self.rust().picture_copy.to_string());
        self.run(true, move || Some(Ok(Change::Picture(path))));
    }

    /// Takes the person's picture away.
    pub fn remove_picture(self: Pin<&mut Self>) {
        self.run(true, || Some(Ok(Change::Picture(PathBuf::new()))));
    }

    /// On a thread of its own: gets the change from `prepare`, which may look at files, makes it, and then reads what is
    /// set. `changes` says whether there will be one; then nothing happens while another change runs.
    fn run(
        mut self: Pin<&mut Self>,
        changes: bool,
        prepare: impl FnOnce() -> Option<Result<Change, String>> + Send + 'static,
    ) {
        if changes {
            if self.rust().result.to_string() == "saving" {
                return;
            }
            self.as_mut().set_result(QString::from("saving"));
        }
        if self.rust().picture_copy.is_empty() {
            if let Some(path) = copy_path() {
                let path = path.to_string_lossy().into_owned();
                self.as_mut().set_picture_copy(QString::from(&path));
            }
        }
        let qt_thread = self.qt_thread();
        std::thread::spawn(move || {
            let change = prepare();
            let (state, result) = futures_lite::future::block_on(async {
                let Ok(connection) = Connection::system().await else {
                    return (State::default(), change.map(|_| "Failed".to_string()));
                };
                let result = match change {
                    Some(Ok(change)) => Some(make(&connection, change).await),
                    Some(Err(word)) => Some(word),
                    None => None,
                };
                (read(&connection).await, result)
            });
            let state = state.with_a_real_picture();
            let _ = qt_thread.queue(move |mut object| {
                object.as_mut().set_installed(state.installed);
                object.as_mut().set_enabled(state.enabled);
                object.as_mut().set_wallpaper(state.wallpaper);
                object.as_mut().set_picture(QString::from(&state.picture));
                let next = object.rust().version.wrapping_add(1);
                object.as_mut().set_version(next);
                object.as_mut().set_known(true);
                if let Some(result) = result {
                    object.as_mut().set_result(QString::from(&result));
                }
            });
        });
    }
}

#[cfg(test)]
mod tests;
