// The page Overview (#786): whether Linux Hello runs, a locked PIN, what else needs attention, what is set up and where
// it may be used. The other pages are
// listed beside it, so it has no links: a link would start a program, which ADR-0026 forbids.
import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import "status.js" as Status
import "pin.js" as Pin
import "fingers.js" as Fingers
import "face.js" as Face
import "methods.js" as Methods

Page {
    id: page
    saysRunning: true

    LockBanner { Layout.fillWidth: true; statusJson: page.settings.statusJson }
    StatusSection { Layout.fillWidth: true; statusJson: page.settings.statusJson; without: "pin-locked" }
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
                QQC2.Label {
                    objectName: "where-" + line.modelData.kind
                    Layout.fillWidth: true
                    wrapMode: Text.WordWrap
                    visible: line.modelData.ready && text !== ""
                    text: Methods.worksFor(page.settings.policyJson, line.modelData.kind)
                    color: Kirigami.Theme.disabledTextColor
                }
            }
        }
    }
}
