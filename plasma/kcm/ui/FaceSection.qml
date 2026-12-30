// The face section (#323, ADR-0027 point 3; #911): recording the face, another picture for a person who is not always
// recognised, and the deletion, each on a line of its own. The first picture and the test start in the box at the top of the
// page. Where the Agent cannot reach Howdy it says what is missing instead (#773). The PIN is typed in Linux Hello's own window, never here (#879); the page
// starts no program and shows no camera picture (ADR-0015).
import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import "face.js" as Face

ColumnLayout {
    id: section
    required property var settings
    readonly property var hasFace: Face.hasFace(settings.faceJson)
    readonly property bool unavailable: Face.unavailable(settings.faceJson)
    readonly property bool busy: Face.busy(settings.faceResult) || countdown.counting
    property bool asked: false // whether to delete the face
    property bool setsUp: false // whether to say how the face can be set up on this computer
    // What the box at the top of the page offers: the test, the first picture, or how to get there.
    readonly property string offer: asked || pinFirst.asking || countdown.counting ? "" : unavailable ? (setsUp ? "" : "Set up your face…") : hasFace === null ? "" : hasFace ? "Test" : "Record"
    function take() {
        if (unavailable) { setsUp = true; return; }
        if (!hasFace) { record(); return; }
        pinFirst.said = "";
        last = "test";
        settings.testFace();
    }
    // What ran last, "record", "delete" or "test".
    property string last: ""
    spacing: Kirigami.Units.largeSpacing
    readonly property string result: settings.faceResult
    // The change came too late for its round (#827): the window asks again.
    onResultChanged: if (result === "round-closed") Qt.callLater(last === "delete" ? remove : record, true)

    PinFirst { id: pinFirst; settings: section.settings }
    // The PIN is asked for once, in Linux Hello's own window. While it still counts, every further picture starts at the
    // button, with the reminder about glasses beside the countdown, which can be cancelled (#872, #879).
    function record(again) { last = "record"; pinFirst.run(countdown.start, again); }
    function remove(again) { last = "delete"; pinFirst.run(settings.deleteFace, again); }

    QQC2.Label {
        objectName: "face-state"
        Layout.fillWidth: true
        wrapMode: Text.WordWrap
        visible: text !== ""
        text: section.unavailable ? (section.setsUp ? Face.unavailableText() : "") : Face.stateText(section.settings.faceJson)
    }
    // The command that installs Howdy, to copy: the page starts no program itself (ADR-0026; #869).
    RowLayout {
        Layout.fillWidth: true
        visible: section.unavailable && section.setsUp
        QQC2.TextField {
            id: command
            objectName: "face-command"
            Layout.fillWidth: true
            readOnly: true
            text: Face.installCommand
            font.family: "monospace"
            Accessible.name: "The command that installs Howdy"
        }
        QQC2.Button {
            objectName: "copy-face-command"
            text: "Copy"
            icon.name: "edit-copy"
            Accessible.name: "Copy the command that installs Howdy"
            onClicked: { command.selectAll(); command.copy(); }
        }
    }
    RowLayout {
        visible: countdown.counting
        spacing: Kirigami.Units.gridUnit
        Countdown {
            id: countdown
            objectName: "countdown"
            color: Kirigami.Theme.textColor
            onReady: section.settings.enrolFace()
        }
        ColumnLayout {
            Layout.fillWidth: true
            QQC2.Label { text: "Get ready and look at the camera."; font.bold: true }
            QQC2.Label { objectName: "countdown-hint"; Layout.fillWidth: true; wrapMode: Text.WordWrap; text: Face.pictureHint(section.hasFace) }
        }
    }
    RowLayout {
        visible: !section.unavailable && !pinFirst.asking
        spacing: Kirigami.Units.largeSpacing
        Feedback {
            objectName: "face-feedback"
            result: pinFirst.said !== "" || countdown.counting || section.result === "round-closed" ? "" : section.settings.faceResult
            text: Face.resultText(section.settings.faceResult)
        }
        QQC2.Button {
            objectName: "cancel-face"
            text: "Cancel"
            visible: countdown.counting || section.settings.faceResult === "recording" || section.settings.faceResult === "testing"
            onClicked: { if (countdown.counting) countdown.stop(); else section.settings.cancel(); }
        }
    }
    RoundBar { objectName: "round"; Layout.fillWidth: true; settings: section.settings; busy: section.busy }
    Frame {
        objectName: "face-tasks"
        visible: section.hasFace === true && !section.unavailable && !pinFirst.asking
        TaskRow {
            title: "Not always recognised?"
            words: "Add a picture, for example with your glasses, without them, or in the evening light. The ones you have stay."
            action: "Add a picture…"
            actionName: "record-face"
            ready: !section.busy && !section.asked
            onActed: section.record()
        }
        TaskRow {
            visible: !section.asked
            line: true
            title: "Delete your face"
            words: "Your PIN and your fingers stay."
            action: "Delete…"
            actionName: "delete-face"
            ready: !section.busy
            onActed: section.asked = true
        }
        Kirigami.Separator { visible: section.asked; Layout.fillWidth: true }
        AskFirst {
            objectName: "ask-first"
            Layout.fillWidth: true
            Layout.margins: Kirigami.Units.gridUnit
            question: section.asked ? "Delete your face?" : ""
            action: "Delete"
            onConfirmed: { section.asked = false; section.remove(); }
            onCancelled: section.asked = false
        }
    }
    PinAsked { Layout.fillWidth: true; asking: pinFirst.asking; late: pinFirst.late; said: pinFirst.said; onCancelled: section.settings.cancel() }
}
