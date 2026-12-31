// The page Face (#786, #911): how the face stands, with a test or the first picture, and then another picture and the
// deletion. Without a camera or Howdy it says what is missing.
import QtQuick
import QtQuick.Layouts
import "face.js" as Face
import "status.js" as Status

Page {
    id: page
    state: Status.told(Status.faceState(facts), Face.pinFirstText())
    statePicture: "face"
    act: face.offer
    actReady: !face.busy
    onActed: face.take()

    // Nothing while the answer is still on its way.
    FaceSection { id: face; Layout.fillWidth: true; settings: page.settings; visible: hasFace !== null || unavailable }
}
