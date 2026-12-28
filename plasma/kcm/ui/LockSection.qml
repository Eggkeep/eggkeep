// Shown only while the PIN is locked after too many wrong tries (#792), or paused with every other PIN on the computer (#843): what still works, and the button that ends the lock
// with the account password, which polkit asks for in a window of its own. Nothing is deleted. Part of the page PIN.
import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import "pin.js" as Pin
import "status.js" as Status

ColumnLayout {
    id: section
    required property var settings
    readonly property string locked: Pin.lockedSentence(settings.statusJson)
    readonly property bool paused: Status.pausedMinutes(settings.statusJson) > 0
    spacing: Kirigami.Units.smallSpacing
    visible: locked !== "" || paused || settings.lockResult !== ""

    QQC2.Label {
        Layout.fillWidth: true
        wrapMode: Text.WordWrap
        objectName: "what-works"
        visible: section.locked !== "" || section.paused
        text: Pin.wayOut(section.paused)
    }
    RowLayout {
        spacing: Kirigami.Units.largeSpacing
        QQC2.Button {
            objectName: "unlock"
            text: "Unlock the PIN now"
            visible: section.locked !== "" || section.paused
            enabled: section.settings.lockResult !== "unlocking"
            onClicked: section.settings.endPinLock()
        }
        Feedback { objectName: "lock-feedback"; result: section.settings.lockResult; text: Pin.lockText(section.settings.lockResult) }
    }
    MoreInformation { settings: section.settings; answer: "pin-locked"; about: "a locked PIN"; visible: section.locked !== "" && !section.paused }
    MoreInformation { settings: section.settings; answer: "pin-paused"; about: "a PIN that is locked for everybody on this computer"; visible: section.paused }
}
