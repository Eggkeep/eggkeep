// A frame with a thin border around lines that belong together: what the person has. Below the box that says how things
// stand, above rare actions and links.
import QtQuick
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

Rectangle {
    id: frame
    default property alias lines: inside.data
    property int margins: 1 // so that a line's own ground does not cover the border
    Layout.fillWidth: true
    implicitHeight: inside.implicitHeight + 2 * margins
    radius: 8
    color: Kirigami.Theme.alternateBackgroundColor
    border { width: 1; color: Qt.alpha(Kirigami.Theme.textColor, 0.25) }
    ColumnLayout {
        id: inside
        anchors { left: parent.left; right: parent.right; top: parent.top; margins: frame.margins }
        spacing: 0
    }
}
