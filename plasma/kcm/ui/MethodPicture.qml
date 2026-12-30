// A picture for each way to sign in: a fingerprint, the number keys, or the outline of a face, and a key for passkeys (#774). It tells the
// person at a glance what is asked for, before they read a word. Drawn here and not kept as an image file, so that the
// confined passkey window needs to read nothing more. For that window and the settings page.
import QtQuick

Canvas {
    id: root
    property string kind: "fingerprint"   // "fingerprint", "pin", "face" or "passkey"
    property color ink: "#f8982a"
    implicitWidth: 100
    implicitHeight: 100
    // The words beside it say the same.
    Accessible.ignored: true

    onKindChanged: requestPaint()
    onInkChanged: requestPaint()
    onWidthChanged: requestPaint()
    onHeightChanged: requestPaint()

    // Each drawing fills a square of 100 by 100.
    onPaint: {
        var c = getContext("2d");
        c.reset();
        var side = Math.min(width, height);
        c.translate((width - side) / 2, (height - side) / 2);
        c.scale(side / 100, side / 100);
        c.strokeStyle = ink;
        c.fillStyle = ink;
        c.lineWidth = 4.5;
        c.lineCap = "round";
        c.lineJoin = "round";
        if (kind === "pin") drawKeys(c);
        else if (kind === "face") drawFace(c);
        else if (kind === "passkey") drawKey(c);
        else drawPrint(c);
    }

    // Arches around one middle, with gaps as real ridges have.
    function drawPrint(c) {
        for (var i = 0; i < 5; i++) {
            var r = 5 + i * 9, legs = 22 + i * 4, gap = 0.3 + (i % 3) * 0.4;
            c.beginPath(); c.moveTo(50 - r, 48 + legs); c.lineTo(50 - r, 48); c.arc(50, 48, r, Math.PI, 2 * Math.PI - gap, false); c.stroke();
            c.beginPath(); c.arc(50, 48, r, 2 * Math.PI - gap + 9 / r, 2 * Math.PI, false); c.lineTo(50 + r, 48 + legs + 8 - (i % 2) * 14); c.stroke();
        }
    }

    // The number keys as on a phone: 1 to 9, and 0 below.
    function drawKeys(c) {
        c.lineWidth = 2.5;
        c.font = "bold 13px sans-serif";
        c.textAlign = "center";
        c.textBaseline = "middle";
        for (var i = 0; i < 10; i++) {
            var column = i === 9 ? 1 : i % 3, row = Math.floor(i / 3);
            var x = 14 + column * 26, y = 3 + row * 24;
            c.beginPath(); c.roundedRect(x, y, 20, 19, 5, 5); c.stroke();
            c.fillText(i === 9 ? "0" : String(i + 1), x + 10, y + 10);
        }
    }

    // A key: its ring on the left, two teeth on the right.
    function drawKey(c) {
        c.beginPath(); c.arc(28, 50, 20, 0, 2 * Math.PI); c.stroke();
        c.beginPath(); c.moveTo(48, 50); c.lineTo(94, 50); c.lineTo(94, 66); c.moveTo(78, 50); c.lineTo(78, 62); c.stroke();
        c.beginPath(); c.arc(22, 50, 4, 0, 2 * Math.PI); c.fill();
    }

    // A head with ears, eyes, nose and mouth, in the corners of a camera's frame.
    function drawFace(c) {
        for (var i = 0; i < 4; i++) {
            c.save(); c.translate(50, 50); c.rotate(i * Math.PI / 2);
            c.beginPath(); c.moveTo(-46, -30); c.lineTo(-46, -40); c.arc(-40, -40, 6, Math.PI, 1.5 * Math.PI, false); c.lineTo(-30, -46); c.stroke();
            c.restore();
        }
        c.lineWidth = 3.5;
        c.beginPath(); c.moveTo(27, 42);
        c.bezierCurveTo(27, 8, 73, 8, 73, 42);
        c.bezierCurveTo(73, 66, 62, 82, 50, 82);
        c.bezierCurveTo(38, 82, 27, 66, 27, 42); c.stroke();
        c.beginPath(); c.moveTo(26, 42); c.bezierCurveTo(17, 40, 19, 58, 28, 57); c.stroke();
        c.beginPath(); c.moveTo(74, 42); c.bezierCurveTo(83, 40, 81, 58, 72, 57); c.stroke();
        c.beginPath(); c.arc(41, 42, 3, 0, 2 * Math.PI); c.fill();
        c.beginPath(); c.arc(59, 42, 3, 0, 2 * Math.PI); c.fill();
        c.beginPath(); c.moveTo(50, 44); c.lineTo(47, 56); c.lineTo(52, 56); c.stroke();
        c.beginPath(); c.moveTo(41, 66); c.quadraticCurveTo(50, 73, 59, 66); c.stroke();
    }
}
