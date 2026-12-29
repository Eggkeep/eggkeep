// What the passkey prompt shows and does, with a request the test controls. Run by tests/window.rs,
// which also puts a stand-in for the Agent Link on the import path, for Main.qml.
import QtQuick
import QtTest
import "../qml"

TestCase {
    id: test
    name: "Prompt"
    width: 600
    height: 900
    when: windowShown
    visible: true

    Component {
        id: fakeRequest
        QtObject {
            property string website: "bank.example"
            property string phase: "waiting"
            property bool fingerprint: false
            property bool fingerprintStarting: false
            property bool pin: false
            property string accountsJson: ""
            property int chosen: -1
            property bool secondPasskey: false
            property bool newPasskey: false
            property bool pinPaused: false
            property string pinReason: ""
            property bool pinWrong: false
            property string coloursJson: ""
            property var calls: []
            property int asked: 0
            function choose(number) { calls.push("choose " + number); }
            function askMethods() { asked++; }
            function refuse() { calls.push("refuse"); phase = "sending"; }
            function sendPin(pin) { calls.push("pin " + pin); phase = "sending"; }
        }
    }
    Component { id: promptItem; Prompt { width: 480 } }
    Component { id: finishedSpy; SignalSpy { signalName: "finished" } }

    function show(properties) {
        var request = createTemporaryObject(fakeRequest, test, properties || {});
        return createTemporaryObject(promptItem, test, { request: request });
    }

    function hint(properties) { return findChild(show(properties), "hint").text; }

    function test_the_window_shows_the_whole_website_name() {
        // The longest name a request may carry; its end says whose site it is.
        var name = "bank.example." + "a".repeat(253 - 26) + ".evil.example";
        compare(name.length, 253);
        var prompt = show({ website: name });
        var shown = findChild(prompt, "website");
        compare(shown.text, name);
        verify(!shown.truncated);
        verify(shown.lineCount > 1);
        verify(shown.contentWidth <= shown.width);
        verify(prompt.implicitHeight >= shown.contentHeight);
    }

    function test_the_website_is_shown_as_plain_text() {
        var shown = findChild(show({ website: "<b>bank</b>.example" }), "website");
        compare(shown.textFormat, Text.PlainText);
        var plain = findChild(show({ website: "bank.example" }), "website");
        verify(shown.contentWidth > plain.contentWidth, "the markup is visible as text");
    }

    function test_a_touch_is_asked_for_only_while_the_reader_runs() {
        verify(hint({ fingerprint: true, pin: true }).indexOf("Touch") === 0);
        verify(hint({ fingerprint: true }).indexOf("Touch") === 0);
        verify(hint({ pin: true }).indexOf("Touch") === -1);
        verify(hint({}).indexOf("Touch") === -1);
        verify(hint({ fingerprint: true, phase: "sent" }).indexOf("Touch") === -1);
    }

    function test_the_pin_field_is_there_only_when_a_pin_is_taken() {
        verify(!findChild(show({ fingerprint: true }), "field").visible);
        var prompt = show({ pin: true });
        var field = findChild(prompt, "field");
        verify(field.visible);
        compare(field.echoMode, TextInput.Password);
        field.text = "246810";
        mouseClick(findChild(prompt, "send"));
        compare(prompt.request.calls, ["pin 246810"]);
        compare(field.text, "", "the PIN is not left in the field");
        verify(!field.visible);
        // A second press sends nothing more.
        prompt.submit();
        compare(prompt.request.calls.length, 1);
    }

    function test_each_way_to_answer_has_its_picture_and_only_while_it_can_answer() {
        var ways = [[true, true], [true, false], [false, true], [false, false]];
        for (var way of ways) {
            var prompt = show({ fingerprint: way[0], pin: way[1] });
            compare(findChild(prompt, "fingerPicture").visible, way[0]);
            compare(findChild(prompt, "pinPicture").visible, way[1]);
            compare(findChild(prompt, "busy").visible, !way[0] && !way[1]);
        }
        var sent = show({ fingerprint: true, pin: true, phase: "sent" });
        verify(!findChild(sent, "fingerPicture").visible, "nothing asks for a finger while the PIN is checked");
        verify(!findChild(sent, "pinPicture").visible);
        verify(findChild(sent, "busy").visible);
    }

    function test_a_reader_that_starts_shows_a_turning_ring_and_asks_for_no_touch() {
        var prompt = show({ fingerprintStarting: true, pin: true });
        verify(findChild(prompt, "fingerCard").visible);
        verify(findChild(prompt, "readerStarts").visible);
        compare(findChild(prompt, "hint").text.indexOf("Touch"), -1, "a touch would be lost");
        verify(findChild(prompt, "field").visible, "the PIN does not wait for the reader");
        prompt.request.fingerprintStarting = false;
        prompt.request.fingerprint = true;
        verify(!findChild(prompt, "readerStarts").visible);
        verify(findChild(prompt, "hint").text.indexOf("Touch") === 0);
    }

    function test_the_pin_and_its_button_are_together_and_refusing_is_apart() {
        var prompt = show({ fingerprint: true, pin: true });
        wait(50);
        var card = findChild(prompt, "pinCard"), send = findChild(prompt, "send"), refuse = findChild(prompt, "refuse");
        verify(send.mapToItem(card, 0, 0).y > findChild(prompt, "field").mapToItem(card, 0, 0).y);
        verify(send.mapToItem(card, 0, send.height).y <= card.height);
        verify(refuse.mapToItem(prompt, 0, 0).y >= card.mapToItem(prompt, 0, card.height).y);
    }

    // Made on 3 and 4 December 2026, at noon UTC.
    readonly property var two: [
        { name: "alice@work.example", displayName: "Alice", createdAt: 1796385600 },
        { name: "", displayName: "", createdAt: 1796299200 }
    ]

    function test_the_person_picks_the_account_before_anything_else_is_asked() {
        var prompt = show({ accountsJson: JSON.stringify(two), pin: true });
        var list = findChild(prompt, "accounts");
        verify(list.visible);
        verify(findChild(prompt, "hint").text.indexOf("Choose") === 0);
        verify(!findChild(prompt, "field").visible, "no PIN before the choice");
        compare(prompt.request.asked, 0);
        wait(50);
        var first = findChild(list, "account0");
        compare(findChild(first, "title").text, "alice@work.example");
        compare(findChild(first, "detail").text, "Alice · Passkey made on 2026-12-04");
        var second = findChild(list, "account1");
        compare(findChild(second, "title").text, "Account without a name");
        mouseClick(second);
        mouseClick(first);
        compare(prompt.request.calls, ["choose 1"], "one choice for a request");
        verify(list.visible, "until the Agent has taken it");
        prompt.request.chosen = 1;
        verify(!list.visible);
        compare(findChild(prompt, "account").text, "Account: Account without a name");
        verify(findChild(prompt, "field").visible);
        tryVerify(function () { return prompt.request.asked === 1; }, 500, "at once");
    }

    function test_the_account_can_be_picked_with_the_keyboard() {
        var prompt = show({ accountsJson: JSON.stringify(two) });
        findChild(prompt, "accounts").forceActiveFocus();
        wait(50);
        keyClick(Qt.Key_Down);
        keyClick(Qt.Key_Return);
        compare(prompt.request.calls, ["choose 1"]);
    }

    function test_an_account_name_is_plain_text_and_stays_in_its_row() {
        var name = "<b>alice</b>" + "a".repeat(300);
        var rows = [{ name: name, displayName: "", createdAt: 0 }, two[0]];
        var prompt = show({ accountsJson: JSON.stringify(rows) });
        wait(50);
        var room = prompt.implicitHeight;
        var title = findChild(findChild(prompt, "account0"), "title");
        compare(title.textFormat, Text.PlainText);
        verify(title.contentWidth <= title.width);
        prompt.request.chosen = 0;
        var picked = findChild(prompt, "account");
        compare(picked.textFormat, Text.PlainText);
        compare(picked.text, "Account: " + name);
        wait(50);
        verify(prompt.implicitHeight <= room, "the window keeps the size it opened with");
    }

    function test_many_accounts_scroll_in_a_window_of_limited_height() {
        var many = Array(128).fill(two[0]);
        var prompt = show({ accountsJson: JSON.stringify(many) });
        wait(50);
        var list = findChild(prompt, "accounts");
        verify(list.contentHeight > list.height);
        verify(prompt.implicitHeight < 560);
    }

    function test_refusing_is_possible_before_the_choice() {
        var prompt = show({ accountsJson: JSON.stringify(two) });
        prompt.refuse();
        compare(prompt.request.calls, ["refuse"]);
    }

    function test_the_window_takes_the_colours_of_the_desktop_or_its_own() {
        var prompt = show({ pin: true, fingerprint: true });
        compare(prompt.color, "#1f2e45");
        compare(findChild(prompt, "website").color, "#ffffff");
        // Plasma's Breeze, light and dark, and a high-contrast scheme.
        for (var scheme of [["#eff0f1", "#232629", "#ffffff", "#232629", "#fcfcfc", "#232629", "#3daee9", "#ffffff"],
                            ["#202326", "#fcfcfc", "#141618", "#fcfcfc", "#292c30", "#fcfcfc", "#3daee9", "#fcfcfc"],
                            ["#000000", "#ffffff", "#000000", "#ffffff", "#000000", "#ffffff", "#ffff00", "#000000"], null]) {
            if (scheme) {
                var names = ["window", "windowText", "base", "text", "button", "buttonText", "highlight", "highlightedText"], colours = {};
                names.forEach(function (name, i) { colours[name] = scheme[i]; });
                prompt.request.coloursJson = JSON.stringify(colours);
                compare(prompt.color, scheme[0]);
                compare(findChild(prompt, "website").color, scheme[1]);
                compare(findChild(prompt, "field").color, scheme[3]);
                compare(findChild(prompt, "send").background.color, scheme[6]);
            } else {
                prompt.request.coloursJson = "";
                compare(prompt.color, "#1f2e45");
            }
            var c = prompt.colours;
            for (var pair of [[c.text, c.window], [c.text, c.raised], [c.text, c.hover], [c.fieldText, c.field], [c.quiet, c.field], [c.accentText, c.accent]])
                verify(c.contrast(pair[0], pair[1]) >= 4.5, scheme + ": " + pair[0] + " on " + pair[1]);
        }
    }

    function test_a_new_passkey_is_not_called_one_the_person_has() {
        compare(findChild(show({ pin: true }), "what").text, "A website asks for your passkey");
        var what = findChild(show({ pin: true, newPasskey: true }), "what");
        compare(what.text, "A website wants to make a new passkey for you");
        verify(what.x + what.implicitWidth <= what.parent.width);
    }

    function test_the_reminder_of_a_second_passkey_is_shown_and_stops_nothing() {
        verify(!findChild(show({ pin: true }), "reminder").visible);
        var prompt = show({ pin: true, secondPasskey: true });
        wait(50);
        verify(findChild(prompt, "reminder").visible);
        var text = findChild(prompt, "reminderText");
        verify(text.text.indexOf("second passkey") > 0);
        verify(text.contentWidth <= text.width && text.contentHeight <= text.parent.height);
        findChild(prompt, "field").text = "246810";
        prompt.submit();
        compare(prompt.request.calls, ["pin 246810"]);
    }

    function test_a_paused_pin_is_said_and_a_finger_still_answers() {
        verify(!findChild(show({ pin: true }), "paused").visible);
        var prompt = show({ pinPaused: true });
        wait(50);
        verify(findChild(prompt, "paused").visible);
        var text = findChild(prompt, "pausedText");
        verify(text.text.indexOf("locked for your protection") > 0);
        verify(text.contentWidth <= text.width && text.contentHeight <= text.parent.height);
        verify(!findChild(prompt, "field").visible);
        compare(findChild(prompt, "hint").text, "Your PIN is locked for now.");
        verify(!findChild(prompt, "busy").visible, "nothing is on its way");
        var room = prompt.implicitHeight;
        prompt.request.fingerprint = true;
        wait(50);
        verify(findChild(prompt, "hint").text.indexOf("Touch") === 0);
        verify(findChild(prompt, "paused").visible, "it still says why there is no field");
        compare(prompt.implicitHeight, room);
        prompt.refuse();
        compare(prompt.request.calls, ["refuse"]);
    }

    function test_the_window_names_the_page_of_answers_as_plain_text() {
        var page = "More information: linuxhello.github.io/questions.html";
        for (var paused of [false, true]) {
            var prompt = show({ website: "asks.example", pin: !paused, pinPaused: paused });
            wait(50);
            var line = findChild(prompt, "answers");
            compare(line.text, paused ? page + "#pin-paused" : page);
            compare(line.textFormat, Text.PlainText);
            compare(line.lineCount, 1);
            verify(line.contentWidth <= line.width, line.contentWidth);
            // It must not pass for the website that asks.
            verify(line.font.pixelSize < findChild(prompt, "website").font.pixelSize);
            var refuse = findChild(prompt, "refuse");
            verify(line.mapToItem(prompt, 0, 0).y >= refuse.mapToItem(prompt, 0, refuse.height).y);
        }
    }

    function test_the_window_says_what_the_pin_is_for() {
        var codes = ["finger-add", "finger-delete", "face-add", "face-delete", "fingers-and-face", "passkey-list", "policy-change", "something-new"];
        var seen = [];
        for (var code of codes) {
            var prompt = show({ website: "", pinReason: code, pin: true });
            var shown = findChild(prompt, "website");
            verify(shown.text !== "" && shown.text.indexOf(code) === -1, code);
            verify(!shown.truncated);
            verify(seen.indexOf(shown.text) === -1, "each has a sentence of its own: " + code);
            seen.push(shown.text);
            compare(findChild(prompt, "what").text, "Linux Hello asks for your PIN");
            compare(findChild(prompt, "refuse").text, "Cancel");
            verify(findChild(prompt, "field").visible);
        }
        compare(findChild(show({ pin: true }), "refuse").text, "Refuse", "a website is refused");
    }

    function test_a_wrong_pin_is_said_and_asked_for_again() {
        var prompt = show({ website: "", pinReason: "finger-add", pin: true });
        var field = findChild(prompt, "field");
        var height = prompt.implicitHeight;
        field.text = "000000";
        prompt.submit();
        prompt.request.phase = "sent";
        verify(!field.visible);
        // It goes on asking how the question stands, which it does not for a passkey.
        var asked = prompt.request.asked;
        tryVerify(function () { return prompt.request.asked > asked; });
        // What the Agent Link does when the question has a new number.
        prompt.request.pinWrong = true;
        prompt.request.phase = "waiting";
        verify(findChild(prompt, "hint").text.indexOf("Wrong PIN") === 0);
        verify(field.visible && field.activeFocus);
        compare(field.text, "");
        compare(prompt.implicitHeight, height, "the window keeps its size");
        field.text = "246810";
        prompt.submit();
        compare(prompt.request.calls, ["pin 000000", "pin 246810"]);
    }

    function test_no_finger_is_offered_for_a_page() {
        // In the order in which the Agent Link says it.
        var prompt = show({ website: "", phase: "" });
        prompt.request.pinReason = "finger-add";
        prompt.request.pin = true;
        prompt.request.phase = "waiting";
        verify(findChild(prompt, "field").activeFocus, "the person can type at once");
        verify(!findChild(prompt, "fingerCard").visible);
        compare(findChild(prompt, "hint").text, "Type your Linux Hello PIN.");
        // Escape cancels.
        keyClick(Qt.Key_Escape);
        compare(prompt.request.calls, ["refuse"]);
    }

    function test_an_empty_pin_is_not_sent() {
        var prompt = show({ pin: true });
        verify(!findChild(prompt, "send").enabled);
        prompt.submit();
        compare(prompt.request.calls, []);
    }

    function test_refusing_is_possible_until_the_request_ends() {
        var phases = { waiting: true, sent: true, sending: false };
        for (var phase in phases) {
            var prompt = show({ phase: phase });
            compare(findChild(prompt, "refuse").enabled, phases[phase], phase);
            prompt.refuse();
            compare(prompt.request.calls, phases[phase] ? ["refuse"] : [], phase);
        }
    }

    function test_the_window_closes_when_nothing_waits() {
        for (var phase of ["failed", "refused"]) {
            var prompt = show({});
            var spy = createTemporaryObject(finishedSpy, test, { target: prompt });
            prompt.request.phase = "sent";
            compare(spy.count, 0);
            prompt.request.phase = phase;
            compare(spy.count, 1, phase);
        }
    }

    Component { id: other; Window { width: 100; height: 100; flags: Qt.Window; transientParent: null } }

    function test_the_window_comes_back_when_another_takes_its_place() {
        // As Chromium does with its own box, just after this window opened (#735).
        var component = Qt.createComponent("../qml/Main.qml");
        var window = createTemporaryObject(component, test, { quit: function () {} });
        tryVerify(function () { return window.active; });
        var thief = createTemporaryObject(other, test);
        for (var i = 1; i <= window.most; i++) {
            thief.visible = true;
            thief.requestActivate();
            tryCompare(window, "comebacks", i);
            tryVerify(function () { return window.visible; });
            window.requestActivate();
            tryVerify(function () { return window.active; });
        }
        // Then it leaves the place to the other one.
        thief.requestActivate();
        tryVerify(function () { return !window.active; });
        wait(400);
        compare(window.comebacks, window.most);
        verify(window.visible);
    }

    function test_the_window_stays_where_it_is_once_it_has_been_open_for_a_while() {
        var component = Qt.createComponent("../qml/Main.qml");
        var window = createTemporaryObject(component, test, { quit: function () {}, settle: 100 });
        tryVerify(function () { return window.active; });
        wait(200);
        var thief = createTemporaryObject(other, test);
        thief.visible = true;
        thief.requestActivate();
        tryVerify(function () { return !window.active; });
        wait(400);
        compare(window.comebacks, 0);
    }

    function test_a_typed_pin_survives_a_comeback() {
        var component = Qt.createComponent("../qml/Main.qml");
        var window = createTemporaryObject(component, test, { quit: function () {} });
        var prompt = findChild(window, "prompt");
        prompt.request.pin = true;
        var field = findChild(prompt, "field");
        field.text = "24";
        window.away = true;
        window.away = false;
        tryVerify(function () { return window.visible; });
        compare(field.text, "24");
        verify(field.focus);
        compare(prompt.request.calls.indexOf("refuse"), -1);
    }

    function test_the_window_opens_only_when_it_knows_the_website() {
        // The compositor keeps the size a window opens with. One that opened before the Agent had
        // answered cut off a long name in the test VM.
        var component = Qt.createComponent("../qml/Main.qml");
        var window = createTemporaryObject(component, test, { quit: function () {} });
        var prompt = findChild(window, "prompt");
        verify(window.visible);
        prompt.request.phase = "";
        verify(!window.visible);
        prompt.request.website = "bank.example." + "a".repeat(253 - 26) + ".evil.example";
        prompt.request.phase = "waiting";
        verify(window.visible);
        verify(window.height >= prompt.implicitHeight);
    }

    function test_the_window_needs_no_more_room_once_it_is_open() {
        var prompt = show({});
        // Qt lays a column out anew just before it draws, so each step waits for that.
        wait(50);
        var room = prompt.implicitHeight;
        verify(room > 100);
        for (var change of [["pin", true], ["fingerprintStarting", true], ["fingerprint", true], ["phase", "sent"]]) {
            prompt.request[change[0]] = change[1];
            wait(50);
            compare(prompt.implicitHeight, room, change[0]);
        }
    }

    function test_what_to_do_is_one_whole_line_in_a_wide_font() {
        var prompt = show({ pin: true, fingerprint: true });
        var hint = findChild(prompt, "hint");
        var before = hint.height;
        verify(hint.contentWidth + 2 * hint.text.length > hint.width, "too wide without smaller letters");
        hint.font.letterSpacing = 2;
        wait(50);
        compare(hint.lineCount, 1);
        verify(hint.contentWidth <= hint.width, hint.contentWidth);
        compare(hint.height, before);
    }

    function test_the_real_window_loads_its_request_and_closing_it_refuses() {
        var component = Qt.createComponent("../qml/Main.qml");
        compare(component.status, Component.Ready, component.errorString());
        var quits = 0;
        var window = createTemporaryObject(component, test, { quit: function () { quits++; } });
        var prompt = findChild(window, "prompt");
        compare(prompt.request.calls[0], "load");
        compare(findChild(prompt, "website").text, "stand-in.example");
        // At once, not only after the first second.
        tryVerify(function () { return prompt.request.calls.indexOf("askMethods") > 0; }, 500);
        window.close();
        verify(window.visible, "it stays until the refusal is sent");
        compare(prompt.request.calls[prompt.request.calls.length - 1], "refuse");
        compare(quits, 0);
        prompt.request.phase = "refused";
        compare(quits, 1);
    }
}
