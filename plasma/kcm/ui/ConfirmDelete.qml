// Asks for the PIN before a finger or the face is deleted, and names what goes (#774, case 2.5): nobody who finds the
// computer unlocked takes them away with a click. Enter deletes, Escape cancels, and no field keeps the PIN.
import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

RowLayout {
    id: ask
    property string what: "" // "your right middle finger"; empty while nothing is asked
    signal confirmed(string pin)
    signal cancelled()
    visible: what !== ""

    QQC2.Label { text: "Delete " + ask.what + "? Type your PIN to confirm:"; wrapMode: Text.WordWrap }
    Kirigami.PasswordField {
        id: pin
        objectName: "delete-pin"
        placeholderText: ""
        onVisibleChanged: { text = ""; if (visible) forceActiveFocus(); }
        onAccepted: if (yes.enabled) yes.clicked()
        Keys.onEscapePressed: ask.cancelled()
    }
    QQC2.Button {
        id: yes
        objectName: "really-delete"
        text: "Delete"
        icon.name: "edit-delete"
        enabled: pin.text !== ""
        onClicked: { var typed = pin.text; pin.text = ""; ask.confirmed(typed); }
    }
    QQC2.Button { text: "Cancel"; onClicked: ask.cancelled() }
}
