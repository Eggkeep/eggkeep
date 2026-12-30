// The status section's words (#454). Run with tests/run.sh.
import QtQuick
import QtTest
import "../ui/status.js" as Status

TestCase {
    name: "Status"

    function test_each_known_code_has_words_of_its_own() {
        var codes = ["tpm-cleared", "policy-pin-only", "context-unsatisfiable:login", "pin-lock-damaged",
                     "pin-locked:600", "tpm-dictionary-limit-low", "software-tpm", "pin-expires-soon:5", "pin-expired", "pin-paused: 120", "pin-pause-near: 3", "wrong-pins: 8,1766700000,1766700900"];
        codes.forEach(function (code) {
            var rows = Status.rows(JSON.stringify([[code, "warning", "Run linuxhello-ctl doctor."]]));
            compare(rows.length, 1, code);
            verify(rows[0].text.indexOf("no words for") < 0, code + " has words of its own");
            verify(rows[0].text.indexOf("linuxhello-ctl") < 0, code + " does not send the person to a command");
        });
        compare(Status.rows('[["pin-expires-soon:5","warning",""]]')[0].text, "Your PIN expires in 5 days.");
        compare(Status.rows('[["context-unsatisfiable:sudo","severe",""]]')[0].text.indexOf("sudo") > 0, true);
    }

    // On the bus a space follows the colon (ADR-0024).
    function test_the_number_of_a_code_is_read_as_the_bus_writes_it() {
        compare(Status.rows('[["pin-expires-soon: 1","warning",""]]')[0].text, "Your PIN expires tomorrow.");
        compare(Status.rows('[["pin-expires-soon: 5","warning",""]]')[0].text, "Your PIN expires in 5 days.");
        verify(Status.rows('[["pin-paused: 120","warning",""]]')[0].text.indexOf("in at most 120 minutes") > 0);
        verify(Status.rows('[["pin-paused: 1","warning",""]]')[0].text.indexOf("in at most 1 minute.") > 0);
        verify(Status.rows('[["pin-pause-near: 3","warning",""]]')[0].text.indexOf("After 3 more") > 0);
    }

    function test_a_paused_pin_is_red_and_one_that_is_near_it_still_works() {
        var paused = Status.pinState(facts({ codes: ["pin-paused"], paused: 120 }));
        compare(paused.mood, "bad");
        verify(paused.headline.indexOf("paused") > 0);
        verify(paused.detail.indexOf("in at most 120 minutes") > 0);
        compare(Status.pausedMinutes('[["pin-expired","warning",""],["pin-paused: 120","warning",""]]'), 120);
        for (var none of ["[]", "null", "not json", '[["pin-pause-near: 3","warning",""]]']) compare(Status.pausedMinutes(none), 0);
        verify(!/finger|face/.test(paused.detail), "after a restart neither is a way in");
        compare(Status.pinState(facts({ codes: ["pin-pause-near"] })).mood, "good");
        // The person's own lock says more: how long, and that the account password ends it.
        verify(Status.pinState(facts({ locked: "Your PIN is locked for 3 minutes.", codes: ["pin-locked", "pin-paused"] })).headline.indexOf("3 minutes") > 0);
    }

    function test_wrong_pins_are_shown_with_their_times() {
        var row = Status.rows('[["wrong-pins: 8,1766700000,1766703600","info",""]]')[0];
        verify(row.seen);
        verify(row.text.indexOf("Somebody typed 8 wrong PINs for your account, between ") === 0, row.text);
        for (var seconds of [1766700000, 1766703600]) verify(row.text.indexOf(new Date(seconds * 1000).toLocaleString(Qt.locale(), Locale.ShortFormat)) > 0, row.text);
        verify(Status.rows('[["wrong-pins: 3,1766700000,1766700000","warning",""]]')[0].text.indexOf(", on ") > 0);
        verify(Status.rows('[["wrong-pins: odd","warning",""]]')[0].text.indexOf("NaN") < 0);
        verify(!Status.rows('[["pin-expired","warning",""]]')[0].seen);
    }

    function test_an_unknown_code_is_shown_as_a_generic_warning() {
        var rows = Status.rows('[["something-new","warning","…"]]');
        compare(rows.length, 1);
        compare(rows[0].severity, "warning");
        verify(rows[0].text.indexOf("something-new") > 0);
    }

    function test_no_condition_shows_nothing() {
        compare(Status.rows("[]").length, 0);
        compare(Status.rows("null").length, 0);
        compare(Status.rows("not json").length, 0);
    }

    function test_severe_conditions_come_first() {
        var rows = Status.rows('[["pin-expired","warning",""],["tpm-cleared","severe",""]]');
        compare(rows[0].severity, "severe");
    }

    function test_no_sentence_points_below_on_the_overview() {
        for (var code of ["pin-expires-soon:5", "pin-expired", "pin-locked:600", "tpm-cleared"])
            verify(!/below|above/.test(Status.rows(JSON.stringify([[code, "warning", ""]]))[0].text), code);
    }

    function facts(changes) {
        var all = { hasPin: true, locked: "", codes: [], fingers: ["left-thumb"], noReader: false, hasFace: true, noCamera: false, websites: ["bank.example"] };
        for (var name in changes) all[name] = changes[name];
        return all;
    }

    function test_green_is_what_works_amber_what_is_not_set_up_and_red_what_does_not_work() {
        for (var good of [Status.pinState(facts({})), Status.fingerState(facts({})), Status.faceState(facts({})), Status.passkeyState(facts({})), Status.overallState(facts({}), [])])
            compare(good.mood, "good", good.headline);
        for (var todo of [Status.pinState(facts({ hasPin: false })), Status.fingerState(facts({ fingers: [] })), Status.faceState(facts({ hasFace: false })),
                          Status.passkeyState(facts({ hasPin: false })), Status.overallState(facts({ hasPin: false }), [])])
            compare(todo.mood, "todo", todo.headline);
        for (var bad of [Status.pinState(facts({ locked: "Your PIN is locked for 3 minutes." })), 
                         Status.pinState(facts({ codes: ["tpm-cleared"] })), Status.fingerState(facts({ codes: ["policy-pin-only"] })), Status.faceState(facts({ codes: ["policy-pin-only"] })),
                         Status.overallState(facts({}), [{ severity: "severe", text: "" }])])
            compare(bad.mood, "bad", bad.headline);
        // What the computer does not have, or the person does not use, is no fault.
        for (var none of [Status.fingerState(facts({ noReader: true })), Status.faceState(facts({ noCamera: true })), Status.passkeyState(facts({ websites: [] }))])
            compare(none.mood, "none", none.headline);
    }

    function overall(status, changes) { return Status.overallState(facts(Object.assign({ codes: Status.codes(status) }, changes)), Status.rows(status)); }

    function test_the_overview_never_says_working_over_something_that_is_not() {
        var expired = overall('[["pin-expired","warning",""],["wrong-pins: 8,1766700000,1766703600","warning",""]]');
        compare([expired.mood, expired.headline, expired.action, expired.page], ["todo", "Your PIN has expired", "Choose a new PIN", "kcm_linuxhello_pin"]);
        verify(expired.detail.indexOf("It still works") === 0, "expiry warns and refuses nothing");
        compare(overall('[["pin-expired","warning",""],["policy-pin-only","warning",""]]').mood, "bad", "the worst comes first");
        compare(overall('[["pin-paused: 120","warning",""]]').headline, "Your PIN is paused");
        compare(overall('[["policy-pin-only","warning",""]]').mood, "bad");
        var soon = overall('[["pin-expires-soon: 3","warning",""]]');
        compare(soon.mood, "todo");
        verify(soon.headline.indexOf("needs you") > 0);
        // What the person was told already, and what this computer does not have, changes nothing.
        compare(overall('[["wrong-pins: 8,1766700000,1766703600","info",""]]').mood, "good");
        compare(overall("[]", { noReader: true, noCamera: true, websites: [] }).mood, "good");
    }

    function test_the_box_and_the_rows_do_not_say_the_same_twice() {
        var status = '[["pin-paused: 120","warning",""],["pin-pause-near: 3","warning",""]]';
        compare(Status.rows(status, ["pin-paused"]).length, 1);
        compare(Status.rows(status, ["pin-locked", ""]).length, 2);
    }

    function test_nothing_is_claimed_before_it_is_known() {
        for (var unknown of [Status.pinState(facts({ hasPin: null })), Status.fingerState(facts({ fingers: null })), Status.faceState(facts({ hasFace: null })),
                             Status.passkeyState(facts({ websites: null })), Status.overallState(facts({ hasPin: null }), [])])
            compare(unknown, null);
    }

    function test_the_headlines_count() {
        compare(Status.fingerState(facts({ fingers: ["left-thumb", "right-thumb"] })).headline, "2 fingers can sign you in");
        compare(Status.passkeyState(facts({ websites: ["a.example", "b.example", "c.example"] })).headline, "You can sign in to 3 websites without a password");
        compare(Status.codes('[["pin-expires-soon:5","warning",""]]'), ["pin-expires-soon"]);
    }
}
