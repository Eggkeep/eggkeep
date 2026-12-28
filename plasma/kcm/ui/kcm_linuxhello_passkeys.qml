// The page Passkeys (#786): the passkeys that stay in this computer, and the ones a person can copy to another.
import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import "pin.js" as Pin
import "status.js" as Status

Page {
    id: page
    state: Status.passkeyState(facts)
    readonly property var hasPin: Pin.isSet(settings.pinJson)

    QQC2.Label {
        objectName: "kinds"
        Layout.fillWidth: true
        wrapMode: Text.WordWrap
        text: "A passkey signs you in to a website without a password. Linux Hello has two kinds: the ones that stay in this computer, and the ones you can copy to another."
    }
    MoreInformation { settings: page.settings; answer: "other-computers"; text: "I have a new computer. Where are my passkeys?" }
    MoreInformation { settings: page.settings; answer: "chrome-two-windows"; text: "Why do I get two windows in Chrome?" }
    // Without a PIN there is no passkey, and nothing that could open the list or take the file's password. The box at the
    // top says so.
    Kirigami.Heading { text: "Passkeys on this computer"; level: 3; visible: page.hasPin === true }
    PasskeysSection { objectName: "on-this-computer"; Layout.fillWidth: true; settings: page.settings; visible: page.hasPin === true }
    Kirigami.Heading { text: "Passkeys you can copy"; level: 3; visible: page.hasPin === true }
    PasskeyFileSection { objectName: "to-copy"; Layout.fillWidth: true; settings: page.settings; visible: page.hasPin === true }
}
