// How an action is going and how it ended, right beside the button that started it, large enough to be seen (#774,
// #786). While it runs: a turning circle. It worked: green, with a tick. It did not: a box that the person closes with
// OK, so that nobody misses it and thinks the change was made.
import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import "feedback.js" as Kinds

Item {
    id: feedback
    property string result: ""  // as AgentSettings gives it
    property string text: ""    // the section's words for it
    property string kind: Kinds.kind(result)
    property bool urgent: false // red, for a wait that people must not take for a fault
    signal acknowledged()       // OK in the box
    readonly property alias failure: box

    visible: text !== "" && kind !== "" && kind !== "bad"
    implicitWidth: visible ? Math.min(line.implicitWidth + 24, Kirigami.Units.gridUnit * 26) : 0
    implicitHeight: visible ? line.implicitHeight + 16 : 0
    Layout.fillWidth: false

    onKindChanged: if (kind === "bad" && text !== "") box.open(); else box.close()
    onTextChanged: if (kind === "bad" && text !== "") box.open()

    // The colour of the kind, from the person's own colour scheme; the text keeps the normal colour, so that it is
    // readable in every scheme.
    readonly property color accent: kind === "good" ? Kirigami.Theme.positiveTextColor : urgent && kind === "busy" ? Kirigami.Theme.negativeTextColor : Kirigami.Theme.disabledTextColor
    Rectangle {
        anchors.fill: parent
        radius: 6
        color: Qt.tint(Kirigami.Theme.backgroundColor, Qt.alpha(feedback.accent, 0.18))
        border { width: 2; color: feedback.accent }
    }
    RowLayout {
        id: line
        anchors { left: parent.left; right: parent.right; verticalCenter: parent.verticalCenter; margins: 12 }
        spacing: Kirigami.Units.largeSpacing
        QQC2.BusyIndicator { visible: feedback.kind === "busy"; running: visible; implicitWidth: 26; implicitHeight: 26 }
        QQC2.Label { visible: feedback.kind === "good"; text: "✓"; font { bold: true; pixelSize: 20 } color: Kirigami.Theme.positiveTextColor }
        QQC2.Label {
            objectName: "feedback-text"
            Layout.fillWidth: true
            wrapMode: Text.WordWrap
            text: feedback.text
            font { bold: true; pointSize: Kirigami.Theme.defaultFont.pointSize * 1.15 }
            color: Kirigami.Theme.textColor
        }
    }
    QQC2.Dialog {
        id: box
        objectName: "failure"
        parent: QQC2.Overlay.overlay
        anchors.centerIn: parent
        width: Math.min(Kirigami.Units.gridUnit * 24, parent ? parent.width - 40 : 400)
        modal: true
        // The keyboard goes to OK, and back to where the person was once the box is closed. A button of Qt takes
        // the space bar only, so Enter has its own way.
        focus: true
        onOpened: standardButton(QQC2.Dialog.Ok).forceActiveFocus()
        Shortcut { sequences: ["Return", "Enter"]; enabled: box.opened; onActivated: box.accept() }
        title: "That did not work"
        standardButtons: QQC2.Dialog.Ok
        onAccepted: feedback.acknowledged()
        contentItem: RowLayout {
            spacing: Kirigami.Units.largeSpacing
            Kirigami.Icon { source: "dialog-error"; implicitWidth: Kirigami.Units.iconSizes.medium; implicitHeight: implicitWidth }
            QQC2.Label { objectName: "failure-text"; Layout.fillWidth: true; wrapMode: Text.WordWrap; text: feedback.text }
        }
    }
}
