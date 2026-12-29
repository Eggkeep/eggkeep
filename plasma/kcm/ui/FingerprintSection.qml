// The finger section (#323, ADR-0027 point 2): the recorded fingers, each with Delete; recording
// another after the PIN, with each touch shown as it happens, and one more touch that shows whether it works. One PIN is enough
// for a round of changes (#827). Where the Agent cannot reach a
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
        text: "Choose a finger below and press Record; then touch the sensor until it is done."
    }
    QQC2.Label {
        objectName: "pin-first"
        Layout.fillWidth: true
        wrapMode: Text.WordWrap
        visible: section.enrolled !== null && section.enrolled.length > 0
        text: Fingers.pinFirstText()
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
                onClicked: section.ask(modelData, true)
            }
        }
    }
    // The finger that a button was pressed for, until the PIN is typed or the person cancels, and whether to delete it.
    property string asked: ""
    property bool toDelete: false
    property string last: "" // the finger of the last action
    property bool deleting: false // the last action was a deletion, for the words after a wrong PIN
    // Whether the last change came too late for its round, so that the PIN is asked for again.
    property bool late: false
    // A deletion is always asked about; a recording only needs the PIN, and in an open round nothing.
    function ask(finger, deletes) {
        toDelete = deletes;
        late = false;
        if (settings.roundOpen && !deletes) change(finger, ""); else asked = finger;
    }
    function change(finger, pin) {
        last = finger;
        asked = "";
        deleting = toDelete;
        another = false;
        testing = false;
        fresh = !toDelete;
        if (toDelete) settings.deleteFinger(finger, pin); else settings.enrolFinger(finger, pin);
    }
    // One touch that shows whether a finger works: by itself after each recording, or when the person asks for it.
    property bool testing: false
    property bool fresh: false // it is about the finger that was recorded just now
    function test() { testing = true; settings.testFinger(); }
    // The person has added or tested what they wanted: back to the list of fingers, and the PIN counts for no further change.
    function finish() {
        another = true;
        if (settings.roundOpen) settings.finishRound();
    }
    readonly property string result: settings.fingerResult
    onResultChanged: {
        if (result === "recorded" && !testing) Qt.callLater(test);
        else if (result === "round-closed") { late = true; asked = last; }
    }
    // While the print is shown, its own Done stands next to what the person looks at.
    RoundBar { objectName: "round"; Layout.fillWidth: true; visible: section.settings.roundOpen && !section.showsPrint; settings: section.settings; busy: section.busy }
    AskPin {
        objectName: "ask-pin"
        needsPin: !section.settings.roundOpen
        hint: section.late ? Fingers.roundClosedText() : ""
        question: section.asked === "" ? "" : (section.toDelete ? "Delete your " : "Record your ") + Fingers.fingerWords(section.asked).toLowerCase() + "?"
        action: section.toDelete ? "Delete" : "Record"
        onConfirmed: pin => section.change(section.asked, pin)
        onCancelled: section.asked = ""
    }
    // While a finger is recorded, and until the person goes on, the print takes the place of the form.
    property bool another: false
    readonly property bool recording: settings.fingerResult === "recording"
    readonly property bool showsPrint: recording || ((result === "recorded" || testing) && !another)
    // No touch has got through for a while: some fingers a sensor cannot read, and then it says nothing at all.
    property bool quiet: false
    readonly property string progress: settings.fingerProgress
    onProgressChanged: { quiet = false; if (recording) silence.restart(); }
    onRecordingChanged: { quiet = false; if (recording) silence.restart(); else silence.stop(); }
    Timer { id: silence; objectName: "silence"; interval: 10000; onTriggered: section.quiet = true }
    ColumnLayout {
        objectName: "form"
        Layout.fillWidth: true
        visible: section.enrolled !== null && !section.showsPrint && hands.addable.length > 0 && section.asked === ""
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
            QQC2.Button {
                objectName: "record"
                text: "Record"
                enabled: hands.chosen !== "" && !section.busy
                onClicked: section.ask(hands.chosen, false)
            }
            QQC2.Button {
                objectName: "test"
                text: "Test a finger"
                visible: section.enrolled !== null && section.enrolled.length > 0
                enabled: !section.busy
                onClicked: { section.fresh = false; section.another = false; section.test(); }
            }
        }
    }
    RowLayout {
        objectName: "print"
        visible: section.showsPrint
        spacing: Kirigami.Units.largeSpacing
        FingerPrint {
            objectName: "finger-print"
            share: Fingers.share(section.settings.fingerProgress)
            missed: section.testing ? section.result === "failure: not-recognised" : section.recording && Fingers.missed(section.settings.fingerProgress)
            tested: section.testing
            complete: section.testing ? section.result === "recognised" : !section.recording
            faint: Kirigami.Theme.disabledTextColor
        }
        ColumnLayout {
            QQC2.Label {
                objectName: "finger-step"
                Layout.fillWidth: true
                wrapMode: Text.WordWrap
                font.bold: true
                text: section.testing ? Fingers.testText(section.result, section.fresh) : (section.recording && Fingers.stepText(section.settings.fingerProgress)) || Fingers.resultText(section.result)
            }
            QQC2.Label {
                objectName: "quiet"
                Layout.fillWidth: true
                wrapMode: Text.WordWrap
                visible: section.recording && section.quiet
                text: Fingers.quietText()
            }
            QQC2.Button { objectName: "cancel"; text: section.result === "testing" ? "Skip the test" : "Cancel"; visible: section.recording || section.result === "testing"; onClicked: section.settings.cancel() }
            QQC2.Button { objectName: "test-again"; text: "Test again"; visible: section.testing && !section.busy && section.result !== "recognised"; onClicked: section.test() }
            RowLayout {
                visible: !section.busy
                QQC2.Button { text: "Add another finger"; objectName: "another"; visible: hands.addable.length > 0; onClicked: section.another = true }
                QQC2.Button { text: "Done"; objectName: "finish"; onClicked: section.finish() }
            }
        }
    }
    Feedback {
        objectName: "finger-feedback"
        result: section.showsPrint || section.testing || section.result === "recorded" || section.result === "round-closed" ? "" : section.result
        text: section.deleting ? Fingers.deletingText(section.settings.fingerResult) : Fingers.resultText(section.settings.fingerResult)
        // After a wrong PIN the person can type it again at once.
        onAcknowledged: if (section.settings.fingerResult === "failure: not-recognised") section.asked = section.last
    }
}
