// The page PIN (#786): choose or change the PIN, and start over when it is forgotten.
import QtQuick
import QtQuick.Layouts

Page {
    id: page
    picture: "pin"

    PinSection { Layout.fillWidth: true; settings: page.settings }
    // Also after a reset, when no PIN is set: it then says what is lost.
    ResetSection { Layout.fillWidth: true; settings: page.settings; visible: pinSet || page.settings.resetResult === "reset" }
}
