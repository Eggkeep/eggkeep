// The finger section's and the reset's logic and words (#323). Run with tests/run.sh.
import QtQuick
import QtTest
import "../ui/fingers.js" as Fingers
import "../ui/reset.js" as Reset

TestCase {
    name: "Fingers"

    function test_the_page_says_that_the_pin_comes_first_after_a_start() {
        verify(Fingers.pinFirstText().indexOf("After each start of the computer, type your PIN once.") === 0);
    }

    function test_without_a_reader_the_section_says_what_is_missing() {
        verify(Fingers.unavailable("null"));
        verify(!Fingers.unavailable(""), "nothing is said before the first answer");
        verify(!Fingers.unavailable("[]"), "a reader with no finger recorded is not a missing reader");
        verify(Fingers.unavailableText().indexOf("fingerprint reader") > 0);
        verify(Fingers.unavailableText().indexOf("fprintd") > 0);
    }

    function test_the_fingers_are_unknown_where_no_sensor_can_be_reached() {
        compare(Fingers.enrolled("null"), null);
        compare(Fingers.enrolled(""), null);
        compare(Fingers.enrolled('["left-thumb"]').length, 1);
    }

    function test_only_fingers_not_yet_recorded_can_be_added() {
        var left = Fingers.addable('["left-thumb","right-index-finger"]');
        compare(left.length, 8);
        verify(left.indexOf("left-thumb") < 0);
        verify(left.indexOf("right-index-finger") < 0);
        compare(left[0], "left-index-finger");
        compare(Fingers.addable("null").length, 10);
    }

    function test_a_finger_name_is_shown_in_words() {
        compare(Fingers.fingerWords("right-index-finger"), "Right index finger");
        compare(Fingers.fingerWords("left-thumb"), "Left thumb");
    }

    function test_each_touch_has_its_words() {
        compare(Fingers.stepText('{"step":"waiting","done":0,"needed":0}'), "Touch the sensor.");
        compare(Fingers.stepText('{"step":"lift","done":2,"needed":0}'), "Good. Lift your finger and touch again.");
        compare(Fingers.stepText('{"step":"passed","done":3,"needed":8}'), "Good.");
        compare(Fingers.stepText(""), "");
    }

    function test_no_second_action_starts_while_one_runs() {
        verify(Fingers.busy("recording"));
        verify(Fingers.busy("deleting"));
        verify(!Fingers.busy("recorded"));
    }

    function test_each_ending_has_its_own_words() {
        compare(Fingers.resultText("failure: not-recognised"), "The PIN is not right. No finger was recorded.");
        verify(Fingers.resultText("failure: duplicate").indexOf("already recorded") > 0);
        compare(Fingers.resultText("recorded"), "Done. The finger is recorded.");
        compare(Fingers.resultText(""), "");
    }

    function test_the_reset_says_what_it_deletes_and_keeps_before_it_starts() {
        var w = Reset.warning();
        verify(w.indexOf("deletes your PIN and every passkey") > 0);
        verify(w.indexOf("Your fingers, your face and your settings stay") > 0);
        verify(w.indexOf("account password") > 0);
    }

    function test_a_reset_that_did_not_happen_says_nothing_changed() {
        verify(Reset.resultText("cancelled: ").indexOf("Nothing was changed") > 0);
        verify(Reset.resultText("failure: not-recognised").indexOf("Nothing was changed") > 0);
        compare(Reset.resultText("reset"), "Done. Set a new PIN above.");
    }

    function test_the_share_of_a_recording() {
        compare(Fingers.share(""), 0);
        compare(Fingers.share('{"step":"waiting","done":0,"needed":8}'), 0);
        compare(Fingers.share('{"step":"lift","done":4,"needed":8}'), 0.5);
        compare(Fingers.share('{"step":"lift","done":9,"needed":8}'), 1);
        var few = Fingers.share('{"step":"lift","done":2,"needed":0}'), more = Fingers.share('{"step":"lift","done":9,"needed":0}');
        verify(few > 0 && more > few && more < 1, "a sensor that does not say how many");
        compare(Fingers.missed('{"step":"retry","done":4,"needed":8}'), true);
        compare(Fingers.missed('{"step":"lift","done":4,"needed":8}'), false);
        compare(Fingers.missed(""), false);
    }

    function test_a_wrong_pin_at_a_deletion_is_named_as_the_pin() {
        compare(Fingers.deletingText("failure: not-recognised"), "The PIN is not right. The finger was not deleted.");
        compare(Fingers.deletingText("deleted"), Fingers.resultText("deleted"));
    }
}
