// What kind of message each result is. Run with tests/run.sh.
import QtQuick
import QtTest
import "../ui/feedback.js" as Kinds

TestCase {
    name: "Feedback"
    function test_every_result_is_one_kind() {
        var all = { "": "", "open": "", "running": "busy", "recording": "busy", "saving": "busy", "success": "good", "recognised": "good", "saved": "good", "deleted": "good",
            "closed": "info", "cancelled: ": "info", "failure: not-recognised": "bad", "locked-out: ": "bad", "Unavailable": "bad", "something new": "bad" };
        for (var result in all) compare(Kinds.kind(result), all[result], result);
    }
}
