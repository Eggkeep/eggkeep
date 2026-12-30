// The page PIN (#786, #911): how the PIN stands, with the way to change it, and starting over when it is forgotten.
import QtQuick
import QtQuick.Layouts
import "methods.js" as Methods
import "status.js" as Status

Page {
    id: page
    readonly property var now: Status.told(Status.pinState(facts), Methods.worksFor(settings.policyJson, "pin"))
    // The change is made here, so the box leads to no other page.
    state: now === null ? null : Object.assign({}, now, { action: "" })
    statePicture: "pin"
    act: pin.offers ? now.action || "Change PIN…" : ""
    onActed: pin.start()

    LockSection { Layout.fillWidth: true; settings: page.settings }
    // A PIN that is locked or cannot be used is not changed either: the current one is asked for.
    PinSection { id: pin; Layout.fillWidth: true; settings: page.settings; usable: page.now !== null && page.now.mood !== "bad" }
    // Also after a reset, when no PIN is set: it then says what is lost.
    ResetSection { Layout.fillWidth: true; settings: page.settings; visible: pinSet || page.settings.resetResult === "reset" }
}
