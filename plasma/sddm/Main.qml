// Linux Hello's layer over the theme of SDDM, KDE's login screen (ADR-0016, amendment of 2026-12-28; #836).
//
// SDDM starts this theme, which loads the theme the person chose and lays one line on top of it after a
// restart: a finger and the face count only once the PIN was typed, and the login screen is where people
// meet that rule first. While the PIN is paused, after too many wrong ones, the line names the account
// password instead. The Agent says which in a small file, which is read again while the screen is open; the
// words are here. Nothing is asked of the Agent and no program is started.
//
// The login screen has to open whatever happens. When the theme below cannot be loaded, SDDM's built-in
// theme takes its place, and when this file cannot be loaded, SDDM does the same by itself.
import QtCore
import QtQuick

Item {
    id: root

    readonly property string themes: "file:///usr/share/sddm/themes/"
    readonly property string builtIn: "qrc:/theme"
    readonly property string own: "linuxhello"
    // The theme below; set once, before it is loaded.
    property string below: "breeze"
    // The directory of the theme that is loaded.
    property string directory: themes + encodeURIComponent(below)

    // SDDM gives a theme its settings under this name. The theme below gets its own and not this layer's.
    readonly property var config: new Proxy({}, {
        get: (target, key) => {
            switch (key) {
            case "stringValue":
                return name => String(root.setting(name) ?? "");
            case "boolValue":
                return name => /^(true|1|yes|on)$/i.test(String(root.setting(name)));
            case "intValue":
                return name => parseInt(root.setting(name)) || 0;
            case "realValue":
                return name => parseFloat(root.setting(name)) || 0;
            default:
                return typeof key === "string" ? root.setting(key) : undefined;
            }
        }
    })

    // A setting of the theme below: what a person changed in the system settings, or the theme's own.
    function setting(name) {
        // SDDM's built-in theme reports an error for a setting that is not there at all.
        return changed.value(name) ?? shipped.value(name) ?? (directory === builtIn ? "" : undefined);
    }

    // A theme's name is one directory; anything else could lead out of the themes' directory.
    function usable(name) {
        return /^[A-Za-z0-9][A-Za-z0-9._ -]*$/.test(name) && name !== own;
    }

    // Shows what the Agent's file says now, and nothing when there is no file.
    function show() {
        agent.sync();
        const says = name => String(agent.value(name)) === "true";
        line.text = says("pin-paused") ? "The PIN is paused. Use your account password to log in."
                  : says("pin-first") ? "This computer was restarted. Use your PIN to log in." : "";
    }

    width: 1280
    height: 800

    // Where KDE's system settings write the theme that the person chose.
    Settings { id: chosen; location: "file:///etc/sddm.conf.d/kde_settings.conf" }
    // What linuxhello-pam found when it switched the layer on.
    Settings { id: found; location: root.themes + root.own + "/theme.conf.user" }
    Settings { id: shipped; location: root.directory + "/theme.conf" }
    Settings { id: changed; location: root.directory + "/theme.conf.user" }
    // What the Agent says.
    Settings { id: agent; location: "file:///run/linuxhello/login.conf" }

    Loader {
        id: inner
        anchors.fill: parent
        focus: true
        onStatusChanged: {
            if (status === Loader.Error && root.directory !== root.builtIn) {
                console.warn("Linux Hello: the theme", root.below, "cannot be loaded; using SDDM's own");
                root.directory = root.builtIn;
                source = root.directory + "/Main.qml";
            }
        }
    }

    Rectangle {
        id: box
        z: 1000
        visible: line.text !== ""
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.bottom: parent.bottom
        // Below the password field of Breeze and above its buttons.
        anchors.bottomMargin: parent.height * 0.24
        width: line.width + 48
        height: line.implicitHeight + 28
        radius: 8
        color: "#ffc107"

        Text {
            id: line
            anchors.centerIn: parent
            width: Math.min(implicitWidth, root.width * 0.9 - 48)
            wrapMode: Text.Wrap
            horizontalAlignment: Text.AlignHCenter
            font.pixelSize: 24
            font.bold: true
            color: "#1a1a1a"
        }
    }

    // The pause can begin or end while the screen is open.
    Timer { interval: 2000; running: true; repeat: true; onTriggered: root.show() }

    Component.onCompleted: {
        const names = [chosen.value("Theme/Current"), found.value("below"), "breeze"];
        below = names.map(name => String(name ?? "")).find(usable);
        show();
        inner.source = directory + "/Main.qml";
    }
}
