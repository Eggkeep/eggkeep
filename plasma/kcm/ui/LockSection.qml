// Shown only while the PIN is locked after too many wrong tries (#792): what still works, and the button that ends the lock
// with the account password, which polkit asks for in a window of its own. Nothing is deleted. Part of the page PIN.
import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import "pin.js" as Pin

ColumnLayout {
    id: section
    required property var settings
    readonly property string locked: Pin.lockedSentence(settings.statusJson)
    spacing: Kirigami.Units.smallSpacing
    visible: locked !== "" || settings.lockResult !== ""

    Kirigami.Heading { objectName: "locked"; Layout.fillWidth: true; wrapMode: Text.WordWrap; level: 3; visible: text !== ""; text: section.locked }
    QQC2.Label {
        Layout.fillWidth: true
        wrapMode: Text.WordWrap
        visible: section.locked !== ""
        text: "Too many wrong PINs were typed. Your account password, your fingers and your face still work. You can also unlock the PIN now with your account password: nothing is deleted. That works once, until you have used the right PIN."
    }
    RowLayout {
        spacing: Kirigami.Units.largeSpacing
        QQC2.Button {
            objectName: "unlock"
            text: "Unlock the PIN now"
            visible: section.locked !== ""
            enabled: section.settings.lockResult !== "unlocking"
            onClicked: section.settings.endPinLock()
        }
        Feedback { objectName: "lock-feedback"; result: section.settings.lockResult; text: Pin.lockText(section.settings.lockResult) }
    }
}
