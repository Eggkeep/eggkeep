//! Tests of the lockout file on temporary directories.

use super::*;
use crate::pinlock::{EarlyEnd, Pause};
use tempfile::TempDir;

/// A directory with a file name in it and the uid that owns the directory.
fn setup() -> (TempDir, PinLockFile) {
    let tmp = crate::private_tempdir();
    let uid = fs::metadata(tmp.path()).unwrap().uid();
    let file = PinLockFile::new(tmp.path().join("pinlock.toml"), uid);
    (tmp, file)
}

/// A counter with three attempts and a lockout of 60 s, never above an hour.
fn counter() -> PinLock {
    PinLock::new(3, 60, 3600)
}

/// Loads with the settings of `counter`.
fn load(file: &PinLockFile) -> Result<PinLock, PinLockError> {
    file.load(3, 60, 3600, 0)
}

#[test]
fn saved_records_are_read_back_after_a_restart() {
    let (_tmp, file) = setup();
    let mut lock = counter();
    for _ in 0..3 {
        lock.record_failure(1000, 10_000);
    }
    lock.record_failure(1001, 10_000);
    file.save(&lock).unwrap();

    // A restart: a new counter built only from the file.
    let restarted = load(&file).unwrap();
    assert_eq!(restarted.records(), lock.records());
    assert_eq!(
        restarted.check(1000, 10_030),
        Err(PinLockError::Locked {
            retry_after_secs: 30
        })
    );
    assert_eq!(restarted.check(1000, 10_061), Ok(()));
    // The other user's single failure was kept, and does not lock.
    assert_eq!(restarted.check(1001, 10_030), Ok(()));
}

#[test]
fn a_restart_does_not_give_the_early_end_back() {
    let (_tmp, file) = setup();
    let mut lock = counter();
    for _ in 0..3 {
        lock.record_failure(1000, 10_000);
    }
    assert_eq!(lock.end_early(1000, 10_010, true), EarlyEnd::Possible);
    for _ in 0..3 {
        lock.record_failure(1000, 10_020);
    }
    file.save(&lock).unwrap();
    let mut restarted = load(&file).unwrap();
    assert_eq!(restarted.end_early(1000, 10_030, true), EarlyEnd::UsedUp);
}

#[test]
fn a_lockout_file_from_before_the_early_end_is_trusted() {
    let (_tmp, file) = setup();
    let old = "[[record]]\nuid = 1000\nfailures = 0\nlockouts = 1\nlocked_until = 10060\n";
    write_new_file(&file.path, old.as_bytes()).unwrap();
    let lock = load(&file).unwrap();
    assert_eq!(lock.early_end(1000, 10_000, true), EarlyEnd::Possible);
    // And a person who never used the early end has a file that an older Agent reads.
    file.save(&lock).unwrap();
    assert_eq!(fs::read_to_string(&file.path).unwrap(), old);
}

#[test]
fn a_missing_file_is_a_fresh_counter() {
    let (_tmp, file) = setup();
    let lock = load(&file).unwrap();
    assert!(lock.records().is_empty());
}

#[test]
fn a_correct_pin_removes_the_record_from_the_file() {
    let (_tmp, file) = setup();
    let mut lock = counter();
    lock.record_failure(1000, 10_000);
    file.save(&lock).unwrap();
    lock.record_pin_success(1000);
    file.save(&lock).unwrap();
    assert!(load(&file).unwrap().records().is_empty());
}

#[test]
fn a_file_that_cannot_be_trusted_refuses_every_attempt() {
    let (tmp, file) = setup();
    let path = tmp.path().join("pinlock.toml");
    let write = |text: &str, mode: u32| {
        let _ = fs::remove_file(&path);
        fs::write(&path, text).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
    };
    let record = "[[record]]\nuid = 1000\nfailures = 1\nlockouts = 0\nlocked_until = 0\n";
    write(record, 0o600);
    assert!(load(&file).is_ok(), "the control case is trusted");

    write("this is not toml", 0o600);
    assert_eq!(load(&file).err(), Some(PinLockError::BadRecords));
    write(
        &record.replace("uid = 1000", "uid = 1000\nextra = 1"),
        0o600,
    );
    assert_eq!(load(&file).err(), Some(PinLockError::BadRecords));
    write(record, 0o644);
    assert_eq!(load(&file).err(), Some(PinLockError::BadRecords));
    // The same uid twice: `restore` refuses it.
    write(&format!("{record}{record}"), 0o600);
    assert_eq!(load(&file).err(), Some(PinLockError::BadRecords));
    // More failures than the limit allows is not a damaged file: that user is locked and nobody
    // else is (`a_lowered_limit_locks_only_the_users_who_passed_it`, R-13, #355).
    write(&record.replace("failures = 1", "failures = 3"), 0o600);
    let lock = load(&file).unwrap();
    assert_eq!(
        lock.records()[0].failures,
        0,
        "the lockout took the place of the count"
    );
    assert!(lock.check(1000, 0).is_err());
    // A file owned by someone else.
    write(record, 0o600);
    let other = PinLockFile::new(&path, file.owner_uid.wrapping_add(1));
    assert_eq!(load(&other).err(), Some(PinLockError::BadRecords));
    // A symbolic link, even to a good file.
    let target = tmp.path().join("target.toml");
    fs::write(&target, record).unwrap();
    fs::set_permissions(&target, fs::Permissions::from_mode(0o600)).unwrap();
    fs::remove_file(&path).unwrap();
    std::os::unix::fs::symlink(&target, &path).unwrap();
    assert_eq!(load(&file).err(), Some(PinLockError::BadRecords));
    // A directory in its place.
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    assert_eq!(load(&file).err(), Some(PinLockError::BadRecords));
}

