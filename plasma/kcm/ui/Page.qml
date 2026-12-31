// What every page of Eggkeep in System Settings has in common (#786): the way to the Agent, a box that
// says in green, amber, red or grey how things stand, also when Eggkeep is not running, with the action that most people came
// for, and a message when the Agent refused a change. Below it stands what the person has, and rare actions and help last (#911). What a page adds shows only while the Agent answers. A page reaches the Agent only through the Agent Link (AgentLink,
// AgentSettings) and starts no program (ADR-0026).
//
// C4 component: `kcm` (workspace.dsl, container plasma)
import QtQuick
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import org.kde.kcmutils as KCM
import io.github.Eggkeep.AgentLink
import "face.js" as Face
import "fingers.js" as Fingers
import "passkeys.js" as Passkeys
import "pin.js" as Pin
import "status.js" as Status

KCM.SimpleKCM {
    id: page
    // How things stand, for the box at the top: { mood, headline, detail } of status.js, or null for no box.
    property var state: null
    property string statePicture: "" // a kind of MethodPicture inside that box; empty for none
    // The button in that box for something on this very page; empty for none. Without it the box may lead to another page.
    property string act: ""
    property bool actReady: true
    signal acted()
    // Whether the page has something to show only while the Agent answers.
    property bool needsAgent: true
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
    readonly property var names: ({ kcm_eggkeep_pin: "PIN", kcm_eggkeep_fingerprint: "Fingerprint", kcm_eggkeep_face: "Face", kcm_eggkeep_passkeys: "Passkeys", kcm_eggkeep_login: "Login page" })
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

        StateBox {
            objectName: "state"
            readonly property var shown: agentLink.reachable || !page.needsAgent ? page.state : Status.state("bad", "Eggkeep is not running", "Sign-in with the face, a finger or the PIN is off. Your account password still works.")
            mood: shown ? shown.mood : "todo"
            headline: shown ? shown.headline : ""
            detail: shown ? shown.detail : ""
            picture: shown && agentLink.reachable ? page.statePicture : ""
            readonly property bool here: (agentLink.reachable || !page.needsAgent) && page.act !== ""
            action: here ? page.act : shown && shown.action ? shown.action : ""
            ready: !here || page.actReady
            onActed: here ? page.acted() : page.go(shown.page)
        }
        Kirigami.InlineMessage {
            objectName: "not-opened"
            Layout.fillWidth: true
            visible: agentSettings.pageNotOpened !== ""
            type: Kirigami.MessageType.Information
            text: "The page could not be opened from here. Choose " + (page.names[agentSettings.pageNotOpened] || "it") + " in System Settings, under Eggkeep."
        }
        Kirigami.InlineMessage {
            objectName: "refused"
            Layout.fillWidth: true
            visible: agentSettings.error !== ""
            type: Kirigami.MessageType.Warning
            text: agentSettings.error === "InvalidPolicy" ? "That change is not allowed by the policy; nothing was saved."
                : agentSettings.error === "Denied" ? "Eggkeep refused that."
                : "Eggkeep could not do that (" + agentSettings.error + ")."
        }
        ColumnLayout {
            id: ownPart
            objectName: "own"
            Layout.fillWidth: true
            spacing: Kirigami.Units.largeSpacing
            visible: agentLink.reachable || !page.needsAgent
        }
    }
}
