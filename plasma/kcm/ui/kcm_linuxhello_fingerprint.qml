// The page Fingerprint (#786): the recorded fingers. Without a reader it says what is missing.
import QtQuick
import QtQuick.Layouts

Page {
    id: page
    picture: "fingerprint"

    // Nothing while the answer is still on its way.
    FingerprintSection { Layout.fillWidth: true; settings: page.settings; visible: enrolled !== null || unavailable }
}
