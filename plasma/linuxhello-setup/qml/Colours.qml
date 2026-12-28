// The colours of the setup wizard and the passkey window (the file is the same in both): those of the person's desktop, light or dark, as the brand guide asks
// (linux-hello-branding, applications.md). Qt takes them from Plasma's colour scheme and changes them while the window
// is open. Only the blue field behind the penguin keeps the brand's colour. The passkey window cannot ask Qt, because it
// may not read the person's settings; it puts the eight colours here that the Agent Link read for it. Qt knows no colours for "good" and "bad", so
// those are two fixed sets, for light and for dark windows. C4 components wizard and promptUi.
import QtQuick

QtObject {
    id: colours
    // The passkey window and the tests put palettes of their own here.
    property var system: SystemPalette { }

    readonly property color window: system.window
    readonly property color text: system.windowText
    readonly property color field: system.base
    readonly property color fieldText: system.text
    readonly property color button: system.button
    readonly property color buttonText: system.buttonText
    readonly property color accent: system.highlight
    // Many schemes, Breeze too, put white on a light blue that is hard to read: then black or white, whichever reads best.
    readonly property color accentText: contrast(system.highlightedText, accent) >= 4.5 ? system.highlightedText
        : contrast("#000000", accent) > contrast("#ffffff", accent) ? "#000000" : "#ffffff"
    readonly property bool dark: luminance(window) < 0.18

    // A surface that stands out a little, a line, and a text that is less important.
    readonly property color raised: mix(window, text, 0.07)
    readonly property color hover: mix(window, accent, 0.25)
    readonly property color line: mix(window, text, 0.4)
    readonly property color quiet: mix(fieldText, field, 0.3)

    readonly property color good: dark ? "#7fdcae" : "#1d6b4b"
    readonly property color goodField: mix(window, good, 0.18)
    readonly property color goodText: dark ? "#10281e" : "#ffffff"
    readonly property color wait: dark ? "#ff8f8f" : "#b3261e"
    readonly property color warning: dark ? "#ffb86c" : "#8a4b00"

    function mix(from, to, share) {
        return Qt.rgba(from.r + (to.r - from.r) * share, from.g + (to.g - from.g) * share, from.b + (to.b - from.b) * share, 1);
    }
    // As WCAG 2 defines them; the tests hold every pair of text and surface to 4.5.
    function luminance(c) {
        function part(v) { return v <= 0.04045 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4); }
        return 0.2126 * part(c.r) + 0.7152 * part(c.g) + 0.0722 * part(c.b);
    }
    function contrast(a, b) {
        var x = luminance(Qt.color(a)), y = luminance(Qt.color(b));
        return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05);
    }
}
