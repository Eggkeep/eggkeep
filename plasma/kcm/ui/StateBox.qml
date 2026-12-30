// A rounded box that says by its colour how things stand (the maintainer's wish, #786): pale green with a dark green border
// for what works, pale amber for what needs the person, pale red for what does not work, and grey for what this computer
// does not have or the person does not use. A sign says the same for people who do not see the colours. Where one action
// helps most, its button stands in the box. The colours come from the person's own colour scheme.
import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import "moods.js" as Colours

Rectangle {
    id: box
    property string mood: "todo" // "good", "todo", "bad" or "none"
    property string headline: ""
    property string detail: ""
    property string picture: ""  // a kind of MethodPicture, in place of the sign
    property string action: ""   // the words of the button; empty for none
    property bool ready: true    // whether it can be pressed now
    signal acted()

    readonly property color accent: Colours.accent(mood, Kirigami.Theme)
    readonly property color strong: Colours.strong(mood, Kirigami.Theme)
    Accessible.role: Accessible.StaticText
    Accessible.name: Colours.words(mood) + headline

    visible: headline !== ""
    Layout.fillWidth: true
    implicitHeight: line.implicitHeight + Kirigami.Units.gridUnit * 1.5
    radius: 10
    color: Qt.tint(Kirigami.Theme.backgroundColor, Qt.alpha(accent, 0.18))
    border { width: 2; color: strong }

    RowLayout {
        id: line
        anchors { left: parent.left; right: parent.right; verticalCenter: parent.verticalCenter; margins: Kirigami.Units.gridUnit }
        spacing: Kirigami.Units.gridUnit
        MethodPicture {
            visible: box.picture !== ""
            Layout.preferredWidth: Kirigami.Units.gridUnit * 3
            Layout.preferredHeight: Kirigami.Units.gridUnit * 3
            kind: box.picture || "pin"
            ink: box.strong
        }
        QQC2.Label {
            objectName: "sign"
            text: Colours.sign(box.mood)
            color: box.strong
            font { bold: true; pointSize: Kirigami.Theme.defaultFont.pointSize * 2 }
            Layout.preferredWidth: Kirigami.Units.gridUnit * 1.5
            horizontalAlignment: Text.AlignHCenter
        }
        ColumnLayout {
            Layout.fillWidth: true
            spacing: 0
            Kirigami.Heading { objectName: "headline"; Layout.fillWidth: true; wrapMode: Text.WordWrap; level: 2; text: box.headline }
            QQC2.Label { objectName: "detail"; Layout.fillWidth: true; wrapMode: Text.WordWrap; visible: text !== ""; text: box.detail }
        }
        QQC2.Button { objectName: "act"; visible: text !== ""; text: box.action; highlighted: true; enabled: box.ready; onClicked: box.acted() }
    }
}
