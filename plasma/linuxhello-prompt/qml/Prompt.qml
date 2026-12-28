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
import QtQuick
import QtQuick.Controls.Basic

Rectangle {
    id: prompt
    objectName: "prompt"

    // website, phase, fingerprint, fingerprintStarting, pin, accountsJson, chosen, newPasskey, secondPasskey; load(), choose(number),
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

    color: "#1f2e45"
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

    // What the person can do now, in one sentence.
    readonly property string hint: request.phase === "" ? "Asking Linux Hello…"
        : request.phase === "sending" || request.phase === "sent" ? "Checking…"
        : !waiting ? ""
        : choosing ? "Choose the account to sign in with."
        : request.fingerprint && request.pin ? "Touch the fingerprint sensor, or type your PIN."
        : request.fingerprint ? "Touch the fingerprint sensor."
        : request.pin ? "Type your Linux Hello PIN."
        : "Waiting for Linux Hello…"

    // Asks at once when the request is there, and then again and again: the reader starts, waits and stops.
    Timer {
        interval: 250
        // Nothing can answer before the account is picked.
        running: prompt.waiting && !prompt.choosing
        repeat: true
        triggeredOnStart: true
        onTriggered: prompt.request.askMethods()
    }

    Connections {
        target: prompt.request
        function onPhaseChanged() {
            var phase = prompt.request.phase;
            if (phase === "failed" || phase === "refused") prompt.finished();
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
            color: "#263a53"
            Column {
                id: who
                anchors { left: parent.left; right: parent.right; margins: 14; verticalCenter: parent.verticalCenter }
                spacing: 4
                Text {
                    objectName: "what"
                    text: prompt.request.newPasskey ? "A website wants to make a new passkey for you" : "A website asks for your passkey"
                    color: "#e5e9ed"
                    font.pixelSize: 13
                }
                Text {
                    objectName: "website"
                    text: prompt.request.website
                    // Never read as markup, and never shortened: the end of the name says whose site it is.
                    textFormat: Text.PlainText
                    elide: Text.ElideNone
                    wrapMode: Text.WrapAnywhere
                    width: parent.width
                    color: "#ffffff"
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
                    color: "#ffffff"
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
            border.color: "#85c0ee"
            radius: 8
            Text {
                id: reminder
                objectName: "reminderText"
                anchors { left: parent.left; right: parent.right; margins: 10; verticalCenter: parent.verticalCenter }
                text: "Make a second passkey for this website on another device too, such as your phone. If this computer is lost or reset, you can then still sign in."
                textFormat: Text.PlainText
                wrapMode: Text.WordWrap
                color: "#ffffff"
                font.pixelSize: 13
            }
        }
        Text {
            objectName: "hint"
            text: prompt.hint
            width: parent.width
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.WordWrap
            color: "#ffffff"
            font.pixelSize: 17
            font.bold: true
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
                        color: row.hovered || row.ListView.isCurrentItem ? "#34506f" : "#263a53"
                        border.width: row.ListView.isCurrentItem ? 2 : 1
                        border.color: row.ListView.isCurrentItem ? "#f8982a" : "#5c6f89"
                        radius: 8
                    }
                    contentItem: Item {
                        // The first letter in a circle, as address books show a person.
                        Rectangle {
                            id: letter
                            x: 6
                            anchors.verticalCenter: parent.verticalCenter
                            width: 36; height: 36; radius: 18
                            color: "#85c0ee"
                            Text {
                                anchors.centerIn: parent
                                text: (row.modelData.name || row.modelData.displayName || "?").charAt(0).toUpperCase()
                                textFormat: Text.PlainText
                                color: "#1f2e45"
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
                                color: "#ffffff"
                                font { pixelSize: 15; bold: true }
                            }
                            Text {
                                objectName: "detail"
                                text: prompt.detail(row.modelData)
                                textFormat: Text.PlainText
                                elide: Text.ElideMiddle
                                width: parent.width
                                color: "#e5e9ed"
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
                    color: "#263a53"
                    border { width: prompt.request.fingerprint ? 2 : 1; color: prompt.request.fingerprint ? "#f8982a" : "#5c6f89" }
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
                            ink: prompt.request.fingerprint ? "#f8982a" : "#5c6f89"
                            BusyIndicator {
                                objectName: "readerStarts"
                                anchors.centerIn: parent
                                width: 84; height: 84
                                palette.dark: "#ffffff"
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
                        Text { anchors.horizontalCenter: parent.horizontalCenter; text: "Fingerprint"; color: "#ffffff"; font { pixelSize: 15; bold: true } }
                    }
                }
                Text {
                    visible: ways.both
                    anchors.verticalCenter: parent.verticalCenter
                    text: "or"
                    color: "#e5e9ed"
                    font.pixelSize: 15
                }
                Rectangle {
                    id: pinCard
                    objectName: "pinCard"
                    visible: prompt.request.pin
                    width: 194; height: prompt.waysRoom
                    radius: 10
                    color: "#263a53"
                    border { width: field.activeFocus ? 2 : 1; color: field.activeFocus ? "#f8982a" : "#5c6f89" }
                    Column {
                        anchors { left: parent.left; right: parent.right; margins: 14; verticalCenter: parent.verticalCenter }
                        spacing: 10
                        MethodPicture {
                            objectName: "pinPicture"
                            anchors.horizontalCenter: parent.horizontalCenter
                            kind: "pin"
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
                            placeholderTextColor: "#5c6f89"
                            color: "#1f2e45"
                            font.pixelSize: 16
                            background: Rectangle { color: "#ffffff"; radius: 6 }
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
                            background: Rectangle { color: send.down ? "#155c95" : "#1c7ac5"; radius: 6 }
                            contentItem: Text { text: send.text; color: "#ffffff"; font { pixelSize: 15; bold: true } horizontalAlignment: Text.AlignHCenter; verticalAlignment: Text.AlignVCenter }
                        }
                    }
                }
            }

            BusyIndicator {
                objectName: "busy"
                anchors.centerIn: parent
                width: 72; height: 72
                palette.dark: "#f8982a"
                running: visible
                visible: prompt.request.phase === "sending" || prompt.request.phase === "sent"
                         || (ways.visible && !fingerCard.visible && !prompt.request.pin)
            }
        }
        Button {
            id: refusal
            objectName: "refuse"
            anchors.horizontalCenter: parent.horizontalCenter
            text: "Refuse"
            enabled: prompt.refusable
            opacity: enabled ? 1 : 0.45
            width: 130
            height: 34
            onClicked: prompt.refuse()
            background: Rectangle { color: refusal.hovered ? "#263a53" : "transparent"; border.color: "#5c6f89"; radius: 6 }
            contentItem: Text { text: refusal.text; color: "#e5e9ed"; font.pixelSize: 14; horizontalAlignment: Text.AlignHCenter; verticalAlignment: Text.AlignVCenter }
        }
    }
}
