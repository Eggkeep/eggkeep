// The passkey section's words and what it asks of the Agent (#762). Run with tests/run.sh.
import QtQuick
import QtQuick.Controls as QQC2
import QtTest
import "../ui"
import "../ui/passkeys.js" as Passkeys

TestCase {
    id: test
    name: "Passkeys"
    when: windowShown
    width: 500; height: 700
    visible: true

    Component {
        id: fake
        QtObject {
            property string websitesJson: '["bank.example","mail.example"]'
            property string passkeysJson: ""
            property string passkeysResult: ""
            property var asked: []
            function showPasskeys() { asked = asked.concat(["show"]); }
            function deletePasskey(number) { asked = asked.concat(["delete " + number]); }
            function hidePasskeys() { asked = asked.concat(["hide"]); }
        }
    }
    Component { id: component; PasskeysSection { width: 480 } }
    Component { id: elsewhere; QQC2.TextField { y: 600 } }

    readonly property string two: JSON.stringify([
        { number: 1, website: "bank.example", name: "alice", displayName: "", createdAt: 1766700000 },
        { number: 2, website: "mail.example", name: "<b>bob</b>", displayName: "Bob", createdAt: 1766700000 },
    ])

    function all(item, name) {
        var found = item.objectName === name ? [item] : [];
        for (var i = 0; i < item.children.length; i++) found = found.concat(all(item.children[i], name));
        return found;
    }
    function make() {
        var settings = createTemporaryObject(fake, test);
        return createTemporaryObject(component, test, { settings: settings });
    }

    function test_before_the_pin_the_websites_are_there_and_no_account() {
        var section = make();
        verify(all(section, "websites")[0].visible);
        compare(all(section, "accounts-title")[0].text, "Your accounts are hidden");
        verify(all(section, "accounts-words")[0].text.indexOf("Your PIN shows them") === 0, "it says what to do");
        verify(all(section, "show-accounts")[0].visible && !all(section, "hide-accounts")[0].visible);
        compare(all(section, "website").map(function (w) { return w.text; }), ["bank.example", "mail.example"]);
        compare(all(section, "website")[0].textFormat, Text.PlainText);
        compare(all(section, "account").length, 0);
        all(section, "show-accounts")[0].clicked();
        compare(section.settings.asked, ["show"], "the PIN is asked for in the window");
    }

    function test_a_passkey_is_deleted_only_after_a_second_question() {
        var section = make();
        section.settings.passkeysJson = two;
        var accounts = all(section, "account");
        compare(accounts.length, 2);
        verify(accounts[1].text.indexOf("<b>bob</b> (Bob)") === 0, "markup is shown as text");
        compare(all(section, "accounts-title")[0].text, "Your accounts are shown");
        compare(all(section, "website").length, 0, "each website stands there once");
        compare(accounts[1].textFormat, Text.PlainText);
        verify(!all(section, "really-delete")[1].visible);
        all(section, "delete")[1].clicked();
        compare(section.settings.asked, [], "nothing is deleted yet");
        verify(all(section, "really-delete")[1].visible);
        verify(!all(section, "really-delete")[0].visible, "only this one is asked about");
        all(section, "really-delete")[1].clicked();
        compare(section.settings.asked, ["delete 2"]);
    }

    function test_each_website_is_named_once_above_its_accounts() {
        var section = make();
        section.settings.passkeysJson = JSON.stringify([
            { number: 1, website: "mail.example", name: "bob", displayName: "", createdAt: 1766700000 },
            { number: 2, website: "bank.example", name: "alice", displayName: "", createdAt: 1766700000 },
            { number: 3, website: "mail.example", name: "carol", displayName: "", createdAt: 1766700000 },
        ]);
        compare(all(section, "account").map(function (a) { return a.text; }), ["alice", "bob", "carol"]);
        var names = all(section, "website-heading").filter(function (h) { return h.visible; });
        compare(names.map(function (h) { return h.text; }), ["bank.example", "mail.example"]);
        // Delete goes by the passkey's number, not by its place on the page.
        all(section, "delete")[2].clicked();
        verify(all(section, "question")[2].text.indexOf("carol at mail.example") > 0);
        all(section, "really-delete")[2].clicked();
        compare(section.settings.asked, ["delete 3"]);
    }

    function test_an_empty_page_is_not_shown_as_a_locked_one() {
        var section = make();
        for (var none of ["[]", "null"]) {
            section.settings.websitesJson = none;
            verify(!all(section, "websites")[0].visible, none);
            verify(all(section, "introduction")[0].visible && all(section, "introduction")[0].text !== "", none);
        }
    }

    function test_the_accounts_and_the_question_go_when_the_list_closes() {
        var section = make();
        section.settings.passkeysJson = two;
        all(section, "delete")[0].clicked();
        section.settings.passkeysJson = "";
        section.settings.passkeysResult = "closed";
        compare(all(section, "account").filter(function (a) { return a.visible; }).length, 0);
        compare(section.asked, null);
        verify(all(section, "passkeys-feedback")[0].text.indexOf("hidden again") > 0);
        section.settings.passkeysJson = two;
        verify(!all(section, "really-delete")[0].visible, "a new list asks anew");
    }

    function test_the_keyboard_is_never_left_on_something_that_disappeared() {
        var section = make();
        test.Window.window.requestActivate();
        var show = all(section, "show-accounts")[0];
        show.forceActiveFocus(Qt.TabFocusReason);
        tryVerify(function () { return section.inUse; });
        section.settings.passkeysJson = two;
        tryVerify(function () { return all(section, "hide-accounts")[0].activeFocus; }, 1000, "the list opened");
        all(section, "delete")[1].forceActiveFocus(Qt.TabFocusReason);
        all(section, "delete")[1].clicked();
        tryVerify(function () { return all(section, "cancel")[1].activeFocus; }, 1000, "it asks");
        all(section, "cancel")[1].clicked();
        tryVerify(function () { return all(section, "hide-accounts")[0].activeFocus; }, 1000, "it was cancelled");
        section.settings.passkeysJson = "";
        tryVerify(function () { return show.activeFocus; }, 1000, "the list closed");
    }

    function test_the_section_takes_no_focus_from_another_one() {
        var section = make();
        var other = createTemporaryObject(elsewhere, test);
        test.Window.window.requestActivate();
        other.forceActiveFocus(Qt.TabFocusReason);
        section.settings.passkeysJson = two;
        section.settings.passkeysJson = "";
        wait(50);
        verify(other.activeFocus, "the person types there");
    }

    function test_an_unknown_list_is_never_shown_as_an_empty_one() {
        verify(Passkeys.introduction("null").indexOf("cannot say") > 0);
        compare(Passkeys.introduction("[]").indexOf("There may be others"), 0, "the box at the top says that there is none");
        compare(Passkeys.open("not json"), null);
        compare(Passkeys.open(""), null);
    }

    function test_an_account_without_a_name_says_so() {
        compare(Passkeys.account({ name: "", displayName: "" }), "no account name");
        compare(Passkeys.account({ name: "", displayName: "Alice" }), "Alice");
        compare(Passkeys.account({ name: "alice", displayName: "alice" }), "alice");
    }

    function test_every_end_has_words() {
        compare(Passkeys.resultText("cancelled: "), "Your passkeys stay hidden.");
        verify(Passkeys.resultText("opening").indexOf("in the window") > 0);
        verify(Passkeys.resultText("locked-out: ").indexOf("locked") > 0);
        verify(Passkeys.resultText("Damaged").indexOf("damaged") > 0);
        verify(Passkeys.resultText("Unavailable").indexOf("Unavailable") > 0);
        compare(Passkeys.resultText("open"), "");
    }
}
