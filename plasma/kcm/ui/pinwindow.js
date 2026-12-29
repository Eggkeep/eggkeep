// The words around Linux Hello's own PIN window, which asks for the PIN when a page or the setup changes something
// (ADR-0034, amendment of 2026-12-29; #879). The pages have no field for it. Shared by the settings page and the setup.
.pragma library

// While the window is open.
function askingText() {
    return "Type your PIN in the window that has opened.";
}

// Said besides when a change came too late, so that the window opens again (#827).
function lateText() {
    return "The time for changes without your PIN is over, or the screen was locked.";
}

// Why nothing was changed, from roundResult; empty while there is nothing to say. The window itself says that a PIN was
// wrong and asks again.
function endedText(result) {
    if (result === "" || result === "asking" || result === "open") return "";
    if (result.indexOf("cancelled") === 0) return "Nothing was changed.";
    if (result.indexOf("locked") === 0) return "Your PIN is locked or paused now. The page PIN says for how long, and how to use it at once. Nothing was changed.";
    if (result === "LimitReached") return "Another window of Linux Hello is waiting for you. Answer it first, then try again.";
    if (result === "InvalidArgument") return "Set a PIN first. Nothing was changed.";
    if (result.indexOf("failure") === 0) return "The window that asks for your PIN did not open, or nobody answered it. Try again. Nothing was changed.";
    return "Linux Hello did not answer. Nothing was changed.";
}
