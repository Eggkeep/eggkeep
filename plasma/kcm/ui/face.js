// The face sheet's logic (#323, ADR-0027 point 3): whether the sheet shows, which buttons it
// offers, and the words for how the last action ended. The page records a face only after the
// person typed their PIN, which goes to the Agent over the PIN socket, never on the bus; it starts
// no program (not howdy). There is no camera picture: Howdy shows none (ADR-0015).
.pragma library

// Whether the person has a face model, from faceJson; null when the Agent cannot say (no face
// helper, Howdy is not installed, or it has no camera); the sheet then says what is missing.
function hasFace(faceJson) {
    try { var f = JSON.parse(faceJson); return f ? !!f.has : null; } catch (e) { return null; }
}

// Whether the Agent answered that it cannot reach a face recogniser: faceJson is then "null". It is
// empty until the first answer, and nothing is said before that.
function unavailable(faceJson) {
    return faceJson === "null";
}

// The command that installs Howdy where there is an infrared camera (ADR-0015, amendment of 2026-12-27, second part; #784).
var installCommand = "sudo linuxhello-face install";

// Why there is no face to record on this computer, and what to do about it. The line it speaks of is
// installCommand, in a field below with a button that copies it (#869).
function unavailableText() {
    return "Linux Hello cannot use your face on this computer yet. It needs an infrared camera and Howdy, a program that recognises faces and does not come with Ubuntu. If your computer has such a camera, copy the line below into a terminal, where Ctrl+Shift+V pastes it, and press Enter. It checks for the camera first, and then it takes some minutes. After that you can record your face here.";
}

// What a person with a recorded face must know before it is refused after a start (ADR-0029).
function pinFirstText() {
    return "After each start of the computer, type your PIN once. After that your face is enough.";
}

// Said above the PIN field when a change came too late for its round.
function roundClosedText() {
    return "The time for changes without your PIN is over, or the screen was locked.";
}

// Whether an action is running, so that no second one starts.
function busy(faceResult) {
    return faceResult === "recording" || faceResult === "testing" || faceResult === "deleting";
}

// What the sheet says about the person's face before any action.
function stateText(faceJson) {
    var has = hasFace(faceJson);
    if (has === null) return "";
    return has ? "Your face is set up. You can sign in by looking at the camera. Does it not always recognise you? Press Improve recognition: it adds another picture and keeps the ones you have. Take one with your glasses and one without, one from a slightly different angle, one in the evening light. Three or four are enough; more make it slower."
               : "Press Record and type your PIN; then look straight at the camera until it is done.";
}

// The words for faceResult: what is happening, or how the last action ended.
function resultText(faceResult) {
    switch (faceResult) {
    case "": return "";
    case "recording": return "Look straight at the camera…";
    case "cancelled: ": return "Stopped. Nothing was changed.";
    case "testing": return "Look at the camera…";
    case "deleting": return "Deleting…";
    case "recorded": return "Done. Your face is recorded. Press Test to check that it is recognised.";
    case "recognised": return "Recognised. Your face works.";
    case "deleted": return "Your face is deleted. Sign-in with the face is off until you record it again.";
    case "failure: no-face": return "No face was seen, or more than one. Sit in front of the camera alone and try again.";
    case "failure: too-dark": return "The camera saw only dark pictures. Check that its infrared light works, then try again.";
    case "failure: not-recognised": return "Not recognised.";
    case "failure: not-infrared": return "Your camera is not an infrared camera, and your policy lets only an infrared camera sign you in. Set Howdy up with the infrared camera, or ask your administrator. Nothing was changed.";
    case "locked-out": case "failure: locked-out": return "The PIN is locked after too many wrong tries. Try again later.";
    case "Unavailable": case "NoAnswer": return "Linux Hello could not reach the camera or Howdy. Nothing was changed.";
    case "Refused": case "InvalidArgument": return "Linux Hello refused that. Set a PIN first; nothing was changed.";
    case "Denied": return "Linux Hello refused that.";
    case "failure: ": case "failure": return "Howdy, the program that recognises faces, could not do that. Try again. If it stays so, \"journalctl -u 'linuxhello-face*'\" in a terminal says why.";
    default: return "That did not work (" + faceResult + ").";
    }
}

// The words for a wrong PIN while recording: the Agent says not-recognised for the PIN then.
function recordingResultText(faceResult) {
    if (faceResult === "failure: not-recognised") return "The PIN is not right. No face was recorded.";
    return resultText(faceResult);
}

// The words for how a deletion ended: "not-recognised" is then the PIN (#774, case 2.5).
function deletingText(faceResult) {
    if (faceResult === "failure: not-recognised") return "The PIN is not right. Your face was not deleted.";
    return resultText(faceResult);
}

// What to think of just before a picture is taken: `again` when there is one already.
function pictureHint(again) {
    return again ? "Do you wear glasses? Then take one picture with them and one without. Look straight at the camera, or turn your head a little."
                 : "Look straight at the camera. If you wear glasses, start with the way you usually sit here; you can add a picture without them afterwards.";
}
