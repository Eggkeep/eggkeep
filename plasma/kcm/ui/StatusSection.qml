// The status section (#454): each condition the Agent reports for the person, in the page's own
// words, with its severity. Nothing when there is none.
import QtQuick
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import "status.js" as Status

ColumnLayout {
    id: section
    property string statusJson: "null"
    property var without: [] // the codes that the page shows in another way
    signal change() // the person wants a new PIN
    signal seen() // the person has seen that somebody typed wrong PINs (#792)
    spacing: Kirigami.Units.smallSpacing
    visible: repeater.count > 0

    Repeater {
        id: repeater
        model: Status.rows(section.statusJson, section.without)
        delegate: Kirigami.InlineMessage {
            required property var modelData
            Layout.fillWidth: true
            visible: true
            type: modelData.severity === "severe" ? Kirigami.MessageType.Error : modelData.severity === "info" ? Kirigami.MessageType.Information : Kirigami.MessageType.Warning
            text: modelData.text
            actions: (modelData.change ? [newPin] : []).concat(modelData.seen ? [okay] : [])
            Kirigami.Action { id: newPin; text: "Choose a new PIN"; onTriggered: section.change() }
            Kirigami.Action { id: okay; text: "It was me"; onTriggered: section.seen() }
        }
    }
}
