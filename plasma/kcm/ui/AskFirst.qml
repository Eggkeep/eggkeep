// Asks once more before something is deleted, and names it. The PIN is asked for after that, in Linux Hello's own window
// (#879).
import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

ColumnLayout {
    id: ask
    property string question: "" // "Delete your face?"; empty while nothing is asked
    property string action: ""   // on the button: "Delete"
    signal confirmed()
    signal cancelled()
    visible: question !== ""
    spacing: Kirigami.Units.smallSpacing
    onVisibleChanged: if (visible) no.forceActiveFocus()

    QQC2.Label { objectName: "question"; Layout.fillWidth: true; wrapMode: Text.WordWrap; text: ask.question; font.bold: true }
    RowLayout {
        spacing: Kirigami.Units.largeSpacing
        QQC2.Button { objectName: "confirm"; text: ask.action; onClicked: ask.confirmed() }
        QQC2.Button { id: no; objectName: "keep"; text: "Cancel"; Keys.onEscapePressed: ask.cancelled(); onClicked: ask.cancelled() }
    }
}
