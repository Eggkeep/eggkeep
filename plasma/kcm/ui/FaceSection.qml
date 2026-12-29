// The face sheet (#323, ADR-0027 point 3): whether the person's face is set up, recording,
// testing and deleting it. Where the Agent cannot reach Howdy it says what is
// missing instead (#773). The PIN is typed in Linux Hello's own window, never here (#879); the page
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
        text: section.unavailable ? Face.unavailableText() : Face.stateText(section.settings.faceJson)
    }
    // The command that installs Howdy, to copy: the page starts no program itself (ADR-0026; #869).
    RowLayout {
        Layout.fillWidth: true
        visible: section.unavailable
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
    QQC2.Label {
        objectName: "pin-first"
        Layout.fillWidth: true
        wrapMode: Text.WordWrap
        visible: section.hasFace && !section.unavailable
        text: Face.pinFirstText()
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
        visible: !section.unavailable && !section.asked && !pinFirst.asking
        spacing: Kirigami.Units.largeSpacing
        QQC2.Button {
            objectName: "record-face"
            text: section.hasFace ? "Improve recognition" : "Record"
            visible: !section.busy
            onClicked: section.record()
        }
        QQC2.Button {
            objectName: "test-face"
            text: "Test"
            visible: section.hasFace === true && !section.busy
            onClicked: { pinFirst.said = ""; section.last = "test"; section.settings.testFace(); }
        }
        QQC2.Button {
            objectName: "delete-face"
            text: "Delete"
            visible: section.hasFace === true && !section.busy
            onClicked: section.asked = true
        }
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
    AskFirst {
        objectName: "ask-first"
        question: section.asked ? "Delete your face?" : ""
        action: "Delete"
        onConfirmed: { section.asked = false; section.remove(); }
        onCancelled: section.asked = false
    }
    PinAsked { Layout.fillWidth: true; asking: pinFirst.asking; late: pinFirst.late; said: pinFirst.said; onCancelled: section.settings.cancel() }
}
