// Says when the person comes back to the settings window. What the page shows can have changed meanwhile, such as a
// passkey made in the browser beside it, and the Agent does not announce that (#774).
import QtQuick

Item {
    id: root
    signal back()
    readonly property bool active: Window.active
    // Not for the first time: the page reads everything when it opens.
    property bool away: false
    onActiveChanged: {
        if (!active) away = true;
        else if (away) { away = false; back(); }
    }
}
