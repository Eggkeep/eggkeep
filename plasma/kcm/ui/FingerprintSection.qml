// The finger section (#323, ADR-0027 point 2): the recorded fingers, each with Delete; recording
// another after the PIN, with each touch shown as it happens. Where the Agent cannot reach a
// fingerprint sensor it says what is missing instead (#776). The PIN goes to the Agent only through AgentSettings, which sends it over
// the PIN socket (ADR-0021); the page starts no program.
import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import "fingers.js" as Fingers

ColumnLayout {
    id: section
    required property var settings
    readonly property var enrolled: Fingers.enrolled(settings.fingersJson)
    readonly property bool unavailable: Fingers.unavailable(settings.fingersJson)
    readonly property bool busy: Fingers.busy(settings.fingerResult)
    spacing: Kirigami.Units.smallSpacing

    QQC2.Label {
        objectName: "no-reader"
        Layout.fillWidth: true
        wrapMode: Text.WordWrap
        visible: section.unavailable
        text: Fingers.unavailableText()
    }
    QQC2.Label {
        Layout.fillWidth: true
        wrapMode: Text.WordWrap
        visible: section.enrolled !== null && section.enrolled.length === 0
        text: "No finger is recorded. Choose a finger, type your PIN and press Record; then touch the sensor until it is done."
    }
    Repeater {
        model: section.enrolled || []
        delegate: RowLayout {
            required property string modelData
            QQC2.Label { text: Fingers.fingerWords(modelData); Layout.fillWidth: true }
            QQC2.Button {
                text: "Delete"
                objectName: "delete-" + modelData
                enabled: !section.busy && section.asked === ""
                onClicked: section.asked = modelData
            }
        }
    }
    // The finger that Delete was pressed for, until the PIN is typed or the person cancels.
    property string asked: ""
    property bool deleting: false // the last action was a deletion, for the words after a wrong PIN
    ConfirmDelete {
        objectName: "confirm-delete"
        what: section.asked === "" ? "" : "your " + Fingers.fingerWords(section.asked).toLowerCase()
        onConfirmed: pin => { section.deleting = true; section.settings.deleteFinger(section.asked, pin); section.asked = ""; }
        onCancelled: section.asked = ""
    }
    // While a finger is recorded, and until the person goes on, the print takes the place of the form.
    property bool another: false
    readonly property bool recording: settings.fingerResult === "recording"
    readonly property bool showsPrint: recording || (settings.fingerResult === "recorded" && !another)
    // No touch has got through for a while: some fingers a sensor cannot read, and then it says nothing at all.
    property bool quiet: false
    readonly property string progress: settings.fingerProgress
    onProgressChanged: { quiet = false; if (recording) silence.restart(); }
    onRecordingChanged: { quiet = false; if (recording) silence.restart(); else silence.stop(); }
    Timer { id: silence; objectName: "silence"; interval: 10000; onTriggered: section.quiet = true }
    ColumnLayout {
        objectName: "form"
        Layout.fillWidth: true
        visible: section.enrolled !== null && !section.showsPrint && hands.addable.length > 0
        QQC2.Label { text: "Click the finger you want to add:" }
        Hands {
            id: hands
            objectName: "hands"
            enabled: !section.busy
            recorded: section.enrolled || []
            addable: Fingers.addable(section.settings.fingersJson)
            onAddableChanged: if (addable.indexOf(chosen) < 0) chosen = addable.indexOf("right-index-finger") >= 0 ? "right-index-finger" : (addable[0] || "")
        }
        QQC2.Label { text: Fingers.fingerWords(hands.chosen); font.bold: true; Layout.preferredWidth: hands.width; horizontalAlignment: Text.AlignHCenter }
        RowLayout {
            QQC2.Label { text: "PIN:" }
            Kirigami.PasswordField {
                id: pin
                placeholderText: ""
                onAccepted: if (record.enabled) record.clicked()
            }
            QQC2.Button {
                id: record
                objectName: "record"
                text: "Record"
                enabled: pin.text !== "" && hands.chosen !== "" && !section.busy
                onClicked: {
                    section.another = false;
                    section.deleting = false;
                    section.settings.enrolFinger(hands.chosen, pin.text);
                    pin.text = "";
                }
            }
        }
    }
    RowLayout {
        objectName: "print"
        visible: section.showsPrint
        spacing: Kirigami.Units.largeSpacing
        FingerPrint {
            share: Fingers.share(section.settings.fingerProgress)
            missed: section.recording && Fingers.missed(section.settings.fingerProgress)
            complete: section.settings.fingerResult === "recorded"
            faint: Kirigami.Theme.disabledTextColor
        }
        ColumnLayout {
            QQC2.Label {
                objectName: "finger-step"
                Layout.fillWidth: true
                wrapMode: Text.WordWrap
                font.bold: true
                text: (section.recording && Fingers.stepText(section.settings.fingerProgress)) || Fingers.resultText(section.settings.fingerResult)
            }
            QQC2.Label {
                objectName: "quiet"
                Layout.fillWidth: true
                wrapMode: Text.WordWrap
                visible: section.recording && section.quiet
                text: Fingers.quietText()
            }
            QQC2.Button { objectName: "cancel"; text: "Cancel"; visible: section.recording; onClicked: section.settings.cancel() }
            QQC2.Button { text: "Add another finger"; visible: !section.recording && hands.addable.length > 0; onClicked: section.another = true }
        }
    }
    Feedback {
        objectName: "finger-feedback"
        result: section.showsPrint || section.settings.fingerResult === "recorded" ? "" : section.settings.fingerResult
        text: section.deleting ? Fingers.deletingText(section.settings.fingerResult) : Fingers.resultText(section.settings.fingerResult)
    }
}
