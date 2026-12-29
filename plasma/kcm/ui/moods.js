// How each mood of status.js looks and is said, the same in the box at the top of a page and in the overview's rows.
// `theme` is Kirigami.Theme, so the colours are those of the person's own scheme.
.pragma library

function accent(mood, theme) {
    return mood === "good" ? theme.positiveTextColor : mood === "bad" ? theme.negativeTextColor : mood === "todo" ? theme.neutralTextColor : theme.disabledTextColor;
}
// The same, dark enough for lines on a light ground.
function strong(mood, theme) {
    var colour = accent(mood, theme);
    return theme.backgroundColor.hslLightness < 0.5 || mood === "none" ? colour : Qt.darker(colour, 1.5);
}
function sign(mood) { return mood === "good" ? "✓" : mood === "bad" ? "!" : mood === "todo" ? "+" : "–"; }
// What a screen reader says before the headline.
function words(mood) { return mood === "good" ? "Works: " : mood === "bad" ? "Does not work: " : mood === "todo" ? "Needs you: " : "Not in use: "; }
