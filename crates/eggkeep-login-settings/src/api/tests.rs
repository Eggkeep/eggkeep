use super::*;

#[test]
fn a_call_that_waits_for_the_person_keeps_the_service() {
    let activity = Activity::default();
    assert!(activity.idle_for(Duration::ZERO));
    assert!(
        !activity.idle_for(Duration::from_secs(60)),
        "it has just started"
    );
    let first = activity.call();
    let second = activity.call();
    drop(first);
    assert!(!activity.idle_for(Duration::ZERO));
    drop(second);
    assert!(activity.idle_for(Duration::ZERO));
}
