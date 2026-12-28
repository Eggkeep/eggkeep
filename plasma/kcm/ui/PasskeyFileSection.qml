// The passkey file section (#704): sets up the file that holds the passkeys a person can copy to
// another computer (ADR-0035). It asks for the PIN and the file's password, for a new file twice. Both
// go to the Agent only through AgentSettings, which sends them over the PIN socket (ADR-0021).
import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import "passkeyfile.js" as PasskeyFile

ColumnLayout {
    id: section
    required property var settings
    readonly property bool isThere: PasskeyFile.exists(settings.passkeyFileJson) === true
    readonly property string problem: password.text === "" ? "" : PasskeyFile.problem(password.text, again.text, settings.passkeyFileJson)
    spacing: Kirigami.Units.smallSpacing

    QQC2.Label {
        Layout.fillWidth: true
        wrapMode: Text.WordWrap
        text: PasskeyFile.introduction(section.settings.passkeyFileJson)
    }
    QQC2.Label {
        Layout.fillWidth: true
        wrapMode: Text.WordWrap
        text: PasskeyFile.websites()
    }
    // Where it is and what to do with it, once it is there (#774, case 5.7).
    Rectangle {
        objectName: "database"
        visible: section.isThere
        Layout.fillWidth: true
        implicitHeight: about.implicitHeight + 2 * Kirigami.Units.largeSpacing
        radius: 8
        color: Kirigami.Theme.alternateBackgroundColor
        border { width: 1; color: Kirigami.Theme.disabledTextColor }
        ColumnLayout {
            id: about
            anchors { left: parent.left; right: parent.right; verticalCenter: parent.verticalCenter; margins: Kirigami.Units.largeSpacing }
            QQC2.Label { text: "Your passkey database"; font { bold: true; pointSize: Kirigami.Theme.defaultFont.pointSize * 1.15 } }
            RowLayout {
                Layout.fillWidth: true
                QQC2.TextField {
                    id: place
                    objectName: "place"
                    Layout.fillWidth: true
                    readOnly: true
                    text: PasskeyFile.PLACE
                    Accessible.name: "Where the database is"
                }
                QQC2.Button {
                    objectName: "copy-place"
                    text: "Copy"
                    icon.name: "edit-copy"
                    Accessible.name: "Copy where the database is"
                    onClicked: { place.selectAll(); place.copy(); }
                }
            }
            QQC2.Label { objectName: "next-steps"; Layout.fillWidth: true; wrapMode: Text.WordWrap; text: PasskeyFile.nextSteps() }
        }
    }
    QQC2.Label {
        Layout.fillWidth: true
        wrapMode: Text.WordWrap
        text: PasskeyFile.passwordWords(section.settings.passkeyFileJson)
    }
    Kirigami.FormLayout {
        Layout.fillWidth: true
        Kirigami.PasswordField {
            placeholderText: ""
            id: pin
            Kirigami.FormData.label: "PIN:"
            onAccepted: password.forceActiveFocus()
        }
        Kirigami.PasswordField {
            placeholderText: ""
            id: password
            Kirigami.FormData.label: "Password of the database:"
            onAccepted: if (again.visible) again.forceActiveFocus(); else if (use.enabled) use.clicked()
        }
        Kirigami.PasswordField {
            placeholderText: ""
            id: again
            Kirigami.FormData.label: "Again:"
            visible: !section.isThere
            onAccepted: if (use.enabled) use.clicked()
        }
        QQC2.Button {
            id: use
            text: section.isThere ? "Connect this database" : "Make the database"
            enabled: pin.text !== "" && password.text !== "" && section.problem === "" && section.settings.passkeyFileResult !== "running"
            onClicked: {
                section.settings.setPasskeyFile(pin.text, password.text);
                pin.text = ""; password.text = ""; again.text = "";
            }
        }
    }
    QQC2.Label {
        Layout.fillWidth: true
        wrapMode: Text.WordWrap
        text: section.problem
        visible: text !== ""
    }
    Feedback {
        objectName: "file-feedback"
        result: section.settings.passkeyFileResult
        text: PasskeyFile.resultText(section.settings.passkeyFileResult)
    }
}
