// A rounded box that says by its colour how things stand (the maintainer's wish, #786): pale green with a dark green border
// for what works, pale amber for what is not set up yet, and pale red for what does not work. A sign says the same for
// people who do not see the colours. One box is enough for a page: with `plain` there is no box, and only the picture and
// the sign have the colour. They come from the person's own colour scheme.
import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

Rectangle {
    id: box
    property string mood: "todo" // "good", "todo" or "bad"
    property string headline: ""
    property string detail: ""
    property string picture: ""  // a kind of MethodPicture, in place of the sign
    property int level: 2        // of the headline
    property bool plain: false   // no box: only the picture and the sign have the colour
    default property alias extra: words.data

    readonly property color accent: mood === "good" ? Kirigami.Theme.positiveTextColor : mood === "bad" ? Kirigami.Theme.negativeTextColor : Kirigami.Theme.neutralTextColor
    readonly property color strong: onDark ? accent : Qt.darker(accent, 1.5)
    readonly property bool onDark: Kirigami.Theme.backgroundColor.hslLightness < 0.5
    Accessible.role: Accessible.StaticText
    Accessible.name: (mood === "good" ? "Works: " : mood === "bad" ? "Does not work: " : "Not set up: ") + headline

    visible: headline !== ""
    Layout.fillWidth: true
    implicitHeight: line.implicitHeight + Kirigami.Units.gridUnit * (plain ? 0.5 : 1.5)
    radius: 10
    color: plain ? "transparent" : Qt.tint(Kirigami.Theme.backgroundColor, Qt.alpha(accent, 0.18))
    border { width: plain ? 0 : 2; color: strong }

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
            text: box.mood === "good" ? "✓" : box.mood === "bad" ? "!" : "+"
            color: box.strong
            font { bold: true; pointSize: Kirigami.Theme.defaultFont.pointSize * 2 }
            Layout.preferredWidth: Kirigami.Units.gridUnit * 1.5
            horizontalAlignment: Text.AlignHCenter
        }
        ColumnLayout {
            id: words
            Layout.fillWidth: true
            spacing: 0
            Kirigami.Heading { objectName: "headline"; Layout.fillWidth: true; wrapMode: Text.WordWrap; level: box.level; text: box.headline }
            QQC2.Label { objectName: "detail"; Layout.fillWidth: true; wrapMode: Text.WordWrap; visible: text !== ""; text: box.detail }
        }
    }
}
