// The passkey file section's checks and words (#704). Run with tests/run.sh.
import QtQuick
import QtTest
import "../ui"
import "../ui/passkeyfile.js" as PasskeyFile

TestCase {
    id: test
    name: "PasskeyFile"
    when: windowShown
    width: 600; height: 700
    visible: true

    Component {
        id: fake
        QtObject {
            property string passkeyFileJson: test.none
            property string passkeyFileResult: ""
            function setPasskeyFile(pin, password) {}
        }
    }
    Component { id: component; PasskeyFileSection { width: 560 } }
    readonly property string none: '{"exists":false}'
    readonly property string there: '{"exists":true}'

    function test_a_new_file_needs_the_password_twice_and_an_existing_one_once() {
        compare(PasskeyFile.problem("a password", "", none), "The two passwords are not the same.");
        compare(PasskeyFile.problem("a password", "a password", none), "");
        compare(PasskeyFile.problem("a password", "", there), "");
        // Not known whether there is one: ask twice.
        compare(PasskeyFile.exists("null"), null);
        compare(PasskeyFile.problem("a password", "", "null"), "The two passwords are not the same.");
    }

    function test_a_password_over_128_bytes_is_refused_before_the_agent_is_asked() {
        var longest = "a".repeat(128);
        compare(PasskeyFile.problem(longest, longest, none), "");
        verify(PasskeyFile.problem(longest + "a", longest + "a", none).indexOf("too long") > 0);
        compare(PasskeyFile.bytes("a\u00e9\u20ac\ud83d\udd11"), 1 + 2 + 3 + 4);
        verify(PasskeyFile.problem("\u00e9".repeat(65), "", there).indexOf("too long") > 0);
    }

    function test_a_wrong_pin_and_a_wrong_password_have_words_of_their_own() {
        compare(PasskeyFile.resultText("failure: not-recognised"), "The PIN is not right. Nothing was changed.");
        verify(PasskeyFile.resultText("failure: ").indexOf("Your PIN was right") > 0);
        verify(PasskeyFile.resultText("locked-out: ").indexOf("locked") > 0);
        compare(PasskeyFile.resultText("failure: timeout"), "Linux Hello did not answer. Nothing was changed.");
        compare(PasskeyFile.resultText("ready"), "Your passkey database is ready. Linux Hello opens it with your PIN.");
        compare(PasskeyFile.resultText(""), "");
    }

    function test_the_page_says_that_it_is_an_encrypted_database() {
        [none, there].forEach(function (file) {
            verify(PasskeyFile.introduction(file).indexOf("encrypted KeePassXC database") > 0);
        });
        verify(PasskeyFile.websites().indexOf("administrator") > 0, "it says who decides");
    }

    function test_the_page_speaks_of_the_file_only_when_it_is_used() {
        var policy = function (line) { return JSON.stringify({ toml: "pin.min_length = 6\n" + line + "\n", managed: [] }); };
        verify(PasskeyFile.inUse(there, policy("")), "it is there");
        for (var used of ['rp_class.work.provider = "keepassxc"', 'user.rp_class.mine.provider = "keepassxc"']) verify(PasskeyFile.inUse(none, policy(used)), used);
        for (var unused of ["", 'rp_class.work.provider = "tpm"', 'rp_class.work.provider = "any"', 'rp_class.work.match = ["provider = keepassxc"]']) verify(!PasskeyFile.inUse(none, policy(unused)), unused);
        for (var unknown of ["", "null", "not json"]) verify(!PasskeyFile.inUse("null", unknown));
    }

    function test_a_database_that_is_there_says_where_it_is_and_what_to_do_with_it() {
        var settings = createTemporaryObject(fake, test);
        var section = createTemporaryObject(component, test, { settings: settings });
        verify(!findChild(section, "database").visible, "nothing is there yet");
        settings.passkeyFileJson = there;
        verify(findChild(section, "database").visible);
        var place = findChild(section, "place");
        compare(place.text, "~/.local/share/linuxhello/passkeys.kdbx");
        verify(place.readOnly);
        findChild(section, "copy-place").clicked();
        compare(place.selectedText, place.text);
        verify(findChild(section, "next-steps").text.indexOf("KeePassXC") > 0);
    }
}
