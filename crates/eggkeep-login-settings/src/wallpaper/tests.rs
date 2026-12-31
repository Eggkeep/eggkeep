use super::*;
use tempfile::TempDir;

const PNG: &[u8] = b"\x89PNG\r\n\x1a\nthe rest is not looked at";

fn store() -> (TempDir, Store) {
    let dir = TempDir::new().unwrap();
    let store = Store::new(dir.path());
    (dir, store)
}

fn file(bytes: &[u8]) -> File {
    let mut f = tempfile::tempfile().unwrap();
    f.write_all(bytes).unwrap(); // its position is now at the end, as after a caller that read it
    f
}

#[test]
fn a_png_and_a_jpeg_are_taken_and_everybody_may_read_them() {
    let (_dir, store) = store();
    assert!(!store.is_set());
    for picture in [PNG, b"\xff\xd8\xff\xe0 a photo"] {
        store.set(file(picture)).unwrap();
        assert_eq!(fs::read(store.path()).unwrap(), picture);
        assert_eq!(
            fs::metadata(store.path()).unwrap().permissions().mode() & 0o777,
            0o644
        );
    }
}

#[test]
fn a_refused_picture_leaves_the_old_one() {
    let (dir, store) = store();
    store.set(file(PNG)).unwrap();
    assert!(matches!(
        store.set(file(b"<svg/>")),
        Err(Refused::NotAPicture)
    ));
    assert!(matches!(store.set(file(b"")), Err(Refused::NotAPicture)));
    let large = file(PNG);
    large.set_len(LIMIT + 1).unwrap();
    assert!(matches!(store.set(large), Err(Refused::TooLarge)));
    assert_eq!(fs::read(store.path()).unwrap(), PNG);
    assert_eq!(
        fs::read_dir(dir.path()).unwrap().count(),
        1,
        "nothing half made is left"
    );
}

#[test]
fn a_file_that_can_keep_the_service_waiting_is_refused() {
    let (_dir, store) = store();
    let (reader, _writer) = io::pipe().unwrap();
    let pipe = File::from(std::os::fd::OwnedFd::from(reader));
    assert!(matches!(store.set(pipe), Err(Refused::NotAPicture)));
    assert!(matches!(
        store.set(File::open("/dev/zero").unwrap()),
        Err(Refused::NotAPicture)
    ));
    assert!(matches!(
        store.set(File::open("/").unwrap()),
        Err(Refused::NotAPicture)
    ));
}

#[test]
fn removing_twice_is_no_failure() {
    let (_dir, store) = store();
    store.set(file(PNG)).unwrap();
    store.remove().unwrap();
    assert!(!store.is_set());
    store.remove().unwrap();
}
