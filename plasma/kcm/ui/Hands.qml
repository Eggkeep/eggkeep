// Two hands, seen from above as they lie on the keyboard: a click on a finger chooses it (#774). The words
// for a finger alone are hard for many people. The chosen finger is blue, a recorded one is green, and a recorded one that is
// chosen is green in a blue ring (#911): orange means that something needs the person. Drawn after the brand guide's illustration rules: flat, rounded
// shapes in the logo's colours. Shared by the settings page and the setup
// wizard (C4 components kcm and wizard).
import QtQuick
import QtQuick.Controls.Basic
import "fingers.js" as Fingers

Item {
    id: hands
    property var recorded: []   // fingers that are recorded, by fprintd's names
    property var addable: []    // fingers that can be recorded, by the same names
    property bool choosesRecorded: false // whether a recorded finger can be chosen too, to delete it
    readonly property var choosable: choosesRecorded ? addable.concat(recorded) : addable
    property real zoom: 1       // a finger is a small thing to hit
    property string chosen: ""
    readonly property color blue: "#248de0"
    implicitWidth: 400 * zoom
    implicitHeight: 160 * zoom
    opacity: enabled ? 1 : 0.5

    // One finger of the right hand; the left hand is its mirror image.
    readonly property var shapes: [
        { name: "thumb", x: 20, y: 76, w: 26, h: 62, turn: -40 },
        { name: "index-finger", x: 52, y: 22, w: 24, h: 84, turn: 0 },
        { name: "middle-finger", x: 79, y: 8, w: 24, h: 98, turn: 0 },
        { name: "ring-finger", x: 106, y: 20, w: 24, h: 86, turn: 0 },
        { name: "little-finger", x: 133, y: 42, w: 22, h: 64, turn: 0 }
    ]
    // From left to right, as they lie on the table; the arrow keys go through them in this order.
    readonly property var order: ["left-little-finger", "left-ring-finger", "left-middle-finger", "left-index-finger", "left-thumb",
        "right-thumb", "right-index-finger", "right-middle-finger", "right-ring-finger", "right-little-finger"]
    function step(from, by) {
        for (var i = order.indexOf(from) + by; i >= 0 && i < order.length; i += by)
            if (choosable.indexOf(order[i]) >= 0) { chosen = order[i]; return; }
    }

    activeFocusOnTab: true
    Keys.onLeftPressed: step(chosen, -1)
    Keys.onRightPressed: step(chosen, 1)
    Accessible.role: Accessible.ComboBox
    Accessible.name: "Finger: " + Fingers.fingerWords(chosen) + (recorded.indexOf(chosen) >= 0 ? ", recorded" : "")

    Rectangle { // the keyboard is here
        anchors.fill: parent
        visible: hands.activeFocus
        color: "transparent"; radius: 10
        border { width: 2; color: hands.blue }
    }

    Repeater {
        model: ["left", "right"]
        Item {
            id: hand
            required property string modelData
            readonly property bool mirrored: modelData === "left"
            x: (mirrored ? 0 : 210) * hands.zoom
            y: 3 * hands.zoom
            width: 190 * hands.zoom; height: 152 * hands.zoom
            function across(x, w) { return mirrored ? width - (x + w) * hands.zoom : x * hands.zoom; }

            Rectangle { // the palm
                x: hand.across(52, 103); y: 84 * hands.zoom; width: 103 * hands.zoom; height: 66 * hands.zoom; radius: 24 * hands.zoom
                color: "#e5e9ed"
                border { width: 2; color: "#1f2e45" } // else it is lost on a light window
            }
            Repeater {
                model: hands.shapes
                AbstractButton {
                    id: finger
                    required property var modelData
                    readonly property string name: hand.modelData + "-" + modelData.name
                    readonly property bool has: hands.recorded.indexOf(name) >= 0
                    readonly property bool mine: hands.chosen === name
                    objectName: name
                    x: hand.across(modelData.x, modelData.w); y: modelData.y * hands.zoom
                    width: modelData.w * hands.zoom; height: modelData.h * hands.zoom
                    rotation: hand.mirrored ? -modelData.turn : modelData.turn
                    focusPolicy: Qt.NoFocus
                    enabled: hands.choosable.indexOf(name) >= 0
                    text: Fingers.fingerWords(name)
                    Accessible.name: text + (has ? ", recorded" : "")
                    onClicked: hands.chosen = name
                    HoverHandler { id: over; cursorShape: finger.enabled ? Qt.PointingHandCursor : Qt.ArrowCursor }
                    background: Rectangle {
                        radius: width / 2
                        color: finger.has ? "#4fc48b" : finger.mine ? hands.blue : over.hovered && finger.enabled ? "#c5e0f6" : "#ffffff"
                        border { width: finger.mine ? 5 : 2; color: finger.mine && finger.has ? hands.blue : "#1f2e45" }
                    }
                    contentItem: Text {
                        topPadding: finger.modelData.turn ? 0 : 6 * hands.zoom
                        verticalAlignment: finger.modelData.turn ? Text.AlignVCenter : Text.AlignTop
                        horizontalAlignment: Text.AlignHCenter
                        rotation: -finger.rotation
                        text: finger.has ? "✓" : ""
                        color: "#1f2e45"
                        font { pixelSize: 14 * hands.zoom; bold: true }
                    }
                }
            }
        }
    }
}
