// What the passkey prompt shows: which website asks, which of several accounts to use, what the
// person can do now, a field for the PIN and a way to refuse (ADR-0020; ADR-0034). Part of the Prompt UI (C4 component promptUi).
//
// `request` is the PasskeyRequest object of the Agent Link plugin, or any object with the same
// properties and calls (the tests use a plain QtObject). The prompt decides nothing: a touch goes
// from the reader to the Agent, and the Agent has the TPM check the PIN. So there is no button that
// confirms. The only text from outside is the website's name and the account names, shown as plain
// text. The picked account stays on screen, so that the person sees a choice they did not make.
//
// Each way to answer is a card with a large picture, a fingerprint or the number keys, so that the
// person knows what to do before they read (#774). What belongs to the PIN is inside its card, and
// refusing is apart from it. A face is not among them: it never counts for a passkey (ADR-0020).
//
// The same window asks for the PIN when a settings page needs it (ADR-0034, amendment of 2026-12-29). The Agent
// names what the PIN is for by a code, and the sentence for it is here, so no program can put its own words in.
import QtQuick
import QtQuick.Controls.Basic

Rectangle {
    id: prompt
    objectName: "prompt"

    // website, phase, fingerprint, fingerprintStarting, pin, accountsJson, chosen, newPasskey, secondPasskey, pinPaused, pinReason, pinWrong, coloursJson; load(), choose(number),
    // askMethods(), refuse(), sendPin(pin).
    required property var request

    // The window must close: nothing waits any more, or the person refused.
    signal finished()

    readonly property bool waiting: request.phase === "waiting"
    // Whether the request is shown and has not ended, as far as the window knows.
    readonly property bool open: waiting || request.phase === "sending" || request.phase === "sent"
    // Also while the PIN is checked: the Agent lets a refusal win over it. Not while an answer is on
    // its way.
    readonly property bool refusable: waiting || request.phase === "sent"

    // Whether a settings page asks, and no website.
    readonly property bool forPage: request.pinReason !== ""
    readonly property string purpose: {
        switch (request.pinReason) {
        case "finger-add": return "Add a finger";
        case "finger-delete": return "Delete a finger";
        case "face-add": return "Add your face";
        case "face-delete": return "Delete your face";
        case "fingers-and-face": return "Change your fingers and your face";
        case "passkey-list": return "Show your passkeys";
        case "policy-change": return "Change a rule of Linux Hello";
        }
        // A newer Agent may have a reason this window does not know.
        return "Change something in Linux Hello";
    }

    // The accounts to pick from; empty when there is nothing to pick.
    readonly property var accounts: request.accountsJson ? JSON.parse(request.accountsJson) : []
    readonly property bool choosing: waiting && accounts.length > 0 && request.chosen < 0
    readonly property var picked: accounts[request.chosen]

    // How an account is called on its button and after the choice.
    function title(account) {
        return account.name || account.displayName || "Account without a name";
    }
    // What tells two accounts with the same name apart.
    function detail(account) {
        var made = "Passkey made on " + Qt.formatDate(new Date(account.createdAt * 1000), Qt.ISODate);
        var other = account.name ? account.displayName : "";
        return other && other !== account.name ? other + " · " + made : made;
    }

    // The colours of the person's desktop, or Linux Hello's own when there are none to use (ADR-0034, amendment of
    // 2026-12-28). The Agent Link has checked them.
    property Colours colours: Colours { system: prompt.palettes(prompt.request.coloursJson) }
    function palettes(json) {
        var from = json ? JSON.parse(json) : {
            window: "#1f2e45", windowText: "#ffffff", base: "#ffffff", text: "#1f2e45", button: "#263a53", buttonText: "#ffffff",
            highlight: "#f8982a", highlightedText: "#1f2e45"
        };
        var made = {};
        for (var name in from) made[name] = Qt.color(from[name]);
        return made;
    }
    color: colours.window
    implicitWidth: 480
    // The height of the cards, and what the account's name may take of the list's room.
    readonly property int waysRoom: 206
    readonly property int accountRoom: 40
    implicitHeight: content.implicitHeight + 48

    function refuse() {
        if (refusable) request.refuse();
        else if (!open) finished();
    }

    // Sends the PIN once. An empty field is left alone: a request takes one PIN only.
    function submit() {
        if (!waiting || !request.pin || field.text === "") return;
        var typed = field.text;
        field.text = "";
        request.sendPin(typed);
    }

    // Reports the account once: the Agent takes one choice for a request.
    property bool reported: false
    function choose(number) {
        if (!choosing || reported) return;
        reported = true;
        request.choose(number);
    }

    // The PIN is paused, and no finger can answer either: nothing here is worth waiting for.
    readonly property bool pinOut: request.pinPaused && !request.pin && !request.fingerprint && !request.fingerprintStarting

    // What the person can do now, in one sentence.
    readonly property string hint: request.phase === "" ? "Asking Linux Hello…"
        : request.phase === "sending" || request.phase === "sent" ? "Checking…"
        : !waiting ? ""
        : choosing ? "Choose the account to sign in with."
        : request.fingerprint && request.pin ? "Touch the fingerprint sensor, or type your PIN."
        : request.fingerprint ? "Touch the fingerprint sensor."
        : forPage && request.pinWrong ? "Wrong PIN. Please try again."
        : request.pin ? "Type your Linux Hello PIN."
        : pinOut ? "Your PIN is locked for now."
        : "Waiting for Linux Hello…"

    // Asks at once when the request is there, and then again and again: the reader starts, waits and stops.
    Timer {
        interval: 250
        // Nothing can answer before the account is picked.
        // For a page it also tells whether the PIN that was sent was wrong.
        running: prompt.waiting && !prompt.choosing || prompt.forPage && prompt.request.phase === "sent"
        repeat: true
        triggeredOnStart: true
        onTriggered: prompt.request.askMethods()
    }

    Connections {
        target: prompt.request
        function onPhaseChanged() {
            var phase = prompt.request.phase;
            if (phase === "failed" || phase === "refused") prompt.finished();
            else if (phase === "waiting" && prompt.forPage) field.forceActiveFocus();
        }
        function onPinChanged() {
            if (prompt.request.pin) field.forceActiveFocus();
        }
    }

    Keys.onEscapePressed: refuse()

    Column {
        id: content
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.verticalCenter: parent.verticalCenter
        anchors.margins: 24
        spacing: 14

        // The website and the account belong together: the passkey is for this one website.
        Rectangle {
            width: parent.width
            height: who.implicitHeight + 24
            radius: 8
            color: prompt.colours.raised
            Column {
                id: who
                anchors { left: parent.left; right: parent.right; margins: 14; verticalCenter: parent.verticalCenter }
                spacing: 4
                Text {
                    objectName: "what"
                    text: prompt.forPage ? "Linux Hello asks for your PIN" : prompt.request.newPasskey ? "A website wants to make a new passkey for you" : "A website asks for your passkey"
                    color: prompt.colours.text
                    font.pixelSize: 13
                }
                Text {
                    objectName: "website"
                    text: prompt.forPage ? prompt.purpose : prompt.request.website
                    // Never read as markup, and never shortened: the end of the name says whose site it is.
                    textFormat: Text.PlainText
                    elide: Text.ElideNone
                    wrapMode: prompt.forPage ? Text.WordWrap : Text.WrapAnywhere
                    width: parent.width
                    color: prompt.colours.text
                    font.pixelSize: 22
                    font.bold: true
                }
                Text {
                    objectName: "account"
                    visible: !!prompt.picked
                    text: prompt.picked ? "Account: " + prompt.title(prompt.picked) : ""
                    textFormat: Text.PlainText
                    // No taller than the room the list leaves: the window keeps the size it opened with.
                    height: Math.min(implicitHeight, prompt.accountRoom)
                    wrapMode: Text.WrapAnywhere
                    maximumLineCount: 2
                    elide: Text.ElideRight
                    width: parent.width
                    color: prompt.colours.text
                    font.pixelSize: 15
                }
            }
        }
        // A reminder the policy asks for (ADR-0018). It asks for nothing here and stops nothing.
        Rectangle {
            objectName: "reminder"
            visible: prompt.request.secondPasskey
            width: parent.width
            height: reminder.implicitHeight + 16
            color: "transparent"
            border.color: prompt.colours.accent
            radius: 8
            Text {
                id: reminder
                objectName: "reminderText"
                anchors { left: parent.left; right: parent.right; margins: 10; verticalCenter: parent.verticalCenter }
                text: "Make a second passkey for this website on another device too, such as your phone. If this computer is lost or reset, you can then still sign in."
                textFormat: Text.PlainText
                wrapMode: Text.WordWrap
                color: prompt.colours.text
                font.pixelSize: 13
            }
        }
        // Why there is no field for the PIN (P-36). It names nobody: the security chip counts for the whole computer.
        Rectangle {
            objectName: "paused"
            visible: prompt.request.pinPaused
            width: parent.width
            height: paused.implicitHeight + 16
            color: "transparent"
            border.color: prompt.colours.warning
            radius: 8
            Text {
                id: paused
                objectName: "pausedText"
                anchors { left: parent.left; right: parent.right; margins: 10; verticalCenter: parent.verticalCenter }
                text: "Your PIN is locked for your protection, because too many wrong PINs were typed on this computer. System Settings says for how long, under Linux Hello, on the page PIN, and whether you can unlock it now."
                textFormat: Text.PlainText
                wrapMode: Text.WordWrap
                color: prompt.colours.text
                font.pixelSize: 13
            }
        }
        Text {
            objectName: "hint"
            text: prompt.hint
            width: parent.width
            // Always one line, in smaller letters where the font is wide, so that the window keeps its size
            // when the sentence changes.
            height: Math.ceil(hintLine.height)
            fontSizeMode: Text.HorizontalFit
            minimumPixelSize: 11
            horizontalAlignment: Text.AlignHCenter
            verticalAlignment: Text.AlignVCenter
            color: prompt.colours.text
            font { pixelSize: 17; bold: true }
            FontMetrics { id: hintLine; font { pixelSize: 17; bold: true } }
        }
        // The accounts, then the ways to answer, then the wait: one after the other in the same room, so that the
        // window does not grow once it is open.
        Item {
            width: parent.width
            height: prompt.waysRoom + (prompt.choosing ? prompt.accountRoom + who.spacing : 0)

            ListView {
                id: list
                objectName: "accounts"
                visible: prompt.choosing
                width: parent.width
                // Four accounts; more of them scroll.
                height: Math.min(contentHeight, 4 * 62 - 6)
                clip: true
                spacing: 6
                boundsBehavior: Flickable.StopAtBounds
                ScrollBar.vertical: ScrollBar { policy: ScrollBar.AsNeeded }
                focus: prompt.choosing
                keyNavigationEnabled: true
                model: prompt.accounts
                delegate: AbstractButton {
                    id: row
                    required property var modelData
                    required property int index
                    objectName: "account" + index
                    width: ListView.view.width
                    height: 56
                    Accessible.name: prompt.title(modelData) + ", " + prompt.detail(modelData)
                    onClicked: prompt.choose(index)
                    Keys.onReturnPressed: prompt.choose(index)
                    Keys.onEnterPressed: prompt.choose(index)
                    background: Rectangle {
                        color: row.hovered || row.ListView.isCurrentItem ? prompt.colours.hover : prompt.colours.raised
                        border.width: row.ListView.isCurrentItem ? 2 : 1
                        border.color: row.ListView.isCurrentItem ? prompt.colours.accent : prompt.colours.line
                        radius: 8
                    }
                    contentItem: Item {
                        // The first letter in a circle, as address books show a person.
                        Rectangle {
                            id: letter
                            x: 6
                            anchors.verticalCenter: parent.verticalCenter
                            width: 36; height: 36; radius: 18
                            color: prompt.colours.accent
                            Text {
                                anchors.centerIn: parent
                                text: (row.modelData.name || row.modelData.displayName || "?").charAt(0).toUpperCase()
                                textFormat: Text.PlainText
                                color: prompt.colours.accentText
                                font { pixelSize: 18; bold: true }
                            }
                        }
                        Column {
                            anchors { left: letter.right; right: parent.right; leftMargin: 12; rightMargin: 10; verticalCenter: parent.verticalCenter }
                            Text {
                                objectName: "title"
                                text: prompt.title(row.modelData)
                                textFormat: Text.PlainText
                                elide: Text.ElideMiddle
                                width: parent.width
                                color: prompt.colours.text
                                font { pixelSize: 15; bold: true }
                            }
                            Text {
                                objectName: "detail"
                                text: prompt.detail(row.modelData)
                                textFormat: Text.PlainText
                                elide: Text.ElideMiddle
                                width: parent.width
                                color: prompt.colours.text
                                font.pixelSize: 12
                            }
                        }
                    }
                }
            }

            Row {
                id: ways
                anchors.horizontalCenter: parent.horizontalCenter
                visible: prompt.waiting && !prompt.choosing
                spacing: 10
                readonly property bool both: fingerCard.visible && pinCard.visible

                Rectangle {
                    id: fingerCard
                    objectName: "fingerCard"
                    visible: prompt.request.fingerprint || prompt.request.fingerprintStarting
                    width: 194; height: prompt.waysRoom
                    radius: 10
                    color: prompt.colours.raised
                    border { width: prompt.request.fingerprint ? 2 : 1; color: prompt.request.fingerprint ? prompt.colours.accent : prompt.colours.line }
                    Column {
                        anchors.centerIn: parent
                        spacing: 14
                        MethodPicture {
                            objectName: "fingerPicture"
                            anchors.horizontalCenter: parent.horizontalCenter
                            kind: "fingerprint"
                            width: 130; height: 130
                            // Grey under a turning ring while the reader starts, when a touch is still lost. Then
                            // in colour, and breathing slowly: the reader waits.
                            ink: prompt.request.fingerprint ? prompt.colours.accent : prompt.colours.line
                            BusyIndicator {
                                objectName: "readerStarts"
                                anchors.centerIn: parent
                                width: 84; height: 84
                                palette.dark: prompt.colours.text
                                running: visible
                                visible: !prompt.request.fingerprint
                                Accessible.name: "The fingerprint sensor is starting"
                            }
                            SequentialAnimation on opacity {
                                running: prompt.request.fingerprint && prompt.waiting
                                alwaysRunToEnd: true
                                loops: Animation.Infinite
                                NumberAnimation { to: 0.5; duration: 900; easing.type: Easing.InOutSine }
                                NumberAnimation { to: 1; duration: 900; easing.type: Easing.InOutSine }
                            }
                        }
                        Text { anchors.horizontalCenter: parent.horizontalCenter; text: "Fingerprint"; color: prompt.colours.text; font { pixelSize: 15; bold: true } }
                    }
                }
                Text {
                    visible: ways.both
                    anchors.verticalCenter: parent.verticalCenter
                    text: "or"
                    color: prompt.colours.text
                    font.pixelSize: 15
                }
                Rectangle {
                    id: pinCard
                    objectName: "pinCard"
                    visible: prompt.request.pin
                    width: 194; height: prompt.waysRoom
                    radius: 10
                    color: prompt.colours.raised
                    border { width: field.activeFocus ? 2 : 1; color: field.activeFocus ? prompt.colours.accent : prompt.colours.line }
                    Column {
                        anchors { left: parent.left; right: parent.right; margins: 14; verticalCenter: parent.verticalCenter }
                        spacing: 10
                        MethodPicture {
                            objectName: "pinPicture"
                            anchors.horizontalCenter: parent.horizontalCenter
                            kind: "pin"
                            ink: prompt.colours.accent
                            width: 96; height: 96
                        }
                        TextField {
                            id: field
                            objectName: "field"
                            visible: prompt.waiting && !prompt.choosing && prompt.request.pin
                            width: parent.width
                            height: 36
                            horizontalAlignment: TextInput.AlignHCenter
                            echoMode: TextInput.Password
                            inputMethodHints: Qt.ImhSensitiveData | Qt.ImhNoPredictiveText
                            placeholderText: "Your PIN"
                            placeholderTextColor: prompt.colours.quiet
                            color: prompt.colours.fieldText
                            selectionColor: prompt.colours.accent
                            selectedTextColor: prompt.colours.accentText
                            font.pixelSize: 16
                            background: Rectangle { color: prompt.colours.field; border { width: 1; color: prompt.colours.line } radius: 6 }
                            onAccepted: prompt.submit()
                        }
                        Button {
                            id: send
                            objectName: "send"
                            text: "Continue"
                            visible: field.visible
                            enabled: field.text !== ""
                            opacity: enabled ? 1 : 0.45
                            width: parent.width
                            height: 36
                            onClicked: prompt.submit()
                            background: Rectangle { color: send.down ? prompt.colours.mix(prompt.colours.accent, prompt.colours.text, 0.2) : prompt.colours.accent; radius: 6 }
                            contentItem: Text { text: send.text; color: prompt.colours.accentText; font { pixelSize: 15; bold: true } horizontalAlignment: Text.AlignHCenter; verticalAlignment: Text.AlignVCenter }
                        }
                    }
                }
            }

            BusyIndicator {
                objectName: "busy"
                anchors.centerIn: parent
                width: 72; height: 72
                palette.dark: prompt.colours.accent
                running: visible
                visible: prompt.request.phase === "sending" || prompt.request.phase === "sent"
                         || (ways.visible && !fingerCard.visible && !prompt.request.pin && !prompt.pinOut)
            }
        }
        Button {
            id: refusal
            objectName: "refuse"
            anchors.horizontalCenter: parent.horizontalCenter
            text: prompt.forPage ? "Cancel" : "Refuse"
            enabled: prompt.refusable
            opacity: enabled ? 1 : 0.45
            width: 130
            height: 34
            onClicked: prompt.refuse()
            background: Rectangle { color: refusal.hovered ? prompt.colours.hover : "transparent"; border.color: prompt.colours.line; radius: 6 }
            contentItem: Text { text: refusal.text; color: prompt.colours.text; font.pixelSize: 14; horizontalAlignment: Text.AlignHCenter; verticalAlignment: Text.AlignVCenter }
        }
        // Where the questions people have about this window are answered (#833). Text and no link: the window may ask
        // nobody to open a page (P-82). Small and last, so that it does not pass for the website that asks.
        Text {
            objectName: "answers"
            text: "More information: linuxhello.github.io/questions.html" + (prompt.request.pinPaused ? "#pin-paused" : "")
            textFormat: Text.PlainText
            width: parent.width
            // One line, in smaller letters where the font is wide.
            height: Math.ceil(answersLine.height)
            fontSizeMode: Text.HorizontalFit
            minimumPixelSize: 9
            horizontalAlignment: Text.AlignHCenter
            verticalAlignment: Text.AlignVCenter
            color: prompt.colours.text
            font.pixelSize: 12
            FontMetrics { id: answersLine; font.pixelSize: 12 }
        }
    }
}
