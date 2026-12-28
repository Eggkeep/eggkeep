// The page Face (#786): record, test and delete the face. Without a camera or Howdy it says what is missing.
import QtQuick
import QtQuick.Layouts
import "status.js" as Status

Page {
    id: page
    state: Status.faceState(facts)
    picture: "face"

    // Nothing while the answer is still on its way.
    FaceSection { Layout.fillWidth: true; settings: page.settings; visible: hasFace !== null || unavailable }
}
