// The page Overview (#786): the worst of how things stand, a locked PIN, what else needs attention, and a line for each way
// to sign in and for the passkeys. Each line, and a button where something is to be done, leads to the page for it: the
// Agent Link asks the running System Settings to show that page, and nothing here starts a program (ADR-0026).
import QtQuick
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import "status.js" as Status
import "methods.js" as Methods

Page {
    id: page
    readonly property var rows: Status.rows(settings.statusJson, [])
    // A locked PIN has a box of its own, which says it large.
    state: facts.locked ? null : Status.overallState(facts, rows)
    statePicture: state !== null && state.code !== "" ? "pin" : ""

    LockBanner { Layout.fillWidth: true; statusJson: page.settings.statusJson }
    StatusSection {
        Layout.fillWidth: true
        statusJson: page.settings.statusJson
        without: ["pin-locked", page.state !== null ? page.state.code : ""]
        onSeen: page.settings.wrongPinsSeen()
        onChange: page.go("kcm_linuxhello_pin")
    }
    Frame {
        objectName: "ways"
        visible: page.facts.hasPin !== null
        Repeater {
            model: [{ kind: "pin", name: "PIN", now: Status.pinState(page.facts) }, { kind: "fingerprint", name: "Fingerprint", now: Status.fingerState(page.facts) },
                    { kind: "face", name: "Face", now: Status.faceState(page.facts) }, { kind: "passkey", name: "Passkeys", now: Status.passkeyState(page.facts) }].filter(function (way) { return way.now !== null; })
            delegate: ColumnLayout {
                id: way
                required property var modelData
                required property int index
                Layout.fillWidth: true
                spacing: 0
                Kirigami.Separator { visible: way.index > 0; Layout.fillWidth: true }
                WayRow {
                    objectName: "way-" + way.modelData.kind
                    kind: way.modelData.kind
                    name: way.modelData.name
                    mood: way.modelData.now.mood
                    // The box above says the rest about the PIN.
                    detail: way.modelData.now.headline + "."
                    where: way.modelData.now.mood === "good" && kind !== "passkey" ? Methods.worksFor(page.settings.policyJson, kind) : ""
                    onClicked: page.go(kind === "passkey" ? "kcm_linuxhello_passkeys" : "kcm_linuxhello_" + kind)
                }
            }
        }
    }
}
