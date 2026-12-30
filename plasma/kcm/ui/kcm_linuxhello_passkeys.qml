// The page Passkeys (#786): first the ones that stay in this computer, then the ones a person can copy to another, where a
// rule or a file is there for them, and the answers to what puzzles people last.
import QtQuick
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import "passkeyfile.js" as PasskeyFile
import "pin.js" as Pin
import "status.js" as Status

Page {
    id: page
    state: Status.passkeyState(facts)
    statePicture: "passkey"
    readonly property var hasPin: Pin.isSet(settings.pinJson)
    readonly property bool copies: PasskeyFile.inUse(settings.passkeyFileJson, settings.policyJson)

    // Without a PIN there is no passkey, and nothing that could open the list or take the file's password. The box at the
    // top says so.
    PasskeysSection { objectName: "on-this-computer"; Layout.fillWidth: true; settings: page.settings; copies: page.copies; visible: page.hasPin === true }
    Kirigami.Heading { text: "Passkeys you can copy"; level: 3; visible: copy.visible }
    PasskeyFileSection { id: copy; objectName: "to-copy"; Layout.fillWidth: true; settings: page.settings; visible: page.hasPin === true && page.copies }
    ColumnLayout {
        Layout.topMargin: Kirigami.Units.largeSpacing
        MoreInformation { settings: page.settings; answer: "other-computers"; text: "I have a new computer. Where are my passkeys?" }
        MoreInformation { settings: page.settings; answer: "chrome-two-windows"; text: "Why do I get two windows in Chrome?" }
    }
}
