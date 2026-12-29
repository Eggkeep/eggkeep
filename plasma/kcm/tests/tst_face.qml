// The face sheet's logic and words (#323). Run with tests/run.sh.
import QtQuick
import QtTest
import "../ui"
import "../ui/face.js" as Face

TestCase {
    id: test
    name: "Face"
    when: windowShown
    width: 600; height: 500
    visible: true

    Component {
        id: fake
        QtObject {
            property string faceJson: "null"
            property string faceResult: ""
            property bool roundOpen: false
        }
    }
    Component { id: component; FaceSection { width: 560 } }
    TextInput { id: paste }

    function test_the_command_that_installs_howdy_can_be_copied() {
        var settings = createTemporaryObject(fake, test);
        var section = createTemporaryObject(component, test, { settings: settings });
        var command = findChild(section, "face-command");
        verify(command, "there is a field with the command");
        verify(command.visible);
        verify(command.readOnly);
        compare(command.text, "sudo linuxhello-face install");
        findChild(section, "copy-face-command").clicked();
        compare(command.selectedText, command.text);
        paste.text = ""; paste.paste();
        compare(paste.text, "sudo linuxhello-face install");
        settings.faceJson = '{"has":false}';
        verify(!command.visible, "the face can be used");
    }

    function test_the_page_says_that_the_pin_comes_first_after_a_start() {
        verify(Face.pinFirstText().indexOf("After each start of the computer, type your PIN once.") === 0);
    }

    function test_where_the_face_cannot_be_used_the_sheet_says_what_is_missing() {
        verify(Face.unavailable("null"));
        verify(!Face.unavailable(""));
        verify(!Face.unavailable('{"has":false}'));
        verify(Face.unavailableText().indexOf("Howdy") > 0);
    }

    function test_the_text_names_the_camera_and_howdy_and_promises_nothing_for_howdy_alone() {
        verify(Face.unavailableText().indexOf("infrared camera") > 0);
        compare(Face.unavailableText().indexOf("Once Howdy is installed"), -1);
        // The command that installs it stands in a field of its own, below the words.
        verify(Face.unavailableText().indexOf("the line below") > 0);
        verify(Face.unavailableText().indexOf("Ctrl+Shift+V") > 0, "Ctrl+V does not paste in a terminal");
        verify(Face.unavailableText().indexOf("you can record your face here") > 0, "the wizard replaces these words");
    }

    function test_the_face_is_unknown_where_howdy_cannot_be_reached() {
        compare(Face.hasFace("null"), null);
        compare(Face.hasFace(""), null);
        compare(Face.stateText("null"), "");
        compare(Face.hasFace('{"has":true}'), true);
        compare(Face.hasFace('{"has":false}'), false);
    }

    function test_without_a_face_the_page_says_how_to_record_one() {
        verify(Face.stateText('{"has":false}').indexOf("Press Record and type your PIN") >= 0);
        verify(Face.stateText('{"has":true}').indexOf("Your face is set up") === 0);
    }

    function test_no_second_action_starts_while_one_runs() {
        verify(Face.busy("recording"));
        verify(Face.busy("testing"));
        verify(Face.busy("deleting"));
        verify(!Face.busy(""));
        verify(!Face.busy("recorded"));
        verify(!Face.busy("failure: no-face"));
    }

    function test_each_ending_has_its_own_words() {
        compare(Face.resultText(""), "");
        verify(Face.resultText("recorded").indexOf("Done.") === 0);
        compare(Face.resultText("recognised"), "Recognised. Your face works.");
        verify(Face.resultText("failure: no-face").indexOf("No face was seen") === 0);
        verify(Face.resultText("failure: too-dark").indexOf("only dark pictures") > 0);
        compare(Face.resultText("failure: not-recognised"), "Not recognised.");
        verify(Face.resultText("failure: not-infrared").indexOf("not an infrared camera") > 0);
        verify(Face.resultText("Unavailable").indexOf("Nothing was changed") > 0);
        compare(Face.resultText("odd"), "That did not work (odd).");
    }

    function test_a_wrong_pin_while_recording_is_named_as_the_pin() {
        compare(Face.recordingResultText("failure: not-recognised"), "The PIN is not right. No face was recorded.");
        compare(Face.recordingResultText("recorded"), Face.resultText("recorded"));
    }

    function test_a_wrong_pin_at_a_deletion_is_named_as_the_pin() {
        compare(Face.deletingText("failure: not-recognised"), "The PIN is not right. Your face was not deleted.");
        compare(Face.deletingText("deleted"), Face.resultText("deleted"));
    }
}
