// The face sheet (#323, ADR-0027 point 3): whether the person's face is set up, recording,
// testing and deleting it. A button that needs the PIN asks for it after it was pressed. Where the Agent cannot reach Howdy it says what is
// missing instead (#773). The PIN goes to
// the Agent only through AgentSettings, which sends it over the PIN socket (ADR-0021); the page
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
    // What the person pressed a button for and still has to type the PIN for: "record", "delete" or nothing.
    property string asked: ""
    // What ran last, "record", "delete" or "test", for the words about a wrong PIN.
    property string last: ""
    spacing: Kirigami.Units.largeSpacing
    // Whether the last change came too late for its round, so that the PIN is asked for again (#827).
    property bool late: false
    readonly property string result: settings.faceResult
    onResultChanged: if (result === "round-closed") { late = true; asked = last; }

    // The PIN is asked for once. While it still counts, every further picture starts at the button, with the reminder about
    // glasses beside the countdown, which can be cancelled (#872).
    function record() {
        late = false;
        if (settings.roundOpen) { last = "record"; countdown.start(""); } else asked = "record";
    }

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
            onReady: pin => section.settings.enrolFace(pin)
        }
        ColumnLayout {
            Layout.fillWidth: true
            QQC2.Label { text: "Get ready and look at the camera."; font.bold: true }
            QQC2.Label { objectName: "countdown-hint"; Layout.fillWidth: true; wrapMode: Text.WordWrap; visible: section.settings.roundOpen; text: Face.pictureHint(section.hasFace) }
        }
    }
    RowLayout {
        visible: !section.unavailable && section.asked === ""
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
            onClicked: { section.last = "test"; section.settings.testFace(); }
        }
        QQC2.Button {
            objectName: "delete-face"
            text: "Delete"
            visible: section.hasFace === true && !section.busy
            onClicked: { section.late = false; section.asked = "delete"; }
        }
        Feedback {
            objectName: "face-feedback"
            result: countdown.counting || section.result === "round-closed" ? "" : section.settings.faceResult
            text: section.last === "delete" ? Face.deletingText(section.settings.faceResult) : section.last === "record" ? Face.recordingResultText(section.settings.faceResult)
                : Face.resultText(section.settings.faceResult)
            // After a wrong PIN the person can type it again at once.
            onAcknowledged: if (section.last !== "test" && section.settings.faceResult === "failure: not-recognised") section.asked = section.last
        }
        QQC2.Button {
            objectName: "cancel-face"
            text: "Cancel"
            visible: countdown.counting || section.settings.faceResult === "recording" || section.settings.faceResult === "testing"
            onClicked: { if (countdown.counting) countdown.stop(); else section.settings.cancel(); }
        }
    }
    RoundBar { objectName: "round"; Layout.fillWidth: true; settings: section.settings; busy: section.busy }
    AskPin {
        objectName: "ask-pin"
        needsPin: !section.settings.roundOpen
        question: section.asked === "delete" ? "Delete your face?" : section.asked === "record" ? (section.hasFace ? "Add another picture of your face?" : "Record your face?") : ""
        action: section.asked === "delete" ? "Delete" : "Record"
        hint: (section.late ? Face.roundClosedText() + " " : "") + (section.asked === "record" ? Face.pictureHint(section.hasFace) : "")
        onConfirmed: pin => {
            section.last = section.asked;
            section.asked = "";
            if (section.last === "delete") section.settings.deleteFace(pin); else countdown.start(pin);
        }
        onCancelled: section.asked = ""
    }
}
