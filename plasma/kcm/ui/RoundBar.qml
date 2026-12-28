// Said while a round of changes is open (ADR-0027, amendment of 2026-12-28; #827): the next change needs no PIN. Done ends it
// at once; it ends by itself after a minute without a change, and when the screen locks.
import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

RowLayout {
    id: bar
    required property var settings
    property bool busy: false
    visible: settings.roundOpen
    spacing: Kirigami.Units.largeSpacing
    QQC2.Label {
        Layout.fillWidth: true
        wrapMode: Text.WordWrap
        text: "You can make more changes now without your PIN. Press Done when you have finished. It ends by itself after a minute."
    }
    QQC2.Button { objectName: "done"; text: "Done"; enabled: !bar.busy; onClicked: bar.settings.finishRound() }
}
