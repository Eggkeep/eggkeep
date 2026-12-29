// The PIN section's checks and words (#455). Run with tests/run.sh.
import QtQuick
import QtTest
import "../ui/pin.js" as Pin

TestCase {
    name: "Pin"
    readonly property string rules: '{"min":6,"max":127,"required":["digits"],"disallowed":[]}'

    function test_without_a_pin_the_first_run_steps_show() {
        compare(Pin.isSet('{"set":false,"changedAt":0}'), false);
        compare(Pin.isSet('{"set":true,"changedAt":1700000000}'), true);
        compare(Pin.isSet("null"), null);
    }

    function test_the_rules_show_before_typing() {
        compare(Pin.rulesSentence(rules), "A PIN has 6 to 127 characters, with at least a digit.");
        compare(Pin.rulesSentence("null"), "");
    }

    function test_two_different_new_pins_are_refused_before_the_agent_is_asked() {
        compare(Pin.problem("246810", "246811", rules), "The two new PINs are not the same.");
        compare(Pin.problem("2468", "2468", rules), "The new PIN is too short: it needs at least 6 characters.");
        compare(Pin.problem("abcdefg", "abcdefg", rules), "The new PIN needs a digit.");
        compare(Pin.problem("246810", "246810", rules), "");
    }

    function test_the_word_that_asks_for_the_password_cannot_be_a_pin() {
        var anything = JSON.stringify({ min: 4, max: 64 });
        verify(Pin.problem("Password", "Password", anything).indexOf("cannot be the word") > 0);
        compare(Pin.problem("password1", "password1", anything), "");
    }

    function test_an_emoji_in_a_pin_is_one_character() {
        var key = "\ud83d\udd11";
        compare(Pin.problem("1234" + key, "1234" + key, rules), "The new PIN is too short: it needs at least 6 characters.");
        compare(Pin.problem("12345" + key, "12345" + key, rules), "");
    }

    function test_a_refusal_shows_its_reason() {
        compare(Pin.resultText("failure: not-recognised"), "The current PIN is not right. Nothing was changed.");
        compare(Pin.resultText("Unavailable"), "Linux Hello did not answer. Nothing was changed.");
        verify(Pin.resultText("failure: software-tpm").indexOf("only software") > 0);
        compare(Pin.resultText("success"), "Done. Your PIN is saved.");
        compare(Pin.resultText(""), "");
        // A first PIN: the computer asks for the account password (R-34).
        verify(Pin.resultText("running", true).indexOf("Type your account password in the window that opens.") === 0);
        verify(Pin.resultText("running", false).indexOf("password") < 0);
        compare(Pin.resultText("failure: not-recognised", true), "The account password was not right. No PIN was set.");
        compare(Pin.resultText("cancelled: ", true), "No PIN was set.");
    }

    function test_the_words_for_the_end_of_a_lock_never_say_it_worked_when_it_did_not() {
        compare(Pin.lockText("unlocked"), "Done. You can use your PIN again.");
        for (var result of ["cancelled: ", "LimitReached", "failure: not-recognised", "failure: ", "Unavailable"])
            verify(!/Done/.test(Pin.lockText(result)), result);
        verify(Pin.lockText("LimitReached").indexOf("only once") > 0);
    }

    function test_a_pause_names_no_finger_and_no_face_as_a_way_in() {
        verify(!/finger|face/.test(Pin.wayOut(true)));
        verify(Pin.wayOut(true).indexOf("three wrong tries") > 0);
        verify(/fingers and your face/.test(Pin.wayOut(false)));
    }

    function test_the_page_shows_the_agents_sentence_for_a_locked_pin() {
        compare(Pin.lockedSentence('[["pin-expired","warning","x"],["pin-locked","warning","Your PIN is locked for 3 minutes."]]'), "Your PIN is locked for 3 minutes.");
        compare(Pin.lockedSentence("[]"), "");
        compare(Pin.lockedSentence("null"), "");
    }
}
