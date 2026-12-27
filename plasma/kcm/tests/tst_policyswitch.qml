// The switch of the table of where each method works: it never shows a change that did not happen (#774).
import QtQuick
import QtTest
import "../ui"

TestCase {
    id: test
    name: "PolicySwitch"
    width: 200; height: 100
    when: windowShown
    visible: true

    Component { id: one; PolicySwitch { allowed: true } }
    Component { id: spy; SignalSpy { signalName: "changed" } }

    function test_after_cancel_or_a_refused_save_it_shows_the_policy_again() {
        var control = createTemporaryObject(one, test);
        var heard = createTemporaryObject(spy, test, { target: control });
        compare(control.checked, true);
        for (var round = 1; round <= 2; round++) {
            mouseClick(control);
            compare(heard.count, round);
            compare(heard.signalArguments[round - 1][0], false);
            control.chosen = false; control.waiting = true;
            compare(control.checked, false, "while it waits for the PIN it shows the choice");
            control.waiting = false;
            compare(control.checked, true, "round " + round);
        }
    }

    function test_a_click_that_changes_nothing_leaves_it_as_it_was() {
        var control = createTemporaryObject(one, test);
        mouseClick(control);
        compare(control.checked, true);
    }

    function test_after_a_save_it_follows_the_policy() {
        var control = createTemporaryObject(one, test);
        mouseClick(control);
        control.waiting = true;
        control.allowed = false;
        control.waiting = false;
        compare(control.checked, false);
        control.allowed = true;
        compare(control.checked, true);
    }
}
