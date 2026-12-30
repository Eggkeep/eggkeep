// The frame that every settings page has, and the pages themselves, with stand-ins for the Agent Link that run.sh puts on
// the import path (#786).
import QtQuick
import QtTest
import org.kde.kirigami as Kirigami
import "../ui"

TestCase {
    id: test
    name: "Page"
    width: 700
    height: 700
    visible: true
    when: windowShown

    Component { id: framed; Page { width: 700; height: 700; Text { objectName: "mine"; text: "mine" } } }

    function open(name, settings) {
        var made = Qt.createComponent("../ui/" + name + ".qml");
        compare(made.status, Component.Ready, made.errorString());
        var page = createTemporaryObject(made, test, { width: 700, height: 700 });
        for (var key in settings || {}) page.settings[key] = settings[key];
        page.link.reachable = true;
        return page;
    }

    // The person answers Linux Hello's own window: "open" for the right PIN, or how it ended.
    function answer(page, result) {
        if (result === "open") page.settings.roundOpen = true;
        page.settings.roundResult = result;
    }

    function test_a_page_says_when_linux_hello_is_not_running() {
        var page = createTemporaryObject(framed, test);
        var state = findChild(page, "state");
        verify(state.visible);
        compare(state.mood, "bad");
        verify(state.headline.indexOf("not running") > 0);
        page.link.reachable = true;
        verify(!state.visible, "this page has nothing to say about itself");
        compare(page.settings.refreshed, 1);
    }

    function test_a_page_shows_nothing_of_its_own_while_the_agent_is_away() {
        var page = createTemporaryObject(framed, test);
        verify(!findChild(page, "mine").visible);
        page.link.reachable = true;
        verify(findChild(page, "mine").visible);
        page.link.reachable = false;
        verify(!findChild(page, "mine").visible);
    }

    function test_wrong_pins_stay_on_the_overview_until_the_person_has_seen_them() {
        var page = open("kcm_linuxhello", { pinJson: '{"set":true}', statusJson: '[["wrong-pins: 8,1766700000,1766703600","info",""],["tpm-dictionary-limit-low","warning",""]]' });
        var found = messages(page);
        compare(found.length, 2);
        compare(found[0].actions.length, 0, "only wrong PINs can be seen away");
        compare(found[1].type, Kirigami.MessageType.Information, "it was told already");
        compare(found[1].actions.map(function (a) { return a.text; }), ["Choose a new PIN", "It was me"]);
        found[1].actions[0].trigger();
        found[1].actions[1].trigger();
        compare(page.settings.calls, ["openPage kcm_linuxhello_pin", "wrongPinsSeen"]);
        page.settings.statusJson = "[]";
        compare(messages(page).length, 0);
    }

    function test_an_expired_pin_is_what_the_overview_says_first_with_the_way_out() {
        var page = open("kcm_linuxhello", { pinJson: '{"set":true}', fingersJson: '["left-thumb"]', statusJson: '[["pin-expired","warning",""],["wrong-pins: 8,1766700000,1766703600","warning",""]]' });
        var state = findChild(page, "state");
        compare([state.mood, state.headline, state.picture], ["todo", "Your PIN has expired", "pin"]);
        compare(messages(page).length, 1, "the box says it, and no line says it again");
        findChild(state, "act").clicked();
        compare(page.settings.calls, ["openPage kcm_linuxhello_pin"]);
    }

    function test_every_line_of_the_overview_opens_its_page() {
        var page = open("kcm_linuxhello", { pinJson: '{"set":true}', fingersJson: '["left-thumb"]', faceJson: "null", websitesJson: '["bank.example"]' });
        for (var way of [["pin", "pin"], ["fingerprint", "fingerprint"], ["face", "face"], ["passkey", "passkeys"]]) {
            page.settings.calls = [];
            findChild(page, "way-" + way[0]).clicked();
            compare(page.settings.calls, ["openPage kcm_linuxhello_" + way[1]]);
        }
        verify(!findChild(page, "not-opened").visible);
        page.settings.pageNotOpened = "kcm_linuxhello_face";
        verify(findChild(page, "not-opened").visible && findChild(page, "not-opened").text.indexOf("Choose Face in") > 0);
    }

    function test_the_table_has_no_box_that_changes_nothing_and_names_all_that_sudo_rules() {
        var page = open("kcm_linuxhello_methods", { fingersJson: "null", faceJson: '{"has":true}', policyJson: JSON.stringify({ toml: 'context.sudo.methods = ["pin"]\ncontext.session.methods = ["pin", "face"]\ncontext.login.methods = ["pin"]', managed: [] }) });
        compare(findChild(page, "place-sudo").text, "Administrator tasks");
        verify(/sudo.*KDE's password window/.test(findChild(page, "also-sudo").text));
        verify(!findChild(page, "also-login").visible);
        for (var cell of [["sudo-face", "admin"], ["session-face", "never"], ["login-face", "box"], ["sudo-pin", "box"]]) {
            var place = findChild(page, "cell-" + cell[0]);
            compare(place.shows, cell[1], cell[0]);
            compare(boxes(place), cell[1] === "box" ? 1 : 0, cell[0]);
        }
    }
    function boxes(item) {
        var found = item.allowed !== undefined && item.visible ? 1 : 0;
        for (var i = 0; item.children && i < item.children.length; i++) found += boxes(item.children[i]);
        return found;
    }
    function messages(item) {
        var found = item.actions !== undefined && item.type !== undefined && item.text && item.visible ? [item] : [];
        for (var i = 0; item.children && i < item.children.length; i++) found = found.concat(messages(item.children[i]));
        return found;
    }

    function test_a_refused_change_is_said_on_the_page() {
        var page = createTemporaryObject(framed, test);
        page.link.reachable = true;
        verify(!findChild(page, "refused").visible);
        page.settings.error = "InvalidPolicy";
        verify(findChild(page, "refused").visible);
        verify(findChild(page, "refused").text.indexOf("nothing was saved") > 0);
    }

    readonly property string policy: JSON.stringify({ toml: ["login", "unlock", "sudo", "session"].map(function (c) { return "context." + c + ".methods = [\"pin\", \"fingerprint\"]"; }).join("\n"), managed: [] })

    function test_every_page_loads_and_says_something() {
        for (var name of ["kcm_linuxhello", "kcm_linuxhello_pin", "kcm_linuxhello_fingerprint", "kcm_linuxhello_face", "kcm_linuxhello_passkeys", "kcm_linuxhello_methods"]) {
            var page = open(name, { pinJson: '{"set":true}', fingersJson: '["left-thumb"]', faceJson: '{"has":true}', policyJson: policy, websitesJson: '["bank.example"]' });
            wait(20);
            verify(findChild(page, "own").height > 20, name);
        }
    }

    function test_the_overview_says_what_is_set_up() {
        var page = open("kcm_linuxhello", { pinJson: '{"set":true}', fingersJson: '["left-thumb"]', faceJson: "null" });
        compare(findChild(page, "state").headline, "Linux Hello is working");
        compare(findChild(page, "way-pin").detail, "Your PIN is set and working.");
        compare(findChild(page, "way-fingerprint").mood, "good");
        compare(findChild(page, "way-face").mood, "none", "a computer without a camera has no fault");
        verify(findChild(page, "way-face").detail.indexOf("cannot be used") > 0);
        verify(!Qt.colorEqual(findChild(page, "way-pin").strong, findChild(page, "way-face").strong));
        page.settings.fingersJson = "[]";
        compare(findChild(page, "way-fingerprint").mood, "todo");
    }

    function test_a_page_for_something_missing_stays_and_says_what_is_missing() {
        verify(findChild(open("kcm_linuxhello_fingerprint", { fingersJson: "null" }), "no-reader").visible);
    }

    function test_the_passkey_page_asks_for_a_pin_first() {
        var page = open("kcm_linuxhello_passkeys", { pinJson: '{"set":false}' });
        compare(findChild(page, "state").headline, "Passkeys need a PIN first");
        verify(!findChild(page, "on-this-computer").visible && !findChild(page, "to-copy").visible);
        page.settings.pinJson = '{"set":true}';
        verify(findChild(page, "on-this-computer").visible && !findChild(page, "to-copy").visible, "no website uses the file");
        page.settings.passkeyFileJson = '{"exists":true}';
        verify(findChild(page, "to-copy").visible);
    }

    function test_a_locked_pin_can_be_unlocked_on_its_page() {
        var page = open("kcm_linuxhello_pin", { pinJson: '{"set":true}' });
        verify(!findChild(page, "unlock").visible);
        page.settings.statusJson = '[["pin-locked","warning","Your PIN is locked for 3 minutes."]]';
        compare(findChild(page, "state").headline, "Your PIN is locked for 3 minutes");
        compare(findChild(page, "state").mood, "bad");
        findChild(page, "unlock").clicked();
        compare(page.settings.lockResult, "unlocking");
        verify(!findChild(page, "unlock").enabled);
        page.settings.lockResult = "unlocked"; page.settings.statusJson = "[]";
        verify(!findChild(page, "unlock").visible);
        verify(findChild(page, "lock-feedback").visible);
        compare(findChild(page, "lock-feedback").kind, "good");
    }

    function test_a_paused_pin_can_be_unlocked_on_its_page() {
        var page = open("kcm_linuxhello_pin", { pinJson: '{"set":true}', statusJson: '[["pin-paused: 120","warning","x"]]' });
        compare(findChild(page, "state").headline, "Your PIN is paused");
        verify(findChild(page, "what-works").text.indexOf("three wrong tries") > 0);
        findChild(page, "unlock").clicked();
        compare(page.settings.lockResult, "unlocking");
        page.settings.lockResult = "unlocked"; page.settings.statusJson = "[]";
        verify(!findChild(page, "unlock").visible);
        verify(!findChild(page, "what-works").visible);
    }

    function test_the_overview_says_large_that_the_pin_is_locked_and_counts_down() {
        var page = open("kcm_linuxhello", { pinJson: '{"set":true}', statusJson: '[["pin-locked","warning","Your PIN is locked for 3 minutes."],["pin-expired","warning",""]]' });
        verify(findChild(page, "banner").visible);
        verify(!findChild(page, "state").visible, "the large box says it");
        compare(findChild(page, "minutes").text, "3");
        var clock = findChild(page, "lock-clock");
        verify(clock.running);
        var before = page.settings.refreshed;
        clock.triggered();
        compare(page.settings.refreshed, before + 1);
        page.settings.statusJson = '[["pin-locked","warning","Your PIN is locked for 1 minute."]]';
        compare(findChild(page, "minutes").text, "1");
        page.settings.statusJson = "[]";
        verify(!findChild(page, "banner").visible);
        verify(!clock.running, "nothing is asked for ever");
    }

    function test_the_overview_says_where_each_method_may_be_used() {
        var page = open("kcm_linuxhello", { pinJson: '{"set":true}', fingersJson: '["left-thumb"]', policyJson: policy });
        compare(findChild(page, "way-pin").where, "Allowed for: logging in, unlocking the screen, administrator tasks, passkeys.");
        verify(findChild(page, "way-fingerprint").where !== "");
    }

    function test_a_recording_says_when_no_touch_gets_through_and_can_be_cancelled() {
        var page = open("kcm_linuxhello_fingerprint", { pinJson: '{"set":true}', fingersJson: '["left-thumb"]' });
        verify(!findChild(page, "cancel").visible);
        page.settings.fingerProgress = '{"step":"waiting","done":0,"needed":0}';
        page.settings.fingerResult = "recording";
        var silence = findChild(page, "silence");
        verify(silence.running && !findChild(page, "quiet").visible);
        silence.triggered();
        verify(findChild(page, "quiet").visible);
        page.settings.fingerProgress = '{"step":"passed","done":1,"needed":0}';
        verify(!findChild(page, "quiet").visible, "a touch got through");
        findChild(page, "cancel").clicked();
        verify(page.settings.cancelled);
        page.settings.fingerResult = "cancelled: ";
        verify(!findChild(page, "cancel").visible && !silence.running);
    }

    function test_no_page_but_the_one_for_the_pin_has_a_field_for_it() {
        for (var name of ["kcm_linuxhello", "kcm_linuxhello_fingerprint", "kcm_linuxhello_face", "kcm_linuxhello_methods"]) {
            var page = open(name, { pinJson: '{"set":true}', fingersJson: '["left-thumb"]', faceJson: '{"has":true}', policyJson: policy });
            compare(fields(page), 0, name);
        }
        verify(fields(open("kcm_linuxhello_pin", { pinJson: '{"set":true}' })) > 0, "the count finds one");
    }
    function fields(item) {
        var found = item.echoMode === TextInput.Password ? 1 : 0;
        for (var i = 0; item.children && i < item.children.length; i++) found += fields(item.children[i]);
        return found;
    }

    function test_the_face_page_waits_for_the_pin_in_the_window() {
        var page = open("kcm_linuxhello_face", { pinJson: '{"set":true}', faceJson: '{"has":true}' });
        var countdown = findChild(page, "countdown");
        countdown.second = 1;
        verify(!findChild(page, "pin-asked").visible);
        findChild(page, "record-face").clicked();
        compare(page.settings.calls, ["openRound"], "no picture before the PIN");
        verify(!countdown.counting && !findChild(page, "record-face").visible);
        verify(findChild(page, "pin-asked").text.indexOf("in the window") > 0);
        answer(page, "open");
        verify(findChild(page, "countdown-hint").visible && !findChild(page, "pin-asked").visible);
        tryVerify(function () { return page.settings.calls.length === 2; });
        compare(page.settings.calls[1], "enrolFace");

        page = open("kcm_linuxhello_face", { pinJson: '{"set":true}', faceJson: '{"has":true}' });
        findChild(page, "delete-face").clicked();
        compare(page.settings.calls, [], "it asks first whether to delete");
        compare(findChild(page, "question").text, "Delete your face?");
        findChild(page, "keep").clicked();
        verify(!findChild(page, "ask-first").visible);
        findChild(page, "delete-face").clicked();
        findChild(page, "confirm").clicked();
        compare(page.settings.calls, ["openRound"]);
        answer(page, "open");
        compare(page.settings.calls, ["openRound", "deleteFace"]);

        var tested = open("kcm_linuxhello_face", { pinJson: '{"set":true}', faceJson: '{"has":true}' });
        findChild(tested, "act").clicked();
        compare(tested.settings.calls, ["testFace"], "a test needs no PIN");
        findChild(tested, "cancel-face").clicked();
        verify(tested.settings.cancelled);
    }

    function test_nothing_is_changed_when_the_window_is_closed_or_the_pin_is_locked() {
        for (var end of [["cancelled: ", "Nothing was changed."], ["locked-out: ", "locked or paused"], ["LimitReached", "Another window"], ["failure: ", "did not open"], ["Unavailable", "did not answer"]]) {
            var page = open("kcm_linuxhello_fingerprint", { pinJson: '{"set":true}', fingersJson: '["left-thumb"]' });
            findChild(page, "record").clicked();
            verify(!findChild(page, "form").visible && !findChild(page, "print").visible, "nobody is told to touch the sensor yet");
            answer(page, end[0]);
            compare(page.settings.calls, ["openRound"], end[0]);
            verify(findChild(page, "pin-asked").visible && findChild(page, "pin-asked").text.indexOf(end[1]) >= 0, end[0]);
            verify(findChild(page, "form").visible, "it can be tried again");
            answer(page, "open");
            compare(page.settings.calls, ["openRound"], "and nothing follows later");
        }
    }

    function test_the_wait_for_the_window_can_be_cancelled_on_the_page() {
        var page = open("kcm_linuxhello_fingerprint", { pinJson: '{"set":true}', fingersJson: '["left-thumb"]' });
        findChild(page, "record").clicked();
        findChild(page, "stop-asking").clicked();
        verify(page.settings.cancelled);
    }

    function test_one_pin_is_enough_for_a_round_of_changes_until_done() {
        var page = open("kcm_linuxhello_fingerprint", { pinJson: '{"set":true}', fingersJson: '["left-thumb"]' });
        verify(!findChild(page, "round").visible);
        findChild(page, "record").clicked();
        answer(page, "open");
        page.settings.fingerResult = "recorded";
        // After each recording one more touch, by itself.
        tryCompare(page.settings, "fingerResult", "testing");
        compare(findChild(page, "finger-step").text, "Now try it out: touch the sensor once more with this finger.");
        compare(findChild(page, "cancel").text, "Skip the test");
        page.settings.fingerResult = "recognised";
        verify(findChild(page, "finger-step").text.indexOf("It works.") === 0);
        verify(!findChild(page, "test-again").visible);
        findChild(page, "another").clicked();
        verify(findChild(page, "form").visible && findChild(page, "round").visible);
        // The next finger needs nothing but the button.
        findChild(page, "record").clicked();
        verify(!findChild(page, "pin-asked").visible);
        page.settings.fingerResult = "failure: duplicate";
        // A deletion is still asked about, without the PIN.
        findChild(page, "hands").chosen = "left-thumb";
        findChild(page, "delete").clicked();
        compare(findChild(page, "question").text, "Delete your left thumb?");
        findChild(page, "confirm").clicked();
        compare(page.settings.calls, ["openRound", "enrolFinger right-index-finger", "testFinger", "enrolFinger right-index-finger", "deleteFinger left-thumb"]);
        page.settings.fingerResult = "deleted";
        findChild(page, "done").clicked();
        verify(!page.settings.roundOpen && !findChild(page, "round").visible);
        findChild(page, "hands").suggest();
        findChild(page, "record").clicked();
        verify(findChild(page, "pin-asked").visible, "after Done the PIN is asked for again");
    }

    function test_while_the_pin_counts_every_further_picture_starts_at_the_button() {
        var page = open("kcm_linuxhello_face", { pinJson: '{"set":true}', faceJson: '{"has":true}' });
        findChild(page, "record-face").clicked();
        verify(findChild(page, "pin-asked").visible, "the first one asks for the PIN");
        verify(!findChild(page, "round").visible);
        findChild(page, "countdown").second = 1;
        answer(page, "open");
        tryVerify(function () { return page.settings.calls.length === 2; });
        page.settings.faceResult = "recorded";
        compare(findChild(page, "round-head").text, "The PIN you typed still counts");
        for (var picture = 2; picture < 5; picture++) {
            findChild(page, "record-face").clicked();
            verify(!findChild(page, "pin-asked").visible, "no question in between");
            verify(findChild(page, "countdown-hint").visible && findChild(page, "cancel-face").visible);
            tryVerify(function () { return page.settings.calls.length === picture + 1; });
            compare(page.settings.calls[picture], "enrolFace");
            page.settings.faceResult = "recorded";
        }
        findChild(page, "done").clicked();
        verify(!page.settings.roundOpen && !findChild(page, "round").visible);
        findChild(page, "record-face").clicked();
        verify(findChild(page, "pin-asked").visible, "after Done the PIN is asked for again");
        compare(page.settings.calls.filter(function (c) { return c === "enrolFace"; }).length, 4, "and nothing was recorded without it");
    }

    function test_a_change_that_comes_too_late_asks_for_the_pin_and_says_why() {
        var page = open("kcm_linuxhello_fingerprint", { pinJson: '{"set":true}', fingersJson: '["left-thumb"]', roundOpen: true });
        findChild(page, "record").clicked();
        page.settings.roundOpen = false;
        page.settings.fingerResult = "round-closed";
        compare(findChild(page, "finger-feedback").result, "", "no box besides");
        tryVerify(function () { return page.settings.calls[1] === "openRound"; });
        verify(findChild(page, "pin-asked").text.indexOf("the screen was locked") > 0);
        answer(page, "open");
        compare(page.settings.calls[2], "enrolFinger right-index-finger", "the same finger");
        var face = open("kcm_linuxhello_face", { pinJson: '{"set":true}', faceJson: '{"has":true}', roundOpen: true });
        findChild(face, "delete-face").clicked();
        findChild(face, "confirm").clicked();
        compare(face.settings.calls, ["deleteFace"]);
        face.settings.roundOpen = false;
        face.settings.faceResult = "round-closed";
        tryVerify(function () { return face.settings.calls[1] === "openRound"; });
        verify(findChild(face, "pin-asked").text.indexOf("the screen was locked") > 0);
        answer(face, "open");
        compare(face.settings.calls[2], "deleteFace");
    }

    function test_the_rules_are_applied_after_the_pin_in_the_window() {
        var page = open("kcm_linuxhello_methods", { pinJson: '{"set":true}', fingersJson: '["left-thumb"]', faceJson: "null", policyJson: policy });
        var section = findChild(page, "apply").parent.parent;
        section.changes = [{ context: "sudo", method: "fingerprint", on: false }];
        findChild(page, "apply").clicked();
        compare(page.settings.calls.length, 1);
        verify(page.settings.calls[0].indexOf("setUserPolicyText [context.sudo]") === 0, page.settings.calls[0]);
        verify(findChild(page, "policy-feedback").text.indexOf("in the window") > 0);
        verify(!findChild(page, "apply").visible);
        page.settings.policyResult = "cancelled: ";
        verify(findChild(page, "apply").visible, "the changes still wait");
        compare(section.changes.length, 1);
    }

    function test_the_print_is_grey_until_a_tested_finger_is_recognised() {
        var page = open("kcm_linuxhello_fingerprint", { pinJson: '{"set":true}', fingersJson: '["left-thumb"]', fingerProgress: '{"step":"passed","done":8,"needed":8}' });
        var print = findChild(page, "finger-print");
        page.settings.fingerResult = "recording";
        verify(!print.complete);
        page.settings.fingerResult = "recorded";
        verify(print.complete, "recorded is green");
        tryCompare(page.settings, "fingerResult", "testing");
        verify(!print.complete, "grey: one more touch is needed");
        tryCompare(print, "shown", 0);
        for (var result of ["failure: not-recognised", "failure: timeout", "cancelled: "]) {
            page.settings.fingerResult = result;
            verify(!print.complete, result);
            compare(print.shown, 0, result);
            compare(print.missed, result === "failure: not-recognised", result);
        }
        findChild(page, "test-again").clicked();
        page.settings.fingerResult = "recognised";
        verify(print.complete, "green: the finger works");
        tryCompare(print, "shown", 1);
    }

    function test_done_after_the_last_finger_goes_back_to_the_list() {
        var page = open("kcm_linuxhello_fingerprint", { pinJson: '{"set":true}', fingersJson: '["left-thumb"]', roundOpen: true });
        verify(findChild(page, "round").visible);
        findChild(page, "record").clicked();
        page.settings.fingerResult = "recorded";
        tryCompare(page.settings, "fingerResult", "testing");
        verify(!findChild(page, "finish").visible, "not in the middle of a test");
        page.settings.fingerResult = "recognised";
        verify(findChild(page, "finish").visible && !findChild(page, "round").visible, "one Done, where the person looks");
        findChild(page, "finish").clicked();
        verify(!page.settings.roundOpen, "the next change asks for the PIN");
        verify(findChild(page, "form").visible && findChild(page, "chosen-finger").visible && !findChild(page, "print").visible);
        compare(findChild(page, "finger-feedback").text === "" || !findChild(page, "finger-feedback").visible, true);
        // Without a round, after a test alone, it only goes back.
        page.settings.calls = [];
        findChild(page, "act").clicked();
        page.settings.fingerResult = "recognised";
        findChild(page, "finish").clicked();
        compare(page.settings.calls, ["testFinger"]);
        verify(!findChild(page, "print").visible);
    }

    function test_a_finger_can_be_tested_at_any_time_without_the_pin() {
        var page = open("kcm_linuxhello_fingerprint", { pinJson: '{"set":true}', fingersJson: '["left-thumb"]' });
        findChild(page, "act").clicked();
        compare(page.settings.calls, ["testFinger"]);
        compare(findChild(page, "finger-step").text, "Touch the sensor with the finger you want to test.");
        page.settings.fingerResult = "failure: not-recognised";
        verify(findChild(page, "finger-step").text.indexOf("did not recognise") > 0);
        findChild(page, "test-again").clicked();
        findChild(page, "cancel").clicked();
        verify(page.settings.cancelled);
        page.settings.fingerResult = "cancelled: ";
        compare(findChild(page, "finger-step").text, "Stopped. Nothing was changed.");
    }

    function test_the_countdown_before_a_picture_can_be_cancelled() {
        var page = open("kcm_linuxhello_face", { pinJson: '{"set":true}', faceJson: '{"has":true}' });
        var countdown = findChild(page, "countdown");
        countdown.second = 50;
        findChild(page, "record-face").clicked();
        answer(page, "open");
        compare(countdown.text, "3");
        verify(countdown.visible && findChild(page, "cancel-face").visible);
        findChild(page, "cancel-face").clicked();
        verify(!countdown.counting);
        wait(250);
        compare(page.settings.calls, ["openRound"], "no picture was taken");
        verify(findChild(page, "record-face").visible);
    }

    readonly property var everything: ({ pinJson: '{"set":true}', statusJson: '[["pin-locked","warning","The PIN is locked for 3 minutes."]]', faceJson: '{"has":true}', fingersJson: '["left-thumb"]', websitesJson: "[]",
        policyJson: JSON.stringify({ toml: 'context.sudo.methods = ["pin"]\ncontext.session.methods = ["pin", "face"]', managed: [] }) })

    function test_a_link_names_its_answer_and_no_address() {
        for (var way of [["kcm_linuxhello_pin", "pin-locked"], ["kcm_linuxhello_passkeys", "other-computers"], ["kcm_linuxhello_passkeys", "chrome-two-windows"],
                         ["kcm_linuxhello_methods", "sudo-face"], ["kcm_linuxhello_methods", "no-face"], ["kcm_linuxhello_pin", "forgot-pin"]]) {
            var page = open(way[0], everything);
            var link = findChild(page, "answer-" + way[1]);
            verify(link, way[1]);
            // Two are shown only once the person asks.
            if (way[1] === "sudo-face") { verify(!link.visible); findChild(page, "why-no-face-for-sudo").clicked(null); }
            if (way[1] === "forgot-pin") { verify(!link.visible); findChild(page, "forgot-my-pin").clicked(); }
            verify(link.visible, way[1]);
            link.clicked(null);
            compare(page.settings.calls, ["openAnswer " + way[1]]);
        }
    }

    function test_the_address_is_shown_only_when_the_browser_did_not_open() {
        var page = open("kcm_linuxhello_passkeys", everything);
        var address = findChild(page, "address-other-computers");
        verify(!address.visible);
        findChild(page, "answer-other-computers").clicked(null);
        verify(!address.visible, "nothing is known yet");
        page.settings.answerAddress = "https://linuxhello.github.io/questions.html#other-computers";
        verify(address.visible && address.text.indexOf(page.settings.answerAddress) > 0);
        verify(!findChild(page, "address-chrome-two-windows").visible, "it stands below its own link");
    }

    function test_the_link_about_a_locked_pin_goes_away_with_the_lock() {
        var page = open("kcm_linuxhello_pin", everything);
        page.settings.statusJson = "[]";
        verify(!findChild(page, "answer-pin-locked").visible);
        // A paused PIN has an answer of its own, and only one link is shown.
        page.settings.statusJson = '[["pin-paused: 120","warning","Your PIN is locked for your protection."]]';
        verify(findChild(page, "answer-pin-paused").visible);
        verify(!findChild(page, "answer-pin-locked").visible);
    }

    // Every page has the same order (#911): how things stand with the one action most people came for, what the person has, and
    // rare actions last.
    function test_the_box_at_the_top_offers_what_most_people_came_for() {
        var all = { pinJson: '{"set":true}', fingersJson: '["left-thumb"]', faceJson: '{"has":true}', policyJson: policy };
        for (var way of [["pin", "Change PIN…"], ["fingerprint", "Test a finger"], ["face", "Test"]]) {
            var page = open("kcm_linuxhello_" + way[0], all);
            compare(findChild(page, "state").mood, "good", way[0]);
            verify(findChild(page, "state").detail !== "", way[0]);
            verify(findChild(page, "act").visible, way[0]);
            compare(findChild(page, "act").text, way[1]);
        }
        compare(findChild(open("kcm_linuxhello_face", { faceJson: '{"has":false}' }), "act").text, "Record");
        verify(!findChild(open("kcm_linuxhello_fingerprint", { fingersJson: "[]" }), "act").visible, "the hands are right below");
        verify(!findChild(open("kcm_linuxhello_fingerprint", { fingersJson: "null" }), "act").visible);
    }

    function test_the_fields_for_a_new_pin_show_only_when_somebody_wants_one() {
        var page = open("kcm_linuxhello_pin", { pinJson: '{"set":true}', rulesJson: '{"min":6,"max":127,"required":["digits"],"disallowed":[]}' });
        var form = findChild(page, "pin-form");
        verify(!form.visible);
        findChild(page, "act").clicked();
        verify(form.visible && !findChild(page, "act").visible);
        findChild(page, "current-pin").text = "111111"; findChild(page, "new-pin").text = "246810"; findChild(page, "new-pin-again").text = "246810";
        findChild(page, "keep-pin").clicked();
        verify(!form.visible);
        findChild(page, "act").clicked();
        compare(findChild(page, "new-pin").text, "", "nothing is kept");
        findChild(page, "current-pin").text = "111111"; findChild(page, "new-pin").text = "246810"; findChild(page, "new-pin-again").text = "246810";
        findChild(page, "save-pin").clicked();
        compare(page.settings.calls, ["changePin 111111 246810"]);
        compare(findChild(page, "current-pin").text + findChild(page, "new-pin").text + findChild(page, "new-pin-again").text, "");
        page.settings.pinResult = "failure: not-recognised";
        verify(form.visible, "after a mistake it can be tried again");
        page.settings.pinResult = "success";
        verify(!form.visible);
        compare(findChild(page, "pin-feedback").text, "Done. Your PIN is saved.");
        verify(findChild(page, "act").visible);
        findChild(page, "act").clicked();
        compare(findChild(page, "pin-feedback").text, "", "and says nothing of the last change");
    }

    function test_without_a_pin_the_fields_are_there_at_once() {
        var page = open("kcm_linuxhello_pin", { pinJson: '{"set":false}' });
        verify(findChild(page, "pin-form").visible && !findChild(page, "current-pin").visible && !findChild(page, "keep-pin").visible);
        verify(!findChild(page, "act").visible && !findChild(page, "forgot").visible);
        findChild(page, "new-pin").text = "246810"; findChild(page, "new-pin-again").text = "246810";
        findChild(page, "save-pin").clicked();
        compare(page.settings.calls, ["setPin 246810"]);
    }

    function test_an_expired_pin_is_changed_here_and_a_locked_one_is_not() {
        var page = open("kcm_linuxhello_pin", { pinJson: '{"set":true}', statusJson: '[["pin-expired","warning",""]]' });
        compare(findChild(page, "act").text, "Choose a new PIN");
        findChild(page, "act").clicked();
        compare(page.settings.calls, [], "no other page opens");
        verify(findChild(page, "pin-form").visible);
        page = open("kcm_linuxhello_pin", { pinJson: '{"set":true}', statusJson: '[["pin-locked","warning","Your PIN is locked for 3 minutes."]]' });
        verify(!findChild(page, "act").visible && !findChild(page, "pin-form").visible);
        verify(findChild(page, "forgot").visible, "starting over is still possible");
    }

    function test_nobody_starts_over_by_accident() {
        var page = open("kcm_linuxhello_pin", { pinJson: '{"set":true}', websitesJson: '["bank.example"]' });
        verify(!findChild(page, "really-start-over").visible);
        findChild(page, "forgot-my-pin").clicked();
        verify(findChild(page, "really-start-over").visible);
        verify(findChild(page, "will-be-lost").text.indexOf("bank.example") > 0);
        verify(!findChild(page, "start-over").enabled);
        findChild(page, "understood").checked = true;
        findChild(page, "keep-everything").clicked();
        verify(!findChild(page, "really-start-over").visible);
        findChild(page, "forgot-my-pin").clicked();
        verify(!findChild(page, "understood").checked, "it is asked again");
        findChild(page, "understood").checked = true;
        findChild(page, "start-over").clicked();
        compare(page.settings.calls, ["reset"]);
        page.settings.resetResult = "reset"; page.settings.pinJson = '{"set":false}'; page.settings.websitesJson = "[]";
        verify(findChild(page, "pin-form").visible && !findChild(page, "forgot").visible);
    }

    function test_the_hands_are_the_list_of_fingers() {
        var page = open("kcm_linuxhello_fingerprint", { pinJson: '{"set":true}', fingersJson: '["right-index-finger"]' });
        var hands = findChild(page, "hands"), row = findChild(page, "chosen-finger");
        tryCompare(hands, "chosen", "left-index-finger", 1000, "the next finger");
        compare([row.title, row.words, row.action], ["Left index finger", "Not recorded.", "Record"]);
        var recorded = findChild(hands, "right-index-finger"), free = findChild(hands, "left-index-finger");
        verify(recorded.enabled);
        recorded.clicked();
        compare([row.title, row.words, row.action], ["Right index finger", "Recorded.", "Delete…"]);
        verify(Qt.colorEqual(recorded.background.color, "#4fc48b"), "green is recorded");
        verify(!Qt.colorEqual(free.background.color, "#4fc48b"));
        free.clicked();
        verify(Qt.colorEqual(free.background.color, hands.blue), "blue is chosen");
        verify(hands.implicitWidth > 500 && hands.implicitWidth < page.width, "large enough to hit");
    }

    function test_the_face_page_keeps_deleting_apart_and_says_how_to_begin_only_when_asked() {
        var page = open("kcm_linuxhello_face", { pinJson: '{"set":true}', faceJson: '{"has":true}' });
        verify(!findChild(page, "face-state").visible, "no advice for a face that works");
        verify(findChild(page, "record-face").mapToItem(page, 0, 0).y < findChild(page, "delete-face").mapToItem(page, 0, 0).y);
        page = open("kcm_linuxhello_face", { faceJson: "null" });
        compare(findChild(page, "state").mood, "none");
        verify(!findChild(page, "face-command").visible && !findChild(page, "face-tasks").visible);
        findChild(page, "act").clicked();
        verify(findChild(page, "face-command").visible && findChild(page, "copy-face-command").visible);
        verify(!findChild(page, "act").visible);
    }
}
