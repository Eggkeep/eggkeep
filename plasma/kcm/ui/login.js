// The words of the page Login page, worked out from what LoginPage of the Agent Link says (#960, ADR-0039).
.pragma library

// The box at the top: { mood, headline, detail }, or null while nothing is known.
function state(known, installed, enabled) {
    if (!known) return null;
    if (!installed) return { mood: "none", headline: "Eggkeep's login screen is not installed",
        detail: "An administrator can add it with the package eggkeep-greeter." };
    if (enabled) return { mood: "good", headline: "Eggkeep's login screen is on",
        detail: "It shows which ways to sign in work, and a finger or your face signs you in at once." };
    return { mood: "none", headline: "Eggkeep's login screen is off",
        detail: "This computer shows another login screen, such as SDDM. There you press Enter before you touch the reader." };
}

function offer(known, installed, enabled) {
    return !known || !installed ? "" : enabled ? "Turn off" : "Turn on";
}

// What the last change was, for the words after it.
var DONE = {
    on: "Done. You see it the next time the computer starts.",
    off: "Done. The earlier login screen is back the next time the computer starts.",
    wallpaper: "Done. The login screen has the new wallpaper.",
    noWallpaper: "Done. The login screen has its plain colour again.",
    picture: "Done. The login screen shows your picture.",
    noPicture: "Done. The login screen shows the first letter of your name."
};

function told(result, change) {
    switch (result) {
    case "": return "";
    case "saving": return "Saving. If a window asks for it, an administrator has to agree.";
    case "saved": return DONE[change] || "Done.";
    case "cancelled": return "Nothing was changed.";
    case "NotAuthorised": return "Only an administrator of this computer can change that. Nothing was changed.";
    case "NotAPicture": return "That file is not a PNG or JPEG picture. Choose another one.";
    case "TooLarge": return "That picture is larger than 20 MB. Choose a smaller one.";
    case "NotReadable": return "That file could not be opened. Choose another one.";
    default: return "The change could not be made. Nothing was changed.";
    }
}
