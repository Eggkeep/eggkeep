// What every page of Linux Hello in System Settings has in common (#786): the way to the Agent, a picture that says at a
// glance what the page is about, a line when Linux Hello is not running, and one when the Agent refused a change. What a
// page adds shows only while the Agent answers. A page reaches the Agent only through the Agent Link (AgentLink,
// AgentSettings) and starts no program (ADR-0026).
//
// C4 component: `kcm` (workspace.dsl, container plasma)
import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import org.kde.kcmutils as KCM
import io.github.LinuxHello.AgentLink
import "pin.js" as Pin

KCM.SimpleKCM {
    id: page
    property string picture: ""       // a kind of MethodPicture; empty for none
    property bool saysRunning: false  // also say that Linux Hello runs, not only when it does not
    readonly property alias settings: agentSettings
    readonly property alias link: agentLink
    default property alias own: ownPart.data

    AgentLink {
        id: agentLink
        Component.onCompleted: ping()
        onReachableChanged: if (reachable) agentSettings.refresh()
    }
    AgentSettings { id: agentSettings }
    WhenBack { onBack: if (agentLink.reachable) agentSettings.refresh() }

    // The Agent does not announce that time passes: while the PIN is locked the page asks again, so that what it says
    // counts down (the maintainer's wish, #792).
    Timer {
        objectName: "lock-clock"
        interval: 10000
        repeat: true
        running: agentLink.reachable && page.visible && Pin.lockedSentence(agentSettings.statusJson) !== ""
        onTriggered: agentSettings.refresh()
    }

    ColumnLayout {
        spacing: Kirigami.Units.largeSpacing

        MethodPicture {
            objectName: "picture"
            Layout.alignment: Qt.AlignHCenter
            Layout.preferredWidth: Kirigami.Units.gridUnit * 5
            Layout.preferredHeight: Kirigami.Units.gridUnit * 5
            visible: page.picture !== ""
            kind: page.picture || "pin"
            ink: Kirigami.Theme.highlightColor
        }
        QQC2.Label {
            objectName: "agent-state"
            Layout.fillWidth: true
            wrapMode: Text.WordWrap
            visible: !agentLink.reachable || page.saysRunning
            text: agentLink.reachable ? "Linux Hello is running." : "Linux Hello is not running. Sign-in with the face, a finger or the PIN is off; the account password still works."
        }
        Kirigami.InlineMessage {
            objectName: "refused"
            Layout.fillWidth: true
            visible: agentSettings.error !== ""
            type: Kirigami.MessageType.Warning
            text: agentSettings.error === "InvalidPolicy" ? "That change is not allowed by the policy; nothing was saved."
                : agentSettings.error === "Denied" ? "Linux Hello refused that."
                : "Linux Hello could not do that (" + agentSettings.error + ")."
        }
        ColumnLayout {
            id: ownPart
            objectName: "own"
            Layout.fillWidth: true
            spacing: Kirigami.Units.largeSpacing
            visible: agentLink.reachable
        }
    }
}
