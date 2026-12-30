// "I forgot my PIN" (#323, ADR-0003, ADR-0027 point 5): what starting over deletes and keeps, a
// confirmation, then the Agent's Reset, for which polkit asks the account password in its own
// dialog. Afterwards the PIN section offers a new PIN. The page starts no program. It names the
// websites whose passkeys are lost, before and after a reset and when the TPM was cleared (#157).
import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import "pin.js" as Pin
import "reset.js" as Reset

ColumnLayout {
    id: section
    required property var settings
    // The list from before the reset: afterwards the Agent has none.
    property string lost: "null"
    property bool asked: false // whether to start over
    readonly property bool pinSet: Pin.isSet(settings.pinJson) === true
    onPinSetChanged: asked = false
    onAskedChanged: { understood.checked = false; if (asked) keep.forceActiveFocus(); }
    spacing: Kirigami.Units.smallSpacing

    // The names come from websites, so they are plain text and never markup.
    QQC2.Label {
        id: cleared
        Layout.fillWidth: true
        wrapMode: Text.Wrap
        textFormat: Text.PlainText
        text: Reset.cleared(section.settings.statusJson, section.settings.websitesJson)
        visible: text !== ""
    }
    Frame {
        visible: section.pinSet
        TaskRow {
            objectName: "forgot"
            visible: !section.asked
            title: "I forgot my PIN"
            words: "Starting over deletes your PIN and the passkeys on this computer."
            action: "Start over…"
            actionName: "forgot-my-pin"
            ready: section.settings.resetResult !== "resetting"
            onActed: section.asked = true
        }
        Rectangle {
            objectName: "really-start-over"
            visible: section.asked
            Layout.fillWidth: true
            Layout.margins: Kirigami.Units.largeSpacing
            implicitHeight: question.implicitHeight + 2 * Kirigami.Units.largeSpacing
            radius: 6
            color: Qt.tint(Kirigami.Theme.backgroundColor, Qt.alpha(Kirigami.Theme.negativeTextColor, 0.15))
            border { width: 2; color: Kirigami.Theme.negativeTextColor }
            ColumnLayout {
                id: question
                anchors { left: parent.left; right: parent.right; verticalCenter: parent.verticalCenter; margins: Kirigami.Units.largeSpacing }
                spacing: Kirigami.Units.largeSpacing
                QQC2.Label { Layout.fillWidth: true; wrapMode: Text.WordWrap; font.bold: true; text: "Start over with a new PIN?" }
                QQC2.Label { Layout.fillWidth: true; wrapMode: Text.WordWrap; text: Reset.warning() }
                QQC2.Label {
                    objectName: "will-be-lost"
                    Layout.fillWidth: true
                    wrapMode: Text.Wrap
                    textFormat: Text.PlainText
                    visible: cleared.text === "" // one list is enough
                    text: Reset.before(section.settings.websitesJson)
                }
                MoreInformation { settings: section.settings; answer: "forgot-pin"; about: "a forgotten PIN" }
                QQC2.CheckBox {
                    id: understood
                    objectName: "understood"
                    Layout.fillWidth: true
                    text: "I understand that my PIN and the passkeys on this computer are deleted"
                }
                RowLayout {
                    QQC2.Button { id: keep; objectName: "keep-everything"; text: "Cancel"; Keys.onEscapePressed: clicked(); onClicked: section.asked = false }
                    QQC2.Button {
                        objectName: "start-over"
                        text: "Start over"
                        icon.name: "edit-delete"
                        enabled: understood.checked && section.settings.resetResult !== "resetting"
                        onClicked: { section.lost = section.settings.websitesJson; section.settings.reset(); section.asked = false; }
                    }
                }
            }
        }
    }
    Feedback {
        objectName: "reset-feedback"
        result: section.settings.resetResult
        text: Reset.resultText(section.settings.resetResult)
    }
    QQC2.Label {
        Layout.fillWidth: true
        wrapMode: Text.Wrap
        textFormat: Text.PlainText
        text: Reset.after(section.settings.resetResult, section.lost)
        visible: text !== ""
    }
}
