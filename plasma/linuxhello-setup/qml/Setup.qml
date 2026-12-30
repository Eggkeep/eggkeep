// The setup wizard's steps: what Linux Hello is, the PIN, a finger, the face, and what comes next (UX8;
// #745). Part of the setup wizard (C4 component wizard).
//
// `settings` is the AgentSettings object of the Agent Link plugin, or any object with the same properties
// and calls (the tests use a plain QtObject). The first PIN is chosen here and goes to the Agent only through it, over
// the PIN socket (ADR-0021). After that Linux Hello's own window asks for the PIN, as everywhere (#879). The wizard starts no program.
//
// After the PIN is set the person tries it out in that window. That PIN opens a round of changes
// (ADR-0027, amendment of 2026-12-28; #827), so that the finger and the face need no second one while the round is
// open (`settings.roundOpen`). The wizard keeps no PIN.
//
// The side shows the penguin and all steps, so that the person sees where they are and can go back to any
// step, also to the welcome (#774). Colours are those of the person's desktop (Colours.qml).
import QtQuick
import QtQuick.Controls.Basic
import "pin.js" as Pin
import "fingers.js" as Fingers
import "face.js" as Face
import "pinwindow.js" as PinWindow
import "setup.js" as Steps

Rectangle {
    id: setup
    required property var settings
    required property bool reachable
    signal finished()

    property Colours colours: Colours { }
    property string step: "welcome"
    readonly property var hasPin: Pin.isSet(settings.pinJson)
    readonly property var fingers: Fingers.enrolled(settings.fingersJson)
    readonly property var face: Face.hasFace(settings.faceJson)
    readonly property bool busy: settings.pinResult === "running" || pinFirst.asking || Fingers.busy(settings.fingerResult) || Face.busy(settings.faceResult) || countdown.counting
    readonly property bool mayGoOn: Steps.mayGoOn(step, hasPin, busy)

    readonly property string heading: ({
        welcome: "Hello!", pin: "Choose your PIN", finger: "Add your fingerprint", face: "Add your face", done: "You are all set"
    })[step]

    color: colours.window
    readonly property var list: Steps.steps(fingers, face)

    function goOn() {
        if (step === "done") { finished(); return; }
        if (mayGoOn) step = Steps.after(step, list);
    }
    function goBack() {
        if (!busy) step = Steps.before(step, list);
    }
    function goTo(target) {
        if (Steps.mayGoTo(target, hasPin, busy) && reachable) step = target;
    }
    Component.onCompleted: next.forceActiveFocus()
    onStepChanged: {
        pinFirst.said = "";
        for (var field of [newPin, again]) field.text = "";
        if (step === "pin" && hasPin !== true) newPin.forceActiveFocus();
        else if (step === "pin" && !pinWorks) tryButton.forceActiveFocus();
        else if (step === "finger") hands.forceActiveFocus();
        else if (step === "face") faceButton.forceActiveFocus();
        else next.forceActiveFocus();
    }

    // The PIN is typed in Linux Hello's own window, also when it is tried out (#879).
    PinFirst { id: pinFirst; objectName: "pin-first-flow"; settings: setup.settings }
    readonly property string pinSaid: pinFirst.asking ? (pinFirst.late ? PinWindow.lateText() + " " : "") + PinWindow.askingText() : pinFirst.said
    // Whether the person tried out the PIN here and it was right.
    property bool pinWorks: false
    readonly property string fingerResult: settings.fingerResult
    readonly property string faceResult: settings.faceResult
    function tryPin() {
        if (!busy) pinFirst.run(function () { setup.pinWorks = true; next.forceActiveFocus(); });
    }
    // A change that came too late for its round: the window asks for the PIN again.
    onFingerResultChanged: {
        if (fingerResult === "recorded") Qt.callLater(testFinger);
        else if (testing && !busy && step === "finger") next.forceActiveFocus();
        else if (fingerResult === "round-closed") Qt.callLater(recordFinger, true);
    }
    onFaceResultChanged: if (faceResult === "round-closed") Qt.callLater(recordFace, true)
    onFinished: settings.finishRound()
    // One more touch after each finger shows whether it works.
    property bool testing: false
    function testFinger() { testing = true; settings.testFinger(); }

    // The Agent does not announce that Howdy was installed: while no face can be used the window asks again, so that the step
    // "Your face" appears by itself (#784).
    Timer {
        objectName: "face-appears"
        interval: 10000; repeat: true
        running: setup.reachable && setup.visible && !setup.busy && Face.unavailable(setup.settings.faceJson)
        onTriggered: setup.settings.refresh()
    }

    // The PIN step.
    readonly property string pinProblem: newPin.text === "" || again.text === "" ? "" : Pin.problem(newPin.text, again.text, settings.rulesJson)
    function savePin() {
        if (busy || newPin.text === "" || again.text === "" || pinProblem !== "") return;
        settings.setPin(newPin.text);
        newPin.text = ""; again.text = "";
    }
    onHasPinChanged: if (hasPin && step === "pin") tryButton.forceActiveFocus()

    // While a finger is recorded, and until the person goes on, the print takes the place of the form.
    property bool anotherFinger: false
    readonly property bool showsPrint: fingerResult === "recording" || ((fingerResult === "recorded" || testing) && !anotherFinger)
    function recordFinger(again) {
        if (busy || hands.chosen === "") return;
        pinFirst.run(function () {
            setup.anotherFinger = false; setup.testing = false;
            setup.settings.enrolFinger(hands.chosen);
        }, again);
    }
    function recordFace(again) {
        if (busy) return;
        pinFirst.run(function () { setup.faceTested = false; countdown.start(); }, again);
    }
    // The last face action was the test, so a miss is not called a wrong PIN.
    property bool faceTested: false

    component Words: Text {
        width: parent ? parent.width : 0
        visible: text !== ""
        color: setup.colours.text
        font.pixelSize: 15
        lineHeight: 1.25
        wrapMode: Text.WordWrap
        textFormat: Text.PlainText
    }
    component Secret: TextField {
        width: 280
        echoMode: TextInput.Password
        inputMethodHints: Qt.ImhSensitiveData | Qt.ImhNoPredictiveText
        placeholderTextColor: setup.colours.quiet
        color: setup.colours.fieldText
        selectionColor: setup.colours.accent
        selectedTextColor: setup.colours.accentText
        Accessible.name: placeholderText
        background: Rectangle { color: setup.colours.field; border { color: parent.activeFocus ? setup.colours.accent : setup.colours.line; width: parent.activeFocus ? 2 : 1 } radius: 6 }
    }
    component Push: Button {
        id: push
        property bool main: false
        opacity: enabled ? 1 : 0.5
        Keys.onReturnPressed: clicked()
        Keys.onEnterPressed: clicked()
        contentItem: Text { text: push.text; color: push.main ? setup.colours.accentText : setup.colours.buttonText; font.pixelSize: 14; horizontalAlignment: Text.AlignHCenter; verticalAlignment: Text.AlignVCenter }
        background: Rectangle {
            implicitWidth: 104; implicitHeight: 36; radius: 18
            color: push.main ? setup.colours.accent : setup.colours.button
            border { color: push.activeFocus ? (push.main ? setup.colours.text : setup.colours.accent) : push.main ? setup.colours.accent : setup.colours.line; width: push.activeFocus ? 2 : 1 }
        }
    }

    // One thing to do, with its number.
    component Todo: Row {
        id: todo
        property int number
        property string words
        width: parent ? parent.width : 0
        spacing: 12
        Rectangle {
            width: 26; height: 26; radius: 13; color: setup.colours.accent
            Text { anchors.centerIn: parent; text: todo.number; color: setup.colours.accentText; font { pixelSize: 14; bold: true } }
        }
        Words { width: todo.width - 38; topPadding: 3; text: todo.words }
    }

    // A box that stands out: `good` for something that worked, else something to remember.
    component Note: Rectangle {
        id: note
        property bool good: false
        property string head
        property string words
        width: parent ? parent.width : 0
        height: inside.implicitHeight + 28
        radius: 10
        color: good ? setup.colours.goodField : setup.colours.raised
        border { width: 1; color: good ? setup.colours.good : setup.colours.line }
        Row {
            id: inside
            anchors { left: parent.left; right: parent.right; top: parent.top; margins: 14 }
            spacing: 12
            Rectangle {
                width: 30; height: 30; radius: 15
                color: note.good ? setup.colours.good : setup.colours.accent
                Text { anchors.centerIn: parent; text: note.good ? "✓" : "i"; color: note.good ? setup.colours.goodText : setup.colours.accentText; font { pixelSize: 18; bold: true } }
            }
            Column {
                width: inside.width - 42
                spacing: 4
                Words { text: note.head; font { pixelSize: 17; bold: true } }
                Words { text: note.words }
            }
        }
    }

    // The side: the penguin, and the way through the steps.
    Rectangle {
        id: side
        anchors { top: parent.top; bottom: parent.bottom; left: parent.left }
        width: 224
        color: setup.colours.raised

        Rectangle {
            id: field
            width: parent.width; height: 176
            color: "#248de0" // the brand's blue, which the brand guide allows here
            Image {
                objectName: "penguin"
                anchors.centerIn: parent
                width: 168; height: 168
                sourceSize { width: 336; height: 336 }
                source: "linuxhello.svg"
                Accessible.ignored: true
            }
        }
        Column {
            anchors { top: field.bottom; topMargin: 18; left: parent.left; right: parent.right; margins: 12 }
            spacing: 4
            Repeater {
                model: setup.list
                AbstractButton {
                    id: entry
                    required property string modelData
                    required property int index
                    readonly property bool current: modelData === setup.step
                    readonly property bool complete: Steps.isDone(modelData, setup.step, setup.hasPin, setup.fingers, setup.face)
                    readonly property bool skipped: Steps.isSkipped(modelData, setup.step, setup.list, setup.fingers, setup.face)
                    objectName: "go-" + modelData
                    width: parent.width; height: 40
                    enabled: current || (setup.reachable && Steps.mayGoTo(modelData, setup.hasPin, setup.busy))
                    text: Steps.name(modelData)
                    Accessible.name: "Step " + (index + 1) + ", " + text + (complete ? ", done" : skipped ? ", skipped" : "") + (current ? ", you are here" : "")
                    onClicked: setup.goTo(modelData)
                    Keys.onReturnPressed: clicked()
                    Keys.onEnterPressed: clicked()
                    HoverHandler { cursorShape: entry.enabled ? Qt.PointingHandCursor : Qt.ArrowCursor }
                    background: Rectangle {
                        radius: 8
                        color: entry.current ? setup.colours.window : entry.hovered && entry.enabled ? setup.colours.hover : "transparent"
                        border { width: entry.activeFocus ? 2 : 0; color: setup.colours.accent }
                    }
                    contentItem: Row {
                        leftPadding: 8; spacing: 12
                        Rectangle {
                            width: 26; height: 26; radius: 13
                            anchors.verticalCenter: parent.verticalCenter
                            color: entry.current ? setup.colours.accent : entry.complete ? setup.colours.good : "transparent"
                            border { width: entry.current || entry.complete ? 0 : 1; color: setup.colours.line }
                            Text {
                                anchors.centerIn: parent
                                text: entry.complete && !entry.current ? "✓" : entry.skipped ? "–" : entry.index + 1
                                color: entry.current ? setup.colours.accentText : entry.complete ? setup.colours.goodText : setup.colours.text
                                font { pixelSize: 14; bold: true }
                            }
                        }
                        Text {
                            anchors.verticalCenter: parent.verticalCenter
                            text: entry.text
                            color: setup.colours.text
                            font { pixelSize: 14; bold: entry.current }
                        }
                    }
                }
            }
        }
    }

    Text {
        id: title
        objectName: "heading"
        anchors { top: parent.top; left: side.right; right: parent.right; margins: 28 }
        text: setup.heading
        color: setup.colours.text
        font { pixelSize: 28; bold: true }
    }

    Flickable {
        id: page
        anchors { top: title.bottom; topMargin: 18; left: side.right; right: parent.right; leftMargin: 28; rightMargin: 28; bottom: buttons.top; bottomMargin: 12 }
        contentHeight: body.implicitHeight
        clip: true
        boundsBehavior: Flickable.StopAtBounds

        Column {
            id: body
            width: page.width
            spacing: 12

            Words {
                objectName: "not-running"
                visible: !setup.reachable
                color: setup.colours.warning
                text: "Linux Hello is not running, so nothing can be set up now. Your account password works as always."
            }

            Column { // welcome
                width: parent.width; spacing: 12; visible: setup.step === "welcome"
                Words { text: "Let's make signing in easier. From now on you can use a PIN, your finger or your face instead of typing your password." }
                Words { text: "This takes about two minutes:" }
                Todo { number: 1; words: "You choose a PIN." }
                Todo { number: 2; words: setup.fingers !== null && setup.face !== null ? "You add a finger and your face, if you like." : setup.fingers !== null ? "You add a finger, if you like." : setup.face !== null ? "You add your face, if you like." : "That is all. A finger or your face can follow later." }
                Words { text: "You can go back at any time. And your password keeps working, whatever you choose here." }
            }

            Column { // pin
                width: parent.width; spacing: 12; visible: setup.step === "pin"
                Note {
                    objectName: "pin-set"; good: true; visible: setup.hasPin === true
                    head: setup.settings.pinResult === "success" ? "Success! Your PIN is set. Well done!" : "Your PIN is set."
                    words: "It works on this computer only, and is protected by the computer's security chip, the TPM."
                }
                Words { visible: setup.hasPin === true && !setup.pinWorks; text: "Now try it out. Linux Hello asks for your PIN in a window of its own, here and whenever you change something. Take a look at it, so that you know it." }
                Push { id: tryButton; objectName: "try-pin"; text: "Try it out"; main: true; visible: setup.hasPin === true && !setup.pinWorks; enabled: !setup.busy; onClicked: setup.tryPin() }
                Words { objectName: "test-said"; font.bold: true; text: setup.hasPin ? setup.pinSaid : "" }
                Note { objectName: "pin-works"; good: true; visible: setup.hasPin === true && setup.pinWorks; head: "It works! Well done."; words: "This is how you will sign in from now on." }
                Note {
                    objectName: "pin-forgotten"; visible: setup.hasPin === true
                    head: "If you forget your PIN"
                    words: "Your password still works. You can start over in System Settings, under Linux Hello, on the page PIN, but the passkeys kept in this computer are then lost."
                }
                Words { objectName: "pin-why"; text: setup.hasPin ? "" : "Your PIN always works, also when your finger or your face does not. It works on this computer only, so choose one that you use nowhere else." }
                Column { // the answer on the website, or its address when the desktop cannot open it (#833)
                    width: parent.width; spacing: 4; visible: !setup.hasPin
                    Push { objectName: "why-pin"; text: "Why do I need a PIN?"; onClicked: setup.settings.openAnswer("why-pin") }
                    Words { objectName: "why-pin-address"; text: setup.settings.answerAddress ? "Your browser could not be opened. The page is " + setup.settings.answerAddress : ""; wrapMode: Text.WrapAnywhere }
                }
                Todo { visible: !setup.hasPin; number: 1; words: "Type a PIN. " + Pin.rulesSentence(setup.settings.rulesJson) }
                Secret { id: newPin; objectName: "new-pin"; visible: !setup.hasPin; readOnly: setup.busy; placeholderText: "PIN"; onAccepted: again.forceActiveFocus() }
                Todo { visible: !setup.hasPin; number: 2; words: "Type it again, so that a slip does not lock you out." }
                Secret { id: again; objectName: "again"; visible: !setup.hasPin; readOnly: setup.busy; placeholderText: "The same PIN again"; onAccepted: setup.savePin() }
                Todo { visible: !setup.hasPin; number: 3; words: "Press Set PIN and type your account password in the window that opens. It shows that it is you." }
                Push {
                    objectName: "set-pin"; text: "Set PIN"; main: true; visible: !setup.hasPin
                    enabled: !setup.busy && newPin.text !== "" && again.text !== "" && setup.pinProblem === ""
                    onClicked: setup.savePin()
                }
                Words {
                    objectName: "pin-said"
                    font.bold: true
                    color: setup.pinProblem === "" && Pin.waiting(setup.settings.pinResult) ? setup.colours.wait : setup.colours.text
                    text: setup.pinProblem !== "" ? setup.pinProblem : setup.hasPin === true && setup.settings.pinResult === "success" ? "" : Pin.resultText(setup.settings.pinResult, setup.hasPin !== true)
                }
            }

            Column { // finger
                width: parent.width; spacing: 12; visible: setup.step === "finger"
                Words { text: setup.fingers !== null && setup.fingers.length > 0 ? "Recorded: " + setup.fingers.map(Fingers.fingerWords).join(", ") + ". You can record another." : "Then a touch of the sensor does what your PIN does." }
                Column { // choosing the finger
                    id: fingerForm
                    objectName: "finger-form"
                    width: parent.width; spacing: 12; visible: !setup.showsPrint
                    Todo { number: 1; words: "Click the finger you want to use." }
                    Hands {
                        id: hands
                        objectName: "hands"
                        enabled: !setup.busy
                        recorded: setup.fingers || []
                        addable: Fingers.addable(setup.settings.fingersJson)
                        // The right index finger, which most people use, or else the first that is left.
                        onAddableChanged: if (addable.indexOf(chosen) < 0) chosen = addable.indexOf("right-index-finger") >= 0 ? "right-index-finger" : (addable[0] || "")
                    }
                    Words { objectName: "finger-name"; text: Fingers.fingerWords(hands.chosen); font.bold: true; width: hands.width; horizontalAlignment: Text.AlignHCenter }
                    Todo { visible: !setup.settings.roundOpen; number: 2; words: "Press Record and type your PIN in the window that opens. It keeps others from adding their finger." }
                    Todo { number: setup.settings.roundOpen ? 2 : 3; words: setup.settings.roundOpen ? "Press Record, then touch the sensor again and again, until it says that it is done." : "Touch the sensor again and again, until it says that it is done." }
                    Push { id: fingerButton; objectName: "record-finger"; text: "Record"; main: true; enabled: !setup.busy && hands.chosen !== ""; onClicked: setup.recordFinger() }
                }
                FingerPrint {
                    objectName: "print"
                    anchors.horizontalCenter: parent.horizontalCenter
                    width: 180; height: 204
                    visible: setup.showsPrint
                    faint: setup.colours.line
                    bright: setup.colours.accent
                    share: Fingers.share(setup.settings.fingerProgress)
                    missed: setup.testing ? setup.fingerResult === "failure: not-recognised" : setup.fingerResult === "recording" && Fingers.missed(setup.settings.fingerProgress)
                    tested: setup.testing
                    complete: setup.testing ? setup.fingerResult === "recognised" : setup.fingerResult !== "recording"
                }
                Words {
                    objectName: "finger-said"
                    font { bold: true; pixelSize: setup.showsPrint ? 18 : 15 }
                    horizontalAlignment: setup.showsPrint ? Text.AlignHCenter : Text.AlignLeft
                    text: setup.pinSaid || setup.fingerResult === "round-closed" ? setup.pinSaid : setup.testing ? (setup.anotherFinger ? "" : Fingers.testText(setup.fingerResult, true)) : (setup.settings.fingerResult === "recording" && Fingers.stepText(setup.settings.fingerProgress)) || (setup.fingerResult === "recorded" && !setup.showsPrint ? "" : Fingers.resultText(setup.settings.fingerResult))
                }
                Push { objectName: "another-finger"; text: "Add another finger"; width: 190; anchors.horizontalCenter: parent.horizontalCenter; visible: setup.showsPrint && !setup.busy; onClicked: { setup.anotherFinger = true; hands.forceActiveFocus(); } }
                Row {
                    anchors.horizontalCenter: parent.horizontalCenter; spacing: 8
                    Push { objectName: "skip-test"; text: "Skip the test"; visible: setup.fingerResult === "testing"; onClicked: setup.settings.cancel() }
                    Push { objectName: "test-again"; text: "Test again"; visible: setup.testing && setup.showsPrint && !setup.busy && setup.fingerResult !== "recognised"; onClicked: setup.testFinger() }
                }
            }

            Column { // face
                width: parent.width; spacing: 12; visible: setup.step === "face"
                Words { text: setup.face ? "Your face is set up. You can test it, or add another picture so that it recognises you better: with glasses, or from a slightly different angle." : "Then you can sign in by looking at the camera. Websites always ask for your PIN or a finger as well." }
                Todo { visible: !setup.settings.roundOpen; number: 1; words: "Press " + faceButton.text + " and type your PIN in the window that opens. It keeps others from adding their face." }
                Todo { number: setup.settings.roundOpen ? 1 : 2; words: setup.settings.roundOpen ? "Press " + faceButton.text + " and look at the camera." : "Look at the camera." }
                Row {
                    spacing: 8
                    Push { id: faceButton; objectName: "record-face"; text: setup.face ? "Add a picture" : "Record"; main: true; enabled: !setup.busy; onClicked: setup.recordFace() }
                    Push { objectName: "test-face"; text: "Test"; visible: setup.face === true; enabled: !setup.busy; onClicked: { pinFirst.said = ""; setup.faceTested = true; setup.settings.testFace(); } }
                }
                Words { visible: !countdown.counting; text: setup.busy ? "" : Face.pictureHint(setup.face === true) }
                Row {
                    spacing: 20; visible: countdown.counting
                    Countdown { id: countdown; objectName: "countdown"; color: setup.colours.text; onReady: setup.settings.enrolFace() }
                    Words { width: 300; anchors.verticalCenter: parent.verticalCenter; font.bold: true; text: "Get ready and look at the camera." }
                }
                Words { objectName: "face-said"; font.bold: true; text: countdown.counting ? "" : setup.pinSaid || (setup.faceResult === "round-closed" ? "" : Face.resultText(setup.settings.faceResult)) }
            }

            Column { // done
                width: parent.width; spacing: 12; visible: setup.step === "done"
                Rectangle {
                    objectName: "summary"
                    width: parent.width
                    height: rows.implicitHeight + 2
                    radius: 10
                    color: setup.colours.raised
                    border { width: 1; color: setup.colours.line }
                    Column {
                        id: rows
                        y: 1; width: parent.width
                        Repeater {
                            model: Steps.summary(setup.list, setup.fingers, setup.face)
                            Item {
                                id: line
                                required property var modelData
                                required property int index
                                width: rows.width; height: 46
                                Rectangle { visible: line.index > 0; width: parent.width; height: 1; color: setup.colours.line }
                                Rectangle {
                                    x: 14; anchors.verticalCenter: parent.verticalCenter
                                    width: 28; height: 28; radius: 14
                                    color: line.modelData.done ? setup.colours.good : "transparent"
                                    border { width: line.modelData.done ? 0 : 1; color: setup.colours.line }
                                    Text { anchors.centerIn: parent; text: line.modelData.done ? "✓" : "–"; color: line.modelData.done ? setup.colours.goodText : setup.colours.text; font { pixelSize: 16; bold: true } }
                                }
                                Words { x: 56; width: 130; anchors.verticalCenter: parent.verticalCenter; lineHeight: 1; font.bold: true; text: line.modelData.name }
                                Words { objectName: "summary-" + line.modelData.step; x: 190; width: parent.width - 310; anchors.verticalCenter: parent.verticalCenter; lineHeight: 1; text: line.modelData.words }
                                Push { objectName: "add-" + line.modelData.step; anchors { right: parent.right; rightMargin: 14; verticalCenter: parent.verticalCenter } visible: !line.modelData.done; text: "Add"; Accessible.name: "Add: " + line.modelData.name; onClicked: setup.goTo(line.modelData.step) }
                            }
                        }
                    }
                }
                Note {
                    objectName: "pin-not-password"
                    head: "From now on: your PIN, not your password"
                    words: "The lock screen and sudo now want your PIN or your finger. For your password, type the word \"password\" first."
                }
                Note {
                    objectName: "login-order"
                    visible: (setup.fingers !== null && setup.fingers.length > 0) || setup.face === true
                    head: "After each start of the computer: your PIN first"
                    words: "Type your PIN once. After that, until the next start, " + (setup.fingers !== null && setup.fingers.length > 0 ? (setup.face === true ? "your finger and your face are" : "your finger is") : "your face is") + " enough. If the login screen comes back before that, press Enter in the empty field first, then " + (setup.fingers !== null && setup.fingers.length > 0 ? (setup.face === true ? "touch the sensor or look at the camera." : "touch the sensor.") : "look at the camera.")
                }
                Words { text: "Websites: when one offers you a passkey, choose \"security key\". Keep a second way to sign in there." }
                Words { objectName: "last-words"; text: "Change something later: System Settings, Linux Hello." }
            }
        }
    }

    Push {
        objectName: "back"
        anchors { left: side.right; bottom: parent.bottom; margins: 28 }
        text: "Back"
        visible: setup.step !== "welcome"
        enabled: !setup.busy
        onClicked: setup.goBack()
    }
    Row {
        id: buttons
        anchors { right: parent.right; bottom: parent.bottom; margins: 28 }
        spacing: 8
        Push { objectName: "later"; text: "Not now"; visible: setup.step !== "done" && setup.hasPin !== true; enabled: !setup.busy; onClicked: setup.finished() }
        Push {
            id: next
            objectName: "next"
            text: Steps.onward(setup.step, setup.fingers, setup.face)
            // The PIN step has its own main button until there is a PIN.
            main: setup.step === "welcome" || setup.step === "done" || (setup.step === "pin" && setup.pinWorks) || (setup.step === "finger" && setup.showsPrint)
            enabled: setup.mayGoOn && (setup.reachable || setup.step === "done")
            onClicked: setup.goOn()
        }
    }
}
