// The page Overview (#786): whether Linux Hello runs, what needs attention, and what is set up. The other pages are
// listed beside it, so it has no links: a link would start a program, which ADR-0026 forbids.
import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import "status.js" as Status
import "pin.js" as Pin
import "fingers.js" as Fingers
import "face.js" as Face

Page {
    id: page
    saysRunning: true

    StatusSection { Layout.fillWidth: true; statusJson: page.settings.statusJson }
    Repeater {
        model: Status.summary(Pin.isSet(page.settings.pinJson), Fingers.enrolled(page.settings.fingersJson), Fingers.unavailable(page.settings.fingersJson),
                              Face.hasFace(page.settings.faceJson), Face.unavailable(page.settings.faceJson))
        delegate: RowLayout {
            id: line
            required property var modelData
            Layout.fillWidth: true
            spacing: Kirigami.Units.largeSpacing
            MethodPicture {
                Layout.preferredWidth: Kirigami.Units.gridUnit * 3
                Layout.preferredHeight: Kirigami.Units.gridUnit * 3
                kind: line.modelData.kind
                ink: line.modelData.ready ? Kirigami.Theme.highlightColor : Kirigami.Theme.disabledTextColor
            }
            ColumnLayout {
                Layout.fillWidth: true
                spacing: 0
                Kirigami.Heading { level: 3; text: line.modelData.name }
                QQC2.Label { objectName: "summary-" + line.modelData.kind; Layout.fillWidth: true; wrapMode: Text.WordWrap; text: line.modelData.text }
            }
        }
    }
}
