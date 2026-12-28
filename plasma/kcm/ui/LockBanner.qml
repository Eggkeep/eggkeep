// The first thing on the overview while the PIN is locked: that it is, large, and for how many minutes still. Page.qml asks
// the Agent again every few seconds meanwhile, so the number counts down and the box goes away by itself.
import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import "pin.js" as Pin

Rectangle {
    id: banner
    required property string statusJson
    readonly property string locked: Pin.lockedSentence(statusJson)
    readonly property int minutes: Pin.lockedMinutes(statusJson)
    visible: locked !== ""
    implicitHeight: line.implicitHeight + Kirigami.Units.gridUnit * 2
    radius: 10
    color: Qt.tint(Kirigami.Theme.backgroundColor, Qt.alpha(Kirigami.Theme.negativeTextColor, 0.15))
    border { width: 2; color: Kirigami.Theme.backgroundColor.hslLightness < 0.5 ? Kirigami.Theme.negativeTextColor : Qt.darker(Kirigami.Theme.negativeTextColor, 1.5) } // as in StateBox

    RowLayout {
        id: line
        anchors { left: parent.left; right: parent.right; verticalCenter: parent.verticalCenter; margins: Kirigami.Units.gridUnit }
        spacing: Kirigami.Units.gridUnit
        ColumnLayout {
            visible: banner.minutes > 0
            spacing: 0
            QQC2.Label { objectName: "minutes"; Layout.alignment: Qt.AlignHCenter; text: banner.minutes; font { bold: true; pointSize: Kirigami.Theme.defaultFont.pointSize * 3 } }
            QQC2.Label { Layout.alignment: Qt.AlignHCenter; text: banner.minutes === 1 ? "minute" : "minutes" }
        }
        ColumnLayout {
            Layout.fillWidth: true
            Kirigami.Heading { objectName: "banner"; Layout.fillWidth: true; wrapMode: Text.WordWrap; level: 1; text: "Your PIN is locked" }
            QQC2.Label {
                Layout.fillWidth: true
                wrapMode: Text.WordWrap
                text: "Too many wrong PINs were typed. Your account password, your fingers and your face still work. To unlock the PIN now, open the page PIN."
            }
        }
    }
}
