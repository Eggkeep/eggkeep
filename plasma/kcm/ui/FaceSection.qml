// The face sheet (#323, ADR-0027 point 3): whether the person's face is set up, recording it after
// the PIN, testing it, and deleting it. Where the Agent cannot reach Howdy it says what is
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
    readonly property bool busy: Face.busy(settings.faceResult)
    // The last action was a recording, so that a wrong PIN is named as such.
    property bool lastWasRecording: false
    property bool lastWasDeleting: false
    property bool asked: false // whether to delete the face
    spacing: Kirigami.Units.smallSpacing

    QQC2.Label {
        objectName: "face-state"
        Layout.fillWidth: true
        wrapMode: Text.WordWrap
        text: section.unavailable ? Face.unavailableText() : Face.stateText(section.settings.faceJson)
    }
    Kirigami.FormLayout {
        Layout.fillWidth: true
        visible: !section.unavailable
        Kirigami.PasswordField {
            id: pin
            placeholderText: ""
            Kirigami.FormData.label: "PIN:"
            onAccepted: if (record.enabled) record.clicked()
        }
        RowLayout {
            QQC2.Button {
                id: record
                text: section.hasFace ? "Improve recognition" : "Record"
                enabled: pin.text !== "" && !section.busy
                onClicked: {
                    section.lastWasRecording = true;
                    section.lastWasDeleting = false;
                    section.settings.enrolFace(pin.text);
                    pin.text = "";
                }
            }
            QQC2.Button {
                text: "Test"
                visible: section.hasFace === true
                enabled: !section.busy
                onClicked: { section.lastWasRecording = false; section.lastWasDeleting = false; section.settings.testFace(); }
            }
            QQC2.Button {
                text: "Delete"
                visible: section.hasFace === true
                objectName: "delete-face"
                enabled: !section.busy && !section.asked
                onClicked: section.asked = true
            }
            Feedback {
                objectName: "face-feedback"
                result: section.settings.faceResult
                text: section.lastWasDeleting ? Face.deletingText(section.settings.faceResult) : section.lastWasRecording ? Face.recordingResultText(section.settings.faceResult)
                                       : Face.resultText(section.settings.faceResult)
                onAcknowledged: pin.forceActiveFocus()
            }
        }
    }
    ConfirmDelete {
        objectName: "confirm-delete"
        what: section.asked ? "your face" : ""
        onConfirmed: pin => { section.asked = false; section.lastWasRecording = false; section.lastWasDeleting = true; section.settings.deleteFace(pin); }
        onCancelled: section.asked = false
    }
}
