// One line in a Frame for something the person can do: what it is, a sentence about it, and its button at the end. For the
// rarer actions, each on a line of its own, so that none is pressed for another.
import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

ColumnLayout {
    id: row
    property string title: ""
    property string words: ""
    property string action: ""     // the words of the button
    property string actionName: "" // its name for the tests
    property bool ready: true      // whether it can be pressed now
    property bool main: false      // the action most people came for
    property bool line: false      // a thin line above it, between two rows
    readonly property alias button: button
    signal acted()
    Layout.fillWidth: true
    spacing: 0

    Kirigami.Separator { visible: row.line; Layout.fillWidth: true }
    RowLayout {
        Layout.fillWidth: true
        Layout.margins: Kirigami.Units.largeSpacing
        Layout.leftMargin: Kirigami.Units.gridUnit
        Layout.rightMargin: Kirigami.Units.gridUnit
        spacing: Kirigami.Units.gridUnit
        ColumnLayout {
            Layout.fillWidth: true
            spacing: 0
            QQC2.Label { objectName: "row-title"; Layout.fillWidth: true; wrapMode: Text.WordWrap; font.bold: true; text: row.title }
            QQC2.Label { objectName: "row-words"; Layout.fillWidth: true; wrapMode: Text.WordWrap; visible: text !== ""; text: row.words }
        }
        QQC2.Button {
            id: button
            objectName: row.actionName
            text: row.action
            highlighted: row.main
            enabled: row.ready
            Accessible.description: row.title
            onClicked: row.acted()
        }
    }
}
