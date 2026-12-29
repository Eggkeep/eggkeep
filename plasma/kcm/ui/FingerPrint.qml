// A fingerprint that fills with every touch while a finger is recorded, as phones show it (#774). It says how far the
// recording is, not what the sensor saw: no picture of a finger ever reaches this window. While a finger is tested it is
// empty and grey, because green looks finished and one more touch is needed; it is green again once the finger was
// recognised. Shared by the settings page and the setup wizard.
import QtQuick

Item {
    id: root
    property real share: 0            // 0 to 1, how much is recorded
    property bool complete: false     // recorded, or recognised in a test: green, with a tick
    property bool tested: false       // a finger is tested: grey until `complete`, whatever was recorded
    property bool missed: false       // the last touch did not read well: it shakes once
    property color faint: "#5c6f89"
    property color bright: "#f8982a"
    property color done: "#4fc48b"
    Accessible.role: Accessible.ProgressBar
    Accessible.name: complete ? (tested ? "The finger works" : "The finger is recorded") : tested ? "Not tested yet" : Math.round(share * 100) + " percent recorded"
    implicitWidth: 150
    implicitHeight: 170

    property real shown: complete ? 1 : tested ? 0 : Math.max(0, Math.min(1, share))
    Behavior on shown { NumberAnimation { duration: 450; easing.type: Easing.OutCubic } }
    onShownChanged: ridges.requestPaint()
    onCompleteChanged: ridges.requestPaint()
    onMissedChanged: if (missed) shake.restart()

    SequentialAnimation {
        id: shake
        NumberAnimation { target: ridges; property: "x"; to: -8; duration: 60 }
        NumberAnimation { target: ridges; property: "x"; to: 8; duration: 90 }
        NumberAnimation { target: ridges; property: "x"; to: 0; duration: 60 }
    }

    Canvas {
        id: ridges
        width: root.width; height: root.height
        onPaint: {
            var c = getContext("2d");
            c.reset();
            c.scale(width / 150, height / 170);
            c.lineWidth = 5; c.lineCap = "round";
            // Arches around one middle, longer towards the outside, with gaps as real ridges have.
            function draw(colour) {
                c.strokeStyle = colour;
                for (var i = 0; i < 7; i++) {
                    var r = 8 + i * 10, legs = 22 + i * 5, gap = 0.25 + (i % 3) * 0.35;
                    c.beginPath(); c.moveTo(75 - r, 78 + legs); c.lineTo(75 - r, 78); c.arc(75, 78, r, Math.PI, 2 * Math.PI - gap, false); c.stroke();
                    c.beginPath(); c.arc(75, 78, r, 2 * Math.PI - gap + 9 / r, 2 * Math.PI, false); c.lineTo(75 + r, 78 + legs - (i % 2) * 14); c.stroke();
                }
            }
            draw(root.faint);
            // What is recorded grows from the middle.
            c.save(); c.beginPath(); c.arc(75, 88, root.shown * 105, 0, 2 * Math.PI); c.clip();
            draw(root.complete ? root.done : root.bright);
            c.restore();
        }
    }
    Rectangle {
        anchors { right: parent.right; bottom: parent.bottom }
        width: 44; height: 44; radius: 22
        color: root.done
        scale: root.complete && root.shown > 0.95 ? 1 : 0
        visible: scale > 0
        Behavior on scale { NumberAnimation { duration: 250; easing.type: Easing.OutBack } }
        Text { anchors.centerIn: parent; text: "✓"; color: "#1f2e45"; font { pixelSize: 26; bold: true } }
    }
}
