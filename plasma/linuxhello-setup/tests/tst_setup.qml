// What the setup wizard shows and does, with settings the test controls. Run by tests/window.rs, which
// also puts stand-ins for the Agent Link on the import path, for Main.qml.
import QtQuick
import QtTest
import "../qml"
import "../qml/setup.js" as Steps

TestCase {
    id: test
    name: "Setup"
    width: 780
    height: 640
    when: windowShown
    visible: true

    readonly property string rules: '{"min":6,"max":127,"required":["digits"],"disallowed":[]}'

    Component {
        id: fakeSettings
        QtObject {
            property string pinJson: '{"set":false}'
            property string rulesJson: test.rules
            property string pinResult: ""
            property string fingersJson: "null"
            property string fingerResult: ""
            property string fingerProgress: ""
            property string faceJson: "null"
            property string faceResult: ""
            property string answerAddress: ""
            property var calls: []
            function refresh() { calls.push("refresh"); }
            function openAnswer(name) { calls.push("openAnswer " + name); }
            function setPin(pin) { calls.push("setPin " + pin); pinResult = "running"; }
            function enrolFinger(finger) { calls.push("enrolFinger " + finger); fingerResult = "recording"; }
            function enrolFace() { calls.push("enrolFace"); faceResult = "recording"; }
            function testFace() { calls.push("testFace"); faceResult = "testing"; }
            property bool roundOpen: false
            property string roundResult: ""
            function openRound() { calls.push("openRound"); roundResult = "asking"; }
            function finishRound() { calls.push("finishRound"); roundOpen = false; roundResult = ""; }
            function testFinger() { calls.push("testFinger"); fingerResult = "testing"; }
            function cancel() { calls.push("cancel"); }
        }
    }
    TextInput { id: paste }
    Component { id: setupItem; Setup { width: 780; height: 640 } }
    Component { id: finishedSpy; SignalSpy { signalName: "finished" } }

    function show(properties, step) {
        var settings = createTemporaryObject(fakeSettings, test, properties || {});
        var setup = createTemporaryObject(setupItem, test, { settings: settings, reachable: true });
        if (step) setup.step = step;
        return setup;
    }
    // The person answers Linux Hello's own window: "open" for the right PIN, or how it ended.
    function answer(setup, result) {
        if (result === "open") setup.settings.roundOpen = true;
        setup.settings.roundResult = result;
    }
    // Records the face and lets the countdown run out.
    function picture(setup) {
        var countdown = part(setup, "countdown");
        countdown.second = 1;
        setup.recordFace();
        tryVerify(function () { return !countdown.counting; });
    }
    function part(setup, name) { var found = findChild(setup, name); verify(found, name); return found; }
    function type(text) { for (var c of text) keyClick(c); }

    // Plasma's Breeze, light and dark, and a high-contrast scheme.
    readonly property var schemes: [
        { window: "#eff0f1", windowText: "#232629", base: "#ffffff", text: "#232629", button: "#fcfcfc", buttonText: "#232629", highlight: "#3daee9", highlightedText: "#ffffff" },
        { window: "#202326", windowText: "#fcfcfc", base: "#141618", text: "#fcfcfc", button: "#292c30", buttonText: "#fcfcfc", highlight: "#3daee9", highlightedText: "#fcfcfc" },
        { window: "#000000", windowText: "#ffffff", base: "#000000", text: "#ffffff", button: "#000000", buttonText: "#ffffff", highlight: "#ffff00", highlightedText: "#000000" }
    ]
    function colour(text) { return Qt.color(text); }

    function test_the_pin_step_says_on_the_website_why_a_pin_is_needed() {
        var setup = show({}, "pin");
        verify(part(setup, "new-pin").activeFocus, "typing the PIN stays the first thing");
        verify(!part(setup, "why-pin-address").visible);
        part(setup, "why-pin").clicked();
        compare(setup.settings.calls, ["openAnswer why-pin"]);
        setup.settings.answerAddress = "https://linuxhello.github.io/questions.html#why-pin";
        verify(part(setup, "why-pin-address").visible);
        verify(part(setup, "why-pin-address").text.indexOf(setup.settings.answerAddress) > 0);
        setup.settings.pinJson = '{"set":true}';
        verify(!part(setup, "why-pin").visible, "a person with a PIN is not asked to choose one");
    }

    function test_the_window_takes_the_colours_of_the_desktop() {
        var setup = show({}, "pin");
        for (var scheme of schemes) {
            var system = {};
            for (var name in scheme) system[name] = colour(scheme[name]);
            setup.colours.system = system;
            compare(setup.color, system.window);
            compare(part(setup, "heading").color, system.windowText);
            compare(part(setup, "new-pin").color, system.text);
            compare(part(setup, "set-pin").background.color, system.highlight);
            // Everything can be read in all of them.
            var c = setup.colours;
            for (var pair of [[c.text, c.window], [c.text, c.raised], [c.text, c.hover], [c.fieldText, c.field], [c.quiet, c.field], [c.buttonText, c.button],
                              [c.accentText, c.accent], [c.text, c.goodField], [c.goodText, c.good], [c.wait, c.window], [c.warning, c.window]])
                verify(c.contrast(pair[0], pair[1]) >= 4.5, schemes.indexOf(scheme) + ": " + pair[0] + " on " + pair[1]);
        }
    }

    function test_the_pin_comes_first_and_only_what_works_here_is_offered() {
        compare(Steps.steps(null, null), ["welcome", "pin", "done"]);
        compare(Steps.steps([], null), ["welcome", "pin", "finger", "done"]);
        compare(Steps.steps(null, false), ["welcome", "pin", "face", "done"]);
        compare(Steps.steps(["left-thumb"], true), ["welcome", "pin", "finger", "face", "done"]);
    }

    function test_nobody_goes_past_the_pin_without_one() {
        var setup = show({});
        keyClick(Qt.Key_Return);
        compare(setup.step, "pin");
        verify(!part(setup, "next").enabled);
        setup.goOn();
        compare(setup.step, "pin");
        setup.settings.pinJson = '{"set":true}';
        verify(part(setup, "next").enabled);
        setup.goOn();
        compare(setup.step, "done");
    }

    function test_every_step_goes_back_as_far_as_the_welcome() {
        var setup = show({ pinJson: '{"set":true}', fingersJson: "[]", faceJson: '{"has":false}' }, "done");
        for (var step of ["face", "finger", "pin", "welcome"]) {
            part(setup, "back").clicked();
            compare(setup.step, step);
        }
        verify(!part(setup, "back").visible);
    }

    function test_the_list_at_the_side_goes_to_a_step_but_not_past_a_missing_pin() {
        var setup = show({ fingersJson: "[]" });
        mouseClick(part(setup, "go-finger"));
        compare(setup.step, "welcome");
        mouseClick(part(setup, "go-pin"));
        compare(setup.step, "pin");
        setup.settings.pinJson = '{"set":true}';
        mouseClick(part(setup, "go-finger"));
        compare(setup.step, "finger");
        mouseClick(part(setup, "go-welcome"));
        compare(setup.step, "welcome");
        setup.settings.fingerResult = "recording";
        mouseClick(part(setup, "go-pin"));
        compare(setup.step, "welcome", "nobody leaves while something is recorded");
    }

    function test_leaving_a_step_empties_its_fields() {
        var setup = show({}, "pin");
        part(setup, "new-pin").text = "246810";
        setup.goBack();
        compare(part(setup, "new-pin").text, "");
    }

    function test_setting_the_pin_says_to_wait_in_red_and_then_that_it_worked() {
        var setup = show({ pinResult: "running" }, "pin");
        compare(part(setup, "pin-said").text, "Type your account password in the window that opens. After that, please wait: this can take up to 40 seconds.");
        compare(part(setup, "pin-said").color, setup.colours.wait);
        verify(!part(setup, "pin-set").visible);
        setup.settings.pinResult = "success"; setup.settings.pinJson = '{"set":true}';
        verify(part(setup, "pin-set").visible);
        compare(part(setup, "pin-set").head, "Success! Your PIN is set. Well done!");
        verify(part(setup, "pin-forgotten").visible);
    }

    function test_a_finger_is_chosen_on_the_picture_of_the_hands() {
        var setup = show({ pinJson: '{"set":true}', fingersJson: '["left-thumb"]' }, "finger");
        compare(part(setup, "hands").chosen, "right-index-finger");
        waitForRendering(setup); // the step was laid out a moment ago
        mouseClick(part(setup, "left-ring-finger"), 12, 10);
        compare(part(setup, "hands").chosen, "left-ring-finger");
        compare(part(setup, "finger-name").text, "Left ring finger");
        mouseClick(part(setup, "left-thumb"));
        compare(part(setup, "hands").chosen, "left-ring-finger", "a recorded finger cannot be chosen");
        part(setup, "record-finger").clicked();
        compare(setup.settings.calls, ["openRound"], "nothing is recorded before the PIN");
        answer(setup, "open");
        compare(setup.settings.calls, ["openRound", "enrolFinger left-ring-finger"]);
    }

    function test_the_print_fills_with_every_touch() {
        var setup = show({ pinJson: '{"set":true}', fingersJson: "[]", fingerResult: "recording", fingerProgress: '{"step":"lift","done":2,"needed":8}' }, "finger");
        var print = part(setup, "print");
        verify(print.visible && !part(setup, "finger-form").visible);
        compare(print.share, 0.25);
        setup.settings.fingerProgress = '{"step":"too-short","done":2,"needed":8}';
        verify(print.missed);
        setup.settings.fingerProgress = '{"step":"passed","done":8,"needed":8}';
        compare(print.share, 1); verify(!print.missed && !print.complete, "not before the Agent says so");
        setup.settings.fingerResult = "recorded";
        verify(print.complete);
        compare(part(setup, "finger-said").text, "Done. The finger is recorded.");
    }

    function test_the_arrow_keys_go_through_the_fingers_and_skip_a_recorded_one() {
        var setup = show({ pinJson: '{"set":true}', fingersJson: '["right-thumb"]' }, "finger");
        part(setup, "hands").forceActiveFocus();
        keyClick(Qt.Key_Left);
        compare(part(setup, "hands").chosen, "left-thumb");
        keyClick(Qt.Key_Right); keyClick(Qt.Key_Right);
        compare(part(setup, "hands").chosen, "right-middle-finger");
    }

    function test_every_finger_of_the_agent_is_on_the_picture() {
        var setup = show({ pinJson: '{"set":true}', fingersJson: "[]" }, "finger");
        var hands = part(setup, "hands");
        compare(hands.addable.length, 10);
        for (var name of hands.addable) verify(hands.order.indexOf(name) >= 0 && part(setup, name).enabled, name);
    }

    function proven(extra) {
        var setup = show(Object.assign({ pinJson: '{"set":true}', fingersJson: "[]", faceJson: '{"has":false}' }, extra || {}), "pin");
        part(setup, "try-pin").clicked();
        compare(setup.settings.calls, ["openRound"]);
        verify(!setup.pinWorks && part(setup, "test-said").text.indexOf("in the window") > 0);
        answer(setup, "open");
        verify(setup.pinWorks);
        setup.settings.calls = [];
        return setup;
    }

    function test_the_pin_that_was_tried_out_serves_a_whole_round() {
        var setup = proven();
        verify(part(setup, "pin-works").head.indexOf("It works") === 0);
        setup.goOn();
        setup.recordFinger();
        compare(setup.settings.calls, ["enrolFinger right-index-finger"]);
        setup.settings.fingerResult = "recorded";
        verify(!part(setup, "finger-form").visible, "first the finished print");
        compare(part(setup, "print").complete, true);
        tryCompare(setup.settings, "fingerResult", "testing");
        compare(part(setup, "finger-said").text, "Now try it out: touch the sensor once more with this finger.");
        verify(part(setup, "skip-test").visible && !part(setup, "another-finger").visible);
        verify(!part(setup, "print").complete, "grey: one more touch is needed");
        tryCompare(part(setup, "print"), "shown", 0);
        compare(part(setup, "print").Accessible.name, "Not tested yet");
        setup.settings.fingerResult = "failure: not-recognised";
        verify(!part(setup, "print").complete && part(setup, "print").missed && part(setup, "test-again").visible);
        part(setup, "test-again").clicked();
        setup.settings.fingerResult = "recognised";
        verify(part(setup, "finger-said").text.indexOf("It works.") === 0 && !part(setup, "test-again").visible);
        verify(part(setup, "print").complete, "green: the finger works");
        tryCompare(part(setup, "print"), "shown", 1);
        part(setup, "another-finger").clicked();
        verify(part(setup, "finger-form").visible);
        compare(part(setup, "finger-said").text, "");
        setup.settings.calls = [];
        setup.recordFinger();
        setup.settings.fingerResult = "failure: duplicate";
        picture(setup);
        compare(setup.settings.calls, ["enrolFinger right-index-finger", "enrolFace"]);
        setup.finished();
        verify(!setup.settings.roundOpen, "closing the window ends the round");
    }

    function test_a_change_that_comes_too_late_asks_for_the_pin_again() {
        var setup = proven();
        setup.goOn(); setup.recordFinger();
        setup.settings.roundOpen = false;
        setup.settings.fingerResult = "round-closed";
        setup.settings.calls = [];
        tryCompare(setup.settings, "roundResult", "asking");
        compare(setup.settings.calls, ["openRound"], "nothing more is recorded without the PIN");
        verify(part(setup, "finger-said").text.indexOf("without your PIN is over") > 0);
        answer(setup, "open");
        compare(setup.settings.calls, ["openRound", "enrolFinger right-index-finger"]);
    }

    function test_trying_out_the_pin_can_be_left() {
        var setup = show({ pinJson: '{"set":true}' }, "pin");
        part(setup, "try-pin").clicked();
        verify(!part(setup, "next").enabled, "the window waits for the person");
        answer(setup, "cancelled: ");
        verify(!setup.pinWorks && part(setup, "try-pin").visible);
        compare(part(setup, "test-said").text, "Nothing was changed.");
        verify(part(setup, "next").enabled, "the test can be left out");
    }

    function test_the_penguin_is_there() {
        tryCompare(part(show({}), "penguin"), "status", Image.Ready);
    }

    function test_the_whole_way_works_with_the_keyboard() {
        var setup = show({ fingersJson: "[]", faceJson: '{"has":false}' });
        keyClick(Qt.Key_Return);
        type("246810"); keyClick(Qt.Key_Return);
        type("246810"); keyClick(Qt.Key_Return);
        compare(setup.settings.calls, ["setPin 246810"]);
        setup.settings.pinResult = "success"; setup.settings.pinJson = '{"set":true}';
        keyClick(Qt.Key_Return);
        compare(setup.settings.calls[1], "openRound");
        answer(setup, "open");
        keyClick(Qt.Key_Return);
        compare(setup.step, "finger");
        part(setup, "record-finger").forceActiveFocus(); keyClick(Qt.Key_Return);
        compare(setup.settings.calls[2], "enrolFinger right-index-finger", "the PIN is not asked for twice in a row");
        setup.settings.fingerResult = "recorded"; setup.settings.fingersJson = '["right-index-finger"]';
        tryVerify(function () { return setup.settings.calls[3] === "testFinger"; });
        setup.settings.fingerResult = "recognised";
        keyClick(Qt.Key_Return);
        compare(setup.step, "face");
        part(setup, "countdown").second = 1;
        keyClick(Qt.Key_Return);
        tryVerify(function () { return setup.settings.calls.length === 5; });
        compare(setup.settings.calls[4], "enrolFace", "one PIN for the finger and the face");
    }

    function test_two_different_pins_or_a_broken_rule_never_reach_the_agent() {
        for (var pins of [["246810", "246811"], ["2468", "2468"], ["abcdef", "abcdef"]]) {
            var setup = show({}, "pin");
            part(setup, "new-pin").text = pins[0];
            part(setup, "again").text = pins[1];
            verify(part(setup, "pin-said").text !== "", "it says why");
            verify(!part(setup, "set-pin").enabled);
            setup.savePin();
            compare(setup.settings.calls.length, 0);
        }
    }

    function test_the_pin_that_is_still_being_typed_is_not_called_different() {
        var setup = show({}, "pin");
        part(setup, "new-pin").text = "246810";
        compare(part(setup, "pin-said").text, "");
    }

    function test_no_field_keeps_a_pin() {
        var setup = show({ fingersJson: "[]", faceJson: '{"has":false}' }, "pin");
        part(setup, "new-pin").text = "246810"; part(setup, "again").text = "246810";
        setup.savePin();
        compare(part(setup, "new-pin").text + part(setup, "again").text, "");
        for (var name of ["new-pin", "again"])
            compare(part(setup, name).echoMode, TextInput.Password, name);
    }

    // What the computer lacks is no news for somebody who has just finished; System Settings says it on the page Face (#911).
    function test_the_last_page_says_nothing_of_what_the_computer_lacks() {
        var setup = show({ pinJson: '{"set":true}' }, "done");
        verify(part(setup, "summary-pin").visible);
        verify(!findChild(setup, "summary-face") && !findChild(setup, "summary-finger"));
    }

    function test_the_face_step_appears_by_itself_once_howdy_is_there() {
        var setup = show({ pinJson: '{"set":true}' }, "done");
        var clock = part(setup, "face-appears");
        verify(clock.running);
        clock.triggered();
        compare(setup.settings.calls, ["refresh"]);
        compare(setup.list.indexOf("face"), -1);
        setup.settings.faceJson = '{"has":false}';
        verify(!clock.running, "nothing is left to ask");
        verify(setup.list.indexOf("face") > 0);
        compare(setup.step, "done", "the person is not moved");
        tryVerify(function () { return findChild(setup, "summary-face") !== null; });
        setup.settings.faceJson = "null"; setup.reachable = false;
        verify(!clock.running);
    }

    function test_a_finger_and_the_face_can_be_skipped() {
        var setup = show({ pinJson: '{"set":true}', fingersJson: "[]", faceJson: '{"has":false}' }, "finger");
        compare(part(setup, "next").text, "Skip");
        setup.goOn();
        compare(setup.step, "face");
        compare(part(setup, "next").text, "Skip");
        setup.goOn();
        compare(setup.step, "done");
        compare(["pin", "finger", "face"].map(function (step) { return part(setup, "summary-" + step).text; }), ["Works from now on", "Skipped", "Skipped"]);
        verify(part(setup, "go-finger").skipped && !part(setup, "go-pin").skipped);
        verify(part(setup, "go-finger").Accessible.name.indexOf(", skipped") > 0);
        part(setup, "add-finger").clicked();
        compare(setup.step, "finger", "it is not too late");
        verify(!part(setup, "go-finger").skipped && !part(setup, "go-face").skipped);
    }

    function test_nobody_leaves_a_step_while_something_is_recorded() {
        var setup = show({ pinJson: '{"set":true}', fingersJson: "[]", fingerResult: "recording", fingerProgress: '{"step":"lift","done":2,"needed":5}' }, "finger");
        verify(!part(setup, "next").enabled);
        verify(!part(setup, "later").visible, "Skip is enough");
        setup.goOn();
        compare(setup.step, "finger");
        compare(part(setup, "finger-said").text, "Good. Lift your finger and touch again.");
        setup.settings.fingerResult = "failure: duplicate";
        verify(part(setup, "next").enabled);
        compare(part(setup, "finger-said").text, "That finger is already recorded, for you or for someone else.");
    }

    function test_a_window_that_was_closed_and_a_face_that_does_not_match_are_told_apart() {
        var setup = show({ pinJson: '{"set":true}', faceJson: '{"has":true}' }, "face");
        part(setup, "record-face").clicked();
        answer(setup, "cancelled: ");
        compare(setup.settings.calls, ["openRound"]);
        compare(part(setup, "face-said").text, "Nothing was changed.");
        part(setup, "test-face").clicked();
        setup.settings.faceResult = "failure: not-recognised";
        compare(part(setup, "face-said").text, "Not recognised.");
    }

    function test_the_end_says_what_is_set_up() {
        var both = show({ pinJson: '{"set":true}', fingersJson: '["left-thumb"]', faceJson: '{"has":true}' }, "done");
        compare(["pin", "finger", "face"].map(function (step) { return part(both, "summary-" + step).text; }), ["Works from now on", "One finger", "Recorded"]);
        verify(!part(both, "add-finger").visible);
        both.height = 690; // as in Main.qml
        tryVerify(function () { var end = part(both, "last-words"); return end.mapToItem(both, 0, end.height).y <= part(both, "next").mapToItem(both, 0, 0).y - 12; }, 1000, "all of it shows");
        verify(part(both, "login-order").words.indexOf("Type your PIN once. After that, until the next start, your finger and your face are enough.") === 0);
        verify(part(both, "login-order").words.indexOf("press Enter in the empty field first, then touch the sensor or look at the camera") > 0);
        verify(!part(show({ pinJson: '{"set":true}' }, "done"), "login-order").visible, "nothing to say with a PIN alone");
        var spy = createTemporaryObject(finishedSpy, test, { target: both });
        part(both, "next").clicked();
        compare(spy.count, 1);
    }

    function test_without_the_agent_it_says_so_and_goes_nowhere() {
        var setup = show({});
        setup.reachable = false;
        verify(part(setup, "not-running").visible);
        verify(!part(setup, "next").enabled);
        verify(part(setup, "later").enabled);
    }

    // The real window, with the stand-ins for the Agent Link: `mode` is what the Agent answers.
    function open(file, mode) {
        var component = Qt.createComponent("../qml/" + file);
        compare(component.status, Component.Ready, component.errorString());
        var ends = [];
        var window = component.createObject(null, { patience: 300, quit: function () { ends.push("quit"); }, leave: function () { ends.push("leave"); } });
        var link = window.data.filter(function (o) { return o.standIn === "link"; })[0];
        var settings = window.data.filter(function (o) { return o.standIn === "settings"; })[0];
        settings.answer = mode;
        return { window: window, link: link, settings: settings, ends: ends };
    }

    function test_a_first_run_opens_only_for_a_person_without_a_pin() {
        var none = open("FirstRun.qml", '{"set":false}');
        verify(!none.window.visible);
        none.link.reachable = true;
        verify(none.window.visible);
        wait(400);
        compare(none.ends, [], "it does not run out of patience once it is open");
        var set = open("FirstRun.qml", '{"set":true}');
        set.link.reachable = true;
        verify(!set.window.visible);
        compare(set.ends, ["leave"]);
        none.window.destroy(); set.window.destroy();
    }

    function test_a_first_run_without_the_agent_ends_and_shows_nothing() {
        var run = open("FirstRun.qml", "null");
        tryCompare(run.ends, "length", 1);
        compare(run.ends, ["leave"]);
        verify(!run.window.visible);
        run.window.destroy();
    }

    Component { id: other; Window { width: 100; height: 100; flags: Qt.Window; transientParent: null } }

    function test_the_window_takes_the_keyboard_back_from_the_starting_desktop() {
        var run = open("FirstRun.qml", '{"set":false}');
        run.link.reachable = true;
        tryVerify(function () { return run.window.active; });
        var desktop = createTemporaryObject(other, test);
        desktop.visible = true;
        desktop.requestActivate();
        tryCompare(run.window, "comebacks", 1);
        tryVerify(function () { return run.window.visible; });
        compare(run.ends, [], "hiding for a moment ends nothing");
        run.window.destroy();
    }

    // KDE's window for the account password opens while the desktop may still be starting. The password must not go here.
    function test_a_window_that_the_setup_waits_for_keeps_the_keyboard() {
        var run = open("FirstRun.qml", '{"set":false}');
        run.link.reachable = true;
        tryVerify(function () { return run.window.active; });
        run.settings.pinResult = "running";
        var password = createTemporaryObject(other, test);
        password.visible = true;
        password.requestActivate();
        tryVerify(function () { return password.active; });
        wait(400);
        compare(run.window.comebacks, 0);
        verify(password.active && run.window.visible);
        run.window.destroy();
    }

    function test_nothing_is_typed_into_the_pin_fields_while_the_password_is_asked_for() {
        var setup = show({}, "pin");
        for (var name of ["new-pin", "again"]) {
            var field = part(setup, name);
            verify(!field.readOnly);
            setup.settings.pinResult = "running";
            field.forceActiveFocus();
            type("secret");
            compare(field.text, "", name);
            setup.settings.pinResult = "";
        }
    }

    function test_opened_by_hand_it_always_shows() {
        var run = open("Main.qml", '{"set":true}');
        verify(run.window.visible);
        run.link.reachable = true;
        verify(run.window.visible);
        compare(run.ends, []);
        run.window.destroy();
    }

    function test_three_seconds_to_get_ready_before_the_camera_starts() {
        var setup = show({ pinJson: '{"set":true}', faceJson: '{"has":false}' }, "face");
        var countdown = part(setup, "countdown");
        countdown.second = 200;
        setup.recordFace();
        verify(!countdown.counting && setup.busy, "the PIN first");
        answer(setup, "open");
        setup.settings.calls = [];
        compare(countdown.text, "3");
        compare(setup.settings.calls, [], "the camera waits");
        verify(setup.busy, "and nothing else starts meanwhile");
        tryCompare(countdown, "text", "2");
        tryCompare(countdown, "text", "1");
        tryVerify(function () { return setup.settings.calls.length === 1; });
        compare(setup.settings.calls, ["enrolFace"]);
        // Leaving the step ends it.
        setup.settings.faceResult = "failure: no-face";
        setup.settings.calls = [];
        setup.recordFace();
        setup.step = "pin";
        wait(700);
        compare(setup.settings.calls, []);
    }
}
