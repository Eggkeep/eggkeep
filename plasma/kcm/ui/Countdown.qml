// Three seconds to get ready before the camera takes a picture: time to take off glasses or sit up (#774, case 2.6). Shows
// 3, 2, 1. Shared by the settings page and the setup wizard.
import QtQuick

Text {
    id: countdown
    property int remaining: 0         // seconds still to go; 0 while nothing is counted
    property int second: 1000    // the tests make it short
    signal ready()
    readonly property bool counting: remaining > 0

    function start() { remaining = 3; }
    function stop() { remaining = 0; }

    visible: counting
    text: remaining
    font { pixelSize: 64; bold: true }
    horizontalAlignment: Text.AlignHCenter
    Accessible.name: "Ready in " + remaining

    Timer {
        interval: countdown.second
        repeat: true
        running: countdown.counting
        onTriggered: {
            if (countdown.remaining > 1) { countdown.remaining--; return; }
            countdown.stop();
            countdown.ready();
        }
    }
    // Nothing is taken after the page was left.
    onVisibleChanged: if (!visible && counting) stop()
}
