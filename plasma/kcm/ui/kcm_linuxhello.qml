// The page Overview (#786): how things stand, a locked PIN, what else needs attention, and for each way to sign in whether
// it works and where it may be used. The other pages are listed beside it, so it has no links: a link would start a
// program, which ADR-0026 forbids.
import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import "status.js" as Status
import "methods.js" as Methods

Page {
    id: page
    // A locked PIN has a box of its own, which says it large.
    state: facts.locked ? null : Status.overallState(facts, Status.rows(settings.statusJson, ""))

    LockBanner { Layout.fillWidth: true; statusJson: page.settings.statusJson }
    StatusSection { Layout.fillWidth: true; statusJson: page.settings.statusJson; without: "pin-locked"; onSeen: page.settings.wrongPinsSeen() }
    Repeater {
        model: [{ kind: "pin", name: "PIN", now: Status.pinState(page.facts) }, { kind: "fingerprint", name: "Fingerprint", now: Status.fingerState(page.facts) },
                { kind: "face", name: "Face", now: Status.faceState(page.facts) }].filter(function (way) { return way.now !== null; })
        delegate: StateBox {
            id: way
            required property var modelData
            readonly property string where: modelData.now.mood === "good" ? Methods.worksFor(page.settings.policyJson, modelData.kind) : ""
            objectName: "way-" + modelData.kind
            plain: true
            picture: modelData.kind
            mood: modelData.now.mood
            level: 3
            headline: modelData.name
            detail: modelData.now.headline + "." + (modelData.now.detail && !page.facts.locked ? " " + modelData.now.detail : "")
            QQC2.Label { objectName: "where-" + way.modelData.kind; Layout.fillWidth: true; wrapMode: Text.WordWrap; visible: text !== ""; text: way.where; opacity: 0.75 }
        }
    }
}
