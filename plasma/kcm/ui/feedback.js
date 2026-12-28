// What kind of message a result of the Agent is, so that every section of the page shows it the same way (#774, #786):
// "busy" while something runs, "good" when it worked, "bad" when it did not, "info" for the rest, "" for nothing.
.pragma library

var BUSY = ["running", "testing", "recording", "deleting", "saving", "opening", "resetting", "unlocking"];
var GOOD = ["success", "right", "recorded", "recognised", "deleted", "saved", "ready", "reset", "unlocked"];

function kind(result) {
    if (result === "" || result === "open") return "";
    if (BUSY.indexOf(result) >= 0) return "busy";
    if (GOOD.indexOf(result) >= 0) return "good";
    // Closed or cancelled by the person: no failure.
    if (result === "closed" || result.indexOf("cancelled") === 0) return "info";
    return "bad";
}
