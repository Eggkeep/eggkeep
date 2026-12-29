// Says on a page that the PIN is asked for in Linux Hello's own window, and afterwards why nothing was changed (#879).
import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import "pinwindow.js" as PinWindow

RowLayout {
    id: asked
    property bool asking: false
    property bool late: false
    property string said: ""
    signal cancelled()
    visible: asking || said !== ""
    spacing: Kirigami.Units.largeSpacing
    QQC2.BusyIndicator { visible: asked.asking; running: visible; implicitWidth: 26; implicitHeight: 26 }
    QQC2.Label {
        objectName: "pin-asked"
        Layout.fillWidth: true
        wrapMode: Text.WordWrap
        font.bold: true
        text: asked.asking ? (asked.late ? PinWindow.lateText() + " " : "") + PinWindow.askingText() : asked.said
    }
    QQC2.Button { objectName: "stop-asking"; text: "Cancel"; visible: asked.asking; onClicked: asked.cancelled() }
}
