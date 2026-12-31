// The Eggkeep Greeter's screen: the person's picture and name, PAM's question above the field,
// pictures of the ways to sign in, PAM's info and error lines as coloured cards, the button for the account
// password, the desktop menu and the clock (login board D of
// the UI proposals; ADR-0028, amendment of 2026-11-22). Part of the greeter (C4 component greeter).
//
// `greetd` is the Greetd object of the Agent Link plugin, or any object with the same properties
// and calls (the demo and the tests use a plain QtObject). The screen starts no program: greetd
// starts the desktop after the window closes (ADR-0026).
import QtQuick
import QtQuick.Controls.Basic
import io.github.Eggkeep.AuthPrompt
import "greeter.js" as G

Rectangle {
    id: screen
    objectName: "greeter"

    // The link to greetd: phase, question, secret, linesJson, desktopsJson, peopleJson; load(),
    // begin(account), answer(text), start(index), cancel().
    required property var greetd
    // Whether the Eggkeep Agent answered Ping.
    property bool reachable: true
    // What the Agent says about the sign-in that runs, as AgentLink's stateJson gives it; empty when it says nothing.
    property string attemptJson: ""
    // Where the pictures that people chose for themselves are: Ubuntu's service for accounts keeps them there, one file
    // per account, readable by everybody. KDE's page Users sets them.
    property string pictureFolder: "file:///var/lib/AccountsService/icons/"
    // The wallpaper that an administrator chose on the page "Login page" (ADR-0039); without one the plain colour stays.
    property url wallpaper: "file:///var/lib/eggkeep-login-screen/wallpaper"
    // The time shown at the top right; the demo fixes it.
    property string clock: Qt.formatTime(new Date(), "hh:mm")
    // Whether the window may close itself once greetd agreed to start the desktop.
    property bool quitWhenStarted: true

    // Which person and desktop are chosen, and whether the person answered in this attempt.
    property int person: 0
    property int desktop: 0
    property bool answered: false
    // Whether a new attempt was started because Eggkeep was not there (G.retry); cleared once
    // Eggkeep asks for a PIN again.
    property bool retried: false
    // Whether the face check of the running attempt is over (G.offerLookAgain), and after how many
    // milliseconds it is; the tests shorten it.
    property bool faceOver: false
    // Whether the person chose the account password (the button at the bottom left).
    property bool password: false
    // Whether the word for it was sent in this attempt, so that it is sent once only.
    property bool passwordSaid: false
    // Whether the empty answer was sent for a finger or a face in this attempt, so that it is sent once only.
    property bool entered: false
    // Whether somebody touched the computer since the login screen opened (G.enterByItself), and for how many
    // milliseconds a movement of the mouse does not count; the tests shorten it.
    property bool present: false
    property int stillMoving: G.STILL_MOVING_MS
    property bool movementCounts: false
    property int faceWindow: G.FACE_WINDOW_MS

    readonly property var people: JSON.parse(greetd.peopleJson || "[]")
    readonly property var desktops: JSON.parse(greetd.desktopsJson || "[]")
    readonly property var view: ({
        phase: greetd.phase,
        question: greetd.question,
        secret: greetd.secret,
        lines: JSON.parse(greetd.linesJson || "[]"),
        reachable: reachable,
        desktop: desktops[desktop] || "",
        attempt: JSON.parse(attemptJson || "{}"),
        password: password,
        present: present
    })

    color: "#1d2433"
    width: 1024
    height: 640

    Image {
        id: back
        objectName: "wallpaper"
        anchors.fill: parent
        source: screen.wallpaper
        // Not larger than the screen, however large the picture is.
        sourceSize.width: screen.width
        sourceSize.height: screen.height
        fillMode: Image.PreserveAspectCrop
        asynchronous: true
        visible: status === Image.Ready
        // Darker, so that white text can be read on any picture.
        Rectangle { anchors.fill: parent; color: "#1d2433"; opacity: 0.55 }
    }

    // Starts a sign-in for the chosen person.
    function begin() {
        answered = false;
        entered = false;
        passwordSaid = false;
        faceOver = false;
        faceTimer.restart();
        if (people.length > 0) greetd.begin(people[person].account);
    }

    // Chooses another person: the running sign-in ends and the new one starts.
    function choose(index) {
        if (index === person) return;
        person = index;
        password = false;
        field.text = "";
        greetd.cancel();
        begin();
    }

    function submit() {
        if (greetd.phase === "asking") {
            // The word can still be typed; then the screen shows the same as after the button.
            if (G.eggkeepAsks(view) && G.isPasswordWord(field.text)) { usePassword(); return; }
            answered = true;
            greetd.answer(field.text);
            field.text = "";
        } else if (greetd.phase === "refused" || greetd.phase === "idle") {
            begin();
        }
    }

    // Signs in with the account password: Eggkeep's question gets the word that asks for it.
    function usePassword() {
        field.text = "";
        password = true; // onViewChanged then sends the word
    }
    function sayPassword() {
        if (password && !passwordSaid && G.eggkeepAsks(view)) {
            passwordSaid = true;
            answered = true;
            greetd.answer(G.PASSWORD_WORD);
        }
    }
    // And back: a new attempt, in which every method runs again.
    function useEggkeep() {
        password = false;
        field.text = "";
        greetd.cancel();
        begin();
    }

    // Presses Enter for the person when a finger or a face was recognised (G.enterByItself).
    function enterIfRecognised() {
        if (entered || !G.enterByItself(view, present)) return;
        entered = true;
        answered = true;
        field.text = "";
        greetd.answer("");
    }
    onViewChanged: { sayPassword(); enterIfRecognised(); }

    Timer {
        interval: screen.stillMoving
        running: true
        onTriggered: screen.movementCounts = true
    }
    // Below everything else, so the buttons keep their clicks. A click on them counts through what they do.
    MouseArea {
        anchors.fill: parent
        hoverEnabled: true
        onPositionChanged: if (screen.movementCounts) screen.present = true
        onPressed: { screen.present = true; field.forceActiveFocus(); }
    }

    // Starts a new attempt, so that the camera looks again.
    function lookAgain() {
        present = true;
        greetd.cancel();
        begin();
    }

    Timer {
        id: faceTimer
        interval: screen.faceWindow
        onTriggered: screen.faceOver = true
    }

    // Starts one new attempt when Eggkeep was not there for this one (G.retry).
    function retryIfEggkeepLeft() {
        if (G.eggkeepAsks(view)) retried = false;
        if (G.retry(view, answered, field.text !== "", retried)) {
            retried = true;
            retrySoon.restart();
        }
    }

    // A short wait, so that an Agent that is restarting has taken its bus name again.
    Timer {
        id: retrySoon
        interval: 2000
        onTriggered: {
            if (screen.answered || field.text !== "") return;
            screen.greetd.cancel();
            screen.begin();
        }
    }

    Connections {
        target: screen.greetd
        function onLinesJsonChanged() { screen.retryIfEggkeepLeft(); }
        function onPhaseChanged() {
            screen.retryIfEggkeepLeft();
            var step = G.next(screen.greetd.phase, screen.answered);
            if (step === "again") screen.begin();
            else if (step === "start") startSoon.restart();
            else if (step === "quit" && screen.quitWhenStarted) Qt.quit();
            if (screen.greetd.phase === "asking") field.forceActiveFocus();
        }
    }

    // A moment to read "Starting …" and a line PAM sent after the sign-in, then greetd starts the
    // desktop.
    Timer {
        id: startSoon
        interval: 1200
        onTriggered: screen.greetd.start(screen.desktop)
    }

    Text {
        objectName: "clock"
        text: screen.clock
        color: "#fcfcfc"
        font.pixelSize: 14
        anchors.top: parent.top
        anchors.right: parent.right
        anchors.margins: 18
    }
    Timer {
        interval: 10000
        running: true
        repeat: true
        onTriggered: screen.clock = Qt.formatTime(new Date(), "hh:mm")
    }

    Column {
        id: middle
        width: Math.min(parent.width - 40, 560)
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.verticalCenter: parent.verticalCenter
        anchors.verticalCenterOffset: -20
        spacing: 14

        // The other people, small, when there is more than one.
        Row {
            visible: screen.people.length > 1
            spacing: 10
            anchors.horizontalCenter: parent.horizontalCenter
            Repeater {
                model: screen.people
                delegate: Rectangle {
                    required property var modelData
                    required property int index
                    width: 30; height: 30; radius: 15
                    color: index === screen.person ? "#3daee9" : "#4d5459"
                    Text { anchors.centerIn: parent; text: G.initial(modelData.name); color: "#fcfcfc"; font.bold: true }
                    MouseArea { anchors.fill: parent; onClicked: screen.choose(index) }
                }
            }
        }

        // The picture with the ring.
        Item {
            width: 92; height: 92
            anchors.horizontalCenter: parent.horizontalCenter
            Canvas {
                id: ring
                objectName: "ring"
                property string tone: G.ring(screen.view)
                anchors.fill: parent
                onToneChanged: requestPaint()
                onPaint: {
                    var c = getContext("2d");
                    c.reset();
                    c.lineWidth = 3;
                    c.strokeStyle = tone === "success" ? "#27ae60" : tone === "error" ? "#ed1515"
                        : tone === "off" ? "#6e7680" : "#3daee9";
                    c.setLineDash(tone === "busy" ? [4, 4] : []);
                    c.beginPath();
                    c.arc(width / 2, height / 2, width / 2 - 3, 0, 2 * Math.PI);
                    c.stroke();
                }
            }
            Rectangle {
                width: 72; height: 72; radius: 36
                anchors.centerIn: parent
                color: "#3daee9"
                Text {
                    anchors.centerIn: parent
                    text: G.initial(screen.people.length ? screen.people[screen.person].name : "")
                    color: "#fcfcfc"; font.pixelSize: 30; font.bold: true
                    visible: !photo.there
                }
            }
            // The person's own picture, cut to a circle. Without one the first letter stays.
            Image {
                id: file
                objectName: "picture"
                visible: false
                source: screen.people.length && screen.pictureFolder ? screen.pictureFolder + screen.people[screen.person].account : ""
                sourceSize.width: 144
                sourceSize.height: 144
                fillMode: Image.PreserveAspectCrop
                onStatusChanged: photo.load()
            }
            // Always visible, and empty without a picture: a canvas that is not shown neither loads nor paints. It loads
            // the picture itself, and not while it paints, because then it never hears that it was loaded.
            Canvas {
                id: photo
                objectName: "photo"
                property bool there: false
                width: 72; height: 72
                anchors.centerIn: parent
                function load() {
                    if (file.status === Image.Ready && available) loadImage(file.source);
                    there = file.status === Image.Ready && isImageLoaded(file.source);
                    requestPaint();
                }
                onAvailableChanged: load()
                onImageLoaded: load()
                onPaint: {
                    var c = getContext("2d");
                    c.reset();
                    if (!there) return;
                    c.beginPath(); c.arc(36, 36, 36, 0, 2 * Math.PI); c.clip();
                    var scale = 72 / Math.min(file.implicitWidth, file.implicitHeight);
                    var w = file.implicitWidth * scale, h = file.implicitHeight * scale;
                    c.drawImage(file.source, (72 - w) / 2, (72 - h) / 2, w, h);
                }
            }
        }
        Text {
            objectName: "name"
            text: screen.people.length ? screen.people[screen.person].name : "No account to sign in to"
            color: "#fcfcfc"; font.pixelSize: 17; font.bold: true
            anchors.horizontalCenter: parent.horizontalCenter
        }

        // The three ways to sign in, grey where one cannot be used now.
        Row {
            objectName: "methods"
            visible: screen.reachable && !G.signedIn(screen.view)
            spacing: 26
            anchors.horizontalCenter: parent.horizontalCenter
            Repeater {
                model: G.pictures(screen.view)
                delegate: Column {
                    id: way
                    required property var modelData
                    objectName: "method-" + modelData.method
                    width: 104
                    spacing: 5
                    opacity: modelData.tone === "off" ? 0.4 : 1
                    Accessible.role: Accessible.StaticText
                    Accessible.name: modelData.title + ": " + modelData.detail
                    MethodPicture {
                        objectName: "picture-" + way.modelData.method
                        kind: way.modelData.method
                        ink: way.modelData.tone === "done" ? "#27ae60" : way.modelData.tone === "failed" ? "#ed1515"
                            : way.modelData.tone === "off" ? "#a1a9b1" : "#f8982a"
                        width: 52; height: 52
                        anchors.horizontalCenter: parent.horizontalCenter
                    }
                    Text {
                        text: way.modelData.title
                        color: "#fcfcfc"; font.pixelSize: 13; font.bold: true
                        anchors.horizontalCenter: parent.horizontalCenter
                    }
                    Text {
                        text: way.modelData.detail
                        color: way.modelData.tone === "failed" ? "#ff8a80" : "#c8cdd2"
                        font.pixelSize: 12
                        width: parent.width
                        horizontalAlignment: Text.AlignHCenter
                        wrapMode: Text.WordWrap
                    }
                }
            }
        }

        Repeater {
            objectName: "cards"
            model: G.cards(screen.view)
            delegate: ConditionCard {
                required property var modelData
                severity: modelData.severity
                text: modelData.text
                // As wide as its text, up to the column's width.
                width: Math.min(measure.advanceWidth + 44, middle.width)
                anchors.horizontalCenter: parent.horizontalCenter
                TextMetrics { id: measure; font.pixelSize: 13; text: modelData.text }
            }
        }

        Text {
            objectName: "question"
            visible: G.asking(screen.view)
            text: G.prompt(screen.view)
            color: "#fcfcfc"; font.pixelSize: 14
            width: parent.width
            wrapMode: Text.WordWrap
            horizontalAlignment: Text.AlignHCenter
        }
        Row {
            spacing: 6
            visible: G.asking(screen.view) || screen.greetd.phase === "refused"
            anchors.horizontalCenter: parent.horizontalCenter
            TextField {
                id: field
                objectName: "field"
                visible: G.asking(screen.view)
                width: 260
                echoMode: screen.greetd.secret ? TextInput.Password : TextInput.Normal
                placeholderText: G.placeholder(screen.view)
                placeholderTextColor: "#a1a9b1"
                color: "#fcfcfc"
                background: Rectangle { color: "#31363b"; border.color: "#4d5459"; radius: 3 }
                onAccepted: screen.submit()
                Keys.priority: Keys.BeforeItem
                Keys.onPressed: function (event) { screen.present = true; event.accepted = false; }
            }
            Button {
                objectName: "go"
                text: screen.greetd.phase === "refused" ? "Try again" : "→"
                onClicked: screen.submit()
                height: field.implicitHeight
                width: screen.greetd.phase === "refused" ? implicitWidth : height
                palette.button: "#3daee9"
                palette.buttonText: "#fcfcfc"
            }
        }
        Button {
            objectName: "lookAgain"
            text: "Look at the camera again"
            visible: G.offerLookAgain(screen.view, screen.faceOver, field.text !== "")
            anchors.horizontalCenter: parent.horizontalCenter
            onClicked: screen.lookAgain()
            palette.button: "#31363b"
            palette.buttonText: "#fcfcfc"
        }
    }

    Button {
        objectName: "password"
        text: screen.password ? "Sign in with Eggkeep instead" : "Sign in with password"
        visible: (screen.password && screen.reachable && !G.signedIn(screen.view)) || G.offerPassword(screen.view)
        anchors.left: parent.left
        anchors.bottom: parent.bottom
        anchors.margins: 14
        height: desktopMenu.height
        onClicked: screen.password ? screen.useEggkeep() : screen.usePassword()
        palette.button: "#31363b"
        palette.buttonText: "#fcfcfc"
    }

    ComboBox {
        id: desktopMenu
        objectName: "desktops"
        model: screen.desktops
        currentIndex: screen.desktop
        onActivated: function (index) { screen.desktop = index; }
        displayText: "Desktop: " + currentText
        width: 260
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        anchors.margins: 14
        palette.button: "#31363b"
        palette.buttonText: "#fcfcfc"
        palette.window: "#31363b"
        palette.text: "#fcfcfc"
        palette.base: "#31363b"
        palette.highlight: "#3daee9"
    }
}
