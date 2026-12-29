// Does something once the PIN counts: at once in an open round of changes, and otherwise after the person has typed the PIN
// in Linux Hello's own window (ADR-0034, amendment of 2026-12-29; #879). The PIN never comes here. Nothing is done when
// the window is closed, and nothing twice. Shared by the settings page and the setup.
import QtQuick
import "pinwindow.js" as PinWindow

QtObject {
    id: first
    required property var settings
    property var then: null             // what waits for the PIN
    readonly property bool asking: then !== null
    property string said: ""            // why it was not done, or empty
    property bool late: false           // the PIN is asked for again, because the last change came too late

    function run(action, again) {
        said = "";
        late = again === true;
        if (settings.roundOpen) { action(); return; }
        then = action;
        settings.openRound();
    }

    // Nothing while the page goes away and takes `settings` with it.
    readonly property string result: settings && settings.roundResult ? settings.roundResult : ""
    onResultChanged: {
        if (then === null || result === "" || result === "asking") return;
        var action = then;
        then = null;
        late = false;
        if (result === "open") action(); else said = PinWindow.endedText(result);
    }
}
