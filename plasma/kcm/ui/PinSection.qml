// The PIN section (#455, #911): the form for a first PIN when none is set, and for a change once the person has asked for
// it. The rules show before typing; two different new PINs, or a PIN that breaks a rule, are
// refused before the Agent is asked. The PIN goes to the Agent only through AgentSettings, which
// sends it over the PIN socket (ADR-0021).
import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import "pin.js" as Pin

ColumnLayout {
    id: section
    required property var settings
    property bool usable: true    // whether the PIN works, so that it can be changed
    property bool changing: false // the person has asked for a change
    readonly property var hasPin: Pin.isSet(settings.pinJson)
    readonly property bool offers: hasPin === true && usable && !changing && !running
    readonly property bool running: settings.pinResult === "running"
    readonly property string problem: newPin.text === "" ? "" : Pin.problem(newPin.text, again.text, settings.rulesJson)
    spacing: Kirigami.Units.smallSpacing

    function start() {
        changing = true;
        current.forceActiveFocus();
    }
    function empty() { current.text = ""; newPin.text = ""; again.text = ""; }
    // Once it worked, the form has nothing more to do; after a mistake it stays.
    readonly property string result: settings.pinResult
    onResultChanged: if (result === "success") changing = false

    Frame {
        objectName: "pin-form"
        margins: Kirigami.Units.gridUnit
        visible: section.usable && (section.hasPin === false || (section.hasPin === true && section.changing))
        ColumnLayout {
            Layout.fillWidth: true
            spacing: Kirigami.Units.largeSpacing
            QQC2.Label {
                Layout.fillWidth: true
                wrapMode: Text.WordWrap
                visible: section.hasPin === false
                text: "Your PIN always works, also when a finger or your face does not. It works on this computer only, so choose one that you use nowhere else. When you press Set PIN, a window asks for your account password: it shows that it is you."
            }
            QQC2.Label {
                objectName: "rules"
                Layout.fillWidth: true
                wrapMode: Text.WordWrap
                text: Pin.rulesSentence(section.settings.rulesJson)
                visible: text !== ""
            }
            Kirigami.FormLayout {
                Layout.fillWidth: true
                Kirigami.PasswordField {
                    id: current
                    objectName: "current-pin"
                    placeholderText: ""
                    Kirigami.FormData.label: "Current PIN:"
                    onAccepted: newPin.forceActiveFocus()
                    visible: section.hasPin === true
                    enabled: !section.running
                }
                Kirigami.PasswordField {
                    id: newPin
                    objectName: "new-pin"
                    placeholderText: ""
                    Kirigami.FormData.label: section.hasPin ? "New PIN:" : "PIN:"
                    onAccepted: again.forceActiveFocus()
                    enabled: !section.running
                }
                Kirigami.PasswordField {
                    id: again
                    objectName: "new-pin-again"
                    placeholderText: ""
                    Kirigami.FormData.label: "Again:"
                    onAccepted: if (save.enabled) save.clicked()
                    enabled: !section.running
                }
                RowLayout {
                    QQC2.Button {
                        id: save
                        objectName: "save-pin"
                        text: section.hasPin ? "Change PIN" : "Set PIN"
                        highlighted: true
                        enabled: newPin.text !== "" && section.problem === "" && !section.running && (section.hasPin !== true || current.text !== "")
                        onClicked: {
                            if (section.hasPin) section.settings.changePin(current.text, newPin.text);
                            else section.settings.setPin(newPin.text);
                            section.empty();
                        }
                    }
                    QQC2.Button {
                        objectName: "keep-pin"
                        text: "Cancel"
                        visible: section.hasPin === true
                        enabled: !section.running
                        onClicked: { section.empty(); section.changing = false; }
                    }
                }
            }
            QQC2.Label {
                objectName: "pin-problem"
                Layout.fillWidth: true
                wrapMode: Text.WordWrap
                text: section.problem
                visible: text !== ""
            }
        }
    }
    Feedback {
        objectName: "pin-feedback"
        result: section.settings.pinResult
        // A new attempt starts without the words of the last one.
        text: section.changing && result === "success" ? "" : Pin.resultText(section.settings.pinResult, section.hasPin !== true)
        urgent: true
        onAcknowledged: (section.hasPin ? current : newPin).forceActiveFocus()
    }
}
