// Said while a round of changes is open (ADR-0027, amendment of 2026-12-28; #827): the next change needs no PIN. Done ends it
// at once; it ends by itself after a minute without a change, and when the screen locks. It stands out, because whoever does not see it
// thinks that the page forgot to ask for the PIN (#872).
import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

QQC2.Control {
    id: bar
    required property var settings
    property bool busy: false
    visible: settings !== null && settings.roundOpen
    padding: Kirigami.Units.largeSpacing
    background: Rectangle {
        radius: 6
        color: Qt.tint(Kirigami.Theme.backgroundColor, Qt.alpha(Kirigami.Theme.highlightColor, 0.18))
        border { width: 2; color: Kirigami.Theme.highlightColor }
    }
    contentItem: RowLayout {
        spacing: Kirigami.Units.largeSpacing
        ColumnLayout {
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing
            QQC2.Label { objectName: "round-head"; Layout.fillWidth: true; wrapMode: Text.WordWrap; font.bold: true; text: "The PIN you typed still counts" }
            QQC2.Label {
                Layout.fillWidth: true
                wrapMode: Text.WordWrap
                text: "You can make more changes without typing it again. Press Done when you have finished. Otherwise it ends a minute after your last change."
            }
        }
        QQC2.Button { objectName: "done"; text: "Done"; enabled: !bar.busy; onClicked: bar.settings.finishRound() }
    }
}
