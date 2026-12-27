// What kind of message each result is. Run with tests/run.sh.
import QtQuick
import QtTest
import "../ui"
import "../ui/feedback.js" as Kinds

TestCase {
    id: test
    name: "Feedback"
    when: windowShown
    width: 500; height: 400
    visible: true

    Component { id: component; Feedback { text: "The PIN is not right." } }

    function test_enter_escape_and_space_close_the_box() {
        test.Window.window.requestActivate();
        for (var key of [Qt.Key_Return, Qt.Key_Enter, Qt.Key_Space, Qt.Key_Escape]) {
            var feedback = createTemporaryObject(component, test, { result: "failure: not-recognised" });
            tryCompare(feedback.failure, "opened", true);
            tryVerify(function () { return feedback.failure.activeFocus; });
            keyClick(key);
            tryCompare(feedback.failure, "visible", false, 1000, "key " + key);
        }
    }

    function test_every_result_is_one_kind() {
        var all = { "": "", "open": "", "running": "busy", "recording": "busy", "saving": "busy", "success": "good", "recognised": "good", "saved": "good", "deleted": "good",
            "closed": "info", "cancelled: ": "info", "failure: not-recognised": "bad", "locked-out: ": "bad", "Unavailable": "bad", "something new": "bad" };
        for (var result in all) compare(Kinds.kind(result), all[result], result);
    }
}
