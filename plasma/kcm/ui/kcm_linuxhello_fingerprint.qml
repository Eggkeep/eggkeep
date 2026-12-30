// The page Fingerprint (#786, #911): how the fingers stand, with a test, and the hands, on which a finger is recorded or
// deleted. Without a reader it says what is missing.
import QtQuick
import QtQuick.Layouts
import "fingers.js" as Fingers
import "status.js" as Status

Page {
    id: page
    state: Status.told(Status.fingerState(facts), Fingers.pinFirstText())
    statePicture: "fingerprint"
    act: fingers.canTest ? "Test a finger" : ""
    actReady: !fingers.busy
    onActed: fingers.tryOut()

    // Nothing while the answer is still on its way.
    FingerprintSection { id: fingers; Layout.fillWidth: true; settings: page.settings; visible: enrolled !== null || unavailable }
}
