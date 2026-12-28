// Asks for the PIN after the person pressed a button that needs it, and names what will happen (#774, cases 2.4 to 2.6).
// Every such button works the same way: press it, then type the PIN, once. So nobody who finds the computer unlocked
// changes how its owner signs in. Enter confirms, Escape cancels, and no field keeps the PIN.
import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

ColumnLayout {
    id: ask
    property string question: "" // "Delete your face?"; empty while nothing is asked
    property string action: ""   // on the button: "Delete"
    property string hint: ""     // what to think of before going on; empty for nothing
    property bool needsPin: true // false in an open round: then it asks only whether to go on, and hands on an empty PIN
    signal confirmed(string pin)
    signal cancelled()
    visible: question !== ""
    spacing: Kirigami.Units.smallSpacing

    // On a line of its own, so that it fits a narrow window.
    QQC2.Label { objectName: "question"; Layout.fillWidth: true; wrapMode: Text.WordWrap; text: ask.question + (ask.needsPin ? " Type your PIN:" : ""); font.bold: true }
    QQC2.Label { objectName: "hint"; Layout.fillWidth: true; wrapMode: Text.WordWrap; visible: text !== ""; text: ask.hint }
    RowLayout {
        spacing: Kirigami.Units.largeSpacing
        Kirigami.PasswordField {
            id: pin
            objectName: "asked-pin"
            placeholderText: ""
            visible: ask.needsPin
            onVisibleChanged: { text = ""; if (visible) forceActiveFocus(); }
            onAccepted: if (yes.enabled) yes.clicked()
            Keys.onEscapePressed: ask.cancelled()
        }
        QQC2.Button {
            id: yes
            objectName: "confirm"
            text: ask.action
            enabled: pin.text !== "" || !ask.needsPin
            onClicked: { var typed = pin.text; pin.text = ""; ask.confirmed(typed); }
        }
        QQC2.Button { text: "Cancel"; onClicked: ask.cancelled() }
    }
}
