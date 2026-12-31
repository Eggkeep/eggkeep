use super::*;
use crate::testbus::Daemon;
use futures_lite::future::block_on;
use std::io::Read;
use std::sync::{Arc, Mutex};
use zbus::connection::Builder;
use zbus::{interface, OwnedFd};

type Log = Arc<Mutex<Vec<String>>>;

#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "io.github.Eggkeep.LoginScreen1.Error")]
enum Refusal {
    #[zbus(error)]
    ZBus(zbus::Error),
    Dismissed(String),
    NotAPicture(String),
}

/// A stand-in for the service: on, without a wallpaper; closes its question for "off" and refuses an empty picture.
struct Service(Log);

#[interface(name = "io.github.Eggkeep.LoginScreen1")]
impl Service {
    fn get_state(&self) -> (bool, bool) {
        (true, false)
    }
    fn set_enabled(&self, on: bool) -> Result<(), Refusal> {
        self.0.lock().unwrap().push(format!("SetEnabled {on}"));
        if on {
            Ok(())
        } else {
            Err(Refusal::Dismissed("".into()))
        }
    }
    fn set_wallpaper(&self, picture: OwnedFd) -> Result<(), Refusal> {
        let mut text = String::new();
        File::from(std::os::fd::OwnedFd::from(picture))
            .read_to_string(&mut text)
            .unwrap();
        self.0.lock().unwrap().push(format!("SetWallpaper {text}"));
        if text.is_empty() {
            return Err(Refusal::NotAPicture("".into()));
        }
        Ok(())
    }
    fn remove_wallpaper(&self) {
        self.0.lock().unwrap().push("RemoveWallpaper".into());
    }
}

/// A stand-in for AccountsService.
struct Accounts;

#[interface(name = "org.freedesktop.Accounts")]
impl Accounts {
    fn find_user_by_id(&self, uid: i64) -> OwnedObjectPath {
        assert_eq!(uid, i64::from(my_uid()));
        OwnedObjectPath::try_from("/org/freedesktop/Accounts/User1").unwrap()
    }
}

/// A person there, with the picture `.1`.
struct User(Log, String);

#[interface(name = "org.freedesktop.Accounts.User")]
impl User {
    fn set_icon_file(&self, file: String) {
        self.0.lock().unwrap().push(format!("SetIconFile {file}"));
    }
    #[zbus(property)]
    fn icon_file(&self) -> String {
        self.1.clone()
    }
}

/// A bus with both stand-ins, a connection of the page, and what was called. The person's picture is `picture`.
fn world(picture: &str) -> (Connection, Log, Daemon, [Connection; 2]) {
    let daemon = Daemon::start();
    let log = Log::default();
    let bus = || Builder::address(daemon.address.as_str());
    let (page, others) = block_on(async {
        let service = bus().name(SERVICE).serve_at(OBJECT, Service(log.clone()));
        let accounts = bus()
            .name(ACCOUNTS)
            .serve_at("/org/freedesktop/Accounts", Accounts)
            .serve_at(
                "/org/freedesktop/Accounts/User1",
                User(log.clone(), picture.to_string()),
            );
        let others = [
            service.build().await.unwrap(),
            accounts.build().await.unwrap(),
        ];
        (bus().build().await.unwrap(), others)
    });
    (page, log, daemon, others)
}

#[test]
fn what_is_set_is_read_from_both_services() {
    let picture = tempfile::NamedTempFile::new().unwrap();
    let path = picture.path().to_str().unwrap();
    let (page, _log, _daemon, _others) = world(path);
    let there = State {
        installed: true,
        enabled: true,
        wallpaper: false,
        picture: path.to_string(),
    };
    assert_eq!(block_on(read(&page)), there);
}

#[test]
fn a_picture_that_is_not_there_is_none() {
    let there = tempfile::NamedTempFile::new().unwrap();
    let state = |picture: &str| State {
        picture: picture.to_string(),
        ..State::default()
    };
    let path = there.path().to_str().unwrap();
    assert_eq!(state(path).with_a_real_picture().picture, path);
    assert_eq!(state("/nowhere/.face").with_a_real_picture().picture, "");
}

#[test]
fn without_the_package_the_page_knows_that_nothing_is_there() {
    let daemon = Daemon::start();
    let page = block_on(Builder::address(daemon.address.as_str()).build()).unwrap();
    assert_eq!(block_on(read(&page)), State::default());
}

#[test]
fn a_picture_is_handed_over_as_an_open_file() {
    let (page, log, _daemon, _others) = world("");
    let dir = tempfile::TempDir::new().unwrap();
    let (good, empty) = (dir.path().join("a b.png"), dir.path().join("empty"));
    std::fs::write(&good, "pixels").unwrap();
    std::fs::write(&empty, "").unwrap();
    let mut results = Vec::new();
    for path in [good.clone(), empty, dir.path().join("none")] {
        results.push(match wallpaper_from(&path) {
            Ok(change) => block_on(make(&page, change)),
            Err(word) => word,
        });
    }
    results.push(block_on(make(&page, Change::NoWallpaper)));
    results.push(block_on(make(&page, Change::Picture(good.clone()))));
    results.push(block_on(make(&page, Change::Picture(PathBuf::new()))));
    assert_eq!(
        results,
        [
            "saved",
            "NotAPicture",
            "NotReadable",
            "saved",
            "saved",
            "saved"
        ]
    );
    let expected = [
        "SetWallpaper pixels".to_string(),
        "SetWallpaper ".to_string(),
        "RemoveWallpaper".to_string(),
        format!("SetIconFile {}", good.display()),
        "SetIconFile ".to_string(),
    ];
    assert_eq!(*log.lock().unwrap(), expected);
}

#[test]
fn an_error_is_told_by_its_name() {
    let (page, log, _daemon, _others) = world("");
    assert_eq!(block_on(make(&page, Change::Enabled(true))), "saved");
    assert_eq!(block_on(make(&page, Change::Enabled(false))), "cancelled");
    assert_eq!(
        *log.lock().unwrap(),
        ["SetEnabled true", "SetEnabled false"]
    );
}
