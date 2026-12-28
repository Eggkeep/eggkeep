// The finger section's logic (#323, ADR-0027 point 2): the fingers in words, which ones can still
// be added, the words for each step of a recording, and how an action ended. A finger is recorded
// only after the person typed their PIN, which goes to the Agent over the PIN socket, never on the
// bus; the page starts no program (not fprintd-enroll).
.pragma library

// fprintd's ten finger names, in its order.
var FINGERS = ["left-thumb", "left-index-finger", "left-middle-finger", "left-ring-finger",
               "left-little-finger", "right-thumb", "right-index-finger", "right-middle-finger",
               "right-ring-finger", "right-little-finger"];

// A finger name in words: "right-index-finger" is "Right index finger".
function fingerWords(name) {
    var words = String(name).replace(/-/g, " ");
    return words.charAt(0).toUpperCase() + words.slice(1);
}

// The enrolled fingers from fingersJson; null when the Agent cannot say (no reader or no fprintd);
// the section then says what is missing.
function enrolled(fingersJson) {
    try { var f = JSON.parse(fingersJson); return Array.isArray(f) ? f : null; } catch (e) { return null; }
}

// Whether the Agent answered that it cannot reach a fingerprint reader: fingersJson is then "null".
// It is empty until the first answer, and nothing is said before that.
function unavailable(fingersJson) {
    return fingersJson === "null";
}

// Why no finger can be recorded on this computer, and what to do about it. The Agent does not tell
// a missing reader from a missing fprintd, so the words name both.
function unavailableText() {
    return "Linux Hello cannot use your fingers on this computer. It needs a fingerprint reader and fprintd, the service that reads it. If this computer has a reader, check that fprintd is installed and supports the reader; then open this page again.";
}

// What a person with a recorded finger must know before it is refused after a start (ADR-0029).
function pinFirstText() {
    return "After each start of the computer, type your PIN once. After that your finger is enough.";
}

// The fingers that can still be added, in fprintd's order.
function addable(fingersJson) {
    var done = enrolled(fingersJson) || [];
    return FINGERS.filter(function (f) { return done.indexOf(f) < 0; });
}

// Whether an action is running, so that no second one starts.
function busy(fingerResult) {
    return fingerResult === "recording" || fingerResult === "deleting" || fingerResult === "testing";
}

// How much of a recording is done, 0 to 1, from fingerProgress. Some sensors do not say how many touches they need:
// then it grows with every touch, in smaller and smaller steps, and is full only when the finger is recorded.
function share(fingerProgress) {
    var p;
    try { p = JSON.parse(fingerProgress); } catch (e) { return 0; }
    if (!p || !(p.done > 0)) return 0;
    return p.needed > 0 ? Math.min(1, p.done / p.needed) : p.done / (p.done + 4);
}

// Whether the last touch did not count.
function missed(fingerProgress) {
    try { return ["retry", "too-short", "not-centred"].indexOf(JSON.parse(fingerProgress).step) >= 0; } catch (e) { return false; }
}

// The words for the last step of a recording, from fingerProgress. They count no touches: the print that fills shows
// how far it is (#774).
function stepText(fingerProgress) {
    var p;
    try { p = JSON.parse(fingerProgress); } catch (e) { return ""; }
    if (!p) return "";
    switch (p.step) {
    case "waiting": return p.done > 0 ? "Touch the sensor again." : "Touch the sensor.";
    case "passed": return "Good.";
    case "retry": return "That did not read well. Touch the sensor again.";
    case "too-short": return "Too short. Touch the sensor a little longer.";
    case "not-centred": return "Put your finger in the middle of the sensor.";
    case "lift": return "Good. Lift your finger and touch again.";
    default: return "";
    }
}

// The words for fingerResult: what is happening, or how the last action ended.
function resultText(fingerResult) {
    switch (fingerResult) {
    case "": return "";
    case "recording": return "Recording…";
    case "cancelled: ": return "Stopped. No finger was added.";
    case "deleting": return "Deleting…";
    case "recorded": return "Done. The finger is recorded.";
    case "deleted": return "The finger is deleted.";
    case "failure: not-recognised": return "The PIN is not right. No finger was recorded.";
    case "failure: duplicate": return "That finger is already recorded, for you or for someone else.";
    case "failure: storage-full": return "The sensor has no room for another finger.";
    case "failure: device-gone": return "The fingerprint sensor went away. Nothing was recorded.";
    case "locked-out": case "failure: locked-out": return "The PIN is locked after too many wrong tries. Try again later.";
    case "Unavailable": case "NoAnswer": return "Linux Hello could not reach the fingerprint sensor. Nothing was changed.";
    case "failure: ": case "failure": return "The fingerprint reader could not do that. Try again; if it stays so, restart the computer.";
    case "Refused": case "InvalidArgument": return "Linux Hello refused that. Set a PIN first; nothing was changed.";
    default: return "That did not work (" + fingerResult + ").";
    }
}

// The words for the touch that shows whether a finger works, from fingerResult; `fresh` right after it was recorded.
// The sensor says only that one of the person's fingers matched, not which one.
function testText(fingerResult, fresh) {
    switch (fingerResult) {
    case "testing": return fresh ? "Now try it out: touch the sensor once more with this finger." : "Touch the sensor with the finger you want to test.";
    case "recognised": return "It works. Linux Hello recognised your finger.";
    case "failure: not-recognised": return "Linux Hello did not recognise that touch. Test it again. If it stays so, delete the finger and record it once more.";
    case "failure: timeout": case "cancelled: ": return fresh ? "The finger is recorded, but not tested." : "Stopped. Nothing was changed.";
    default: return "The fingerprint sensor could not test your finger now. It is still recorded.";
    }
}

// Said above the PIN field when a change came too late for its round.
function roundClosedText() {
    return "The time for changes without your PIN is over, or the screen was locked.";
}

// The words for how a deletion ended: "not-recognised" is then the PIN (#774, case 2.5).
function deletingText(fingerResult) {
    if (fingerResult === "failure: not-recognised") return "The PIN is not right. The finger was not deleted.";
    return resultText(fingerResult);
}

// Said while a recording waits and no touch gets through: the sensor tells nothing about a finger it cannot read at all.
function quietText() {
    return "No touch is getting through. Dry your finger, lay it flat on the sensor and hold it for a second. If that does not help, press Cancel and use another finger.";
}
