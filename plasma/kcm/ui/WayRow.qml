// One line of the overview: a picture, what it is, how it stands, and the page behind it, which a click anywhere on the line
// opens. The colour is that of the mood, and a sign says the same without it.
import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import "moods.js" as Colours

QQC2.ItemDelegate {
    id: row
    property string kind: "pin"  // of MethodPicture
    property string name: ""
    property string mood: "todo" // of status.js
    property string detail: ""
    property string where: ""    // the places it may be used; empty for none
    readonly property color strong: Colours.strong(mood, Kirigami.Theme)

    Layout.fillWidth: true
    padding: Kirigami.Units.largeSpacing
    leftPadding: Kirigami.Units.gridUnit
    rightPadding: Kirigami.Units.gridUnit
    Accessible.name: Colours.words(mood) + name + ". " + detail

    contentItem: RowLayout {
        spacing: Kirigami.Units.gridUnit
        MethodPicture { Layout.preferredWidth: Kirigami.Units.gridUnit * 2.5; Layout.preferredHeight: Kirigami.Units.gridUnit * 2.5; kind: row.kind; ink: row.strong }
        QQC2.Label {
            objectName: "sign"
            text: Colours.sign(row.mood)
            color: row.strong
            font { bold: true; pointSize: Kirigami.Theme.defaultFont.pointSize * 1.5 }
            Layout.preferredWidth: Kirigami.Units.gridUnit
            horizontalAlignment: Text.AlignHCenter
        }
        ColumnLayout {
            Layout.fillWidth: true
            spacing: 0
            Kirigami.Heading { Layout.fillWidth: true; level: 3; text: row.name }
            QQC2.Label { Layout.fillWidth: true; wrapMode: Text.WordWrap; text: row.detail }
            QQC2.Label { Layout.fillWidth: true; wrapMode: Text.WordWrap; visible: text !== ""; opacity: 0.75; font: Kirigami.Theme.smallFont; text: row.where }
        }
        Kirigami.Icon { source: "go-next-symbolic"; implicitWidth: Kirigami.Units.iconSizes.small; implicitHeight: implicitWidth }
    }
}
