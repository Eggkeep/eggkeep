// The frame that every settings page has, and the pages themselves, with stand-ins for the Agent Link that run.sh puts on
// the import path (#786).
import QtQuick
import QtTest
import "../ui"

TestCase {
    id: test
    name: "Page"
    width: 700
    height: 700
    visible: true
    when: windowShown

    Component { id: framed; Page { width: 700; height: 700; picture: "pin"; Text { objectName: "mine"; text: "mine" } } }

    function open(name, settings) {
        var made = Qt.createComponent("../ui/" + name + ".qml");
        compare(made.status, Component.Ready, made.errorString());
        var page = createTemporaryObject(made, test, { width: 700, height: 700 });
        for (var key in settings || {}) page.settings[key] = settings[key];
        page.link.reachable = true;
        return page;
    }

    function test_a_page_says_when_linux_hello_is_not_running() {
        var page = createTemporaryObject(framed, test);
        var state = findChild(page, "agent-state");
        verify(state.visible);
        verify(state.text.indexOf("not running") > 0);
        page.link.reachable = true;
        verify(!state.visible, "only the overview says that it runs");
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
        compare(findChild(page, "agent-state").text, "Linux Hello is running.");
        compare(findChild(page, "summary-pin").text, "Your PIN is set.");
        compare(findChild(page, "summary-fingerprint").text, "One finger is recorded.");
        verify(findChild(page, "summary-face").text.indexOf("cannot be used") > 0);
    }

    function test_a_page_for_something_missing_stays_and_says_what_is_missing() {
        verify(findChild(open("kcm_linuxhello_fingerprint", { fingersJson: "null" }), "no-reader").visible);
    }

    function test_the_passkey_page_asks_for_a_pin_first() {
        var page = open("kcm_linuxhello_passkeys", { pinJson: '{"set":false}' });
        verify(findChild(page, "pin-first").visible);
        verify(!findChild(page, "on-this-computer").visible && !findChild(page, "to-copy").visible);
        page.settings.pinJson = '{"set":true}';
        verify(!findChild(page, "pin-first").visible);
        verify(findChild(page, "on-this-computer").visible && findChild(page, "to-copy").visible);
    }

    function test_a_locked_pin_can_be_unlocked_on_its_page() {
        var page = open("kcm_linuxhello_pin", { pinJson: '{"set":true}' });
        verify(!findChild(page, "unlock").visible);
        page.settings.statusJson = '[["pin-locked","warning","Your PIN is locked for 3 minutes."]]';
        compare(findChild(page, "locked").text, "Your PIN is locked for 3 minutes.");
        findChild(page, "unlock").clicked();
        compare(page.settings.lockResult, "unlocking");
        verify(!findChild(page, "unlock").enabled);
        page.settings.lockResult = "unlocked"; page.settings.statusJson = "[]";
        verify(!findChild(page, "unlock").visible);
        verify(findChild(page, "lock-feedback").visible);
        compare(findChild(page, "lock-feedback").kind, "good");
    }

    function test_the_overview_says_large_that_the_pin_is_locked_and_counts_down() {
        var page = open("kcm_linuxhello", { pinJson: '{"set":true}', statusJson: '[["pin-locked","warning","Your PIN is locked for 3 minutes."],["pin-expired","warning",""]]' });
        verify(findChild(page, "banner").visible);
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
        compare(findChild(page, "where-pin").text, "Allowed for: logging in, unlocking the screen, sudo, passkeys in apps.");
        verify(findChild(page, "where-fingerprint").visible);
    }
}