#[test]
fn a_file_that_cannot_be_looked_at_is_not_a_missing_file() {
    // Only "there is no such file" is a first start. Here a file stands where the directory should be.
    let (tmp, file) = setup();
    fs::write(tmp.path().join("pinlock.toml"), "").unwrap();
    let below = PinLockFile::new(tmp.path().join("pinlock.toml/lock"), file.owner_uid);
    assert_eq!(load(&below).err(), Some(PinLockError::BadRecords));
}

#[test]
fn a_file_of_one_mebibyte_is_read_and_a_larger_one_refuses_every_attempt() {
    let (_tmp, file) = setup();
    let record = "[[record]]\nuid = 1000\nfailures = 1\nlockouts = 0\nlocked_until = 0\n#";
    let sized = |bytes: usize| format!("{record}{}", "x".repeat(bytes - record.len()));
    write_new_file(&file.path, sized(1_048_576).as_bytes()).unwrap();
    assert_eq!(load(&file).unwrap().records().len(), 1);
    write_new_file(&file.path, sized(1_048_577).as_bytes()).unwrap();
    assert_eq!(load(&file).err(), Some(PinLockError::BadRecords));
}

#[test]
fn a_directory_that_cannot_be_synced_is_an_error() {
    // A save must not say that it is done when the new file's name may not survive a crash.
    let (tmp, file) = setup();
    assert!(sync_directory_of(&file.path).is_ok());
    assert!(sync_directory_of(&tmp.path().join("absent/pinlock.toml")).is_err());
}

#[test]
fn save_replaces_the_file_with_mode_0600() {
    let (tmp, file) = setup();
    let path = tmp.path().join("pinlock.toml");
    let mut lock = counter();
    lock.record_failure(1000, 10_000);
    file.save(&lock).unwrap();
    // A second save, over a file that someone made world-readable.
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    lock.record_failure(1000, 10_001);
    file.save(&lock).unwrap();
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(load(&file).unwrap().records(), lock.records());
    // The temporary file is gone: only the real file is left.
    let names: Vec<_> = fs::read_dir(tmp.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(names, ["pinlock.toml"]);
}

#[test]
fn a_failed_save_leaves_the_old_file_unchanged() {
    let (tmp, file) = setup();
    let path = tmp.path().join("pinlock.toml");
    let mut lock = counter();
    lock.record_failure(1000, 10_000);
    file.save(&lock).unwrap();
    let before = fs::read_to_string(&path).unwrap();
    if fs::metadata(tmp.path()).unwrap().uid() == 0 {
        eprintln!("skipped: root can write into a directory without write permission");
        return;
    }
    fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o500)).unwrap();
    lock.record_failure(1000, 10_001);
    let saved = file.save(&lock);
    fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o700)).unwrap();
    assert!(saved.is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), before);
}

#[test]
fn a_restart_does_not_give_the_early_end_of_a_pause_back() {
    let dir = crate::private_tempdir();
    let file = PinLockFile::new(
        dir.path().join("lock.toml"),
        rustix::process::getuid().as_raw(),
    );
    let mut lock = file.load(5, 60, 3600, 0).unwrap();
    // Whoever never ended a pause has no word about it in the file, which an older Agent then still reads.
    lock.record_failure(1001, 0);
    file.save(&lock).unwrap();
    let text = std::fs::read_to_string(dir.path().join("lock.toml")).unwrap();
    assert!(!text.contains("pause"), "{text}");
    assert_eq!(lock.end_pause(1000, Pause::On, true), EarlyEnd::Possible);
    assert!(lock.reserve_pause_try(1000));
    file.save(&lock).unwrap();
    let mut restarted = file.load(5, 60, 3600, 0).unwrap();
    assert!(restarted.reserve_pause_try(1000));
    assert!(restarted.reserve_pause_try(1000));
    assert!(!restarted.reserve_pause_try(1000), "three in all");
    file.save(&restarted).unwrap();
    let mut restarted = file.load(5, 60, 3600, 0).unwrap();
    assert_eq!(restarted.end_pause(1000, Pause::On, true), EarlyEnd::UsedUp);
}

#[test]
fn a_lockout_file_from_before_the_wrong_pins_is_trusted() {
    let (tmp, file) = setup();
    let path = tmp.path().join("pinlock.toml");
    let text = "[[record]]\nuid = 1000\nfailures = 2\nlockouts = 0\nlocked_until = 0\n";
    fs::write(&path, text).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(load(&file).unwrap().records()[0].wrong, None);
}

#[test]
fn the_record_holds_no_pin() {
    let (tmp, file) = setup();
    let mut lock = counter();
    for now in [10_000, 10_060, 10_120] {
        lock.record_failure(1000, now);
    }
    lock.record_pin_success(1000);
    file.save(&lock).unwrap();
    // A number and two times, and how many were told: nothing else.
    let text = fs::read_to_string(tmp.path().join("pinlock.toml")).unwrap();
    let (_, wrong) = text
        .split_once("[record.wrong]\n")
        .expect("a record of them");
    let lines: Vec<&str> = wrong.lines().filter(|l| !l.is_empty()).collect();
    assert_eq!(
        lines,
        ["number = 3", "first = 10000", "last = 10120", "told = 0"]
    );
    assert_eq!(load(&file).unwrap().records(), lock.records());
}
