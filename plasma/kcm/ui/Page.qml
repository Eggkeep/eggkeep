// What every page of Linux Hello in System Settings has in common (#786): the way to the Agent, a picture that says at a
// glance what the page is about, a box that says in green, amber or red how things stand, also when Linux Hello is not
// running, and one when the Agent refused a change. What a page adds shows only while the Agent answers. A page reaches the Agent only through the Agent Link (AgentLink,
// AgentSettings) and starts no program (ADR-0026).
//
// C4 component: `kcm` (workspace.dsl, container plasma)
import QtQuick
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import org.kde.kcmutils as KCM
import io.github.LinuxHello.AgentLink
import "face.js" as Face
import "fingers.js" as Fingers
import "passkeys.js" as Passkeys
import "pin.js" as Pin
import "status.js" as Status

KCM.SimpleKCM {
    id: page
    property string picture: ""       // a kind of MethodPicture; empty for none
    // How things stand, for the box at the top: { mood, headline, detail } of status.js, or null for no box.
    property var state: null
    property string statePicture: "" // a kind of MethodPicture inside that box; empty for none
    // What the pages say it with; the sections read the same.
    readonly property var facts: ({
        hasPin: Pin.isSet(agentSettings.pinJson), locked: Pin.lockedSentence(agentSettings.statusJson), codes: Status.codes(agentSettings.statusJson),
        paused: Status.pausedMinutes(agentSettings.statusJson),
        fingers: Fingers.enrolled(agentSettings.fingersJson), noReader: Fingers.unavailable(agentSettings.fingersJson),
        hasFace: Face.hasFace(agentSettings.faceJson), noCamera: Face.unavailable(agentSettings.faceJson),
        websites: Passkeys.websites(agentSettings.websitesJson)
    })
    readonly property alias settings: agentSettings
    readonly property alias link: agentLink
    default property alias own: ownPart.data

    // The pages by the names of their descriptions, for the person who has to open one by hand.
    readonly property var names: ({ kcm_linuxhello_pin: "PIN", kcm_linuxhello_fingerprint: "Fingerprint", kcm_linuxhello_face: "Face", kcm_linuxhello_passkeys: "Passkeys" })
    function go(name) { agentSettings.openPage(name); }

    AgentLink {
        id: agentLink
        Component.onCompleted: ping()
        onReachableChanged: if (reachable) agentSettings.refresh()
    }
    AgentSettings { id: agentSettings }
    WhenBack { onBack: if (agentLink.reachable) agentSettings.refresh() }

    // The Agent does not announce that time passes: while the PIN is locked or paused the page asks again, so that what it says
    // counts down (the maintainer's wish, #792).
    Timer {
        objectName: "lock-clock"
        interval: 10000
        repeat: true
        running: agentLink.reachable && page.visible && (Pin.lockedSentence(agentSettings.statusJson) !== "" || Status.pausedMinutes(agentSettings.statusJson) > 0)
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
        StateBox {
            objectName: "state"
            readonly property var shown: agentLink.reachable ? page.state : Status.state("bad", "Linux Hello is not running", "Sign-in with the face, a finger or the PIN is off. Your account password still works.")
            mood: shown ? shown.mood : "todo"
            headline: shown ? shown.headline : ""
            detail: shown ? shown.detail : ""
            picture: shown && agentLink.reachable ? page.statePicture : ""
            action: shown && shown.action ? shown.action : ""
            onActed: page.go(shown.page)
        }
        Kirigami.InlineMessage {
            objectName: "not-opened"
            Layout.fillWidth: true
            visible: agentSettings.pageNotOpened !== ""
            type: Kirigami.MessageType.Information
            text: "The page could not be opened from here. Choose " + (page.names[agentSettings.pageNotOpened] || "it") + " in System Settings, under Linux Hello."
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
